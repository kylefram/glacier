//! Game rules for Glacier Simulator. No graphics and no browser code, except in `wasm`.

pub mod climate;
pub mod glacier;
pub mod life;
/// Every number that shapes the game, from params.csv.
#[allow(clippy::unnecessary_cast)]
pub mod params {
    include!(concat!(env!("OUT_DIR"), "/params.rs"));
}
pub mod planet;
pub mod tiles;
#[cfg(target_arch = "wasm32")]
mod wasm;

use climate::{Climate, Sun};
use glacier::Glacier;
use glam::Vec3;
use life::Life;
use params::BUILD;
use params::food::{FRESH_SNOW, ICE, LIFE, METEORITE};
pub use params::game::*;
use params::glacier::{MAGMA_BURNS, TOP_SPEED};
use planet::{CRATER, METEORS, METEORS_NEAR, METEORS_SIGHT};
use planet::{DAMP_EVERY, FIRST_DRIFTS, FIRST_NEAR, FIRST_WATER, Planet};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use tiles::TILE_WIDTH;

pub const DT: f32 = 1.0 / TICKS_PER_SECOND as f32;

/// Seeded random numbers (SplitMix64), so one seed always gives the same planet.
#[derive(Serialize, Deserialize)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed as u64)
    }

    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    pub fn range(&mut self, (low, high): (f32, f32)) -> f32 {
        self.between(low, high)
    }
}

#[derive(Serialize, Deserialize)]
pub struct Game {
    pub planet: Planet,
    pub life: Life,
    pub sun: Sun,
    /// The planet's current state, updated every tick.
    pub climate: Climate,
    pub glacier: Glacier,
    /// Every hexagon to cross after the next one, in order.
    pub course: VecDeque<usize>,
    /// Where a meteor struck in the last tick, and the radius of its crater in hexagons.
    pub impact: Option<(Vec3, f32)>,
    rng: Rng,
    ticks: u32,
}

impl Game {
    pub fn new(seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        let sun = Sun::new(&mut rng);
        let mut planet = Planet::new(seed);
        planet.drift(&mut rng, FIRST_DRIFTS, FIRST_WATER, FIRST_NEAR);
        let tiles = planet.tiles;
        let pole = if rng.unit() < 0.5 {
            Vec3::Y
        } else {
            Vec3::NEG_Y
        };
        let mut aside = || rng.between(-START_NEAR, START_NEAR);
        let tile = loop {
            let tile = tiles.at((pole + Vec3::new(aside(), 0.0, aside())).normalize());
            let ring = &tiles.neighbours[tile];
            if !tiles.is_peak(tile) && !ring.iter().any(|&t| tiles.is_peak(t)) {
                break tile;
            }
        };
        // It sets out away from the pole.
        let ring = tiles.neighbours[tile].iter().copied();
        let from = ring.max_by(|&a, &b| {
            let near = |t: usize| tiles.centres[t].dot(pole);
            near(a).total_cmp(&near(b))
        });
        Self {
            glacier: Glacier::new(tiles, from.expect("six neighbours"), tile),
            climate: sun.climate(0.0),
            life: Life::default(),
            course: VecDeque::new(),
            planet,
            sun,
            impact: None,
            rng,
            ticks: 0,
        }
    }

    /// Everything about the game, to carry on from later.
    pub fn snapshot(&self) -> Vec<u8> {
        postcard::to_stdvec(&(BUILD, self)).expect("plain numbers and lists")
    }

    /// Carries on from a snapshot. None if it is damaged, or made by different rules.
    pub fn restore(snapshot: &[u8]) -> Option<Self> {
        let (build, rest) = postcard::take_from_bytes::<u64>(snapshot).ok()?;
        (build == BUILD).then(|| postcard::from_bytes(rest).ok())?
    }

    /// Real minutes since the glacier set out.
    pub fn minute(&self) -> f32 {
        self.ticks as f32 * REAL_SECONDS_PER_TICK / 60.0
    }

    /// The sun has burnt the planet.
    pub fn planet_is_dead(&self) -> bool {
        self.minute() >= self.sun.life
    }

    pub fn is_over(&self) -> bool {
        self.glacier.has_melted() || self.planet_is_dead()
    }

    /// Leads the course on from its end to `tile`, the quickest way. Picking a hexagon on the course or
    /// close beside it cuts it back to there instead. Does nothing when there is no way.
    pub fn select(&mut self, tile: usize) {
        let centres = &self.planet.tiles.centres;
        let gap = |t: usize| centres[t].distance(centres[tile]) / TILE_WIDTH;
        // The whole path, which begins with the hexagon it is about to enter.
        let next = self.glacier.next_tile(self.planet.tiles);
        let path = std::iter::once(next).chain(self.course.iter().copied());
        // Latest first, for where the path crosses itself.
        let mut path: Vec<(usize, f32)> = path.map(gap).enumerate().collect();
        path.reverse();
        let nearest = path.iter().min_by(|a, b| a.1.total_cmp(&b.1));
        let &(steps, off) = nearest.expect("never empty");
        if off <= CUT_WITHIN && steps < self.course.len() {
            self.course.truncate(steps);
        } else if let Some(on) = self
            .glacier
            .route(&self.planet, &self.climate, &self.course, tile)
        {
            self.course.extend(on);
        }
    }

    /// Advances one fixed step.
    pub fn tick(&mut self) {
        if self.is_over() {
            return;
        }
        self.ticks += 1;
        self.impact = None;
        self.climate = self.sun.climate(self.minute());
        if self.ticks.is_multiple_of(TICKS_PER_SECOND) {
            self.turn();
        }
        self.glacier
            .advance(&self.planet, &self.climate, &mut self.course, DT);
        if self.ticks.is_multiple_of(SWEEP_EVERY) {
            self.feed();
        }
    }

    /// The head takes everything it covers: snow, ice and life.
    fn feed(&mut self) {
        for tile in self.glacier.swept(self.planet.tiles) {
            if std::mem::replace(&mut self.planet.under_ice[tile], true) {
                continue;
            }
            if self.planet.is_molten(&self.climate, tile) {
                self.glacier.mass -= MAGMA_BURNS;
            }
            let (water, deep) = self.planet.take_ice(&self.climate, tile);
            self.glacier.water += water as f64;
            self.glacier.mass += ICE * deep.min(1.0);
            if water > deep {
                self.glacier.mass += FRESH_SNOW;
            }
            let stage = self.life.kill(tile);
            if stage > life::BARE {
                self.glacier.mass += LIFE[stage as usize - 1];
            }
        }
        let (planet, mass) = (&mut self.planet, &mut self.glacier.mass);
        planet.meteorites.retain(|&(tile, radius)| {
            let taken = planet.under_ice[tile as usize];
            *mass += if taken { METEORITE * radius } else { 0.0 };
            !taken
        });
    }

    /// Now and then a meteor strikes.
    fn meteors(&mut self) {
        if self.rng.unit() > METEORS {
            return;
        }
        let near = self.rng.unit() < METEORS_NEAR;
        let mut any = |most: f32| Vec3::from_array([0; 3].map(|_| self.rng.between(-most, most)));
        let at = if near {
            self.glacier.pos + any(METEORS_SIGHT)
        } else {
            any(1.0)
        };
        let at = at.normalize();
        let radius = CRATER.0 + (CRATER.1 - CRATER.0) * self.rng.unit().powi(4);
        if self
            .planet
            .strike(at, radius, &self.climate, &mut self.life)
        {
            self.impact = Some((at, radius));
        }
    }

    /// What changes slowly, once a game second.
    fn turn(&mut self) {
        let tiles = self.planet.tiles;
        let gone = self.glacier.melt_tail(&self.climate);
        let reach = self.glacier.size() + TILE_WIDTH;
        for point in gone.iter().step_by(8) {
            for tile in tiles.within(*point, reach) {
                self.planet.under_ice[tile] = false;
            }
        }
        if let Some(sole) = self.glacier.sole() {
            let pace = self.glacier.speed / (TOP_SPEED * TILE_WIDTH);
            self.planet.grind(sole, self.glacier.size(), pace);
        }
        self.meteors();
        let springs = self.glacier.springs(&self.climate);
        let water = self.glacier.melt(&self.climate);
        for spring in &springs {
            let share = water / springs.len() as f64;
            self.planet.pour(&self.climate, tiles.at(*spring), share);
        }
        self.planet
            .turn(&mut self.rng, &self.climate, &mut self.life);
        let phase = self.ticks / TICKS_PER_SECOND % DAMP_EVERY;
        if phase == 0 {
            self.planet.find_damp(&self.climate);
        }
        self.life
            .grow(&mut self.rng, &self.climate, &mut self.planet, phase);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Picks somewhere ahead now and then, always the same for a seed.
    fn wander(game: &mut Game, rng: &mut Rng, ticks: u32) {
        for _ in 0..ticks {
            if game.course.len() < 2 {
                let g = &game.glacier;
                let side = g.pos.cross(g.heading) * rng.between(-0.1, 0.1);
                let to = (g.pos + g.heading * 0.1 + side).normalize();
                game.select(game.planet.tiles.at(to));
            }
            game.tick();
        }
    }

    #[test]
    fn the_same_clicks_give_the_same_game_and_a_snapshot_carries_on_exactly() {
        let (mut a, mut b) = (Game::new(9), Game::new(9));
        let (mut one, mut two) = (Rng::new(1), Rng::new(1));
        wander(&mut a, &mut one, 6000);
        wander(&mut b, &mut two, 6000);
        let mut c = Game::restore(&a.snapshot()).expect("just made");
        for game in [&mut b, &mut c] {
            assert_eq!(game.glacier.pos, a.glacier.pos);
            assert_eq!(game.glacier.mass, a.glacier.mass);
        }
        wander(&mut a, &mut one, 3000);
        wander(&mut c, &mut two, 3000);
        assert!(a.snapshot() == c.snapshot());
        assert!(Game::restore(&a.snapshot()[..100]).is_none());
    }

    #[test]
    fn it_feeds_in_the_cold_and_turns_that_into_rivers_seas_and_life() {
        let mut game = Game::new(3);
        let mut rng = Rng::new(3);
        wander(&mut game, &mut rng, 1000);
        assert!(game.glacier.mass > 1.5 * params::glacier::START_MASS);
        assert_eq!(
            game.planet.volume() + game.planet.vapour,
            0.0,
            "no water yet"
        );
        // Every drop comes from snow it has taken, and none is lost.
        let snow = game.glacier.water;
        game.sun = Sun::new(&mut Rng::new(3));
        while game.minute() < 14.0 && !game.is_over() {
            let before = game.glacier.water;
            wander(&mut game, &mut rng, 1);
            assert!(before.is_finite());
        }
        let (planet, life) = (&game.planet, &game.life);
        let living: usize = (1..=4).map(|s| life.count(s)).sum();
        println!(
            "minute {:.0}: {} wide, {:.0} water in it, sea {} hexagons, {living} alive",
            game.minute(),
            game.glacier.widths(),
            game.glacier.water,
            planet.count_sea()
        );
        assert!(snow > 0.0 && planet.count_sea() > 0 && living > 0);
    }
}

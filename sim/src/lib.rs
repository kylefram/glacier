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
pub mod rival;
pub mod tiles;
pub mod town;
#[cfg(target_arch = "wasm32")]
mod wasm;

use climate::{Climate, Sun};
use glacier::{DeadIce, Glacier};
use glam::Vec3;
use life::Life;
use params::BUILD;
use params::food::{FRESH_SNOW, HERD, ICE, LIFE, METEORITE};
pub use params::game::*;
use params::glacier::MAGMA_BURNS;
use params::rival::{CARELESS, FORESIGHT, THINKS_EVERY};
use planet::{CRATER, METEORS, METEORS_NEAR, METEORS_SIGHT};
use planet::{DAMP_EVERY, FIRST_DRIFTS, FIRST_NEAR, FIRST_WATER, ICE_CUTS, Planet};
use serde::{Deserialize, Serialize};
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

/// Permafrost up to `off` from a pole, about to set out away from it.
fn set_out(rng: &mut Rng, planet: &Planet, pole: Vec3, off: f32, others: &[Glacier]) -> Glacier {
    let tiles = planet.tiles;
    let mut aside = || rng.between(-off, off);
    let tile = loop {
        let tile = tiles.at((pole + Vec3::new(aside(), 0.0, aside())).normalize());
        let near = |g: &Glacier| g.pos.distance(tiles.centres[tile]) < START_APART;
        let ring = &tiles.neighbours[tile];
        if !tiles.is_peak(tile)
            && !ring.iter().any(|&t| tiles.is_peak(t))
            && !planet.under_ice[tile]
            && !others.iter().any(|g| !g.has_melted() && near(g))
        {
            break tile;
        }
    };
    let ring = tiles.neighbours[tile].iter().copied();
    let from = ring.max_by(|&a, &b| {
        let near = |t: usize| tiles.centres[t].dot(pole);
        near(a).total_cmp(&near(b))
    });
    Glacier::new(tiles, from.expect("six neighbours"), tile)
}

#[derive(Serialize, Deserialize)]
pub struct Game {
    pub planet: Planet,
    pub life: Life,
    pub sun: Sun,
    /// The planet's current state, updated every tick.
    pub climate: Climate,
    /// The player is the first, and the computer plays the rest. Those that have died stay here until
    /// others take their place.
    pub glaciers: Vec<Glacier>,
    /// Tails that were cut off and have not thawed yet, the longest first when cut.
    pub dead: Vec<DeadIce>,
    /// Mass the player lost with a tail cut off in the last tick.
    pub cut: f32,
    /// Where glaciers ran into each other in the last tick, and whether one was absorbed, not just cut.
    pub meetings: Vec<(Vec3, bool)>,
    /// A rival has absorbed the player.
    pub absorbed: bool,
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
        let pole = if rng.unit() < 0.5 {
            Vec3::Y
        } else {
            Vec3::NEG_Y
        };
        let mut glaciers = vec![set_out(&mut rng, &planet, pole, START_NEAR, &[])];
        for i in 0..RIVALS {
            let pole = if i % 2 == 0 { pole } else { -pole };
            let rival = set_out(&mut rng, &planet, pole, START_FAR, &glaciers);
            glaciers.push(rival);
        }
        Self {
            glaciers,
            climate: sun.climate(0.0),
            life: Life::default(),
            planet,
            sun,
            dead: Vec::new(),
            cut: 0.0,
            meetings: Vec::new(),
            absorbed: false,
            impact: None,
            rng,
            ticks: 0,
        }
    }

    /// The player's glacier.
    pub fn me(&self) -> &Glacier {
        &self.glaciers[0]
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
        self.me().has_melted() || self.planet_is_dead()
    }

    /// Leads the course on from its end to `tile`, the most direct way. Picking a hexagon on the course or
    /// close beside it cuts it back to there instead. Does nothing when there is no way.
    pub fn select(&mut self, tile: usize) {
        let centres = &self.planet.tiles.centres;
        let gap = |t: usize| centres[t].distance(centres[tile]) / TILE_WIDTH;
        // The whole path, which begins with the hexagon it is about to enter.
        let next = self.me().next_tile(self.planet.tiles);
        let path = std::iter::once(next).chain(self.me().course.iter().copied());
        // Latest first, for where the path crosses itself.
        let mut path: Vec<(usize, f32)> = path.map(gap).enumerate().collect();
        path.reverse();
        let nearest = path.iter().min_by(|a, b| a.1.total_cmp(&b.1));
        let &(steps, off) = nearest.expect("never empty");
        if off <= CUT_WITHIN && steps < self.me().course.len() {
            self.glaciers[0].course.truncate(steps);
        } else if let Some(on) = self.me().route(&self.planet, &self.climate, tile, true) {
            self.glaciers[0].course.extend(on);
        }
    }

    /// Advances one fixed step.
    pub fn tick(&mut self) {
        if self.is_over() {
            return;
        }
        self.ticks += 1;
        self.impact = None;
        self.cut = 0.0;
        self.meetings.clear();
        self.climate = self.sun.climate(self.minute());
        if self.ticks.is_multiple_of(TICKS_PER_SECOND) {
            self.turn();
        }
        self.think();
        for glacier in self.glaciers.iter_mut().filter(|g| !g.has_melted()) {
            glacier.advance(&self.planet, &self.climate, DT);
        }
        if self.ticks.is_multiple_of(SWEEP_EVERY) {
            for i in 0..self.glaciers.len() {
                if self.glaciers[i].has_melted() {
                    continue;
                }
                self.feed(i);
                if let Some((dead, lost)) = self.glaciers[i].cut() {
                    self.leave(dead);
                    if i == 0 {
                        self.cut += lost;
                    }
                }
            }
            self.meet();
            for i in 1..self.glaciers.len() {
                if self.glaciers[i].has_melted() && !self.glaciers[i].trail.is_empty() {
                    let dead = self.glaciers[i].bury();
                    self.leave(dead);
                }
            }
        }
    }

    fn leave(&mut self, dead: DeadIce) {
        self.dead.push(dead);
        self.dead
            .sort_by_key(|dead| std::cmp::Reverse(dead.trail.len()));
    }

    /// Rivals near the end of their path pick where to go next, each at its own moment.
    fn think(&mut self) {
        for i in 1..self.glaciers.len() {
            let now = (self.ticks + 7 * i as u32).is_multiple_of(THINKS_EVERY);
            if !now || self.glaciers[i].course.len() > 2 || self.glaciers[i].has_melted() {
                continue;
            }
            let mut rng = std::mem::replace(&mut self.rng, Rng(0));
            let tile = rival::choose(self, i, i % CARELESS != 0, &mut rng);
            self.rng = rng;
            let glacier = &mut self.glaciers[i];
            if let Some(on) = glacier.route(&self.planet, &self.climate, tile, false) {
                glacier.course.extend(on.into_iter().take(FORESIGHT));
            }
        }
    }

    /// Settles every meeting of one glacier's head with another glacier. Head to head the heavier one
    /// absorbs the other. A head that runs into a body cuts off its tail.
    fn meet(&mut self) {
        for a in 0..self.glaciers.len() {
            for b in 0..self.glaciers.len() {
                let Ok([one, other]) = self.glaciers.get_disjoint_mut([a, b]) else {
                    continue; // the same one
                };
                if one.has_melted() || other.has_melted() {
                    continue;
                }
                let Some(at) = other.touched(one.pos) else {
                    continue;
                };
                let place = one.pos;
                if at < other.front() {
                    if self.ticks < one.safe_until.max(other.safe_until) {
                        continue;
                    }
                    let wins = one.mass >= other.mass;
                    let (winner, loser) = if wins { (one, other) } else { (other, one) };
                    let loser_is_player = if wins { b == 0 } else { a == 0 };
                    if winner.mass >= OVERPOWERS * loser.mass {
                        winner.mass += ABSORBS * std::mem::take(&mut loser.mass);
                        self.absorbed |= loser_is_player;
                        self.meetings.push((place, true));
                    } else if let Some((dead, lost)) = loser.cut_at(0, winner.pos, f32::MAX) {
                        winner.mass += ABSORBS * lost;
                        loser.safe_until = self.ticks + GRACE;
                        self.cut += if loser_is_player { lost } else { 0.0 };
                        self.meetings.push((place, false));
                        self.leave(dead);
                    }
                } else if let Some((dead, lost)) = other.cut_at(at, place, BITE * one.mass) {
                    one.mass += ABSORBS * lost;
                    if b == 0 {
                        self.cut += lost;
                    }
                    self.meetings.push((place, false));
                    self.leave(dead);
                }
            }
        }
    }

    /// The head takes everything it covers: snow, ice and life.
    fn feed(&mut self, i: usize) {
        let glacier = &mut self.glaciers[i];
        let reach = glacier.size() + 0.7 * TILE_WIDTH;
        let eaten = self.life.hunt(&self.planet, glacier.shoulder(), reach);
        glacier.mass += HERD * eaten as f32;
        for tile in glacier.swept(self.planet.tiles) {
            if std::mem::replace(&mut self.planet.under_ice[tile], true) {
                continue;
            }
            if self.planet.is_molten(&self.climate, tile) {
                glacier.mass -= MAGMA_BURNS;
            }
            let (water, deep) = self.planet.take_ice(&self.climate, tile);
            glacier.water += water as f64;
            glacier.mass += ICE * deep.min(1.0);
            if water > deep {
                glacier.mass += FRESH_SNOW;
            }
            let stage = self.life.kill(tile);
            if stage > life::BARE {
                glacier.mass += LIFE[stage as usize - 1];
            }
            self.planet.meteorites.retain(|&(rock, radius)| {
                let taken = rock as usize == tile;
                glacier.mass += if taken { METEORITE * radius } else { 0.0 };
                !taken
            });
        }
    }

    /// The ground is bare again where ice has gone, unless other ice lies there.
    fn uncover(&mut self, gone: &[Vec3], size: f32) {
        let Some(&end) = gone.first() else { return };
        let long = gone.iter().map(|p| p.distance(end)).fold(0.0, f32::max);
        let living = self.glaciers.iter().map(|g| (&g.trail, g.size()));
        let dead = self.dead.iter().map(|d| (&d.trail, d.size));
        let mut near = Vec::new();
        for (trail, half) in living.chain(dead) {
            let reach = half + 0.5 * TILE_WIDTH;
            let close = long + size + TILE_WIDTH + reach;
            let points = trail.iter().step_by(4);
            near.extend(
                points
                    .filter(|p| p.distance(end) < close)
                    .map(|&p| (p, reach)),
            );
        }
        let tiles = self.planet.tiles;
        for point in gone.iter().step_by(8) {
            for tile in tiles.within(*point, size + TILE_WIDTH) {
                let here = tiles.centres[tile];
                self.planet.under_ice[tile] =
                    near.iter().any(|(p, reach)| p.distance(here) < *reach);
            }
        }
    }

    /// Dead ice turns into water where it lies.
    fn thaw_dead(&mut self) {
        for i in 0..self.dead.len() {
            let (gone, water) = self.dead[i].thaw(&self.climate);
            let Some(&end) = gone.first() else { continue };
            self.uncover(&gone, self.dead[i].size);
            let spring = self.planet.tiles.at(end);
            self.planet.pour(&self.climate, spring, water);
        }
        self.dead.retain(|dead| !dead.trail.is_empty());
    }

    /// Melting, and what the body does to the ground, once a turn.
    fn weather(&mut self, i: usize) {
        let tiles = self.planet.tiles;
        let glacier = &mut self.glaciers[i];
        let gone = glacier.melt_tail(&self.climate);
        if let Some(sole) = glacier.sole() {
            // It passes in several turns, and each cuts its share.
            let widths = glacier.widths() as f32;
            let turns = (widths * TILE_WIDTH / glacier.speed).max(1.0);
            let depth = ICE_CUTS * widths.sqrt() / turns;
            self.planet.grind(sole, glacier.size(), depth);
        }
        let springs = glacier.springs(&self.climate);
        let size = glacier.size();
        let water = glacier.melt(&self.climate);
        self.uncover(&gone, size);
        for spring in &springs {
            let share = water / springs.len() as f64;
            self.planet.pour(&self.climate, tiles.at(*spring), share);
        }
    }

    /// New permafrost takes the place of rivals that are gone.
    fn arrive(&mut self) {
        for i in 1..self.glaciers.len() {
            let cold = self.climate.thaw() == 0.0;
            if !cold || !self.glaciers[i].has_melted() || self.rng.unit() > ARRIVALS {
                continue;
            }
            let pole = if self.rng.unit() < 0.5 {
                Vec3::Y
            } else {
                Vec3::NEG_Y
            };
            let (rng, planet) = (&mut self.rng, &self.planet);
            self.glaciers[i] = set_out(rng, planet, pole, START_FAR, &self.glaciers);
        }
    }

    /// Now and then a meteor strikes.
    fn meteors(&mut self) {
        if self.rng.unit() > METEORS {
            return;
        }
        let near = self.rng.unit() < METEORS_NEAR;
        let mut any = |most: f32| Vec3::from_array([0; 3].map(|_| self.rng.between(-most, most)));
        let at = if near {
            self.glaciers[0].pos + any(METEORS_SIGHT)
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
        for i in 0..self.glaciers.len() {
            if !self.glaciers[i].has_melted() {
                self.weather(i);
            }
        }
        self.arrive();
        self.thaw_dead();
        self.meteors();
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
            if game.me().course.len() < 2 {
                let g = game.me();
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
            assert_eq!(game.me().pos, a.me().pos);
            assert_eq!(game.me().mass, a.me().mass);
        }
        wander(&mut a, &mut one, 3000);
        wander(&mut c, &mut two, 3000);
        assert!(a.snapshot() == c.snapshot());
        assert!(Game::restore(&a.snapshot()[..100]).is_none());
    }

    #[test]
    fn it_feeds_in_the_cold_and_turns_that_into_rivers_seas_and_life() {
        let mut game = Game::new(3);
        game.glaciers.truncate(1);
        let mut rng = Rng::new(3);
        wander(&mut game, &mut rng, 1000);
        assert!(game.me().mass > 1.5 * params::glacier::START_MASS);
        assert_eq!(
            game.planet.volume() + game.planet.vapour,
            0.0,
            "no water yet"
        );
        // Every drop comes from snow it has taken, and none is lost.
        let snow = game.me().water;
        game.sun = Sun::new(&mut Rng::new(3));
        while game.minute() < 14.0 && !game.is_over() {
            let before = game.me().water;
            wander(&mut game, &mut rng, 1);
            assert!(before.is_finite());
        }
        let (planet, life) = (&game.planet, &game.life);
        let living: usize = (1..=7).map(|s| life.count(s)).sum();
        println!(
            "minute {:.0}: {} wide, {:.0} water in it, sea {} hexagons, {living} alive",
            game.minute(),
            game.me().widths(),
            game.me().water,
            planet.count_sea()
        );
        assert!(snow > 0.0 && planet.count_sea() > 0 && living > 0);
    }

    /// Lays the player's glacier along `side` of another's way, from there back.
    fn lay(game: &mut Game, i: usize, start: Vec3, heading: Vec3, mass: f32) {
        let g = &mut game.glaciers[i];
        let back = |k: usize| (start - heading * (k as f32 * 0.115 * TILE_WIDTH)).normalize();
        (g.pos, g.heading, g.mass, g.water) = (start, heading, mass, 50.0);
        g.trail = (0..500).map(back).collect();
        g.laid = 500;
    }

    #[test]
    fn heads_absorb_and_bodies_are_cut() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let side = at.cross(ahead);
        let on = |k: f32| (at + ahead * k * TILE_WIDTH).normalize();

        // Side on, halfway along.
        lay(&mut game, 0, at, ahead, 100.0);
        lay(&mut game, 1, on(-30.0), side, 60.0);
        game.meet();
        assert!(game.cut > 5.0 && game.dead.len() == 1 && !game.absorbed);
        assert!((game.me().mass - (100.0 - game.cut)).abs() < 1e-3);
        assert!((game.glaciers[1].mass - (60.0 + ABSORBS * game.cut)).abs() < 1e-3);

        // A narrow one cuts a wide one too, but not much mass goes with it.
        lay(&mut game, 0, at, ahead, 500.0);
        game.glaciers[1].mass = 10.0;
        game.meet();
        assert!(game.dead.len() == 2 && game.me().mass == 480.0);

        // Head to head an even match costs the lighter one its tail.
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, on(-1.0), side, 60.0);
        game.cut = 0.0;
        game.meet();
        assert!(
            !game.absorbed && game.cut > 10.0 && (game.me().mass + game.cut - 50.0).abs() < 1e-3
        );

        game.ticks += GRACE;

        // The far heavier one absorbs the other, whoever ran into whom.
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, on(-1.0), side, 100.0);
        game.meet();
        assert!(game.absorbed && game.is_over() && game.glaciers[1].mass == 125.0);
    }

    #[test]
    fn a_stump_too_short_to_cut_survives_an_even_match() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        let (at, ahead) = (game.me().pos, game.me().heading);
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, at, at.cross(ahead), 60.0);
        game.glaciers[0].trail.truncate(20);
        game.meet();
        assert!(game.dead.is_empty() && !game.absorbed);
    }

    #[test]
    fn a_player_who_steers_across_a_rival_cuts_it() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        // A new, narrow player beside a rival's long body, sent straight across it.
        let (at, ahead) = (game.me().pos, game.me().heading);
        let side = at.cross(ahead);
        let there = |x: f32, y: f32| (at + (side * x + ahead * y) * TILE_WIDTH).normalize();
        lay(&mut game, 1, there(25.0, 8.0), side, 60.0);
        game.glaciers[1].course.clear();
        game.select(game.planet.tiles.at(there(0.0, 16.0)));
        for _ in 0..400 {
            game.tick();
            if !game.dead.is_empty() {
                break;
            }
        }
        assert!(game.dead.len() == 1 && game.cut == 0.0 && game.meetings.len() == 1);
        assert!(!game.is_over());
    }

    #[test]
    fn rivals_live_grow_and_meet_and_others_take_their_place() {
        let mut game = Game::new(11);
        let (mut widest, mut gone) = (0, 0);
        while game.minute() < 25.0 {
            game.glaciers[0].mass = 30.0; // whatever happens to the player
            let before: Vec<bool> = game.glaciers.iter().map(Glacier::has_melted).collect();
            game.tick();
            let died = game.glaciers.iter().zip(before).skip(1);
            gone += died.filter(|(g, before)| g.has_melted() && !before).count();
            widest = widest.max(game.glaciers[1..].iter().map(|g| g.widths()).max().unwrap());
        }
        let alive = game.glaciers[1..]
            .iter()
            .filter(|g| !g.has_melted())
            .count();
        println!("{alive} rivals alive, {gone} gone, widest {widest}");
        assert!(alive >= RIVALS / 2 && widest >= 8);
    }
}

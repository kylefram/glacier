//! Game rules for Glacier Simulator. No graphics and no browser code, except in `wasm`.

pub mod climate;
pub mod glacier;
pub mod pickup;
pub mod planet;
pub mod tiles;
#[cfg(target_arch = "wasm32")]
mod wasm;

use std::collections::VecDeque;

use climate::{Climate, History, Sun};
use glacier::{Glacier, Steer};
use pickup::Pickup;
use planet::Planet;
use tiles::Tiles;

/// The rules are written in game seconds, each cut into 30 ticks.
pub const TICKS_PER_SECOND: u32 = 30;
pub const DT: f32 = 1.0 / TICKS_PER_SECOND as f32;
/// Rivers are quick: under a second per hexagon, so the river age takes a minute or two.
const RIVER_TICK: f32 = 0.8 / 30.0;
/// Glaciers are slow: a game second lasts 4 minutes, so players plan a course and come back hours
/// later, and have about a day before the sun ends the planet.
const GLACIER_TICK: f32 = 8.0;
pub const MILLION_YEARS_PER_SECOND: f32 = 20.0;

/// One drop for every 16 hexagons.
const PICKUP_COUNT: usize = 30 * tiles::TILES_PER_SIDE.pow(2) / 16;
/// How many old drops fade each second, for new ones that suit the current climate.
const NEW_DROPS_PER_SECOND: usize = PICKUP_COUNT / 120;

/// Seeded random numbers (SplitMix64), so one seed always gives the same planet.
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

    /// Any hexagon, all equally likely.
    fn hexagon(&mut self, tiles: &Tiles) -> usize {
        loop {
            let tile = (self.unit() * tiles.centres.len() as f32) as usize;
            if !tiles.is_peak(tile) {
                return tile;
            }
        }
    }
}

/// Adds a drop that suits the climate, in the middle of a hexagon that has none.
fn add_drop(pickups: &mut Vec<Pickup>, rng: &mut Rng, climate: &Climate, tiles: &Tiles) {
    let pos = loop {
        let centre = tiles.centres[rng.hexagon(tiles)];
        if pickups.iter().all(|p| p.pos != centre) {
            break centre;
        }
    };
    pickups.push(pickup::spawn(rng, climate, pos));
}

pub struct Game {
    pub planet: Planet,
    pub sun: Sun,
    pub history: History,
    /// The planet's current state, updated every tick.
    pub climate: Climate,
    pub glacier: Glacier,
    pub pickups: Vec<Pickup>,
    /// Every hexagon to cross after the next one, in order.
    pub course: VecDeque<usize>,
    /// Magma has melted the last of the glacier.
    pub melted: bool,
    in_magma: bool,
    rng: Rng,
    start_age: f32,
    ticks: u32,
}

impl Game {
    /// The glacier begins as a droplet in low ground, as the planet's first water gathers.
    pub fn new(seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        let sun = Sun::new(&mut rng);
        let history = History::new(&mut rng, &sun);
        let start_age = history.first_water(&sun);
        let climate = history.climate(&sun, start_age);
        let planet = Planet::new(seed);
        let tiles = &planet.tiles;
        let height = |tile: usize| planet.height_at(tiles.centres[tile]);
        let start = (0..32)
            .map(|_| rng.hexagon(tiles))
            .min_by(|&a, &b| height(a).total_cmp(&height(b)))
            .expect("32 candidates");
        let from = *tiles.neighbours[start]
            .iter()
            .find(|&&t| !tiles.is_peak(t))
            .expect("peaks are never side by side");
        let mut pickups = Vec::new();
        for _ in 0..PICKUP_COUNT {
            add_drop(&mut pickups, &mut rng, &climate, tiles);
        }
        Self {
            pickups,
            glacier: Glacier::new(tiles, from, start),
            course: VecDeque::new(),
            melted: false,
            in_magma: false,
            ticks: 0,
            planet,
            sun,
            history,
            climate,
            rng,
            start_age,
        }
    }

    /// The ice age has come and the river has frozen into a glacier, for good.
    pub fn is_glacier(&self) -> bool {
        self.age() >= self.history.freeze()
    }

    /// How long the current tick takes in real time.
    pub fn real_seconds_per_tick(&self) -> f32 {
        if self.is_glacier() {
            GLACIER_TICK
        } else {
            RIVER_TICK
        }
    }

    /// How much of the river age has passed, 0 to 1.
    pub fn river_age(&self) -> f32 {
        let freeze = self.history.freeze();
        ((self.age() - self.start_age) / (freeze - self.start_age)).min(1.0)
    }

    /// Age of the galaxy in millions of years.
    pub fn age(&self) -> f32 {
        self.start_age + self.ticks as f32 * DT * MILLION_YEARS_PER_SECOND
    }

    /// The expanding sun has consumed the planet.
    pub fn planet_is_dead(&self) -> bool {
        self.age() >= self.sun.lifespan
    }

    /// Whether the glacier is gone, by magma or with its planet.
    pub fn is_over(&self) -> bool {
        self.melted || self.planet_is_dead()
    }

    /// In volcanic ages, high ground runs with magma.
    pub fn is_magma(&self, tile: usize) -> bool {
        let line = self.climate.magma_line();
        line.is_some_and(|line| self.planet.tile_height(tile) > line)
            && !self.planet.tiles.is_peak(tile)
    }

    /// Keeps the drops in step with the climate: the oldest fades and a new one appears.
    fn renew_drops(&mut self) {
        if self.pickups.len() >= PICKUP_COUNT {
            // Never take away a drop the glacier can sense and may be heading for.
            let here = self.glacier.pos;
            let Some(oldest) = self.pickups.iter().position(|p| p.signal(here) <= 0.0) else {
                return;
            };
            self.pickups.remove(oldest);
        }
        add_drop(
            &mut self.pickups,
            &mut self.rng,
            &self.climate,
            &self.planet.tiles,
        );
    }

    /// Adds the straight line to `tile` to the course, or cuts the course back to end there.
    /// Does nothing when no straight line from the end of the course leads to it.
    pub fn select(&mut self, tile: usize) {
        if tile == self.glacier.next_tile(&self.planet.tiles) {
            self.course.clear();
        } else if let Some(i) = self.course.iter().rposition(|&t| t == tile) {
            self.course.truncate(i + 1);
        } else {
            let rays = self.glacier.rays(&self.planet.tiles, &self.course);
            let steps = |ray: &Vec<usize>| ray.iter().position(|&t| t == tile);
            let found = rays.iter().filter_map(|r| Some((steps(r)?, r))).min();
            if let Some((last, ray)) = found {
                self.glacier.queued = None;
                self.course.extend(&ray[..=last]);
            }
        }
    }

    /// Chooses how to leave the next hexagon where that is possible, and cancels the course.
    pub fn steer(&mut self, steer: Steer) {
        self.course.clear();
        self.glacier.queued = Some(steer);
    }

    /// Advances one fixed step and returns what was absorbed, if anything.
    pub fn tick(&mut self) -> Option<Pickup> {
        if self.is_over() {
            return None;
        }
        self.ticks += 1;
        self.climate = self.history.climate(&self.sun, self.age());
        if self.ticks.is_multiple_of(TICKS_PER_SECOND) {
            for _ in 0..NEW_DROPS_PER_SECOND {
                self.renew_drops();
            }
        }
        self.glacier.frozen = self.is_glacier();

        self.glacier.advance(&self.planet, &mut self.course, DT);
        self.glacier
            .erode(&mut self.planet, self.climate.softness(), DT);

        // Each new stretch of magma costs one width, however long the crossing.
        let in_magma = self.is_magma(self.glacier.tile);
        if in_magma && !self.in_magma && !self.glacier.melt() {
            self.melted = true;
            return None;
        }
        self.in_magma = in_magma;

        // At most one per tick; an overlapping second pickup is caught on the next tick.
        let hit = self.pickups.iter().position(|p| self.glacier.touches(p))?;
        let pickup = self.pickups.remove(hit);
        for _ in 0..pickup.size {
            self.glacier.absorb(pickup.kind);
        }
        Some(pickup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pickup::PickupKind;

    /// Plays like a person: takes the first drop on a straight line, or else gets closer to one.
    fn chase_drops(game: &mut Game) {
        let tiles = &game.planet.tiles;
        let gap = |t: usize| {
            let gaps = game
                .pickups
                .iter()
                .map(|p| p.pos.angle_between(tiles.centres[t]));
            gaps.fold(f32::MAX, f32::min)
        };
        let rays = game.glacier.rays(tiles, &game.course);
        let clear =
            |ray: &&Vec<usize>, i: usize| !ray.iter().take(i + 1).any(|&t| game.is_magma(t));
        let on_a_line = (0..30).find_map(|i| {
            let tiles = rays
                .iter()
                .filter(|ray| clear(ray, i))
                .filter_map(|ray| ray.get(i).copied());
            tiles.into_iter().find(|&t| gap(t) < 0.01)
        });
        let safe = |t: &usize| !game.is_magma(*t);
        let first = rays.iter().map(|ray| ray[0]).filter(safe);
        let closest = first.min_by(|&a, &b| gap(a).total_cmp(&gap(b)));
        game.select(on_a_line.or(closest).unwrap_or(rays[0][0]));
    }

    #[test]
    fn same_seed_and_inputs_give_the_same_result() {
        let run = || {
            let mut game = Game::new(7);
            for i in 0..900 {
                if i % 100 == 0 {
                    game.steer([Steer::Straight, Steer::Left, Steer::Right][i / 100 % 3]);
                }
                game.tick();
            }
            (game.glacier.pos, game.glacier.mass, game.planet.heights)
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn rivers_are_quick_and_glaciers_take_hours() {
        for seed in 0..12 {
            let mut game = Game::new(seed);
            let mut river_seconds = 0.0;
            while !game.is_glacier() {
                if game.course.is_empty() {
                    chase_drops(&mut game);
                }
                river_seconds += game.real_seconds_per_tick();
                game.tick();
            }
            let mass = game.glacier.mass;
            assert!(mass > 1.2, "seed {seed} hardly had time to grow: {mass}");
            let ticks_left = (game.sun.lifespan - game.age()) / MILLION_YEARS_PER_SECOND / DT;
            let glacier_seconds = ticks_left * game.real_seconds_per_tick();
            let (minutes, hours) = (river_seconds / 60.0, glacier_seconds / 3600.0);
            println!("seed {seed}: river {minutes:.1} min to mass {mass:.2}, then {hours:.0} h");
            assert!((1.0..2.5).contains(&minutes) && (18.0..40.0).contains(&hours));
        }
    }

    #[test]
    fn drops_follow_the_climate_until_the_sun_ends_the_planet() {
        let mut game = Game::new(4);
        let count = |game: &Game, kind| game.pickups.iter().filter(|p| p.kind == kind).count();
        let first_spores = count(&game, PickupKind::Spore);
        let first_rocks = count(&game, PickupKind::MagneticRock);
        let (mut most_spores, mut most_rocks) = (0, 0);
        while !game.planet_is_dead() {
            game.tick();
            assert!(game.pickups.len() <= PICKUP_COUNT);
            most_spores = most_spores.max(count(&game, PickupKind::Spore));
            most_rocks = most_rocks.max(count(&game, PickupKind::MagneticRock));
        }
        println!("spores {first_spores} to {most_spores}, rocks {first_rocks} to {most_rocks}");
        assert!(most_spores > first_spores * 2 && most_rocks > first_rocks * 2);

        let end = game.glacier.pos;
        game.tick();
        assert_eq!(game.glacier.pos, end, "nothing moves on a dead planet");
    }

    #[test]
    fn a_sensed_drop_never_fades() {
        let mut game = Game::new(4);
        let here = game.glacier.pos;
        game.pickups[0].pos = here;
        for _ in 0..500 {
            game.renew_drops();
            assert_eq!(game.pickups[0].pos, here);
        }
    }

    #[test]
    fn picking_hexagons_extends_the_course_and_picking_it_again_cuts_it() {
        let mut game = Game::new(1);
        let rays = game.glacier.rays(&game.planet.tiles, &game.course);
        let ray = rays.iter().max_by_key(|r| r.len()).unwrap();
        assert!(ray.len() > 4);
        game.select(ray[4]);
        assert_eq!(game.course, &ray[..=4], "the straight line is filled in");
        game.select(ray[1]);
        assert_eq!(game.course, &ray[..=1]);
        let beyond = game.glacier.rays(&game.planet.tiles, &game.course);
        let unreachable = (0..17_282)
            .find(|t| !beyond.iter().flatten().any(|b| b == t) && !game.course.contains(t))
            .unwrap();
        game.select(unreachable);
        assert_eq!(game.course, &ray[..=1], "no route is made up");
        game.steer(Steer::Straight);
        assert!(game.course.is_empty());
    }

    #[test]
    fn careful_glaciers_grow_wide_and_careless_ones_melt() {
        let (mut widest, mut careful, mut careless) = (Vec::new(), 0, 0);
        for seed in 0..16 {
            let mut game = Game::new(seed);
            let mut best = 0;
            while !game.is_over() {
                if game.course.is_empty() {
                    chase_drops(&mut game);
                }
                game.tick();
                best = best.max(game.glacier.widths());
            }
            widest.push(best);
            careful += !game.melted as u32;

            let (mut game, mut rng) = (Game::new(seed), Rng::new(seed));
            while !game.is_over() {
                if game.course.is_empty() {
                    let mut rays = game.glacier.rays(&game.planet.tiles, &game.course);
                    let ray = rays.swap_remove((rng.unit() * rays.len() as f32) as usize);
                    game.select(ray[(rng.unit() * ray.len() as f32) as usize]);
                }
                game.tick();
            }
            careless += !game.melted as u32;
        }
        println!("widest {widest:?}; survived: careful {careful}, at random {careless}");
        assert!(careful > careless);
        assert!(widest.contains(&5) && widest.iter().any(|&w| w < 5));
    }

    #[test]
    fn magma_melts_one_width_per_stretch_and_kills_the_thinnest() {
        let hit = |mass: f32| {
            let mut game = Game::new(2);
            while game.climate.volcanism < 0.9 && !game.planet_is_dead() {
                game.ticks += 10;
                game.climate = game.history.climate(&game.sun, game.age());
            }
            let tile = (0..17_282)
                .find(|&t| game.is_magma(t))
                .expect("magma somewhere");
            let from = game.planet.tiles.neighbours[tile][0];
            game.glacier = Glacier::new(&game.planet.tiles, from, tile);
            (game.glacier.mass, game.glacier.frozen) = (mass, true);
            game.pickups.clear();
            let before = game.glacier.widths();
            game.tick();
            game.tick();
            (before, game.glacier.widths(), game.melted)
        };
        assert_eq!(hit(25.0), (3, 2, false));
        assert!(hit(2.0).2);
    }
}

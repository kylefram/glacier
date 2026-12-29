//! Game rules for Glacier Simulator. No graphics and no browser code, except in `wasm`.

pub mod climate;
pub mod glacier;
pub mod life;
/// Every number that shapes the game, from params.csv.
#[allow(clippy::unnecessary_cast)]
pub mod params {
    include!(concat!(env!("OUT_DIR"), "/params.rs"));
}
use params::BUILD;
pub mod planet;
pub mod tiles;
pub mod traveller;
#[cfg(target_arch = "wasm32")]
mod wasm;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use climate::{Climate, Sun};
use glacier::{Meeting, Steer};
use life::{Life, Prize};
pub use params::game::*;
use planet::Planet;
use tiles::{TILE_WIDTH, Tiles};
use traveller::{MEET_EVERY, Traveller};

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

/// Something that happened between glaciers in the last tick. Rivals are numbered from 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The first absorbed the second, which is gone.
    Absorbed(usize, usize),
    /// The first cut this much mass off the tail of the second.
    TookTail(usize, usize, f32),
    /// Magma melted the last of it.
    Melted(usize),
}

#[derive(Serialize, Deserialize)]
pub struct Game {
    pub planet: Planet,
    pub sun: Sun,
    /// The planet's current state, updated every tick.
    pub climate: Climate,
    /// The player, and then the rivals.
    pub travellers: Vec<Traveller>,
    pub life: Life,
    /// Where an asteroid struck in the last tick, and the size of its crater.
    pub impact: Option<(Vec3, f32)>,
    /// What happened between glaciers in the last tick.
    pub events: Vec<Event>,
    /// The number of the rival that absorbed the player, or 0.
    pub absorbed_by: usize,
    rng: Rng,
    ticks: u32,
}

impl Game {
    /// Everyone begins as a bit of permafrost on high ground near a pole, where it is coldest.
    pub fn new(seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        let sun = Sun::new(&mut rng);
        let climate = sun.climate(sun.start());
        let planet = Planet::new(seed);
        let north = rng.unit() < 0.5;
        let travellers = (0..=RIVALS).map(|i| {
            let pole = if i.is_multiple_of(2) == north {
                Vec3::Y
            } else {
                Vec3::NEG_Y
            };
            let late = rng.between(0.0, HEAD_START) * TICKS_PER_SECOND as f32;
            let born = if i == 0 { 0 } else { late as u32 };
            Traveller::new(
                &mut rng,
                &planet,
                pole,
                if i == 0 { START_NEAR } else { START_FAR },
                born,
            )
        });
        let mut game = Self {
            travellers: travellers.collect(),
            life: Life::default(),
            ticks: 0,
            planet,
            sun,
            climate,
            impact: None,
            events: Vec::new(),
            absorbed_by: 0,
            rng,
        };
        for _ in 0..OLD_CRATERS {
            game.strike();
        }
        game.impact = None;
        game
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

    /// The player.
    pub fn me(&self) -> &Traveller {
        &self.travellers[0]
    }

    /// Those that have set off and are still there, with their numbers.
    pub fn present(&self) -> impl Iterator<Item = (usize, &Traveller)> {
        let all = self.travellers.iter().enumerate();
        all.filter(|(_, t)| t.alive && t.born <= self.ticks)
    }

    /// An asteroid hits somewhere at random, unless a glacier is in the way.
    fn strike(&mut self) {
        let tiles = self.planet.tiles;
        let centre = self.rng.hexagon(tiles);
        let at = tiles.centres[centre];
        let radius = (CRATER.0 * (1.0 - self.rng.unit()).powf(-1.0 / RARITY)).min(CRATER.1);
        let clear = |t: &Traveller| 1.4 * radius * TILE_WIDTH + t.glacier.size();
        let hit = |t: &Traveller| t.glacier.body().any(|p| p.distance(at) < clear(t));
        if self.travellers.iter().any(|t| t.alive && hit(t)) {
            return;
        }
        let prize = if self.rng.unit() < 0.5 {
            Prize::Meteorite
        } else {
            Prize::MagneticRock
        };
        self.planet.strike(
            centre,
            radius,
            CRATER_DEPTH.0 + CRATER_DEPTH.1 * radius,
            self.age(),
        );
        self.life.strike(
            &tiles.within(at, radius * TILE_WIDTH),
            centre,
            prize,
            radius / MIDDLING,
        );
        self.impact = Some((at, radius));
    }

    /// Age of the galaxy in millions of years.
    pub fn age(&self) -> f32 {
        self.sun.start() + self.ticks as f32 * DT * MILLION_YEARS_PER_SECOND
    }

    /// The expanding sun has consumed the planet.
    pub fn planet_is_dead(&self) -> bool {
        self.age() >= self.sun.lifespan
    }

    /// Whether the glacier is gone, by magma, to a rival, or with its planet.
    pub fn is_over(&self) -> bool {
        !self.me().alive || self.planet_is_dead()
    }

    /// Leads the course on from its end to `tile`, the quickest way. Picking a hexagon on the course or
    /// close beside it cuts it back to there instead. Does nothing when there is no way.
    pub fn select(&mut self, tile: usize) {
        let Traveller {
            glacier, course, ..
        } = &mut self.travellers[0];
        let centres = &self.planet.tiles.centres;
        let gap = |t: usize| centres[t].distance(centres[tile]) / TILE_WIDTH;
        // The whole path, which begins with the hexagon it is about to enter.
        let path =
            std::iter::once(glacier.next_tile(self.planet.tiles)).chain(course.iter().copied());
        // Latest first, for where the path crosses itself.
        let mut path: Vec<(usize, f32)> = path.map(gap).enumerate().collect();
        path.reverse();
        let nearest = path.iter().min_by(|a, b| a.1.total_cmp(&b.1));
        let &(steps, off) = nearest.expect("never empty");
        if off <= CUT_WITHIN && steps < course.len() {
            course.truncate(steps);
        } else if let Some(on) = glacier.route(&self.planet, &self.climate, course, tile) {
            glacier.queued = None;
            course.extend(on);
        }
    }

    /// Chooses how to leave the next hexagon where that is possible, and cancels the course.
    pub fn steer(&mut self, steer: Steer) {
        self.travellers[0].course.clear();
        self.travellers[0].glacier.queued = Some(steer);
    }

    /// Everything on the planet that changes by itself, once a second.
    fn turn(&mut self) {
        let turn = self.ticks / TICKS_PER_SECOND;
        for traveller in &mut self.travellers {
            if traveller.alive && traveller.born <= self.ticks {
                traveller.turn(&mut self.planet, &self.climate, turn);
            }
        }
        self.planet.turn(&mut self.rng, &self.climate);
        self.life
            .turn(&mut self.rng, &self.climate, &mut self.planet);
        if self.rng.unit() < STRIKE_CHANCE {
            self.strike();
        }
        // New permafrost takes the place of rivals that are gone, until the sun swells.
        for i in 1..self.travellers.len() {
            if !self.travellers[i].alive
                && self.climate.sun_expansion == 0.0
                && self.rng.unit() < ARRIVALS
            {
                let north = self.rng.unit() < 0.5;
                let pole = if north { Vec3::Y } else { Vec3::NEG_Y };
                let (rng, planet) = (&mut self.rng, &self.planet);
                self.travellers[i] = Traveller::new(rng, planet, pole, START_FAR, self.ticks);
            }
        }
    }

    /// Settles every meeting of one glacier's head with another glacier.
    fn meet(&mut self) {
        for a in 0..self.travellers.len() {
            for b in 0..self.travellers.len() {
                if a == b {
                    continue;
                }
                let pair = self.travellers.get_disjoint_mut([a, b]);
                let [one, other] = pair.expect("two different travellers");
                let here = |t: &Traveller| t.alive && t.born <= self.ticks;
                // At first everyone is too small to harm anyone: the planet is enough of an enemy.
                let grown = |t: &Traveller| t.glacier.widths() >= FIGHTS_AT;
                if !(here(one) && here(other)) || !(grown(one) || grown(other)) {
                    continue;
                }
                let before = one.glacier.mass;
                let event = match one.glacier.meet(&mut other.glacier) {
                    Meeting::Missed => continue,
                    Meeting::Absorbed => {
                        other.alive = false;
                        Event::Absorbed(a, b)
                    }
                    Meeting::WasAbsorbed => {
                        one.alive = false;
                        Event::Absorbed(b, a)
                    }
                    Meeting::TookTail => Event::TookTail(a, b, one.glacier.mass - before),
                };
                if let Event::Absorbed(winner, 0) = event {
                    self.absorbed_by = winner;
                }
                self.events.push(event);
            }
        }
    }

    /// Advances one fixed step and returns what the player absorbed, if anything, with its power.
    pub fn tick(&mut self) -> Vec<(Prize, f32)> {
        self.impact = None;
        self.events.clear();
        if self.is_over() {
            return Vec::new();
        }
        self.ticks += 1;
        self.climate = self.sun.climate(self.age());
        if self.ticks.is_multiple_of(TICKS_PER_SECOND) {
            self.turn();
        }
        let heads: Vec<(usize, (Vec3, f32))> = self
            .present()
            .map(|(i, t)| (i, (t.glacier.pos, t.glacier.mass)))
            .collect();
        let mut mine = Vec::new();
        for (i, traveller) in self.travellers.iter_mut().enumerate() {
            if !traveller.alive || traveller.born > self.ticks {
                continue;
            }
            if i > 0 {
                traveller.think(
                    &mut self.rng,
                    &self.planet,
                    &self.life,
                    &self.climate,
                    heads.iter().filter(|h| h.0 != i).map(|h| h.1),
                );
            }
            let (planet, life) = (&mut self.planet, &mut self.life);
            let won = traveller.travel(planet, life, &self.climate, self.ticks);
            if !traveller.alive {
                self.events.push(Event::Melted(i));
            } else if i == 0 {
                mine = won;
            }
        }
        if self.ticks.is_multiple_of(MEET_EVERY) {
            self.meet();
        }
        mine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glacier::Glacier;
    use planet::Cover;

    /// Plays like a person: goes for the first thing worth absorbing on a straight line, or else
    /// heads for whatever it senses most strongly.
    fn hunt(game: &mut Game) {
        let tiles = game.planet.tiles;
        let rays = game.travellers[0]
            .glacier
            .rays(&game.planet, &game.travellers[0].course);
        let bad = |t: usize| game.planet.magma[t] > 0.0 || game.planet.is_sea(&game.climate, t);
        let clear = |ray: &&Vec<usize>, i: usize| !ray[..=i].iter().any(|&t| bad(t));
        let on_a_line = (0..30).find_map(|i| {
            let mut rays = rays.iter().filter(|ray| ray.len() > i && clear(ray, i));
            rays.find(|ray| !game.life.is_empty(ray[i]))
                .map(|ray| ray[i])
        });
        let sensed = game
            .life
            .sightings(&game.planet, game.travellers[0].glacier.pos);
        let strongest = sensed
            .filter(|s| s.signal > 0.0)
            .max_by(|a, b| a.signal.total_cmp(&b.signal));
        let first = rays.iter().map(|ray| ray[0]).filter(|&t| !bad(t));
        let toward = strongest.map_or(game.travellers[0].glacier.heading, |s| s.at);
        let gap = |t: usize| tiles.centres[t].distance(toward);
        let closest = first.min_by(|&a, &b| gap(a).total_cmp(&gap(b)));
        game.select(on_a_line.or(closest).unwrap_or(rays[0][0]));
    }

    #[test]
    fn same_seed_and_inputs_give_the_same_result() {
        let run = || {
            let mut game = Game::new(7);
            for i in 0..4_000 {
                if i % 100 == 0 {
                    game.steer([Steer::Straight, Steer::Left, Steer::Right][i / 100 % 3]);
                }
                game.tick();
            }
            let planet = game.planet;
            (
                game.travellers[0].glacier.pos,
                game.travellers[0].glacier.mass,
                planet.heights,
                planet.water,
            )
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn a_restored_game_carries_on_exactly_the_same() {
        let mut game = Game::new(3);
        (0..9_000).for_each(|_| drop(game.tick()));
        let snapshot = game.snapshot();
        println!("{:.1} MB", snapshot.len() as f32 / 1e6);
        let mut again = Game::restore(&snapshot).unwrap();
        for game in [&mut game, &mut again] {
            (0..3_000).for_each(|_| drop(game.tick()));
        }
        assert!(game.snapshot() == again.snapshot());
        let mut other = snapshot;
        other[0] ^= 1;
        assert!(Game::restore(&other).is_none(), "made by different rules");
        assert!(Game::restore(&[]).is_none());
    }

    #[test]
    fn a_planet_lasts_about_an_hour_and_has_no_water_until_it_cools() {
        for seed in 0..12 {
            let mut game = Game::new(seed);
            let ticks = game.sun.lifespan - game.age();
            let minutes = ticks / MILLION_YEARS_PER_SECOND / DT * REAL_SECONDS_PER_TICK / 60.0;
            let mut dry = 0.0;
            while !game.climate.has_water() {
                game.tick();
                let dry_still = !game.climate.has_water();
                assert!(!dry_still || game.planet.count_water() + game.me().sprouts() == 0);
                assert!(game.life.patches.is_empty(), "nothing lives without water");
                dry += REAL_SECONDS_PER_TICK / 60.0;
            }
            assert!(
                game.me().alive,
                "seed {seed}: permafrost lasts at the poles"
            );
            (0..3_000).for_each(|_| drop(game.tick()));
            println!(
                "seed {seed}: {minutes:.0} min, dry for {dry:.1}, then {} hexagons of water",
                game.planet.count_water()
            );
            assert!((60.0..100.0).contains(&minutes) && (0.5..4.0).contains(&dry));
            assert!(game.planet.count_water() > 20);
        }
    }

    #[test]
    fn planets_begin_as_bare_rock_and_nothing_moves_once_they_die() {
        let mut game = Game::new(4);
        let (planet, climate) = (&game.planet, &game.climate);
        let bare = |t| matches!(planet.cover(climate, t), Cover::Rock | Cover::Peak);
        assert!((0..tiles::TILE_COUNT).all(bare), "no water, snow or magma");
        assert!(
            game.travellers[0].glacier.pos.y.abs() > 0.97,
            "it starts at a pole"
        );
        assert!(game.life.patches.is_empty() && game.life.rocks.len() > 90);
        while !game.is_over() {
            game.tick();
        }
        let end = game.travellers[0].glacier.pos;
        game.tick();
        assert_eq!(game.travellers[0].glacier.pos, end);
    }

    #[test]
    fn large_impacts_are_rare_and_leave_stronger_rocks() {
        let game = Game::new(3);
        let mut powers: Vec<f32> = game.life.rocks.iter().map(|r| r.power).collect();
        powers.sort_by(f32::total_cmp);
        let share =
            |low: f32| powers.iter().filter(|&&p| p >= low).count() as f32 / powers.len() as f32;
        println!(
            "half are over {:.2}, {:.3} over 1, {:.3} over 2",
            powers[powers.len() / 2],
            share(1.0),
            share(2.0)
        );
        assert!((0.1..0.3).contains(&share(1.0)) && (0.02..0.12).contains(&share(2.0)));
        let [weak, strong] = [0.4, 3.0].map(|power| Prize::Meteorite.effect(power));
        assert!(strong.mass > 5.0 * weak.mass && strong.speed > weak.speed);
    }

    #[test]
    fn picking_a_hexagon_leads_the_course_on_and_picking_beside_it_cuts_it() {
        let mut game = Game::new(1);
        let tiles = game.planet.tiles;
        let here = game.me().glacier.pos;
        let side = here.any_orthonormal_vector();
        let pick = |x: f32, y: f32| tiles.at((here + side * x + here.cross(side) * y).normalize());
        let (far, further) = (pick(0.2, 0.0), pick(0.2, 0.2));
        game.select(far);
        let first = game.me().course.clone();
        assert!(first.len() > 30 && first.back() == Some(&far));
        game.select(further);
        let both = game.me().course.clone();
        assert!(both.len() > first.len() + 30 && both.back() == Some(&further));
        assert!(
            both.iter().zip(&first).all(|(a, b)| a == b),
            "it goes on from the end"
        );

        // Just beyond the end is not beside the path.
        let ahead = game.me().glacier.rays(&game.planet, &both)[0][0];
        game.select(ahead);
        assert_eq!(game.me().course.back(), Some(&ahead));

        game.select(both[20]);
        assert_eq!(game.me().course.len(), 21);
        let on_it = |t: &usize| both.contains(t);
        let beside = tiles.neighbours[both[9]]
            .iter()
            .find(|t| !on_it(t))
            .unwrap();
        game.select(*beside);
        assert!((8..=12).contains(&game.me().course.len()));

        let before = game.me().course.clone();
        let peak = (0..).find(|&t| tiles.is_peak(t)).unwrap();
        game.select(peak);
        assert_eq!(game.me().course, before, "there is no way onto a peak");
        let next = game.me().glacier.next_tile(tiles);
        game.select(next);
        assert!(game.me().course.is_empty());
    }

    /// A whole life, with or without rivals, picking the way with `hunt` or at random. Returns the
    /// game at its end and the greatest width reached.
    fn live(seed: u32, rivals: bool, careful: bool) -> (Game, usize) {
        let (mut game, mut rng, mut widest) = (Game::new(seed), Rng::new(seed), 0);
        if !rivals {
            game.travellers.truncate(1);
        }
        while !game.is_over() {
            if game.me().course.is_empty() {
                if careful {
                    hunt(&mut game);
                } else {
                    let me = game.me();
                    let mut rays = me.glacier.rays(&game.planet, &me.course);
                    let ray = rays.swap_remove((rng.unit() * rays.len() as f32) as usize);
                    // Not by `select`, which would keep clear of magma.
                    let steps = 1 + (rng.unit() * ray.len() as f32) as usize;
                    game.travellers[0].course = ray[..steps.min(ray.len())].to_vec().into();
                }
            }
            game.tick();
            widest = widest.max(game.me().glacier.widths());
        }
        (game, widest)
    }

    /// Lives on several planets at the same time.
    fn lives(rivals: bool, careful: bool) -> Vec<(Game, usize)> {
        std::thread::scope(|scope| {
            let lives: Vec<_> = (0..8)
                .map(|seed| scope.spawn(move || live(seed, rivals, careful)))
                .collect();
            lives.into_iter().map(|l| l.join().unwrap()).collect()
        })
    }

    #[test]
    fn some_glaciers_grow_wide_when_alone() {
        let lives = lives(false, true);
        let widest: Vec<usize> = lives.iter().map(|l| l.1).collect();
        let alive = lives.iter().filter(|l| l.0.me().alive).count();
        for (game, _) in &lives {
            println!(
                "mass {:.1} at {:.0}%",
                game.me().glacier.mass,
                100.0 * game.age() / game.sun.lifespan
            );
        }
        println!("alone: {alive} of 8 lived, widest {widest:?}");
        // `hunt` never looks at the thermometer, so heat takes many. `examples/play.rs` has players
        // who do.
        assert!((2..=7).contains(&alive) && widest.iter().any(|&w| w >= 5));
    }

    #[test]
    fn the_environment_kills_careless_glaciers_early() {
        let lives = lives(false, false);
        let share = |game: &Game| (game.age() - game.sun.start()) / game.sun.lifespan;
        let ends: Vec<f32> = lives.iter().map(|l| share(&l.0)).collect();
        println!("careless and alone, gone after this share of the planet's life: {ends:.2?}");
        assert!(ends.iter().filter(|&&end| end < 0.4).count() >= 3);
        assert!(ends.iter().filter(|&&end| end < 0.95).count() >= 6);
    }

    #[test]
    fn rivals_are_a_danger_but_not_a_certain_end() {
        let lives = lives(true, true);
        for (game, widest) in &lives {
            let left = (game.sun.lifespan - game.age()) / (game.sun.lifespan - game.sun.start());
            println!(
                "alive {}, absorbed by {}, {:.0}% of the time left, widest {widest}, {} rivals left",
                game.me().alive,
                game.absorbed_by,
                left * 100.0,
                game.present().filter(|p| p.0 > 0).count()
            );
        }
        // `hunt` heeds neither heat nor stronger glaciers, so few or none see the end.
        let late =
            |game: &Game| (game.age() - game.sun.start()) / (game.sun.lifespan - game.sun.start());
        let long = lives.iter().filter(|l| late(&l.0) > 0.6).count();
        let alive = lives.iter().filter(|l| l.0.me().alive).count();
        assert!(
            long >= 2 && alive <= 6,
            "{long} of 8 lived long, {alive} to the end"
        );
    }

    #[test]
    fn magma_melts_one_width_per_stretch_and_kills_the_thinnest() {
        let hit = |mass: f32| {
            let mut game = Game::new(2);
            game.ticks = 12_000;
            for _ in 0..30 {
                game.planet.turn(&mut game.rng, &game.climate);
            }
            let hot = |&t: &usize| game.planet.magma[t] > 1.0;
            let tile = (0..tiles::TILE_COUNT).find(hot).expect("magma somewhere");
            let from = game.planet.tiles.neighbours[tile][0];
            game.travellers[0].glacier = Glacier::new(game.planet.tiles, from, tile);
            game.travellers[0].glacier.mass = mass;
            game.life = Life::default();
            let before = game.travellers[0].glacier.widths();
            game.tick();
            game.tick();
            (
                before,
                game.travellers[0].glacier.widths(),
                !game.me().alive,
            )
        };
        assert_eq!(hit(60.0), (3, 2, false));
        assert!(hit(2.0).2);
    }

    #[test]
    fn magma_never_comes_within_four_hexagons_of_a_glacier() {
        let mut appeared = 0;
        for seed in 0..2 {
            let mut game = Game::new(seed);
            game.travellers[0].glacier.mass = 25.0;
            while !game.is_over() {
                if game.travellers[0].course.is_empty() {
                    hunt(&mut game);
                }
                let turn = (game.ticks + 1).is_multiple_of(TICKS_PER_SECOND);
                let before = turn.then(|| game.planet.magma.clone());
                let reach = game.travellers[0].glacier.size() + 4.0 * TILE_WIDTH;
                let mut body: Vec<Vec3> = game.travellers[0]
                    .glacier
                    .trail
                    .iter()
                    .copied()
                    .step_by(4)
                    .collect();
                body.push(game.travellers[0].glacier.pos);
                game.tick();
                let Some(before) = before else {
                    continue;
                };
                for tile in 0..tiles::TILE_COUNT {
                    if game.planet.magma[tile] > 0.0 && before[tile] == 0.0 {
                        appeared += 1;
                        let centre = game.planet.tiles.centres[tile];
                        let gap = body.iter().map(|p| p.distance(centre)).fold(9.0, f32::min);
                        let steps = (gap - game.me().glacier.size()) / TILE_WIDTH;
                        assert!(
                            gap > reach,
                            "{steps} hexagons, speed {}, {} deep, tick {}, back {:?}",
                            game.me().glacier.speed / TILE_WIDTH,
                            game.planet.magma[tile],
                            game.ticks,
                            body.iter().position(|p| p.distance(centre) == gap)
                        );
                    }
                }
            }
        }
        assert!(appeared > 1000);
    }

    #[test]
    fn heads_that_meet_leave_one_glacier() {
        let clash = |mine: f32, theirs: f32| {
            let mut game = Game::new(5);
            game.travellers.truncate(2);
            let (tile, from) = (
                game.me().glacier.tile,
                game.me().glacier.next_tile(game.planet.tiles),
            );
            game.travellers[1] = Traveller::at(Glacier::new(game.planet.tiles, from, tile), 0);
            game.travellers[0].glacier.mass = mine;
            game.travellers[1].glacier.mass = theirs;
            let mut events = Vec::new();
            for _ in 0..60 {
                game.tick();
                events.extend(game.events.clone());
            }
            (events, game.is_over())
        };
        assert_eq!(clash(25.0, 3.0), (vec![Event::Absorbed(0, 1)], false));
        assert_eq!(clash(3.0, 25.0), (vec![Event::Absorbed(1, 0)], true));
        assert_eq!(clash(5.0, 3.0), (vec![], false), "too small to fight");
    }

    #[test]
    fn rivals_set_off_with_the_player_and_live_full_lives() {
        let (mut left, mut grown) = (0, 0);
        for seed in 0..3 {
            let mut game = Game::new(seed);
            assert!(game.travellers.iter().all(|t| t.born <= 240 && t.alive));
            // The player stays away.
            game.travellers[0].born = u32::MAX;
            let (mut masses, mut meetings) = ([0.0_f32; RIVALS + 1], [0; 3]);
            let (mut greened, mut civil) = (vec![false; tiles::TILE_COUNT], [0; 4]);
            let clock = std::time::Instant::now();
            while !game.is_over() {
                game.tick();
                if game.ticks.is_multiple_of(9_000) {
                    let soil = game.planet.soil.iter().zip(&mut greened);
                    soil.for_each(|(soil, green)| *green |= *soil >= 1.0);
                    let mut now = [0; 4];
                    for patch in &game.life.patches {
                        now[patch.prize as usize - 2] += 1;
                    }
                    println!(
                        "{:.0}%: {} rivals, widths {:?}, {} alive",
                        100.0 * game.age() / game.sun.lifespan,
                        game.present().count(),
                        game.present()
                            .map(|t| t.1.glacier.widths())
                            .collect::<Vec<_>>(),
                        game.life.count_living()
                    );
                    civil = [0, 1, 2, 3].map(|i| civil[i].max(now[i]));
                }
                for (i, t) in game.present() {
                    masses[i] = masses[i].max(t.glacier.mass);
                }
                for event in &game.events {
                    meetings[match event {
                        Event::Absorbed(..) => 0,
                        Event::TookTail(..) => 1,
                        Event::Melted(_) => 2,
                    }] += 1;
                }
            }
            let tiles = game.planet.tiles;
            let tropics = (0..tiles::TILE_COUNT).filter(|&t| tiles.centres[t].y.abs() < 0.3);
            let (belt, green) = (
                tropics.clone().count(),
                tropics.filter(|&t| greened[t]).count(),
            );
            println!(
                "{:.0}% of the equator has lived, civilizations {civil:?}",
                100.0 * green as f32 / belt as f32
            );
            assert!(green * 5 > belt * 2 && civil[3] > 0, "{green} of {belt}");
            println!(
                "seed {seed}: {} left, most mass {masses:.0?}, absorbed, tails, melted {meetings:?}, {:.1} s",
                game.present().count(),
                clock.elapsed().as_secs_f32()
            );
            left += game.present().count();
            grown += masses.iter().filter(|&&m| m >= 10.0).count();
        }
        assert!(left < 3 * RIVALS && grown > 6);
    }
}

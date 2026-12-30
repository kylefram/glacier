//! Game rules for Glacier Simulator. No graphics and no browser code, except in `wasm`.

pub mod climate;
pub mod glacier;
pub mod life;
pub mod net;
pub mod pack;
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
use glacier::{DeadIce, Glacier, Steer};
use glam::Vec3;
use life::{LOOKS_EVERY, Life};
use pack::exact::squared;
use params::BUILD;
use params::food::{FRESH_SNOW, HERD, ICE, LIFE};
pub use params::game::*;
use params::glacier::MAGMA_BURNS;
use params::planet::{CRATER, ICE_CUTS, METEORS};
use planet::Planet;
use serde::{Deserialize, Serialize};
use tiles::TILE_WIDTH;

/// The rules are written in game seconds, each cut into ticks. One game second is a turn.
pub const TICKS_PER_SECOND: u32 = 30;
pub const DT: f32 = 1.0 / TICKS_PER_SECOND as f32;
/// Planet seconds for each tick. Changing this upsets the balance; change PACE instead.
pub const REAL_SECONDS_PER_TICK: f32 = 0.08;
/// Planet minutes in a turn.
pub const MINUTES_PER_TURN: f32 = REAL_SECONDS_PER_TICK / DT / 60.0;

/// Mass of the permafrost that sets out.
pub const START_MASS: f32 = 1.0;
/// Least distance from any other glacier at the start.
const START_APART: f32 = 0.2;
/// A path longer than this gives way to the arrow keys.
const QUICK_TURNS: usize = 2;
/// Picking a hexagon this close to the path, in hexagons, cuts the path back to there.
const CUT_WITHIN: f32 = 2.1;
/// Ticks between clearing the ground around the heads.
const SWEEP_EVERY: u32 = 3;
/// Ticks in which a glacier that has lost its tail head to head cannot be hit there again.
const GRACE: u32 = 90;
/// Ticks between the choices of a rival, and the longest path it picks at once, in hexagons.
const THINKS_EVERY: u32 = 25;
const FORESIGHT: usize = 45;
/// How far each rival may be from the aggression of its world, up or down.
const AGGRESSION_VARIES: f32 = 0.25;
/// Planets calm down over this many times YOUNG, until meteors are rare.
const CALM: f32 = 3.0;
/// Share of the meteors that come down near a glacier, and how near, in planet radii.
const METEORS_NEAR: f32 = 0.5;
const METEORS_SIGHT: f32 = 0.4;

/// FNV-1a, over the packed form.
fn hash(what: &impl Serialize) -> u32 {
    let plain = postcard::to_stdvec(what).expect("plain numbers and lists");
    let mix = |hash: u32, byte: &u8| (hash ^ *byte as u32).wrapping_mul(16_777_619);
    plain.iter().fold(2_166_136_261, mix)
}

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

/// Permafrost up to `off` from a pole, about to set out away from it. None if there seems to be no room.
fn set_out(
    rng: &mut Rng,
    planet: &Planet,
    pole: Vec3,
    off: f32,
    others: &[Glacier],
    slot: usize,
) -> Option<Glacier> {
    let tiles = planet.tiles;
    let mut aside = || rng.between(-off, off);
    let mut free = (0..1000).filter_map(|_| {
        let tile = tiles.at((pole + Vec3::new(aside(), 0.0, aside())).normalize());
        let near = |g: &Glacier| g.pos.distance(tiles.centres[tile]) < START_APART;
        let free = !tiles.is_peak(tile)
            && !tiles.ring(tile).any(|t| tiles.is_peak(t))
            && !planet.under_ice(tile)
            && !others.iter().any(|g| !g.has_melted() && near(g));
        free.then_some(tile)
    });
    let tile = free.next()?;
    let from = tiles.ring(tile).max_by(|&a, &b| {
        let near = |t: usize| tiles.centres[t].dot(pole);
        near(a).total_cmp(&near(b))
    });
    let laid = others.get(slot).map_or(0, |before| before.laid);
    Some(Glacier::new(tiles, from?, tile, slot as u8, laid))
}

/// What sets a planet and its sun apart from the normal ones. Multiples of the numbers in params.csv,
/// but for the warmth, which is added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct World {
    /// Of the sun, which a whole galaxy shares: how long it lives, how far the heat swings, and how long
    /// each swing takes.
    pub life: f32,
    pub swings: f32,
    pub gaps: f32,
    /// Of the planet alone.
    pub pace: f32,
    pub rivals: f32,
    pub warmth: f32,
    pub rifts: f32,
    pub meteors: f32,
    /// Levels of the lowest and the highest ground when the planet is new.
    pub lowest: f32,
    pub highest: f32,
    /// How aggressive rivals are on average, from 0 to 1.
    pub aggression: f32,
}

impl World {
    fn temper(&self, rng: &mut Rng) -> f32 {
        let off = rng.between(-AGGRESSION_VARIES, AGGRESSION_VARIES);
        (self.aggression + off).clamp(0.0, 1.0)
    }
}

impl Default for World {
    fn default() -> Self {
        let highest = planet::LEVELS;
        Self::from([1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, highest, 0.5])
    }
}

impl From<[f32; 11]> for World {
    fn from(numbers: [f32; 11]) -> Self {
        let [life, swings, gaps, pace, rivals, warmth, rifts, ..] = numbers;
        let [.., meteors, lowest, highest, aggression] = numbers;
        Self {
            life,
            swings,
            gaps,
            pace,
            rivals,
            warmth,
            rifts,
            meteors,
            lowest,
            highest,
            aggression,
        }
    }
}

/// Everything that a person can tell the game: 1 to 4 bytes once packed. The same orders at the same ticks
/// give exactly the same planet, so they are all that has to be saved, or sent to others.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Order {
    /// Leads the path on to a hexagon, or cuts it back.
    Select(u32),
    Steer(Steer),
    /// Takes the glacier off the planet. Its ice stays behind.
    Leave,
    /// Sets out anew, this many hexagons wide.
    SetOut(u16),
}

/// What happened in the last tick, to show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Two glaciers ran into each other, and whether one was absorbed, not just cut.
    Met { at: Vec3, absorbed: bool },
    /// The glacier in a slot lost this much with a cut tail.
    Cut { slot: usize, mass: f32 },
    /// It took a meteorite, which gives speed or else width.
    Rock { slot: usize, speeds: bool },
    /// It ate the last of a mega-city, which opened a portal.
    Opened { slot: usize },
    /// A meteor struck, and the radius of its crater in hexagons.
    Impact { at: Vec3, radius: f32 },
}

#[derive(Serialize, Deserialize)]
pub struct Game {
    pub world: World,
    pub planet: Planet,
    pub life: Life,
    pub sun: Sun,
    /// The planet's current state, updated every tick.
    pub climate: Climate,
    /// Each in its slot. People have the first one and those after the rivals. Those that have died stay
    /// until others take their place.
    pub glaciers: Vec<Glacier>,
    /// Tails that were cut off and have not thawed yet.
    pub dead: Vec<DeadIce>,
    #[serde(skip)]
    pub events: Vec<Event>,
    rng: Rng,
    ticks: u32,
}

impl Game {
    pub fn new(seed: u32) -> Self {
        Self::on(World::default(), seed, 1.0)
    }

    /// A new game on the planet that belongs to this seed, with a glacier this many hexagons wide.
    pub fn on(world: World, seed: u32, width: f32) -> Self {
        let mut rng = Rng::new(seed);
        let sun = Sun::new(&mut rng, &world);
        let mut planet = Planet::between(seed, world.lowest, world.highest);
        planet.restless = world.rifts;
        planet.first_snow(&mut rng);
        let pole = if rng.unit() < 0.5 {
            Vec3::Y
        } else {
            Vec3::NEG_Y
        };
        let mut glaciers = vec![set_out(&mut rng, &planet, pole, START.0, &[], 0).expect("room")];
        glaciers[0].arrive(width);
        for slot in 1..=(RIVALS as f32 * world.rivals).round() as usize {
            let pole = if slot % 2 == 1 { pole } else { -pole };
            let rival = set_out(&mut rng, &planet, pole, START.1, &glaciers, slot);
            glaciers.push(rival.expect("room"));
            glaciers[slot].aggression = Some(world.temper(&mut rng));
        }
        for glacier in &mut glaciers {
            glacier.settle(&mut planet);
        }
        Self {
            world,
            glaciers,
            climate: sun.climate(0.0),
            life: Life::default(),
            planet,
            sun,
            dead: Vec::new(),
            events: Vec::new(),
            rng,
            ticks: 0,
        }
    }

    /// Real seconds that each tick takes at the pace of this world.
    pub fn real_seconds_per_tick(&self) -> f32 {
        REAL_SECONDS_PER_TICK / (PACE * self.world.pace)
    }

    /// Whether a glacier is close enough to an open portal to go through.
    pub fn is_at_portal(&self, slot: usize) -> bool {
        let (centres, glacier) = (&self.planet.tiles.centres, &self.glaciers[slot]);
        let reach = glacier.size() + 1.5 * TILE_WIDTH;
        let near = |&t: &u32| centres[t as usize].distance(glacier.pos) < reach;
        !glacier.has_melted() && self.planet.portals.iter().any(near)
    }

    /// The glacier in the first slot, which is the player's on a planet of their own.
    pub fn me(&self) -> &Glacier {
        &self.glaciers[0]
    }

    /// Everything about the game, to carry on from later. What the seed or the rest tells is left out.
    pub fn snapshot(&self) -> Vec<u8> {
        let plain = postcard::to_stdvec(self).expect("plain numbers and lists");
        let mut packed = BUILD.to_le_bytes().to_vec();
        packed.extend(miniz_oxide::deflate::compress_to_vec(&plain, 3));
        packed
    }

    /// A number that two copies of a planet only share when they are the same in every bit.
    pub fn fingerprint(&self) -> u32 {
        hash(self)
    }

    /// Carries on from a snapshot. None if it is damaged, or made by different rules.
    pub fn restore(snapshot: &[u8]) -> Option<Self> {
        let (build, packed) = snapshot.split_first_chunk()?;
        if u64::from_le_bytes(*build) != BUILD {
            return None;
        }
        let plain = miniz_oxide::inflate::decompress_to_vec_with_limit(packed, 1 << 27).ok()?;
        let mut game: Self = postcard::from_bytes(&plain).ok()?;
        if !game.planet.is_whole() {
            return None;
        }
        game.planet.complete(&game.climate);
        // Each hexagon knows whose ice lies on it, newest first along each body.
        let ice = game.planet.ice.iter().enumerate();
        let mut ice: Vec<_> = ice.filter(|(_, frost)| frost.is_ice()).collect();
        ice.sort_by_key(|(_, frost)| std::cmp::Reverse(frost.at()));
        for (tile, &frost) in ice {
            let living = game.glaciers.get_mut(frost.slot() as usize);
            if let Some(glacier) = living.filter(|g| g.holds(frost).is_some()) {
                glacier.ice.push_back((tile as u32, frost));
            } else if let Some(dead) = game.dead.iter_mut().find(|d| d.holds(frost)) {
                dead.ice.push_back((tile as u32, frost));
            }
        }
        Some(game)
    }

    /// Does what the person in a slot asks. Slots that nobody had yet begin with setting out.
    pub fn obey(&mut self, slot: usize, order: Order) {
        match order {
            Order::SetOut(width) => self.set_out_again(slot, width),
            _ if self.is_over(slot) => {}
            Order::Select(tile) if (tile as usize) < tiles::TILE_COUNT => {
                self.select(slot, tile as usize)
            }
            Order::Select(_) => {}
            Order::Steer(steer) => self.steer(slot, steer),
            Order::Leave => self.leave_planet(slot),
        }
    }

    /// A slot for one more person: one whose person has gone, as `taken` tells, or a new one. None if the
    /// planet is full.
    pub fn free_slot(&self, taken: impl Fn(usize) -> bool) -> Option<usize> {
        let person = |&slot: &usize| match self.glaciers.get(slot) {
            Some(glacier) => glacier.aggression.is_none() && glacier.has_melted(),
            None => true,
        };
        (0..pack::SLOTS).filter(person).find(|&slot| !taken(slot))
    }

    /// Minutes on the clock of the planet. It never stops for a glacier, only when the sun dies.
    pub fn minute(&self) -> f32 {
        self.ticks as f32 * REAL_SECONDS_PER_TICK / 60.0
    }

    /// The sun has burnt the planet.
    pub fn planet_is_dead(&self) -> bool {
        self.minute() >= self.sun.life
    }

    /// Whether the person in a slot has no glacier here any more.
    pub fn is_over(&self, slot: usize) -> bool {
        let gone = self.glaciers.get(slot).is_none_or(Glacier::has_melted);
        gone || self.planet_is_dead()
    }

    pub fn ticks(&self) -> u32 {
        self.ticks
    }

    /// Turns at the next hexagon, or goes straight on from there. Quick turns follow one another, but
    /// anything longer that was planned is dropped.
    fn steer(&mut self, slot: usize, steer: Steer) {
        let tiles = self.planet.tiles;
        let me = &mut self.glaciers[slot];
        if steer == Steer::Straight || me.course.len() > QUICK_TURNS {
            me.course.clear();
        }
        let (from, tile) = me.at_end(tiles);
        let to = tiles.exit(from, tile, steer);
        if steer != Steer::Straight && !tiles.is_peak(to) {
            me.course.push_back(to as u32);
        }
    }

    /// Leads the course on from its end to `tile`, the most direct way. Picking a hexagon on the course or
    /// close beside it cuts it back to there instead. Does nothing when there is no way.
    pub fn select(&mut self, slot: usize, mut tile: usize) {
        let me = &self.glaciers[slot];
        if self.planet.portals.contains(&(tile as u32)) {
            // As far as the ground beside it.
            let centres = &self.planet.tiles.centres;
            let away = |&t: &usize| centres[t].distance(me.pos);
            let ring = self.planet.tiles.ring(tile);
            tile = ring
                .min_by(|a, b| away(a).total_cmp(&away(b)))
                .unwrap_or(tile);
        }
        let centres = &self.planet.tiles.centres;
        let gap = |t: usize| centres[t].distance(centres[tile]) / TILE_WIDTH;
        // The whole path, which begins with the hexagon it is about to enter.
        // Latest first, for where the path crosses itself.
        let path = me.path(self.planet.tiles);
        let mut path: Vec<(usize, f32)> = path.map(gap).enumerate().collect();
        path.reverse();
        let nearest = path.iter().min_by(|a, b| a.1.total_cmp(&b.1));
        let &(steps, off) = nearest.expect("never empty");
        if off <= CUT_WITHIN && steps < me.course.len() {
            self.glaciers[slot].course.truncate(steps);
        } else if let Some(on) = me.route(&self.planet, &self.climate, tile, true) {
            self.glaciers[slot].course.extend(on);
        }
    }

    /// The glacier in a slot leaves the planet, if it is still there. Its ice stays behind.
    fn leave_planet(&mut self, slot: usize) {
        let dead = self.glaciers[slot].bury();
        self.leave(dead);
    }

    /// A person sets out on the planet as it is by now, this many hexagons wide.
    fn set_out_again(&mut self, slot: usize, width: u16) {
        if slot > self.glaciers.len() || slot >= pack::SLOTS {
            return;
        }
        if slot < self.glaciers.len() {
            self.leave_planet(slot);
        }
        // Further from the pole if it is crowded there.
        let pole = self.any_pole();
        let (rng, planet, others) = (&mut self.rng, &self.planet, &self.glaciers);
        let mut around = [START.0, START.1, 1.0].into_iter();
        let mut try_out = |off| set_out(rng, planet, pole, off, others, slot);
        if let Some(mut glacier) = around.find_map(&mut try_out) {
            glacier.arrive(width as f32);
            glacier.settle(&mut self.planet);
            if slot < self.glaciers.len() {
                self.glaciers[slot] = glacier;
            } else {
                self.glaciers.push(glacier);
            }
        }
    }

    fn any_pole(&mut self) -> Vec3 {
        if self.rng.unit() < 0.5 {
            Vec3::Y
        } else {
            Vec3::NEG_Y
        }
    }

    /// Advances one fixed step. The planet goes on whether or not anyone is there.
    pub fn tick(&mut self) {
        if self.planet_is_dead() {
            return;
        }
        self.ticks += 1;
        self.events.clear();
        self.climate = self.sun.climate(self.minute());
        if self.ticks.is_multiple_of(TICKS_PER_SECOND) {
            self.turn();
        }
        self.think();
        for glacier in self.glaciers.iter_mut().filter(|g| !g.has_melted()) {
            glacier.advance(&self.planet, &self.climate, DT);
        }
        if !self.ticks.is_multiple_of(SWEEP_EVERY) {
            return;
        }
        for slot in 0..self.glaciers.len() {
            if !self.glaciers[slot].has_melted()
                && let Some(tail) = self.glaciers[slot].cut(&self.planet)
            {
                self.lose(slot, tail);
            }
        }
        self.meet();
        // Last, as it takes over the ice that a head has run into.
        for slot in 0..self.glaciers.len() {
            if !self.glaciers[slot].has_melted() {
                self.feed(slot);
            }
        }
        for slot in 0..self.glaciers.len() {
            if self.glaciers[slot].has_melted() && !self.glaciers[slot].trail.is_empty() {
                self.leave_planet(slot);
            }
        }
    }

    /// A glacier has lost its tail, and this much mass with it.
    fn lose(&mut self, slot: usize, (dead, mass): (DeadIce, f32)) {
        self.events.push(Event::Cut { slot, mass });
        self.leave(dead);
    }

    fn leave(&mut self, dead: DeadIce) {
        if dead.points > 0 {
            self.dead.push(dead);
        }
    }

    /// Magma that ran into a body cuts off the tail there. The head only burns.
    fn sever(&mut self) {
        let scorched = std::mem::take(&mut self.planet.scorched);
        for i in 0..self.glaciers.len() {
            let glacier = &mut self.glaciers[i];
            if glacier.has_melted() {
                continue;
            }
            let hits = scorched.iter().filter_map(|&t| {
                let place = self.planet.tiles.centres[t as usize];
                Some((glacier.holds(self.planet.ice[t as usize])?, place))
            });
            // One cut each turn is enough: the one nearest the head.
            let Some((at, place)) = hits
                .filter(|&(at, _)| at >= glacier.front())
                .min_by_key(|&(at, _)| at)
            else {
                continue;
            };
            let clear = glacier.size() + 2.0 * TILE_WIDTH;
            if let Some(tail) = glacier.cut_at(at, place, clear, f32::MAX) {
                self.met(place, false);
                self.lose(i, tail);
            }
        }
    }

    fn met(&mut self, at: Vec3, absorbed: bool) {
        self.events.push(Event::Met { at, absorbed });
    }

    /// Rivals near the end of their path pick where to go next, each at its own moment.
    fn think(&mut self) {
        for i in 0..self.glaciers.len() {
            let glacier = &self.glaciers[i];
            let now = (self.ticks + 7 * i as u32).is_multiple_of(THINKS_EVERY);
            let Some(aggression) = glacier.aggression else {
                continue; // a person
            };
            if !now || glacier.course.len() > 2 || glacier.has_melted() {
                continue;
            }
            let mut rng = std::mem::replace(&mut self.rng, Rng(0));
            let tile = rival::choose(self, i, aggression, &mut rng);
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
                // Running into any of its ice counts, or coming close to its head.
                let body = other.holds(self.planet.ice[one.tile]);
                let near = || other.touched(one.pos, 0.3 * TILE_WIDTH);
                let head = || near().filter(|&at| at < other.front());
                let Some(at) = body.or_else(head) else {
                    continue;
                };
                let place = one.pos;
                if at < other.front() {
                    if self.ticks < one.safe_until.max(other.safe_until) {
                        continue;
                    }
                    let wins = one.mass >= other.mass;
                    let (winner, loser) = if wins { (one, other) } else { (other, one) };
                    let lost = if wins { b } else { a };
                    if winner.mass >= OVERPOWERS * loser.mass {
                        winner.absorb(loser);
                        self.met(place, true);
                    } else if let Some(tail) =
                        loser.cut_at(0, winner.pos, 3.0 * loser.size(), f32::MAX)
                    {
                        winner.mass += 0.5 * tail.1;
                        loser.safe_until = self.ticks + GRACE;
                        self.met(place, false);
                        self.lose(lost, tail);
                    }
                } else if let Some(tail) =
                    other.cut_at(at, place, 3.0 * other.size(), BITE * one.mass)
                {
                    one.mass += 0.5 * tail.1;
                    self.met(place, false);
                    self.lose(b, tail);
                }
            }
        }
    }

    /// The head takes everything it covers: snow, ice and life.
    fn feed(&mut self, slot: usize) {
        let glacier = &self.glaciers[slot];
        let mut swept = glacier.swept(self.planet.tiles);
        // Only the tip breaks into the ice of others that live.
        swept.retain(|&tile| {
            let frost = self.planet.ice[tile];
            let owner = self.glaciers.get(frost.slot() as usize);
            let theirs = frost.slot() as usize != slot
                && owner.is_some_and(|other| other.holds(frost).is_some());
            !theirs || tile == glacier.tile
        });
        let glacier = &mut self.glaciers[slot];
        let reach = glacier.size() + 0.7 * TILE_WIDTH;
        let herds = self.life.hunt(&self.planet, glacier.shoulder(), reach);
        glacier.mass += HERD * herds as f32;
        glacier.dig(&mut self.planet, &swept);
        let (steps, mut eaten) = (glacier.shoulder_steps(), 0.0);
        for &tile in &swept {
            let bare = !self.planet.under_ice(tile);
            glacier.freeze(&mut self.planet, tile, steps);
            if !bare {
                continue;
            }
            if self.planet.is_molten(&self.climate, tile) {
                eaten -= MAGMA_BURNS;
            }
            let (water, deep) = self.planet.take_ice(&self.climate, tile);
            glacier.water += water as f64;
            eaten += ICE * deep.min(1.0);
            if water > deep {
                eaten += FRESH_SNOW;
            }
            let stage = self.life.kill(tile);
            if stage > life::BARE {
                eaten += LIFE[stage as usize - 1];
            }
            if stage == life::MEGA && self.life.has_fallen(tile) {
                self.planet.open_portal(tile);
                self.events.push(Event::Opened { slot });
            }
        }
        if eaten > 0.0 {
            glacier.gain(eaten);
        } else {
            glacier.mass += eaten;
        }
        self.planet.meteorites.retain(|&(rock, radius)| {
            let taken = swept.contains(&(rock as usize));
            if taken {
                let speeds = planet::speeds(rock);
                glacier.take_rock(speeds, radius);
                self.events.push(Event::Rock { slot, speeds });
            }
            !taken
        });
    }

    /// Dead ice turns into water where it lies.
    fn thaw_dead(&mut self) {
        for i in 0..self.dead.len() {
            let dead = &mut self.dead[i];
            let gone = dead.thaw(&self.climate);
            // From the furthest hexagon that it still covered, whatever the order of the list.
            let bared = gone
                .iter()
                .filter(|(tile, frost)| self.planet.ice[*tile as usize] == *frost);
            if let Some(&(end, _)) = bared.min_by_key(|(tile, frost)| (frost.at(), *tile)) {
                let water = std::mem::take(&mut dead.thawed);
                self.planet.pour(&self.climate, end as usize, water);
            } else if dead.points == 0 {
                self.planet.vapour += dead.thawed;
            }
            self.planet.bare(gone);
        }
        self.dead.retain(|dead| dead.points > 0);
    }

    /// Melting, and what the body does to the ground, once a turn.
    fn weather(&mut self, i: usize) {
        let tiles = self.planet.tiles;
        let glacier = &mut self.glaciers[i];
        glacier.fast = (glacier.fast - MINUTES_PER_TURN).max(0.0);
        let gone = glacier.melt_tail(&self.climate);
        if let Some(sole) = glacier.sole() {
            // It passes in several turns, and each cuts its share.
            let widths = glacier.widths() as f32;
            let turns = (widths * TILE_WIDTH / glacier.speed).max(1.0);
            let depth = ICE_CUTS * widths.sqrt() / turns;
            self.planet.grind(sole, glacier.size(), depth);
        }
        let springs = glacier.springs(&self.climate);
        let water = glacier.melt(&self.climate);
        self.planet.bare(gone);
        for spring in &springs {
            let share = water / springs.len() as f64;
            self.planet.pour(&self.climate, tiles.at(*spring), share);
        }
    }

    /// New permafrost takes the place of rivals that are gone.
    fn arrive(&mut self) {
        let cold = self.climate.thaw() == 0.0;
        for slot in 0..self.glaciers.len() {
            let glacier = &self.glaciers[slot];
            let gone = glacier.aggression.is_some() && glacier.has_melted();
            if !cold || !gone || self.rng.unit() > ARRIVALS {
                continue;
            }
            let pole = self.any_pole();
            let (rng, planet) = (&mut self.rng, &self.planet);
            if let Some(mut rival) = set_out(rng, planet, pole, START.1, &self.glaciers, slot) {
                rival.aggression = Some(self.world.temper(&mut self.rng));
                rival.settle(&mut self.planet);
                self.glaciers[slot] = rival;
            }
        }
    }

    /// Now and then a meteor strikes.
    fn meteors(&mut self) {
        // A new planet is still being pelted.
        let new = (1.0 - self.minute() / (CALM * YOUNG)).max(0.0);
        let often = METEORS.1 + (METEORS.0 - METEORS.1) * new;
        if self.rng.unit() > often * self.world.meteors {
            return;
        }
        let near = self.rng.unit() < METEORS_NEAR;
        let who = (self.rng.unit() * self.glaciers.len() as f32) as usize;
        let mut any = |most: f32| Vec3::from_array([0; 3].map(|_| self.rng.between(-most, most)));
        let at = if near {
            self.glaciers[who].pos + any(METEORS_SIGHT)
        } else {
            any(1.0)
        };
        let at = at.normalize();
        let radius = CRATER.0 + (CRATER.1 - CRATER.0) * squared(squared(self.rng.unit()));
        if self
            .planet
            .strike(at, radius, &self.climate, &mut self.life)
        {
            self.events.push(Event::Impact { at, radius });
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
        self.sever();
        let phase = self.ticks / TICKS_PER_SECOND % LOOKS_EVERY;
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
    use pack::Frost;

    /// Mass that a glacier lost with cut tails since the last tick.
    fn cut(game: &Game, of: usize) -> f32 {
        let cut = |event: &Event| match *event {
            Event::Cut { slot, mass } if slot == of => Some(mass),
            _ => None,
        };
        game.events.iter().filter_map(cut).sum()
    }

    /// Picks somewhere ahead now and then, always the same for a seed.
    fn wander(game: &mut Game, rng: &mut Rng, ticks: u32) {
        for _ in 0..ticks {
            if game.me().course.len() < 2 {
                let g = game.me();
                let side = g.pos.cross(g.heading) * rng.between(-0.1, 0.1);
                let to = (g.pos + g.heading * 0.1 + side).normalize();
                game.select(0, game.planet.tiles.at(to));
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
        // Both turn snow into vapour.
        game.planet.shut_rifts();
        game.world.meteors = 0.0;
        game.glaciers.truncate(1);
        let mut rng = Rng::new(3);
        wander(&mut game, &mut rng, 1000);
        assert!(game.me().mass > 1.5 * START_MASS);
        assert!(
            game.planet.volume() + game.planet.vapour < 1.0,
            "no water yet"
        );
        // Every drop comes from snow it has taken, and none is lost.
        let snow = game.me().water;
        game.sun = Sun::new(&mut Rng::new(3), &World::default());
        while game.minute() < 14.0 && !game.is_over(0) {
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
        let back = |k: usize| (start - heading * (k as f32 * glacier::TRAIL_SPACING)).normalize();
        (g.pos, g.heading, g.mass, g.water) = (start, heading, mass, 50.0);
        g.trail = (0..230).map(|k| back(k).into()).collect();
        g.laid += 230;
        game.glaciers[i].settle(&mut game.planet);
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
        game.glaciers[1].tile = game.planet.tiles.at(on(-30.0));
        game.meet();
        assert!(cut(&game, 0) > 5.0 && game.dead.len() == 1 && !game.me().absorbed);
        assert!((game.me().mass - (100.0 - cut(&game, 0))).abs() < 1e-3);
        assert!((game.glaciers[1].mass - (60.0 + 0.5 * cut(&game, 0))).abs() < 1e-3);

        // A narrow one cuts a wide one too, but not much mass goes with it.
        for dead in &mut std::mem::take(&mut game.dead) {
            game.planet.bare(dead.ice.drain(..));
        }
        lay(&mut game, 0, at, ahead, 500.0);
        lay(&mut game, 1, on(-30.0), side, 10.0);
        game.meet();
        assert!(game.dead.len() == 1 && game.me().mass == 480.0);

        // Head to head an even match costs the lighter one its tail.
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, on(-1.0), side, 60.0);
        game.events.clear();
        game.meet();
        assert!(
            !game.me().absorbed
                && cut(&game, 0) > 10.0
                && (game.me().mass + cut(&game, 0) - 50.0).abs() < 1e-3
        );

        game.ticks += GRACE;

        // The far heavier one absorbs the other, whoever ran into whom.
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, on(-1.0), side, 100.0);
        let widths = game.me().widths() + game.glaciers[1].widths();
        game.meet();
        assert!(game.me().absorbed && game.is_over(0));
        // Their widths add up, and what each had toward its next hexagon counts too.
        assert!((widths..=widths + 1).contains(&game.glaciers[1].widths()));
    }

    #[test]
    fn magma_cuts_off_the_tail_where_it_runs_into_the_body() {
        let mut game = Game::new(7);
        game.glaciers.truncate(1);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let tile = |k: f32| {
            game.planet
                .tiles
                .at((at - ahead * k * TILE_WIDTH).normalize()) as u32
        };
        let (neck, middle) = (tile(1.0), tile(30.0));
        lay(&mut game, 0, at, ahead, 100.0);
        let long = game.me().length();

        game.planet.scorched = vec![neck];
        game.sever();
        assert!(game.dead.is_empty(), "the head only burns");

        game.planet.scorched = vec![middle];
        game.sever();
        assert!(cut(&game, 0) > 5.0 && game.dead.len() == 1 && game.planet.scorched.is_empty());
        let left = game.me().length() / TILE_WIDTH;
        assert!((20.0..30.0).contains(&left) && game.me().length() < long);

        // It does not reach what is left.
        game.planet.scorched = vec![middle];
        game.sever();
        assert_eq!(game.dead.len(), 1);
    }

    #[test]
    fn eating_a_whole_mega_city_opens_a_portal() {
        let mut game = Game::new(7);
        let place = game.me().shoulder();
        let city = game.planet.tiles.within(place, 0.5 * TILE_WIDTH);
        for &tile in &city {
            game.planet.ice[tile] = Frost::default();
        }
        let far = game.planet.tiles.at(-place);
        game.life.raise_mega(&[&city[..], &[far]].concat());
        game.feed(0);
        assert!(
            !game.events.contains(&Event::Opened { slot: 0 }) && game.planet.portals.is_empty(),
            "one is left"
        );
        for &tile in &city {
            game.planet.ice[tile] = Frost::default();
        }
        game.life.raise_mega(&city);
        game.feed(0);
        assert!(game.events.contains(&Event::Opened { slot: 0 }) && game.planet.portals.len() == 1);
        assert!(game.planet.tiles.is_peak(game.planet.portals[0] as usize));
    }

    #[test]
    fn a_portal_can_be_steered_to_and_a_traveller_arrives_wide() {
        let mut game = Game::on(World::default(), 7, 12.4);
        assert_eq!(game.me().widths(), 12);
        assert!(game.me().ice.len() > 200, "with its body");
        game.glaciers.truncate(1);
        let here = game.me().pos;
        let peaks = (0..tiles::TILE_COUNT).filter(|&t| game.planet.tiles.is_peak(t));
        let away = |t: &usize| game.planet.tiles.centres[*t].distance(here);
        let peak = peaks.min_by(|a, b| away(a).total_cmp(&away(b))).unwrap();
        game.planet.open_portal(peak);
        assert!(!game.is_at_portal(0));
        game.select(0, peak);
        let end = *game.me().course.back().expect("a way there");
        assert!(game.planet.tiles.ring(peak).any(|t| t == end as usize));
        while !game.is_at_portal(0) {
            game.glaciers[0].mass = 100.0;
            game.tick();
            assert!(game.minute() < 30.0);
        }
    }

    #[test]
    fn arrows_turn_it_and_take_over_from_a_path() {
        let mut game = Game::new(7);
        let tiles = game.planet.tiles;
        let far = game.me().pos + game.me().heading * 0.3;
        game.select(0, tiles.at(far.normalize()));
        assert!(game.me().course.len() > QUICK_TURNS);
        let (tile, next) = (game.me().tile, game.me().next_tile(tiles));
        game.steer(0, Steer::Left);
        let left = tiles.exit(tile, next, Steer::Left);
        assert_eq!(game.me().course, [left as u32]);
        game.steer(0, Steer::Right);
        assert_eq!(
            game.me().course,
            [left, tiles.exit(next, left, Steer::Right)].map(|t| t as u32)
        );
        while game.me().tile != left {
            game.tick();
        }
        game.steer(0, Steer::Straight);
        assert!(game.me().course.is_empty());
    }

    #[test]
    fn a_glacier_cuts_into_a_cliff_rather_than_climb_it() {
        let mut game = Game::new(7);
        game.glaciers.truncate(1);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let on = |k: f32| (at + ahead * k * TILE_WIDTH).normalize();
        // A plateau 8 levels above it, whose edge lies across the way.
        let start = game.planet.height(game.me().tile);
        for tile in game.planet.tiles.within(on(30.0), 20.0 * TILE_WIDTH) {
            game.planet.set_height(tile, start + 8.0);
        }
        game.select(0, game.planet.tiles.at(on(30.0)));
        let (mut last, mut steepest) = (game.me().tile, 0.0_f32);
        while !game.me().course.is_empty() {
            game.tick();
            let tile = game.me().tile;
            if tile != last {
                steepest = steepest.max(game.planet.slope(last, tile));
                last = tile;
            }
            assert!(game.minute() < 30.0);
        }
        let here = game.planet.height(last);
        let around = game.planet.tiles.within(game.me().pos, 5.0 * TILE_WIDTH);
        let wall = around.iter().map(|&t| game.planet.height(t));
        let wall = wall.fold(0.0, f32::max) - here;
        println!("steepest step {steepest:.2}, {here:.1} high, walls {wall:.1} above it");
        assert!(steepest < 1.5 && wall > 2.0);
    }

    #[test]
    fn worlds_differ_as_told() {
        let [normal, other] = [
            World::default(),
            World::from([0.5, 1.2, 0.8, 2.0, 0.5, 0.05, 2.0, 1.0, 0.0, 40.0, 1.0]),
        ]
        .map(|world| Game::on(world, 5, 1.0));
        assert_eq!(normal.glaciers.len(), RIVALS + 1);
        assert_eq!(other.glaciers.len(), RIVALS / 2 + 1);
        assert!((other.sun.life / normal.sun.life - 0.5).abs() < 1e-3);
        assert!(other.climate.heat != normal.climate.heat && other.climate.thaw() == 0.0);
        assert_eq!(other.planet.restless, 2.0);
        let highest = |game: &Game| {
            (0..tiles::TILE_COUNT)
                .map(|t| game.planet.height(t))
                .fold(0.0, f32::max)
        };
        assert!(highest(&other) > 1.6 * highest(&normal) && other.planet.rugged() == 2.0);
    }

    #[test]
    fn the_planet_goes_on_without_the_player() {
        let mut game = Game::new(5);
        for _ in 0..300 {
            game.tick();
        }
        game.glaciers[0].mass = 0.0;
        let before = game.glaciers[1].pos;
        for _ in 0..600 {
            game.tick();
        }
        assert!(game.is_over(0) && game.ticks == 900 && game.glaciers[1].pos != before);
        assert!(game.me().trail.is_empty(), "its ice is left to thaw");

        let mut same = Game::restore(&game.snapshot()).unwrap();
        for game in [&mut game, &mut same] {
            game.obey(0, Order::SetOut(3));
            for _ in 0..300 {
                game.tick();
            }
        }
        assert!(!game.is_over(0) && game.me().widths() == 3 && game.ticks == 1200);
        assert_eq!(game.me().pos, same.me().pos);
        // Leaving through a portal takes the glacier away, but not the planet.
        game.obey(0, Order::Leave);
        game.tick();
        assert!(game.is_over(0) && !game.me().absorbed && game.ticks == 1201);
    }

    #[test]
    fn aggression_decides_who_hunts() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        game.ticks = (1.1 * YOUNG * 60.0 / DT) as u32;
        game.climate = game.sun.climate(0.0);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let far = (at + ahead * 50.0 * TILE_WIDTH).normalize();
        lay(&mut game, 0, far, at.cross(ahead), 100.0);
        lay(&mut game, 1, at, ahead, 250.0);
        let target = game.me().pos + game.me().heading * 0.6 * at.distance(far);
        let target = game.planet.tiles.at(target.normalize());
        let hunts = |aggression| {
            let picks =
                (0..10).map(|seed| rival::choose(&game, 1, aggression, &mut Rng::new(seed)));
            picks.filter(|&t| t == target).count()
        };
        assert_eq!([0.0, 1.0].map(hunts), [0, 10]);
    }

    #[test]
    fn a_stump_too_short_to_cut_survives_an_even_match() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        let (at, ahead) = (game.me().pos, game.me().heading);
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, at, at.cross(ahead), 60.0);
        game.glaciers[0].trail.truncate(9);
        game.meet();
        assert!(game.dead.is_empty() && !game.me().absorbed);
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
        game.select(0, game.planet.tiles.at(there(0.0, 16.0)));
        for _ in 0..400 {
            game.tick();
            if !game.dead.is_empty() {
                break;
            }
        }
        let met = |event: &&Event| matches!(event, Event::Met { .. });
        let meetings = game.events.iter().filter(met).count();
        assert!(game.dead.len() == 1 && cut(&game, 0) == 0.0 && meetings == 1);
        assert!(!game.is_over(0));
    }

    #[test]
    fn rivals_live_grow_and_meet_and_others_take_their_place() {
        let mut game = Game::new(11);
        let (mut widest, mut gone) = (0, 0);
        while game.minute() < 25.0 {
            // Whatever happens to the player, but nobody can absorb it again and again.
            (game.glaciers[0].mass, game.glaciers[0].safe_until) = (30.0, u32::MAX);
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

    #[test]
    fn several_people_share_a_planet_and_a_joiner_sees_exactly_the_same() {
        let mut game = Game::new(5);
        let [one, two] = [1, 2].map(|_| {
            let slot = game.free_slot(|_| false).unwrap();
            assert_eq!(slot, game.glaciers.len(), "the first one is still played");
            game.obey(slot, Order::SetOut(2));
            slot
        });
        assert!(!game.is_over(one) && !game.is_over(two));
        wander(&mut game, &mut Rng::new(1), 3000);
        // Someone who joins now has the same planet from then on, whatever the others do.
        let mut joined = Game::restore(&game.snapshot()).unwrap();
        let ahead = |g: &Glacier| (g.pos + g.heading * 0.2).normalize();
        let to = game.planet.tiles.at(ahead(&game.glaciers[two])) as u32;
        for i in 0..3000 {
            for game in [&mut game, &mut joined] {
                if i == 100 {
                    game.obey(one, Order::Leave);
                    game.obey(two, Order::Select(to));
                }
                game.tick();
            }
        }
        assert!(game.snapshot() == joined.snapshot());
        // The slot of the one that left is free again. Rivals keep theirs.
        assert_eq!(game.free_slot(|_| false), Some(one));
        // Orders that make no sense do nothing.
        game.obey(two, Order::Select(u32::MAX));
        game.obey(60, Order::Steer(Steer::Left));
        let packed = |order| postcard::to_stdvec(&order).unwrap().len();
        assert_eq!([Order::Leave, Order::Select(400_000)].map(packed), [1, 4]);
    }
}

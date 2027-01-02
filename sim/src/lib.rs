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
use glacier::{Glacier, Steer};
use glam::Vec3;
use life::{LOOKS_EVERY, Life};
use pack::exact::squared;
use params::BUILD;
use params::food::{FRESH_SNOW, HERD, ICE, LIFE};
pub use params::game::*;
use params::glacier::MAGMA_BURNS;
use params::planet::{CRATER, ICE_CUTS, METEORS};
use planet::{Gift, Planet};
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
/// Ticks between clearing the ground under glaciers.
const SWEEP_EVERY: u32 = 3;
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
    Some(Glacier::new(tiles, from?, tile, slot as u8))
}

/// Lays a glacier that has only just appeared on the ground.
fn settle(glacier: &mut Glacier, planet: &mut Planet, tick: u32) {
    glacier.reshape(planet.tiles, tick);
    for &(_, tile) in &glacier.cells {
        planet.freeze(glacier.slot, tile as usize);
    }
}

/// What sets a planet and its sun apart from the normal ones, mostly as multiples of the numbers in
/// params.csv.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct World {
    /// Of the sun, which a whole galaxy shares: how long it lives, how hot it burns, how long the heat
    /// takes to swing, and the long axis of the orbits for each short one: 1 is a circle, and more means
    /// harder summers and winters.
    pub life: f32,
    pub heat: f32,
    pub gaps: f32,
    pub ellipse: f32,
    /// How many of its asteroids strike planets, as a multiple.
    pub meteors: f32,
    /// How fast its clock runs, as a multiple of PACE. The rules only count ticks, so they never notice.
    pub pace: f32,
    /// How big a glacier has to be to come here from another galaxy. New ones only begin where this is 0.
    pub entry: f32,
    /// Of the planet alone.
    pub rivals: f32,
    /// Of its orbit, where 1 is normal. The shorter the nearer to its sun, and the hotter.
    pub short_axis: f32,
    pub rifts: f32,
    /// Levels of the lowest and the highest ground when the planet is new.
    pub lowest: f32,
    pub highest: f32,
    /// How aggressive rivals are on average, from 0 to 1.
    pub aggression: f32,
}

impl World {
    /// Ticks in a real second.
    pub fn ticks_per_second(&self) -> f32 {
        PACE * self.pace / REAL_SECONDS_PER_TICK
    }

    /// Whether new glaciers can begin here.
    pub fn is_for_beginners(&self) -> bool {
        self.entry <= 0.0
    }

    /// The names of those who are there when a planet of this world is new, each only a head.
    pub fn first_rivals(&self) -> impl Iterator<Item = &'static str> + use<> {
        let (count, turn) = ((RIVALS as f32 * self.rivals).round(), hash(self) as usize);
        (1..=count as usize).map(move |slot| rival::name(slot, turn))
    }

    fn temper(&self, rng: &mut Rng) -> f32 {
        let off = rng.between(-AGGRESSION_VARIES, AGGRESSION_VARIES);
        (self.aggression + off).clamp(0.0, 1.0)
    }
}

impl Default for World {
    fn default() -> Self {
        let highest = planet::LEVELS;
        Self::from([
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, highest, 0.5,
        ])
    }
}

impl From<[f32; 13]> for World {
    fn from(numbers: [f32; 13]) -> Self {
        let [life, heat, gaps, ellipse, meteors, pace, entry, ..] = numbers;
        let [.., rivals, short_axis, rifts, lowest, highest, aggression] = numbers;
        Self {
            life,
            heat,
            gaps,
            ellipse,
            meteors,
            pace,
            entry,
            rivals,
            short_axis,
            rifts,
            lowest,
            highest,
            aggression,
        }
    }
}

/// Everything that a person can tell the game: 1 to 4 bytes once packed, and 17 for a name. The same orders at the same ticks
/// give exactly the same planet, so they are all that has to be saved, or sent to others.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Order {
    /// Leads the path on to a hexagon, or cuts it back.
    Select(u32),
    Steer(Steer),
    /// Takes the glacier off the planet. Its ice stays behind.
    Leave,
    /// Sets out anew, with this many hexagons on each wing.
    SetOut(u16),
    /// What others see over the glacier.
    Name(Name),
}

/// Text of up to 16 bytes, with zeros after it. Unlike a String it can be copied like a number.
pub type Name = [u8; 16];

/// As much of a text as fits, without half a letter at the end.
pub fn name(text: &str) -> Name {
    let text = &text[..text.floor_char_boundary(16)];
    let mut name = Name::default();
    name[..text.len()].copy_from_slice(text.as_bytes());
    name
}

/// What happened in the last tick, to show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Two glaciers ran into each other.
    Met { at: Vec3 },
    /// The glacier in a slot lost so many hexagons to a larger one, and whether nothing was left of it.
    Hit {
        slot: usize,
        hexagons: usize,
        absorbed: bool,
    },
    /// It took a meteorite.
    Rock { slot: usize, gift: Gift },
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
    #[serde(skip)]
    pub events: Vec<Event>,
    rng: Rng,
    ticks: u32,
}

impl Game {
    pub fn new(seed: u32) -> Self {
        Self::on(World::default(), seed, 0.0)
    }

    /// A new game on the planet that belongs to this seed, with a glacier of this size.
    pub fn on(world: World, seed: u32, level: f32) -> Self {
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
        glaciers[0].arrive(level);
        for (slot, called) in (1..).zip(world.first_rivals()) {
            let pole = if slot % 2 == 1 { pole } else { -pole };
            let rival = set_out(&mut rng, &planet, pole, START.1, &glaciers, slot);
            glaciers.push(rival.expect("room"));
            glaciers[slot].aggression = Some(world.temper(&mut rng));
            glaciers[slot].name = name(called);
        }
        for glacier in &mut glaciers {
            settle(glacier, &mut planet, 0);
        }
        Self {
            world,
            glaciers,
            climate: sun.climate(0.0),
            life: Life::default(),
            planet,
            sun,
            events: Vec::new(),
            rng,
            ticks: 0,
        }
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
        game.planet.complete();
        Some(game)
    }

    /// Does what the person in a slot asks. Slots that nobody had yet begin with setting out.
    pub fn obey(&mut self, slot: usize, order: Order) {
        match order {
            Order::SetOut(level) => self.set_out_again(slot, level),
            _ if self.is_over(slot) => {}
            Order::Select(tile) if (tile as usize) < tiles::TILE_COUNT => {
                self.select(slot, tile as usize)
            }
            Order::Select(_) => {}
            Order::Steer(steer) => self.steer(slot, steer),
            Order::Leave => self.glaciers[slot].mass = 0.0,
            Order::Name(name) => self.glaciers[slot].name = name,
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

    /// What a glacier is called. Empty if its person has not said.
    pub fn name(&self, slot: usize) -> String {
        let Some(glacier) = self.glaciers.get(slot) else {
            return String::new();
        };
        // Someone else's page may have sent anything.
        let text = String::from_utf8_lossy(&glacier.name);
        text.chars().filter(|c| !c.is_control()).collect()
    }

    /// The glaciers that are there, biggest first: a line for each with its name, a tab and its size.
    pub fn roster(&self, without: Option<usize>) -> String {
        let slots = (0..self.glaciers.len()).filter(|&slot| Some(slot) != without);
        let alive = slots.filter(|&slot| !self.glaciers[slot].has_melted());
        let mut all: Vec<_> = alive
            .map(|slot| (self.glaciers[slot].level(), self.name(slot)))
            .collect();
        all.sort_by(|a, b| b.cmp(a));
        let lines = all.iter().map(|(level, name)| format!("{name}\t{level}\n"));
        lines.collect()
    }

    /// Minutes on the clock of the planet. It never stops for a glacier, only when the sun dies.
    pub fn minute(&self) -> f32 {
        self.ticks as f32 * REAL_SECONDS_PER_TICK / 60.0
    }

    /// The same new planet under a sun that has shone for some minutes already.
    pub fn joining(mut self, spent: f32) -> Self {
        self.sun.join(spent);
        self.climate = self.sun.climate(0.0);
        self
    }

    /// How much of the life of its sun is over, from 0 to 1.
    pub fn age(&self) -> f32 {
        self.sun.age(self.minute())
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

    /// A person sets out on the planet as it is by now, this big.
    fn set_out_again(&mut self, slot: usize, level: u16) {
        if slot > self.glaciers.len() || slot >= pack::SLOTS {
            return;
        }
        if let Some(before) = self.glaciers.get_mut(slot) {
            before.mass = 0.0;
        }
        // Further from the pole if it is crowded there.
        let pole = self.any_pole();
        let (rng, planet, others) = (&mut self.rng, &self.planet, &self.glaciers);
        let mut around = [START.0, START.1, 1.0].into_iter();
        let mut try_out = |off| set_out(rng, planet, pole, off, others, slot);
        if let Some(mut glacier) = around.find_map(&mut try_out) {
            glacier.arrive(level as f32);
            settle(&mut glacier, &mut self.planet, self.ticks);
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
        let clears = self.ticks.is_multiple_of(SWEEP_EVERY);
        // One after the other, so that no two can step through each other.
        for slot in 0..self.glaciers.len() {
            let glacier = &mut self.glaciers[slot];
            if glacier.has_melted() {
                continue;
            }
            glacier.advance(&self.planet, &self.climate, DT);
            if glacier.reshape(self.planet.tiles, self.ticks) {
                self.meet(slot);
                self.feed(slot);
            }
            if clears {
                self.glaciers[slot].dig(&mut self.planet);
            }
        }
    }

    /// Magma that runs into ice thaws it. Where a glacier lies on it now, that burns.
    fn scorch(&mut self) {
        for tile in std::mem::take(&mut self.planet.scorched) {
            let mut living = self.glaciers.iter_mut().filter(|g| !g.has_melted());
            if let Some(glacier) = living.find(|g| g.covers(tile)) {
                glacier.mass -= MAGMA_BURNS;
            } else {
                self.planet.vapour += self.planet.clear(tile as usize);
            }
        }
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

    /// Settles every meeting of a glacier that has just moved with the others. Where two overlap the larger one
    /// takes those hexagons, and only those, for itself.
    fn meet(&mut self, moved: usize) {
        for other in 0..self.glaciers.len() {
            let Ok([a, b]) = self.glaciers.get_disjoint_mut([moved, other]) else {
                continue; // the same one
            };
            let reach = 2.0 * (a.size() + b.size()) + 4.0 * TILE_WIDTH;
            if a.has_melted() || b.has_melted() || a.pos.distance(b.pos) > reach {
                continue;
            }
            let (larger, smaller) = if a.mass >= b.mass { (a, b) } else { (b, a) };
            let hexagons = smaller.lose_to(larger, self.ticks);
            if hexagons == 0 {
                continue;
            }
            // Half of them for each wing.
            larger.widen(0.5 * hexagons as f32);
            smaller.reshape(self.planet.tiles, self.ticks);
            let (at, slot) = (smaller.pos, smaller.slot as usize);
            let absorbed = smaller.absorbed;
            self.events.push(Event::Met { at });
            self.events.push(Event::Hit {
                slot,
                hexagons,
                absorbed,
            });
        }
    }

    /// A glacier takes everything on the hexagons it has just come to: snow, ice sheets and life. Ice that
    /// glaciers left feeds nobody, or they would only trail after each other.
    fn feed(&mut self, slot: usize) {
        let (planet, glacier) = (&mut self.planet, &mut self.glaciers[slot]);
        if glacier.has_melted() {
            return;
        }
        let mut eaten = 0.0;
        for &(_, tile) in &glacier.cells {
            let tile = tile as usize;
            let (bare, slot) = (!planet.under_ice(tile), slot as u8);
            planet.freeze(slot, tile);
            if !bare {
                continue;
            }
            if planet.is_molten(&self.climate, tile) {
                eaten -= MAGMA_BURNS;
            }
            let (water, deep) = planet.take_ice(&self.climate, tile);
            planet.soak(slot, water as f64);
            eaten += ICE * deep.min(1.0);
            if water > deep {
                eaten += FRESH_SNOW;
            }
            let stage = self.life.kill(tile);
            if stage > life::BARE {
                eaten += LIFE[stage as usize - 1];
            }
            if stage == life::MEGA && self.life.has_fallen(tile) {
                planet.open_portal(tile);
                self.events.push(Event::Opened {
                    slot: slot as usize,
                });
            }
        }
        if eaten > 0.0 {
            glacier.gain(eaten);
        } else {
            glacier.mass += eaten;
        }
        let herds = self.life.hunt(|tile| glacier.touches(planet.tiles, tile));
        glacier.mass += HERD * herds as f32;
        planet.meteorites.retain(|&(rock, radius)| {
            let taken = glacier.touches(planet.tiles, rock);
            if taken {
                let gift = planet::gift(rock);
                glacier.take_rock(gift, radius);
                self.events.push(Event::Rock { slot, gift });
            }
            !taken
        });
    }

    /// Melting, and what a glacier does to the ground, once a turn.
    fn weather(&mut self, slot: usize) {
        let glacier = &mut self.glaciers[slot];
        glacier.fast = (glacier.fast - MINUTES_PER_TURN).max(0.0);
        glacier.sight = (glacier.sight - MINUTES_PER_TURN).max(0.0);
        if let Some(sole) = glacier.sole() {
            // It passes in several turns, and each cuts its share.
            let widths = glacier.widths() as f32;
            let turns = (widths * TILE_WIDTH / glacier.speed).max(1.0);
            let depth = ICE_CUTS * widths.sqrt() / turns;
            let middle = self.planet.tiles.centres[sole];
            self.planet.grind(middle, glacier.size(), depth);
        }
        glacier.melt(&self.climate);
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
                rival.name = name(rival::name(slot, self.ticks as usize));
                settle(&mut rival, &mut self.planet, self.ticks);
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
        for slot in 0..pack::SLOTS {
            let living = self.glaciers.get(slot).filter(|g| !g.has_melted());
            let lies_on = living.map_or(0, |g| g.cells.len());
            self.planet.thaw(&self.climate, slot, lies_on);
        }
        self.meteors();
        self.planet
            .turn(&mut self.rng, &self.climate, &mut self.life);
        self.scorch();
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

    /// Hexagons that a glacier has lost to others since the last tick.
    fn lost(game: &Game, of: usize) -> usize {
        let lost = |event: &Event| match *event {
            Event::Hit { slot, hexagons, .. } if slot == of => Some(hexagons),
            _ => None,
        };
        game.events.iter().filter_map(lost).sum()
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
    fn a_snapshot_from_any_moment_carries_on_exactly() {
        // On a grown planet with rivers, in the middle of turns, swings and fights.
        let mut game = Game::on(World::default(), 41, 6.0);
        while game.minute() < 11.0 {
            game.tick();
        }
        for _ in 0..12 {
            (0..47).for_each(|_| game.tick());
            let mut copy = Game::restore(&game.snapshot()).unwrap();
            for game in [&mut game, &mut copy] {
                (0..60).for_each(|_| game.tick());
            }
            assert_eq!(game.fingerprint(), copy.fingerprint());
        }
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
        game.sun = Sun::new(&mut Rng::new(3), &World::default());
        while game.minute() < 14.0 && !game.is_over(0) {
            wander(&mut game, &mut rng, 1);
        }
        let (planet, life) = (&game.planet, &game.life);
        let living: usize = (1..=7).map(|s| life.count(s)).sum();
        println!(
            "minute {:.0}: size {}, sea {} hexagons, {living} alive",
            game.minute(),
            game.me().level(),
            planet.count_sea()
        );
        assert!(planet.count_sea() > 0 && living > 0);
    }

    /// Puts a glacier of a size on a hexagon, on its way to another.
    fn lay(game: &mut Game, slot: usize, tile: usize, to: usize, level: f32) {
        let tiles = game.planet.tiles;
        let away = |&t: &usize| tiles.centres[t].distance(tiles.centres[to]);
        let ring = tiles.ring(tile);
        let from = ring.max_by(|a, b| away(a).total_cmp(&away(b))).unwrap();
        let mut glacier = Glacier::new(tiles, from, tile, slot as u8);
        glacier.aggression = game.glaciers[slot].aggression;
        glacier.arrive(level);
        settle(&mut glacier, &mut game.planet, game.ticks);
        game.glaciers[slot] = glacier;
    }

    /// The hexagon so many steps ahead of the player and to the left.
    fn there(game: &Game, ahead: f32, left: f32) -> usize {
        let (at, way) = (game.me().pos, game.me().heading);
        let off = way * ahead + at.cross(way) * left;
        game.planet.tiles.at((at + off * TILE_WIDTH).normalize())
    }

    /// Two glaciers alone on a planet, the second coming toward the first `aside` hexagons to its left.
    fn oncoming(levels: [f32; 2], aside: f32) -> Game {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        game.glaciers[1].aggression = None;
        game.world.meteors = 0.0;
        game.planet.shut_rifts();
        let [here, ahead] = [0.0, 30.0].map(|ahead| there(&game, ahead, 0.0));
        let [back, far] = [-6.0, 24.0].map(|ahead| there(&game, ahead, aside));
        lay(&mut game, 0, here, ahead, levels[0]);
        lay(&mut game, 1, far, back, levels[1]);
        game
    }

    #[test]
    fn a_larger_glacier_takes_only_the_hexagons_it_runs_into() {
        let mut seen = Vec::new();
        for aside in 0..20 {
            let mut game = oncoming([3.0, 9.0], aside as f32);
            let (before, mut hit) = (game.glaciers[1].mass, 0);
            while game.minute() < 2.0 {
                game.tick();
                hit += lost(&game, 0);
                assert_eq!(lost(&game, 1), 0, "the larger one loses nothing");
            }
            // Food aside, which is not much here.
            let me = game.me();
            println!(
                "{aside} aside: lost {hit}, size {} left, absorbed {}",
                me.level(),
                me.absorbed
            );
            assert_eq!(me.absorbed, hit == 7);
            if hit == 0 {
                assert_eq!(me.level(), 3);
            } else if !me.absorbed {
                assert!((me.level() as f32 - (3.0 - 0.5 * hit as f32).floor()).abs() <= 1.0);
                assert!(me.cells.len() == me.widths(), "and evened out");
            }
            assert!(hit == 0 || game.glaciers[1].mass > before);
            seen.push(hit);
        }
        // From a clean miss to nothing left, and some in between.
        assert!(seen[0] == 7 && seen.contains(&0) && seen.iter().any(|h| (1..7).contains(h)));
    }

    #[test]
    fn three_hexagons_off_a_glacier_of_size_three_leave_one_of_size_one() {
        let mut game = oncoming([3.0, 9.0], 0.0);
        // The larger one lies across one wing.
        let wing: Vec<u32> = (1..=3)
            .map(|k| game.me().cells.iter().find(|c| c.0 == k).unwrap().1)
            .collect();
        game.glaciers[1].pos = game.me().pos;
        game.glaciers[1].cells = wing.iter().map(|&tile| (0, tile)).collect();
        let spread = |g: &Glacier| g.level() as f32 + g.growth();
        let before = spread(&game.glaciers[1]);
        game.meet(0);
        assert!(lost(&game, 0) == 3 && game.me().level() == 1 && !game.me().absorbed);
        assert_eq!(game.me().cells.len(), 4, "until it evens out");
        assert!((spread(&game.glaciers[1]) - before - 1.5).abs() < 0.01);
        game.meet(0);
        assert_eq!(game.me().level(), 1, "each hexagon only once");
        // Only a head: any hit is the end of it.
        let [here, ahead] = [0.0, 30.0].map(|ahead| there(&game, ahead, 0.0));
        lay(&mut game, 0, here, ahead, 0.0);
        game.glaciers[0].cells[0].1 = wing[0];
        game.meet(1);
        assert!(game.me().absorbed && game.is_over(0));
    }

    #[test]
    fn ice_that_a_glacier_left_feeds_nobody() {
        for left_by in [0, 1] {
            let mut game = oncoming([4.0, 4.0], 60.0);
            for ahead in 0..20 {
                let place = game.planet.tiles.centres[there(&game, ahead as f32, 0.0)];
                for tile in game.planet.tiles.within(place, 6.0 * TILE_WIDTH) {
                    game.planet.freeze(left_by, tile);
                }
            }
            let before = game.me().mass;
            (0..200).for_each(|_| game.tick());
            assert_eq!(game.me().mass, before);
        }
    }

    #[test]
    fn what_a_glacier_leaves_is_part_of_the_land_and_thaws_into_all_its_water() {
        let mut game = Game::new(3);
        game.planet.shut_rifts();
        game.world.meteors = 0.0;
        game.glaciers.truncate(1);
        game.glaciers[0].arrive(5.0);
        let ice = |game: &Game| game.planet.ice.iter().filter(|f| f.is_ice()).count();
        let mut rng = Rng::new(3);
        wander(&mut game, &mut rng, 1500);
        let laid = ice(&game);
        assert!(laid > 500 && game.me().cells.len() == game.me().widths());
        // The glacier goes, and its ice stays where it is.
        game.obey(0, Order::Leave);
        for _ in 0..90 {
            game.tick();
        }
        assert!(game.is_over(0) && ice(&game) == laid);
        // It only thaws in the heat, and every drop goes somewhere.
        let whole = |game: &Game| {
            let planet = &game.planet;
            planet.volume() + planet.vapour + planet.trails().iter().map(|t| t.water()).sum::<f64>()
        };
        let before = whole(&game);
        let warm = Climate {
            heat: 0.6,
            ..game.climate
        };
        for _ in 0..400 {
            (0..pack::SLOTS).for_each(|slot| game.planet.thaw(&warm, slot, 0));
        }
        assert!(ice(&game) == 0 && game.planet.count_sea() > 0);
        assert!((whole(&game) - before).abs() < 1e-3 * before, "{before}");
    }

    #[test]
    fn magma_thaws_the_ice_it_runs_into_and_burns_a_glacier() {
        let mut game = oncoming([4.0, 4.0], 60.0);
        let behind = there(&game, -10.0, 0.0);
        game.planet.freeze(0, behind);
        let (tile, mass) = (game.me().cells[2].1, game.me().mass);
        game.planet.scorched = vec![behind as u32, tile];
        game.scorch();
        assert!(!game.planet.under_ice(behind) && game.planet.under_ice(tile as usize));
        assert!((mass - game.me().mass - MAGMA_BURNS).abs() < 1e-4);
    }

    #[test]
    fn eating_a_whole_mega_city_opens_a_portal() {
        let mut game = Game::new(7);
        game.glaciers[0].arrive(1.0);
        game.glaciers[0].reshape(game.planet.tiles, 0);
        let city: Vec<usize> = game.me().cells.iter().map(|c| c.1 as usize).collect();
        for &tile in &city {
            game.planet.clear(tile);
        }
        let far = game.planet.tiles.at(-game.me().pos);
        game.life.raise_mega(&[&city[..], &[far]].concat());
        game.feed(0);
        assert!(
            !game.events.contains(&Event::Opened { slot: 0 }) && game.planet.portals.is_empty(),
            "one is left"
        );
        for &tile in &city {
            game.planet.clear(tile);
        }
        game.life.raise_mega(&city);
        game.feed(0);
        assert!(game.events.contains(&Event::Opened { slot: 0 }) && game.planet.portals.len() == 1);
        assert!(game.planet.tiles.is_peak(game.planet.portals[0] as usize));
    }

    #[test]
    fn a_portal_can_be_steered_to_and_a_traveller_arrives_big() {
        let mut game = Game::on(World::default(), 7, 12.4);
        assert_eq!((game.me().level(), game.me().cells.len()), (12, 25));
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
            game.glaciers[0].mass = 30.0;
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
            World::from([
                0.5, 1.1, 0.8, 1.4, 1.0, 1.0, 1.0, 0.5, 0.9, 2.0, 0.0, 40.0, 1.0,
            ]),
        ]
        .map(|world| Game::on(world, 5, 0.0));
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
    fn everyone_has_a_name() {
        let mut game = Game::on(World::default(), 5, 0.0);
        assert_eq!(game.name(0), "");
        game.obey(
            0,
            Order::Name(name("Iceberg \u{e9}\u{e9}\u{e9}\u{e9}\u{e9}")),
        );
        assert_eq!(
            game.name(0),
            "Iceberg \u{e9}\u{e9}\u{e9}\u{e9}",
            "no half letter"
        );
        assert_eq!(
            Game::restore(&game.snapshot()).unwrap().name(0),
            game.name(0)
        );
        game.obey(0, Order::Name([255; 16]));
        game.obey(0, Order::Name(name("a\n\u{7}b")));
        assert_eq!(game.name(0), "ab");
        game.obey(0, Order::SetOut(9));
        game.obey(0, Order::Name(name("Zed")));
        assert!(game.roster(None).starts_with("Zed\t9\n"));
        for level in 0..60 {
            game.obey(0, Order::SetOut(level));
            assert_eq!(game.glaciers[0].level(), level as usize);
        }
        game.obey(0, Order::Name(name("Zed")));
        assert_eq!(game.roster(None).lines().count(), RIVALS + 1);
        assert!(
            World::default()
                .first_rivals()
                .all(|name| game.roster(None).contains(name))
        );
        assert!(!game.roster(Some(0)).contains("Zed"));
        let mut names: Vec<_> = (1..=24).map(|slot| rival::name(slot, 0)).collect();
        names.extend((1..=24).map(|slot| rival::name(slot, 1)));
        assert!(
            names
                .iter()
                .all(|name| !name.is_empty() && name.len() <= 16)
        );
        names.truncate(24);
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 24, "no two rivals share one");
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

        let mut same = Game::restore(&game.snapshot()).unwrap();
        for game in [&mut game, &mut same] {
            game.obey(0, Order::SetOut(3));
            for _ in 0..300 {
                game.tick();
            }
        }
        assert!(!game.is_over(0) && game.me().level() == 3 && game.ticks == 1200);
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
        // Prey ahead of a hunter, going the other way.
        let [here, far] = [0.0, 40.0].map(|ahead| there(&game, ahead, 0.0));
        lay(&mut game, 1, here, far, 8.0);
        lay(&mut game, 0, far, here, 5.0);
        let away = game.me().pos.distance(game.glaciers[1].pos);
        let target = game.me().pos + game.me().heading * 0.6 * away;
        let target = game.planet.tiles.at(target.normalize());
        let hunts = |aggression| {
            let picks =
                (0..10).map(|seed| rival::choose(&game, 1, aggression, &mut Rng::new(seed)));
            picks.filter(|&t| t == target).count()
        };
        assert_eq!([0.0, 1.0].map(hunts), [0, 10]);
    }

    #[test]
    fn rivals_live_grow_and_meet_and_others_take_their_place() {
        let mut game = Game::new(11);
        let (mut widest, mut gone) = (0, 0);
        while game.minute() < 25.0 {
            // The player only watches.
            game.glaciers[0].mass = 0.0;
            let before: Vec<bool> = game.glaciers.iter().map(Glacier::has_melted).collect();
            game.tick();
            let died = game.glaciers.iter().zip(before).skip(1);
            gone += died.filter(|(g, before)| g.has_melted() && !before).count();
            widest = widest.max(game.glaciers[1..].iter().map(|g| g.level()).max().unwrap());
        }
        let alive = game.glaciers[1..]
            .iter()
            .filter(|g| !g.has_melted())
            .count();
        println!("{alive} rivals alive, {gone} gone, widest {widest}");
        assert!(alive >= RIVALS / 2 && widest >= 4);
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
        assert_eq!(game.free_slot(|slot| slot == 0), Some(one));
        // Orders that make no sense do nothing.
        game.obey(two, Order::Select(u32::MAX));
        game.obey(60, Order::Steer(Steer::Left));
        let packed = |order| postcard::to_stdvec(&order).unwrap().len();
        assert_eq!([Order::Leave, Order::Select(400_000)].map(packed), [1, 4]);
    }
}

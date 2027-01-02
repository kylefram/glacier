//! The ground, the water, ice and snow on it, and the magma that builds mountains. Heights are in
//! levels, and amounts of water and magma in hexagons one level deep.

use crate::Rng;
use crate::climate::{BOILS, Climate, FREEZES, turns};
use crate::glacier::Steer;
use crate::life::{FARM, Life};
use crate::pack::exact::{sin_cos, squared};
use crate::pack::{Bits, Frost, PARTS, SLOTS, parts};
use crate::params::food::SNOW_WATER;
use crate::params::game::YOUNG;
use crate::params::glacier::{SPRINGS, THAWS};
pub use crate::params::planet::*;
use crate::tiles::{SELF, TILE_COUNT, TILE_WIDTH, Tiles};
use glam::{DVec3, Vec3};
use noise::{Fbm, MultiFractal, NoiseFn, Perlin};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

/// Farther from water than life can reach.
pub const DRY: u8 = u8::MAX;
/// In place of a time: the river there froze. 0 is never, so times count from 2.
const FROZEN: u16 = 1;

// ---- How it works, rather than how it plays, which params.csv has.

/// Basins lie this near the equator, as the sine of the latitude, and this far apart in planet radii.
const TROPICS: f32 = 0.55;
const BASIN_APART: f32 = 0.45;
/// How steeply the sides of a basin may rise from its bottom, in levels for each hexagon.
const BASIN_SLOPE: f32 = 0.12;
/// Hollows deeper than this, closed off by new mountains, hold water of their own.
const HOLLOW: f32 = 3.0;
/// Turns between finding new ways down for water while the ground moves.
const DRAIN_EVERY: u32 = 12;

/// The most hexagons that a sea can take in one turn.
const FLOOD_MOST: usize = 900;
/// Water only takes land that lies this many levels below it, or shores would flicker.
const SHORE: f32 = 0.1;
/// Freezing water only floods land once it stands this many levels above it.
const ICE_DAM: f32 = 3.0;
/// Water deeper than this is drawn darker.
const DEEP: f32 = 1.5;
/// Share of the water in the seas that seeps away each turn while they cover more than SEA_MOST.
const SEEPS: f64 = 0.01;

/// Snow falls this near the poles or nearer, as the sine of the latitude, in this many drifts a turn,
/// each this many hexagons in radius. Those there at first hold this much water each.
const SNOW_NEAR: f32 = 0.88;
const DRIFTS: usize = 12;
const DRIFT: f32 = 4.0;
const FIRST_NEAR: f32 = 0.72;
const FIRST_WATER: f64 = 15.0;
/// Hexagons of thawing ice for each river that springs from it, at least.
const SPRING_APART: f32 = 30.0;
/// Turns that ice on land takes to thaw once it is warm there.
const ICE_LASTS: usize = 100;
/// Ground lowered by this many levels gathers snow, which holds this much water for each of them. A share
/// of the ground is looked at each turn.
const DIVOT: f32 = 1.0;
const DIVOT_WATER: f32 = 0.1;
const DIVOTS_EVERY: usize = 15;

/// The most rifts open at once.
const RIFTS: usize = 12;
/// How likely the next rift of an older planet is one that wakes again, and for what share of the time.
const RIFT_WAKES: f32 = 0.5;
const WAKES_FOR: f32 = 0.4;
/// Least distance from where any earlier one began, in planet radii.
const RIFT_APART: f32 = 0.14;
/// A rift only bends toward ground that is lower by this many levels.
const RIFT_STRAIGHT: f32 = 0.8;
/// Lesser cracks branch off a rift: how long they are, and how far apart, in hexagons.
const SPUR: (f32, f32) = (4.0, 16.0);
const SPUR_EVERY: (f32, f32) = (4.0, 10.0);
/// Magma runs on where the next hexagon is lower by more than this many levels, from rock to rock.
const CARRIES: (f32, f32) = (0.5, 4.0);

/// Land beside a river crumbles until it stands no more than this many levels above it: soil, and rock.
const BANKS: (f32, f32) = (1.5, 4.0);
/// Where anything has grown the ground is soft down to this many levels.
const SOIL: f32 = 2.0;
/// How deep glaciers cut soil, as a share of how deep they cut rock.
const SOFT: f32 = 0.5;
/// Share of what stands in its way that a glacier cuts off each time it clears the ground.
const DIGS: f32 = 0.3;

/// Depth of a crater in levels for each hexagon of its radius, and the height of its rim as a share of that.
const CRATER_DEPTH: f32 = 0.4;
const CRATER_RIM: f32 = 0.35;

/// What a hexagon looks like, in the order of the covers in params.csv.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Cover {
    Rock,
    Snow,
    DeepSnow,
    IceSheet,
    Sea,
    DeepSea,
    River,
    Desert,
    Magma,
    /// Magma that has set.
    Basalt,
    /// One of the 12 pentagons, which nothing can enter.
    Stone,
    Grass,
    Forest,
    Farm,
    Town,
    City,
    Metropolis,
    /// A city of the future.
    Future,
    /// A mega-city, which spreads by itself.
    Mega,
    /// Under a glacier.
    Glacier,
}

/// A stretch of water with one level.
#[derive(Default, Serialize, Deserialize)]
struct Sea {
    /// Every hexagon under it. `Planet::sea` tells the same.
    #[serde(skip)]
    tiles: Vec<u32>,
    level: f32,
    volume: f64,
    /// A place in the list without a sea is free for the next one.
    exists: bool,
}

/// A long crack in the deepest ground, where magma wells up and builds a mountain range.
#[derive(Serialize, Deserialize)]
struct Rift {
    /// The hexagons along it, and how much of the magma each gets.
    line: Vec<u32>,
    pours: Vec<u8>,
    turns_left: u16,
}

/// What the seed of a planet tells about it. It never changes, so nobody has to send or save it.
#[derive(Default)]
struct Ground {
    /// Height of the ground when the planet was new, in parts of a level.
    first: Vec<u16>,
    /// How much warmer it is than elsewhere on the same latitude and height, from -127 to 127.
    weather: Vec<i8>,
    /// How far from water each hexagon can be and still be damp: soils differ.
    reach: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct Planet {
    #[serde(skip, default = "Tiles::shared")]
    pub tiles: &'static Tiles,
    #[serde(skip)]
    ground: Ground,
    seed: u32,
    /// Levels of the lowest and the highest ground when it was new. Nothing wears down below the lowest.
    lowest: f32,
    highest: f32,

    /// How much each hexagon has risen since, in parts of a level.
    risen: Vec<i16>,
    /// The place in its ring of the hexagon that water runs on to. SELF at the bottom of a basin.
    down: Vec<u8>,
    /// Where water gathers.
    basins: Vec<u32>,
    /// The ground has changed since the ways down were found.
    shifted: bool,

    /// The number of the sea over each hexagon, or 0.
    sea: Vec<u16>,
    seas: Vec<Sea>,
    /// How readily new water still comes to the planet: 1 while it is dry, 0 once the seas are full.
    thirst: f32,
    /// Water in the air.
    pub vapour: f64,
    /// Deep snow on land: the water it holds, in parts of a level.
    drifts: Vec<u16>,
    /// When water last ran down each hexagon, and those where that was within DAMP_LASTS.
    streamed: Vec<u16>,
    #[serde(skip)]
    rivers: Vec<u32>,
    /// The cold spell in which a glacier last took the fresh snow from each hexagon.
    snow_taken: Vec<u8>,
    /// Cold spells so far, and whether this is one.
    spell: u8,
    icy: bool,
    /// Ground lowered enough to gather snow, where some lies.
    snowy: Bits,
    /// Until when each hexagon is damp, and how far from water it was when last looked at.
    damp_until: Vec<u16>,
    steps: Vec<u8>,

    rifts: Vec<Rift>,
    /// Those that have run dry, but may wake again.
    asleep: Vec<Rift>,
    /// Where each rift so far began, to spread them out.
    rifted: Vec<u32>,
    /// How likely rifts are to open, as a multiple of what is normal.
    pub restless: f32,
    /// Until when the magma on each hexagon glows, and where it has set.
    molten_until: Vec<u16>,
    pub basalt: Bits,
    pub desert: Bits,
    /// Where something has grown since magma was last there.
    pub soil: Bits,

    /// The ice on each hexagon where a glacier lies or has been.
    pub ice: Vec<Frost>,
    /// The same by the slot of the glacier that left it.
    trails: Vec<Trail>,
    /// The hexagons where magma ran into ice in the last turn.
    #[serde(skip)]
    pub scorched: Vec<u32>,
    /// Goes up whenever ice comes or goes.
    #[serde(skip)]
    pub shifts: u32,
    /// Rocks that meteors left, and the radius of the crater of each in hexagons.
    pub meteorites: Vec<(u32, f32)>,
    /// The pentagons where a portal is open.
    pub portals: Vec<u32>,
    turns: u32,
    #[cfg(test)]
    shut: bool,
}

/// The ice that glaciers in one slot have frozen. All but the hexagons that one lies on now is part of the
/// land: it stays when that glacier has gone, thaws in the heat, and feeds nobody.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Trail {
    /// Its hexagons, newest first, and some where the ice is gone by now, as `Planet::ice` tells.
    #[serde(skip)]
    pub ice: VecDeque<(u32, Frost)>,
    /// How many were ever frozen, and how many still are.
    laid: u32,
    left: u32,
    /// Water in all of it together, in hexagons one level deep.
    water: f64,
    /// Hexagons thawed, not yet enough for a whole one.
    melted: f32,
}

impl Trail {
    #[cfg(test)]
    pub fn water(&self) -> f64 {
        self.water
    }
}

/// What a meteorite does for the glacier that takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gift {
    Width,
    /// For a while.
    Speed,
    /// A view of the whole globe, for a while. The rules only keep the time.
    Sight,
}

/// What the meteorite on a hexagon gives.
pub fn gift(rock: u32) -> Gift {
    [Gift::Speed, Gift::Width, Gift::Sight][rock as usize % 3]
}

/// Works through hexagons from the lowest up.
#[derive(PartialEq)]
struct ByHeight(f32, usize);
impl Eq for ByHeight {}
impl Ord for ByHeight {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}
impl PartialOrd for ByHeight {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
type Lowest = BinaryHeap<Reverse<ByHeight>>;

/// Lowers ground until no hexagon is more than `most` of it above any neighbour.
fn smooth(
    tiles: &Tiles,
    heights: &mut [f32],
    from: impl Iterator<Item = usize>,
    most: impl Fn(usize) -> f32,
) {
    let mut open: Lowest = from.map(|t| Reverse(ByHeight(heights[t], t))).collect();
    while let Some(Reverse(ByHeight(height, tile))) = open.pop() {
        if height > heights[tile] {
            continue; // lowered since
        }
        for next in tiles.ring(tile) {
            let most = height + most(next);
            if heights[next] > most {
                heights[next] = most;
                open.push(Reverse(ByHeight(heights[next], next)));
            }
        }
    }
}

/// Picks the lowest places near the equator, well apart, for water to gather in.
fn basins(tiles: &Tiles, heights: &[f32]) -> Vec<u32> {
    let mut low: Vec<usize> = (0..TILE_COUNT)
        .filter(|&t| tiles.centres[t].y.abs() < TROPICS && !tiles.is_peak(t))
        .collect();
    low.sort_by(|&a, &b| heights[a].total_cmp(&heights[b]));
    let mut found: Vec<u32> = Vec::new();
    for tile in low {
        let apart =
            |&b: &u32| tiles.centres[b as usize].distance(tiles.centres[tile]) > BASIN_APART;
        if found.len() < BASINS && found.iter().all(apart) {
            found.push(tile as u32);
        }
    }
    found
}

/// Hexagons sorted roughly by height, which is much quicker than exactly. Nothing goes in lower than
/// what has come out.
struct Buckets(Vec<Vec<(f32, u32)>>, usize);

/// Buckets for each level of height.
const FINENESS: f32 = 64.0;

impl Buckets {
    fn push(&mut self, height: f32, tile: usize) {
        let i = ((height * FINENESS) as usize).max(self.1);
        if self.0.len() <= i {
            self.0.resize_with(i + 1, Vec::new);
        }
        self.0[i].push((height, tile as u32));
    }

    fn pop(&mut self) -> Option<(f32, usize)> {
        while self.1 < self.0.len() {
            if let Some((height, tile)) = self.0[self.1].pop() {
                return Some((height, tile as usize));
            }
            self.1 += 1;
        }
        None
    }
}

/// Finds the way down to the basins from everywhere, and the least height that water reaches on it.
fn drain(tiles: &Tiles, mut brim: Vec<f32>, basins: &[u32]) -> (Vec<u8>, Vec<f32>) {
    const UNKNOWN: u8 = u8::MAX;
    let mut down = vec![UNKNOWN; TILE_COUNT];
    let mut open = Buckets(Vec::new(), 0);
    for &tile in basins {
        down[tile as usize] = SELF;
        open.push(brim[tile as usize], tile as usize);
    }
    while let Some((height, tile)) = open.pop() {
        for upper in tiles.ring(tile) {
            if down[upper] == UNKNOWN && !tiles.is_peak(upper) {
                down[upper] = tiles.place(upper, tile);
                brim[upper] = brim[upper].max(height);
                open.push(brim[upper], upper);
            }
        }
    }
    for tile in tiles.peaks() {
        brim[tile] = tiles.ring(tile).map(|t| brim[t]).sum::<f32>() / 5.0;
        down[tile] = 0;
    }
    (down, brim)
}

impl Ground {
    /// The ground that belongs to a seed, with the ways down and the basins at first.
    fn new(seed: u32, lowest: f32, highest: f32) -> (Self, Vec<u8>, Vec<u32>) {
        let tiles = Tiles::shared();
        let layer =
            |n: u32, octaves| Fbm::<Perlin>::new(seed.wrapping_add(n * 7919)).set_octaves(octaves);
        let (land, hills, weather) = (layer(0, 3), layer(1, 3), layer(2, 3));
        let raw = tiles.centres.iter().map(|c| {
            let at: DVec3 = c.as_dvec3();
            let north = at.y.abs();
            land.get((at * LAND_SCALE).to_array())
                + HILLS.1 as f64 * hills.get((at * HILLS.0 as f64).to_array())
                + POLE_HEIGHT * north * north.sqrt()
        });
        let raw: Vec<f64> = raw.collect();
        let low = raw.iter().copied().fold(f64::MAX, f64::min);
        let high = raw.iter().copied().fold(f64::MIN, f64::max);
        let scaled = raw
            .iter()
            .map(|h| lowest + ((h - low) / (high - low)) as f32 * (highest - lowest));
        let mut heights: Vec<f32> = scaled.collect();
        let basins = basins(tiles, &heights);
        for &tile in &basins {
            heights[tile as usize] = lowest;
        }
        // Steeper here and gentler there, which gives seas ragged shores.
        let slope = |t: usize| {
            let rough = weather.get((tiles.centres[t].as_dvec3() * 9.0).to_array()) as f32;
            BASIN_SLOPE * (highest - lowest) / LEVELS * (1.0 + 3.0 * rough).clamp(0.15, 2.5)
        };
        let bottoms = basins.iter().map(|&t| t as usize);
        smooth(tiles, &mut heights, bottoms, slope);
        smooth(tiles, &mut heights, 0..TILE_COUNT, |_| 1.0);
        // At first every hollow but the basins is filled.
        let (down, heights) = drain(tiles, heights, &basins);
        let noise = |scale: f64| {
            let weather = &weather;
            let there = move |c: &Vec3| weather.get((c.as_dvec3() * scale).to_array()) as f32;
            tiles.centres.iter().map(there)
        };
        let reach = |n: f32| (DAMP_REACH as f32 * (0.5 + 1.2 * n).clamp(0.15, 1.0)) as u8;
        let ground = Self {
            first: heights.iter().map(|&h| parts(h) as u16).collect(),
            weather: noise(5.0).map(|n| (n * 127.0) as i8).collect(),
            reach: noise(14.0).map(reach).collect(),
        };
        (ground, down, basins)
    }
}

impl Planet {
    pub fn new(seed: u32) -> Self {
        Self::between(seed, 0.0, LEVELS)
    }

    /// New ground whose lowest and highest points lie at these levels.
    pub fn between(seed: u32, lowest: f32, highest: f32) -> Self {
        let (ground, down, basins) = Ground::new(seed, lowest, highest);
        Self {
            tiles: Tiles::shared(),
            ground,
            seed,
            lowest,
            highest,
            risen: vec![0; TILE_COUNT],
            down,
            basins,
            shifted: false,
            sea: vec![0; TILE_COUNT],
            seas: Vec::new(),
            thirst: 1.0,
            vapour: 0.0,
            drifts: vec![0; TILE_COUNT],
            streamed: vec![0; TILE_COUNT],
            rivers: Vec::new(),
            snow_taken: vec![0; TILE_COUNT],
            spell: 1,
            icy: true,
            snowy: Bits::new(TILE_COUNT),
            damp_until: vec![0; TILE_COUNT],
            steps: vec![DRY; TILE_COUNT],
            rifts: Vec::new(),
            asleep: Vec::new(),
            rifted: Vec::new(),
            restless: 1.0,
            molten_until: vec![0; TILE_COUNT],
            basalt: Bits::new(TILE_COUNT),
            desert: Bits::new(TILE_COUNT),
            soil: Bits::new(TILE_COUNT),
            ice: vec![Frost::default(); TILE_COUNT],
            trails: vec![Trail::default(); SLOTS],
            scorched: Vec::new(),
            shifts: 0,
            meteorites: Vec::new(),
            portals: Vec::new(),
            turns: 0,
            #[cfg(test)]
            shut: false,
        }
    }

    /// Works out again what a snapshot leaves out.
    pub fn complete(&mut self) {
        self.ground = Ground::new(self.seed, self.lowest, self.highest).0;
        for (tile, &sea) in self.sea.iter().enumerate() {
            if sea > 0 {
                self.seas[sea as usize - 1].tiles.push(tile as u32);
            }
        }
        // Also those that ran dry since the last turn, which `freeze_rivers` still has to clear.
        let runs = |&t: &u32| self.streamed[t as usize] > FROZEN;
        self.rivers = (0..TILE_COUNT as u32).filter(runs).collect();
        let ice = self.ice.iter().enumerate();
        let mut ice: Vec<_> = ice.filter(|(_, frost)| frost.is_ice()).collect();
        ice.sort_by_key(|(_, frost)| Reverse(frost.at()));
        for (tile, &frost) in ice {
            self.trails[frost.slot() as usize]
                .ice
                .push_back((tile as u32, frost));
        }
    }

    /// Whether a snapshot fits this planet at all.
    pub fn is_whole(&self) -> bool {
        let seas = self.seas.len() as u16;
        let whole = |count: usize| count == TILE_COUNT;
        whole(self.risen.len())
            && whole(self.down.len())
            && whole(self.sea.len())
            && whole(self.ice.len())
            && self.trails.len() == SLOTS
            && self.sea.iter().all(|&sea| sea <= seas)
    }

    // ---- What is where

    /// How far apart its lowest and highest ground were at first, against a normal planet. Everything
    /// wears down that much faster.
    pub fn rugged(&self) -> f32 {
        (self.highest - self.lowest) / LEVELS
    }

    /// In levels.
    pub fn height(&self, tile: usize) -> f32 {
        (self.ground.first[tile] as i32 + self.risen[tile] as i32) as f32 / PARTS
    }

    /// How far it has been lowered, in levels.
    fn cut(&self, tile: usize) -> f32 {
        -self.risen[tile] as f32 / PARTS
    }

    /// Water in deep snow or ice on land, in levels.
    pub fn drift(&self, tile: usize) -> f32 {
        self.drifts[tile] as f32 / PARTS
    }

    pub fn under_ice(&self, tile: usize) -> bool {
        self.ice[tile].is_ice()
    }

    /// What its place alone makes of the weather there, whatever the latitude and height.
    pub fn weather(&self, tile: usize) -> f32 {
        WEATHER * self.ground.weather[tile] as f32 / 127.0
    }

    pub fn slope(&self, tile: usize, to: usize) -> f32 {
        self.height(to) - self.height(tile)
    }

    pub fn warmth(&self, climate: &Climate, tile: usize) -> f32 {
        // The highest ground is as cold on every planet.
        climate.heat + self.weather(tile) + POLE_COLD * (0.5 - squared(self.tiles.centres[tile].y))
            - ALTITUDE_COLD / self.rugged() * self.height(tile)
    }

    /// Snow lies here, and water is ice.
    pub fn is_cold(&self, climate: &Climate, tile: usize) -> bool {
        self.warmth(climate, tile) < FREEZES
    }

    /// Water boils away here, and nothing can live without it.
    pub fn is_boiling(&self, climate: &Climate, tile: usize) -> bool {
        self.warmth(climate, tile) > BOILS
    }

    /// The time in the form that hexagons remember it.
    fn now(climate: &Climate) -> u16 {
        climate.turn() + 2
    }

    pub fn is_sea(&self, tile: usize) -> bool {
        self.sea[tile] > 0
    }

    pub fn is_molten(&self, climate: &Climate, tile: usize) -> bool {
        Self::now(climate) < self.molten_until[tile]
    }

    pub fn is_open_sea(&self, climate: &Climate, tile: usize) -> bool {
        self.is_sea(tile) && !self.is_cold(climate, tile)
    }

    pub fn is_river(&self, climate: &Climate, tile: usize) -> bool {
        self.ran_within(climate, tile, RIVER_LASTS) && !self.is_cold(climate, tile)
    }

    /// Whether water ran here in the last so many minutes, and has not frozen since.
    fn ran_within(&self, climate: &Climate, tile: usize, minutes: f32) -> bool {
        let since = Self::now(climate).saturating_sub(self.streamed[tile]);
        self.streamed[tile] > FROZEN && since < turns(minutes)
    }

    pub fn is_damp(&self, climate: &Climate, tile: usize) -> bool {
        Self::now(climate) < self.damp_until[tile]
    }

    fn has_fresh_snow(&self, climate: &Climate, tile: usize) -> bool {
        self.snow_taken[tile] < self.spell && self.is_cold(climate, tile)
    }

    pub fn depth(&self, tile: usize) -> f32 {
        match self.sea[tile] {
            0 => 0.0,
            i => (self.seas[i as usize - 1].level - self.height(tile)).max(0.0),
        }
    }

    /// How a hexagon looks, unless something living shows there.
    pub fn cover(&self, climate: &Climate, tile: usize) -> Cover {
        let cold = self.is_cold(climate, tile);
        if self.tiles.is_peak(tile) {
            Cover::Stone
        } else if self.is_molten(climate, tile) {
            Cover::Magma
        } else if self.is_sea(tile) {
            match self.depth(tile) {
                _ if cold => Cover::IceSheet,
                depth if depth > DEEP => Cover::DeepSea,
                _ => Cover::Sea,
            }
        } else if self.drifts[tile] > 0 {
            // A frozen river, or snow that fell.
            if self.streamed[tile] == FROZEN {
                return Cover::IceSheet;
            }
            Cover::DeepSnow
        } else if self.has_fresh_snow(climate, tile) {
            Cover::Snow
        } else if self.is_river(climate, tile) {
            Cover::River
        } else if self.desert.get(tile) {
            Cover::Desert
        } else if self.basalt.get(tile) {
            Cover::Basalt
        } else {
            Cover::Rock
        }
    }

    /// Puts ground at a height, for tests.
    #[cfg(test)]
    pub fn set_height(&mut self, tile: usize, to: f32) {
        self.raise(tile, to - self.height(tile));
    }

    #[cfg(test)]
    fn level_at(&self, tile: usize) -> f32 {
        self.seas[self.sea[tile] as usize - 1].level
    }

    pub fn count_sea(&self) -> usize {
        self.seas.iter().map(|sea| sea.tiles.len()).sum()
    }

    /// Water in all seas.
    pub fn volume(&self) -> f64 {
        self.seas.iter().map(|sea| sea.volume).sum()
    }

    // ---- What a glacier does to it

    /// Takes all snow and ice from a hexagon. Returns the water in it, and how deep that was as
    /// an ice sheet or drift rather than fresh snow.
    pub fn take_ice(&mut self, climate: &Climate, tile: usize) -> (f32, f32) {
        let (mut water, mut deep) = (0.0, 0.0);
        if self.has_fresh_snow(climate, tile) && !self.is_sea(tile) {
            self.snow_taken[tile] = self.spell;
            // Some is left, however little, to tell that there was snow to eat.
            water += SNOW_WATER * self.thirst.max(0.01);
        }
        deep += self.take_drift(tile);
        if self.is_sea(tile) && self.is_cold(climate, tile) {
            let depth = self.depth(tile) as f64;
            let sea = &mut self.seas[self.sea[tile] as usize - 1];
            let depth = depth.min(sea.volume);
            sea.volume -= depth;
            deep += depth as f32;
            self.sea[tile] = 0; // `settle` drops it from the list
            self.snow_taken[tile] = self.spell;
        }
        (water + deep, deep)
    }

    /// Lets water run down from a hexagon to the sea, or into the air when it is too hot.
    /// Returns the way it took.
    pub fn pour(&mut self, climate: &Climate, from: usize, water: f64) -> Vec<usize> {
        let way = self.run_off(climate, from, water);
        self.wear(&way);
        way
    }

    /// The same without wearing down the ground.
    fn run_off(&mut self, climate: &Climate, from: usize, water: f64) -> Vec<usize> {
        if self.is_boiling(climate, from) {
            self.vapour += water;
            return Vec::new();
        }
        let mut way = vec![from];
        loop {
            let tile = way[way.len() - 1];
            let next = self.tiles.way(tile, self.down[tile]);
            if next == tile && !self.is_sea(tile) {
                self.fill(tile);
            }
            if self.is_sea(tile) {
                self.seas[self.sea[tile] as usize - 1].volume += water;
                break;
            }
            if !self.ran_within(climate, tile, DAMP_LASTS) {
                self.rivers.push(tile as u32);
            }
            self.streamed[tile] = Self::now(climate);
            way.push(next);
        }
        way
    }

    // ---- Erosion

    /// A river cuts into its bed, from its mouth up, and its banks crumble into it.
    fn wear(&mut self, way: &[usize]) {
        for pair in way.windows(2).rev() {
            let (tile, next) = (pair[0], pair[1]);
            let least = self.height(next) + self.depth(next);
            self.lower(
                tile,
                (self.height(tile) - RIVER_CUTS * self.rugged()).max(least),
            );
            for bank in self.tiles.ring(tile) {
                let steep = if self.is_soft(bank) { BANKS.0 } else { BANKS.1 };
                if self.height(bank) > self.height(tile) + steep && !self.is_sea(bank) {
                    self.lower(bank, self.height(tile) + steep);
                    self.shifted = true;
                }
            }
        }
    }

    /// A glacier cuts off part of what stands higher than this in its way.
    pub fn dig(&mut self, tile: usize, most: f32) {
        let over = self.height(tile) - most;
        if over > 0.0 && !self.is_sea(tile) {
            self.lower(tile, most + (over * (1.0 - DIGS) - 0.02).max(0.0));
            self.shifted = true;
        }
    }

    /// A glacier cuts a valley with a round floor, `depth` levels deeper in the middle.
    pub fn grind(&mut self, middle: Vec3, half_width: f32, depth: f32) {
        let depth = depth * self.rugged();
        for tile in self
            .tiles
            .within(middle, half_width + SOFT_REACH * TILE_WIDTH)
        {
            if self.is_sea(tile) {
                continue;
            }
            // In hexagons from the edge of the ice.
            let away = self.tiles.centres[tile].distance(middle) - half_width;
            let away = (away / TILE_WIDTH).max(0.0);
            if self.is_soft(tile) {
                let cut = depth * SOFT * squared(1.0 - away / SOFT_REACH);
                self.lower(tile, self.height(tile) - cut);
            } else if away < 1.2 {
                // Sheer walls: half as deep on the hexagon beside it, and nothing further off.
                let cut = if away == 0.0 { depth } else { 0.5 * depth };
                self.lower(tile, self.height(tile) - cut);
            }
        }
        self.shifted = true;
    }

    // ---- The ice of glaciers

    /// Freezes a hexagon under a glacier, which takes over the water of any older ice there.
    pub fn freeze(&mut self, slot: u8, tile: usize) {
        let water = self.clear(tile);
        let trail = &mut self.trails[slot as usize];
        trail.laid += 1;
        trail.left += 1;
        trail.water += water;
        self.ice[tile] = Frost::new(slot, trail.laid);
        trail.ice.push_front((tile as u32, self.ice[tile]));
        self.shifts += 1;
    }

    /// Takes the ice of a glacier off a hexagon. Returns the water in it.
    pub fn clear(&mut self, tile: usize) -> f64 {
        let frost = std::mem::take(&mut self.ice[tile]);
        if !frost.is_ice() {
            return 0.0;
        }
        self.shifts += 1;
        let trail = &mut self.trails[frost.slot() as usize];
        let water = trail.water / trail.left as f64;
        trail.left -= 1;
        trail.water -= water;
        water
    }

    /// Water that a glacier has taken stays in the ice it leaves.
    pub fn soak(&mut self, slot: u8, water: f64) {
        self.trails[slot as usize].water += water;
    }

    pub fn trails(&self) -> &[Trail] {
        &self.trails
    }

    /// One turn of thawing for the ice of a slot, the oldest first. The newest hexagons, which a glacier still
    /// lies on, stay. The water runs off in rivers all along it.
    pub fn thaw(&mut self, climate: &Climate, slot: usize, lies_on: usize) {
        let (heat, ice) = (climate.thaw(), &self.ice);
        let trail = &mut self.trails[slot];
        if heat == 0.0 || trail.left as usize <= lies_on {
            return;
        }
        trail
            .ice
            .retain(|&(tile, frost)| ice[tile as usize] == frost);
        let free = trail.ice.len() - lies_on;
        trail.melted += (THAWS.0 * free as f32 + THAWS.1) * heat;
        let count = (trail.melted as usize).min(free);
        trail.melted = (trail.melted - count as f32).min(1.0);
        let most = 1.0 + SPRINGS * heat;
        let springs = most.min(free as f32 / SPRING_APART).max(1.0) as usize;
        let at = |i: usize| trail.ice[lies_on + free * i / springs - 1].0;
        let springs: Vec<u32> = (1..=springs).map(at).collect();
        let gone = trail.ice.split_off(trail.ice.len() - count);
        let water: f64 = gone
            .iter()
            .map(|&(tile, _)| self.clear(tile as usize))
            .sum();
        for &spring in &springs {
            self.pour(climate, spring as usize, water / springs.len() as f64);
        }
    }

    pub fn is_soft(&self, tile: usize) -> bool {
        self.soil.get(tile) && self.cut(tile) < SOIL
    }

    /// Rivers and seas wash down the soil around them, the less the farther off.
    fn wash(&mut self, damp: &[u32]) {
        for &tile in damp {
            let tile = tile as usize;
            let steps = self.steps[tile];
            if steps as f32 >= SOFT_REACH {
                break; // they are in order
            }
            if steps == 0 || !self.is_soft(tile) || self.under_ice(tile) {
                continue;
            }
            // Never below what lies between it and the water.
            let nearer = self.tiles.ring(tile).filter(|&t| self.steps[t] < steps);
            let least = nearer.map(|t| self.height(t) + self.depth(t));
            let spare = self.height(tile) - least.fold(0.0, f32::max) - 0.1;
            let by = WASH * self.rugged() * squared(1.0 - (steps - 1) as f32 / SOFT_REACH);
            if spare > 0.0 {
                self.lower(tile, self.height(tile) - by.min(spare));
            }
        }
    }

    /// Wears ground down to a height, if it is above it.
    fn lower(&mut self, tile: usize, to: f32) {
        let cut = self.height(tile) - to.max(self.lowest);
        if cut > 0.0 {
            self.raise(tile, -cut);
        }
    }

    fn raise(&mut self, tile: usize, by: f32) {
        if !self.tiles.is_peak(tile) {
            let risen = self.risen[tile] as i32 + parts(by);
            // Never below 0, nor higher than it can be counted.
            let lowest = -(self.ground.first[tile] as i32);
            self.risen[tile] = risen.max(lowest).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        }
    }

    /// Forgets times that have passed, a share of the planet each turn. Zeros take no room in a snapshot.
    fn forget(&mut self, climate: &Climate) {
        let (now, phase) = (Self::now(climate), self.turns as usize % DIVOTS_EVERY);
        for tile in (phase..TILE_COUNT).step_by(DIVOTS_EVERY) {
            for until in [&mut self.damp_until[tile], &mut self.molten_until[tile]] {
                if *until <= now {
                    *until = 0;
                }
            }
        }
    }

    /// Snow gathers in craters and ravines while it is cold, and becomes water there when it melts.
    fn thaw_divots(&mut self, climate: &Climate) {
        let phase = self.turns as usize % DIVOTS_EVERY;
        for tile in (phase..TILE_COUNT).step_by(DIVOTS_EVERY) {
            if self.cut(tile) < DIVOT {
                continue;
            }
            if self.is_cold(climate, tile) {
                let lies = self.has_fresh_snow(climate, tile)
                    && !self.is_sea(tile)
                    && !self.under_ice(tile);
                self.snowy.set(tile, lies);
                continue;
            }
            let mut water = self.take_drift(tile);
            // A glacier may have taken it since.
            if self.snowy.take(tile) && self.snow_taken[tile] < self.spell {
                self.snow_taken[tile] = self.spell;
                water += DIVOT_WATER * self.cut(tile) * self.thirst;
            }
            if water > 0.0 {
                self.run_off(climate, tile, water as f64);
            }
        }
    }

    // ---- Meteors

    /// Digs a crater `radius` hexagons across its half, with a raised rim, and leaves a rock in it.
    /// Returns false, having done nothing, if a glacier lies there or one of the pentagons.
    pub fn strike(&mut self, at: Vec3, radius: f32, climate: &Climate, life: &mut Life) -> bool {
        let hit = self.tiles.within(at, 1.4 * radius * TILE_WIDTH);
        if hit
            .iter()
            .any(|&t| self.under_ice(t) || self.tiles.is_peak(t))
        {
            return false;
        }
        let depth = CRATER_DEPTH * radius;
        for tile in hit {
            let off = self.tiles.centres[tile].distance(at) / (radius * TILE_WIDTH);
            let luck = (tile as u32).wrapping_mul(0x85EB_CA6B) as f32 / u32::MAX as f32;
            life.kill(tile);
            self.vapour += self.take_drift(tile) as f64;
            self.snow_taken[tile] = self.spell;
            let rim = CRATER_RIM * depth * (0.7 + 0.6 * luck);
            if off < 1.0 {
                let floor =
                    self.height(tile) + rim * squared(squared(off)) - depth * (1.0 - off * off);
                self.lower(tile, floor);
                if off < 0.6 {
                    self.molten_until[tile] = Self::now(climate) + turns(GLOWS * (1.0 + luck));
                }
            } else {
                self.raise(tile, rim * (1.4 - off) / 0.4);
            }
        }
        self.meteorites.push((self.tiles.at(at) as u32, radius));
        self.shifted = true;
        true
    }

    /// A new sea begins, still empty.
    fn fill(&mut self, tile: usize) {
        let free = self.seas.iter().position(|sea| !sea.exists);
        let i = free.unwrap_or_else(|| {
            self.seas.push(Sea::default());
            self.seas.len() - 1
        });
        self.seas[i] = Sea {
            tiles: vec![tile as u32],
            level: self.height(tile),
            volume: 0.0,
            exists: true,
        };
        self.sea[tile] = i as u16 + 1;
    }

    // ---- What happens by itself

    pub fn turn(&mut self, rng: &mut Rng, climate: &Climate, life: &mut Life) {
        self.turns += 1;
        self.well_up(rng, climate, life);
        if self.shifted && self.turns.is_multiple_of(DRAIN_EVERY) {
            self.find_ways_down();
        }
        let icy = climate.heat < if self.icy { FREEZES } else { FREEZES - 0.05 };
        if icy && !self.icy {
            self.spell += 1;
        }
        self.icy = icy;
        if icy {
            self.snow(rng);
        }
        self.forget(climate);
        self.thaw_divots(climate);
        for i in 0..self.seas.len() {
            if self.seas[i].exists {
                self.settle(i, climate, life);
            }
        }
        // Not before, as until then seas may still list hexagons that a glacier took.
        for i in 0..self.seas.len() {
            // As hot as one hexagon of it, always the same one.
            let Some(&tile) = self.seas[i].tiles.iter().min() else {
                continue;
            };
            let over = self.warmth(climate, tile as usize) - BOILS;
            if over > 0.0 {
                let sea = &mut self.seas[i];
                let dries = DRYING * over * sea.tiles.len() as f32;
                let dried = (dries as f64).min(sea.volume);
                sea.volume -= dried;
                self.vapour += dried;
            }
        }
        self.thirst = (1.0 - self.count_sea() as f32 / (SEA_MOST * TILE_COUNT as f32)).max(0.0);
        self.thaw_land(climate);
        self.freeze_rivers(climate);
        if self.thirst == 0.0 {
            for sea in &mut self.seas {
                sea.volume *= 1.0 - SEEPS;
            }
        }
    }

    /// Water finds its ways again after the ground has moved. Basins shift to where the bottom is now,
    /// and deep hollows closed off by mountains become basins for the next time.
    fn find_ways_down(&mut self) {
        let mut basins = std::mem::take(&mut self.basins);
        for basin in &mut basins {
            loop {
                let here = *basin as usize;
                match self.lowest_beside(here) {
                    Some(next) if self.height(next) < self.height(here) => *basin = next as u32,
                    _ => break,
                }
            }
        }
        basins.sort();
        basins.dedup();
        let heights = (0..TILE_COUNT).map(|t| self.height(t)).collect();
        let (down, brim) = drain(self.tiles, heights, &basins);
        let hollow = |&t: &u32| {
            let t = t as usize;
            brim[t] - self.height(t) > HOLLOW
                && !self.tiles.is_peak(t)
                && self.tiles.ring(t).all(|n| self.height(n) >= self.height(t))
        };
        let hollows: Vec<u32> = (0..TILE_COUNT as u32).filter(hollow).collect();
        // Water still runs over the brim of new hollows until the next time.
        self.shifted = !hollows.is_empty();
        basins.extend(hollows);
        (self.down, self.basins) = (down, basins);
    }

    fn lowest_beside(&self, tile: usize) -> Option<usize> {
        let open = self.tiles.ring(tile).filter(|&t| !self.tiles.is_peak(t));
        open.min_by(|&a, &b| self.height(a).total_cmp(&self.height(b)))
    }

    // ---- Magma

    /// Opens rifts, and lets magma well up along them.
    fn well_up(&mut self, rng: &mut Rng, climate: &Climate, life: &mut Life) {
        let young = climate.minute < YOUNG;
        let opens = if young { RIFT_OPENS.0 } else { RIFT_OPENS.1 };
        if self.rifts.len() < RIFTS && rng.unit() < opens * self.restless {
            if !young && !self.asleep.is_empty() && rng.unit() < RIFT_WAKES {
                let which = (rng.unit() * self.asleep.len() as f32) as usize;
                let mut rift = self.asleep.swap_remove(which);
                rift.turns_left = turns(WAKES_FOR * rng.range(RIFT_LASTS));
                self.rifts.push(rift);
            } else {
                self.open_rift(rng);
            }
        }
        for mut rift in std::mem::take(&mut self.rifts) {
            // Added up along the way, to pick from.
            let sums = rift.pours.iter().scan(0, |sum, &pour| {
                *sum += pour as u32;
                Some(*sum)
            });
            let sums: Vec<u32> = sums.collect();
            for _ in 0..(RIFT_FLOW * rift.line.len() as f32) as usize {
                let at = (rng.unit() * sums[sums.len() - 1] as f32) as u32;
                let i = sums.partition_point(|&sum| sum <= at);
                self.run_down(rift.line[i.min(sums.len() - 1)] as usize, climate, life);
            }
            rift.turns_left -= 1;
            if rift.turns_left > 0 {
                self.rifts.push(rift);
            } else {
                self.asleep.push(rift);
            }
        }
    }

    /// Keeps any new rift from opening, for tests.
    #[cfg(test)]
    pub fn shut_rifts(&mut self) {
        self.shut = true;
    }

    /// Covers a hexagon with magma, for a while.
    pub fn glow(&mut self, tile: usize, climate: &Climate, life: &mut Life) {
        self.molten_until[tile] = Self::now(climate) + turns(GLOWS);
        self.soil.set(tile, false);
        life.kill(tile);
    }

    /// Opens a portal on the pentagon nearest to a hexagon.
    pub fn open_portal(&mut self, tile: usize) {
        let centres = &self.tiles.centres;
        let away = |&t: &usize| centres[t].distance(centres[tile]);
        let nearest = self
            .tiles
            .peaks()
            .min_by(|a, b| away(a).total_cmp(&away(b)));
        let nearest = nearest.expect("12 pentagons") as u32;
        if !self.portals.contains(&nearest) {
            self.portals.push(nearest);
        }
    }

    /// Whether magma does not well up here, for a glacier.
    fn is_chilled(&self, tile: usize) -> bool {
        let mut around = self.tiles.ring(tile).flat_map(|t| self.tiles.ring(t));
        around.any(|t| self.under_ice(t))
    }

    /// The deepest ground that is far from earlier rifts cracks open, along the lowest way on from
    /// there in both directions.
    fn open_rift(&mut self, rng: &mut Rng) {
        #[cfg(test)]
        if self.shut {
            return;
        }
        let centres = &self.tiles.centres;
        let fresh = |t: usize| {
            let far = |&r: &u32| centres[r as usize].distance(centres[t]) > RIFT_APART;
            !self.tiles.is_peak(t) && !self.is_chilled(t) && self.rifted.iter().all(far)
        };
        // Looking at every fifth hexagon finds a bottom just as well.
        let start = (0..TILE_COUNT)
            .step_by(5)
            .filter(|&t| fresh(t))
            .min_by(|&a, &b| self.height(a).total_cmp(&self.height(b)));
        let Some(start) = start else { return };
        self.rifted.push(start as u32);
        let ring: Vec<usize> = self.tiles.ring(start).collect();
        let way = (rng.unit() * ring.len() as f32) as usize;
        let mut line: Vec<u32> = Vec::new();
        for first in [ring[way], ring[(way + 3) % ring.len()]] {
            if !line.is_empty() {
                line.reverse();
                line.push(start as u32);
            }
            let (mut from, mut tile) = (start, first);
            for _ in 0..rng.range(RIFT_REACH) as usize {
                if self.tiles.is_peak(tile) {
                    break;
                }
                line.push(tile as u32);
                // Straight on, unless there is lower ground to a side.
                let height = |steer: Steer| {
                    let ahead = (0..4)
                        .fold((tile, self.tiles.exit(from, tile, steer)), |(a, b), _| {
                            (b, self.tiles.exit(a, b, Steer::Straight))
                        });
                    self.height(ahead.1)
                        - if steer == Steer::Straight {
                            RIFT_STRAIGHT
                        } else {
                            0.0
                        }
                };
                let ways = [Steer::Straight, Steer::Left, Steer::Right];
                let lowest = ways
                    .into_iter()
                    .min_by(|&a, &b| height(a).total_cmp(&height(b)));
                let next = self.tiles.exit(from, tile, lowest.expect("three ways"));
                (from, tile) = (tile, next);
            }
        }
        // Some stretches pour out far more, and become summits. Both ends tail off.
        let mut summit = 0.5;
        let count = line.len() as f32;
        let mut pours: Vec<f32> = (0..line.len())
            .map(|i| {
                if i % 4 == 0 {
                    summit = 0.15 + squared(rng.unit()) * rng.unit() * 3.0;
                }
                let end = (i as f32 + 0.5) / count;
                summit * (4.0 * end * (1.0 - end)).sqrt()
            })
            .collect();
        // Lesser cracks branch off to either side, and become spurs of the range.
        let mut i = 1;
        while i + 1 < count as usize {
            let (before, root) = (line[i - 1] as usize, line[i] as usize);
            let side = if rng.unit() < 0.5 {
                Steer::Left
            } else {
                Steer::Right
            };
            let (mut from, mut tile) = (root, self.tiles.exit(before, root, side));
            let long = rng.range(SPUR);
            for step in 0..long as usize {
                if self.tiles.is_peak(tile) {
                    break;
                }
                line.push(tile as u32);
                pours.push(pours[i] * 0.7 * (1.0 - step as f32 / long));
                (from, tile) = (tile, self.tiles.exit(from, tile, Steer::Straight));
            }
            i += rng.range(SPUR_EVERY) as usize;
        }
        self.rifts.push(Rift {
            line,
            pours: pours.iter().map(|pour| (pour * 80.0) as u8).collect(),
            turns_left: turns(rng.range(RIFT_LASTS)),
        });
    }

    /// One level of magma runs down as water would, by the steepest way, and sets where that is no
    /// longer steep enough to carry it. How steep differs from rock to rock, so slopes are jagged.
    fn run_down(&mut self, from: usize, climate: &Climate, life: &mut Life) {
        if self.is_chilled(from) {
            return;
        }
        let mut tile = from;
        for _ in 0..200 {
            // Cities channel magma through, and it sets into more city at their edge.
            let built = life.stage[tile] > FARM;
            if !built {
                self.glow(tile, climate, life);
                if life.is_beside_city(self, tile) {
                    life.people.forge.push(tile as u32);
                    return;
                }
            }
            let luck = (tile as u32).wrapping_mul(0x85EB_CA6B) as f32 / u32::MAX as f32;
            let holds = CARRIES.0 + (CARRIES.1 - CARRIES.0) * luck * luck;
            match self.lowest_beside(tile) {
                Some(next) if self.height(tile) - self.height(next) > holds => {
                    if self.under_ice(next) {
                        self.scorched.push(next as u32);
                        return; // the ice holds it back
                    }
                    tile = next;
                }
                _ => break,
            }
        }
        if life.stage[tile] > FARM {
            return;
        }
        self.raise(tile, 1.0);
        self.basalt.set(tile, true);
        self.desert.set(tile, false);
        self.vapour += self.take_drift(tile) as f64;
        self.shifted = true;
    }

    // ---- Water

    /// Lays ice or snow on land. What is too little to count stays in the air.
    fn lay_ice(&mut self, tile: usize, water: f64) {
        let before = self.drifts[tile];
        self.drifts[tile] = before.saturating_add(parts(water as f32) as u16);
        self.vapour += water - ((self.drifts[tile] - before) as f32 / PARTS) as f64;
    }

    fn take_drift(&mut self, tile: usize) -> f32 {
        std::mem::take(&mut self.drifts[tile]) as f32 / PARTS
    }

    /// Ice on land turns back into water where it has become warm, a share of the planet each turn.
    fn thaw_land(&mut self, climate: &Climate) {
        let phase = self.turns as usize % ICE_LASTS;
        let part = phase * TILE_COUNT / ICE_LASTS..(phase + 1) * TILE_COUNT / ICE_LASTS;
        let thaws = |planet: &Self, tile: usize| {
            planet.drifts[tile] > 0 && !planet.is_cold(climate, tile) && !planet.under_ice(tile)
        };
        let warm: Vec<usize> = part.filter(|&t| thaws(self, t)).collect();
        // Hexagons that lie together mostly follow each other, so each bunch runs off as one.
        for bunch in warm.chunks(16) {
            let water: f32 = bunch.iter().map(|&t| self.take_drift(t)).sum();
            self.run_off(climate, bunch[0], water as f64);
        }
    }

    /// Rivers freeze over where it has become cold, and dry out where it has not.
    fn freeze_rivers(&mut self, climate: &Climate) {
        let mut rivers = std::mem::take(&mut self.rivers);
        rivers.retain(|&t| {
            let tile = t as usize;
            let open = !self.under_ice(tile) && !self.is_sea(tile) && self.drifts[tile] == 0;
            if self.icy && self.is_cold(climate, tile) && open {
                self.drifts[tile] = parts(RIVER_ICE * self.thirst.max(0.01)) as u16;
                self.streamed[tile] = FROZEN;
                return false;
            }
            let runs = self.ran_within(climate, tile, DAMP_LASTS);
            if !runs && self.streamed[tile] != FROZEN {
                self.streamed[tile] = 0;
            }
            runs
        });
        self.rivers = rivers;
    }

    fn snow(&mut self, rng: &mut Rng) {
        let falls = self.vapour * SNOWFALL as f64;
        if falls >= 1.0 {
            self.vapour -= falls;
            self.fall(rng, DRIFTS, falls / DRIFTS as f64, SNOW_NEAR);
        }
    }

    /// The snow that lies there from the start.
    pub fn first_snow(&mut self, rng: &mut Rng) {
        self.fall(rng, FIRST_SNOW, FIRST_WATER, FIRST_NEAR);
    }

    /// Lays drifts of deep snow, each holding this much water, no farther from the poles than `near`.
    fn fall(&mut self, rng: &mut Rng, count: usize, each: f64, near: f32) {
        for _ in 0..count {
            let y = rng.between(near, 1.0) * if rng.unit() < 0.5 { 1.0 } else { -1.0 };
            let (sin, cos) = sin_cos(rng.between(0.0, std::f32::consts::TAU));
            let around = (1.0 - y * y).sqrt();
            let middle = Vec3::new(cos * around, y, sin * around).normalize();
            let mut drift = self.tiles.within(middle, DRIFT * TILE_WIDTH);
            drift.retain(|&t| !self.tiles.is_peak(t) && !self.under_ice(t));
            if drift.is_empty() {
                self.vapour += each;
            }
            for &tile in &drift {
                self.lay_ice(tile, each / drift.len() as f64);
            }
        }
    }

    /// A sea finds its level: it takes in the lowest land on its shores, or draws back from the
    /// highest it covered. Seas that touch become one.
    fn settle(&mut self, i: usize, climate: &Climate, life: &mut Life) {
        let own = i as u16 + 1;
        let mut sea = std::mem::take(&mut self.seas[i]);
        let before = sea.level;
        sea.tiles.retain(|&t| self.sea[t as usize] == own);
        let mut sum: f64 = sea
            .tiles
            .iter()
            .map(|&t| self.height(t as usize) as f64)
            .sum();
        let mut count = sea.tiles.len();
        // Draw back.
        loop {
            let level = (sea.volume + sum) / count.max(1) as f64;
            // The same margin as for flooding, as long as there is water for it.
            let margin = (sea.volume / count.max(1) as f64).min(SHORE as f64);
            let before = count;
            for &t in &sea.tiles {
                let tile = t as usize;
                if self.sea[tile] == own && self.height(tile) as f64 >= level + margin {
                    self.sea[tile] = 0;
                    self.desert.set(tile, self.is_boiling(climate, tile));
                    sum -= self.height(tile) as f64;
                    count -= 1;
                }
            }
            if count == before || count == 0 {
                break;
            }
        }
        if count == 0 {
            // The last puddle.
            self.vapour += sea.volume;
            return;
        }
        sea.tiles.retain(|&t| self.sea[t as usize] == own);
        // Spread. Where it freezes ice holds the water back, but only so far.
        let mut shore = Lowest::new();
        let mut touching = Vec::new();
        for &tile in &sea.tiles {
            self.find_shore(tile as usize, own, climate, &mut shore, &mut touching);
        }
        let first = count;
        let mut level = (sea.volume + sum) / count as f64;
        let mut brim = f64::MAX;
        while let Some(Reverse(ByHeight(height, tile))) = shore.pop() {
            if self.sea[tile] == own {
                continue;
            }
            // A little margin, so that shores do not flicker.
            if height as f64 >= level - SHORE as f64 || count - first >= FLOOD_MOST {
                brim = height as f64;
                break;
            }
            self.sea[tile] = own;
            sea.tiles.push(tile as u32);
            self.desert.set(tile, false);
            life.kill(tile);
            // Snow that lay there melts into the sea.
            sea.volume += self.take_drift(tile) as f64;
            sum += self.height(tile) as f64;
            count += 1;
            level = (sea.volume + sum) / count as f64;
            self.find_shore(tile, own, climate, &mut shore, &mut touching);
        }
        // While it is still spreading it does not pile up, nor does it fall because the ground it has yet to take is low.
        sea.level = level.min((brim + 1.0).max(before as f64)) as f32;
        touching.sort();
        touching.dedup();
        for number in touching {
            let other = std::mem::take(&mut self.seas[number as usize - 1]);
            // A pond that meets the ocean takes on its level, and not the other way round.
            let share = other.tiles.len() as f32 / (other.tiles.len() + sea.tiles.len()) as f32;
            sea.level += (other.level - sea.level) * share;
            for &tile in &other.tiles {
                if self.sea[tile as usize] == number {
                    self.sea[tile as usize] = own;
                    sea.tiles.push(tile);
                }
            }
            sea.volume += other.volume;
        }
        self.seas[i] = sea;
    }

    /// Adds the land beside a hexagon of sea to the shore, and notes other seas there.
    fn find_shore(
        &self,
        tile: usize,
        own: u16,
        climate: &Climate,
        shore: &mut Lowest,
        touching: &mut Vec<u16>,
    ) {
        for next in self.tiles.ring(tile) {
            if self.sea[next] == own || self.tiles.is_peak(next) {
                continue;
            }
            match self.sea[next] {
                0 => {
                    let dam = if self.is_cold(climate, next) {
                        ICE_DAM
                    } else {
                        0.0
                    };
                    shore.push(Reverse(ByHeight(self.height(next) + dam, next)));
                }
                other => touching.push(other),
            }
        }
    }

    /// Works out which land is damp: that within reach of a river or the sea.
    pub fn find_damp(&mut self, climate: &Climate) {
        self.steps.fill(DRY);
        let running = |t: &&u32| self.ran_within(climate, **t as usize, RIVER_LASTS);
        let seas = self.seas.iter().flat_map(|sea| &sea.tiles);
        let water = self.rivers.iter().filter(running).chain(seas).copied();
        let shore = |&t: &u32| {
            let mut ring = self.tiles.ring(t as usize);
            ring.any(|t| !self.is_sea(t)) && !self.is_cold(climate, t as usize)
        };
        let mut damp: Vec<u32> = water.filter(shore).collect();
        damp.retain(|&t| std::mem::replace(&mut self.steps[t as usize], 0) == DRY);
        let until = Self::now(climate) + turns(DAMP_LASTS);
        let mut i = 0;
        while let Some(&tile) = damp.get(i) {
            i += 1;
            let tile = tile as usize;
            self.damp_until[tile] = until;
            for next in self.tiles.ring(tile) {
                if self.steps[tile] < self.ground.reach[next]
                    && self.steps[next] == DRY
                    && !self.is_sea(next)
                    && !self.tiles.is_peak(next)
                {
                    self.steps[next] = self.steps[tile] + 1;
                    damp.push(next as u32);
                }
            }
        }
        self.wash(&damp);
    }

    /// Whether water was within reach when last looked at.
    pub fn has_water(&self, tile: usize) -> bool {
        self.steps[tile] != DRY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MINUTES_PER_TURN as TURN;

    fn heights(planet: &Planet) -> Vec<f32> {
        (0..TILE_COUNT).map(|t| planet.height(t)).collect()
    }

    pub fn at(heat: f32, minute: f32) -> Climate {
        Climate {
            minute,
            heat,
            swelling: 0.0,
        }
    }

    #[test]
    fn the_ground_is_smooth_and_highest_near_the_poles() {
        for seed in 0..20 {
            let planet = Planet::new(seed);
            let centres = &planet.tiles.centres;
            for tile in 0..TILE_COUNT {
                for next in planet.tiles.ring(tile) {
                    assert!(planet.slope(tile, next).abs() <= 1.0 + 1e-4);
                }
            }
            let mean = |from: f32, to: f32| {
                let band = (0..TILE_COUNT).filter(|&t| (from..to).contains(&centres[t].y.abs()));
                let (n, sum) = band.fold((0, 0.0), |(n, sum), t| (n + 1, sum + planet.height(t)));
                sum / n as f32
            };
            let (poles, middle, equator) = (mean(0.9, 1.0), mean(0.45, 0.6), mean(0.0, 0.2));
            assert!(
                poles > middle + 2.0 && middle > equator,
                "{poles} {middle} {equator}"
            );
            let highest =
                (0..TILE_COUNT).max_by(|&a, &b| planet.height(a).total_cmp(&planet.height(b)));
            assert!(centres[highest.unwrap()].y.abs() > 0.6);
        }
    }

    #[test]
    fn the_ground_lies_between_the_heights_asked_for() {
        for (lowest, highest) in [(0.0, 8.0), (5.0, 65.0)] {
            let planet = Planet::between(3, lowest, highest);
            let least = heights(&planet).into_iter().fold(f32::MAX, f32::min);
            let most = heights(&planet).into_iter().fold(0.0, f32::max);
            assert!(
                least == lowest && most <= highest && most > 0.8 * highest,
                "{least} {most}"
            );
        }
    }

    #[test]
    fn water_from_anywhere_runs_down_into_a_basin_near_the_equator() {
        let mut planet = Planet::new(2);
        let climate = at(0.45, 1.0);
        for from in (0..TILE_COUNT).step_by(3001) {
            let way = planet.pour(&climate, from, 1.0);
            for pair in way.windows(2) {
                assert!(planet.slope(pair[0], pair[1]) <= 0.02 || planet.tiles.is_peak(pair[0]));
            }
            let end = way[way.len() - 1];
            assert!(planet.tiles.centres[end].y.abs() < TROPICS + 0.01);
        }
        assert!(planet.count_sea() <= BASINS);
    }

    #[test]
    fn a_meteor_leaves_a_crater_where_snow_melts_into_a_lake() {
        let mut planet = Planet::new(2);
        let (mut rng, mut life) = (Rng::new(2), Life::default());
        planet.shut_rifts();
        let y = |t: usize| planet.tiles.centres[t].y;
        let middle = (0..TILE_COUNT)
            .find(|&t| planet.height(t) > 9.0 && (0.6..0.7).contains(&y(t)))
            .unwrap();
        let (at_, before) = (planet.tiles.centres[middle], planet.height(middle));
        assert!(planet.strike(at_, 12.0, &at(0.05, 0.0), &mut life));
        assert!(before - planet.height(middle) > 4.0);
        let rim = planet.tiles.within(at_, 13.5 * TILE_WIDTH);
        let highest = rim.iter().map(|&t| planet.height(t)).fold(0.0, f32::max);
        assert!(highest > before + 1.0, "{highest} {before}");
        assert_eq!(planet.meteorites, [(middle as u32, 12.0)]);

        let mut turns = |planet: &mut Planet, heat: f32| {
            for _ in 0..40 {
                let climate = at(heat, planet.turns as f32 * TURN);
                planet.turn(&mut rng, &climate, &mut life);
            }
        };
        // Bare after the blow, white in the next cold spell, and a lake once that is over.
        turns(&mut planet, 0.45);
        assert_eq!(planet.count_sea(), 0);
        turns(&mut planet, 0.05);
        assert_eq!(planet.count_sea(), 0);
        turns(&mut planet, 0.45);
        assert!(planet.is_sea(middle) && planet.count_sea() > 20);

        planet.freeze(9, middle);
        assert!(
            !planet.strike(at_, 5.0, &at(0.45, 9.0), &mut life),
            "never on a glacier"
        );
    }

    #[test]
    fn water_in_the_cold_spreads_rather_than_piling_up() {
        let mut planet = Planet::new(4);
        let (mut rng, mut life) = (Rng::new(4), Life::default());
        for i in 0..60 {
            let climate = at(-0.4, i as f32 * TURN);
            planet.pour(&climate, 1000, 300.0);
            planet.turn(&mut rng, &climate, &mut life);
        }
        let deepest = (0..TILE_COUNT).map(|t| planet.depth(t)).fold(0.0, f32::max);
        assert!(planet.count_sea() > 1000 && deepest < 15.0, "{deepest}");
    }

    #[test]
    fn rivers_freeze_into_ice_that_thaws_into_more_water_than_before() {
        let mut planet = Planet::new(4);
        planet.shut_rifts();
        let (mut rng, mut life) = (Rng::new(4), Life::default());
        let spring = (0..TILE_COUNT).find(|&t| planet.height(t) > 9.0).unwrap();
        let mut turns = |planet: &mut Planet, heat: f32, water: f64| {
            for _ in 0..70 {
                let climate = at(heat, planet.turns as f32 * TURN);
                if water > 0.0 {
                    planet.pour(&climate, spring, water);
                }
                planet.turn(&mut rng, &climate, &mut life);
            }
        };
        turns(&mut planet, 0.45, 20.0);
        let before = planet.volume();
        let mut bed = planet.rivers.clone();
        bed.retain(|&t| !planet.is_sea(t as usize));
        assert!(bed.len() > 20);
        turns(&mut planet, -0.3, 0.0);
        let cold = at(-0.3, planet.turns as f32 * TURN);
        let iced = |&&t: &&u32| planet.cover(&cold, t as usize) == Cover::IceSheet;
        assert_eq!(bed.iter().filter(iced).count(), bed.len());
        assert!((planet.volume() - before).abs() < 1.0);
        turns(&mut planet, 0.45, 0.0);
        let gained = planet.volume() - before;
        assert!(
            gained >= 0.9 * RIVER_ICE as f64 * bed.len() as f64,
            "{gained}"
        );
        assert!(bed.iter().all(|&t| planet.drifts[t as usize] == 0));
    }

    #[test]
    fn magma_shut_in_by_ice_does_not_pile_up() {
        let mut planet = Planet::new(6);
        let (climate, mut life) = (at(0.2, 0.0), Life::default());
        let from = 1000;
        let near = planet
            .tiles
            .within(planet.tiles.centres[from], 2.4 * TILE_WIDTH);
        let around = planet
            .tiles
            .within(planet.tiles.centres[from], 4.0 * TILE_WIDTH);
        for tile in around {
            if !near.contains(&tile) {
                planet.freeze(9, tile);
            }
        }
        assert!(!planet.is_chilled(from));
        let before = planet.height(from);
        for _ in 0..2000 {
            planet.run_down(from, &climate, &mut life);
        }
        assert!(planet.height(from) - before < 10.0);
    }

    #[test]
    fn rivers_and_glaciers_wear_valleys_into_the_ground() {
        let mut planet = Planet::new(2);
        let before = heights(&planet);
        let from = (0..TILE_COUNT)
            .max_by(|&a, &b| before[a].total_cmp(&before[b]))
            .unwrap();
        let climate = at(0.45, 1.0);
        let mut way = Vec::new();
        for _ in 0..60 {
            way = planet.pour(&climate, from, 1.0);
        }
        let cut = |planet: &Planet, t: usize| before[t] - planet.height(t);
        let deep = way.iter().filter(|&&t| cut(&planet, t) > 1.0).count();
        assert!(deep * 3 > way.len(), "{deep} of {}", way.len());
        for pair in way.windows(2) {
            assert!(planet.slope(pair[0], pair[1]) < 0.02, "still runs downhill");
        }

        let middle = (0..TILE_COUNT)
            .find(|&t| before[t] > 8.0 && cut(&planet, t) == 0.0)
            .unwrap();
        for _ in 0..4 {
            planet.grind(planet.tiles.centres[middle], 4.0 * TILE_WIDTH, 0.5);
        }
        assert!((cut(&planet, middle) - 2.0).abs() < 0.01);
        // Rock: sheer beside the ice, untouched further off.
        let place = planet.tiles.centres[middle];
        let far = |planet: &Planet, hexagons: f32| {
            let off = |t: &usize| planet.tiles.centres[*t].distance(place) / TILE_WIDTH;
            let all = planet.tiles.within(place, (hexagons + 0.5) * TILE_WIDTH);
            let ring: Vec<_> = all
                .into_iter()
                .filter(|t| off(t) > hexagons - 0.5)
                .collect();
            ring.iter().map(|&t| cut(planet, t)).sum::<f32>() / ring.len() as f32
        };
        assert!(far(&planet, 3.0) > 1.9 && far(&planet, 6.5) == 0.0);

        // Soil: cut less, but far around, and less the farther off.
        let mut soft = Planet::new(2);
        soft.soil.fill(true);
        for _ in 0..4 {
            soft.grind(place, 4.0 * TILE_WIDTH, 0.5);
        }
        let around = [2.0, 5.0, 7.0, 9.0].map(|hexagons| far(&soft, hexagons));
        println!("soil wears by {around:.2?}");
        assert!(around[0] < 1.1 && around.is_sorted_by(|a, b| a > b) && around[3] > 0.01);
    }

    #[test]
    fn water_washes_down_the_soil_around_it_but_not_rock() {
        let washed = |soft: bool| {
            let mut planet = Planet::new(2);
            planet.shut_rifts();
            let climate = at(0.45, 1.0);
            let from = (0..TILE_COUNT).find(|&t| planet.height(t) > 9.0).unwrap();
            planet.pour(&climate, from, 1.0);
            planet.soil.fill(soft);
            // High ground right up to the water.
            planet.find_damp(&climate);
            for tile in (0..TILE_COUNT).filter(|&t| planet.steps[t] != 0) {
                planet.ground.first[tile] += 3 * PARTS as u16;
            }
            let before = heights(&planet);
            for _ in 0..50 {
                planet.find_damp(&climate);
            }
            [1, 3].map(|steps| {
                let there: Vec<_> = (0..TILE_COUNT)
                    .filter(|&t| planet.steps[t] == steps)
                    .collect();
                let cut = there.iter().map(|&t| before[t] - planet.height(t));
                cut.sum::<f32>() / there.len() as f32
            })
        };
        let [near, far] = washed(true);
        println!("{near} beside the water, {far} three hexagons off");
        assert!(near > far && far > 0.0);
        assert_eq!(washed(false), [0.0, 0.0]);
    }

    #[test]
    fn a_pond_that_meets_the_ocean_does_not_move_it() {
        let mut planet = Planet::new(3);
        planet.shut_rifts();
        let (climate, mut life) = (at(0.3, 0.0), Life::default());
        let mut rng = Rng::new(1);
        let deepest = (0..TILE_COUNT)
            .filter(|&t| planet.down[t] == SELF)
            .min_by(|&a, &b| planet.height(a).total_cmp(&planet.height(b)))
            .unwrap();
        planet.pour(&climate, deepest, 60_000.0);
        for _ in 0..200 {
            planet.turn(&mut rng, &climate, &mut life);
        }
        let ocean = planet.level_at(deepest);
        // A pond on the shore, first in the list so that it finds the ocean and not the other way round.
        let wet = |t: usize| planet.sea[t] == planet.sea[deepest];
        let shore = (0..TILE_COUNT)
            .filter(|t| !planet.is_sea(*t))
            .find(|&t| planet.tiles.ring(t).any(wet))
            .unwrap();
        planet.fill(shore);
        let pond = planet.sea[shore];
        planet.seas[pond as usize - 1].volume = 0.5;
        planet.turn(&mut rng, &climate, &mut life);
        assert!((planet.level_at(deepest) - ocean).abs() < 0.1);
    }

    #[test]
    fn the_sea_spreads_freezes_and_dries_and_no_water_is_ever_lost() {
        let mut planet = Planet::new(4);
        planet.shut_rifts();
        let (mut rng, mut life) = (Rng::new(4), Life::default());
        let total = |planet: &Planet| {
            let snow: f64 = (0..TILE_COUNT).map(|t| planet.drift(t) as f64).sum();
            planet.volume() + planet.vapour + snow
        };
        let mut turns = |planet: &mut Planet, heat: f32, n: usize, water: f64| {
            for _ in 0..n {
                let climate = at(heat, planet.turns as f32 * TURN);
                if water > 0.0 {
                    planet.pour(&climate, 1000, water);
                }
                // These would add new water.
                planet.snowy.fill(false);
                planet.rivers.clear();
                planet.turn(&mut rng, &climate, &mut life);
            }
        };
        turns(&mut planet, 0.45, 40, 500.0);
        turns(&mut planet, 0.45, 20, 0.0);
        let wide = planet.count_sea();
        assert!(wide > 1000, "{wide}");
        let seas = || planet.seas.iter().flat_map(|sea| &sea.tiles);
        for &tile in seas() {
            // Flat, and with no dry land beside it that is lower.
            for next in planet.tiles.ring(tile as usize) {
                let dry = !planet.is_sea(next) && !planet.tiles.is_peak(next);
                assert!(
                    !dry || planet.height(next) >= planet.level_at(tile as usize) - 1.1 * SHORE
                );
            }
        }
        let near = |a: f64, b: f64| (a - b).abs() < 1.0;
        assert!(near(total(&planet), 20_000.0), "{}", total(&planet));

        // Frozen solid, then taken by a glacier.
        let ice = at(-0.3, planet.turns as f32 * TURN);
        let tile = *seas().next().unwrap() as usize;
        assert_eq!(planet.cover(&ice, tile), Cover::IceSheet);
        let (water, deep) = planet.take_ice(&ice, tile);
        assert!(deep > 0.0 && water == deep);
        assert_eq!(planet.take_ice(&ice, tile).0, 0.0, "only once");
        assert!(near(total(&planet) + water as f64, 20_000.0));

        turns(&mut planet, 0.8, 200, 0.0);
        assert_eq!(planet.count_sea(), 0, "dried up");
        assert!(planet.desert.count() as usize > wide / 2);
        turns(&mut planet, 0.1, 150, 0.0);
        let poles = |t: usize| planet.tiles.centres[t].y.abs() > SNOW_NEAR - 0.05;
        let snowed = (0..TILE_COUNT).filter(|&t| planet.drifts[t] > 0);
        assert!(snowed.clone().count() > 1000 && snowed.clone().all(poles));
        assert!(near(total(&planet) + water as f64, 20_000.0));
    }
    #[test]
    fn magma_from_the_deepest_ground_builds_long_jagged_ranges_that_water_runs_around() {
        let mut planet = Planet::new(6);
        let (mut rng, mut life) = (Rng::new(6), Life::default());
        let before = heights(&planet);
        planet.open_rift(&mut rng);
        let line = planet.rifts[0].line.clone();
        let deep = line
            .iter()
            .filter(|&&t| before[t as usize] < 0.35 * LEVELS)
            .count();
        assert!(deep * 10 > line.len() * 7, "{deep} of {}", line.len());
        planet.shut_rifts(); // no more of them
        while !planet.rifts.is_empty() {
            let climate = at(0.2, planet.turns as f32 * TURN);
            planet.turn(&mut rng, &climate, &mut life);
        }
        let rise = |t: usize| planet.height(t) - before[t];
        let raised: Vec<usize> = (0..TILE_COUNT).filter(|&t| rise(t) > 4.0).collect();
        let highest = raised.iter().map(|&t| rise(t)).fold(0.0, f32::max);
        // All of it hangs together.
        let mut range = vec![raised[0]];
        let mut i = 0;
        while let Some(&tile) = range.get(i) {
            i += 1;
            for next in planet.tiles.ring(tile) {
                if rise(next) > 4.0 && !range.contains(&next) {
                    range.push(next);
                }
            }
        }
        let centres = &planet.tiles.centres;
        let long = raised
            .iter()
            .map(|&t| centres[t].distance(centres[raised[0]]))
            .fold(0.0, f32::max)
            / TILE_WIDTH;
        let steep = raised
            .iter()
            .filter(|&&t| planet.tiles.ring(t).any(|n| planet.slope(t, n) > 1.5));
        println!(
            "{} hexagons, {long:.0} long, {highest:.0} high, {} steep",
            raised.len(),
            steep.clone().count()
        );
        assert!(
            range.len() * 10 >= raised.len() * 8,
            "one range: {} of {}",
            range.len(),
            raised.len()
        );
        assert!(highest > 10.0 && long > 40.0 && steep.count() * 5 > raised.len());

        planet.find_ways_down();
        for from in (0..TILE_COUNT).step_by(5003) {
            let way = planet.pour(&at(0.45, 100.0), from, 1.0);
            assert!(planet.is_sea(way[way.len() - 1]));
        }
        let climate = at(0.2, 100.0);
        assert!(
            raised.iter().all(|&t| !planet.is_molten(&climate, t)),
            "it has set"
        );

        // Much later the same range becomes a volcano again.
        planet.asleep.truncate(1);
        let old = planet.asleep[0].line.clone();
        let mut minute = 100.0;
        while planet.rifts.is_empty() {
            minute += TURN;
            planet.turn(&mut rng, &at(0.2, minute), &mut life);
            assert!(minute < 200.0);
        }
        assert_eq!(planet.rifts[0].line, old);
    }
}

//! The ground, the water, ice and snow on it, and the magma that builds mountains. Heights are in
//! levels, and amounts of water and magma in hexagons one level deep.

use crate::climate::{Climate, HOT, THAW};
use crate::glacier::Steer;
use crate::life::{FARM, Life};
use crate::params::food::SNOW_WATER;
pub use crate::params::planet::*;
use crate::tiles::{TILE_COUNT, TILE_WIDTH, Tiles};
use crate::{DT, REAL_SECONDS_PER_TICK, Rng};
use glam::{DVec3, Vec3};
use noise::{Fbm, MultiFractal, NoiseFn, Perlin};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Farther from water than life can reach.
pub const DRY: u8 = u8::MAX;
/// Long ago, for times in minutes.
const NEVER: f32 = -1e6;
/// Long ago, but not never.
const FROZEN: f32 = -1e5;
/// Real minutes in a turn.
pub const TURN: f32 = REAL_SECONDS_PER_TICK / DT / 60.0;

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

/// A glacier's ice on one hexagon. It never moves: the hexagon freezes when the head covers it, and
/// lies bare again once the ice has thawed.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Ice {
    pub tile: u32,
    /// Never used again. The later it froze the higher.
    pub id: u32,
    /// How far along the glacier, in points of its trail since it set out.
    pub at: u32,
    /// How wide the glacier was then.
    pub wide: u16,
}

/// A stretch of water with one level.
#[derive(Default, Serialize, Deserialize)]
struct Sea {
    tiles: Vec<u32>,
    level: f32,
    volume: f64,
}

/// A long crack in the deepest ground, where magma wells up and builds a mountain range.
#[derive(Serialize, Deserialize)]
struct Rift {
    /// The hexagons along it, and how much of the magma each gets, added up along the way.
    line: Vec<u32>,
    share: Vec<f32>,
    turns_left: u32,
}

#[derive(Serialize, Deserialize)]
pub struct Planet {
    #[serde(skip, default = "Tiles::shared")]
    pub tiles: &'static Tiles,
    pub heights: Vec<f32>,
    /// The hexagon that water runs on to. At the bottom of a basin, the hexagon itself.
    pub down: Vec<u32>,
    /// How much warmer each hexagon is than the planet: less near the poles and high up.
    pub mildness: Vec<f32>,

    /// The number of the sea over each hexagon, or 0. Seas that are gone leave an empty place.
    /// The level below which nothing wears the ground down.
    lowest: f32,
    /// How far apart its lowest and highest ground were at first, against a normal planet. Everything
    /// wears down that much faster.
    pub rugged: f32,
    sea: Vec<u16>,
    /// The depth of water that is seen on each hexagon. It follows the true one slowly.
    seen: Vec<f32>,
    seas: Vec<Sea>,
    /// Water in the air.
    pub vapour: f64,
    /// Where water gathers.
    basins: Vec<usize>,

    rifts: Vec<Rift>,
    /// Those that have run dry, but may wake again.
    asleep: Vec<Rift>,
    /// Where each rift so far began, to spread them out.
    rifted: Vec<u32>,
    /// Until when the magma on each hexagon glows, and where it has set.
    molten_until: Vec<f32>,
    pub basalt: Vec<bool>,
    /// The ground has changed since the ways down were found.
    shifted: bool,
    /// When water last ran down each hexagon, and those where that was within BED_LASTS.
    streamed: Vec<f32>,
    rivers: Vec<u32>,
    /// Deep snow that fell from the air: the water it holds.
    pub drifts: Vec<f32>,
    /// The hexagons where any of that lies, and perhaps some where it is gone.
    icy_land: Vec<u32>,

    /// The cold spell in which a glacier last took the fresh snow from each hexagon.
    snow_taken: Vec<u16>,
    /// Cold spells so far, and whether this is one.
    spell: u16,
    icy: bool,

    /// How far from water each hexagon can be and still be damp: soils differ.
    reach: Vec<u8>,
    /// Until when each hexagon is damp.
    damp_until: Vec<f32>,
    /// Hexagons that water reached when last looked at.
    pub damp: Vec<u32>,
    #[serde(skip, default = "no_steps")]
    steps: Vec<u8>,
    pub desert: Vec<bool>,
    /// Under the glacier.
    pub under_ice: Vec<bool>,
    /// The number of the ice that lies there, or 0. See `Ice`.
    pub ice: Vec<u32>,
    laid: u32,
    /// Goes up whenever ice comes or goes.
    pub shifts: u32,
    /// How much each hexagon has been lowered, in levels.
    cut: Vec<f32>,
    /// Hexagons lowered enough to gather snow, and whether it lies there now.
    divots: Vec<(u32, bool)>,
    /// Rocks that meteors left, and the radius of the crater of each in hexagons.
    pub meteorites: Vec<(u32, f32)>,
    /// Where something has grown since magma was last there.
    pub soil: Vec<bool>,
    /// The pentagons where a portal is open.
    pub portals: Vec<u32>,
    /// How likely rifts are to open, as a multiple of what is normal.
    pub restless: f32,
    #[cfg(test)]
    shut: bool,
    /// The hexagons where magma ran into ice in the last turn.
    pub scorched: Vec<u32>,
    turns: u32,
}

/// Whether the meteorite on a hexagon makes a glacier faster, rather than wider.
pub fn speeds(rock: u32) -> bool {
    rock.is_multiple_of(2)
}

fn no_steps() -> Vec<u8> {
    vec![DRY; TILE_COUNT]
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
        for &next in &tiles.neighbours[tile] {
            let most = height + most(next);
            if heights[next] > most {
                heights[next] = most;
                open.push(Reverse(ByHeight(heights[next], next)));
            }
        }
    }
}

/// Picks the lowest places near the equator, well apart, for water to gather in.
fn basins(tiles: &Tiles, heights: &[f32]) -> Vec<usize> {
    let mut low: Vec<usize> = (0..TILE_COUNT)
        .filter(|&t| tiles.centres[t].y.abs() < TROPICS && !tiles.is_peak(t))
        .collect();
    low.sort_by(|&a, &b| heights[a].total_cmp(&heights[b]));
    let mut found: Vec<usize> = Vec::new();
    for tile in low {
        let apart = |&b: &usize| tiles.centres[b].distance(tiles.centres[tile]) > BASIN_APART;
        if found.len() < BASINS && found.iter().all(apart) {
            found.push(tile);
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
fn drain(tiles: &Tiles, heights: &[f32], basins: &[usize]) -> (Vec<u32>, Vec<f32>) {
    let mut down: Vec<u32> = vec![u32::MAX; TILE_COUNT];
    let mut brim = heights.to_vec();
    let mut open = Buckets(Vec::new(), 0);
    for &tile in basins {
        down[tile] = tile as u32;
        open.push(heights[tile], tile);
    }
    while let Some((height, tile)) = open.pop() {
        for &upper in &tiles.neighbours[tile] {
            if down[upper] == u32::MAX && !tiles.is_peak(upper) {
                down[upper] = tile as u32;
                brim[upper] = brim[upper].max(height);
                open.push(brim[upper], upper);
            }
        }
    }
    for tile in (0..TILE_COUNT).filter(|&t| tiles.is_peak(t)) {
        let ring = tiles.neighbours[tile].iter().map(|&t| brim[t]);
        brim[tile] = ring.sum::<f32>() / 5.0;
        down[tile] = tiles.neighbours[tile][0] as u32;
    }
    (down, brim)
}

impl Planet {
    pub fn new(seed: u32) -> Self {
        Self::between(seed, 0.0, LEVELS)
    }

    /// New ground whose lowest and highest points lie at these levels.
    pub fn between(seed: u32, lowest: f32, highest: f32) -> Self {
        let rugged = (highest - lowest) / LEVELS;
        let tiles = Tiles::shared();
        let layer =
            |n: u32, octaves| Fbm::<Perlin>::new(seed.wrapping_add(n * 7919)).set_octaves(octaves);
        let (land, hills, weather) = (layer(0, 3), layer(1, 3), layer(2, 3));
        let raw = tiles.centres.iter().map(|c| {
            let at: DVec3 = c.as_dvec3();
            land.get((at * LAND_SCALE).to_array())
                + HILLS.1 as f64 * hills.get((at * HILLS.0 as f64).to_array())
                + POLE_HEIGHT * at.y.abs().powf(1.5)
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
            heights[tile] = lowest;
        }
        // Steeper here and gentler there, which gives seas ragged shores.
        let slope = |t: usize| {
            let rough = weather.get((tiles.centres[t].as_dvec3() * 9.0).to_array()) as f32;
            BASIN_SLOPE * rugged * (1.0 + 3.0 * rough).clamp(0.15, 2.5)
        };
        smooth(tiles, &mut heights, basins.iter().copied(), slope);
        smooth(tiles, &mut heights, 0..TILE_COUNT, |_| 1.0);
        // At first every hollow but the basins is filled.
        let (down, heights) = drain(tiles, &heights, &basins);
        let mildness = tiles.centres.iter().zip(&heights).map(|(c, height)| {
            WEATHER * weather.get((c.as_dvec3() * 5.0).to_array()) as f32
                - POLE_COLD * c.y * c.y
                - ALTITUDE_COLD / rugged * height
        });
        let reach = tiles.centres.iter().map(|c| {
            let soil = 0.5 + 1.2 * weather.get((c.as_dvec3() * 14.0).to_array()) as f32;
            (DAMP_REACH as f32 * soil.clamp(0.15, 1.0)) as u8
        });
        let reach = reach.collect();
        Self {
            lowest,
            rugged,
            reach,
            tiles,
            mildness: mildness.collect(),
            heights,
            down,
            sea: vec![0; TILE_COUNT],
            seen: vec![0.0; TILE_COUNT],
            seas: Vec::new(),
            vapour: 0.0,
            basins,
            rifts: Vec::new(),
            asleep: Vec::new(),
            rifted: Vec::new(),
            molten_until: vec![NEVER; TILE_COUNT],
            basalt: vec![false; TILE_COUNT],
            shifted: false,
            streamed: vec![NEVER; TILE_COUNT],
            rivers: Vec::new(),
            drifts: vec![0.0; TILE_COUNT],
            icy_land: Vec::new(),
            snow_taken: vec![0; TILE_COUNT],
            spell: 1,
            icy: true,
            damp_until: vec![NEVER; TILE_COUNT],
            damp: Vec::new(),
            steps: no_steps(),
            desert: vec![false; TILE_COUNT],
            under_ice: vec![false; TILE_COUNT],
            ice: vec![0; TILE_COUNT],
            laid: 0,
            shifts: 0,
            cut: vec![0.0; TILE_COUNT],
            divots: Vec::new(),
            meteorites: Vec::new(),
            scorched: Vec::new(),
            portals: Vec::new(),
            soil: vec![false; TILE_COUNT],
            restless: 1.0,
            #[cfg(test)]
            shut: false,
            turns: 0,
        }
    }

    // ---- What is where

    /// How much colder each level of altitude is here. The highest ground is as cold on every planet.
    pub fn chill(&self) -> f32 {
        ALTITUDE_COLD / self.rugged
    }

    pub fn slope(&self, tile: usize, to: usize) -> f32 {
        self.heights[to] - self.heights[tile]
    }

    pub fn warmth(&self, climate: &Climate, tile: usize) -> f32 {
        climate.heat + self.mildness[tile]
    }

    /// Snow lies here, and water is ice.
    pub fn is_cold(&self, climate: &Climate, tile: usize) -> bool {
        self.warmth(climate, tile) < FREEZING
    }

    pub fn is_sea(&self, tile: usize) -> bool {
        self.sea[tile] > 0
    }

    pub fn is_molten(&self, climate: &Climate, tile: usize) -> bool {
        climate.minute < self.molten_until[tile]
    }

    pub fn is_open_sea(&self, climate: &Climate, tile: usize) -> bool {
        self.is_sea(tile) && !self.is_cold(climate, tile)
    }

    pub fn is_river(&self, climate: &Climate, tile: usize) -> bool {
        climate.minute - self.streamed[tile] < RIVER_LASTS && !self.is_cold(climate, tile)
    }

    pub fn is_damp(&self, climate: &Climate, tile: usize) -> bool {
        climate.minute < self.damp_until[tile]
    }

    fn has_fresh_snow(&self, climate: &Climate, tile: usize) -> bool {
        self.snow_taken[tile] < self.spell && self.is_cold(climate, tile)
    }

    pub fn depth(&self, tile: usize) -> f32 {
        match self.sea[tile] {
            0 => 0.0,
            i => (self.seas[i as usize - 1].level - self.heights[tile]).max(0.0),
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
        } else if self.drifts[tile] > 0.0 {
            // A frozen river, or snow that fell.
            if self.streamed[tile] > NEVER {
                return Cover::IceSheet;
            }
            Cover::DeepSnow
        } else if self.has_fresh_snow(climate, tile) {
            Cover::Snow
        } else if self.is_river(climate, tile) {
            Cover::River
        } else if self.desert[tile] {
            Cover::Desert
        } else if self.basalt[tile] {
            Cover::Basalt
        } else {
            Cover::Rock
        }
    }

    /// Height of what is seen, in planet radii.
    pub fn surface(&self, tile: usize) -> f32 {
        (self.heights[tile] + self.seen[tile]) * LEVEL_HEIGHT
    }

    pub fn surface_at(&self, dir: Vec3) -> f32 {
        let around = self.tiles.around(dir);
        around
            .iter()
            .map(|&(t, share)| self.surface(t) * share)
            .sum()
    }

    #[cfg(test)]
    pub fn steps_from_water(&self, tile: usize) -> u8 {
        self.steps[tile]
    }

    #[cfg(test)]
    fn level_at(&self, tile: usize) -> f32 {
        self.seas[self.sea[tile] as usize - 1].level
    }

    /// How readily new water still comes to the planet: 1 while it is dry, 0 once the seas are full.
    fn thirst(&self) -> f32 {
        (1.0 - self.count_sea() as f32 / (SEA_MOST * TILE_COUNT as f32)).max(0.0)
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
            water += SNOW_WATER * self.thirst().max(0.01);
        }
        deep += std::mem::take(&mut self.drifts[tile]);
        if self.is_sea(tile) && self.is_cold(climate, tile) {
            let sea = &mut self.seas[self.sea[tile] as usize - 1];
            let depth = (sea.level - self.heights[tile]).max(0.0) as f64;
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
        if climate.heat > HOT {
            self.vapour += water;
            return Vec::new();
        }
        let mut way = vec![from];
        loop {
            let tile = way[way.len() - 1];
            let next = self.down[tile] as usize;
            if next == tile && !self.is_sea(tile) {
                self.fill(tile);
            }
            if self.is_sea(tile) {
                self.seas[self.sea[tile] as usize - 1].volume += water;
                break;
            }
            if climate.minute - self.streamed[tile] >= BED_LASTS {
                self.rivers.push(tile as u32);
            }
            self.streamed[tile] = climate.minute;
            way.push(next);
        }
        way
    }

    // ---- Erosion

    /// A river cuts into its bed, from its mouth up, and its banks crumble into it.
    fn wear(&mut self, way: &[usize]) {
        for pair in way.windows(2).rev() {
            let (tile, next) = (pair[0], pair[1]);
            let least = self.heights[next] + self.depth(next);
            self.lower(
                tile,
                (self.heights[tile] - RIVER_CUTS * self.rugged).max(least),
            );
            for &bank in &self.tiles.neighbours[tile] {
                let steep = if self.is_soft(bank) { BANKS.0 } else { BANKS.1 };
                if self.heights[bank] > self.heights[tile] + steep && !self.is_sea(bank) {
                    self.lower(bank, self.heights[tile] + steep);
                    self.shifted = true;
                }
            }
        }
    }

    /// A glacier cuts off part of what stands higher than this in its way.
    pub fn dig(&mut self, tile: usize, most: f32) {
        let over = self.heights[tile] - most;
        if over > 0.0 && !self.is_sea(tile) {
            self.lower(tile, most + (over * (1.0 - DIGS) - 0.02).max(0.0));
            self.shifted = true;
        }
    }

    /// A glacier cuts a valley with a round floor, `depth` levels deeper in the middle.
    pub fn grind(&mut self, middle: Vec3, half_width: f32, depth: f32) {
        let depth = depth * self.rugged;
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
                let cut = depth * SOFT * (1.0 - away / SOFT_REACH).powi(2);
                if away == 0.0 {
                    self.lower(tile, self.heights[tile] - cut);
                } else {
                    self.shave(tile, cut);
                }
            } else if away < 1.2 {
                // Sheer walls: half as deep on the hexagon beside it, and nothing further off.
                let cut = if away == 0.0 { depth } else { 0.5 * depth };
                self.lower(tile, self.heights[tile] - cut);
            }
        }
        self.shifted = true;
    }

    /// Freezes a hexagon under a glacier, over any older ice there. Returns the number of the new ice.
    pub fn freeze(&mut self, tile: usize) -> u32 {
        self.laid += 1;
        self.shifts += 1;
        self.under_ice[tile] = true;
        self.ice[tile] = self.laid;
        self.laid
    }

    /// Bares the ground where this ice was, unless newer ice lies there now.
    pub fn bare(&mut self, gone: &[Ice]) {
        for ice in gone {
            if self.ice[ice.tile as usize] == ice.id {
                self.ice[ice.tile as usize] = 0;
                self.under_ice[ice.tile as usize] = false;
                self.shifts += 1;
            }
        }
    }

    pub fn is_soft(&self, tile: usize) -> bool {
        self.soil[tile] && self.cut[tile] < SOIL
    }

    /// Lowers gentle slopes, which gather no snow.
    fn shave(&mut self, tile: usize, by: f32) {
        let by = by.min(self.heights[tile] - self.lowest);
        if !self.tiles.is_peak(tile) {
            self.heights[tile] -= by;
            self.mildness[tile] += self.chill() * by;
        }
    }

    /// Rivers and seas wash down the soil around them, the less the farther off. Call it right after the
    /// distances from water are known.
    fn wash(&mut self) {
        for i in 0..self.damp.len() {
            let tile = self.damp[i] as usize;
            let steps = self.steps[tile];
            if steps as f32 >= SOFT_REACH {
                break; // they are in order
            }
            if steps == 0 || !self.is_soft(tile) || self.under_ice[tile] {
                continue;
            }
            // Never below what lies between it and the water.
            let ring = self.tiles.neighbours[tile].iter();
            let nearer = ring.filter(|&&t| self.steps[t] < steps);
            let least = nearer.map(|&t| self.heights[t] + self.depth(t));
            let spare = self.heights[tile] - least.fold(0.0, f32::max) - 0.1;
            let by = WASH * self.rugged * (1.0 - (steps - 1) as f32 / SOFT_REACH).powi(2);
            if spare > 0.0 {
                self.shave(tile, by.min(spare));
            }
        }
    }

    /// Wears ground down to a height, if it is above it.
    fn lower(&mut self, tile: usize, to: f32) {
        let cut = self.heights[tile] - to.max(self.lowest);
        if cut > 0.0 && !self.tiles.is_peak(tile) {
            self.heights[tile] -= cut;
            self.mildness[tile] += self.chill() * cut;
            if self.cut[tile] < DIVOT && self.cut[tile] + cut >= DIVOT {
                self.divots.push((tile as u32, false));
            }
            self.cut[tile] += cut;
        }
    }

    fn raise(&mut self, tile: usize, by: f32) {
        if !self.tiles.is_peak(tile) {
            self.heights[tile] += by;
            self.mildness[tile] -= self.chill() * by;
            self.cut[tile] -= by;
        }
    }

    /// Snow gathers in craters and ravines while it is cold, and becomes water there when it melts.
    fn thaw_divots(&mut self, climate: &Climate) {
        let thirst = self.thirst();
        let mut divots = std::mem::take(&mut self.divots);
        divots.retain_mut(|(tile, snowy)| {
            let tile = *tile as usize;
            if self.is_cold(climate, tile) {
                *snowy = self.has_fresh_snow(climate, tile)
                    && !self.is_sea(tile)
                    && !self.under_ice[tile];
                return self.cut[tile] >= DIVOT;
            }
            let mut water = std::mem::take(&mut self.drifts[tile]);
            if std::mem::take(snowy) {
                self.snow_taken[tile] = self.spell;
                water += DIVOT_WATER * self.cut[tile] * thirst;
            }
            if water > 0.0 {
                self.run_off(climate, tile, water as f64);
            }
            self.cut[tile] >= DIVOT
        });
        self.divots = divots;
    }

    // ---- Meteors

    /// Digs a crater `radius` hexagons across its half, with a raised rim, and leaves a rock in it.
    /// Returns false, having done nothing, if a glacier lies there or one of the pentagons.
    pub fn strike(&mut self, at: Vec3, radius: f32, climate: &Climate, life: &mut Life) -> bool {
        let hit = self.tiles.within(at, 1.4 * radius * TILE_WIDTH);
        if hit
            .iter()
            .any(|&t| self.under_ice[t] || self.tiles.is_peak(t))
        {
            return false;
        }
        let depth = CRATER_DEPTH * radius;
        for tile in hit {
            let off = self.tiles.centres[tile].distance(at) / (radius * TILE_WIDTH);
            let luck = (tile as u32).wrapping_mul(0x85EB_CA6B) as f32 / u32::MAX as f32;
            life.kill(tile);
            self.vapour += std::mem::take(&mut self.drifts[tile]) as f64;
            self.snow_taken[tile] = self.spell;
            let rim = CRATER_RIM * depth * (0.7 + 0.6 * luck);
            if off < 1.0 {
                let floor = self.heights[tile] + rim * off.powi(4) - depth * (1.0 - off * off);
                self.lower(tile, floor);
                if off < 0.6 {
                    self.molten_until[tile] = climate.minute + GLOWS * (1.0 + luck);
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
        let free = self.seas.iter().position(|sea| sea.tiles.is_empty());
        let i = free.unwrap_or_else(|| {
            self.seas.push(Sea::default());
            self.seas.len() - 1
        });
        self.seas[i] = Sea {
            tiles: vec![tile as u32],
            level: self.heights[tile],
            volume: 0.0,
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
        if climate.heat > HOT {
            for sea in &mut self.seas {
                let dries = DRYING * (climate.heat - HOT) * sea.tiles.len() as f32;
                let dried = (dries as f64).min(sea.volume);
                sea.volume -= dried;
                self.vapour += dried;
            }
        }
        let icy = climate.heat < if self.icy { THAW } else { THAW - 0.05 };
        if icy && !self.icy {
            self.spell += 1;
        }
        self.icy = icy;
        if icy {
            self.snow(rng);
        }
        self.thaw_divots(climate);
        for i in 0..self.seas.len() {
            if !self.seas[i].tiles.is_empty() {
                self.settle(i, climate, life);
            }
        }
        self.show_water();
        self.thaw_land(climate);
        self.freeze_rivers(climate);
        if self.thirst() == 0.0 {
            for sea in &mut self.seas {
                sea.volume *= 1.0 - SEEPS as f64;
            }
        }
    }

    /// Water finds its ways again after the ground has moved. Basins shift to where the bottom is now,
    /// and deep hollows closed off by mountains become basins for the next time.
    fn find_ways_down(&mut self) {
        let mut basins = std::mem::take(&mut self.basins);
        for basin in &mut basins {
            loop {
                let ring = self.tiles.neighbours[*basin].iter().copied();
                let open = ring.filter(|&t| !self.tiles.is_peak(t));
                let lowest = open.min_by(|&a, &b| self.heights[a].total_cmp(&self.heights[b]));
                match lowest {
                    Some(next) if self.heights[next] < self.heights[*basin] => *basin = next,
                    _ => break,
                }
            }
        }
        basins.sort();
        basins.dedup();
        let (down, brim) = drain(self.tiles, &self.heights, &basins);
        let hollow = |&t: &usize| {
            let ring = &self.tiles.neighbours[t];
            brim[t] - self.heights[t] > HOLLOW
                && !self.tiles.is_peak(t)
                && ring.iter().all(|&n| self.heights[n] >= self.heights[t])
        };
        let hollows: Vec<usize> = (0..TILE_COUNT).filter(hollow).collect();
        // Water still runs over the brim of new hollows until the next time.
        self.shifted = !hollows.is_empty();
        basins.extend(hollows);
        (self.down, self.basins) = (down, basins);
    }

    // ---- Magma

    /// Opens rifts, and lets magma well up along them.
    fn well_up(&mut self, rng: &mut Rng, climate: &Climate, life: &mut Life) {
        let young = climate.minute < RIFT_YOUNG;
        let opens = if young { RIFT_OPENS } else { RIFT_LATER };
        if self.rifts.len() < RIFTS && rng.unit() < opens * self.restless {
            if !young && !self.asleep.is_empty() && rng.unit() < RIFT_WAKES {
                let which = (rng.unit() * self.asleep.len() as f32) as usize;
                let mut rift = self.asleep.swap_remove(which);
                rift.turns_left = (WAKES_FOR * rng.range(RIFT_LASTS) / TURN) as u32;
                self.rifts.push(rift);
            } else {
                self.open_rift(rng);
            }
        }
        for mut rift in std::mem::take(&mut self.rifts) {
            let whole = rift.share[rift.share.len() - 1];
            for _ in 0..(RIFT_FLOW * rift.line.len() as f32) as usize {
                let at = rng.unit() * whole;
                let i = rift.share.partition_point(|&s| s <= at);
                let from = rift.line[i.min(rift.line.len() - 1)] as usize;
                self.run_down(from, climate, life);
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
        self.molten_until[tile] = climate.minute + GLOWS;
        self.soil[tile] = false;
        life.kill(tile);
    }

    /// Opens a portal on the pentagon nearest to a hexagon.
    pub fn open_portal(&mut self, tile: usize) {
        let centres = &self.tiles.centres;
        let away = |&t: &usize| centres[t].distance(centres[tile]);
        let peaks = (0..TILE_COUNT).filter(|&t| self.tiles.is_peak(t));
        let nearest = peaks.min_by(|a, b| away(a).total_cmp(&away(b)));
        let nearest = nearest.expect("12 pentagons") as u32;
        if !self.portals.contains(&nearest) {
            self.portals.push(nearest);
        }
    }

    /// Whether magma does not well up here, for a glacier.
    fn is_chilled(&self, tile: usize) -> bool {
        let rings = &self.tiles.neighbours;
        self.under_ice[tile]
            || rings[tile]
                .iter()
                .any(|&t| self.under_ice[t] || rings[t].iter().any(|&t| self.under_ice[t]))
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
            .min_by(|&a, &b| self.heights[a].total_cmp(&self.heights[b]));
        let Some(start) = start else { return };
        self.rifted.push(start as u32);
        let ring = &self.tiles.neighbours[start];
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
                    self.heights[ahead.1]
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
                    summit = 0.15 + rng.unit().powi(3) * 3.0;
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
        let mut sum = 0.0;
        let share = pours.iter().map(|pour| {
            sum += pour;
            sum
        });
        let share = share.collect();
        self.rifts.push(Rift {
            line,
            share,
            turns_left: (rng.range(RIFT_LASTS) / TURN) as u32,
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
            let ring = self.tiles.neighbours[tile].iter().copied();
            let open = ring.filter(|&t| !self.tiles.is_peak(t));
            let lowest = open.min_by(|&a, &b| self.heights[a].total_cmp(&self.heights[b]));
            let luck = (tile as u32).wrapping_mul(0x85EB_CA6B) as f32 / u32::MAX as f32;
            let holds = CARRIES.0 + (CARRIES.1 - CARRIES.0) * luck * luck;
            match lowest {
                Some(next) if self.heights[tile] - self.heights[next] > holds => {
                    if self.under_ice[next] {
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
        self.basalt[tile] = true;
        self.desert[tile] = false;
        self.vapour += std::mem::take(&mut self.drifts[tile]) as f64;
        self.shifted = true;
    }

    // ---- Water

    /// Water from the air falls near the poles.
    fn lay_ice(&mut self, tile: usize, water: f32) {
        if self.drifts[tile] == 0.0 {
            self.icy_land.push(tile as u32);
        }
        self.drifts[tile] += water;
    }

    /// Ice on land turns back into water where it has become warm, a share of it each turn.
    fn thaw_land(&mut self, climate: &Climate) {
        let phase = self.turns % ICE_LASTS;
        let mut icy = std::mem::take(&mut self.icy_land);
        // Hexagons that lie together mostly follow each other, so each bunch runs off as one.
        for bunch in icy
            .chunks(16)
            .skip(phase as usize)
            .step_by(ICE_LASTS as usize)
        {
            let mut water = 0.0;
            for &tile in bunch {
                if !self.is_cold(climate, tile as usize) && !self.under_ice[tile as usize] {
                    water += std::mem::take(&mut self.drifts[tile as usize]);
                }
            }
            if water > 0.0 {
                self.run_off(climate, bunch[0] as usize, water as f64);
            }
        }
        if phase == 0 {
            // One that was cleared and covered again is there twice.
            icy.retain(|&t| self.drifts[t as usize] > 0.0);
            icy.sort_unstable();
            icy.dedup();
        }
        icy.append(&mut self.icy_land);
        self.icy_land = icy;
    }

    /// Rivers freeze over where it has become cold, and dry out where it has not.
    fn freeze_rivers(&mut self, climate: &Climate) {
        let thirst = self.thirst().max(0.01);
        let mut rivers = std::mem::take(&mut self.rivers);
        rivers.retain(|&t| {
            let tile = t as usize;
            let open = !self.under_ice[tile] && !self.is_sea(tile) && self.drifts[tile] == 0.0;
            if self.icy && self.is_cold(climate, tile) && open {
                self.lay_ice(tile, RIVER_ICE * thirst);
                self.streamed[tile] = FROZEN;
                return false;
            }
            climate.minute - self.streamed[tile] < BED_LASTS
        });
        self.rivers = rivers;
    }

    fn snow(&mut self, rng: &mut Rng) {
        let falls = self.vapour * SNOWFALL as f64;
        if falls >= 1.0 {
            self.vapour -= falls;
            self.drift(rng, SNOW_DRIFTS, falls / SNOW_DRIFTS as f64, SNOW_NEAR);
        }
    }

    /// Lays drifts of deep snow, each holding this much water, no farther from the poles than `near`.
    pub fn drift(&mut self, rng: &mut Rng, count: usize, each: f64, near: f32) {
        for _ in 0..count {
            let y = rng.between(near, 1.0) * if rng.unit() < 0.5 { 1.0 } else { -1.0 };
            let (sin, cos) = rng.between(0.0, std::f32::consts::TAU).sin_cos();
            let around = (1.0 - y * y).sqrt();
            let middle = Vec3::new(cos * around, y, sin * around).normalize();
            let mut drift = self.tiles.within(middle, DRIFT * TILE_WIDTH);
            drift.retain(|&t| !self.tiles.is_peak(t) && !self.under_ice[t]);
            if drift.is_empty() {
                self.vapour += each;
            }
            for &tile in &drift {
                self.lay_ice(tile, (each / drift.len() as f64) as f32);
            }
        }
    }

    /// Lets the water that is seen follow the seas, a little each turn.
    fn show_water(&mut self) {
        for tile in 0..TILE_COUNT {
            let gap = self.depth(tile) - self.seen[tile];
            self.seen[tile] += gap.clamp(-WATER_MOVES, WATER_MOVES);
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
            .map(|&t| self.heights[t as usize] as f64)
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
                if self.sea[tile] == own && self.heights[tile] as f64 >= level + margin {
                    self.sea[tile] = 0;
                    self.desert[tile] = climate.heat > HOT;
                    sum -= self.heights[tile] as f64;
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
            self.desert[tile] = false;
            life.kill(tile);
            // Snow that lay there melts into the sea.
            sea.volume += std::mem::take(&mut self.drifts[tile]) as f64;
            sum += self.heights[tile] as f64;
            count += 1;
            level = (sea.volume + sum) / count as f64;
            self.find_shore(tile, own, climate, &mut shore, &mut touching);
        }
        // While it is still spreading it does not pile up, nor does it fall because the ground it has yet to take is low.
        sea.level = level.min((brim + 1.0).max(before as f64)) as f32;
        touching.sort();
        touching.dedup();
        for other in touching {
            let other = std::mem::take(&mut self.seas[other as usize - 1]);
            // A pond that meets the ocean takes on its level, and not the other way round.
            let share = other.tiles.len() as f32 / (other.tiles.len() + sea.tiles.len()) as f32;
            sea.level += (other.level - sea.level) * share;
            for &tile in &other.tiles {
                if self.sea[tile as usize] > 0 {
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
        for &next in &self.tiles.neighbours[tile] {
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
                    shore.push(Reverse(ByHeight(self.heights[next] + dam, next)));
                }
                other => touching.push(other),
            }
        }
    }

    /// Works out which land is damp: that within reach of a river or the sea.
    pub fn find_damp(&mut self, climate: &Climate) {
        for &tile in &self.damp {
            self.steps[tile as usize] = DRY;
        }
        self.damp.clear();
        let seas = self.seas.iter().flat_map(|sea| &sea.tiles);
        // Only the field, as the rest changes below.
        let streamed = &self.streamed;
        let running = |t: &&u32| climate.minute - streamed[**t as usize] < RIVER_LASTS;
        let sources = self.rivers.iter().filter(running).chain(seas);
        for &tile in sources {
            let inland = |&t: &usize| !self.is_sea(t);
            let shore = self.tiles.neighbours[tile as usize].iter().any(inland);
            let open = !self.is_cold(climate, tile as usize);
            if shore && open && self.steps[tile as usize] == DRY {
                self.steps[tile as usize] = 0;
                self.damp.push(tile);
            }
        }
        let mut i = 0;
        while let Some(&tile) = self.damp.get(i) {
            i += 1;
            let tile = tile as usize;
            self.damp_until[tile] = climate.minute + DAMP_LASTS;
            for &next in &self.tiles.neighbours[tile] {
                let near = self.steps[tile] < self.reach[next];
                if near
                    && self.steps[next] == DRY
                    && !self.is_sea(next)
                    && !self.tiles.is_peak(next)
                {
                    self.steps[next] = self.steps[tile] + 1;
                    self.damp.push(next as u32);
                }
            }
        }
        self.wash();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            for (tile, ring) in planet.tiles.neighbours.iter().enumerate() {
                for &next in ring {
                    assert!(planet.slope(tile, next).abs() <= 1.0 + 1e-4);
                }
            }
            let mean = |from: f32, to: f32| {
                let band = (0..TILE_COUNT).filter(|&t| (from..to).contains(&centres[t].y.abs()));
                let (n, sum) = band.fold((0, 0.0), |(n, sum), t| (n + 1, sum + planet.heights[t]));
                sum / n as f32
            };
            let (poles, middle, equator) = (mean(0.9, 1.0), mean(0.45, 0.6), mean(0.0, 0.2));
            assert!(
                poles > middle + 2.0 && middle > equator,
                "{poles} {middle} {equator}"
            );
            let highest =
                (0..TILE_COUNT).max_by(|&a, &b| planet.heights[a].total_cmp(&planet.heights[b]));
            assert!(centres[highest.unwrap()].y.abs() > 0.6);
        }
    }

    #[test]
    fn the_ground_lies_between_the_heights_asked_for() {
        for (lowest, highest) in [(0.0, 8.0), (5.0, 65.0)] {
            let planet = Planet::between(3, lowest, highest);
            let least = planet.heights.iter().copied().fold(f32::MAX, f32::min);
            let most = planet.heights.iter().copied().fold(0.0, f32::max);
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
            .find(|&t| planet.heights[t] > 9.0 && (0.6..0.7).contains(&y(t)))
            .unwrap();
        let (at_, before) = (planet.tiles.centres[middle], planet.heights[middle]);
        assert!(planet.strike(at_, 12.0, &at(0.05, 0.0), &mut life));
        assert!(before - planet.heights[middle] > 4.0);
        let rim = planet.tiles.within(at_, 13.5 * TILE_WIDTH);
        let highest = rim.iter().map(|&t| planet.heights[t]).fold(0.0, f32::max);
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

        planet.under_ice[middle] = true;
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
        let spring = (0..TILE_COUNT).find(|&t| planet.heights[t] > 9.0).unwrap();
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
        assert!(bed.iter().all(|&t| planet.drifts[t as usize] == 0.0));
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
            planet.under_ice[tile] = !near.contains(&tile);
        }
        assert!(!planet.is_chilled(from));
        let before = planet.heights[from];
        for _ in 0..2000 {
            planet.run_down(from, &climate, &mut life);
        }
        assert!(planet.heights[from] - before < 10.0);
    }

    #[test]
    fn rivers_and_glaciers_wear_valleys_into_the_ground() {
        let mut planet = Planet::new(2);
        let before = planet.heights.clone();
        let from = (0..TILE_COUNT)
            .max_by(|&a, &b| before[a].total_cmp(&before[b]))
            .unwrap();
        let climate = at(0.45, 1.0);
        let mut way = Vec::new();
        for _ in 0..60 {
            way = planet.pour(&climate, from, 1.0);
        }
        let cut = |planet: &Planet, t: usize| before[t] - planet.heights[t];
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
            let from = (0..TILE_COUNT).find(|&t| planet.heights[t] > 9.0).unwrap();
            planet.pour(&climate, from, 1.0);
            planet.soil.fill(soft);
            // High ground right up to the water.
            planet.find_damp(&climate);
            for tile in (0..TILE_COUNT).filter(|&t| planet.steps[t] != 0) {
                planet.heights[tile] += 3.0;
            }
            let before = planet.heights.clone();
            for _ in 0..50 {
                planet.find_damp(&climate);
            }
            [1, 3].map(|steps| {
                let there = planet.damp.iter().map(|&t| t as usize);
                let there: Vec<_> = there.filter(|&t| planet.steps[t] == steps).collect();
                let cut = there.iter().map(|&t| before[t] - planet.heights[t]);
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
            .filter(|&t| planet.down[t] as usize == t)
            .min_by(|&a, &b| planet.heights[a].total_cmp(&planet.heights[b]))
            .unwrap();
        planet.pour(&climate, deepest, 60_000.0);
        for _ in 0..200 {
            planet.turn(&mut rng, &climate, &mut life);
        }
        let ocean = planet.level_at(deepest);
        // A pond on the shore, first in the list so that it finds the ocean and not the other way round.
        let wet = |t: &usize| planet.sea[*t] == planet.sea[deepest];
        let shore = (0..TILE_COUNT)
            .filter(|t| !planet.is_sea(*t))
            .find(|&t| planet.tiles.neighbours[t].iter().any(wet))
            .unwrap();
        planet.fill(shore);
        let pond = planet.sea[shore];
        planet.seas[pond as usize - 1].volume = 0.5;
        let seen = planet.surface(deepest);
        planet.turn(&mut rng, &climate, &mut life);
        assert!((planet.level_at(deepest) - ocean).abs() < 0.1);
        assert!((planet.surface(deepest) - seen).abs() <= 1.01 * WATER_MOVES * LEVEL_HEIGHT);
    }

    #[test]
    fn the_sea_spreads_freezes_and_dries_and_no_water_is_ever_lost() {
        let mut planet = Planet::new(4);
        planet.shut_rifts();
        let (mut rng, mut life) = (Rng::new(4), Life::default());
        let total = |planet: &Planet| {
            let snow: f64 = planet.drifts.iter().map(|&d| d as f64).sum();
            planet.volume() + planet.vapour + snow
        };
        let mut turns = |planet: &mut Planet, heat: f32, n: usize, water: f64| {
            for _ in 0..n {
                let climate = at(heat, planet.turns as f32 * TURN);
                if water > 0.0 {
                    planet.pour(&climate, 1000, water);
                }
                // These would add new water.
                planet.divots.clear();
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
            for &next in &planet.tiles.neighbours[tile as usize] {
                let dry = !planet.is_sea(next) && !planet.tiles.is_peak(next);
                assert!(
                    !dry || planet.heights[next] >= planet.level_at(tile as usize) - 1.1 * SHORE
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
        assert!(planet.desert.iter().filter(|&&d| d).count() > wide / 2);
        turns(&mut planet, 0.1, 150, 0.0);
        let poles = |t: usize| planet.tiles.centres[t].y.abs() > SNOW_NEAR - 0.05;
        let snowed = (0..TILE_COUNT).filter(|&t| planet.drifts[t] > 0.0);
        assert!(snowed.clone().count() > 1000 && snowed.clone().all(poles));
        assert!(near(total(&planet) + water as f64, 20_000.0));
    }
    #[test]
    fn magma_from_the_deepest_ground_builds_long_jagged_ranges_that_water_runs_around() {
        let mut planet = Planet::new(6);
        let (mut rng, mut life) = (Rng::new(6), Life::default());
        let before = planet.heights.clone();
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
        let rise = |t: usize| planet.heights[t] - before[t];
        let raised: Vec<usize> = (0..TILE_COUNT).filter(|&t| rise(t) > 4.0).collect();
        let highest = raised.iter().map(|&t| rise(t)).fold(0.0, f32::max);
        // All of it hangs together.
        let mut range = vec![raised[0]];
        let mut i = 0;
        while let Some(&tile) = range.get(i) {
            i += 1;
            for &next in &planet.tiles.neighbours[tile] {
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
        let steep = raised.iter().filter(|&&t| {
            planet.tiles.neighbours[t]
                .iter()
                .any(|&n| planet.slope(t, n) > 1.5)
        });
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

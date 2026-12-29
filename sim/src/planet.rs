//! The planet's ground and what moves over it: water, magma and falling rocks. Heights are in
//! levels of altitude. Everything here but `erode` and `pour` happens once each turn.

use crate::climate::{Climate, FREEZING, WARM_AGE};
use crate::glacier::Steer;
use crate::params::planet;
use crate::params::planet::*;
use crate::tiles::{STEERS, TILE_COUNT, TILE_WIDTH, Tiles};
use crate::{MILLION_YEARS_PER_SECOND, Rng};
use glam::{DVec3, Vec3};
use noise::{Fbm, MultiFractal, NoiseFn, Perlin};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

// Lengths, which params.csv has in hexagon widths.
const CHILL_REACH: f32 = planet::CHILL_REACH * TILE_WIDTH;

const DRY: u8 = u8::MAX;

/// What covers a hexagon. The order matches COVERS in look.ts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cover {
    Rock,
    Grass,
    Ember,
    Snow,
    SeaIce,
    Sea,
    DeepSea,
    Magma,
    River,
    Ice,
    Peak,
    /// Scoured bare by a glacier.
    Bedrock,
    /// Set from magma that met water: black glass.
    Obsidian,
    /// Set from magma by itself: dull and grey.
    Pumice,
}

/// What the ground was made from.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Stone {
    Plain,
    Pumice,
    Obsidian,
}

/// An opening that magma pours out of.
#[derive(Serialize, Deserialize)]
struct Vent {
    tile: usize,
    turns_left: u32,
}

#[derive(Serialize, Deserialize)]
pub struct Planet {
    #[serde(skip, default = "Tiles::shared")]
    pub tiles: &'static Tiles,
    /// Level of the ground at the centre of each tile. Between centres it is blended.
    pub heights: Vec<f32>,
    /// Depth of the water on each tile, in levels.
    pub water: Vec<f32>,
    /// Depth of the magma on each tile, in levels.
    pub magma: Vec<f32>,
    /// The age at which water last ran down each tile.
    streamed: Vec<f32>,
    /// Every tile with water on it or a stream through it, and whether a tile is in that list.
    wet: Vec<usize>,
    is_wet: Vec<bool>,
    /// Every tile with magma on it.
    hot: Vec<usize>,
    vents: Vec<Vent>,
    peaks: Vec<usize>,
    /// Hexagons to the nearest liquid water, up to `DAMP_REACH`, or `DRY`; and those not dry.
    damp: Vec<u8>,
    pub damp_tiles: Vec<usize>,
    /// Levels glaciers have carved off each tile since anything else last covered it.
    carved: Vec<f32>,
    /// The rock here is hardened magma.
    volcanic: Vec<Stone>,
    /// How far each tile has turned from bare rock to living soil, 0 to 1.
    pub soil: Vec<f32>,
    /// Every tile with any soil, and whether a tile is in that list.
    pub fertile: Vec<usize>,
    is_fertile: Vec<bool>,
    /// Local differences in warmth, so snow has ragged edges.
    weather: Vec<f32>,
    /// The age at which a glacier last chilled each tile; earlier where it only passed by.
    chilled: Vec<f32>,
    /// Moats around citadels, where magma lies for as long as the citadel stands.
    moat: Vec<bool>,
    /// The tile each tile was reached from in the search named below.
    #[serde(skip, default = "no_searches")]
    reached_from: Vec<u32>,
    /// Which search last reached each tile, so that searches need not clear anything.
    #[serde(skip, default = "no_searches")]
    reached: Vec<u32>,
    #[serde(skip)]
    searches: u32,
    turns: u32,
}

fn no_searches() -> Vec<u32> {
    vec![0; TILE_COUNT]
}

/// Unscaled height. Mountain ranges and valleys follow the long lines where noise crosses zero, so
/// they run on for a long way instead of standing alone. The peaks stand on highlands, and the land
/// falls away from the poles to the equator.
fn landscape(seed: u32, peaks: Vec<Vec3>) -> impl Fn(DVec3) -> f64 {
    let layer =
        |n: u32, octaves| Fbm::<Perlin>::new(seed.wrapping_add(n * 7919)).set_octaves(octaves);
    let (land, ranges, valleys, rough) = (layer(0, 3), layer(1, 4), layer(2, 3), layer(3, 3));
    move |at| {
        let line = |noise: &Fbm<Perlin>, scale: f64, width: f64| {
            let off = noise.get((at * scale).to_array()).abs() / width;
            (1.0 - off).max(0.0).powf(1.5)
        };
        let base = land.get((at * LAND_SCALE).to_array());
        // Ranges rise on high ground, and valleys cut through all but the lowest.
        let high = (0.5 + 1.6 * base).clamp(0.15, 1.0);
        let peak = peaks.iter().map(|p| p.as_dvec3().distance(at));
        let off = peak.fold(f64::MAX, f64::min) / 0.1;
        base + RANGE_HEIGHT * high * line(&ranges, RANGES[0] as f64, RANGES[1] as f64)
            - VALLEY_DEPTH * line(&valleys, VALLEYS[0] as f64, VALLEYS[1] as f64)
            + ROUGHNESS * rough.get((at * ROUGH_SCALE).to_array())
            + HIGHLANDS * (-off * off).exp()
            + POLE_HEIGHT * at.y.abs().powf(1.3)
    }
}

/// Fills the hollows outside the tropical lowlands, so that every hexagon there has a way down that never
/// climbs. Without it, meltwater would be caught close to the poles.
fn drain(tiles: &Tiles, heights: &mut [f32]) {
    let low = |t: &usize| {
        heights[*t] <= LOWLAND && tiles.centres[*t].y.abs() < TROPICS && !tiles.is_peak(*t)
    };
    let mut next: BinaryHeap<_> = (0..TILE_COUNT)
        .filter(low)
        .map(|t| Reverse((heights[t] as i32, t)))
        .collect();
    let mut drained = vec![false; TILE_COUNT];
    next.iter().for_each(|Reverse((_, t))| drained[*t] = true);
    // From the lowlands up, always from the lowest hexagon reached so far.
    while let Some(Reverse((_, tile))) = next.pop() {
        for &upper in &tiles.neighbours[tile] {
            if !drained[upper] && !tiles.is_peak(upper) {
                drained[upper] = true;
                heights[upper] = heights[upper].max(heights[tile]);
                next.push(Reverse((heights[upper] as i32, upper)));
            }
        }
    }
}

impl Planet {
    pub fn new(seed: u32) -> Self {
        let tiles = Tiles::shared();
        let peaks: Vec<usize> = (0..TILE_COUNT).filter(|&t| tiles.is_peak(t)).collect();
        let landscape = landscape(seed, peaks.iter().map(|&t| tiles.centres[t]).collect());
        let centres = tiles.centres.iter();
        let raw: Vec<f64> = centres.map(|c| landscape(c.as_dvec3())).collect();
        let (low, high) = raw.iter().fold((f64::MAX, f64::MIN), |(low, high), &h| {
            (low.min(h), high.max(h))
        });
        let weather = Fbm::<Perlin>::new(seed.wrapping_add(1)).set_octaves(3);
        let weather = |c: &Vec3| WEATHER * weather.get((c.as_dvec3() * 5.0).to_array()) as f32;
        let level = |raw: &f64| ((raw - low) / (high - low) * LEVELS as f64).floor() as f32;
        let mut heights: Vec<f32> = raw.iter().map(level).collect();
        for height in &mut heights {
            *height = height.min(LEVELS as f32 - 1.0);
        }
        drain(tiles, &mut heights);
        for &peak in &peaks {
            heights[peak] += PEAK_HEIGHT;
        }
        Self {
            heights,
            weather: tiles.centres.iter().map(weather).collect(),
            water: vec![0.0; TILE_COUNT],
            magma: vec![0.0; TILE_COUNT],
            streamed: vec![f32::NEG_INFINITY; TILE_COUNT],
            wet: Vec::new(),
            is_wet: vec![false; TILE_COUNT],
            hot: Vec::new(),
            vents: Vec::new(),
            peaks,
            damp: vec![DRY; TILE_COUNT],
            damp_tiles: Vec::new(),
            carved: vec![0.0; TILE_COUNT],
            volcanic: vec![Stone::Plain; TILE_COUNT],
            soil: vec![0.0; TILE_COUNT],
            fertile: Vec::new(),
            is_fertile: vec![false; TILE_COUNT],
            chilled: vec![f32::NEG_INFINITY; TILE_COUNT],
            moat: vec![false; TILE_COUNT],
            reached_from: vec![0; TILE_COUNT],
            reached: vec![0; TILE_COUNT],
            searches: 0,
            turns: 0,
            tiles,
        }
    }

    // ---- The lie of the land

    /// Level of the ground, or of the water lying on it.
    pub fn altitude(&self, tile: usize) -> f32 {
        self.heights[tile] + self.water[tile]
    }

    /// The altitude in whole levels, from 0 to the highest a new planet has.
    pub fn level(&self, tile: usize) -> usize {
        self.altitude(tile).round().clamp(0.0, LEVELS as f32 - 1.0) as usize
    }

    /// Levels up from one tile to the next, or down if negative.
    pub fn slope(&self, tile: usize, to: usize) -> f32 {
        self.altitude(to) - self.altitude(tile)
    }

    /// The ways a glacier may leave `tile`. Peaks are always shut. When straight on is shut,
    /// turning is allowed at any time.
    pub fn ways(&self, from: usize, tile: usize, can_turn: bool) -> Vec<Steer> {
        let open = |&steer: &Steer| !self.tiles.is_peak(self.tiles.exit(from, tile, steer));
        let straight = open(&Steer::Straight);
        let ways = STEERS.into_iter().filter(open);
        ways.filter(|&steer| steer == Steer::Straight || can_turn || !straight)
            .collect()
    }

    /// The straight lines open to a glacier leaving `tile`: at most one turn, then straight on.
    pub fn rays(&self, from: usize, tile: usize, can_turn: bool) -> Vec<Vec<usize>> {
        let ray = |steer| {
            let mut ray = vec![self.tiles.exit(from, tile, steer)];
            let mut before = tile;
            while ray.len() < LONGEST_RAY {
                let last = ray[ray.len() - 1];
                let next = self.tiles.exit(before, last, Steer::Straight);
                if self.tiles.is_peak(next) {
                    break;
                }
                before = last;
                ray.push(next);
            }
            ray
        };
        self.ways(from, tile, can_turn)
            .into_iter()
            .map(ray)
            .collect()
    }

    /// Height of what is seen, in planet radii: the ground, or the water or magma lying on it.
    pub fn surface(&self, tile: usize) -> f32 {
        (self.heights[tile] + self.water[tile].max(self.magma[tile])) * LEVEL_HEIGHT
    }

    pub fn surface_at(&self, dir: Vec3) -> f32 {
        let around = self.tiles.around(dir);
        around
            .iter()
            .map(|&(t, share)| self.surface(t) * share)
            .sum()
    }

    // ---- Warmth

    /// The planet's heat here: colder toward the poles, higher up, and where a glacier passed.
    pub fn warmth(&self, climate: &Climate, tile: usize) -> f32 {
        let toward_pole = self.tiles.centres[tile].y.powi(2);
        climate.heat + EQUATOR_WARMTH - POLE_COLD * toward_pole + self.weather[tile]
            - ALTITUDE_COLD * self.heights[tile].clamp(0.0, LEVELS as f32)
            - self.chill(climate, tile)
    }

    fn chill(&self, climate: &Climate, tile: usize) -> f32 {
        CHILL * (1.0 - (climate.age - self.chilled[tile]) / CHILL_LASTS).max(0.0)
    }

    /// Snow lies here, and water is frozen. In an ice age this spreads from the poles, and it
    /// lasts longest where glaciers passed.
    pub fn is_cold(&self, climate: &Climate, tile: usize) -> bool {
        self.warmth(climate, tile) < FREEZING
    }

    /// Chills the ground around a stretch of glacier, less so further from it.
    pub fn chill_around(&mut self, pos: Vec3, size: f32, age: f32) {
        let reach = size + CHILL_REACH;
        for tile in self.tiles.within(pos, reach) {
            let off = pos.distance(self.tiles.centres[tile]) / reach;
            let since = age - 0.5 * CHILL_LASTS * off;
            self.chilled[tile] = self.chilled[tile].max(since);
        }
    }

    // ---- What covers a tile

    /// Deep, open water.
    pub fn is_sea(&self, climate: &Climate, tile: usize) -> bool {
        self.water[tile] > SEA_DEPTH && !self.is_cold(climate, tile)
    }

    /// Whether life can spread here: dry land, neither frozen nor scorched.
    pub fn is_habitable(&self, climate: &Climate, tile: usize) -> bool {
        !self.is_barren(tile)
            && !self.tiles.is_peak(tile)
            && (FREEZING..SCORCHING).contains(&self.warmth(climate, tile))
    }

    /// Under water or magma, where nothing living lasts.
    pub fn is_barren(&self, tile: usize) -> bool {
        self.magma[tile] > 0.0 || self.water[tile] > SHALLOWEST
    }

    /// What covers a tile, apart from life. Only for show.
    pub fn cover(&self, climate: &Climate, tile: usize) -> Cover {
        // The same random number for a tile every time, so that hexagons change one by one.
        let luck = (tile as u32).wrapping_mul(0x9E37_79B9) as f32 / u32::MAX as f32;
        let (warmth, cold) = (self.warmth(climate, tile), self.is_cold(climate, tile));
        if self.tiles.is_peak(tile) {
            Cover::Peak
        } else if self.magma[tile] > 0.0 {
            Cover::Magma
        } else if climate.sun_expansion > 0.1 + luck * 0.8 {
            Cover::Ember
        } else if self.water[tile] > SHALLOWEST {
            match self.water[tile] {
                _ if cold => Cover::SeaIce,
                depth if depth > DEEP_SEA => Cover::DeepSea,
                _ => Cover::Sea,
            }
        } else if climate.age - self.streamed[tile] < STREAM_LASTS {
            if cold { Cover::Ice } else { Cover::River }
        } else if self.carved[tile] > SCOURED.0 + luck * SCOURED.1 && self.soil[tile] < 1.0 {
            Cover::Bedrock
        } else if cold {
            Cover::Snow
        } else if self.soil[tile] > 0.4 + luck * 0.6 && warmth < SCORCHING {
            Cover::Grass
        } else {
            match self.volcanic[tile] {
                Stone::Plain => Cover::Rock,
                Stone::Pumice => Cover::Pumice,
                Stone::Obsidian => Cover::Obsidian,
            }
        }
    }

    /// Hexagons under water, and volcanoes pouring out magma.
    pub fn count_water(&self) -> usize {
        let deep = |&&t: &&usize| self.water[t] > SHALLOWEST;
        self.wet.iter().filter(deep).count()
    }

    pub fn count_volcanoes(&self) -> usize {
        self.vents.len() + self.peaks.len()
    }

    // ---- Water

    fn wet(&mut self, tile: usize) {
        if !self.is_wet[tile] {
            self.is_wet[tile] = true;
            self.wet.push(tile);
        }
    }

    /// Water runs down this tile now.
    pub fn stream(&mut self, tile: usize, age: f32) {
        self.streamed[tile] = age;
        self.wet(tile);
    }

    /// No water runs here: peaks are too steep, and moats boil it away.
    fn is_shut(&self, tile: usize) -> bool {
        self.moat[tile] || self.tiles.is_peak(tile)
    }

    /// Pours out water, measured in hexagons one level deep. It runs down the steepest way to the
    /// nearest hollow and spreads there from the lowest hexagon to the next, as a lake with a flat
    /// top. Once that finds a way out over the lowest side, the rest runs on from there.
    pub fn pour(&mut self, mut at: usize, mut volume: f32, age: f32) {
        // shortcut: an ocean is searched whole each time, keep lakes as objects when they pass
        // 50,000 hexagons
        for _ in 0..60 {
            loop {
                let ring = self.tiles.neighbours[at].iter().copied();
                let open = ring.filter(|&t| !self.is_shut(t));
                let lowest = open.min_by(|&a, &b| self.altitude(a).total_cmp(&self.altitude(b)));
                match lowest {
                    Some(next) if self.slope(at, next) < -FLAT => {
                        self.stream(at, age);
                        at = next;
                    }
                    _ => break,
                }
            }

            // The lake so far, its level, and its shore from the lowest up, each with the tile of
            // the lake it was reached from.
            let mut level = self.altitude(at);
            let (mut lake, mut shore) = (Vec::new(), BinaryHeap::new());
            // Shore at the very level of the lake: most of it, and quicker to keep apart.
            let mut flush = Vec::new();
            self.searches += 1;
            self.reached[at] = self.searches;
            let mut newest = at;
            let outlet = loop {
                lake.push(newest);
                for &next in &self.tiles.neighbours[newest] {
                    if self.reached[next] != self.searches && !self.is_shut(next) {
                        self.reached[next] = self.searches;
                        self.reached_from[next] = newest as u32;
                        let height = self.altitude(next);
                        if (height - level).abs() <= FLAT {
                            flush.push(next);
                        } else {
                            shore.push(Reverse(((height * 1e5) as i32, next)));
                        }
                    }
                }
                // Lower shore first, as that is the way out.
                let lower = shore
                    .peek()
                    .is_some_and(|Reverse((_, t))| self.altitude(*t) < level - FLAT);
                if !lower && let Some(next) = flush.pop() {
                    newest = next;
                    continue;
                }
                let Some(Reverse((_, next))) = shore.pop() else {
                    break None;
                };
                let from = self.reached_from[next] as usize;
                let height = self.altitude(next);
                if height < level - FLAT {
                    break Some((next, from));
                }
                let needed = (height - level) * lake.len() as f32;
                if needed >= volume {
                    level += volume / lake.len() as f32;
                    volume = 0.0;
                    break None;
                }
                volume -= needed.max(0.0);
                level = level.max(height);
                newest = next;
            };
            // Where the side has been cut lower, the lake drains down to the cut.
            if let Some((next, from)) = outlet {
                let sill = self.heights[from].max(self.altitude(next)).min(level);
                for &tile in &lake {
                    let depth = |level: f32| (level - self.heights[tile]).max(0.0);
                    volume += depth(level) - depth(sill);
                }
                level = sill;
                // The water crosses to the way out.
                let mut tile = from;
                while tile != at {
                    self.stream(tile, age);
                    tile = self.reached_from[tile] as usize;
                }
            }
            for tile in lake {
                self.water[tile] = (level - self.heights[tile]).max(0.0);
                self.wet(tile);
            }
            match outlet {
                Some((next, _)) if volume > 0.0 => at = next,
                _ => return,
            }
        }
        // Whatever is still running after so many lakes sinks into the ground.
    }

    /// Cuts a channel of up to `steps` hexagons from `from` toward `to`, along the lowest ground
    /// that way and never climbing, until it meets a wall or magma. Returns its hexagons.
    pub fn cut_channel(&mut self, from: usize, to: Vec3, steps: usize) -> Vec<usize> {
        let centres = &self.tiles.centres;
        let mut channel = vec![from];
        while channel.len() <= steps {
            let at = channel[channel.len() - 1];
            let ring = self.tiles.neighbours[at].iter().copied();
            let onward = ring.filter(|&t| {
                !self.tiles.is_peak(t) && (centres[t] - centres[at]).dot(to) > 0.5 * TILE_WIDTH
            });
            let lowest = onward.min_by(|&a, &b| self.altitude(a).total_cmp(&self.altitude(b)));
            let Some(next) = lowest else { break };
            let rise = self.slope(at, next);
            if rise > WALL || self.magma[next] > 0.0 {
                break;
            }
            self.heights[next] -= (rise + 2.0 * FLAT).max(0.0);
            channel.push(next);
        }
        channel
    }

    /// Water wears down its bed and shores, seeps away, dries up in great heat, and makes the land near it damp.
    fn turn_water(&mut self, rng: &mut Rng, climate: &Climate) {
        let dried =
            RAIN_EVERY as f32 * (SEEPAGE + EVAPORATION * (climate.heat - WARM_AGE).max(0.0));
        for tile in std::mem::take(&mut self.wet) {
            self.water[tile] = (self.water[tile] - dried).max(0.0);
            let flowed = climate.age - self.streamed[tile];
            if self.water[tile] == 0.0 && flowed > STREAM_LASTS {
                self.is_wet[tile] = false;
                continue;
            }
            self.wet.push(tile);
            if self.is_cold(climate, tile) {
                continue;
            }
            // Pumice that water reaches swells into obsidian, and pushes the water aside.
            if self.volcanic[tile] == Stone::Pumice {
                self.volcanic[tile] = Stone::Obsidian;
                self.heights[tile] += SWELLS;
                self.carved[tile] = 0.0;
                self.water[tile] = (self.water[tile] - SWELLS).max(0.0);
                self.soil[tile] = 0.0;
            }
            if self.water[tile] > SHALLOWEST {
                for &next in &self.tiles.neighbours[tile] {
                    if self.altitude(tile) < self.heights[next] && !self.is_shut(next) {
                        self.heights[next] -= RAIN_EVERY as f32 * SHORE_EROSION;
                    }
                }
            } else if flowed < (RAIN_EVERY + 1) as f32 * MILLION_YEARS_PER_SECOND
                && self.heights[tile] > FLOOR
            {
                self.heights[tile] -= RAIN_EVERY as f32 * STREAM_EROSION;
            }
        }

        self.find_damp(climate);
        self.spread_soil(rng, climate);
    }

    /// Works out which land is damp, and starts turning it to soil.
    fn find_damp(&mut self, climate: &Climate) {
        for tile in self.damp_tiles.drain(..) {
            self.damp[tile] = DRY;
        }
        for i in 0..self.wet.len() {
            if !self.is_cold(climate, self.wet[i]) {
                self.damp[self.wet[i]] = 0;
                self.damp_tiles.push(self.wet[i]);
            }
        }
        let mut i = 0;
        while let Some(&tile) = self.damp_tiles.get(i) {
            i += 1;
            // Water weathers scoured rock before anything can grow there.
            if self.carved[tile] > SCOURED.0 {
                self.carved[tile] -= WEATHERING;
            } else {
                self.sow(tile);
            }
            if self.damp[tile] == DAMP_REACH {
                continue;
            }
            for &next in &self.tiles.neighbours[tile] {
                if self.damp[next] == DRY {
                    self.damp[next] = self.damp[tile] + 1;
                    self.damp_tiles.push(next);
                }
            }
        }
    }

    /// Bare rock begins to turn to soil. Nothing takes hold on obsidian.
    fn sow(&mut self, tile: usize) {
        if self.volcanic[tile] == Stone::Obsidian {
            return;
        }
        if !self.is_fertile[tile] {
            self.is_fertile[tile] = true;
            self.fertile.push(tile);
        }
        self.soil[tile] = self.soil[tile].max(0.01);
    }

    /// Soil deepens, and then creeps on across the rock beside it: quickly where it is warm, and
    /// not at all under snow. So life follows the water, and then walks away from it.
    fn spread_soil(&mut self, rng: &mut Rng, climate: &Climate) {
        for tile in std::mem::take(&mut self.fertile) {
            self.is_fertile[tile] = false;
            // Magma or an asteroid has laid it bare again.
            if self.soil[tile] == 0.0 {
                continue;
            }
            self.sow(tile);
            if self.soil[tile] < 1.0 {
                self.soil[tile] = (self.soil[tile] + SOIL_GROWTH).min(1.0);
                continue;
            }
            let warmth = self.warmth(climate, tile);
            let mild = ((warmth - FREEZING) / SOIL_WARMTH).clamp(0.0, 1.0);
            if warmth >= SCORCHING {
                continue;
            }
            // A chance of 2.3 is two tries, and a third three times in ten.
            for _ in 0..(SOIL_SPREAD * mild + rng.unit()) as u32 {
                let ring = &self.tiles.neighbours[tile];
                let next = ring[(rng.unit() * ring.len() as f32) as usize];
                if self.soil[next] == 0.0
                    && self.carved[next] <= SCOURED.0
                    && !self.is_barren(next)
                    && !self.tiles.is_peak(next)
                {
                    self.sow(next);
                }
            }
        }
    }

    // ---- Fire and stone

    fn add_magma(&mut self, tile: usize, depth: f32) {
        if self.magma[tile] == 0.0 {
            self.hot.push(tile);
        }
        self.magma[tile] += depth;
    }

    /// Magma runs down the flanks of the mountain it has built, and stops where they grow gentle. So
    /// volcanoes make cones rather than needles.
    fn erupt(&mut self, mut at: usize, depth: f32, climate: &Climate) {
        let top = |t: usize| self.heights[t] + self.magma[t];
        loop {
            let ring = self.tiles.neighbours[at].iter().copied();
            let open = ring.filter(|&t| !self.is_shut(t) && self.chill(climate, t) == 0.0);
            match open.min_by(|&a, &b| top(a).total_cmp(&top(b))) {
                Some(next) if top(at) - top(next) > FLANK => at = next,
                _ => break,
            }
        }
        self.add_magma(at, depth);
    }

    /// Volcanoes break out in the deepest lowlands, and for a short while in the deep gullies that
    /// glaciers leave, and pour out magma. It creeps downhill, one
    /// hexagon a turn, and hardens into new rock, so that in time a mountain stands there. Nothing
    /// breaks out or flows where a glacier has chilled the ground.
    fn turn_magma(&mut self, rng: &mut Rng, climate: &Climate) {
        let youth = (1.0 - climate.age / SETTLED).max(0.0);
        let most = (MOST_VENTS as f32 * (1.0 + YOUNG_VENTS * youth)) as usize;
        let tries = (VENT_TRIES as f32 * (1.0 + YOUNG_VENTS * youth)) as usize;
        for _ in 0..tries {
            let tile = rng.hexagon(self.tiles);
            if self.vents.len() < most
                && self.heights[tile] <= EXTREME_LOW
                && self.chill(climate, tile) == 0.0
                && !self.moat[tile]
            {
                let turns_left = rng.range(VENT_LASTS) as u32;
                self.vents.push(Vent { tile, turns_left });
            }
        }
        // A gully fills once, about as deep as it was cut.
        for _ in 0..GULLY_TRIES {
            let tile = rng.hexagon(self.tiles);
            if self.carved[tile] >= GULLY && self.chill(climate, tile) == 0.0 && !self.moat[tile] {
                self.add_magma(tile, self.carved[tile]);
                self.carved[tile] = 0.0;
            }
        }
        for mut vent in std::mem::take(&mut self.vents) {
            vent.turns_left -= 1;
            if vent.turns_left > 0
                && !self.moat[vent.tile]
                && self.chill(climate, vent.tile) == 0.0
                && self.heights[vent.tile] < CEILING
            {
                self.erupt(vent.tile, VENT_FLOW, climate);
                self.vents.push(vent);
            }
        }
        for i in 0..self.peaks.len() {
            let ring = &self.tiles.neighbours[self.peaks[i]];
            let tile = ring[(rng.unit() * ring.len() as f32) as usize];
            if self.chill(climate, tile) == 0.0 && self.heights[tile] < CEILING && !self.moat[tile]
            {
                self.erupt(tile, PEAK_FLOW, climate);
            }
        }

        let top = |planet: &Self, t: usize| planet.heights[t] + planet.magma[t];
        for i in 0..self.hot.len() {
            let tile = self.hot[i];
            let ring = self.tiles.neighbours[tile].iter().copied();
            let open = ring.filter(|&t| !self.is_shut(t) && self.chill(climate, t) == 0.0);
            let lowest = open.min_by(|&a, &b| top(self, a).total_cmp(&top(self, b)));
            if let Some(next) = lowest {
                let drop = top(self, tile) - top(self, next);
                if drop > MAGMA_FLOW.0 {
                    let moved = self.magma[tile].min(drop * MAGMA_FLOW.1);
                    self.add_magma(next, moved);
                    // Never quite all of it, so that a tile is only ever once in the list.
                    self.magma[tile] = (self.magma[tile] - moved).max(1e-4);
                }
            }
        }
        for tile in std::mem::take(&mut self.hot) {
            let quenched = self.damp[tile] != DRY;
            let (least, share) = if quenched { QUENCHING } else { HARDENING };
            let mut rock = least + share * self.magma[tile];
            if self.magma[tile] - rock < 0.05 {
                rock = self.magma[tile];
            }
            self.magma[tile] -= rock;
            rock *= if quenched { PILING } else { 1.0 };
            self.heights[tile] += rock;
            self.volcanic[tile] = if quenched {
                Stone::Obsidian
            } else {
                Stone::Pumice
            };
            self.carved[tile] = 0.0;
            self.soil[tile] = 0.0;
            self.water[tile] = (self.water[tile] - rock).max(0.0);
            if self.magma[tile] > 0.0 {
                self.hot.push(tile);
            }
        }
    }

    /// Levels the ground for a citadel and digs a moat round it, down to where magma lies. Fails
    /// where a peak, water, magma or a glacier is in the way.
    pub fn build_citadel(&mut self, climate: &Climate, centre: usize) -> bool {
        let rings = self.tiles.rings(centre, CITADEL + 1);
        let clear =
            |&t: &usize| !self.is_shut(t) && !self.is_barren(t) && self.chill(climate, t) == 0.0;
        if !rings.iter().flatten().all(clear) {
            return false;
        }
        let level = self.heights[centre];
        for &tile in rings[..=CITADEL].iter().flatten() {
            self.heights[tile] = level;
        }
        for &tile in &rings[CITADEL + 1] {
            self.heights[tile] = level - MOAT.0;
            self.water[tile] = 0.0;
            self.magma[tile] = MOAT.1;
            self.moat[tile] = true;
        }
        true
    }

    #[cfg(test)]
    pub fn is_moat(&self, tile: usize) -> bool {
        self.moat[tile]
    }

    /// Fills one hexagon of a moat with solid ground, level with the citadel.
    pub fn fill_moat(&mut self, tile: usize) {
        if std::mem::take(&mut self.moat[tile]) {
            self.magma[tile] = 0.0;
            self.heights[tile] += MOAT.0;
            self.volcanic[tile] = Stone::Plain;
            self.carved[tile] = 0.0;
            self.soil[tile] = 1.0;
        }
    }

    /// Once a citadel has fallen, the magma in its moat sets like any other.
    pub fn abandon_citadel(&mut self, centre: usize) {
        for tile in self
            .tiles
            .rings(centre, CITADEL + 1)
            .swap_remove(CITADEL + 1)
        {
            if std::mem::take(&mut self.moat[tile]) && self.magma[tile] > 0.0 {
                self.hot.push(tile);
            }
        }
    }

    /// Digs a round crater with a raised rim, `radius` hexagons across its half and `depth` levels
    /// deep. Water in its way collects at the bottom.
    pub fn strike(&mut self, centre: usize, radius: f32, depth: f32, age: f32) {
        let middle = self.tiles.centres[centre];
        let mut water = 0.0;
        for tile in self.tiles.within(middle, 1.4 * radius * TILE_WIDTH) {
            if self.tiles.is_peak(tile) {
                continue;
            }
            let off = middle.distance(self.tiles.centres[tile]) / (radius * TILE_WIDTH);
            let change = if off < 1.0 {
                -depth * (1.0 - off.powi(3))
            } else {
                0.35 * depth * (1.4 - off) / 0.4
            };
            self.heights[tile] = (self.heights[tile] + change).max(FLOOR);
            self.carved[tile] = 0.0;
            self.volcanic[tile] = Stone::Plain;
            self.soil[tile] = 0.0;
            water += std::mem::take(&mut self.water[tile]);
        }
        if water > 0.0 {
            self.pour(centre, water, age);
        }
    }

    /// Wears down the ground within `radius` of `pos`. Peaks never wear. Soil goes, and once it has cut deep enough bedrock shows.
    pub fn erode(&mut self, pos: Vec3, radius: f32, speed: f32, mass: f32, dt: f32) {
        // A glacier spends 2 * radius / speed over each spot. Multiplying by speed squared over
        // radius makes faster ones leave deeper grooves, and wide ones no deeper than narrow ones.
        let depth = EROSION / TILE_WIDTH * speed * speed / radius * mass.min(HEAVIEST) * dt;
        for tile in self.tiles.within(pos, radius) {
            let falloff = 1.0 - pos.distance(self.tiles.centres[tile]) / radius;
            if falloff > 0.0 && !self.tiles.is_peak(tile) {
                let worn = (depth * falloff).min(self.heights[tile] - FLOOR);
                self.heights[tile] -= worn.max(0.0);
                self.carved[tile] += worn.max(0.0);
                self.soil[tile] = 0.0;
            }
        }
        self.break_walls(pos, radius);
    }

    /// Rock beside a cut breaks away in ledges, so that a canyon widens toward its rim.
    fn break_walls(&mut self, pos: Vec3, radius: f32) {
        let floor = self.heights[self.tiles.at(pos)];
        for tile in self.tiles.within(pos, radius + LEDGES.0 * TILE_WIDTH) {
            let off = (pos.distance(self.tiles.centres[tile]) - radius) / TILE_WIDTH;
            if off <= 0.0 || self.water[tile] > 0.0 || self.is_shut(tile) {
                continue;
            }
            // The same random number for a tile every time, for ragged edges.
            let luck = (tile as u32).wrapping_mul(0x9E37_79B9) as f32 / u32::MAX as f32;
            let ledge = floor + LEDGES.1 * (1.0 + (off + luck).floor());
            let fallen = self.heights[tile] - ledge;
            if fallen > 0.0 {
                self.heights[tile] = ledge;
                self.carved[tile] += fallen;
                self.soil[tile] = 0.0;
            }
        }
    }

    /// One turn of everything that moves by itself.
    pub fn turn(&mut self, rng: &mut Rng, climate: &Climate) {
        self.turn_magma(rng, climate);
        // Water changes the land slowly, so several turns of that are done at once.
        self.turns += 1;
        if self.turns % RAIN_EVERY == 1 {
            self.turn_water(rng, climate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MILD: Climate = Climate {
        age: 5_000.0,
        heat: 0.4,
        sun_expansion: 0.0,
        deluge: false,
    };
    const COLD: Climate = Climate { heat: 0.1, ..MILD };
    const HOT: Climate = Climate { heat: 0.65, ..MILD };

    fn volume(planet: &Planet) -> f32 {
        planet.water.iter().sum()
    }

    #[test]
    fn glaciers_leave_bare_rock_that_only_water_softens() {
        let mut planet = Planet::new(5);
        let at = planet.tiles.at(Vec3::new(0.7, 0.1, 0.5).normalize());
        planet.soil[at] = 1.0;
        for _ in 0..4 {
            planet.erode(
                planet.tiles.centres[at],
                2.0 * TILE_WIDTH,
                2.0 * TILE_WIDTH,
                10.0,
                1.0 / 10.0,
            );
        }
        assert!(planet.carved[at] < GULLY, "deeper, magma would fill it");
        for climate in [MILD, COLD] {
            assert_eq!(
                planet.cover(&climate, at),
                Cover::Bedrock,
                "even under snow"
            );
        }
        let mut rng = Rng::new(1);
        for turn in 0..900 {
            planet.stream(at, MILD.age);
            planet.turn(&mut rng, &MILD);
            assert!(turn > 20 || planet.soil[at] == 0.0, "it lasts a while");
        }
        assert_eq!(planet.soil[at], 1.0, "but life comes back beside water");
    }

    #[test]
    fn land_has_twenty_levels_and_steep_slopes() {
        for seed in 0..6 {
            let planet = Planet::new(seed);
            let open = || (0..TILE_COUNT).filter(|&t| !planet.tiles.is_peak(t));
            let mut counts = [0; LEVELS];
            open().for_each(|t| counts[planet.level(t)] += 1);
            println!("seed {seed}: hexagons at each level {counts:?}");
            assert!(counts.iter().all(|&count| count > 0));
            let step = |t: usize| {
                let ring = planet.tiles.neighbours[t].iter();
                let ring = ring.filter(|&&n| !planet.tiles.is_peak(n));
                let steps = ring.map(|&n| planet.level(t).abs_diff(planet.level(n)));
                steps.max().unwrap()
            };
            let mut steps = [0; LEVELS];
            open().for_each(|t| steps[step(t)] += 1);
            println!("steepest step from each hexagon {steps:?}");
            let steep = steps[2..].iter().sum::<usize>() as f32 / TILE_COUNT as f32;
            assert!((0.04..0.3).contains(&steep), "{steep} of the land is steep");
        }
    }

    #[test]
    fn there_is_always_a_way_on() {
        let planet = Planet::new(2);
        let tiles = planet.tiles;
        for tile in (0..TILE_COUNT).step_by(7).filter(|&t| !tiles.is_peak(t)) {
            for &from in &tiles.neighbours[tile] {
                for can_turn in [false, true] {
                    let ways = planet.ways(from, tile, can_turn);
                    assert!(!ways.is_empty());
                    for ray in planet.rays(from, tile, can_turn) {
                        let first = tiles.steer_to(from, tile, ray[0]).expect("a neighbour");
                        assert!(ways.contains(&first));
                        let (mut from, mut tile) = (tile, ray[0]);
                        for &next in &ray[1..] {
                            assert_eq!(tiles.steer_to(from, tile, next), Some(Steer::Straight));
                            (from, tile) = (tile, next);
                        }
                        assert!(ray.iter().all(|&t| !tiles.is_peak(t)));
                    }
                }
            }
        }
    }

    #[test]
    fn snow_spreads_from_the_poles_as_the_planet_cools() {
        let planet = Planet::new(3);
        let share = |climate: Climate, low: f32, high: f32| {
            let centres = planet.tiles.centres.iter().enumerate();
            let band = centres.filter(|(_, c)| (low..=high).contains(&c.y.abs()));
            let band: Vec<usize> = band.map(|(t, _)| t).collect();
            let snow = band.iter().filter(|&&t| planet.is_cold(&climate, t));
            snow.count() as f32 / band.len() as f32
        };
        let bands = [(0.95, 1.0), (0.5, 0.7), (0.0, 0.2)];
        let [hot, mild, cold] = [HOT, MILD, COLD].map(|c| bands.map(|(l, h)| share(c, l, h)));
        println!("snow from pole to tropics: hot {hot:?}, mild {mild:?}, cold {cold:?}");
        assert_eq!(hot, [0.0; 3]);
        assert!(mild[0] > 0.9 && mild[1] < 0.2 && mild[2] == 0.0);
        assert!(cold[0] == 1.0 && cold[1] > 0.8 && cold[2] < 0.5);
    }

    #[test]
    fn snow_lingers_where_a_glacier_passed() {
        let mut planet = Planet::new(3);
        let near = |t: &usize| (0.05..0.1).contains(&(planet.warmth(&MILD, *t) - FREEZING));
        let here = (0..TILE_COUNT).find(near).unwrap();
        assert!(!planet.is_cold(&MILD, here));
        planet.chill_around(planet.tiles.centres[here], TILE_WIDTH, MILD.age);
        let later = |after: f32| Climate {
            age: MILD.age + after,
            ..MILD
        };
        assert!(planet.is_cold(&MILD, here));
        assert!(planet.is_cold(&later(0.4 * CHILL_LASTS), here));
        assert!(!planet.is_cold(&later(CHILL_LASTS), here), "not for ever");
    }

    #[test]
    fn water_runs_down_and_fills_hollows_into_flat_lakes() {
        for seed in 0..4 {
            let mut planet = Planet::new(seed);
            let source = planet.tiles.at(Vec3::new(0.3, 0.8, -0.4).normalize());
            let mut poured = 0.0;
            let mut last = 0;
            for _ in 0..200 {
                planet.pour(source, 20.0, 0.0);
                poured += 20.0;
                assert!(
                    (volume(&planet) / poured - 1.0).abs() < 0.01,
                    "none is lost"
                );
                assert!(planet.count_water() + 40 > last, "lakes grow");
                last = planet.count_water();
            }
            println!("seed {seed}: {poured} of water covers {last} hexagons");
            assert!(last > 200);
            // Each stretch of water is level, up to a waterfall between two lakes.
            let deep: Vec<usize> = (0..TILE_COUNT).filter(|&t| planet.water[t] > 0.3).collect();
            let mut uneven = 0;
            for &tile in &deep {
                assert!(planet.heights[tile] <= planet.heights[source]);
                for &next in &planet.tiles.neighbours[tile] {
                    let lower = planet.slope(tile, next) < -0.05;
                    uneven += lower as usize;
                }
            }
            assert_eq!(uneven, 0, "water stands beside lower ground");
        }
    }

    #[test]
    fn meltwater_from_the_poles_runs_ahead_to_the_equator() {
        let mut arrived = 0;
        for seed in 0..12 {
            let mut planet = Planet::new(seed);
            assert_eq!(volume(&planet), 0.0, "a new planet is bare rock");
            let source = planet.tiles.at(Vec3::new(0.1, 1.0, 0.1).normalize());
            let mut turns = 0;
            let furthest = loop {
                planet.pour(source, 25.0, 0.0);
                turns += 1;
                let wet = planet.wet.iter().map(|&t| planet.tiles.centres[t].y);
                let furthest = wet.fold(1.0, f32::min);
                if furthest < 0.25 || turns == 150 {
                    break furthest;
                }
            };
            println!(
                "seed {seed}: down to latitude {:.0} in {turns} turns",
                furthest.asin().to_degrees()
            );
            arrived += (furthest < 0.25) as u32;
        }
        assert!(arrived >= 9, "only {arrived} of 12 reached the tropics");
    }

    #[test]
    fn channels_lead_away_and_never_climb() {
        let mut planet = Planet::new(3);
        let mut longest = 0;
        for start in (0..TILE_COUNT)
            .step_by(9_973)
            .filter(|&t| !planet.tiles.is_peak(t))
        {
            let at = planet.tiles.centres[start];
            let to = at.any_orthonormal_vector();
            let channel = planet.cut_channel(start, to, 14);
            for pair in channel.windows(2) {
                assert!(planet.slope(pair[0], pair[1]) < 0.0);
            }
            longest = longest.max(channel.len());
            let end = planet.tiles.centres[channel[channel.len() - 1]];
            assert!((end - at).dot(to) >= 0.4 * TILE_WIDTH * (channel.len() - 1) as f32);
        }
        assert_eq!(longest, 15);
    }

    #[test]
    fn a_lake_drains_when_its_side_is_cut() {
        let mut planet = Planet::new(1);
        let middle = planet.tiles.at(Vec3::X);
        let off = |p: &Planet, t: usize| p.tiles.centres[t].distance(Vec3::X) / TILE_WIDTH;
        for t in 0..TILE_COUNT {
            // A bowl on a plain that slopes away from it.
            let off = off(&planet, t);
            planet.heights[t] = if off < 4.5 { 4.0 } else { 10.0 - 0.2 * off };
        }
        planet.pour(middle, 150.0, 0.0);
        let before = planet.water[middle];
        assert!(before > 1.5);
        for t in planet.tiles.within(Vec3::X, 40.0 * TILE_WIDTH) {
            if planet.tiles.centres[t].z.abs() < TILE_WIDTH && planet.tiles.centres[t].y > 0.0 {
                let cut = 4.5 - 0.1 * off(&planet, t);
                planet.heights[t] = planet.heights[t].min(cut);
            }
        }
        planet.pour(middle, 0.1, 0.0);
        println!(
            "depth {before} before the cut and {} after",
            planet.water[middle]
        );
        assert!(planet.water[middle] < 1.0);
        assert!((volume(&planet) - 150.1).abs() < 0.5);
    }

    #[test]
    fn water_slowly_widens_its_bed_and_makes_land_damp() {
        let mut planet = Planet::new(4);
        let source = planet.tiles.at(Vec3::new(0.5, 0.2, 0.8).normalize());
        let before = planet.heights.clone();
        let mut rng = Rng::new(1);
        for turn in 0..100 {
            let climate = Climate {
                age: MILD.age + turn as f32 * MILLION_YEARS_PER_SECOND,
                ..MILD
            };
            planet.pour(source, 5.0, climate.age);
            planet.turn_water(&mut Rng::new(1), &climate);
        }
        let lost: f32 = before.iter().zip(&planet.heights).map(|(a, b)| a - b).sum();
        println!("{lost} levels worn away, {} damp", planet.damp_tiles.len());
        assert!(lost > 20.0 && planet.damp_tiles.len() > planet.count_water());
        let far = rng.hexagon(planet.tiles);
        assert_eq!(planet.damp[far], DRY);
    }

    #[test]
    fn volcanoes_rise_from_lowlands_and_build_mountains() {
        let mut planet = Planet::new(5);
        let before = planet.heights.clone();
        let mut rng = Rng::new(5);
        let guard = planet.tiles.at(Vec3::Z);
        planet.chill_around(Vec3::Z, 0.0, MILD.age);
        for _ in 0..300 {
            planet.turn(&mut rng, &MILD);
            assert_eq!(planet.magma[guard], 0.0);
            let mut hot = planet.hot.clone();
            hot.sort();
            hot.dedup();
            assert_eq!(hot.len(), planet.hot.len(), "each hot tile is listed once");
        }
        let rise = |t: usize| planet.heights[t] - before[t];
        let low = (0..TILE_COUNT).filter(|&t| before[t] <= EXTREME_LOW);
        let highest = low.map(rise).fold(0.0, f32::max);
        let hot = planet.hot.len();
        println!(
            "{} volcanoes, {hot} hot, up to {highest} up",
            planet.count_volcanoes()
        );
        assert!(highest > 6.0 && hot > 200);
        for &peak in &planet.peaks {
            let around = planet.tiles.neighbours[peak].iter();
            assert!(around.map(|&t| rise(t)).sum::<f32>() > 2.0, "peaks erupt");
        }
    }

    #[test]
    fn magma_sets_into_sharper_ridges_beside_water() {
        let ridge = |wet: bool| {
            let mut planet = Planet::new(5);
            planet.heights.fill(10.0);
            let vent = planet.tiles.at(Vec3::X);
            if wet {
                planet.damp.fill(1);
            }
            for _ in 0..12 {
                planet.add_magma(vent, VENT_FLOW);
                planet.turn_magma(&mut Rng::new(1), &MILD);
            }
            let near = planet.tiles.within(Vec3::X, 12.0 * TILE_WIDTH);
            let raised = near.iter().filter(|&&t| planet.heights[t] > 10.0).count();
            let stone = if wet { Stone::Obsidian } else { Stone::Pumice };
            assert!(planet.volcanic[vent] == stone);
            (planet.heights[vent], raised)
        };
        let ((dry, wide), (sharp, narrow)) = (ridge(false), ridge(true));
        println!("dry {dry} over {wide} hexagons, beside water {sharp} over {narrow}");
        assert!(sharp > dry * 1.1 && narrow < wide);
    }

    #[test]
    fn magma_wells_up_in_deep_gullies_and_fills_them() {
        let mut planet = Planet::new(5);
        planet.heights.fill(12.0);
        let gully = planet.tiles.within(Vec3::X, 0.2);
        for &tile in &gully {
            planet.heights[tile] -= GULLY;
            planet.carved[tile] = GULLY;
        }
        let mut rng = Rng::new(5);
        for _ in 0..80 {
            planet.turn_magma(&mut rng, &MILD);
        }
        let filled = gully
            .iter()
            .filter(|&&t| planet.heights[t] > 12.0 - GULLY + 0.5);
        let filled = filled.count();
        println!("{filled} of {} hexagons of gully have risen", gully.len());
        assert!(filled > 50);
        let highest = gully.iter().map(|&t| planet.heights[t]).fold(0.0, f32::max);
        assert!(highest < 12.0 + 4.0, "and no towers: {highest}");
    }

    #[test]
    fn water_turns_pumice_into_higher_obsidian_once() {
        let mut planet = Planet::new(6);
        planet.heights.fill(10.0);
        planet.volcanic.fill(Stone::Pumice);
        let spot = planet.tiles.at(Vec3::X);
        planet.heights[spot] = 7.0;
        planet.pour(spot, 2.0, MILD.age);
        let mut rng = Rng::new(6);
        planet.turn_water(&mut rng, &MILD);
        assert!(planet.volcanic[spot] == Stone::Obsidian);
        let risen = planet.heights[spot];
        assert!(risen > 7.0 + 0.5 * SWELLS, "risen to {risen}");
        planet.turn_water(&mut rng, &MILD);
        assert!(planet.heights[spot] <= risen);
    }

    #[test]
    fn asteroids_leave_craters_with_rims() {
        let mut planet = Planet::new(6);
        planet.heights.fill(10.0);
        let centre = planet.tiles.at(Vec3::X);
        planet.strike(centre, 8.0, 5.0, 0.0);
        assert_eq!(planet.heights[centre], 5.0);
        let highest = planet.heights.iter().copied().fold(0.0, f32::max);
        assert!((11.0..12.0).contains(&highest));
        let changed = planet.heights.iter().filter(|&&h| h < 9.9).count();
        assert!((150..260).contains(&changed), "{changed} hexagons dug out");
    }

    #[test]
    fn erosion_stops_at_the_floor_and_spares_the_peaks() {
        let mut planet = Planet::new(3);
        let open = planet.tiles.at(Vec3::X);
        let peak = planet.peaks[0];
        let summit = planet.heights[peak];
        for _ in 0..1000 {
            for tile in [open, peak] {
                let at = planet.tiles.centres[tile];
                planet.erode(at, 2.0 * TILE_WIDTH, 1.0, 10.0, 1.0);
            }
        }
        assert_eq!(planet.heights[open], FLOOR);
        assert_eq!(planet.heights[peak], summit);
    }
}

//! The whole boundary between Rust and the browser. Vectors cross as flat [x, y, z, ...] lists.
// shortcut: lists are copied, share memory instead if copying ever shows up in a profile

use crate::Game;
use crate::glacier::Glacier;
use crate::params::{glacier::TRAIL_SPACING, view::CLOSE};
use crate::tiles::{TILE_WIDTH, TILES_PER_SIDE, Tiles};
use glam::{Mat3, Vec3};
use std::collections::VecDeque;
use wasm_bindgen::prelude::*;

fn flat(vectors: impl IntoIterator<Item = Vec3>) -> Vec<f32> {
    vectors.into_iter().flat_map(|v| v.to_array()).collect()
}

fn vectors(flat: &[f32]) -> impl Iterator<Item = Vec3> {
    flat.as_chunks::<3>().0.iter().map(|v| Vec3::from_array(*v))
}

/// The text of params.csv, which the display takes its own numbers from.
#[wasm_bindgen]
pub fn params() -> String {
    include_str!("../../params.csv").to_string()
}

// ---- The hexagons every planet shares. Shaders use these to find the hexagon at any direction.

/// The centre of every hexagon.
#[wasm_bindgen]
pub fn tile_centres() -> Vec<f32> {
    flat(Tiles::shared().centres.iter().copied())
}

/// The hexagon at each point of the grid.
#[wasm_bindgen]
pub fn grid_tiles() -> Vec<f32> {
    // Exact as floats, which stay whole up to 16 million.
    Tiles::shared().tile_of.iter().map(|&t| t as f32).collect()
}

/// The centre of each pentagon that the grid's faces belong to, five to each.
#[wasm_bindgen]
pub fn grid_pentagons() -> Vec<f32> {
    let faces = Tiles::shared().grid.faces.iter();
    flat(faces.step_by(5).map(|face| face[0]))
}

/// For each face, the three columns of the matrix from a direction to its place on the face.
#[wasm_bindgen]
pub fn grid_weights() -> Vec<f32> {
    let faces = Tiles::shared().grid.to_weights.iter();
    flat(faces.flat_map(|m| [m.x_axis, m.y_axis, m.z_axis]))
}

/// How many steps each side of a face is divided into.
#[wasm_bindgen]
pub fn grid_steps() -> usize {
    TILES_PER_SIDE
}

/// See `WebGame::trail`. How far along is counted from where the glacier set out, so that it stays the
/// same for each point.
fn body(trail: &VecDeque<Vec3>, laid: u32, view: Vec3, most: usize) -> Vec<f32> {
    let step = |point: Vec3| {
        let away = point.distance(view) / (CLOSE * TILE_WIDTH);
        2 << (away.max(1.0).log2() as usize).min(6)
    };
    let along = |i: usize| (laid as usize - i) as f32 * TRAIL_SPACING * TILE_WIDTH;
    let last = trail.len().saturating_sub(1);
    let mut coarser = 1;
    loop {
        let mut points = Vec::new();
        for (i, &point) in trail.iter().enumerate() {
            if i == 0 || i == last || (laid as usize - i).is_multiple_of(step(point) * coarser) {
                points.extend([point.x, point.y, point.z, along(i)]);
            }
        }
        if points.len() <= 4 * most {
            return points;
        }
        coarser *= 2;
    }
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
}

/// Without this a panic only says "unreachable" in the browser.
#[wasm_bindgen(start)]
fn report_panics() {
    std::panic::set_hook(Box::new(|panic| error(&panic.to_string())));
}

#[wasm_bindgen(js_name = Game)]
pub struct WebGame(Game);

#[wasm_bindgen(js_class = Game)]
impl WebGame {
    #[wasm_bindgen(constructor)]
    pub fn new(seed: u32) -> Self {
        Self(Game::new(seed))
    }

    /// Everything about the game, for `restore`.
    pub fn snapshot(&self) -> Vec<u8> {
        self.0.snapshot()
    }

    /// Carries on from a snapshot. Nothing if it is damaged, or made by different rules.
    pub fn restore(snapshot: &[u8]) -> Option<WebGame> {
        Game::restore(snapshot).map(Self)
    }

    // ---- Commands. Replaying them at the same ticks gives exactly the same game.

    /// Leads the course on to a hexagon, or cuts it back to one on it or close beside it.
    pub fn select(&mut self, tile: usize) {
        self.0.select(tile);
    }

    pub fn tick(&mut self) {
        self.0.tick();
    }

    // ---- Hexagons, each known by its number

    /// Average distance between hexagon centres.
    #[wasm_bindgen(getter)]
    pub fn tile_width(&self) -> f32 {
        TILE_WIDTH
    }

    /// The hexagon the glacier is crossing.
    #[wasm_bindgen(getter)]
    pub fn tile(&self) -> usize {
        self.0.me().tile
    }

    /// [cover, altitude level] of each hexagon asked for. Covers are numbered as in `Cover`, and 128 is
    /// added to the level of life under snow.
    pub fn covers(&self, tiles: &[u32]) -> Vec<u8> {
        let (planet, climate) = (&self.0.planet, &self.0.climate);
        let cover = |&tile: &u32| {
            let tile = tile as usize;
            let own = planet.cover(climate, tile);
            // Life waits under the snow of a cold spell, but shows through it.
            let life = self.0.life.cover(tile);
            let frosted = life.is_some() && planet.is_cold(climate, tile);
            let level = (planet.heights[tile] as u8).min(127);
            [life.unwrap_or(own) as u8, level + 128 * frosted as u8]
        };
        tiles.iter().flat_map(cover).collect()
    }

    /// Height of the ground, or the water on it, at each hexagon asked for.
    pub fn surfaces(&self, tiles: &[u32]) -> Vec<f32> {
        let surface = |&t: &u32| self.0.planet.surface(t as usize);
        tiles.iter().map(surface).collect()
    }

    /// The same under each direction in a flat list.
    pub fn sample_surfaces(&self, dirs: &[f32]) -> Vec<f32> {
        let planet = &self.0.planet;
        vectors(dirs).map(|dir| planet.surface_at(dir)).collect()
    }

    /// The hexagons a tick may have changed: those around the heads in sight.
    pub fn changed(&self) -> Vec<u32> {
        let me = self.0.me();
        let near = |g: &&Glacier| !g.has_melted() && g.pos.distance(me.pos) < 60.0 * TILE_WIDTH;
        let around = |g: &Glacier| {
            let reach = g.size() + 2.0 * TILE_WIDTH;
            self.0.planet.tiles.within(g.shoulder(), reach)
        };
        let glaciers = self.0.glaciers.iter().filter(near);
        glaciers.flat_map(around).map(|t| t as u32).collect()
    }

    /// The hexagons that are impassable peaks.
    pub fn peaks(&self) -> Vec<usize> {
        let tiles = self.0.planet.tiles;
        (0..tiles.centres.len())
            .filter(|&t| tiles.is_peak(t))
            .collect()
    }

    /// The same for directions given relative to someone at `at` facing `ahead`: x to their right,
    /// y ahead and z up.
    pub fn tiles_around(&self, dirs: &[f32], at: &[f32], ahead: &[f32]) -> Vec<u32> {
        let (at, ahead) = (Vec3::from_slice(at), Vec3::from_slice(ahead));
        let turn = Mat3::from_cols(ahead.cross(at), ahead, at);
        let tile = |dir| self.0.planet.tiles.at(turn * dir) as u32;
        vectors(dirs).map(tile).collect()
    }

    /// The hexagon under each direction in a flat list of unit vectors.
    pub fn tiles_at(&self, dirs: &[f32]) -> Vec<usize> {
        vectors(dirs)
            .map(|dir| self.0.planet.tiles.at(dir))
            .collect()
    }

    /// Every hexagon the glacier is set to cross, starting with the next one.
    pub fn path(&self) -> Vec<usize> {
        let next = self.0.me().next_tile(self.0.planet.tiles);
        std::iter::once(next)
            .chain(self.0.me().course.iter().copied())
            .collect()
    }

    // ---- Cities and climate

    /// The buildings within `radius` of a direction as [stage, x, y, z, how close to the middle of their
    /// town from 0 to 1, ...]. Stages are as in `Life`, from 4 for a town.
    pub fn buildings(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let (around, tiles) = (Vec3::new(x, y, z), self.0.planet.tiles);
        let mut found = Vec::new();
        for town in &self.0.life.people.towns {
            let middle = tiles.centres[town.tile as usize];
            if middle.distance(around) > radius + town.reach() {
                continue;
            }
            for tile in tiles.within(middle, town.reach()) {
                let (at, stage) = (tiles.centres[tile], self.0.life.stage[tile]);
                if stage > crate::life::FARM {
                    let central = 1.0 - at.distance(middle) / (town.reach() + TILE_WIDTH);
                    found.extend([stage as f32, at.x, at.y, at.z, central]);
                }
            }
        }
        found
    }

    /// The herds of animals within `radius` of a direction, as [number, x, y, z, ...].
    pub fn herds(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let around = Vec3::new(x, y, z);
        let herds = self.0.life.people.herds.iter();
        let at = herds.map(|h| (h.id, self.0.planet.tiles.centres[h.tile as usize]));
        at.filter(|(_, at)| at.distance(around) < radius)
            .flat_map(|(id, at)| [id as f32, at.x, at.y, at.z])
            .collect()
    }

    /// The roads that come within `radius` of a direction, each as [number of hexagons, planet minutes
    /// since it was built, x, y, z of each hexagon ...].
    pub fn roads(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let (around, tiles) = (Vec3::new(x, y, z), self.0.planet.tiles);
        let mut found = Vec::new();
        for road in &self.0.life.people.roads {
            let at = || road.tiles.iter().map(|&t| tiles.centres[t as usize]);
            if at().any(|p| p.distance(around) < radius) {
                found.extend([road.tiles.len() as f32, self.0.minute() - road.since]);
                found.extend(flat(at()));
            }
        }
        found
    }

    /// The rocks that meteors left, as [x, y, z, radius of the crater, ...].
    pub fn meteorites(&self) -> Vec<f32> {
        let planet = &self.0.planet;
        let rock = |&(tile, radius): &(u32, f32)| {
            let at = planet.tiles.centres[tile as usize];
            [at.x, at.y, at.z, radius]
        };
        planet.meteorites.iter().flat_map(rock).collect()
    }

    /// Where a meteor struck in the last tick, as [x, y, z, hexagons to the rim], or nothing.
    pub fn impact(&self) -> Vec<f32> {
        let impact = self.0.impact.iter();
        impact
            .flat_map(|(at, radius)| [at.x, at.y, at.z, *radius])
            .collect()
    }

    /// [heat, how far the sun has swollen, minutes to the next turning point, heat there].
    pub fn climate(&self) -> Vec<f32> {
        let (wait, heat) = self.0.sun.forecast(self.0.minute());
        vec![self.0.climate.heat, self.0.climate.swelling, wait, heat]
    }

    /// The glacier has melted away, rather than gone with its planet.
    #[wasm_bindgen(getter)]
    pub fn is_lost(&self) -> bool {
        self.0.me().has_melted()
    }

    #[wasm_bindgen(getter)]
    pub fn is_over(&self) -> bool {
        self.0.is_over()
    }

    // ---- The glacier

    pub fn position(&self) -> Vec<f32> {
        self.0.me().pos.to_array().to_vec()
    }

    pub fn heading(&self) -> Vec<f32> {
        self.0.me().heading.to_array().to_vec()
    }

    /// Points along the body from the head back, as [x, y, z, how far along, ...], at most `most`.
    /// They stand close together near the point in view and further apart elsewhere.
    /// The player is glacier 0.
    pub fn trail(&self, glacier: usize, x: f32, y: f32, z: f32, most: usize) -> Vec<f32> {
        let glacier = &self.0.glaciers[glacier];
        body(&glacier.trail, glacier.laid, Vec3::new(x, y, z), most)
    }

    /// The other glaciers as [number, position, heading, widths, half the width as drawn, threat, ...].
    /// Threat is 1 for one that would absorb the player head to head, and -1 the other way round.
    pub fn rivals(&self) -> Vec<f32> {
        let me = self.0.me();
        let rivals = self.0.glaciers.iter().enumerate().skip(1);
        let rival = |(i, g): (usize, &Glacier)| {
            let threat = if g.mass > me.mass { 1.0 } else { -1.0 };
            let size = 0.5 * (g.widths() as f32 + g.growth()) * TILE_WIDTH;
            let ([x, y, z], [a, b, c]) = (g.pos.to_array(), g.heading.to_array());
            [i as f32, x, y, z, a, b, c, g.widths() as f32, size, threat]
        };
        let alive = rivals.filter(|(_, g)| !g.has_melted());
        alive.flat_map(rival).collect()
    }

    /// Where glaciers ran into each other in the last tick, as [x, y, z, 1 if one was absorbed, ...].
    pub fn meetings(&self) -> Vec<f32> {
        let meetings = self.0.meetings.iter();
        meetings
            .flat_map(|&(at, absorbed)| [at.x, at.y, at.z, absorbed as u8 as f32])
            .collect()
    }

    /// A rival has absorbed the player.
    #[wasm_bindgen(getter)]
    pub fn absorbed(&self) -> bool {
        self.0.absorbed
    }

    /// How many tails that were cut off still lie about.
    pub fn dead(&self) -> usize {
        self.0.dead.len()
    }

    /// The same as `trail` for one of those.
    pub fn dead_trail(&self, dead: usize, x: f32, y: f32, z: f32, most: usize) -> Vec<f32> {
        let dead = &self.0.dead[dead];
        body(&dead.trail, dead.laid, Vec3::new(x, y, z), most)
    }

    /// Half its width.
    pub fn dead_size(&self, dead: usize) -> f32 {
        self.0.dead[dead].size
    }

    /// Mass lost with a tail cut off in the last tick, or 0.
    #[wasm_bindgen(getter)]
    pub fn cut(&self) -> f32 {
        self.0.cut
    }

    /// How many hexagons wide the glacier is.
    #[wasm_bindgen(getter)]
    pub fn widths(&self) -> usize {
        self.0.me().widths()
    }

    /// How far it is toward the next width, from 0 to 1.
    #[wasm_bindgen(getter)]
    pub fn growth(&self) -> f32 {
        self.0.me().growth()
    }

    /// Size and strength in one.
    #[wasm_bindgen(getter)]
    pub fn mass(&self) -> f32 {
        self.0.me().mass
    }

    #[wasm_bindgen(getter)]
    pub fn size(&self) -> f32 {
        self.0.me().size()
    }

    #[wasm_bindgen(getter)]
    pub fn real_seconds_per_tick(&self) -> f32 {
        crate::REAL_SECONDS_PER_TICK / crate::params::game::PACE
    }
}

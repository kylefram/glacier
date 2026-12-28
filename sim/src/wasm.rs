//! The whole boundary between Rust and the browser. Vectors cross as flat [x, y, z, ...] lists.
// shortcut: lists are copied, share memory instead if copying ever shows up in a profile

use crate::glacier::Glacier;
use crate::params::{glacier::TRAIL_SPACING, view::CLOSE};
use crate::{
    Event, Game,
    glacier::Steer,
    life::Prize,
    planet::Cover,
    tiles::{TILE_WIDTH, TILES_PER_SIDE, Tiles},
};
use glam::{Mat3, Vec3};
use wasm_bindgen::prelude::*;

fn flat(vectors: impl IntoIterator<Item = Vec3>) -> Vec<f32> {
    vectors.into_iter().flat_map(|v| v.to_array()).collect()
}

fn vectors(flat: &[f32]) -> impl Iterator<Item = Vec3> {
    flat.as_chunks::<3>().0.iter().map(|v| Vec3::from_array(*v))
}

/// The mass that a kind of prize adds. `power` is 1 for life, and grows with the impact for rocks.
#[wasm_bindgen]
pub fn prize_mass(prize: usize, power: f32) -> f32 {
    Prize::ALL[prize].effect(power).mass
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
fn body(glacier: &Glacier, view: Vec3, most: usize) -> Vec<f32> {
    let step = |point: Vec3| {
        let away = point.distance(view) / (CLOSE * TILE_WIDTH);
        2 << (away.max(1.0).log2() as usize).min(6)
    };
    let along = |i: usize| (glacier.laid as usize - i) as f32 * TRAIL_SPACING * TILE_WIDTH;
    let last = glacier.trail.len().saturating_sub(1);
    let mut coarser = 1;
    loop {
        let mut points = Vec::new();
        for (i, &point) in glacier.trail.iter().enumerate() {
            if i == 0
                || i == last
                || (glacier.laid as usize - i).is_multiple_of(step(point) * coarser)
            {
                points.extend([point.x, point.y, point.z, along(i)]);
            }
        }
        if points.len() <= 4 * most {
            return points;
        }
        coarser *= 2;
    }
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

    /// 1 left, 0 straight, -1 right.
    pub fn steer(&mut self, steer: i32) {
        self.0.steer(match steer.signum() {
            1 => Steer::Left,
            -1 => Steer::Right,
            _ => Steer::Straight,
        });
    }

    /// Leads the course on to a hexagon, or cuts it back to one on it or close beside it.
    pub fn select(&mut self, tile: usize) {
        self.0.select(tile);
    }

    pub fn clear_course(&mut self) {
        self.0.travellers[0].course.clear();
    }

    /// Returns everything won as [prize, power, ...].
    pub fn tick(&mut self) -> Vec<f32> {
        let won = self.0.tick().into_iter();
        won.flat_map(|(prize, power)| [prize as u8 as f32, power])
            .collect()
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
        self.0.me().glacier.tile
    }

    /// [cover, altitude level] of each hexagon asked for. Covers are numbered as in `Cover`, then
    /// come forest, farm, town, district and highway.
    pub fn covers(&self, tiles: &[u32]) -> Vec<u8> {
        let planet = &self.0.planet;
        let cover = |&tile: &u32| {
            let tile = tile as usize;
            let cover = match self.0.life.cover(tile) {
                Some(life) => Cover::Pumice as u8 + 1 + life,
                None => planet.cover(&self.0.climate, tile) as u8,
            };
            [cover, planet.level(tile) as u8]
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

    /// The hexagons a tick may have changed: those around the head.
    pub fn changed(&self) -> Vec<u32> {
        let glacier = &self.0.me().glacier;
        let reach = glacier.size() + 2.0 * TILE_WIDTH;
        let near = self.0.planet.tiles.within(glacier.shoulder(), reach);
        near.into_iter().map(|t| t as u32).collect()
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
        let next = self.0.me().glacier.next_tile(self.0.planet.tiles);
        std::iter::once(next)
            .chain(self.0.me().course.iter().copied())
            .collect()
    }

    // ---- Rocks, life and climate

    /// Rocks and patches of life within `radius` of a direction, or sensed by the glacier, as
    /// [prize, size, signal, x, y, z, ...]. A patch's size is how many hexagons are left of it, and a
    /// rock's is its power. The glacier senses those with signal above 0.
    pub fn prizes(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let around = Vec3::new(x, y, z);
        let all = self
            .0
            .life
            .sightings(&self.0.planet, self.0.me().glacier.pos);
        all.filter(|s| s.signal > 0.0 || s.at.distance(around) < radius)
            .flat_map(|s| {
                let Vec3 { x, y, z } = s.at;
                [s.prize as u8 as f32, s.size, s.signal.max(0.0), x, y, z]
            })
            .collect()
    }

    /// Where an asteroid struck in the last tick, as [x, y, z, hexagons to the rim], or nothing.
    pub fn impact(&self) -> Vec<f32> {
        let impact = self.0.impact.iter();
        impact
            .flat_map(|(at, radius)| [at.x, at.y, at.z, *radius])
            .collect()
    }

    /// A name for how hot the planet is.
    #[wasm_bindgen(getter)]
    pub fn state(&self) -> String {
        self.0.climate.state().to_string()
    }

    /// [heat, sun expansion], each 0 to 1.
    pub fn climate(&self) -> Vec<f32> {
        let c = &self.0.climate;
        vec![c.heat, c.sun_expansion]
    }

    /// Magma has melted the last of the glacier, or a rival has absorbed it.
    #[wasm_bindgen(getter)]
    pub fn is_lost(&self) -> bool {
        !self.0.me().alive
    }

    /// The number of the rival that absorbed the player, or 0.
    #[wasm_bindgen(getter)]
    pub fn absorbed_by(&self) -> usize {
        self.0.absorbed_by
    }

    // ---- The rivals, numbered from 1

    /// Those still there, as [number, x, y, z, heading x, y, z, size, length, widths, mass, ...].
    pub fn rivals(&self) -> Vec<f32> {
        let rivals = self.0.present().filter(|(i, _)| *i > 0);
        rivals
            .flat_map(|(i, t)| {
                let g = &t.glacier;
                let (p, h) = (g.pos, g.heading);
                let widths = g.widths() as f32;
                [
                    i as f32,
                    p.x,
                    p.y,
                    p.z,
                    h.x,
                    h.y,
                    h.z,
                    g.size(),
                    g.length(),
                    widths,
                    g.mass,
                ]
            })
            .collect()
    }

    pub fn rival_trail(&self, rival: usize, x: f32, y: f32, z: f32, most: usize) -> Vec<f32> {
        body(&self.0.travellers[rival].glacier, Vec3::new(x, y, z), most)
    }

    /// What happened between glaciers in the last tick, as [what, first, second, mass, ...]. 0: the
    /// first absorbed the second. 1: it cut this much off the second's tail. 2: it melted. The
    /// player is number 0.
    pub fn events(&self) -> Vec<f32> {
        let events = self.0.events.iter().map(|event| match *event {
            Event::Absorbed(a, b) => [0.0, a as f32, b as f32, 0.0],
            Event::TookTail(a, b, mass) => [1.0, a as f32, b as f32, mass],
            Event::Melted(a) => [2.0, a as f32, 0.0, 0.0],
        });
        events.flatten().collect()
    }

    /// The glacier is gone, by magma or with its planet.
    #[wasm_bindgen(getter)]
    pub fn is_over(&self) -> bool {
        self.0.is_over()
    }

    /// Both ends of every stretch of wall around castles' farmland within `radius` of a direction.
    pub fn walls(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let walls = self
            .0
            .life
            .walls(&self.0.planet, Vec3::new(x, y, z), radius);
        flat(walls)
    }

    // ---- The glacier

    pub fn position(&self) -> Vec<f32> {
        self.0.me().glacier.pos.to_array().to_vec()
    }

    pub fn heading(&self) -> Vec<f32> {
        self.0.me().glacier.heading.to_array().to_vec()
    }

    /// Points along the body from the head back, as [x, y, z, how far along, ...], at most `most`.
    /// They stand close together near the point in view and further apart elsewhere.
    pub fn trail(&self, x: f32, y: f32, z: f32, most: usize) -> Vec<f32> {
        body(&self.0.me().glacier, Vec3::new(x, y, z), most)
    }

    /// How many hexagons wide the glacier is.
    #[wasm_bindgen(getter)]
    pub fn widths(&self) -> usize {
        self.0.me().glacier.widths()
    }

    /// How far it is toward the next width, from 0 to 1.
    #[wasm_bindgen(getter)]
    pub fn growth(&self) -> f32 {
        self.0.me().glacier.growth()
    }

    /// Size and strength in one.
    #[wasm_bindgen(getter)]
    pub fn mass(&self) -> f32 {
        self.0.me().glacier.mass
    }

    #[wasm_bindgen(getter)]
    pub fn size(&self) -> f32 {
        self.0.me().glacier.size()
    }

    #[wasm_bindgen(getter)]
    pub fn top_speed(&self) -> f32 {
        self.0.me().glacier.top_speed * crate::DT
    }

    #[wasm_bindgen(getter)]
    pub fn length(&self) -> f32 {
        self.0.me().glacier.length()
    }

    #[wasm_bindgen(getter)]
    pub fn real_seconds_per_tick(&self) -> f32 {
        crate::REAL_SECONDS_PER_TICK
    }
}

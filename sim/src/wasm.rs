//! The whole boundary between Rust and the browser. Vectors cross as flat [x, y, z, ...] lists.
// shortcut: lists are copied, share memory instead if copying ever shows up in a profile

use crate::{
    Game,
    glacier::Steer,
    pickup::{Pickup, PickupKind},
};
use glam::Vec3;
use wasm_bindgen::prelude::*;

fn flat(vectors: impl IntoIterator<Item = Vec3>) -> Vec<f32> {
    vectors.into_iter().flat_map(|v| v.to_array()).collect()
}

/// [speed multiplier, change to hexagons between turns] for each pickup kind.
#[wasm_bindgen]
pub fn pickup_effects() -> Vec<f32> {
    PickupKind::ALL
        .iter()
        .flat_map(|k| [k.effect().speed, k.effect().turn_wait])
        .collect()
}

#[wasm_bindgen(js_name = Game)]
pub struct WebGame(Game);

#[wasm_bindgen(js_class = Game)]
impl WebGame {
    #[wasm_bindgen(constructor)]
    pub fn new(seed: u32) -> Self {
        Self(Game::new(seed))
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

    /// Adds the straight line to a hexagon to the course, or cuts the course back to it.
    pub fn select(&mut self, tile: usize) {
        self.0.select(tile);
    }

    pub fn clear_course(&mut self) {
        self.0.course.clear();
    }

    /// Returns the absorbed drop, if any, as [kind, size].
    pub fn tick(&mut self) -> Option<Vec<u32>> {
        self.0.tick().map(|p| vec![p.kind as u32, p.size])
    }

    // ---- Hexagons, each known by its number

    /// Average distance between hexagon centres.
    #[wasm_bindgen(getter)]
    pub fn tile_width(&self) -> f32 {
        crate::tiles::TILE_WIDTH
    }

    /// The hexagon the glacier is crossing.
    #[wasm_bindgen(getter)]
    pub fn tile(&self) -> usize {
        self.0.glacier.tile
    }

    /// The centre and six corners of every hexagon. A peak's sixth corner repeats its first.
    pub fn tile_shapes(&self) -> Vec<f32> {
        let tiles = &self.0.planet.tiles;
        flat((0..tiles.centres.len()).flat_map(|t| {
            let corners: Vec<Vec3> = tiles.corners(t).collect();
            std::iter::once(tiles.centres[t]).chain((0..6).map(move |k| corners[k % corners.len()]))
        }))
    }

    /// Ground height at the centre of every hexagon.
    pub fn tile_heights(&self) -> Vec<f32> {
        let planet = &self.0.planet;
        let tiles = 0..planet.tiles.centres.len();
        tiles.map(|t| planet.tile_height(t)).collect()
    }

    /// 1 for every hexagon running with magma, else 0.
    pub fn magma(&self) -> Vec<u8> {
        let tiles = 0..self.0.planet.tiles.centres.len();
        tiles.map(|t| self.0.is_magma(t) as u8).collect()
    }

    /// Ground height under each direction in a flat list.
    pub fn sample_heights(&self, dirs: &[f32]) -> Vec<f32> {
        let dirs = dirs.as_chunks::<3>().0.iter();
        dirs.map(|d| self.0.planet.height_at(Vec3::from_array(*d)))
            .collect()
    }

    /// Which way the ground faces under each direction, with heights multiplied by `relief`.
    pub fn sample_normals(&self, dirs: &[f32], relief: f32) -> Vec<f32> {
        let planet = &self.0.planet;
        let dirs = dirs.as_chunks::<3>().0.iter();
        flat(dirs.map(|d| planet.normal_at(Vec3::from_array(*d), relief)))
    }

    /// The hexagons that are impassable peaks.
    pub fn peaks(&self) -> Vec<usize> {
        let tiles = &self.0.planet.tiles;
        (0..tiles.centres.len())
            .filter(|&t| tiles.is_peak(t))
            .collect()
    }

    /// The hexagon under each direction in a flat list of unit vectors.
    pub fn tiles_at(&self, dirs: &[f32]) -> Vec<usize> {
        let dirs = dirs.as_chunks::<3>().0.iter();
        dirs.map(|d| self.0.planet.tiles.at(Vec3::from_array(*d)))
            .collect()
    }

    /// Every hexagon the glacier is set to cross, starting with the next one.
    pub fn path(&self) -> Vec<usize> {
        let next = self.0.glacier.next_tile(&self.0.planet.tiles);
        std::iter::once(next)
            .chain(self.0.course.iter().copied())
            .collect()
    }

    /// The straight lines that could be added to the path: [length, hexagons..., length, ...].
    pub fn rays(&self) -> Vec<usize> {
        let rays = self.0.glacier.rays(&self.0.planet.tiles, &self.0.course);
        rays.into_iter()
            .flat_map(|ray| std::iter::once(ray.len()).chain(ray))
            .collect()
    }

    // ---- Drops and climate

    /// Every drop as [kind, size, signal, x, y, z, ...]. The glacier senses those with signal > 0.
    pub fn pickups(&self) -> Vec<f32> {
        let here = self.0.glacier.pos;
        let one = |p: &Pickup| {
            [
                p.kind as u32 as f32,
                p.size as f32,
                p.signal(here),
                p.pos.x,
                p.pos.y,
                p.pos.z,
            ]
        };
        self.0.pickups.iter().flat_map(one).collect()
    }

    /// Age of the galaxy in millions of years.
    #[wasm_bindgen(getter)]
    pub fn age(&self) -> f32 {
        self.0.age()
    }

    #[wasm_bindgen(getter)]
    pub fn era(&self) -> String {
        self.0.history.era(&self.0.sun, self.0.age()).to_string()
    }

    /// [heat, water, life, volcanism, sun expansion], each 0 to 1.
    pub fn climate(&self) -> Vec<f32> {
        let c = &self.0.climate;
        vec![c.heat, c.water, c.life, c.volcanism, c.sun_expansion]
    }

    /// Magma has melted the last of the glacier.
    #[wasm_bindgen(getter)]
    pub fn melted(&self) -> bool {
        self.0.melted
    }

    /// The glacier is gone, by magma or with its planet.
    #[wasm_bindgen(getter)]
    pub fn is_over(&self) -> bool {
        self.0.is_over()
    }

    // ---- The glacier

    pub fn position(&self) -> Vec<f32> {
        self.0.glacier.pos.to_array().to_vec()
    }

    pub fn heading(&self) -> Vec<f32> {
        self.0.glacier.heading.to_array().to_vec()
    }

    /// Points along the body behind the head, newest first.
    pub fn trail(&self) -> Vec<f32> {
        flat(self.0.glacier.trail.iter().copied())
    }

    /// How many hexagons wide the glacier is; 0 for a river.
    #[wasm_bindgen(getter)]
    pub fn widths(&self) -> usize {
        self.0.glacier.widths()
    }

    #[wasm_bindgen(getter)]
    pub fn size(&self) -> f32 {
        self.0.glacier.size()
    }

    /// Speeds are in planet radii per tick.
    #[wasm_bindgen(getter)]
    pub fn speed(&self) -> f32 {
        self.0.glacier.speed * crate::DT
    }

    #[wasm_bindgen(getter)]
    pub fn top_speed(&self) -> f32 {
        self.0.glacier.top_speed * crate::DT
    }

    /// Hexagons between turns, before rounding.
    #[wasm_bindgen(getter)]
    pub fn turn_wait(&self) -> f32 {
        self.0.glacier.turn_wait
    }

    #[wasm_bindgen(getter)]
    pub fn turn_gap(&self) -> u32 {
        self.0.glacier.turn_gap()
    }

    #[wasm_bindgen(getter)]
    pub fn length(&self) -> f32 {
        self.0.glacier.length()
    }

    /// Whether the ice age has frozen the river into a glacier.
    #[wasm_bindgen(getter)]
    pub fn is_glacier(&self) -> bool {
        self.0.is_glacier()
    }

    /// How much of the river age has passed, 0 to 1.
    #[wasm_bindgen(getter)]
    pub fn river_age(&self) -> f32 {
        self.0.river_age()
    }

    /// Changes when the river becomes a glacier.
    #[wasm_bindgen(getter)]
    pub fn real_seconds_per_tick(&self) -> f32 {
        self.0.real_seconds_per_tick()
    }
}

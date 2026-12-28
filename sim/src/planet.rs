//! The planet's ground: a unit sphere with a height at every point.

use crate::Rng;
use crate::tiles::{Grid, TILE_WIDTH, TILES_PER_SIDE, Tiles};
use glam::Vec3;
use noise::{Fbm, MultiFractal, NoiseFn, Perlin, RidgedMulti};

/// Ground points along each side of a base triangle.
const DETAIL: usize = TILES_PER_SIDE * 3;
/// Erosion cannot dig below this height.
const FLOOR: f32 = -0.12;
const EROSION: f32 = 0.3;
/// Mass beyond this digs no deeper, or grown glaciers would cut through to the floor everywhere.
const HEAVIEST: f32 = 3.0;
const PEAK_HEIGHT: f32 = 0.16;

pub struct Planet {
    pub grid: Grid,
    pub tiles: Tiles,
    /// Height above the unit sphere, one per grid point.
    pub heights: Vec<f32>,
    /// Points on the 12 peaks, which never erode.
    rock: Vec<bool>,
    /// The grid point at the centre of each tile.
    centre_points: Vec<usize>,
}

impl Planet {
    pub fn new(seed: u32) -> Self {
        let grid = Grid::new(DETAIL);
        let tiles = Tiles::new();
        let hills = Fbm::<Perlin>::new(seed).set_octaves(5);
        let ridges = RidgedMulti::<Perlin>::new(seed).set_octaves(5);
        // Each planet falls somewhere between smooth hills and sharp ridges.
        let ruggedness = Rng::new(seed).unit() as f64;
        let height = |d: &Vec3| {
            let at = |scale: f32| (*d * scale).as_dvec3().to_array();
            let smooth = 0.08 * hills.get(at(1.8));
            let sharp = 0.05 * ridges.get(at(1.6));
            (smooth + (sharp - smooth) * ruggedness) as f32
        };
        let mut heights: Vec<f32> = grid.dirs.iter().map(height).collect();
        // A peak fills its pentagon, whose edges are half a tile from its centre.
        let foot = TILE_WIDTH * 0.46;
        let mut rock = vec![false; heights.len()];
        for (i, (dir, centre)) in grid.dirs.iter().zip(grid.pentagon_centres()).enumerate() {
            let distance = dir.angle_between(centre);
            heights[i] += PEAK_HEIGHT * (1.0 - distance / foot).max(0.0);
            rock[i] = distance < foot * 1.2;
        }
        let centre_point = |&centre: &Vec3| {
            let around = grid.around(centre);
            let nearest = around.iter().max_by(|a, b| a.1.total_cmp(&b.1));
            nearest.expect("three points").0
        };
        Self {
            centre_points: tiles.centres.iter().map(centre_point).collect(),
            grid,
            tiles,
            heights,
            rock,
        }
    }

    /// Height under any unit direction, blended from the three surrounding grid points.
    pub fn height_at(&self, dir: Vec3) -> f32 {
        self.grid
            .around(dir)
            .iter()
            .map(|&(i, share)| self.heights[i] * share)
            .sum()
    }

    /// Ground height at the centre of a tile.
    pub fn tile_height(&self, tile: usize) -> f32 {
        self.heights[self.centre_points[tile]]
    }

    /// Which way the ground faces, with heights multiplied by `relief`.
    pub fn normal_at(&self, dir: Vec3, relief: f32) -> Vec3 {
        const STEP: f32 = 0.2 * TILE_WIDTH;
        let (u, v) = dir.any_orthonormal_pair();
        let slope = |axis: Vec3| {
            let height = |step: f32| self.height_at((dir + axis * step).normalize());
            relief * (height(STEP) - height(-STEP)) / (2.0 * STEP)
        };
        (dir - u * slope(u) - v * slope(v)).normalize()
    }

    /// Wears down the ground within `radius` of `pos`.
    pub fn erode(&mut self, pos: Vec3, radius: f32, speed: f32, mass: f32, softness: f32, dt: f32) {
        // A glacier spends 2 * radius / speed over each spot. Multiplying by speed squared over
        // radius makes faster ones leave deeper grooves, and wide ones no deeper than narrow ones.
        let depth = EROSION * speed * speed / radius * mass.min(HEAVIEST) * softness * dt;
        let edge = 1.0 - radius.cos();
        for i in self.grid.near(pos, radius) {
            let dir = self.grid.dirs[i];
            let falloff = 1.0 - (1.0 - dir.dot(pos)) / edge;
            if falloff > 0.0 && self.heights[i] > FLOOR && !self.rock[i] {
                self.heights[i] = (self.heights[i] - depth * falloff).max(FLOOR);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiles::bits;
    use std::collections::HashMap;

    /// Every copy of a shared edge point must have the same height, or cracks appear.
    fn assert_no_cracks(planet: &Planet) {
        let mut seen: HashMap<[u32; 3], f32> = HashMap::new();
        for (dir, &height) in planet.grid.dirs.iter().zip(&planet.heights) {
            assert_eq!(
                *seen.entry(bits(*dir)).or_insert(height),
                height,
                "crack at {dir}"
            );
        }
        assert_eq!(
            seen.len(),
            30 * DETAIL * DETAIL + 2,
            "edge points are not shared exactly"
        );
    }

    #[test]
    fn faces_join_without_cracks_before_and_after_erosion() {
        for seed in 0..8 {
            let mut planet = Planet::new(seed);
            assert_no_cracks(&planet);
            for pos in [Vec3::ONE, Vec3::new(1.0, 1.0, 0.1), Vec3::X] {
                planet.erode(pos.normalize(), 0.05, 0.1, 2.0, 1.0, 1.0);
            }
            assert_no_cracks(&planet);
        }
    }

    #[test]
    fn height_lookup_matches_the_grid() {
        let planet = Planet::new(3);
        for (dir, height) in planet.grid.dirs.iter().zip(&planet.heights) {
            assert!((planet.height_at(*dir) - height).abs() < 2e-3);
        }
    }

    #[test]
    fn terrain_is_varied_but_keeps_its_scale() {
        for seed in 0..8 {
            let planet = Planet::new(seed);
            let open = || {
                planet
                    .heights
                    .iter()
                    .zip(&planet.rock)
                    .filter(|(_, rock)| !**rock)
            };
            let low = open().map(|(h, _)| *h).fold(f32::MAX, f32::min);
            let high = open().map(|(h, _)| *h).fold(f32::MIN, f32::max);
            println!("seed {seed}: {low:.3}..{high:.3}");
            assert!(high - low > 0.03 && low > FLOOR && high < 0.12);
        }
    }

    #[test]
    fn triangles_face_outward() {
        let grid = Grid::new(DETAIL);
        for t in grid.triangles() {
            let [a, b, c] = t.map(|i| grid.dirs[i]);
            assert!((b - a).cross(c - a).dot(a) > 0.0);
        }
    }

    #[test]
    fn erosion_stops_at_the_floor_and_spares_the_peaks() {
        let mut planet = Planet::new(3);
        let open = planet.tiles.centres[planet.tiles.at(Vec3::X)];
        let peak = (0..planet.tiles.centres.len())
            .find(|&t| planet.tiles.is_peak(t))
            .unwrap();
        let peak = planet.tiles.centres[peak];
        let summit = planet.height_at(peak);
        assert!(summit > PEAK_HEIGHT - 0.06, "peaks tower over the ground");
        for _ in 0..100 {
            planet.erode(open, 0.05, 1.0, 10.0, 1.0, 1.0);
            planet.erode(peak, 0.05, 1.0, 10.0, 1.0, 1.0);
        }
        assert!((planet.height_at(open) - FLOOR).abs() < 1e-5);
        assert_eq!(planet.height_at(peak), summit);
    }
}

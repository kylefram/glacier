//! The planet's shape. A pentakis dodecahedron (a dodecahedron with each pentagon split into
//! five triangles) is divided further and pushed out onto the unit sphere. `Grid` is the mesh
//! of points that makes; `Tiles` is a coarse one read as hexagons, one around each point.

use crate::Rng;
use crate::glacier::Steer;
pub use crate::params::tiles::*;
use glam::{Mat3, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hasher;
use std::sync::OnceLock;

pub const TILE_COUNT: usize = 30 * TILES_PER_SIDE.pow(2) + 2;
/// Average distance between hexagon centres, times TILES_PER_SIDE. Follows from geometry.
const SPACING: f32 = 0.6955;
/// Average distance between neighbouring centres, in planet radii. Sizes, speeds and distances
/// in the rules are multiples of this, so planets can have more hexagons without retuning.
pub const TILE_WIDTH: f32 = SPACING / TILES_PER_SIDE as f32;

/// No neighbour.
const NONE: u32 = u32::MAX;
/// In place of a neighbour: the tile itself.
pub const SELF: u8 = 6;

pub const STEERS: [Steer; 3] = [Steer::Left, Steer::Straight, Steer::Right];

/// The 60 base triangles, counter-clockwise from outside, each starting at a pentagon's centre.
fn base_triangles() -> Vec<[Vec3; 3]> {
    let phi = (1.0 + 5.0_f32.sqrt()) / 2.0;
    let (mut centres, mut corners) = (Vec::new(), Vec::new());
    for a in [-1.0, 1.0] {
        for b in [-1.0, 1.0] {
            let (x, y) = (a, b * phi);
            centres.extend([
                Vec3::new(0.0, y, x),
                Vec3::new(y, x, 0.0),
                Vec3::new(x, 0.0, y),
            ]);
            let (x, y) = (a / phi, b * phi);
            corners.extend([
                Vec3::new(0.0, x, y),
                Vec3::new(x, y, 0.0),
                Vec3::new(y, 0.0, x),
            ]);
            corners.extend([Vec3::new(a, b, 1.0), Vec3::new(a, b, -1.0)]);
        }
    }
    let centres: Vec<Vec3> = centres.into_iter().map(Vec3::normalize).collect();
    let corners: Vec<Vec3> = corners.into_iter().map(Vec3::normalize).collect();

    let mut triangles = Vec::new();
    for &centre in &centres {
        let around: Vec<Vec3> = corners
            .iter()
            .copied()
            .filter(|c| c.dot(centre) > 0.7)
            .collect();
        for &p in &around {
            for &q in &around {
                // Neighbouring corners of one pentagon are 41.8 degrees apart.
                if p.dot(q) > 0.7 && p.cross(q).dot(centre) > 0.1 {
                    triangles.push([centre, p, q]);
                }
            }
        }
    }
    triangles
}

/// Points spread evenly over the sphere, joined into triangles.
pub struct Grid {
    n: usize,
    /// Five for each pentagon in turn, each starting with the pentagon's centre.
    pub faces: Vec<[Vec3; 3]>,
    /// Turns a direction into its weights on a face's three corners.
    pub to_weights: Vec<Mat3>,
    /// Unit direction of every point. Points on the edge of a face appear once per face.
    pub dirs: Vec<Vec3>,
}

impl Grid {
    /// `n` is how many steps each side of a base triangle is divided into.
    pub fn new(n: usize) -> Self {
        let faces = base_triangles();
        let mut dirs = Vec::with_capacity(faces.len() * (n + 1) * (n + 2) / 2);
        for [a, b, c] in &faces {
            for i in 0..=n {
                for j in 0..=n - i {
                    let k = n - i - j;
                    // Exactly equal on both sides of a shared edge: one term is zero there, and
                    // adding the other two gives the same result in either order.
                    dirs.push((*a * i as f32 + *b * j as f32 + *c * k as f32).normalize());
                }
            }
        }
        let to_weights = faces
            .iter()
            .map(|[a, b, c]| Mat3::from_cols(*a, *b, *c).inverse())
            .collect();
        Self {
            n,
            faces,
            to_weights,
            dirs,
        }
    }

    fn index(&self, face: usize, i: usize, j: usize) -> usize {
        let per_face = (self.n + 1) * (self.n + 2) / 2;
        face * per_face + i * (2 * self.n + 3 - i) / 2 + j
    }

    /// Corners as indices into `dirs`, counter-clockwise seen from outside.
    pub fn triangles(&self) -> Vec<[usize; 3]> {
        let mut out = Vec::with_capacity(self.faces.len() * self.n * self.n);
        for face in 0..self.faces.len() {
            for i in 0..self.n {
                for j in 0..self.n - i {
                    let at = |i, j| self.index(face, i, j);
                    out.push([at(i, j), at(i + 1, j), at(i, j + 1)]);
                    if i + j + 1 < self.n {
                        out.push([at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                    }
                }
            }
        }
        out
    }

    /// The three points around any direction, each with its share. The shares add up to 1.
    pub fn around(&self, dir: Vec3) -> [(usize, f32); 3] {
        // The face containing `dir` is the one where no weight is negative.
        let (face, weights) = (0..self.faces.len())
            .filter(|&f| self.faces[f][0].dot(dir) > 0.7)
            .map(|f| (f, self.to_weights[f] * dir))
            .max_by(|(_, a), (_, b)| a.min_element().total_cmp(&b.min_element()))
            .expect("every direction is near a pentagon's centre");
        let scaled =
            weights.max(Vec3::ZERO) / weights.max(Vec3::ZERO).element_sum() * self.n as f32;
        let i = (scaled.x as usize).min(self.n - 1);
        let j = (scaled.y as usize).min(self.n - 1 - i);
        let (s, t) = (scaled.x - i as f32, scaled.y - j as f32);
        let at = |i, j| self.index(face, i, j);
        if s + t <= 1.0 {
            [
                (at(i, j), 1.0 - s - t),
                (at(i + 1, j), s),
                (at(i, j + 1), t),
            ]
        } else if i + j + 1 < self.n {
            [
                (at(i + 1, j + 1), s + t - 1.0),
                (at(i + 1, j), 1.0 - t),
                (at(i, j + 1), 1.0 - s),
            ]
        } else {
            // Rounding pushed us just over the face's outer edge.
            let s = s / (s + t);
            [(at(i, j), 0.0), (at(i + 1, j), s), (at(i, j + 1), 1.0 - s)]
        }
    }
}

/// Hashes tile numbers. The standard hasher guards against attackers, at several times the cost.
#[derive(Default)]
pub struct TileHasher(u64);

impl Hasher for TileHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only for usize")
    }
    fn write_usize(&mut self, tile: usize) {
        self.0 = (tile as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// The hexagons glaciers travel across, and 12 pentagons, which are impassable peaks.
pub struct Tiles {
    pub grid: Grid,
    /// The tile at each point of `grid`.
    pub tile_of: Vec<u32>,
    pub centres: Vec<Vec3>,
    /// See `ring`. Pentagons have only 5, and NONE after them.
    neighbours: Vec<[u32; 6]>,
}

impl Tiles {
    /// All planets have the same tiles, so they are only worked out once.
    pub fn shared() -> &'static Self {
        static TILES: OnceLock<Tiles> = OnceLock::new();
        TILES.get_or_init(Self::new)
    }

    fn new() -> Self {
        let grid = Grid::new(TILES_PER_SIDE);
        let mut centres = Vec::new();
        let mut known = HashMap::new();
        let tile_of: Vec<u32> = grid
            .dirs
            .iter()
            .map(|dir| {
                *known.entry(bits(*dir)).or_insert_with(|| {
                    centres.push(*dir);
                    centres.len() as u32 - 1
                })
            })
            .collect();

        // In a counter-clockwise triangle, going round any corner the other two follow in order.
        let mut follows = vec![Vec::with_capacity(6); centres.len()];
        for [a, b, c] in grid.triangles() {
            let [a, b, c] = [a, b, c].map(|i| tile_of[i]);
            follows[a as usize].push((b, c));
            follows[b as usize].push((c, a));
            follows[c as usize].push((a, b));
        }
        let ring = |pairs: Vec<(u32, u32)>| {
            let mut ring = [NONE; 6];
            ring[0] = pairs[0].0;
            for i in 1..pairs.len() {
                let next = pairs.iter().find(|p| p.0 == ring[i - 1]);
                ring[i] = next.expect("a closed ring").1;
            }
            ring
        };
        Self {
            neighbours: follows.into_iter().map(ring).collect(),
            centres,
            grid,
            tile_of,
        }
    }

    /// The three tiles around any direction, each with its share. The shares add up to 1.
    pub fn around(&self, dir: Vec3) -> [(usize, f32); 3] {
        let points = self.grid.around(dir);
        points.map(|(point, share)| (self.tile_of[point] as usize, share))
    }

    /// The tile that covers this direction.
    pub fn at(&self, dir: Vec3) -> usize {
        let around = self.around(dir);
        let nearest = around.iter().max_by(|a, b| a.1.total_cmp(&b.1));
        nearest.expect("three tiles").0
    }

    /// The tile that covers this direction, and every tile centred within `radius` of it.
    pub fn within(&self, dir: Vec3, radius: f32) -> Vec<usize> {
        thread_local! {
            /// The search that last came to each tile, and how many there were. Much quicker than a set.
            static KNOWN: RefCell<(Vec<u32>, u32)> = RefCell::new((vec![0; TILE_COUNT], 0));
        }
        KNOWN.with_borrow_mut(|(known, search)| {
            *search = search.wrapping_add(1);
            let mut found = vec![self.at(dir)];
            known[found[0]] = *search;
            let (mut next, near) = (0, radius * radius);
            while next < found.len() {
                for tile in self.ring(found[next]) {
                    if known[tile] != *search && self.centres[tile].distance_squared(dir) < near {
                        known[tile] = *search;
                        found.push(tile);
                    }
                }
                next += 1;
            }
            found
        })
    }

    /// The neighbours of a tile, counter-clockwise seen from outside.
    pub fn ring(&self, tile: usize) -> impl ExactSizeIterator<Item = usize> + Clone + use<> {
        let count = if self.is_peak(tile) { 5 } else { 6 };
        self.neighbours[tile]
            .into_iter()
            .take(count)
            .map(|t| t as usize)
    }

    /// One of its neighbours, by luck.
    pub fn any_beside(&self, rng: &mut Rng, tile: usize) -> usize {
        let count = self.ring(tile).len();
        self.neighbours[tile][(rng.unit() * count as f32) as usize] as usize
    }

    /// The neighbour at a place in the ring, or the tile itself at SELF.
    pub fn way(&self, tile: usize, place: u8) -> usize {
        if place == SELF {
            tile
        } else {
            self.neighbours[tile][place as usize] as usize
        }
    }

    /// The place of a neighbour in the ring of a tile.
    pub fn place(&self, tile: usize, next: usize) -> u8 {
        let place = self.neighbours[tile].iter().position(|&t| t == next as u32);
        place.expect("side by side") as u8
    }

    pub fn peaks(&self) -> impl Iterator<Item = usize> {
        (0..TILE_COUNT).filter(|&t| self.is_peak(t))
    }

    pub fn is_peak(&self, tile: usize) -> bool {
        self.neighbours[tile][5] == NONE
    }

    /// The middle of the edge between two neighbouring tiles.
    pub fn edge(&self, a: usize, b: usize) -> Vec3 {
        (self.centres[a] + self.centres[b]).normalize()
    }

    /// The tile reached by leaving `tile`, entered from `from`, in direction `steer`.
    pub fn exit(&self, from: usize, tile: usize, steer: Steer) -> usize {
        let back = self.place(tile, from) as usize;
        // Counter-clockwise from behind: sharp right, right, straight, left, sharp left.
        let turn = match steer {
            Steer::Right => 2,
            Steer::Straight => 3,
            Steer::Left => 4,
        };
        self.neighbours[tile][(back + turn) % self.ring(tile).len()] as usize
    }

    /// The way out of `tile` that leads to `to`, if there is one.
    pub fn steer_to(&self, from: usize, tile: usize, to: usize) -> Option<Steer> {
        STEERS
            .into_iter()
            .find(|&steer| self.exit(from, tile, steer) == to)
    }
}

/// An exact key for a direction, treating -0 and 0 as equal.
fn bits(dir: Vec3) -> [u32; 3] {
    dir.to_array().map(|x| (x + 0.0).to_bits())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_planet_is_hexagons_and_twelve_pentagons() {
        let tiles = Tiles::shared();
        let rings = || (0..TILE_COUNT).map(|t| tiles.ring(t).collect::<Vec<_>>());
        let count = |sides| rings().filter(|n| n.len() == sides).count();
        assert_eq!(
            (count(6), count(5), tiles.centres.len()),
            (TILE_COUNT - 12, 12, TILE_COUNT)
        );
        let mut total = 0.0;
        let mut links = 0.0;
        for (tile, ring) in rings().enumerate() {
            for (i, &next) in ring.iter().enumerate() {
                assert!(tiles.ring(next).any(|t| t == tile), "links work both ways");
                let after = tiles.centres[ring[(i + 1) % ring.len()]];
                let turn = tiles.centres[next].cross(after).dot(tiles.centres[tile]);
                assert!(turn > 0.0, "neighbours run counter-clockwise");
                total += tiles.centres[tile].distance(tiles.centres[next]);
                links += 1.0;
            }
        }
        assert!((total / links / TILE_WIDTH - 1.0).abs() < 0.02);
    }

    #[test]
    fn exits_lead_left_straight_and_right() {
        let tiles = Tiles::shared();
        for tile in (0..tiles.centres.len()).filter(|&t| !tiles.is_peak(t)) {
            for from in tiles.ring(tile) {
                let here = tiles.centres[tile];
                let flat = |t: usize| tiles.centres[t].reject_from_normalized(here).normalize();
                let ahead = -flat(from);
                let left = here.cross(ahead);
                let bearing = |steer| {
                    let out = flat(tiles.exit(from, tile, steer));
                    out.dot(left).atan2(out.dot(ahead)).to_degrees()
                };
                assert!(bearing(Steer::Straight).abs() < 20.0);
                assert!((35.0..85.0).contains(&bearing(Steer::Left)));
                assert!((35.0..85.0).contains(&-bearing(Steer::Right)));
            }
        }
    }

    #[test]
    fn any_direction_blends_three_surrounding_points() {
        let grid = Grid::new(48);
        let mut rng = crate::Rng::new(3);
        for _ in 0..20_000 {
            let mut axis = || rng.between(-1.0, 1.0);
            let dir = Vec3::new(axis(), axis(), axis()).normalize();
            let around = grid.around(dir);
            let blend: Vec3 = around.iter().map(|&(i, share)| grid.dirs[i] * share).sum();
            assert!(
                around
                    .iter()
                    .all(|&(_, share)| (-1e-3..=1.001).contains(&share))
            );
            assert!(blend.normalize().angle_between(dir) < 0.002);
        }
    }

    #[test]
    fn triangles_face_outward() {
        let grid = Grid::new(24);
        for t in grid.triangles() {
            let [a, b, c] = t.map(|i| grid.dirs[i]);
            assert!((b - a).cross(c - a).dot(a) > 0.0);
        }
    }

    #[test]
    fn within_finds_every_tile_in_range() {
        let tiles = Tiles::shared();
        let mut rng = crate::Rng::new(8);
        for _ in 0..20 {
            let mut axis = || rng.between(-1.0, 1.0);
            let dir = Vec3::new(axis(), axis(), axis()).normalize();
            let radius = 3.5 * TILE_WIDTH;
            let mut found = tiles.within(dir, radius);
            found.sort();
            let near = |&t: &usize| tiles.centres[t].distance(dir) < radius;
            assert!(found.iter().copied().eq((0..TILE_COUNT).filter(near)));
        }
    }

    #[test]
    fn every_direction_belongs_to_the_nearest_tile() {
        let tiles = Tiles::shared();
        for (tile, &centre) in tiles.centres.iter().enumerate() {
            assert_eq!(tiles.at(centre), tile);
            let ring: Vec<_> = tiles.ring(tile).collect();
            for (i, &a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                let corner = (centre + tiles.centres[a] + tiles.centres[b]).normalize();
                assert_eq!(tiles.at(centre.lerp(corner, 0.9).normalize()), tile);
            }
        }
    }
}

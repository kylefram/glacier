//! The planet's shape. A pentakis dodecahedron (a dodecahedron with each pentagon split into
//! five triangles) is divided further and pushed out onto the unit sphere. `Grid` is the mesh
//! of points that makes; `Tiles` is a coarse one read as hexagons, one around each point.

use crate::glacier::Steer;
use glam::{Mat3, Vec3};
use std::collections::HashMap;

/// Tiles along each side of a base triangle: 30 n² + 2 tiles, always 12 of them pentagons.
/// `planet::DETAIL` must be a multiple of this.
pub const TILES_PER_SIDE: usize = 24;
/// Average distance between neighbouring centres, in planet radii. Sizes, speeds and distances
/// in the rules are multiples of this, so planets can have more hexagons without retuning.
pub const TILE_WIDTH: f32 = 0.6955 / TILES_PER_SIDE as f32;

/// How far ahead a straight line can be picked in one go.
const LONGEST_RAY: usize = 30;
const STEERS: [Steer; 3] = [Steer::Left, Steer::Straight, Steer::Right];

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
    faces: Vec<[Vec3; 3]>,
    /// Turns a direction into its weights on a face's three corners.
    to_weights: Vec<Mat3>,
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

    /// The centre of the base pentagon each point belongs to, in the order of `dirs`.
    pub fn pentagon_centres(&self) -> impl Iterator<Item = Vec3> {
        let per_face = (self.n + 1) * (self.n + 2) / 2;
        self.faces
            .iter()
            .flat_map(move |face| std::iter::repeat_n(face[0], per_face))
    }

    /// The points of every face that may lie within `radius` of `pos`.
    pub fn near(&self, pos: Vec3, radius: f32) -> impl Iterator<Item = usize> + use<> {
        // No point of a face is further than this from the face's middle.
        const FACE_RADIUS: f32 = 0.41;
        let reach = (FACE_RADIUS + radius).cos();
        let per_face = (self.n + 1) * (self.n + 2) / 2;
        let faces: Vec<usize> = (0..self.faces.len())
            .filter(|&f| self.faces[f].iter().sum::<Vec3>().normalize().dot(pos) > reach)
            .collect();
        faces
            .into_iter()
            .flat_map(move |f| f * per_face..(f + 1) * per_face)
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

/// The hexagons glaciers travel across, and 12 pentagons, which are impassable peaks.
pub struct Tiles {
    grid: Grid,
    /// The tile at each point of `grid`.
    tile_of: Vec<usize>,
    pub centres: Vec<Vec3>,
    /// Neighbours of each tile, counter-clockwise seen from outside.
    pub neighbours: Vec<Vec<usize>>,
}

impl Tiles {
    pub fn new() -> Self {
        let grid = Grid::new(TILES_PER_SIDE);
        let mut centres = Vec::new();
        let mut known = HashMap::new();
        let tile_of: Vec<usize> = grid
            .dirs
            .iter()
            .map(|dir| {
                *known.entry(bits(*dir)).or_insert_with(|| {
                    centres.push(*dir);
                    centres.len() - 1
                })
            })
            .collect();

        // In a counter-clockwise triangle, going round any corner the other two follow in order.
        let mut follows = vec![Vec::new(); centres.len()];
        for [a, b, c] in grid.triangles() {
            let [a, b, c] = [a, b, c].map(|i| tile_of[i]);
            follows[a].push((b, c));
            follows[b].push((c, a));
            follows[c].push((a, b));
        }
        let ring = |pairs: Vec<(usize, usize)>| {
            let mut ring = vec![pairs[0].0];
            while ring.len() < pairs.len() {
                let last = ring[ring.len() - 1];
                ring.extend(pairs.iter().find(|p| p.0 == last).map(|p| p.1));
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

    /// The tile that covers this direction.
    pub fn at(&self, dir: Vec3) -> usize {
        let around = self.grid.around(dir);
        let nearest = around.iter().max_by(|a, b| a.1.total_cmp(&b.1));
        self.tile_of[nearest.expect("three points").0]
    }

    pub fn is_peak(&self, tile: usize) -> bool {
        self.neighbours[tile].len() == 5
    }

    /// The middle of the edge between two neighbouring tiles.
    pub fn edge(&self, a: usize, b: usize) -> Vec3 {
        (self.centres[a] + self.centres[b]).normalize()
    }

    /// The tile reached by leaving `tile`, entered from `from`, in direction `steer`.
    pub fn exit(&self, from: usize, tile: usize, steer: Steer) -> usize {
        let ring = &self.neighbours[tile];
        let back = ring
            .iter()
            .position(|&t| t == from)
            .expect("`from` is a neighbour");
        // Counter-clockwise from behind: sharp right, right, straight, left, sharp left.
        let turn = match steer {
            Steer::Right => 2,
            Steer::Straight => 3,
            Steer::Left => 4,
        };
        ring[(back + turn) % ring.len()]
    }

    /// Whether a glacier may leave this way. A peak straight ahead allows a turn at any time.
    pub fn is_open(&self, from: usize, tile: usize, steer: Steer, can_turn: bool) -> bool {
        let peak = |steer| self.is_peak(self.exit(from, tile, steer));
        !peak(steer) && (steer == Steer::Straight || can_turn || peak(Steer::Straight))
    }

    /// The way out of `tile` that leads to `to`, if there is one.
    pub fn steer_to(&self, from: usize, tile: usize, to: usize) -> Option<Steer> {
        STEERS
            .into_iter()
            .find(|&steer| self.exit(from, tile, steer) == to)
    }

    /// The straight lines open to a glacier leaving `tile`: at most one turn, then straight on.
    pub fn rays(&self, from: usize, tile: usize, can_turn: bool) -> Vec<Vec<usize>> {
        let ray = |steer| {
            let mut ray = vec![self.exit(from, tile, steer)];
            let mut before = tile;
            while ray.len() < LONGEST_RAY {
                let last = ray[ray.len() - 1];
                let next = self.exit(before, last, Steer::Straight);
                if self.is_peak(next) {
                    break;
                }
                before = last;
                ray.push(next);
            }
            ray
        };
        STEERS
            .into_iter()
            .filter(|&steer| self.is_open(from, tile, steer, can_turn))
            .map(ray)
            .collect()
    }

    /// The corners of a tile, counter-clockwise.
    pub fn corners(&self, tile: usize) -> impl Iterator<Item = Vec3> {
        let ring = &self.neighbours[tile];
        (0..ring.len()).map(move |i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            (self.centres[tile] + self.centres[a] + self.centres[b]).normalize()
        })
    }
}

impl Default for Tiles {
    fn default() -> Self {
        Self::new()
    }
}

/// An exact key for a direction, treating -0 and 0 as equal.
pub fn bits(dir: Vec3) -> [u32; 3] {
    dir.to_array().map(|x| (x + 0.0).to_bits())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_planet_is_hexagons_and_twelve_pentagons() {
        let tiles = Tiles::new();
        let count = |sides| tiles.neighbours.iter().filter(|n| n.len() == sides).count();
        assert_eq!(
            (count(6), count(5), tiles.centres.len()),
            (17_270, 12, 17_282)
        );
        let mut total = 0.0;
        let mut links = 0.0;
        for (tile, ring) in tiles.neighbours.iter().enumerate() {
            for (i, &next) in ring.iter().enumerate() {
                assert!(
                    tiles.neighbours[next].contains(&tile),
                    "links work both ways"
                );
                let after = tiles.centres[ring[(i + 1) % ring.len()]];
                let turn = tiles.centres[next].cross(after).dot(tiles.centres[tile]);
                assert!(turn > 0.0, "neighbours run counter-clockwise");
                total += tiles.centres[tile].angle_between(tiles.centres[next]);
                links += 1.0;
            }
        }
        assert!((total / links / TILE_WIDTH - 1.0).abs() < 0.02);
    }

    #[test]
    fn exits_lead_left_straight_and_right() {
        let tiles = Tiles::new();
        for tile in (0..tiles.centres.len()).filter(|&t| !tiles.is_peak(t)) {
            for &from in &tiles.neighbours[tile] {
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
    fn there_is_always_a_way_on() {
        let tiles = Tiles::new();
        for tile in (0..tiles.centres.len()).filter(|&t| !tiles.is_peak(t)) {
            for &from in &tiles.neighbours[tile] {
                let open = |can_turn| {
                    STEERS
                        .iter()
                        .any(|&s| tiles.is_open(from, tile, s, can_turn))
                };
                assert!(open(false) && open(true));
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
    fn near_misses_no_points() {
        let grid = Grid::new(24);
        let mut rng = crate::Rng::new(8);
        for _ in 0..200 {
            let mut axis = || rng.between(-1.0, 1.0);
            let pos = Vec3::new(axis(), axis(), axis()).normalize();
            let near: std::collections::HashSet<usize> = grid.near(pos, 0.05).collect();
            assert!(near.len() < grid.dirs.len() / 3);
            for (i, dir) in grid.dirs.iter().enumerate() {
                assert!(dir.angle_between(pos) > 0.05 || near.contains(&i));
            }
        }
    }

    #[test]
    fn every_direction_belongs_to_the_nearest_tile() {
        let tiles = Tiles::new();
        for (tile, &centre) in tiles.centres.iter().enumerate() {
            assert_eq!(tiles.at(centre), tile);
            for corner in tiles.corners(tile) {
                assert_eq!(tiles.at(centre.lerp(corner, 0.9).normalize()), tile);
            }
        }
    }

    #[test]
    fn rays_turn_once_at_most_and_stop_at_peaks() {
        let tiles = Tiles::new();
        for tile in (0..tiles.centres.len()).filter(|&t| !tiles.is_peak(t)) {
            for &from in &tiles.neighbours[tile] {
                for can_turn in [false, true] {
                    for ray in tiles.rays(from, tile, can_turn) {
                        let first = tiles.steer_to(from, tile, ray[0]).expect("a neighbour");
                        assert!(tiles.is_open(from, tile, first, can_turn));
                        let (mut from, mut tile) = (tile, ray[0]);
                        for &next in &ray[1..] {
                            assert_eq!(tiles.steer_to(from, tile, next), Some(Steer::Straight));
                            (from, tile) = (tile, next);
                        }
                        assert!(ray.iter().all(|&t| !tiles.is_peak(t)));
                        let ahead = tiles.exit(from, tile, Steer::Straight);
                        assert!(ray.len() == LONGEST_RAY || tiles.is_peak(ahead));
                    }
                }
            }
        }
    }
}

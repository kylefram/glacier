//! How a glacier moves, grows and follows a course. It begins as a bit of permafrost.

use crate::climate::Climate;
use crate::params::glacier;
use crate::params::glacier::*;
use crate::planet::Planet;
use crate::tiles::{TILE_WIDTH, TileHasher, Tiles};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::hash::BuildHasherDefault;

// Lengths, which params.csv has in hexagon widths.
const TRAIL_SPACING: f32 = glacier::TRAIL_SPACING * TILE_WIDTH;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Steer {
    Left,
    Straight,
    Right,
}
const WAYS: [Steer; 3] = [Steer::Straight, Steer::Left, Steer::Right];

/// Distances are in planet radii, so speed is planet radii per game second.
#[derive(Clone, Serialize, Deserialize)]
pub struct Glacier {
    /// Unit direction from the planet's centre.
    pub pos: Vec3,
    /// Unit direction of travel, always at right angles to `pos`.
    pub heading: Vec3,
    pub speed: f32,
    /// Size and strength in one: width follows from it.
    pub mass: f32,
    /// Water frozen in it, in hexagons one level deep.
    pub water: f64,
    /// Where the body lies behind the head, newest point first. It stays where it was laid: only
    /// its far end draws back, as that melts.
    pub trail: VecDeque<Vec3>,
    /// How many points have ever been laid, which tells the ones still there apart.
    pub laid: u32,
    /// Points melted off the tail, not yet enough for a whole one.
    tail_melt: f32,
    /// The tile being crossed, the one before it, and the way it will be left.
    pub tile: usize,
    from: usize,
    steer: Steer,
    /// How far across the tile, 0..1.
    progress: f32,
}

impl Glacier {
    /// Permafrost about to cross `tile`, having come from its neighbour `from`.
    pub fn new(tiles: &Tiles, from: usize, tile: usize) -> Self {
        let pos = tiles.edge(from, tile);
        let heading = tiles.centres[tile].reject_from_normalized(pos).normalize();
        let points = (START_LENGTH * TILE_WIDTH / TRAIL_SPACING) as usize;
        let back = |i: usize| (pos - heading * (i as f32 * TRAIL_SPACING)).normalize();
        let open = |&steer: &Steer| !tiles.is_peak(tiles.exit(from, tile, steer));
        Self {
            pos,
            heading,
            speed: 0.0,
            mass: START_MASS,
            water: 0.0,
            trail: (0..points).map(back).collect(),
            laid: points as u32,
            tail_melt: 0.0,
            tile,
            from,
            steer: WAYS
                .into_iter()
                .find(open)
                .expect("pentagons are far apart"),
            progress: 0.0,
        }
    }

    // ---- Where it goes

    /// The tile that comes after the current one.
    pub fn next_tile(&self, tiles: &Tiles) -> usize {
        tiles.exit(self.from, self.tile, self.steer)
    }

    /// How this glacier will leave the next tile, as things stand.
    fn next_steer(&self, tiles: &Tiles, course: &VecDeque<usize>) -> Steer {
        let next = self.next_tile(tiles);
        if let Some(&to) = course.front()
            && let Some(steer) = tiles.steer_to(self.tile, next, to)
        {
            return steer;
        }
        let open = |&s: &Steer| !tiles.is_peak(tiles.exit(self.tile, next, s));
        WAYS.into_iter()
            .find(open)
            .expect("pentagons are far apart")
    }

    fn enter_next_tile(&mut self, tiles: &Tiles, course: &mut VecDeque<usize>) {
        let steer = self.next_steer(tiles, course);
        (self.from, self.tile) = (self.tile, self.next_tile(tiles));
        self.steer = steer;
        course.pop_front(); // now the next tile
    }

    /// The last two hexagons of the course, which is every hexagon to cross after the next one.
    fn at_end(&self, tiles: &Tiles, course: &VecDeque<usize>) -> (usize, usize) {
        let next = self.next_tile(tiles);
        match course.len() {
            0 => (self.tile, next),
            1 => (next, course[0]),
            n => (course[n - 2], course[n - 1]),
        }
    }

    /// The quickest way on from the end of the course to a hexagon, around open sea where that saves
    /// time. None if there is no way, or it is too far to find.
    pub fn route(
        &self,
        planet: &Planet,
        climate: &Climate,
        course: &VecDeque<usize>,
        to: usize,
    ) -> Option<Vec<usize>> {
        let tiles = planet.tiles;
        // A place on the way: a hexagon, and the side it was entered by.
        let key = |from: usize, tile: usize| {
            let side = tiles.neighbours[tile].iter().position(|&t| t == from);
            tile * 6 + side.expect("side by side")
        };
        let left = |tile: usize| tiles.centres[tile].distance(tiles.centres[to]) / TILE_WIDTH;
        let rank = |cost: f32, tile: usize| Reverse(((cost + left(tile)) * 1000.0) as u64);
        let (from, tile) = self.at_end(tiles, course);
        // For each place reached: the time it took, and the place before.
        let mut reached: HashMap<usize, (f32, usize), BuildHasherDefault<TileHasher>> =
            HashMap::default();
        let start = key(from, tile);
        reached.insert(start, (0.0, start));
        let mut open = BinaryHeap::from([(rank(0.0, tile), start)]);
        let mut done = HashSet::<usize, BuildHasherDefault<TileHasher>>::default();
        while let Some((_, place)) = open.pop() {
            let tile = place / 6;
            if tile == to {
                let mut course = Vec::new();
                let mut at = place;
                while at != start {
                    course.push(at / 6);
                    at = reached[&at].1;
                }
                course.reverse();
                return Some(course);
            }
            if !done.insert(place) {
                continue;
            }
            if done.len() > SEARCH_LIMIT {
                return None;
            }
            let (cost, from) = (reached[&place].0, tiles.neighbours[tile][place % 6]);
            for steer in WAYS {
                let next = tiles.exit(from, tile, steer);
                if tiles.is_peak(next) {
                    continue;
                }
                let steps = tiles.centres[tile].distance(tiles.centres[next]) / TILE_WIDTH;
                let magma = if planet.is_molten(climate, next) {
                    MAGMA_SHUN
                } else {
                    0.0
                };
                let cost = cost + steps / pace(planet, climate, tile, next, steer) + magma;
                let there = key(tile, next);
                if reached.get(&there).is_none_or(|known| cost < known.0) {
                    reached.insert(there, (cost, place));
                    open.push((rank(cost, next), there));
                }
            }
        }
        None
    }

    // ---- Its body

    /// How many hexagons wide the body is. There is no limit, but each hexagon takes more mass than
    /// the last.
    pub fn widths(&self) -> usize {
        1 + self.spread() as usize
    }

    /// How far it is toward the next width, from 0 to 1.
    pub fn growth(&self) -> f32 {
        self.spread().fract()
    }

    fn spread(&self) -> f32 {
        (self.mass / WIDER_AT).powf(1.0 / WIDER_CURVE)
    }

    /// Half the width of the body.
    pub fn size(&self) -> f32 {
        0.5 * self.widths() as f32 * TILE_WIDTH
    }

    /// Where the triangle of the head reaches full width, one side-length behind the tip.
    pub fn shoulder(&self) -> Vec3 {
        let steps = (self.size() * 3.0_f32.sqrt() / TRAIL_SPACING) as usize;
        let point = self.trail.get(steps).or(self.trail.back());
        point.copied().unwrap_or(self.pos)
    }

    /// The tiles the head covers.
    pub fn swept(&self, tiles: &Tiles) -> Vec<usize> {
        let mut swept = tiles.within(self.shoulder(), self.size() + 0.7 * TILE_WIDTH);
        if !swept.contains(&self.tile) {
            swept.push(self.tile);
        }
        swept
    }

    /// Where the whole width of the body has just passed, which is where it cuts into the ground.
    pub fn sole(&self) -> Option<Vec3> {
        let steps = (self.size() * 3.0_f32.sqrt() + 2.0 * TILE_WIDTH) / TRAIL_SPACING;
        self.trail.get(steps as usize).copied()
    }

    /// Length of the body behind the head.
    pub fn length(&self) -> f32 {
        self.trail.len() as f32 * TRAIL_SPACING
    }

    // ---- Heat

    /// Its speed on level ground: full in the cold, and none at all when it is very hot.
    pub fn cruise(&self, climate: &Climate) -> f32 {
        TOP_SPEED * TILE_WIDTH * (self.widths() as f32).powf(-HEFT) * (1.0 - climate.thaw())
    }

    /// One turn of melting. Returns the water that runs off. Once too little is left, the glacier
    /// `has_melted`.
    pub fn melt(&mut self, climate: &Climate) -> f64 {
        let near_pole = self.pos.y * self.pos.y;
        let heat = climate.thaw() * (1.0 - POLE_SHELTER * near_pole);
        let lost = (self.mass * MELTS + MELTS_LEAST) * heat;
        let share = (lost / self.mass).min(1.0) as f64;
        self.mass -= lost;
        let water = self.water * if self.has_melted() { 1.0 } else { share };
        self.water -= water;
        water
    }

    pub fn has_melted(&self) -> bool {
        self.mass < LEAST
    }

    /// One turn of melting at the far end of the body. Returns the points of it that are gone.
    pub fn melt_tail(&mut self, climate: &Climate) -> Vec<Vec3> {
        let fixed = TAIL_MELTS * TILE_WIDTH / TRAIL_SPACING;
        self.tail_melt += (fixed + TAIL_SHARE * self.trail.len() as f32) * climate.thaw();
        let points = self.tail_melt as usize;
        self.tail_melt -= points as f32;
        // A bit always stays behind the head.
        let least = START_LENGTH.max(TAIL_LEAST * self.widths() as f32);
        let keep = (least * TILE_WIDTH / TRAIL_SPACING) as usize;
        let from = self.trail.len().saturating_sub(points).max(keep);
        self.trail.drain(from.min(self.trail.len())..).collect()
    }

    /// Where rivers spring from it now, on its two sides in turn, none of them near the head.
    pub fn springs(&self, climate: &Climate) -> Vec<Vec3> {
        if climate.thaw() == 0.0 {
            return Vec::new();
        }
        let room = self.length() / (SPRING_APART * TILE_WIDTH);
        let count = (1.0 + SPRINGS * climate.thaw()).min(room).max(1.0) as usize;
        let spring = |i: usize| {
            let share = SPRINGS_FROM + (1.0 - SPRINGS_FROM) * (i + 1) as f32 / count as f32;
            let at = ((share * self.trail.len() as f32) as usize).min(self.trail.len() - 1);
            let point = self.trail[at];
            let ahead = self.trail[at.saturating_sub(8)] - point;
            let side = point.cross(ahead).try_normalize().unwrap_or(Vec3::ZERO);
            let side = if i.is_multiple_of(2) { side } else { -side };
            (point + side * (self.size() + 0.5 * TILE_WIDTH)).normalize()
        };
        (0..count).map(spring).collect()
    }

    // ---- Moving

    /// Moves along a curve through the current tile, and on into the next ones.
    pub fn advance(
        &mut self,
        planet: &Planet,
        climate: &Climate,
        course: &mut VecDeque<usize>,
        dt: f32,
    ) {
        let tiles = planet.tiles;
        let next = self.next_tile(tiles);
        let target = self.cruise(climate) * pace(planet, climate, self.tile, next, self.steer);
        self.speed += (target - self.speed) * (RESPONSE * dt).min(1.0);

        let mut distance = self.speed * dt;
        loop {
            // From edge to edge, bending toward the centre. Both ends point through the middle
            // of their edge, so the direction carries on smoothly in the next tile.
            let enter = tiles.edge(self.from, self.tile);
            let centre = tiles.centres[self.tile];
            let leave = tiles.edge(self.tile, self.next_tile(tiles));
            let t = self.progress;
            let point = enter.lerp(centre, t).lerp(centre.lerp(leave, t), t);
            let along = (centre - enter).lerp(leave - centre, t) * 2.0;
            let pace = along.reject_from(point).length() / point.length();
            self.progress += distance / pace;
            if self.progress < 1.0 {
                let t = self.progress;
                self.pos = enter
                    .lerp(centre, t)
                    .lerp(centre.lerp(leave, t), t)
                    .normalize();
                let along = (centre - enter).lerp(leave - centre, t);
                self.heading = along.reject_from_normalized(self.pos).normalize();
                break;
            }
            distance = (self.progress - 1.0) * pace;
            self.progress = 0.0;
            self.enter_next_tile(tiles, course);
        }
        // Lay points at exact spacing whatever the speed, so counting points measures length.
        let mut last = self.trail[0];
        while let gap = last.distance(self.pos)
            && gap >= TRAIL_SPACING
        {
            last = last.lerp(self.pos, TRAIL_SPACING / gap).normalize();
            self.trail.push_front(last);
            self.laid += 1;
        }
    }
}

/// Speed kept from one hexagon to the next: less uphill, in open sea and while turning.
fn pace(planet: &Planet, climate: &Climate, tile: usize, next: usize, steer: Steer) -> f32 {
    let climb = 1.0 / (1.0 + CLIMB_EFFECT * planet.slope(tile, next).max(0.0));
    let sea = if planet.is_open_sea(climate, tile) {
        SEA_SPEED
    } else {
        1.0
    };
    let turn = if steer == Steer::Straight {
        1.0
    } else {
        TURNING_SPEED
    };
    climb * sea * turn
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::climate::{STANDSTILL, THAW};
    use crate::{DT, Game};

    fn at(heat: f32) -> Climate {
        Climate {
            minute: 1.0,
            heat,
            swelling: 0.0,
        }
    }

    #[test]
    fn it_goes_at_full_speed_in_the_cold_and_stands_still_when_very_hot() {
        let game = Game::new(1);
        let g = game.glacier;
        let speed = |heat| g.cruise(&at(heat)) / TILE_WIDTH;
        assert_eq!(speed(0.0), TOP_SPEED);
        assert_eq!(speed(THAW), TOP_SPEED);
        let middle = speed((THAW + STANDSTILL) / 2.0);
        assert!((middle - TOP_SPEED / 2.0).abs() < 1e-3);
        assert_eq!(speed(STANDSTILL), 0.0);
        assert_eq!(speed(1.0), 0.0);
    }

    #[test]
    fn heat_melts_it_least_at_the_poles_and_small_ones_first() {
        let mut g = Game::new(1).glacier;
        let mut lost = |mass: f32, y: f32, heat: f32| {
            (g.mass, g.water) = (mass, 100.0);
            g.pos = Vec3::new((1.0 - y * y).sqrt(), y, 0.0);
            let water = g.melt(&at(heat));
            let share = (mass - g.mass) / mass;
            assert!(
                (water / 100.0 - share as f64).abs() < 1e-4,
                "water goes with it"
            );
            share
        };
        assert_eq!(lost(20.0, 0.0, 0.3), 0.0);
        assert!(lost(20.0, 0.0, 0.7) > 3.0 * lost(20.0, 0.0, 0.45));
        assert!(lost(20.0, 0.0, 0.7) > 3.0 * lost(20.0, 0.95, 0.7));
        assert!(lost(3.0, 0.0, 0.7) > 1.5 * lost(300.0, 0.0, 0.7));
    }

    #[test]
    fn routes_are_followed_exactly_and_the_tail_stays_until_it_melts() {
        let game = Game::new(5);
        let (planet, mut g) = (game.planet, game.glacier);
        let start = g.trail[g.trail.len() - 1];
        let climate = at(0.1);
        let tiles = planet.tiles;
        let to = tiles.at((g.pos + g.heading * 0.4 + g.pos.cross(g.heading) * 0.3).normalize());
        let mut course = VecDeque::from(g.route(&planet, &climate, &VecDeque::new(), to).unwrap());
        let planned: Vec<usize> = course.iter().copied().collect();
        let mut crossed = vec![];
        while g.tile != to {
            let (tile, pos) = (g.tile, g.pos);
            g.advance(&planet, &climate, &mut course, DT);
            assert!(pos.distance(g.pos) < 0.2 * TILE_WIDTH, "no jumps");
            assert!(!tiles.is_peak(g.tile));
            if g.tile != tile {
                crossed.push(g.tile);
            }
        }
        assert_eq!(crossed[1..], planned[..]);
        assert!(planned.len() > 80);
        assert_eq!(g.trail[g.trail.len() - 1], start);
        assert!(
            g.melt_tail(&climate).is_empty(),
            "nothing melts in the cold"
        );

        let springs = g.springs(&at(0.6));
        assert!(springs.len() > g.springs(&at(0.4)).len());
        for spring in springs {
            let near = |p: &Vec3| p.distance(spring) < g.size() + TILE_WIDTH;
            let along = g.trail.iter().position(near).unwrap() as f32 / g.trail.len() as f32;
            assert!(along > SPRINGS_FROM * 0.9, "{along}");
        }
        let (long, gone) = (g.trail.len(), g.melt_tail(&at(0.7)).len());
        g.trail.truncate(long / 2);
        let later = g.melt_tail(&at(0.7)).len();
        assert!(
            gone > later && later > 0,
            "the longer, the faster: {gone} {later}"
        );
        assert_ne!(g.trail[g.trail.len() - 1], start);
    }

    #[test]
    fn it_widens_without_limit_and_ever_more_slowly() {
        let mut g = Game::new(1).glacier;
        let mut needed = |widths: usize| {
            g.mass = WIDER_AT * (widths as f32 - 1.0).powf(WIDER_CURVE) * 1.001;
            assert_eq!(g.widths(), widths);
            g.mass
        };
        let masses = [2, 3, 4, 5, 40, 41].map(&mut needed);
        assert!(masses[2] - masses[1] > masses[1] - masses[0]);
        assert!(masses[5] - masses[4] > masses[3] - masses[2]);
    }
}

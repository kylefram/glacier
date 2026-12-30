//! How a glacier moves, grows and follows a course. It begins as a bit of permafrost.

use crate::climate::Climate;
use crate::pack::exact::{powf, sin_cos};
use crate::pack::{Dir, Frost};
use crate::params::food::{FAST, FILLING};
use crate::params::glacier::*;
use crate::planet::Planet;
use crate::tiles::{TILE_WIDTH, TileHasher, Tiles};
use crate::{MINUTES_PER_TURN, START_MASS};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::hash::BuildHasherDefault;

/// Distance between remembered points along the body.
pub const TRAIL_SPACING: f32 = 0.25 * TILE_WIDTH;
/// Length of the permafrost that sets out, in hexagons.
const START_LENGTH: f32 = 3.0;
/// The tail melts back no further than this, as a multiple of the width.
const TAIL_LEAST: f32 = 4.0;
/// With less mass than this, nothing is left.
const LEAST: f32 = 0.5;
/// The body this near behind the head cannot be cut, as a multiple of half its width.
const NECK: f32 = 3.0;
/// The front share of the length that counts as the head when glaciers meet, at least.
const HEAD: f32 = 0.05;
/// Of the rivers that spring from it: least distance between them in hexagons, and how far behind the
/// head they begin, as a share of the length.
const SPRING_APART: f32 = 6.0;
const SPRINGS_FROM: f32 = 0.1;
/// How many hexagons a rival's route goes out of its way to avoid one under ice, or one of magma.
const BODY_SHUN: f32 = 20.0;
const MAGMA_SHUN: f32 = 12.0;
/// Places to look at before giving up on finding a route.
const SEARCH_LIMIT: usize = 1_500_000;
/// The same for a rival, which then thinks again. A person's way is direct, and found much sooner.
const RIVAL_LIMIT: usize = 60_000;
/// The steepest a glacier climbs, in levels for each hexagon. It cuts its way into anything steeper.
const CLIMBS: f32 = 0.25;
/// How quickly the speed settles on its new value, per second.
const RESPONSE: f32 = 3.0;
/// Mass from the rock of a meteor, planet minutes that a fast one lasts, and hexagons of width from the
/// other kind: each for every hexagon of the radius of the crater.
const ROCK_MASS: f32 = 1.2;
const ROCK_LASTS: f32 = 0.15;
const ROCK_WIDENS: f32 = 0.08;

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
    /// The line along which the body lies behind the head, newest point first. Only its far end draws
    /// back, as that melts.
    pub trail: VecDeque<Dir>,
    /// The body itself: the hexagons it froze, newest first. `Planet::ice` tells the same.
    #[serde(skip)]
    pub ice: VecDeque<(u32, Frost)>,
    /// Its place among the glaciers. Others may have had it before.
    pub slot: u8,
    /// How many points were ever laid in this slot, which tells the ones still there apart.
    pub laid: u32,
    /// The point at which it last froze a hexagon.
    froze: u32,
    /// How aggressive the computer plays it, from 0 to 1. See `rival::choose`. None for a person.
    pub aggression: Option<f32>,
    /// Another one absorbed it.
    pub absorbed: bool,
    /// Planet minutes left of the speed that a meteorite gave it.
    pub fast: f32,
    /// Until this tick its head cannot be hit again.
    pub safe_until: u32,
    /// Points melted off the tail, not yet enough for a whole one.
    tail_melt: f32,
    /// Every hexagon to cross after the next one, in order.
    pub course: VecDeque<u32>,
    /// The tile being crossed, the one before it, and the way it will be left.
    pub tile: usize,
    from: usize,
    steer: Steer,
    /// How far across the tile, 0..1.
    progress: f32,
    /// The height at which it moves, and the tile where that was last worked out.
    bed: (f32, usize),
    /// Where it enters the tile and leaves it, and which way it goes there, by `progress`. These gates lie
    /// near the edges, on the smooth line through the route.
    enters: (Vec3, Vec3),
    leaves: (Vec3, Vec3),
    /// The middles of the two edges crossed before this tile, the latest first.
    crossed: [Vec3; 2],
}

/// A tail that was cut off. It lies where it was, and thaws into water.
#[derive(Clone, Serialize, Deserialize)]
pub struct DeadIce {
    #[serde(skip)]
    pub ice: VecDeque<(u32, Frost)>,
    /// The glacier it came from, how many points that had laid by the cut, and how many are left of it.
    pub slot: u8,
    laid: u32,
    pub points: u32,
    /// How wide that was.
    pub wide: u16,
    /// Points that thaw each turn in the cold, and those not yet enough for a whole one.
    pace: f32,
    melted: f32,
    water: f64,
    /// Water that has thawed but not run off yet.
    pub thawed: f64,
}

impl DeadIce {
    /// One turn of thawing, from its far end. Returns the ice that is gone.
    pub fn thaw(&mut self, climate: &Climate) -> Vec<(u32, Frost)> {
        self.melted += self.pace * (1.0 + 2.0 * climate.thaw());
        let points = (self.melted as u32).min(self.points);
        self.melted -= points as f32;
        let water = self.water * points as f64 / self.points.max(1) as f64;
        self.water -= water;
        self.thawed += water;
        self.points -= points;
        beyond(&mut self.ice, self.laid, self.points)
    }

    /// Whether this ice is part of it.
    pub fn holds(&self, frost: Frost) -> bool {
        lies(self.slot, self.laid, self.points as usize, frost).is_some()
    }
}

/// How many points back this ice lies in a body of so many, or None if it is not part of that.
fn lies(slot: u8, laid: u32, points: usize, frost: Frost) -> Option<usize> {
    let back = laid.checked_sub(frost.at())? as usize;
    (frost.is_ice() && frost.slot() == slot && back < points).then_some(back)
}

/// Takes the ice off that lies further back than this many points of a trail.
fn beyond(ice: &mut VecDeque<(u32, Frost)>, laid: u32, points: u32) -> Vec<(u32, Frost)> {
    let from = ice.partition_point(|(_, frost)| frost.at() + points > laid);
    ice.drain(from..).collect()
}

impl Glacier {
    /// Permafrost about to cross `tile`, having come from its neighbour `from`. `laid` is how many points
    /// others laid in this slot before.
    pub fn new(tiles: &Tiles, from: usize, tile: usize, slot: u8, laid: u32) -> Self {
        let pos = tiles.edge(from, tile);
        let heading = tiles.centres[tile].reject_from_normalized(pos).normalize();
        let open = |&steer: &Steer| !tiles.is_peak(tiles.exit(from, tile, steer));
        let mut glacier = Self {
            enters: (pos, heading * TILE_WIDTH),
            leaves: (pos, Vec3::ZERO),
            crossed: [1.0, 2.0].map(|k| pos - heading * k * TILE_WIDTH),
            pos,
            heading,
            speed: 0.0,
            mass: START_MASS,
            water: 0.0,
            trail: VecDeque::new(),
            ice: VecDeque::new(),
            slot,
            laid,
            froze: laid,
            safe_until: 0,
            fast: 0.0,
            aggression: None,
            absorbed: false,
            tail_melt: 0.0,
            course: VecDeque::new(),
            tile,
            from,
            steer: WAYS
                .into_iter()
                .find(open)
                .expect("pentagons are far apart"),
            // It sets out at whatever height the ground has.
            bed: (f32::INFINITY, from),
            progress: 0.0,
        };
        glacier.leaves = glacier.way_out(tiles);
        glacier.arrive(1.0);
        glacier
    }

    // ---- Where it goes

    /// The tile that comes after the current one.
    pub fn next_tile(&self, tiles: &Tiles) -> usize {
        tiles.exit(self.from, self.tile, self.steer)
    }

    /// Every tile it is set to cross after the current one.
    pub fn path(&self, tiles: &Tiles) -> impl Iterator<Item = usize> + '_ {
        let course = self.course.iter().map(|&t| t as usize);
        std::iter::once(self.next_tile(tiles)).chain(course)
    }

    /// How this glacier will leave the next tile, as things stand.
    fn next_steer(&self, tiles: &Tiles) -> Steer {
        let next = self.next_tile(tiles);
        if let Some(&to) = self.course.front()
            && let Some(steer) = tiles.steer_to(self.tile, next, to as usize)
        {
            return steer;
        }
        let open = |&s: &Steer| !tiles.is_peak(tiles.exit(self.tile, next, s));
        WAYS.into_iter()
            .find(open)
            .expect("pentagons are far apart")
    }

    fn enter_next_tile(&mut self, tiles: &Tiles) {
        let steer = self.next_steer(tiles);
        self.crossed = [tiles.edge(self.from, self.tile), self.crossed[0]];
        (self.from, self.tile) = (self.tile, self.next_tile(tiles));
        self.steer = steer;
        self.course.pop_front(); // now the next tile
        self.enters = self.leaves;
        self.leaves = self.way_out(tiles);
    }

    /// Where it leaves the tile, and which way it goes there. Averaging over the edges around that one
    /// turns the zigzag of a diagonal route into a straight line.
    fn way_out(&self, tiles: &Tiles) -> (Vec3, Vec3) {
        let mut edges = vec![self.crossed[1], self.crossed[0]];
        let (mut from, mut tile) = (self.from, self.tile);
        edges.push(tiles.edge(from, tile));
        let mut ahead = self.path(tiles);
        while edges.len() < 7 {
            // Straight on after the end of the course.
            let next = ahead.next();
            let next = next.unwrap_or_else(|| tiles.exit(from, tile, Steer::Straight));
            edges.push(tiles.edge(tile, next));
            (from, tile) = (tile, next);
        }
        let gate = |i: usize| {
            let near = edges[i - 1] + edges[i + 1];
            let far = edges[i - 2] + edges[i + 2];
            (edges[i] * 3.0 + near * 2.0 + far) / 9.0
        };
        (gate(3), (gate(4) - self.enters.0) / 2.0)
    }

    /// Where it is part of the way across the tile, and which way it goes there.
    fn curve(&self, t: f32) -> (Vec3, Vec3) {
        let ((from, a), (to, b)) = (self.enters, self.leaves);
        // The cubic that goes the right way at both ends.
        let (c2, c3) = ((to - from) * 3.0 - a * 2.0 - b, (from - to) * 2.0 + a + b);
        let point = from + (a + (c2 + c3 * t) * t) * t;
        (point, a + (c2 * 2.0 + c3 * 3.0 * t) * t)
    }

    /// The last two hexagons of the course, which is every hexagon to cross after the next one.
    pub fn at_end(&self, tiles: &Tiles) -> (usize, usize) {
        let (next, course) = (self.next_tile(tiles), &self.course);
        match course.len() {
            0 => (self.tile, next),
            1 => (next, course[0] as usize),
            n => (course[n - 2] as usize, course[n - 1] as usize),
        }
    }

    /// The way on from the end of the course to a hexagon. A `direct` one keeps to the straight line,
    /// whatever lies there. Otherwise it is the quickest, around ice, magma, hills and open sea. None if
    /// there is no way, or it is too far to find.
    pub fn route(
        &self,
        planet: &Planet,
        climate: &Climate,
        to: usize,
        direct: bool,
    ) -> Option<Vec<u32>> {
        let tiles = planet.tiles;
        // A place on the way: a hexagon, and the side it was entered by.
        let key = |from: usize, tile: usize| tile * 6 + tiles.place(tile, from) as usize;
        let left = |tile: usize| tiles.centres[tile].distance(tiles.centres[to]) / TILE_WIDTH;
        let rank = |cost: f32, tile: usize| Reverse(((cost + left(tile)) * 1000.0) as u64);
        let (from, tile) = self.at_end(tiles);
        let line = tiles.centres[tile]
            .cross(tiles.centres[to])
            .normalize_or_zero();
        let limit = if direct { SEARCH_LIMIT } else { RIVAL_LIMIT };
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
                    course.push((at / 6) as u32);
                    at = reached[&at].1;
                }
                course.reverse();
                return Some(course);
            }
            if !done.insert(place) {
                continue;
            }
            if done.len() > limit {
                return None;
            }
            let (cost, from) = (reached[&place].0, tiles.way(tile, (place % 6) as u8));
            for steer in WAYS {
                let next = tiles.exit(from, tile, steer);
                if tiles.is_peak(next) {
                    continue;
                }
                let steps = tiles.centres[tile].distance(tiles.centres[next]) / TILE_WIDTH;
                let cost = cost
                    + if direct {
                        // Many ways are equally short. This picks the one along the line.
                        steps + 0.05 * tiles.centres[next].dot(line).abs() / TILE_WIDTH
                    } else {
                        let magma = planet.is_molten(climate, next) as u8 as f32 * MAGMA_SHUN;
                        let body = planet.under_ice(next) as u8 as f32 * BODY_SHUN;
                        steps / pace(planet, climate, tile, next) + magma + body
                    };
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
        // Magma can burn away more than was left.
        powf(self.mass.max(0.0) / WIDER.0, 1.0 / WIDER.1)
    }

    /// Takes a meteorite, from a crater of this radius in hexagons.
    pub fn take_rock(&mut self, speeds: bool, radius: f32) {
        self.mass += ROCK_MASS * radius;
        if speeds {
            self.fast = self.fast.max(ROCK_LASTS * radius);
        } else {
            self.widen(1.0 + ROCK_WIDENS * radius);
        }
    }

    /// Takes a whole glacier: their widths add up.
    pub fn absorb(&mut self, other: &mut Glacier) {
        self.widen(1.0 + other.spread());
        other.mass = 0.0;
        other.absorbed = true;
    }

    /// Eats this much. The wider it is the less it makes of it.
    pub fn gain(&mut self, mass: f32) {
        let full = self.widths() as f32 / FILLING;
        self.mass += mass / (1.0 + full * full);
    }

    fn widen(&mut self, hexagons: f32) {
        self.mass = WIDER.0 * powf(self.spread() + hexagons, WIDER.1);
    }

    /// Half the width of the body.
    pub fn size(&self) -> f32 {
        0.5 * self.widths() as f32 * TILE_WIDTH
    }

    /// Where the triangle of the head reaches full width, one side-length behind the tip.
    pub fn shoulder(&self) -> Vec3 {
        let point = self.trail.get(self.shoulder_steps()).or(self.trail.back());
        point.map_or(self.pos, |&point| point.into())
    }

    /// The hexagons under the head, a triangle from the shoulder to the tip.
    pub fn swept(&self, tiles: &Tiles) -> Vec<usize> {
        let shoulder = self.shoulder();
        let (long, margin) = (self.pos.distance(shoulder), 0.7 * TILE_WIDTH);
        let axis = (self.pos - shoulder).normalize_or(self.heading);
        let size = self.size();
        let mut swept = tiles.within(shoulder, long.max(size) + 2.0 * margin);
        swept.retain(|&tile| {
            let off = tiles.centres[tile] - shoulder;
            let along = off.dot(axis);
            let half = size * (1.0 - along.max(0.0) / long.max(TRAIL_SPACING));
            (-margin..=long).contains(&along) && (off - axis * along).length() <= half + margin
        });
        if !swept.contains(&self.tile) {
            swept.push(self.tile);
        }
        swept
    }

    /// Where the whole width of the body has just passed, which is where it cuts into the ground.
    pub fn sole(&self) -> Option<Vec3> {
        let steps = (self.size() * 3.0_f32.sqrt() + 2.0 * TILE_WIDTH) / TRAIL_SPACING;
        self.trail.get(steps as usize).map(|&point| point.into())
    }

    /// Length of the body behind the head.
    pub fn length(&self) -> f32 {
        self.trail.len() as f32 * TRAIL_SPACING
    }

    /// Cuts off the tail where the head has run into it. Returns that tail and the mass lost with it.
    pub fn cut(&mut self, planet: &Planet) -> Option<(DeadIce, f32)> {
        let at = self.holds(planet.ice[self.tile])?;
        // Its own ice from a moment ago does no harm, nor what it is still crossing.
        let neck = (NECK * self.size() / TRAIL_SPACING) as usize;
        let crossing = 2 * self.shoulder_steps() + (3.0 * TILE_WIDTH / TRAIL_SPACING) as usize;
        let hit = at > neck.max(crossing);
        hit.then(|| self.cut_at(at, self.pos, 3.0 * self.size(), f32::MAX))?
    }

    /// Where along the body this ice lies, counted in points from the head. None if it is not its own.
    pub fn holds(&self, frost: Frost) -> Option<usize> {
        lies(self.slot, self.laid, self.trail.len(), frost)
    }

    /// Cuts into ground that rises too steeply, under the head and just ahead of it, rather than climb it.
    pub fn dig(&mut self, planet: &mut Planet, under: &[usize]) {
        let climbs = CLIMBS * planet.rugged();
        if self.bed.1 != self.tile {
            let surface = planet.height(self.tile) + planet.depth(self.tile);
            self.bed = (surface.min(self.bed.0 + climbs), self.tile);
        }
        let tiles = planet.tiles;
        let ahead = tiles.within(self.pos, 1.5 * TILE_WIDTH);
        for &tile in under.iter().chain(&ahead) {
            let away = tiles.centres[tile].distance(tiles.centres[self.tile]) / TILE_WIDTH;
            planet.dig(tile, self.bed.0 + climbs * away);
        }
    }

    /// Freezes a hexagon under the head. Its own fresh ice stays as it is.
    pub fn freeze(&mut self, planet: &mut Planet, tile: usize, steps: usize) {
        let own = self.holds(planet.ice[tile]);
        if own.is_some_and(|at| at <= 3 * steps + 46) {
            return;
        }
        self.froze = self.froze.max(self.laid.saturating_sub(steps as u32));
        let frost = Frost::new(self.slot, self.froze);
        self.ice.push_front((tile as u32, frost));
        planet.freeze(tile, frost);
    }

    /// Makes it this wide, and as long as it then is at least, as when it comes from another planet.
    pub fn arrive(&mut self, width: f32) {
        self.mass = START_MASS.max(WIDER.0 * powf((width - 1.0).max(0.0), WIDER.1));
        let long = START_LENGTH.max(TAIL_LEAST * self.widths() as f32);
        let points = (long * TILE_WIDTH / TRAIL_SPACING) as usize;
        let back = |i: usize| {
            let (sin, cos) = sin_cos(i as f32 * TRAIL_SPACING);
            (self.pos * cos - self.heading * sin).into()
        };
        let trail: VecDeque<Dir> = (0..points).map(back).collect();
        self.laid += trail.len() as u32;
        self.trail = trail;
    }

    /// Freezes the bare hexagons under the whole body, as when it has only just appeared.
    pub fn settle(&mut self, planet: &mut Planet) {
        planet.bare(self.ice.drain(..));
        for steps in (0..self.trail.len()).rev().step_by(3) {
            for tile in planet.tiles.within(self.trail[steps].into(), self.size()) {
                if !planet.under_ice(tile) {
                    self.freeze(planet, tile, steps);
                }
            }
        }
    }

    pub fn shoulder_steps(&self) -> usize {
        (self.size() * 3.0_f32.sqrt() / TRAIL_SPACING) as usize
    }

    /// Where along the body a point on it is, counted in points from the head.
    pub fn touched(&self, by: Vec3, margin: f32) -> Option<usize> {
        let reach = self.size() + margin;
        // Most are far away.
        if by.distance(self.pos) > self.length() + reach {
            return None;
        }
        let points = (0..self.trail.len()).step_by(2);
        points
            .into_iter()
            .find(|&i| Vec3::from(self.trail[i]).distance(by) < reach)
    }

    /// How many points count as the head when glaciers meet.
    pub fn front(&self) -> usize {
        let triangle = 1.5 * 3.0_f32.sqrt() * self.size() / TRAIL_SPACING;
        triangle.max(HEAD * self.trail.len() as f32) as usize
    }

    /// Everything that is left of it once it has died.
    pub fn bury(&mut self) -> DeadIce {
        self.mass = 0.0;
        self.course.clear();
        let water = std::mem::take(&mut self.water);
        self.shed(0, water)
    }

    /// Cuts off the tail from a point back, where the head of a glacier has run into it. It loses no
    /// more than `most` mass.
    pub fn cut_at(
        &mut self,
        mut at: usize,
        by: Vec3,
        clear: f32,
        most: f32,
    ) -> Option<(DeadIce, f32)> {
        let neck = (NECK * self.size() / TRAIL_SPACING) as usize;
        at = at.max(neck);
        if at >= self.trail.len() {
            return None;
        }
        let away = |i: usize| Vec3::from(self.trail[i]).distance(by);
        // Clear of what cut it, or the stump would be cut again and again.
        while at > neck && away(at) < clear {
            at -= 1;
        }
        // Brushing against its own stump is not worth a cut.
        if ((self.trail.len() - at) as f32) < 2.0 * self.size() / TRAIL_SPACING {
            return None;
        }
        let share = (self.trail.len() - at) as f32 / self.trail.len() as f32;
        let lost = (self.mass * share * CUT_LOSS).min(most);
        let water = self.water * (lost / self.mass) as f64;
        let dead = self.shed(at, water);
        self.mass -= lost;
        self.water -= water;
        Some((dead, lost))
    }

    /// Leaves everything behind that is further back than this many points.
    fn shed(&mut self, at: usize, water: f64) -> DeadIce {
        let points = (self.trail.len() - at) as u32;
        self.trail.truncate(at);
        DeadIce {
            ice: beyond(&mut self.ice, self.laid, at as u32).into(),
            slot: self.slot,
            laid: self.laid - at as u32,
            points,
            wide: self.widths() as u16,
            pace: points as f32 * MINUTES_PER_TURN / DEAD_LASTS,
            melted: 0.0,
            water,
            thawed: 0.0,
        }
    }

    // ---- Heat

    /// Its speed on level ground: full in the cold, and a creep when it is very hot.
    pub fn cruise(&self, climate: &Climate) -> f32 {
        TOP_SPEED
            * TILE_WIDTH
            * powf(self.widths() as f32, -HEFT)
            * (1.0 - (1.0 - CREEP) * climate.thaw())
            * if self.fast > 0.0 { FAST } else { 1.0 }
    }

    /// One turn of melting. Returns the water that runs off. Once too little is left, the glacier
    /// `has_melted`.
    pub fn melt(&mut self, climate: &Climate) -> f64 {
        let heat = climate.thaw() * (1.0 - self.pos.y * self.pos.y);
        let lost = (self.mass * MELTS.0 + MELTS.1) * heat;
        let share = (lost / self.mass).min(1.0) as f64;
        self.mass -= lost;
        let water = self.water * if self.has_melted() { 1.0 } else { share };
        self.water -= water;
        water
    }

    pub fn has_melted(&self) -> bool {
        self.mass < LEAST
    }

    /// One turn of melting at the far end of the body. Returns the ice that is gone.
    pub fn melt_tail(&mut self, climate: &Climate) -> Vec<(u32, Frost)> {
        let fixed = TAIL_MELTS.1 * TILE_WIDTH / TRAIL_SPACING;
        self.tail_melt += (fixed + TAIL_MELTS.0 * self.trail.len() as f32) * climate.thaw();
        let points = self.tail_melt as usize;
        self.tail_melt -= points as f32;
        // A bit always stays behind the head.
        let least = START_LENGTH.max(TAIL_LEAST * self.widths() as f32);
        let keep = (least * TILE_WIDTH / TRAIL_SPACING) as usize;
        let from = self.trail.len().saturating_sub(points).max(keep);
        self.trail.truncate(from);
        beyond(&mut self.ice, self.laid, self.trail.len() as u32)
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
            let point = Vec3::from(self.trail[at]);
            let ahead = Vec3::from(self.trail[at.saturating_sub(4)]) - point;
            let side = point.cross(ahead).try_normalize().unwrap_or(Vec3::ZERO);
            let side = if i.is_multiple_of(2) { side } else { -side };
            (point + side * (self.size() + 0.5 * TILE_WIDTH)).normalize()
        };
        (0..count).map(spring).collect()
    }

    // ---- Moving

    /// Moves along a curve through the current tile, and on into the next ones.
    pub fn advance(&mut self, planet: &Planet, climate: &Climate, dt: f32) {
        let tiles = planet.tiles;
        let next = self.next_tile(tiles);
        let target = self.cruise(climate) * pace(planet, climate, self.tile, next);
        self.speed += (target - self.speed) * (RESPONSE * dt).min(1.0);

        let mut distance = self.speed * dt;
        loop {
            let (point, along) = self.curve(self.progress);
            let pace = along.reject_from(point).length() / point.length();
            self.progress += distance / pace;
            if self.progress < 1.0 {
                let (point, along) = self.curve(self.progress);
                self.pos = point.normalize();
                self.heading = along.reject_from_normalized(self.pos).normalize();
                break;
            }
            distance = (self.progress - 1.0) * pace;
            self.progress = 0.0;
            self.enter_next_tile(tiles);
        }
        // Lay points at exact spacing whatever the speed, so counting points measures length.
        let mut last = Vec3::from(self.trail[0]);
        while let gap = last.distance(self.pos)
            && gap >= TRAIL_SPACING
        {
            last = last.lerp(self.pos, TRAIL_SPACING / gap).normalize();
            self.trail.push_front(last.into());
            self.laid += 1;
        }
    }
}

/// Speed kept from one hexagon to the next: less uphill and in open sea.
fn pace(planet: &Planet, climate: &Climate, tile: usize, next: usize) -> f32 {
    let climb = 1.0 / (1.0 + CLIMB_EFFECT * planet.slope(tile, next).max(0.0));
    let sea = if planet.is_open_sea(climate, tile) {
        SEA_SPEED
    } else {
        1.0
    };
    climb * sea
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::climate::{BOILS, FREEZES};
    use crate::{DT, Game};

    fn at(heat: f32) -> Climate {
        Climate {
            minute: 1.0,
            heat,
            swelling: 0.0,
        }
    }

    #[test]
    fn it_goes_at_full_speed_in_the_cold_and_creeps_when_very_hot() {
        let game = Game::new(1);
        let g = game.me();
        let speed = |heat| g.cruise(&at(heat)) / TILE_WIDTH;
        assert_eq!(speed(0.0), TOP_SPEED);
        assert_eq!(speed(FREEZES), TOP_SPEED);
        let middle = speed((FREEZES + BOILS) / 2.0);
        assert!((middle - TOP_SPEED * (1.0 + CREEP) / 2.0).abs() < 1e-3);
        assert!((speed(1.0) - TOP_SPEED * CREEP).abs() < 1e-3);
    }

    #[test]
    fn heat_melts_it_least_at_the_poles_and_small_ones_first() {
        let mut g = Game::new(1).me().clone();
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
        let mut g = game.me().clone();
        let planet = game.planet;
        let start = g.trail[g.trail.len() - 1];
        let climate = at(0.1);
        let tiles = planet.tiles;
        let to = tiles.at((g.pos + g.heading * 0.4 + g.pos.cross(g.heading) * 0.3).normalize());
        let planned = g.route(&planet, &climate, to, false).unwrap();
        g.course = planned.clone().into();
        let mut crossed = vec![];
        while g.tile != to {
            let (tile, pos) = (g.tile, g.pos);
            g.advance(&planet, &climate, DT);
            assert!(pos.distance(g.pos) < 0.2 * TILE_WIDTH, "no jumps");
            assert!(!tiles.is_peak(g.tile));
            if g.tile != tile {
                crossed.push(g.tile);
            }
        }
        assert!(crossed[1..].iter().map(|&t| t as u32).eq(planned));
        assert!(crossed.len() > 80);
        assert_eq!(g.trail[g.trail.len() - 1], start);
        assert!(
            g.melt_tail(&climate).is_empty(),
            "nothing melts in the cold"
        );

        let springs = g.springs(&at(0.6));
        assert!(springs.len() > g.springs(&at(0.4)).len());
        for spring in springs {
            let near = |&p: &Dir| Vec3::from(p).distance(spring) < g.size() + TILE_WIDTH;
            let along = g.trail.iter().position(near).unwrap() as f32 / g.trail.len() as f32;
            assert!(along > SPRINGS_FROM * 0.9, "{along}");
        }
        let melts = |g: &mut Glacier| {
            let long = g.trail.len();
            g.melt_tail(&at(0.7));
            long - g.trail.len()
        };
        let gone = melts(&mut g);
        g.trail.truncate(g.trail.len() / 2);
        let later = melts(&mut g);
        assert!(
            gone > later && later > 0,
            "the longer, the faster: {gone} {later}"
        );
        assert_ne!(g.trail[g.trail.len() - 1], start);
    }

    #[test]
    fn a_direct_route_keeps_to_the_straight_line_whatever_lies_there() {
        let mut game = Game::new(5);
        let tiles = game.planet.tiles;
        let g = game.me().clone();
        let start = tiles.centres[g.next_tile(tiles)];
        let side = g.pos.cross(g.heading);
        for (ahead, aside) in [(0.3, 0.0), (0.3, 0.1), (0.2, -0.3)] {
            let to = tiles.at((g.pos + g.heading * ahead + side * aside).normalize());
            // A wall of ice across the way.
            let middle = (start + tiles.centres[to]).normalize();
            for tile in tiles.within(middle, 15.0 * TILE_WIDTH) {
                game.planet.ice[tile] = Frost::new(9, 1);
            }
            let way = g.route(&game.planet, &at(0.1), to, true).unwrap();
            let line = start.cross(tiles.centres[to]).normalize();
            let off = way
                .iter()
                .map(|&t| tiles.centres[t as usize].dot(line).abs());
            let off = off.fold(0.0, f32::max) / TILE_WIDTH;
            println!("{} hexagons, at most {off:.2} off the line", way.len());
            assert!(off < 2.0);
        }
    }

    #[test]
    fn it_glides_straight_along_diagonal_routes() {
        let game = Game::new(5);
        let (planet, tiles) = (&game.planet, game.planet.tiles);
        let mut worst = 0.0_f32;
        for aside in [-1.0, -0.58, -0.3, 0.2, 0.58, 1.0] {
            let mut g = game.me().clone();
            let way = (g.heading + g.pos.cross(g.heading) * aside).normalize();
            let to = tiles.at((g.pos + way * 60.0 * TILE_WIDTH).normalize());
            g.course = g.route(planet, &at(0.1), to, true).unwrap().into();
            let mut headings = Vec::new();
            while g.course.len() > 3 {
                let before = g.heading;
                g.advance(planet, &at(0.1), DT);
                assert!(before.dot(g.heading) > 0.98, "no sudden turns");
                headings.push((g.course.len(), g.heading));
            }
            // Once it has turned into the line it hardly swings.
            let later = headings.iter().filter(|h| h.0 < 45);
            let line = Vec3::from(g.trail[0]) - Vec3::from(g.trail[115]);
            let swing = later.map(|h| h.1.angle_between(line)).fold(0.0, f32::max);
            println!("aside {aside}: swings {:.0} degrees", swing.to_degrees());
            worst = worst.max(swing);
        }
        assert!(worst.to_degrees() < 25.0);
    }

    #[test]
    fn meteorites_make_it_faster_for_a_while_or_wider() {
        let mut g = Game::new(1).me().clone();
        let before = g.cruise(&at(0.1));
        let mass = g.mass;
        g.take_rock(true, 10.0);
        g.mass = mass; // which slows it
        assert!((g.cruise(&at(0.1)) / before - FAST).abs() < 1e-3 && g.fast == 10.0 * ROCK_LASTS);
        g.mass = 300.0;
        let (widths, mass) = (g.widths(), g.mass);
        g.take_rock(false, 5.0);
        assert!(g.widths() > widths && g.mass > mass);
    }

    #[test]
    fn running_into_itself_cuts_off_the_tail_which_thaws_into_all_its_water() {
        let game = Game::new(1);
        let (mut g, mut planet) = (game.me().clone(), game.planet);
        (g.mass, g.water) = (20.0, 90.0);
        // A loop back to where it set out, and a stretch before that.
        let (start, east, north) = (g.pos, g.pos.cross(g.heading), g.heading);
        let place = |x: f32, y: f32| (start + (east * x + north * y) * TILE_WIDTH).normalize();
        let circle = |i: usize| {
            let angle = i as f32 * TRAIL_SPACING / (10.0 * TILE_WIDTH);
            place(10.0 * angle.cos(), 10.0 * angle.sin())
        };
        let around = (std::f32::consts::TAU * 10.0 * TILE_WIDTH / TRAIL_SPACING) as usize;
        g.trail = (0..around / 2).map(|i| circle(i).into()).collect();
        g.pos = g.trail[0].into();
        g.laid += g.trail.len() as u32;
        g.tile = planet.tiles.at(g.pos);
        g.settle(&mut planet);
        assert!(g.cut(&planet).is_none(), "half a loop does not touch");
        g.trail = (0..around * 3 / 2).map(|i| circle(i).into()).collect();
        g.laid += g.trail.len() as u32;
        g.settle(&mut planet);
        let whole = g.ice.len();
        let (mut dead, lost) = g.cut(&planet).expect("a whole loop does");
        assert!(g.ice.len() + dead.ice.len() == whole && g.ice.len() < whole);
        assert!(g.trail.len() <= around && g.trail.len() * 10 > around * 9);
        assert!((g.mass + lost - 20.0).abs() < 1e-4 && lost > 2.0 && lost < 5.0);
        let mut water = 0.0;
        while dead.points > 0 {
            planet.bare(dead.thaw(&at(0.1)));
            water += std::mem::take(&mut dead.thawed);
        }
        let left = planet.ice.iter().filter(|frost| frost.is_ice()).count();
        assert!(
            left >= g.ice.len() && dead.ice.is_empty(),
            "all of it is gone"
        );
        assert!((water + g.water - 90.0).abs() < 1e-6);
    }

    #[test]
    fn it_widens_without_limit_and_ever_more_slowly() {
        let mut g = Game::new(1).me().clone();
        let mut needed = |widths: usize| {
            g.mass = WIDER.0 * (widths as f32 - 1.0).powf(WIDER.1) * 1.001;
            assert_eq!(g.widths(), widths);
            g.mass
        };
        let masses = [2, 3, 4, 5, 40, 41].map(&mut needed);
        assert!(masses[2] - masses[1] > masses[1] - masses[0]);
        assert!(masses[5] - masses[4] > masses[3] - masses[2]);
        g.mass = -0.2; // burnt by magma
        assert!(g.widths() == 1 && g.growth() == 0.0);
    }
}

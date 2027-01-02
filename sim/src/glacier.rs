//! How a glacier moves, grows and follows a course. It is a head with two wings swept back from it, and
//! nothing else: the ice it leaves behind belongs to the planet, see `planet::Trail`.

use crate::climate::Climate;
use crate::pack::exact::powf;
use crate::params::food::{FAST, FILLING};
use crate::params::glacier::*;
use crate::planet::{Gift, Planet};
use crate::tiles::{TILE_WIDTH, TileHasher, Tiles};
use crate::{Name, START_MASS};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::hash::BuildHasherDefault;

/// With less mass than this, nothing is left.
const LEAST: f32 = 0.5;
/// How far each hexagon of a wing reaches to the side, in hexagons. Behind the head it reaches back half of one.
const ASIDE: f32 = 0.87;
/// Ticks after the last hexagon was taken off its wings until they even out again.
const HEALS: u32 = 90;
/// How many hexagons a rival's route goes out of its way to avoid one of magma.
const MAGMA_SHUN: f32 = 12.0;
/// Places to look at before giving up on finding a route.
const SEARCH_LIMIT: usize = 1_500_000;
/// The same for a rival, which then thinks again. A person's way is direct, and found much sooner.
const RIVAL_LIMIT: usize = 60_000;
/// The steepest a glacier climbs, in levels for each hexagon. It cuts its way into anything steeper.
const CLIMBS: f32 = 0.25;
/// How quickly the speed settles on its new value, per second.
const RESPONSE: f32 = 3.0;
/// Mass from the rock of a meteor, planet minutes that a fast one lasts, and hexagons on each wing from
/// the other kind: each for every hexagon of the radius of the crater.
const ROCK_MASS: f32 = 1.2;
const ROCK_LASTS: f32 = 0.15;
const ROCK_WIDENS: f32 = 0.04;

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
    /// Size and strength in one: the length of the wings follows from it.
    pub mass: f32,
    /// The hexagons it lies on, each with its place: 0 is the head, 1 the first of the left wing, -1 the
    /// first of the right one, and so on.
    pub cells: Vec<(i16, u32)>,
    /// What `cells` were last worked out for.
    shape: Shape,
    /// The places that a larger glacier has taken off it in the fight it is in, how long its wings were
    /// before, and the tick at which they even out.
    wound: Vec<i16>,
    whole: u16,
    heals: u32,
    /// Its place among the glaciers. Others may have had it before.
    pub slot: u8,
    /// How aggressive the computer plays it, from 0 to 1. See `rival::choose`. None for a person.
    pub aggression: Option<f32>,
    /// What it is called, if its person has said.
    pub name: Name,
    /// Another one absorbed it.
    pub absorbed: bool,
    /// Planet minutes left of the speed that a meteorite gave it.
    pub fast: f32,
    /// The same for the view of the whole globe.
    pub sight: f32,
    /// Every hexagon to cross after the next one, in order.
    pub course: VecDeque<u32>,
    /// The hexagons it crossed last, the latest first.
    passed: VecDeque<u32>,
    /// The tile being crossed, the one before it, and the way it will be left.
    pub tile: usize,
    from: usize,
    steer: Steer,
    /// How far the outer wing has swung round to that way, 0..1. It stays on the tile until that is done.
    swing: f32,
    /// How many hexagons of the left wing and of the right one lie as they do on a straight course. Those
    /// further out still wait where they were before a turn to their side, until the head has gone far enough.
    settled: [u16; 2],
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

/// Whatever moves the wings: the tile and the one before, their length, how many hexagons their tips have
/// swung, and how many are missing.
type Shape = (u32, u32, u16, u16, u16);

impl Glacier {
    /// Permafrost about to cross `tile`, having come from its neighbour `from`.
    pub fn new(tiles: &Tiles, from: usize, tile: usize, slot: u8) -> Self {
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
            cells: Vec::new(),
            shape: Shape::default(),
            wound: Vec::new(),
            whole: 0,
            heals: 0,
            slot,
            fast: 0.0,
            sight: 0.0,
            aggression: None,
            name: Name::default(),
            absorbed: false,
            course: VecDeque::new(),
            passed: VecDeque::new(),
            tile,
            from,
            steer: WAYS
                .into_iter()
                .find(open)
                .expect("pentagons are far apart"),
            swing: 0.0,
            settled: [u16::MAX; 2],
            // It sets out at whatever height the ground has.
            bed: (f32::INFINITY, from),
            progress: 0.0,
        };
        glacier.leaves = glacier.way_out(tiles);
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
        self.passed.push_front(self.tile as u32);
        self.passed.truncate(self.sole_steps() + 1);
        self.swing = 0.0;
        // The inner wing now waits, and the outer one is where it should be.
        match self.steer {
            Steer::Left => self.settled = [0, u16::MAX],
            Steer::Straight => {}
            Steer::Right => self.settled = [u16::MAX, 0],
        }
        self.settled = self.settled.map(|settled| settled.saturating_add(1));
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
    /// whatever lies there. Otherwise it is the quickest, around magma, hills and open sea. Both allow for the
    /// time that a wing takes to swing round at each turn, so wide ones go straight for longer. None if there
    /// is no way, or it is too far to find.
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
        // In hexagons that it could have gone meanwhile.
        let turning = self.level() as f32 / SWINGS;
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
                let turns = if steer == Steer::Straight {
                    0.0
                } else {
                    turning
                };
                let cost = cost
                    + turns
                    + if direct {
                        // Many ways are equally short. This picks the one along the line, unless that
                        // takes many turns.
                        let off = tiles.centres[next].dot(line).abs() / TILE_WIDTH;
                        steps + 0.05 * off / (1.0 + turning * turning)
                    } else {
                        let magma = planet.is_molten(climate, next) as u8 as f32 * MAGMA_SHUN;
                        steps / pace(planet, climate, tile, next) + magma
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

    // ---- Its shape

    /// Hexagons on each wing, which is how big it is: 0 is only a head. There is no limit, but each takes
    /// more mass than the last.
    pub fn level(&self) -> usize {
        self.spread() as usize
    }

    /// Hexagons from tip to tip.
    pub fn widths(&self) -> usize {
        1 + 2 * self.level()
    }

    /// How far it is toward the next level, from 0 to 1.
    pub fn growth(&self) -> f32 {
        self.spread().fract()
    }

    fn spread(&self) -> f32 {
        // Magma can burn away more than was left.
        powf(self.mass.max(0.0) / WIDER.0, 1.0 / WIDER.1)
    }

    /// Half the distance from tip to tip.
    pub fn size(&self) -> f32 {
        (self.level() as f32 + 0.5) * ASIDE * TILE_WIDTH
    }

    /// Makes its wings this long, as when it comes from another planet.
    pub fn arrive(&mut self, level: f32) {
        self.mass = START_MASS.max(mass_of(level));
    }

    /// Adds this many hexagons to each wing.
    pub fn widen(&mut self, hexagons: f32) {
        self.mass = mass_of(self.spread() + hexagons);
    }

    /// Takes a meteorite, from a crater of this radius in hexagons.
    pub fn take_rock(&mut self, gift: Gift, radius: f32) {
        self.mass += ROCK_MASS * radius;
        match gift {
            Gift::Width => self.widen(1.0 + ROCK_WIDENS * radius),
            Gift::Speed => self.fast = self.fast.max(ROCK_LASTS * radius),
            Gift::Sight => self.sight = self.sight.max(ROCK_LASTS * radius),
        }
    }

    /// Eats this much. The wider it is the less it makes of it.
    pub fn gain(&mut self, mass: f32) {
        let full = self.widths() as f32 / FILLING;
        self.mass += mass / (1.0 + full * full);
    }

    /// The hexagons from the head along both wings, each with its place. A wing leads back from the head at
    /// 120 degrees to the way it goes, so that each of its hexagons sweeps a row of its own.
    ///
    /// In a turn only the outer wing swings, as the straightest line between where it was and where it will
    /// be. The inner one stands still, which leaves it ahead of the head. As the head moves on, one hexagon
    /// after the other falls into line without ever having moved back. Only when a second turn to the same side
    /// follows at once do those that still wait have to make way.
    fn wings(&self, tiles: &Tiles, long: usize) -> Vec<(i16, u32)> {
        let mut cells = vec![(0, self.tile as u32)];
        // One more place in the ring of a tile is 60 degrees to the left.
        let ahead = tiles.place(self.tile, self.from) as usize + 3;
        let (turn, inner) = match self.steer {
            Steer::Left => (1, Some(1)),
            Steer::Straight => (0, None),
            Steer::Right => (5, Some(-1)),
        };
        for (side, lies, waits) in [(1, 2, 1), (-1, 4, 5)] {
            let settled = self.settled[(side < 0) as usize] as usize;
            let (mut before, mut tile, mut ahead) = (self.from, self.tile, ahead);
            // Of those that swing, which on the inner side are only the ones that still wait.
            let mut swinging = 0;
            for k in 1..=long {
                let mut way = if k <= settled { lies } else { waits };
                if (k <= settled) != (inner == Some(side)) {
                    let swung = |k: usize| (k as f32 * self.swing).round() as usize;
                    swinging += 1;
                    if swung(swinging) > swung(swinging - 1) {
                        way += turn;
                    }
                }
                let next = if tiles.is_peak(tile) {
                    tiles.exit(before, tile, Steer::Straight)
                } else {
                    tiles.way(tile, ((ahead + way) % 6) as u8)
                };
                // The same way as before, as seen from there.
                ahead = tiles.place(next, tile) as usize + 3 + 12 - way;
                (before, tile) = (tile, next);
                if !tiles.is_peak(tile) {
                    cells.push((side * k as i16, tile as u32));
                }
            }
        }
        cells
    }

    /// How many hexagons the furthest tip has to go in the turn it is in.
    fn to_swing(&self) -> usize {
        let long = self.level();
        let settled = self.settled.map(|settled| long.min(settled as usize));
        match self.steer {
            Steer::Left => settled[1].max(long - settled[0]),
            Steer::Straight => 0,
            Steer::Right => settled[0].max(long - settled[1]),
        }
    }

    /// Works out `cells` again if anything has moved them. Tells whether it did.
    pub fn reshape(&mut self, tiles: &Tiles, tick: u32) -> bool {
        if tick >= self.heals {
            self.wound.clear();
        }
        let long = if self.wound.is_empty() {
            self.level()
        } else {
            self.whole as usize
        };
        let swung = (self.swing * long as f32).round() as u16;
        let missing = self.wound.len() as u16;
        let shape = (
            self.tile as u32,
            self.from as u32,
            long as u16,
            swung,
            missing,
        );
        if shape == self.shape {
            return false;
        }
        self.shape = shape;
        self.cells = self.wings(tiles, long);
        // The head itself always is somewhere.
        self.cells
            .retain(|(place, _)| *place == 0 || !self.wound.contains(place));
        true
    }

    pub fn covers(&self, tile: u32) -> bool {
        self.cells.iter().any(|&(_, t)| t == tile)
    }

    /// Whether anything of it lies on a hexagon or right beside it.
    pub fn touches(&self, tiles: &Tiles, tile: u32) -> bool {
        let far = self.size() * 1.5 + 3.0 * TILE_WIDTH;
        let near = tiles.centres[tile as usize].distance(self.pos) < far;
        near && (self.covers(tile) || tiles.ring(tile as usize).any(|t| self.covers(t as u32)))
    }

    /// Loses every hexagon that lies under a larger glacier. Each that is gone counts, even the head: the
    /// rest evens out into two shorter wings, and if nothing is left the glacier is absorbed. Returns how many
    /// it lost.
    pub fn lose_to(&mut self, larger: &Glacier, tick: u32) -> usize {
        let known = &self.wound;
        let hit = self
            .cells
            .iter()
            .filter(|(place, tile)| larger.covers(*tile) && !known.contains(place));
        let hit: Vec<i16> = hit.map(|&(place, _)| place).collect();
        if hit.is_empty() {
            return 0;
        }
        if self.wound.is_empty() {
            self.whole = self.level() as u16;
        }
        self.heals = tick + HEALS;
        self.wound.extend(&hit);
        let left = self.whole as f32 - 0.5 * self.wound.len() as f32;
        if left < 0.0 {
            self.absorbed = true;
            self.mass = 0.0;
        } else {
            self.mass = self.mass.min(START_MASS.max(mass_of(left)));
        }
        hit.len()
    }

    // ---- The ground under it

    /// How many hexagons behind the head all of it has passed.
    fn sole_steps(&self) -> usize {
        self.level() * 3 / 2 + 2
    }

    /// Where all of it has just passed, which is where it cuts into the ground.
    pub fn sole(&self) -> Option<usize> {
        let swings = self.swing > 0.0 && self.swing < 1.0;
        let place = self.passed.get(self.sole_steps()).map(|&t| t as usize);
        place.filter(|_| !swings)
    }

    /// Cuts into ground that rises too steeply, under it and just ahead of the head, rather than climb it.
    pub fn dig(&mut self, planet: &mut Planet) {
        let climbs = CLIMBS * planet.rugged();
        if self.bed.1 != self.tile {
            let surface = planet.height(self.tile) + planet.depth(self.tile);
            self.bed = (surface.min(self.bed.0 + climbs), self.tile);
        }
        let tiles = planet.tiles;
        let ahead = tiles.within(self.pos, 1.5 * TILE_WIDTH);
        let under = self.cells.iter().map(|&(_, tile)| tile as usize);
        for tile in under.chain(ahead) {
            let away = tiles.centres[tile].distance(tiles.centres[self.tile]) / TILE_WIDTH;
            planet.dig(tile, self.bed.0 + climbs * away);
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

    /// One turn of melting. Once too little is left, the glacier `has_melted`.
    pub fn melt(&mut self, climate: &Climate) {
        let heat = climate.thaw() * (1.0 - self.pos.y * self.pos.y);
        self.mass -= (self.mass * MELTS.0 + MELTS.1) * heat;
    }

    pub fn has_melted(&self) -> bool {
        self.mass < LEAST
    }

    // ---- Moving

    /// Moves along a curve through the current tile, and on into the next ones. Before it leaves a tile
    /// another way than it came it waits there until its outer wing has swung round.
    pub fn advance(&mut self, planet: &Planet, climate: &Climate, dt: f32) {
        let tiles = planet.tiles;
        if self.steer != Steer::Straight && self.swing < 1.0 {
            let far = self.to_swing() as f32 * TILE_WIDTH;
            self.swing = (self.swing + SWINGS * self.cruise(climate) * dt / far).min(1.0);
            if self.swing < 1.0 {
                return;
            }
        }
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
    }
}

/// The mass of a glacier whose wings are this long.
fn mass_of(level: f32) -> f32 {
    // A little over, or rounding could leave it one hexagon shorter.
    1.0001 * WIDER.0 * powf(level.max(0.0), WIDER.1)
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
            g.mass = mass;
            g.pos = Vec3::new((1.0 - y * y).sqrt(), y, 0.0);
            g.melt(&at(heat));
            (mass - g.mass) / mass
        };
        assert_eq!(lost(20.0, 0.0, 0.3), 0.0);
        assert!(lost(20.0, 0.0, 0.7) > 3.0 * lost(20.0, 0.0, 0.45));
        assert!(lost(20.0, 0.0, 0.7) > 3.0 * lost(20.0, 0.95, 0.7));
        assert!(lost(3.0, 0.0, 0.7) > 1.5 * lost(300.0, 0.0, 0.7));
    }

    #[test]
    fn routes_are_followed_exactly() {
        let game = Game::new(5);
        let mut g = game.me().clone();
        let planet = game.planet;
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
                game.planet.freeze(9, tile);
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
            let from = g.tile;
            let mut headings = Vec::new();
            while g.course.len() > 3 {
                let before = g.heading;
                g.advance(planet, &at(0.1), DT);
                assert!(before.dot(g.heading) > 0.98, "no sudden turns");
                headings.push((g.course.len(), g.heading));
            }
            // Once it has turned into the line it hardly swings.
            let later = headings.iter().filter(|h| h.0 < 45);
            let line = g.pos - planet.tiles.centres[from];
            let swing = later.map(|h| h.1.angle_between(line)).fold(0.0, f32::max);
            println!("aside {aside}: swings {:.0} degrees", swing.to_degrees());
            worst = worst.max(swing);
        }
        assert!(worst.to_degrees() < 25.0);
    }

    #[test]
    fn meteorites_give_speed_width_or_sight() {
        let mut g = Game::new(1).me().clone();
        let before = g.cruise(&at(0.1));
        let mass = g.mass;
        g.take_rock(Gift::Speed, 10.0);
        g.mass = mass; // which slows it
        assert!((g.cruise(&at(0.1)) / before - FAST).abs() < 1e-3 && g.fast == 10.0 * ROCK_LASTS);
        g.mass = 300.0;
        let (widths, mass) = (g.widths(), g.mass);
        g.take_rock(Gift::Width, 5.0);
        assert!(g.widths() > widths && g.mass > mass && g.sight == 0.0);
        g.take_rock(Gift::Sight, 5.0);
        assert_eq!(g.sight, 5.0 * ROCK_LASTS);
    }

    #[test]
    fn it_is_a_head_with_two_wings_that_sweep_a_row_each() {
        let game = Game::new(5);
        let (planet, tiles) = (&game.planet, game.planet.tiles);
        let mut g = game.me().clone();
        g.arrive(6.0);
        assert!(g.reshape(tiles, 0) && !g.reshape(tiles, 0));
        assert_eq!((g.level(), g.widths(), g.cells.len()), (6, 13, 13));
        for &(place, tile) in &g.cells {
            let off = (tiles.centres[tile as usize] - tiles.centres[g.tile]) / TILE_WIDTH;
            let (back, left) = (-off.dot(g.heading), off.dot(g.pos.cross(g.heading)));
            let (k, side) = (place.abs() as f32, place.signum() as f32);
            assert!(
                (back - 0.5 * k).abs() < 0.12 * k + 0.1,
                "{place} is {back} back"
            );
            assert!((left - 0.87 * k * side).abs() < 0.12 * k + 0.1);
        }
        // Straight on every step covers only new ground, without a gap.
        let mut seen: Vec<u32> = g.cells.iter().map(|c| c.1).collect();
        for _ in 0..5 {
            let tile = g.tile;
            while g.tile == tile {
                g.advance(planet, &at(0.1), DT);
            }
            g.reshape(tiles, 0);
            assert!(g.cells.iter().all(|c| !seen.contains(&c.1)));
            for &(place, tile) in &g.cells {
                let behind = tiles
                    .ring(tile as usize)
                    .filter(|&t| seen.contains(&(t as u32)));
                assert!(behind.count() > (place != 0) as usize);
            }
            seen.extend(g.cells.iter().map(|c| c.1));
        }
    }

    #[test]
    fn it_waits_for_its_wings_when_it_turns_and_longer_the_longer_they_are() {
        let game = Game::new(5);
        let (planet, tiles) = (&game.planet, game.planet.tiles);
        let crosses = |level: f32, steer: Steer| {
            let mut g = game.me().clone();
            g.arrive(level);
            g.steer = steer;
            g.speed = g.cruise(&at(0.1));
            g.leaves = g.way_out(tiles);
            let (tile, mut ticks) = (g.tile, 0);
            let inner = if steer == Steer::Left { 1 } else { -1 };
            g.reshape(tiles, 0);
            let mut before = g.cells.clone();
            while g.tile == tile {
                if g.swing > 0.0 && g.swing < 1.0 {
                    assert_eq!(g.progress, 0.0, "the head waits");
                }
                if g.reshape(tiles, 0) {
                    assert_eq!(g.cells.len(), 1 + 2 * level as usize, "in one piece");
                    for pair in g.cells.windows(2).filter(|p| p[1].0 != -1) {
                        assert!(
                            tiles
                                .ring(pair[0].1 as usize)
                                .any(|t| t as u32 == pair[1].1)
                        );
                    }
                    if steer != Steer::Straight {
                        let mut both = before.iter().zip(&g.cells);
                        assert!(
                            both.all(|(a, b)| a.0 * inner < 0 || a == b),
                            "the inner one stays"
                        );
                    }
                    before.clone_from(&g.cells);
                }
                g.advance(planet, &at(0.1), DT);
                ticks += 1;
            }
            // From then on every hexagon goes one step or none, and in the end they all lie as ever.
            let beside = |a: u32, b: u32| tiles.ring(a as usize).any(|t| t as u32 == b);
            for step in 0..=level as i16 {
                g.reshape(tiles, 0);
                for (a, b) in before.iter().zip(&g.cells) {
                    let waits = steer != Steer::Straight && a.0 * inner > step;
                    assert!(if waits { a.1 == b.1 } else { beside(a.1, b.1) });
                }
                before.clone_from(&g.cells);
                let tile = g.tile;
                while g.tile == tile {
                    g.advance(planet, &at(0.1), DT);
                }
            }
            g.reshape(tiles, 0);
            let after = std::mem::replace(&mut g.settled, [u16::MAX; 2]);
            assert_eq!(g.cells, g.wings(tiles, level as usize), "{after:?}");
            ticks
        };
        let straight = [0.0, 4.0, 12.0].map(|level| crosses(level, Steer::Straight));
        for turn in [Steer::Left, Steer::Right] {
            let turns = [0.0, 4.0, 12.0].map(|level| crosses(level, turn));
            println!("{straight:?} ticks straight on, {turns:?} with a turn");
            assert!(turns[0] <= straight[0] + 3);
            assert!(turns[1] > 2 * straight[1] && turns[2] > 2 * turns[1]);
        }
    }

    #[test]
    fn big_ones_plan_few_turns() {
        let game = Game::new(5);
        let tiles = game.planet.tiles;
        let mut g = game.me().clone();
        let to = tiles.at((g.pos + (g.heading + 0.6 * g.pos.cross(g.heading)) * 0.3).normalize());
        let mut turns = |level: f32| {
            g.arrive(level);
            let clock = std::time::Instant::now();
            let way = g.route(&game.planet, &at(0.1), to, true).unwrap();
            let (mut from, mut tile) = g.at_end(tiles);
            let mut turns = 0;
            for &next in &way {
                let steer = tiles.steer_to(from, tile, next as usize);
                turns += (steer != Some(Steer::Straight)) as usize;
                (from, tile) = (tile, next as usize);
            }
            println!(
                "{level}: {turns} turns in {} hexagons, {:?}",
                way.len(),
                clock.elapsed()
            );
            turns
        };
        assert!(turns(0.0) > 10 && turns(8.0) <= 3 && turns(40.0) <= 3);
    }

    #[test]
    fn it_grows_without_limit_and_ever_more_slowly() {
        let mut g = Game::new(1).me().clone();
        let mut needed = |level: usize| {
            g.arrive(level as f32);
            assert_eq!(g.level(), level);
            g.mass
        };
        let masses = [1, 2, 3, 4, 40, 41].map(&mut needed);
        assert!(masses[2] - masses[1] > masses[1] - masses[0]);
        assert!(masses[5] - masses[4] > masses[3] - masses[2]);
        g.mass = -0.2; // burnt by magma
        assert!(g.level() == 0 && g.growth() == 0.0);
    }
}

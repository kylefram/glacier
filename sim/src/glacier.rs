//! How a glacier moves, grows and follows a course. It begins as a bit of permafrost.

use crate::climate::Climate;
use crate::life::Prize;
use crate::params::glacier;
use crate::params::glacier::*;
use crate::params::planet::LEDGES;
use crate::planet::Planet;
use crate::tiles::{TILE_WIDTH, TileHasher, Tiles};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::hash::BuildHasherDefault;

// Lengths, which params.csv has in hexagon widths.
const TRAIL_SPACING: f32 = glacier::TRAIL_SPACING * TILE_WIDTH;
const SPEED_RANGE: (f32, f32) = (
    glacier::SPEED_RANGE.0 * TILE_WIDTH,
    glacier::SPEED_RANGE.1 * TILE_WIDTH,
);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Steer {
    Left,
    Straight,
    Right,
}

/// What happened when one glacier's head reached another glacier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Meeting {
    Missed,
    /// Head-on, and this glacier was stronger: it has absorbed the other, which is gone.
    Absorbed,
    /// Head-on, and this glacier was weaker: it is gone.
    WasAbsorbed,
    TookTail,
}

/// Distances are in planet radii, so speed is planet radii per game second.
#[derive(Clone, Serialize, Deserialize)]
pub struct Glacier {
    /// Unit direction from the planet's centre.
    pub pos: Vec3,
    /// Unit direction of travel, always at right angles to `pos`.
    pub heading: Vec3,
    /// Current speed, after turning and slope.
    pub speed: f32,
    pub top_speed: f32,
    /// The head is in open sea, which slows it and stunts its growth.
    pub in_sea: bool,
    /// Hexagons to cross between turns. Drops nudge it by fractions; `turn_gap` rounds it.
    pub turn_wait: f32,
    /// Size and strength in one: width and erosion follow from it.
    pub mass: f32,
    /// Where the body lies behind the head, newest point first. It stays where it was laid: only
    /// its far end draws back, as that melts.
    pub trail: VecDeque<Vec3>,
    /// How many points have ever been laid, which tells the ones still there apart.
    pub laid: u32,
    /// Length melted off the tail, not yet enough for a whole point.
    tail_melt: f32,
    /// The tile being crossed, the one before it, and the way it will be left.
    pub tile: usize,
    from: usize,
    steer: Steer,
    /// How far across the tile, 0..1.
    progress: f32,
    /// Hexagons still to cross before the next turn.
    cooldown: u32,
    /// What the player asked for, kept until it can be done.
    pub queued: Option<Steer>,
}

impl Glacier {
    /// A bit of permafrost about to cross `tile`, having come from its neighbour `from`.
    pub fn new(tiles: &Tiles, from: usize, tile: usize) -> Self {
        let pos = tiles.edge(from, tile);
        let ways = [Steer::Straight, Steer::Left, Steer::Right];
        let open = |&steer: &Steer| !tiles.is_peak(tiles.exit(from, tile, steer));
        Self {
            pos,
            heading: tiles.centres[tile].reject_from_normalized(pos).normalize(),
            speed: 0.0,
            top_speed: START_SPEED * TILE_WIDTH,
            in_sea: false,
            turn_wait: START_TURN_WAIT,
            mass: 1.0,
            trail: VecDeque::new(),
            laid: 0,
            tail_melt: 0.0,
            tile,
            from,
            steer: ways.into_iter().find(open).expect("peaks are far apart"),
            progress: 0.0,
            cooldown: 0,
            queued: None,
        }
    }

    /// Whole straight hexagons needed between turns.
    pub fn turn_gap(&self) -> u32 {
        self.turn_wait.round() as u32
    }

    /// The tile that comes after the current one.
    pub fn next_tile(&self, tiles: &Tiles) -> usize {
        tiles.exit(self.from, self.tile, self.steer)
    }

    /// How this glacier will leave the next tile, as things stand.
    pub fn next_steer(&self, planet: &Planet, course: &VecDeque<usize>) -> Steer {
        let next = self.next_tile(planet.tiles);
        // Turns were checked when the course was picked, so a drop on the way cannot spoil it.
        if let Some(&to) = course.front()
            && let Some(steer) = planet.tiles.steer_to(self.tile, next, to)
        {
            return steer;
        }
        // If the way asked for is shut go straight, and if a peak stands ahead go left.
        let wanted = self.queued.unwrap_or(Steer::Straight);
        let can_turn = self.cooldown.min(self.turn_gap()) == 0;
        let ways = planet.ways(self.tile, next, can_turn);
        [wanted, Steer::Straight, Steer::Left]
            .into_iter()
            .find(|steer| ways.contains(steer))
            .unwrap_or(Steer::Right)
    }

    /// Hexagons to cross before turning again, after leaving one with `steer`.
    fn wait_after(&self, steer: Steer, cooldown: u32) -> u32 {
        if steer == Steer::Straight {
            cooldown.saturating_sub(1)
        } else {
            self.turn_gap()
        }
    }

    fn enter_next_tile(&mut self, planet: &Planet, course: &mut VecDeque<usize>) {
        let steer = self.next_steer(planet, course);
        (self.from, self.tile) = (self.tile, self.next_tile(planet.tiles));
        self.steer = steer;
        self.cooldown = self.wait_after(steer, self.cooldown);
        if self.queued == Some(steer) {
            self.queued = None;
        }
        course.pop_front(); // now the next tile
    }

    /// How it will stand at the end of the course: the last two hexagons, and the wait before it can
    /// turn. A course is every hexagon to cross after the next one, in order.
    fn at_end(&self, tiles: &Tiles, course: &VecDeque<usize>) -> (usize, usize, u32) {
        let (mut from, mut tile) = (self.tile, self.next_tile(tiles));
        let mut cooldown = self.cooldown.min(self.turn_gap());
        for &to in course {
            let steer = tiles.steer_to(from, tile, to).unwrap_or(Steer::Straight);
            cooldown = self.wait_after(steer, cooldown);
            (from, tile) = (tile, to);
        }
        (from, tile, cooldown)
    }

    /// The straight lines that could be added to the end of the course.
    pub fn rays(&self, planet: &Planet, course: &VecDeque<usize>) -> Vec<Vec<usize>> {
        let (from, tile, cooldown) = self.at_end(planet.tiles, course);
        planet.rays(from, tile, cooldown == 0)
    }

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

    /// Points along the body, about three hexagons apart.
    pub fn body(&self) -> impl Iterator<Item = Vec3> {
        let step = (3.0 * TILE_WIDTH / TRAIL_SPACING) as usize;
        std::iter::once(self.pos).chain(
            self.trail
                .iter()
                .step_by(step)
                .chain(self.trail.back())
                .copied(),
        )
    }

    /// The tiles the head clears of drops and life: those it covers and those it brushes past.
    pub fn swept(&self, tiles: &Tiles) -> Vec<usize> {
        let mut swept = tiles.within(self.shoulder(), self.size() + 0.7 * TILE_WIDTH);
        if !swept.contains(&self.tile) {
            swept.push(self.tile);
        }
        swept
    }

    /// Melts away one hexagon of width. Returns false if that was the last.
    pub fn melt(&mut self) -> bool {
        let widths = self.widths();
        if widths < 2 {
            return false;
        }
        let entry = |widths: usize| (WIDER_AT * (widths as f32 - 1.0).powf(WIDER_CURVE)).max(1.0);
        let lost = entry(widths) - entry(widths - 1);
        // Never quite enough left to stay as wide, however far it had grown toward the next step.
        self.mass = (self.mass - lost).min(entry(widths) * 0.99);
        true
    }

    /// Wears down the ground under the widest part of the head.
    pub fn erode(&self, planet: &mut Planet, dt: f32) {
        // The ground gives way under the body, not under the nose, or the head would always be
        // climbing out of its own ditch.
        let behind = self.brush() + (LEDGES.0 + 1.0) * TILE_WIDTH;
        if let Some(&at) = self.trail.get((behind / TRAIL_SPACING) as usize) {
            planet.erode(at, self.brush(), self.speed, self.mass, dt);
        }
    }

    /// One turn of melting where the planet is this warm. Returns the water that runs off. Once
    /// too little is left, the glacier `has_melted`.
    pub fn thaw(&mut self, warmth: f32) -> f32 {
        let rate = ((warmth - THAW_WARMTH.0) / THAW_WARMTH.1).clamp(THAW_RATE.0, THAW_RATE.1);
        // Snow and ice hold in deep cold.
        let surface =
            SURFACE_THAW * ((warmth - SURFACE_WARMTH) / THAW_WARMTH.1).clamp(0.0, THAW_RATE.1);
        self.mass = (self.mass * (1.0 - THAW * rate) - surface).max(0.0);
        RUNOFF * self.widths() as f32 * rate
    }

    /// One turn of melting at the far end of the body, where it is this warm. That gains on the melting
    /// of the rest as it gets warmer. Slim glaciers melt back sooner. Returns the water that runs off.
    pub fn thaw_tail(&mut self, warmth: f32) -> f32 {
        let rate = ((warmth - THAW_WARMTH.0) / THAW_WARMTH.1).max(0.0);
        let rate = rate.powf(TAIL_CURVE).min(TAIL_FASTEST);
        let widths = self.widths() as f32;
        let hexagons = (TAIL_THAW * rate / widths).min(self.length() / TILE_WIDTH);
        self.tail_melt += hexagons * TILE_WIDTH / TRAIL_SPACING;
        let points = self.tail_melt as usize;
        self.tail_melt -= points as f32;
        self.trail.truncate(self.trail.len().saturating_sub(points));
        TAIL_WATER * hexagons * widths
    }

    /// Heat has left too little of it.
    pub fn has_melted(&self) -> bool {
        self.mass < LEAST
    }

    /// Unit direction out behind the tail.
    pub fn backward(&self) -> Vec3 {
        let tail = self.tail();
        // A few points on, where the body has a clear direction.
        let ahead = self.trail.iter().rev().nth(8).unwrap_or(&self.pos);
        let back = (tail - ahead).reject_from_normalized(tail);
        back.try_normalize().unwrap_or(-self.heading)
    }

    /// Where the body ends.
    pub fn tail(&self) -> Vec3 {
        self.trail.back().copied().unwrap_or(self.pos)
    }

    /// How a rise or fall of this many levels to the next hexagon changes its speed.
    fn slope_effect(&self, rise: f32) -> f32 {
        if rise > 0.0 {
            let relief = (1.0 - CLIMB_RELIEF).powi(self.widths() as i32 - 1);
            1.0 / (1.0 + CLIMB_EFFECT * relief * rise)
        } else {
            (1.0 - DESCENT_EFFECT * rise).min(FASTEST_DESCENT)
        }
    }

    /// Length of the body behind the head. Permafrost has none.
    pub fn length(&self) -> f32 {
        self.trail.len() as f32 * TRAIL_SPACING
    }

    /// Settles what happens where this glacier's head touches `other`. Head to head, the stronger
    /// absorbs the other, whichever moved; the caller must remove it. Anywhere behind that, the
    /// tail is cut off, but only by a glacier at least as wide: a slim one cannot bite through.
    pub fn meet(&mut self, other: &mut Glacier) -> Meeting {
        let heads = self.pos.distance(other.pos);
        if heads > other.length() + self.size() + other.size() + TILE_WIDTH {
            return Meeting::Missed;
        }
        // The closest point of the other's body, as (gap, distance behind its head).
        let mut nearest = (heads, 0.0);
        let mut behind = other.trail.front().map_or(0.0, |p| p.distance(other.pos));
        for point in &other.trail {
            let gap = self.pos.distance(*point);
            if gap < nearest.0 {
                nearest = (gap, behind);
            }
            behind += TRAIL_SPACING;
        }
        let (gap, behind) = nearest;
        // The whole triangle at the front counts as the head, and never much more than that: bodies
        // can reach halfway around the planet.
        let triangle = other.size() * 3.0_f32.sqrt();
        let head = (other.length() * HEAD).clamp(triangle, triangle * HEAD_MOST);
        if behind <= head {
            return if gap > self.size() + other.size() {
                Meeting::Missed
            } else if self.mass >= other.mass {
                self.mass += other.mass;
                Meeting::Absorbed
            } else {
                other.mass += self.mass;
                Meeting::WasAbsorbed
            };
        }
        // Most of the mass lies toward the head, so a cut hurts but never cripples.
        let severed = CUT_MOST * other.mass * (1.0 - behind / other.length()).max(0.0);
        // The tip has to reach into the other's side. Passing alongside does nothing.
        let crossing = gap < other.size().max(0.5 * TILE_WIDTH);
        if !crossing || self.widths() < other.widths() || severed < CUT_LEAST * other.mass {
            return Meeting::Missed;
        }
        other.mass -= severed;
        other.trail.truncate((behind / TRAIL_SPACING) as usize);
        self.mass += severed;
        Meeting::TookTail
    }

    /// Its top speed at the width it has now: wide ones are slower.
    pub fn cruise(&self) -> f32 {
        self.top_speed * (self.widths() as f32).powf(-HEFT)
    }

    /// Radius of the ground it wears down.
    pub fn brush(&self) -> f32 {
        self.size() + 0.2 * TILE_WIDTH
    }

    /// Speed and agility in one number, to judge whether a drop helps.
    fn worth(&self) -> f32 {
        self.top_speed / (1.0 + self.turn_wait)
    }

    pub fn absorb(&mut self, prize: Prize, power: f32) {
        let effect = prize.effect(power);
        let speed = (self.top_speed * effect.speed).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
        let wait = (self.turn_wait + effect.turn_wait).clamp(TURN_WAIT_RANGE.0, TURN_WAIT_RANGE.1);
        // Pickups are always a net gain: once a limit eats the benefit, skip the cost too.
        if speed / (1.0 + wait) >= self.worth() {
            (self.top_speed, self.turn_wait) = (speed, wait);
        }
        self.mass += effect.mass * if self.in_sea { SEA_GROWTH } else { 1.0 };
    }

    /// The quickest way on from the end of the course to a hexagon: around peaks, steep climbs and open sea where that
    /// saves time. It crosses magma only if the glacier can spare a hexagon of width and the way
    /// around is long. None if there is no way, or it is too far to find.
    pub fn route(
        &self,
        planet: &Planet,
        climate: &Climate,
        course: &VecDeque<usize>,
        to: usize,
    ) -> Option<Vec<usize>> {
        let tiles = planet.tiles;
        // A place on the way: a hexagon, the side it was entered by, and the wait before a turn.
        let key = |from: usize, tile: usize, wait: u32| {
            let side = tiles.neighbours[tile].iter().position(|&t| t == from);
            (tile * 6 + side.expect("side by side")) * 4 + wait as usize
        };
        // The least it could still take, in level straight hexagons. Going down saves time.
        let left = |tile: usize| {
            let steps = tiles.centres[tile].distance(tiles.centres[to]) / TILE_WIDTH;
            let saved = DESCENT_EFFECT * planet.slope(to, tile).max(0.0);
            (steps - saved).max(steps / FASTEST_DESCENT)
        };
        let rank = |cost: f32, tile: usize| Reverse(((cost + left(tile)) * 1000.0) as u64);
        let (from, tile, wait) = self.at_end(tiles, course);
        // For each place reached: the time it took, and the place before.
        let mut reached: HashMap<usize, (f32, usize), BuildHasherDefault<TileHasher>> =
            HashMap::default();
        let start = key(from, tile, wait);
        reached.insert(start, (0.0, start));
        let mut open = BinaryHeap::from([(rank(0.0, tile), start)]);
        let mut done = HashSet::<usize, BuildHasherDefault<TileHasher>>::default();
        while let Some((_, place)) = open.pop() {
            let (tile, wait) = (place / 24, (place % 4) as u32);
            if tile == to {
                let mut course = Vec::new();
                let mut at = place;
                while at != start {
                    course.push(at / 24);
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
            let (cost, from) = (reached[&place].0, tiles.neighbours[tile][place / 4 % 6]);
            let sea = if planet.is_sea(climate, tile) {
                SEA_SPEED
            } else {
                1.0
            };
            for steer in planet.ways(from, tile, wait == 0) {
                let next = tiles.exit(from, tile, steer);
                let turning = if steer == Steer::Straight {
                    1.0
                } else {
                    TURNING_SPEED
                };
                let speed = self.slope_effect(planet.slope(tile, next)) * sea * turning;
                let steps = tiles.centres[tile].distance(tiles.centres[next]) / TILE_WIDTH;
                let magma = match planet.magma[next] > 0.0 {
                    true if self.widths() < 2 => continue,
                    true => MAGMA_DETOUR,
                    false => 0.0,
                };
                let cost = cost + steps / speed + magma;
                let there = key(tile, next, self.wait_after(steer, wait));
                if reached.get(&there).is_none_or(|known| cost < known.0) {
                    reached.insert(there, (cost, place));
                    open.push((rank(cost, next), there));
                }
            }
        }
        None
    }

    /// Moves along a curve through the current tile, and on into the next ones.
    pub fn advance(&mut self, planet: &Planet, course: &mut VecDeque<usize>, dt: f32) {
        let tiles = planet.tiles;
        let next = self.next_tile(tiles);
        let slope = self.slope_effect(planet.slope(self.tile, next));
        let drag = if self.steer == Steer::Straight {
            1.0
        } else {
            1.0 / TURNING_SPEED
        };
        let sea = if self.in_sea { SEA_SPEED } else { 1.0 };
        let target = self.cruise() * slope * sea / drag;
        self.speed += (target - self.speed) * (RESPONSE * dt).min(1.0);

        let start = self.pos;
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
            self.enter_next_tile(planet, course);
        }
        // Lay points at exact spacing whatever the speed, so counting points measures length.
        if self.trail.is_empty() {
            self.trail.push_front(start);
            self.laid += 1;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DT;

    fn flat_planet() -> Planet {
        let mut planet = Planet::new(1);
        planet.heights.fill(0.0);
        planet
    }

    /// Permafrost with a long peak-free run straight ahead.
    fn permafrost(planet: &Planet) -> Glacier {
        let tiles = &planet.tiles;
        let clear = |mut from: usize, mut tile: usize| {
            (0..40).all(|_| {
                (from, tile) = (tile, tiles.exit(from, tile, Steer::Straight));
                !tiles.is_peak(tile)
            })
        };
        (0..tiles.centres.len())
            .filter(|&t| !tiles.is_peak(t))
            .flat_map(|t| tiles.neighbours[t].iter().map(move |&from| (from, t)))
            .find(|&(from, t)| clear(from, t))
            .map(|(from, t)| Glacier::new(tiles, from, t))
            .expect("a clear run somewhere")
    }

    fn go(g: &mut Glacier, planet: &Planet) {
        g.advance(planet, &mut VecDeque::new(), DT);
    }

    fn go_along(g: &mut Glacier, planet: &Planet, course: &mut VecDeque<usize>) {
        g.advance(planet, course, DT);
    }

    #[test]
    fn turning_is_slower_than_going_straight() {
        let planet = flat_planet();
        let speed = |steer: Steer| {
            let mut g = Glacier {
                steer,
                ..permafrost(&planet)
            };
            for _ in 0..25 {
                go(&mut g, &planet);
            }
            assert_eq!(g.steer, steer, "still in the same tile");
            g.speed
        };
        assert!(speed(Steer::Straight) > speed(Steer::Left) && speed(Steer::Left) > 0.0);
    }

    #[test]
    fn open_sea_slows_a_glacier_and_stunts_its_growth() {
        let planet = flat_planet();
        let run = |in_sea| {
            let mut g = Glacier {
                in_sea,
                ..permafrost(&planet)
            };
            for _ in 0..60 {
                go(&mut g, &planet);
            }
            let before = g.mass;
            g.absorb(Prize::Forest, 1.0);
            (g.speed / g.top_speed, g.mass - before)
        };
        let ((land, growth), (sea, stunted)) = (run(false), run(true));
        assert!(sea < 0.4 * land && stunted < 0.3 * growth && stunted > 0.0);
    }

    #[test]
    fn motion_is_smooth_from_tile_to_tile() {
        let planet = flat_planet();
        for turn_wait in [0.0, 1.0, 3.0] {
            let mut g = Glacier {
                top_speed: SPEED_RANGE.1,
                turn_wait,
                ..permafrost(&planet)
            };
            let mut rng = crate::Rng::new(9);
            for _ in 0..6000 {
                let (pos, heading) = (g.pos, g.heading);
                g.queued =
                    [Some(Steer::Left), Some(Steer::Right), None][(rng.unit() * 3.0) as usize];
                go(&mut g, &planet);
                let moved = pos.distance(g.pos);
                assert!(
                    (moved - g.speed * DT).abs() < 0.03 * TILE_WIDTH,
                    "moved {moved} at {}",
                    g.speed
                );
                assert!(heading.angle_between(g.heading) < 0.3, "sudden turn");
                assert!(g.heading.dot(g.pos).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn turns_are_as_far_apart_as_the_turn_wait_says() {
        let planet = flat_planet();
        for (turn_wait, gap) in [(0.0, 0), (0.4, 0), (1.0, 1), (1.6, 2), (3.0, 3)] {
            let tiles = &planet.tiles;
            let near_peak = |t: usize| tiles.neighbours[t].iter().any(|&t| tiles.is_peak(t));
            let mut longest = 0;
            for start in (0..tiles.centres.len())
                .step_by(29)
                .filter(|&t| !tiles.is_peak(t))
            {
                let fresh = Glacier::new(tiles, tiles.neighbours[start][0], start);
                let mut g = Glacier { turn_wait, ..fresh };
                assert_eq!(g.turn_gap(), gap);
                let mut turns = Vec::new();
                for step in 0..40 {
                    g.queued = Some(Steer::Left);
                    g.enter_next_tile(&planet, &mut VecDeque::new());
                    // Peaks can block or force a turn, so stop counting beside one.
                    if near_peak(g.tile) {
                        break;
                    }
                    if g.steer == Steer::Left {
                        turns.push(step);
                    }
                }
                assert!(
                    turns.windows(2).all(|w| w[1] - w[0] == gap + 1),
                    "{turns:?}"
                );
                longest = longest.max(turns.len());
            }
            assert!(longest > 6);
        }
    }

    #[test]
    fn a_tap_is_remembered_until_the_turn_is_possible() {
        let planet = flat_planet();
        let mut g = Glacier {
            cooldown: 3,
            turn_wait: 3.0,
            ..permafrost(&planet)
        };
        g.queued = Some(Steer::Right);
        for expected in [
            Steer::Straight,
            Steer::Straight,
            Steer::Straight,
            Steer::Right,
        ] {
            assert!(g.queued.is_some());
            let was = g.tile;
            while g.tile == was {
                go(&mut g, &planet);
            }
            assert_eq!(g.steer, expected);
        }
        assert_eq!(g.queued, None);
    }

    #[test]
    fn no_steering_ever_leads_onto_a_peak() {
        let planet = flat_planet();
        let mut close_calls = 0;
        let tiles = &planet.tiles;
        let peaks: Vec<usize> = (0..tiles.centres.len())
            .filter(|&t| tiles.is_peak(t))
            .collect();
        // One step away from a peak that stands straight ahead.
        let facing = |n: usize| {
            let peak = peaks[n % 12];
            let near = tiles.neighbours[peak][n % 5];
            Glacier::new(tiles, tiles.exit(peak, near, Steer::Straight), near)
        };
        for seed in 0..60 {
            let mut rng = crate::Rng::new(seed);
            let turn_wait = rng.between(0.0, 3.0);
            let mut g = Glacier {
                top_speed: SPEED_RANGE.1,
                turn_wait,
                ..facing(seed as usize)
            };
            for _ in 0..600 {
                if rng.unit() < 0.1 {
                    g.queued = Some(
                        [Steer::Left, Steer::Straight, Steer::Right][(rng.unit() * 3.0) as usize],
                    );
                }
                go(&mut g, &planet);
                assert!(!planet.tiles.is_peak(g.tile));
                let ahead = planet.tiles.exit(g.from, g.tile, Steer::Straight);
                close_calls += planet.tiles.is_peak(ahead) as u32;
            }
        }
        assert!(
            close_calls > 60,
            "the test met too few peaks to mean anything"
        );
    }

    #[test]
    fn faster_glaciers_leave_deeper_grooves() {
        let groove = |top_speed| {
            let mut planet = flat_planet();
            let mut g = Glacier {
                top_speed,
                speed: top_speed,
                ..permafrost(&planet)
            };
            let start = g.pos;
            let spot = planet.tiles.centres[g.next_tile(planet.tiles)];
            while g.pos.distance(start) < 6.0 * TILE_WIDTH {
                go(&mut g, &planet);
                g.erode(&mut planet, DT);
            }
            -planet.heights[planet.tiles.at(spot)]
        };
        let (slow, fast) = (groove(0.7 * TILE_WIDTH), groove(1.4 * TILE_WIDTH));
        println!("groove depth: slow {slow:.4}, fast {fast:.4}");
        assert!(slow > 0.0 && fast > slow * 1.5);
    }

    #[test]
    fn slopes_change_speed_and_weigh_less_on_wide_glaciers() {
        let planet = flat_planet();
        let speed = |mass, rise: f32| {
            let g = Glacier {
                mass,
                ..permafrost(&planet)
            };
            g.slope_effect(rise)
        };
        let [slim, wide] = [1.0, 100.0].map(|mass| [-3.0, 0.0, 1.0, 3.0].map(|r| speed(mass, r)));
        println!("speed going down 3, level, up 1 and up 3: slim {slim:?}, wide {wide:?}");
        for speeds in [slim, wide] {
            assert!(speeds.is_sorted_by(|a, b| a > b) && speeds[1] == 1.0);
        }
        assert!(wide[2] > slim[2] && wide[3] > slim[3]);
        assert!(slim[3] > 0.1 && wide[3] < 0.5, "a mountain is slow for all");
    }

    #[test]
    fn glaciers_melt_faster_in_the_heat_and_leave_water() {
        let mut g = grown(50.0);
        let mut lost = |warmth| {
            let before = g.mass;
            (g.thaw(warmth), before - g.mass)
        };
        let ((cold_water, cold), (hot_water, hot)) = (lost(0.0), lost(0.6));
        assert!(0.0 < cold && cold * 5.0 < hot && 0.0 < cold_water && cold_water * 5.0 < hot_water);
        let mut turns = |mass: f32, warmth: f32| {
            g.mass = mass;
            (0..300).position(|_| {
                g.thaw(warmth);
                g.has_melted()
            })
        };
        assert!(
            turns(10.0, 0.6).is_some_and(|n| n > 0),
            "a small one melts away"
        );
        assert_eq!(turns(10.0, 0.15), None, "but not in the cold");
        assert_eq!(turns(2000.0, 0.4), None, "and a wide one lasts");
    }

    #[test]
    fn every_pickup_applies_its_effect_and_respects_the_limits() {
        let planet = flat_planet();
        for kind in Prize::ALL {
            let mut g = permafrost(&planet);
            let (speed, wait) = (g.top_speed, g.turn_wait);
            let worth = g.worth();
            g.absorb(kind, 1.0);
            assert_eq!(g.top_speed, speed * kind.effect(1.0).speed);
            assert_eq!(
                g.turn_wait,
                (wait + kind.effect(1.0).turn_wait).max(TURN_WAIT_RANGE.0)
            );
            assert!(g.worth() > worth, "{kind:?} costs more than it gives");
            assert!(g.mass > 1.0);
            for _ in 0..200 {
                let before = g.worth();
                g.absorb(kind, 1.0);
                assert!(g.worth() >= before, "{kind:?} made things worse");
            }
            assert!((SPEED_RANGE.0..=SPEED_RANGE.1).contains(&g.top_speed));
            assert!((TURN_WAIT_RANGE.0..=TURN_WAIT_RANGE.1).contains(&g.turn_wait));
        }
    }

    #[test]
    fn a_picked_course_is_followed_exactly() {
        let planet = flat_planet();
        let tiles = &planet.tiles;
        for seed in 0..20 {
            let mut rng = crate::Rng::new(seed);
            let mut g = Glacier {
                turn_wait: (seed % 4) as f32,
                ..permafrost(&planet)
            };
            let mut course = VecDeque::new();
            for _ in 0..12 {
                let rays = g.rays(&planet, &course);
                let ray = &rays[(rng.unit() * rays.len() as f32) as usize];
                let steps = 1 + (rng.unit() * ray.len().min(5) as f32) as usize;
                course.extend(&ray[..steps]);
            }
            let mut expected = vec![g.tile, g.next_tile(tiles)];
            expected.extend(&course);
            g.turn_wait = 3.0; // as if a drop slowed its turns after the course was picked
            let mut path = vec![g.tile];
            while path.len() < expected.len() {
                g.advance(&planet, &mut course, DT);
                if path.last() != Some(&g.tile) {
                    path.push(g.tile);
                }
            }
            assert_eq!(path, expected);
        }
    }

    /// A glacier of the given mass that has come 30 hexagons.
    fn grown(mass: f32) -> Glacier {
        let planet = flat_planet();
        let mut g = Glacier {
            mass,
            ..permafrost(&planet)
        };
        let start = g.pos;
        while g.pos.distance(start) < 30.0 * TILE_WIDTH {
            go(&mut g, &planet);
        }
        g
    }

    /// A glacier whose head sits `behind` the head of `other`, on its body.
    fn striking(other: &Glacier, behind: f32, mass: f32) -> Glacier {
        let planet = flat_planet();
        let index = (behind / TRAIL_SPACING).round() as usize;
        let pos = if index == 0 {
            other.pos
        } else {
            other.trail[index - 1]
        };
        Glacier {
            mass,
            pos,
            ..permafrost(&planet)
        }
    }

    #[test]
    fn the_tail_stays_where_it_began_until_it_melts() {
        for top_speed in [SPEED_RANGE.0, SPEED_RANGE.1] {
            let planet = flat_planet();
            let mut g = Glacier {
                mass: 100.0,
                top_speed,
                ..permafrost(&planet)
            };
            let start = g.pos;
            for _ in 0..1000 {
                go(&mut g, &planet);
            }
            assert_eq!(g.tail(), start);
            let arc = g.pos.angle_between(start);
            assert!((arc - g.length()).abs() < 2.0 * TRAIL_SPACING);
            assert_eq!(g.thaw_tail(0.0), 0.0, "no melt in the cold");
            assert_eq!(g.tail(), start);
            let before = g.length();
            let water: f32 = (0..5).map(|_| g.thaw_tail(0.35)).sum();
            assert!(water > 0.0 && g.length() < before && g.tail() != start);
            let mut back = |warmth| {
                let before = g.length();
                (0..5).for_each(|_| _ = g.thaw_tail(warmth));
                before - g.length()
            };
            let (mild, warm) = (back(0.35), back(0.65));
            assert!(
                warm > 3.0 * mild,
                "much faster in a warm age: {mild} {warm}"
            );
            (0..2000).for_each(|_| _ = g.thaw_tail(0.6));
            assert!(g.length() < TILE_WIDTH, "all of it in the end");
        }
    }

    #[test]
    fn a_route_is_as_quick_as_can_be_and_can_be_followed() {
        let mut planet = Planet::new(6);
        let tiles = planet.tiles;
        let mut rng = crate::Rng::new(6);
        let climate = Climate {
            age: 3000.0,
            heat: 0.4,
            sun_expansion: 0.0,
            deluge: false,
        };
        let none = VecDeque::new();
        let mut most = std::time::Duration::ZERO;
        for i in 0..12 {
            let mut g = Glacier {
                turn_wait: (i % 4) as f32,
                ..permafrost(&planet)
            };
            let near = rng.unit() * 0.6 + 0.02;
            let to = tiles.at((g.pos + g.heading.any_orthonormal_vector() * near).normalize());
            let clock = std::time::Instant::now();
            let route = g.route(&planet, &climate, &none, to).expect("a way");
            most = most.max(clock.elapsed());
            assert_eq!(route.last(), Some(&to));
            let mut course = VecDeque::from(route.clone());
            let mut crossed = vec![];
            for _ in 0..200_000 {
                let before = g.tile;
                go_along(&mut g, &planet, &mut course);
                if g.tile != before {
                    crossed.push(g.tile);
                }
                if g.tile == to {
                    break;
                }
            }
            assert_eq!(crossed[1..], route[..], "followed exactly");
        }
        println!("slowest search {most:?}");

        // Around a wall of magma, unless it closes the only way.
        planet = flat_planet();
        let g = permafrost(&planet);
        let (mut from, mut tile) = (g.tile, g.next_tile(tiles));
        for _ in 0..12 {
            (from, tile) = (tile, tiles.exit(from, tile, Steer::Straight));
        }
        let straight = g.route(&planet, &climate, &none, tile).unwrap();
        assert_eq!(straight.len(), 12);
        planet.magma[straight[5]] = 1.0;
        let around = g.route(&planet, &climate, &none, tile).unwrap();
        assert!(!around.contains(&straight[5]) && around.len() <= 14);
        for &t in &tiles.neighbours[tile] {
            planet.magma[t] = 1.0;
        }
        assert_eq!(
            g.route(&planet, &climate, &none, tile),
            None,
            "it would not survive"
        );
        let wide = Glacier { mass: 20.0, ..g };
        assert!(wide.route(&planet, &climate, &none, tile).is_some());
    }

    #[test]
    fn head_on_the_stronger_glacier_absorbs_the_other() {
        for behind in [0.0, 0.04] {
            let mut other = grown(3.0);
            let at = other.length() * behind;
            let mut strong = striking(&other, at, 4.0);
            assert_eq!(strong.meet(&mut other), Meeting::Absorbed);
            assert_eq!(strong.mass, 7.0);

            let mut other = grown(3.0);
            let mut weak = striking(&other, at, 2.0);
            assert_eq!(weak.meet(&mut other), Meeting::WasAbsorbed);
            assert_eq!(other.mass, 5.0);

            let mut other = grown(3.0);
            let mut equal = striking(&other, at, 3.0);
            assert_eq!(equal.meet(&mut other), Meeting::Absorbed, "never a draw");
        }
    }

    #[test]
    fn crossing_a_tail_takes_everything_behind_the_crossing() {
        for share in [0.5, 0.9] {
            let mut other = grown(3.0);
            let whole = other.length();
            // A weaker glacier can take a tail, if it is as wide.
            let mut thief = striking(&other, whole * share, 1.5);
            assert_eq!(thief.meet(&mut other), Meeting::TookTail);
            assert!(
                (other.length() - whole * share).abs() < 2.0 * TRAIL_SPACING,
                "cut at {share}"
            );
            assert!(
                (other.mass + thief.mass - 4.5).abs() < 1e-4,
                "mass is conserved"
            );
        }
    }

    #[test]
    fn the_head_of_a_very_long_glacier_is_no_longer_than_it_looks() {
        let mut long = grown(25.0);
        long.pos = Vec3::X;
        long.trail = (1..(900.0 * TILE_WIDTH / TRAIL_SPACING) as usize)
            .map(|i| i as f32 * TRAIL_SPACING)
            .map(|along| Vec3::new(along.cos(), 0.0, along.sin()))
            .collect();
        let mut other = striking(&long, 15.0 * TILE_WIDTH, 24.0);
        assert_eq!(other.meet(&mut long), Meeting::TookTail);
    }

    #[test]
    fn slim_glaciers_cannot_bite_through_wide_ones() {
        let mut behemoth = grown(90.0);
        let behind = 0.3 * behemoth.length();
        for (mass, meeting) in [(9.0, Meeting::Missed), (89.0, Meeting::TookTail)] {
            let mut other = striking(&behemoth, behind, mass);
            assert_eq!(other.meet(&mut behemoth), meeting);
        }
        let lost = 90.0 - behemoth.mass;
        assert!(
            (90.0 * 0.5 * CUT_MOST..90.0 * CUT_MOST).contains(&lost),
            "{lost}"
        );
        let mut again = striking(&behemoth, behemoth.length() * 0.97, 89.0);
        assert_eq!(again.meet(&mut behemoth), Meeting::Missed, "one cut each");
    }

    #[test]
    fn distant_glaciers_do_not_meet() {
        let mut other = grown(3.0);
        let mut far = Glacier {
            pos: -other.pos,
            ..permafrost(&flat_planet())
        };
        assert_eq!(far.meet(&mut other), Meeting::Missed);
        assert_eq!((far.mass, other.mass), (1.0, 3.0));
    }

    #[test]
    fn glaciers_widen_step_by_step_and_magma_melts_a_step_away() {
        let mut g = permafrost(&flat_planet());
        for mass in [1.0, 7.9, 8.0, 18.9, 19.0, 31.9, 32.0, 45.9, 46.0, 500.0] {
            g.mass = mass;
            let mut widths = g.widths();
            assert!(widths >= 1);
            assert!((g.size() * 2.0 / TILE_WIDTH - widths as f32).abs() < 1e-3);
            while g.melt() {
                widths -= 1;
                assert_eq!(g.widths(), widths, "from mass {mass}");
                assert!(g.mass >= 1.0);
            }
            assert_eq!(widths, 1);
        }
    }

    #[test]
    fn wider_glaciers_clear_a_wider_track() {
        let planet = flat_planet();
        let cleared = |mass| {
            let mut g = Glacier {
                mass,
                ..permafrost(&planet)
            };
            let mut tiles = std::collections::HashSet::new();
            let mut crossed = 0;
            while crossed < 40 {
                let was = g.tile;
                go(&mut g, &planet);
                crossed += (g.tile != was) as usize;
                tiles.extend(g.swept(planet.tiles));
            }
            tiles.len() as f32 / 40.0
        };
        let tracks = [cleared(1.0), cleared(20.0), cleared(500.0)];
        println!("hexagons cleared for each one crossed: {tracks:?}");
        assert!(tracks[0] > 2.5 && tracks.is_sorted() && tracks[2] > 6.0);
    }
}

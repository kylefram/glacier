//! How a glacier moves, grows and follows a course. Before the ice age it is still a river,
//! but everything here works the same way.

use crate::pickup::{Pickup, PickupKind};
use crate::planet::Planet;
use crate::tiles::{TILE_WIDTH, Tiles};
use glam::Vec3;
use std::cmp::Ordering;
use std::collections::VecDeque;

/// Every unit of mass beyond the starting droplet adds this much body behind the head.
const LENGTH_PER_MASS: f32 = 1.84 * TILE_WIDTH;
/// The front share of a glacier's length that counts as its head when glaciers meet.
const HEAD: f32 = 0.05;
/// Distance between remembered points along the body.
const TRAIL_SPACING: f32 = 0.115 * TILE_WIDTH;
const MASS_PER_PICKUP: f32 = 0.125;
const SPEED_RANGE: (f32, f32) = (0.46 * TILE_WIDTH, 2.3 * TILE_WIDTH);
/// Mass at which a glacier becomes 2, 3, 4 and 5 hexagons wide. Each step is larger than the last.
const WIDER_AT: [f32; 4] = [8.0, 19.0, 32.0, 46.0];
const TURN_WAIT_RANGE: (f32, f32) = (0.0, 3.0);
/// Speed kept while turning.
const TURNING_SPEED: f32 = 0.75;
const SLOPE_EFFECT: f32 = 1.5;
/// How quickly the speed settles on its new value, per second.
const RESPONSE: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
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
#[derive(Clone)]
pub struct Glacier {
    /// Unit direction from the planet's centre.
    pub pos: Vec3,
    /// Unit direction of travel, always at right angles to `pos`.
    pub heading: Vec3,
    /// Current speed, after turning and slope.
    pub speed: f32,
    pub top_speed: f32,
    /// Frozen by the ice age. Until then it is a river, less than a hexagon wide.
    pub frozen: bool,
    /// Hexagons to cross between turns. Drops nudge it by fractions; `turn_gap` rounds it.
    pub turn_wait: f32,
    /// Size and strength in one: width, length and erosion all follow from it.
    pub mass: f32,
    /// Where the body lies behind the head, newest point first.
    pub trail: VecDeque<Vec3>,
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
    /// A droplet about to cross `tile`, having come from its neighbour `from`.
    pub fn new(tiles: &Tiles, from: usize, tile: usize) -> Self {
        let pos = tiles.edge(from, tile);
        let ways = [Steer::Straight, Steer::Left, Steer::Right];
        let open = |&steer: &Steer| !tiles.is_peak(tiles.exit(from, tile, steer));
        Self {
            pos,
            heading: tiles.centres[tile].reject_from_normalized(pos).normalize(),
            speed: 0.0,
            top_speed: 0.92 * TILE_WIDTH,
            frozen: false,
            turn_wait: 1.0,
            mass: 1.0,
            trail: VecDeque::new(),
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

    /// Whether the next tile can be left this way.
    pub fn can_leave_next(&self, tiles: &Tiles, steer: Steer) -> bool {
        let can_turn = self.cooldown.min(self.turn_gap()) == 0;
        tiles.is_open(self.tile, self.next_tile(tiles), steer, can_turn)
    }

    /// How this glacier will leave the next tile, as things stand.
    pub fn next_steer(&self, tiles: &Tiles, course: &VecDeque<usize>) -> Steer {
        let next = self.next_tile(tiles);
        // Turns were checked when the course was picked, so a drop on the way cannot spoil it.
        if let Some(&to) = course.front()
            && let Some(steer) = tiles.steer_to(self.tile, next, to)
        {
            return steer;
        }
        // If the way asked for is shut go straight, and if a peak stands ahead go left.
        let wanted = self.queued.unwrap_or(Steer::Straight);
        [wanted, Steer::Straight, Steer::Left]
            .into_iter()
            .find(|&steer| self.can_leave_next(tiles, steer))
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

    fn enter_next_tile(&mut self, tiles: &Tiles, course: &mut VecDeque<usize>) {
        let steer = self.next_steer(tiles, course);
        (self.from, self.tile) = (self.tile, self.next_tile(tiles));
        self.steer = steer;
        self.cooldown = self.wait_after(steer, self.cooldown);
        if self.queued == Some(steer) {
            self.queued = None;
        }
        course.pop_front(); // now the next tile
    }

    /// The straight lines that could be added to the end of the course. A course is every
    /// hexagon to cross after the next one, in order.
    pub fn rays(&self, tiles: &Tiles, course: &VecDeque<usize>) -> Vec<Vec<usize>> {
        let (mut from, mut tile) = (self.tile, self.next_tile(tiles));
        let mut cooldown = self.cooldown.min(self.turn_gap());
        for &to in course {
            let steer = tiles.steer_to(from, tile, to).unwrap_or(Steer::Straight);
            cooldown = self.wait_after(steer, cooldown);
            (from, tile) = (tile, to);
        }
        tiles.rays(from, tile, cooldown == 0)
    }

    /// How many hexagons wide the body is: 0 for a river, 1 to 5 for a glacier.
    pub fn widths(&self) -> usize {
        if self.frozen {
            1 + WIDER_AT.iter().filter(|&&mass| self.mass >= mass).count()
        } else {
            0
        }
    }

    /// Half the width of the body.
    pub fn size(&self) -> f32 {
        match self.widths() {
            0 => (0.2 * self.mass.cbrt()).min(0.4) * TILE_WIDTH,
            widths => 0.5 * widths as f32 * TILE_WIDTH,
        }
    }

    /// Where the triangle of the head reaches full width, one side-length behind the tip.
    fn shoulder(&self) -> Vec3 {
        let steps = (self.size() * 3.0_f32.sqrt() / TRAIL_SPACING) as usize;
        let point = self.trail.get(steps).or(self.trail.back());
        point.copied().unwrap_or(self.pos)
    }

    /// Whether the head touches this drop, with its tip or its shoulders.
    pub fn touches(&self, drop: &Pickup) -> bool {
        let tip = 0.2 * TILE_WIDTH;
        self.pos.angle_between(drop.pos) < drop.reach() + tip
            || self.shoulder().angle_between(drop.pos) < drop.reach() + self.size()
    }

    /// Melts away one hexagon of width. Returns false if that was the last.
    pub fn melt(&mut self) -> bool {
        let widths = self.widths();
        if widths < 2 {
            return false;
        }
        let entry = |widths: usize| {
            if widths < 2 {
                1.0
            } else {
                WIDER_AT[widths - 2]
            }
        };
        let lost = entry(widths) - entry(widths - 1);
        // Never quite enough left to stay as wide, however far it had grown toward the next step.
        self.mass = (self.mass - lost).min(entry(widths) * 0.99);
        self.trim_trail();
        true
    }

    /// Wears down the ground under the widest part of the head.
    pub fn erode(&self, planet: &mut Planet, softness: f32, dt: f32) {
        planet.erode(
            self.shoulder(),
            self.brush(),
            self.speed,
            self.mass,
            softness,
            dt,
        );
    }

    /// Length of the body behind the head. A new droplet has none. When a glacier gains length,
    /// the body grows out at the tail as it moves on.
    pub fn length(&self) -> f32 {
        (self.mass - 1.0) * LENGTH_PER_MASS
    }

    fn trim_trail(&mut self) {
        self.trail
            .truncate((self.length() / TRAIL_SPACING) as usize);
    }

    /// Settles what happens where this glacier's head touches `other`. The caller must remove
    /// whichever glacier was absorbed. Equally strong glaciers pass through each other's heads.
    pub fn meet(&mut self, other: &mut Glacier) -> Meeting {
        // The closest point of the other's body, as (gap, distance behind its head).
        let mut nearest = (self.pos.angle_between(other.pos), 0.0);
        let mut behind = other
            .trail
            .front()
            .map_or(0.0, |p| p.angle_between(other.pos));
        for point in &other.trail {
            let gap = self.pos.angle_between(*point);
            if gap < nearest.0 {
                nearest = (gap, behind);
            }
            behind += TRAIL_SPACING;
        }
        let (gap, behind) = nearest;
        if gap > self.size() + other.size() {
            return Meeting::Missed;
        }

        if behind <= other.length() * HEAD {
            return match self.mass.total_cmp(&other.mass) {
                Ordering::Greater => {
                    self.mass += other.mass;
                    Meeting::Absorbed
                }
                Ordering::Less => {
                    other.mass += self.mass;
                    Meeting::WasAbsorbed
                }
                Ordering::Equal => Meeting::Missed,
            };
        }
        let severed = (other.length() - behind).max(0.0) / LENGTH_PER_MASS;
        other.mass -= severed;
        other.trim_trail();
        self.mass += severed;
        Meeting::TookTail
    }

    /// Radius of the ground it wears down.
    pub fn brush(&self) -> f32 {
        self.size() + 0.2 * TILE_WIDTH
    }

    /// Speed and agility in one number, to judge whether a drop helps.
    fn worth(&self) -> f32 {
        self.top_speed / (1.0 + self.turn_wait)
    }

    pub fn absorb(&mut self, kind: PickupKind) {
        let effect = kind.effect();
        let speed = (self.top_speed * effect.speed).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
        let wait = (self.turn_wait + effect.turn_wait).clamp(TURN_WAIT_RANGE.0, TURN_WAIT_RANGE.1);
        // Pickups are always a net gain: once a limit eats the benefit, skip the cost too.
        if speed / (1.0 + wait) >= self.worth() {
            (self.top_speed, self.turn_wait) = (speed, wait);
        }
        self.mass += MASS_PER_PICKUP;
    }

    fn ahead(&self, distance: f32) -> Vec3 {
        (self.pos * distance.cos() + self.heading * distance.sin()).normalize()
    }

    /// Moves along a curve through the current tile, and on into the next ones.
    pub fn advance(&mut self, planet: &Planet, course: &mut VecDeque<usize>, dt: f32) {
        // Measure the slope beyond our own groove, or we would always be climbing out of it.
        let (near, far) = (self.brush(), self.brush() * 2.5);
        let rise = planet.height_at(self.ahead(far)) - planet.height_at(self.ahead(near));
        let slope = (1.0 - SLOPE_EFFECT * rise / (far - near)).clamp(0.5, 1.6);
        let drag = if self.steer == Steer::Straight {
            1.0
        } else {
            1.0 / TURNING_SPEED
        };
        let target = self.top_speed * slope / drag;
        self.speed += (target - self.speed) * (RESPONSE * dt).min(1.0);

        let start = self.pos;
        let tiles = &planet.tiles;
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
        if self.trail.is_empty() {
            self.trail.push_front(start);
        }
        let mut last = self.trail[0];
        while let gap = last.angle_between(self.pos)
            && gap >= TRAIL_SPACING
        {
            last = last.lerp(self.pos, TRAIL_SPACING / gap).normalize();
            self.trail.push_front(last);
        }
        self.trim_trail();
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

    /// A droplet with a long peak-free run straight ahead.
    fn droplet(planet: &Planet) -> Glacier {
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

    #[test]
    fn turning_is_slower_than_going_straight() {
        let planet = flat_planet();
        let speed = |steer: Steer| {
            let mut g = Glacier {
                steer,
                ..droplet(&planet)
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
    fn motion_is_smooth_from_tile_to_tile() {
        let planet = flat_planet();
        for turn_wait in [0.0, 1.0, 3.0] {
            let mut g = Glacier {
                top_speed: SPEED_RANGE.1,
                turn_wait,
                ..droplet(&planet)
            };
            let mut rng = crate::Rng::new(9);
            for _ in 0..6000 {
                let (pos, heading) = (g.pos, g.heading);
                g.queued =
                    [Some(Steer::Left), Some(Steer::Right), None][(rng.unit() * 3.0) as usize];
                go(&mut g, &planet);
                let moved = pos.angle_between(g.pos);
                assert!(
                    (moved - g.speed * DT).abs() < 0.001,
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
                    g.enter_next_tile(tiles, &mut VecDeque::new());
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
            ..droplet(&planet)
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
                ..droplet(&planet)
            };
            let start = g.pos;
            let spot = planet.tiles.centres[g.next_tile(&planet.tiles)];
            while g.pos.angle_between(start) < 6.0 * TILE_WIDTH {
                go(&mut g, &planet);
                g.erode(&mut planet, 0.7, DT);
            }
            -planet.height_at(spot)
        };
        let (slow, fast) = (groove(0.7 * TILE_WIDTH), groove(1.4 * TILE_WIDTH));
        println!("groove depth: slow {slow:.4}, fast {fast:.4}");
        assert!(slow > 0.0 && fast > slow * 1.5);
    }

    #[test]
    fn slopes_change_speed_but_never_stop_the_glacier() {
        let speed_on = |grade: f32| {
            let mut planet = flat_planet();
            let mut g = droplet(&planet);
            for (h, d) in planet.heights.iter_mut().zip(&planet.grid.dirs) {
                *h = grade * d.dot(g.heading);
            }
            for _ in 0..90 {
                go(&mut g, &planet);
            }
            g.speed
        };
        assert!(speed_on(-0.2) > speed_on(0.0) && speed_on(0.0) > speed_on(0.2));
        assert!(speed_on(5.0) > 0.0);
    }

    #[test]
    fn every_pickup_applies_its_effect_and_respects_the_limits() {
        let planet = flat_planet();
        for kind in PickupKind::ALL {
            let mut g = droplet(&planet);
            let (speed, wait) = (g.top_speed, g.turn_wait);
            let worth = g.worth();
            g.absorb(kind);
            assert_eq!(g.top_speed, speed * kind.effect().speed);
            assert_eq!(g.turn_wait, wait + kind.effect().turn_wait);
            assert!(g.worth() > worth, "{kind:?} costs more than it gives");
            assert!(g.mass > 1.0);
            for _ in 0..200 {
                let before = g.worth();
                g.absorb(kind);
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
                ..droplet(&planet)
            };
            let mut course = VecDeque::new();
            for _ in 0..12 {
                let rays = g.rays(tiles, &course);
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

    /// A glacier of the given mass that has travelled far enough to lay out its whole body.
    fn grown(mass: f32) -> Glacier {
        let planet = flat_planet();
        let mut g = Glacier {
            mass,
            ..droplet(&planet)
        };
        let start = g.pos;
        while g.pos.angle_between(start) < g.length() + TILE_WIDTH {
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
            ..droplet(&planet)
        }
    }

    #[test]
    fn the_body_follows_the_head_at_its_full_length() {
        for top_speed in [SPEED_RANGE.0, SPEED_RANGE.1] {
            let planet = flat_planet();
            let mut g = Glacier {
                mass: 3.0,
                top_speed,
                ..droplet(&planet)
            };
            for _ in 0..400 {
                go(&mut g, &planet);
            }
            let laid = g.pos.angle_between(*g.trail.back().unwrap());
            assert!(
                (laid - g.length()).abs() < 2.0 * TRAIL_SPACING,
                "{laid} at {top_speed}"
            );
        }
        assert!(grown(1.0).trail.is_empty());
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
            assert_eq!(striking(&other, at, 3.0).meet(&mut other), Meeting::Missed);
        }
    }

    #[test]
    fn crossing_a_tail_takes_everything_behind_the_crossing() {
        for share in [0.1, 0.5, 0.9] {
            let mut other = grown(3.0);
            let whole = other.length();
            // Even a much weaker glacier can take a tail.
            let mut thief = striking(&other, whole * share, 1.5);
            let before = thief.length();
            assert_eq!(thief.meet(&mut other), Meeting::TookTail);
            assert!(
                (other.length() - whole * share).abs() < 2.0 * TRAIL_SPACING,
                "cut at {share}"
            );
            let total = other.length() + thief.length();
            assert!((total - whole - before).abs() < 1e-4, "length is conserved");
            assert!(other.trail.len() as f32 * TRAIL_SPACING <= other.length());
        }
    }

    #[test]
    fn distant_glaciers_do_not_meet() {
        let mut other = grown(3.0);
        let mut far = Glacier {
            pos: -other.pos,
            ..droplet(&flat_planet())
        };
        assert_eq!(far.meet(&mut other), Meeting::Missed);
        assert_eq!((far.mass, other.mass), (1.0, 3.0));
    }

    #[test]
    fn glaciers_widen_step_by_step_and_magma_melts_a_step_away() {
        let mut g = droplet(&flat_planet());
        g.mass = 100.0;
        assert_eq!(g.widths(), 0, "a river of any size stays within a hexagon");
        assert!(g.size() * 2.0 < TILE_WIDTH);
        g.frozen = true;
        for mass in [1.0, 7.9, 8.0, 18.9, 19.0, 31.9, 32.0, 45.9, 46.0, 500.0] {
            g.mass = mass;
            let mut widths = g.widths();
            assert!((1..=5).contains(&widths));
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
    fn wide_glaciers_sweep_up_drops_beside_their_path() {
        let planet = flat_planet();
        let swept = |mass| {
            let mut g = Glacier {
                mass,
                frozen: true,
                ..droplet(&planet)
            };
            let side = g.pos.cross(g.heading);
            let pos = (g.pos + g.heading * 4.0 * TILE_WIDTH + side * 2.0 * TILE_WIDTH).normalize();
            let drop = Pickup {
                kind: PickupKind::Spore,
                pos,
                size: 1,
            };
            (0..600).any(|_| {
                go(&mut g, &planet);
                g.touches(&drop)
            })
        };
        assert!(swept(70.0) && !swept(2.0));
    }
}

//! A glacier on its way across the planet, with the course it follows and the rivers it leaves.
//! The player and the rivals all travel by exactly the same rules. Rivals only differ in that
//! `Traveller::think` picks their course.

use crate::climate::Climate;
use crate::glacier::Glacier;
use crate::life::{Life, Prize};
use crate::params::glacier::SURFACE_WARMTH;
pub use crate::params::{rivals::*, travel::*};
use crate::planet::Planet;
use crate::tiles::TILE_WIDTH;
use crate::{DT, Rng};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// A river of meltwater from the back of a glacier.
#[derive(Serialize, Deserialize)]
struct Sprout {
    channel: Vec<usize>,
    turns_left: u32,
}

#[derive(Serialize, Deserialize)]
pub struct Traveller {
    pub glacier: Glacier,
    /// Every hexagon to cross after the next one, in order.
    pub course: VecDeque<usize>,
    /// Still in the race: not melted or absorbed.
    pub alive: bool,
    /// The tick it sets off at.
    pub born: u32,
    sprouts: Vec<Sprout>,
    /// Meltwater that has yet to run off.
    water: f32,
    in_magma: bool,
    /// How wide the glacier was when it last chilled the ground.
    chilled_widths: usize,
}

impl Traveller {
    /// Permafrost on the highest of some places up to `off` from a pole, about to set off away
    /// from it.
    pub fn new(rng: &mut Rng, planet: &Planet, pole: Vec3, off: f32, born: u32) -> Self {
        let tiles = planet.tiles;
        let start = (0..32)
            .map(|_| Vec3::new(rng.between(-off, off), 0.0, rng.between(-off, off)))
            .map(|off| tiles.at((pole + off).normalize()))
            .filter(|&tile| !tiles.is_peak(tile))
            .max_by(|&a, &b| planet.heights[a].total_cmp(&planet.heights[b]))
            .expect("32 candidates");
        let from = *tiles.neighbours[start]
            .iter()
            .filter(|&&t| !tiles.is_peak(t))
            .max_by(|&&a, &&b| (tiles.centres[a].y.abs()).total_cmp(&tiles.centres[b].y.abs()))
            .expect("peaks are never side by side");
        Self::at(Glacier::new(tiles, from, start), born)
    }

    pub fn at(glacier: Glacier, born: u32) -> Self {
        Self {
            glacier,
            course: VecDeque::new(),
            alive: true,
            born,
            sprouts: Vec::new(),
            water: 0.0,
            in_magma: false,
            chilled_widths: 0,
        }
    }

    /// A glacier keeps the ground cold under and around its whole body.
    fn chill_ground(&mut self, planet: &mut Planet, age: f32, turn: u32) {
        let size = self.glacier.size();
        let widened = self.glacier.widths() > self.chilled_widths;
        self.chilled_widths = self.glacier.widths();
        let all = widened || turn.is_multiple_of(CHILL_RENEWAL);
        for (i, point) in self.glacier.body().enumerate() {
            if i < 4 || all {
                planet.chill_around(point, size, age);
            }
        }
    }

    /// How many rivers run from its back.
    pub fn sprouts(&self) -> usize {
        self.sprouts.len()
    }

    /// One turn: chills the ground, melts a little, and lets the water run off.
    pub fn turn(&mut self, planet: &mut Planet, climate: &Climate, turn: u32) {
        let age = climate.age;
        self.chill_ground(planet, age, turn);
        // All water comes from melting glaciers, and only where it is not too hot for any.
        let melt = self.glacier.thaw(planet.warmth(climate, self.glacier.tile));
        let tail = planet.tiles.at(self.glacier.tail());
        let melt = melt + self.glacier.thaw_tail(planet.warmth(climate, tail));
        if !climate.has_water() {
            self.sprouts.clear();
            self.water = 0.0;
            return;
        }
        self.water += melt;
        if turn.is_multiple_of(SPROUT_EVERY) {
            // Half way between straight back and out to the side.
            let (back, up) = (self.glacier.backward(), self.glacier.tail());
            let side = up.cross(back);
            let left = (turn / SPROUT_EVERY).is_multiple_of(2);
            let to = (back + if left { side } else { -side }).normalize();
            let steps = SPROUT_LENGTH + self.glacier.widths();
            self.sprouts.push(Sprout {
                channel: planet.cut_channel(tail, to, steps),
                turns_left: SPROUT_LASTS,
            });
        }
        if climate.deluge {
            self.burst(planet, age, turn);
        }
        for sprout in &mut self.sprouts {
            sprout.turns_left -= 1;
            for &tile in &sprout.channel {
                planet.stream(tile, age);
            }
        }
        self.sprouts.retain(|sprout| sprout.turns_left > 0);
        if !(turn + self.born).is_multiple_of(POUR_EVERY) {
            return;
        }
        // Each river in turn gets all the water, which is quicker to work out than a share each.
        let spring = if self.sprouts.is_empty() {
            tail
        } else {
            let channel = &self.sprouts[(turn / POUR_EVERY) as usize % self.sprouts.len()].channel;
            channel[channel.len() - 1]
        };
        planet.pour(spring, std::mem::take(&mut self.water), age);
    }

    /// At the end of an ice age a flood bursts from its sides: every other turn right behind the
    /// head, where its player can aim it, and otherwise further and further back.
    fn burst(&mut self, planet: &mut Planet, age: f32, turn: u32) {
        let body: Vec<Vec3> = self.glacier.body().collect();
        let widths = self.glacier.widths();
        let behind = 1 + widths / 3;
        let i = if turn.is_multiple_of(2) {
            behind
        } else {
            behind + turn as usize * 5
        } % body.len();
        let at = body[i];
        let ahead = if i == 0 {
            at + self.glacier.heading
        } else {
            body[i - 1]
        };
        let left = (turn / 2).is_multiple_of(2);
        let side = at.cross(ahead - at) * if left { 1.0 } else { -1.0 };
        let Some(to) = side.try_normalize() else {
            return;
        };
        let from = planet.tiles.at(at);
        let channel = planet.cut_channel(from, to, DELUGE_LENGTH + widths);
        planet.pour(channel[channel.len() - 1], DELUGE * widths as f32, age);
        self.sprouts.push(Sprout {
            channel,
            turns_left: DELUGE_LASTS,
        });
    }

    /// Moves on by one tick. Returns what it absorbed, with its power.
    pub fn travel(
        &mut self,
        planet: &mut Planet,
        life: &mut Life,
        climate: &Climate,
        tick: u32,
    ) -> Vec<(Prize, f32)> {
        let here = self.glacier.tile;
        self.glacier.in_sea = planet.is_sea(climate, here);
        self.glacier.advance(planet, &mut self.course, DT);

        // Each new stretch of magma costs one width, however long the crossing.
        let in_magma = planet.magma[self.glacier.tile] > 0.0;
        if self.glacier.has_melted() || (in_magma && !self.in_magma && !self.glacier.melt()) {
            self.alive = false;
            return Vec::new();
        }
        self.in_magma = in_magma;

        if !tick.is_multiple_of(SWEEP_EVERY) {
            return Vec::new();
        }
        self.glacier.erode(planet, DT * SWEEP_EVERY as f32);
        let won = life.sweep(&self.glacier.swept(planet.tiles));
        for &(prize, power) in &won {
            self.glacier.absorb(prize, power);
        }
        won
    }

    /// Picks a course the way a simple player would: along a straight line that gathers a lot, or
    /// toward the best thing it senses, away from stronger glaciers and after weaker ones.
    /// `others` are the heads it could meet, with their mass.
    pub fn think(
        &mut self,
        rng: &mut Rng,
        planet: &Planet,
        life: &Life,
        climate: &Climate,
        others: impl Iterator<Item = (Vec3, f32)>,
    ) {
        if self.course.len() > PLANS_AHEAD || rng.unit() > ATTENTION {
            return;
        }
        let others: Vec<(Vec3, f32)> = others.collect();
        let (tiles, here, mass) = (planet.tiles, self.glacier.pos, self.glacier.mass);
        let worth = |prize: Prize, power: f32| prize.effect(power).mass;
        let sensed = life.sightings(planet, here).filter(|s| s.signal > 0.0);
        let prizes = sensed.map(|s| match s.prize {
            Prize::Meteorite | Prize::MagneticRock => (s.at, worth(s.prize, s.size) * s.signal),
            _ => (s.at, worth(s.prize, 1.0) * s.signal / s.size.sqrt()),
        });
        let hunter = self.glacier.widths() >= HUNTER;
        let near = |at: Vec3| 1.0 - at.distance(here) / (WARY * TILE_WIDTH);
        let hunted = others.iter().filter(|o| hunter && mass > o.1 * BOLD);
        let hunted = hunted.map(|&(at, prey)| (at, prey * near(at)));
        let goals = prizes.chain(hunted).filter(|goal| goal.1 > 0.0);
        let goal = goals.max_by(|a, b| a.1.total_cmp(&b.1));
        let threats: Vec<Vec3> = others
            .iter()
            .filter(|o| (!hunter || o.1 > mass * BOLD) && near(o.0) > 0.0)
            .map(|o| o.0)
            .collect();

        let mut best = (f32::MIN, Vec::new());
        for ray in self.glacier.rays(planet, &self.course) {
            let mut score = WANDER * rng.unit();
            for (i, &tile) in ray.iter().take(FORESIGHT).enumerate() {
                if planet.magma[tile] > 0.0 {
                    // Only a wide glacier can afford to lose a hexagon of width to a moat.
                    score -= if self.glacier.widths() > HUNTER {
                        MAGMA_FEAR.0
                    } else {
                        MAGMA_FEAR.1
                    };
                } else if planet.is_sea(climate, tile) {
                    score -= SEA_DISLIKE;
                } else if !life.is_empty(tile) {
                    score += APPETITE;
                }
                let at = tiles.centres[tile];
                let closer = |to: Vec3| (here.distance(to) - at.distance(to)) / TILE_WIDTH;
                let away: f32 = threats.iter().map(|&to| closer(to)).sum();
                let toward = goal
                    .map_or(HOMING * (here.y.abs() - at.y.abs()) / TILE_WIDTH, |goal| {
                        closer(goal.0)
                    });
                // Too narrow to outlast the heat, it keeps to the cold.
                let hot = (planet.warmth(climate, tile) - SURFACE_WARMTH).max(0.0);
                let heat = if hunter {
                    0.0
                } else {
                    HEAT_FEAR * hot * i as f32
                };
                let score = score + toward - FEAR * away - heat;
                if score > best.0 {
                    best = (score, ray[..=i].to_vec());
                }
            }
        }
        self.course.extend(best.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meltwater_runs_out_behind_a_glacier_unless_it_is_too_hot() {
        let mut planet = Planet::new(3);
        let mut me = Traveller::new(&mut Rng::new(3), &planet, Vec3::Y, 0.3, 0);
        let mut climate = Climate {
            age: 3000.0,
            heat: 0.4,
            sun_expansion: 0.0,
            deluge: false,
        };
        for turn in 0..60 {
            for _ in 0..30 {
                me.glacier.advance(&planet, &mut me.course, DT);
            }
            me.turn(&mut planet, &climate, turn);
        }
        assert!(me.sprouts() > 2 && planet.count_water() > 0);
        let (tail, back) = (me.glacier.tail(), me.glacier.backward());
        for sprout in &me.sprouts {
            let end = planet.tiles.centres[sprout.channel[sprout.channel.len() - 1]];
            assert!(sprout.channel.len() < 2 || (end - tail).dot(back) > 0.0);
        }
        let water = |planet: &Planet| planet.water.iter().sum::<f32>();
        let mut poured = |deluge| {
            climate.deluge = deluge;
            let before = water(&planet);
            (60..66).for_each(|turn| me.turn(&mut planet, &climate, turn));
            water(&planet) - before
        };
        let (usual, flood) = (poured(false), poured(true));
        assert!(flood > 3.0 * usual.max(1.0), "a deluge: {usual} {flood}");
        climate.heat = 0.9;
        me.turn(&mut planet, &climate, 60);
        assert_eq!((me.sprouts(), me.water), (0, 0.0), "it boils away");
    }
}

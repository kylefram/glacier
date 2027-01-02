//! How hot the planet is. The heat eases from one turning point to the next, never quite the same way
//! twice, until the sun swells. Times are in real minutes since the glacier set out.

pub use crate::params::climate::*;
use crate::{MINUTES_PER_TURN, Rng, World};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Sun {
    /// When it burns the planet, on the clock of the planet.
    pub life: f32,
    /// How long it had shone before the planet formed.
    spent: f32,
    /// The turning points in order, as (minute, heat).
    turns: Vec<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Climate {
    pub minute: f32,
    /// 0 frozen, about 0.45 mild, 1 molten.
    pub heat: f32,
    /// How far the dying sun has swollen, 0 to 1.
    pub swelling: f32,
}

/// Share of its life after which the sun swells and burns the planet.
const SWELLING: f32 = 0.97;

/// Eases from 0 to 1 as `x` goes from `from` to `to`.
fn ease(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Planet minutes in whole turns.
pub fn turns(minutes: f32) -> u16 {
    (minutes / MINUTES_PER_TURN).round() as u16
}

impl Sun {
    pub fn new(rng: &mut Rng, world: &World) -> Self {
        let [coldest, cold, mild, warm, hot, hottest] = HEATS;
        let life = LIFE * world.life;
        // Light thins out with the square of the distance, and warmth goes with its fourth root.
        let near = world.heat / world.short_axis.sqrt();
        let lit = |heat: f32| {
            let middle = 0.5 * (mild + warm);
            (middle * near + (heat - middle) * world.ellipse).clamp(0.0, 0.95)
        };
        let first = lit(rng.between(coldest, cold));
        let mut turns = vec![(0.0, first), (COLD_START, first)];
        let mut minute = COLD_START;
        // The first thaw is a mild one, to learn from.
        let (mut hot_next, mut is_mild) = (true, true);
        while minute < life {
            minute += rng.range(GAP) * world.gaps;
            let heat = if is_mild {
                (mild, warm)
            } else if hot_next {
                (hot, hottest)
            } else {
                (coldest, cold)
            };
            turns.push((minute, lit(rng.range(heat))));
            // A mild spell can lead either way. Hot and cold otherwise take turns.
            hot_next = if is_mild { rng.unit() < 0.5 } else { !hot_next };
            is_mild = !is_mild && rng.unit() < MILD_CHANCE;
        }
        Self {
            life,
            spent: 0.0,
            turns,
        }
    }

    /// Makes it one that has shone for this many minutes already. The weather stays the same until it ends.
    pub fn join(&mut self, spent: f32) {
        self.spent = spent.clamp(0.0, self.life);
        self.life -= self.spent;
    }

    /// How long it has shone.
    pub fn shone(&self, minute: f32) -> f32 {
        self.spent + minute
    }

    /// How much of its life is over, from 0 to 1.
    pub fn age(&self, minute: f32) -> f32 {
        (self.shone(minute) / self.shone(self.life)).min(1.0)
    }

    /// When it begins to swell.
    fn swells(&self) -> f32 {
        self.life - (1.0 - SWELLING) * self.shone(self.life)
    }

    pub fn climate(&self, minute: f32) -> Climate {
        let [from, to] = self.around(minute);
        let heat = from.1 + (to.1 - from.1) * ease(from.0, to.0, minute);
        let swelling = ease(self.swells(), self.life, minute);
        Climate {
            minute,
            heat: heat + (1.0 - heat) * swelling,
            swelling,
        }
    }

    /// Where the heat is going: the next turning point, as (minutes until then, heat).
    pub fn forecast(&self, minute: f32) -> (f32, f32) {
        if minute > self.swells() {
            return (self.life - minute, 1.0);
        }
        let [_, to] = self.around(minute);
        (to.0 - minute, to.1)
    }

    fn around(&self, minute: f32) -> [(f32, f32); 2] {
        let next = self.turns.partition_point(|t| t.0 <= minute);
        let next = next.clamp(1, self.turns.len() - 1);
        [self.turns[next - 1], self.turns[next]]
    }
}

impl Climate {
    /// How much of the way from freezing to boiling: 0 in the cold, 1 when very hot.
    pub fn thaw(&self) -> f32 {
        ((self.heat - FREEZES) / (BOILS - FREEZES)).clamp(0.0, 1.0)
    }

    /// The time in whole turns, which take 2 bytes where minutes would take 4.
    pub fn turn(&self) -> u16 {
        turns(self.minute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heat_swings_without_jumps_from_a_cold_start_to_a_burning_end() {
        let (mut icy, mut hot, mut mild) = (0, 0, 0);
        for seed in 0..200 {
            let sun = Sun::new(&mut Rng::new(seed), &World::default());
            let mut last = sun.climate(0.0).heat;
            let mut minute = 0.0;
            while minute < sun.life {
                let now = sun.climate(minute);
                assert!((0.0..=1.0).contains(&now.heat));
                assert!((now.heat - last).abs() < 0.05, "{last} {}", now.heat);
                assert!(minute > COLD_START || now.thaw() == 0.0, "time to set out");
                last = now.heat;
                minute += 0.05;
            }
            assert!(sun.climate(sun.life).heat > 0.99);
            for (_, heat) in &sun.turns {
                *match *heat {
                    h if h < FREEZES => &mut icy,
                    h if h < HEATS[4] => &mut mild,
                    _ => &mut hot,
                } += 1;
            }
        }
        println!("{icy} cold, {mild} mild and {hot} hot turning points");
        assert!(icy > 800 && hot > 600 && mild > 800);
    }

    #[test]
    fn near_planets_are_hot_and_long_orbits_have_hard_seasons() {
        // The mean heat, and how far it is from the coldest to the hottest turning point.
        let of = |heat: f32, ellipse: f32, short_axis: f32| {
            let world = World {
                heat,
                ellipse,
                short_axis,
                ..World::default()
            };
            let sun = Sun::new(&mut Rng::new(3), &world);
            let heats = || sun.turns.iter().map(|turn| turn.1);
            let mean = heats().sum::<f32>() / sun.turns.len() as f32;
            let span = heats().fold(0.0, f32::max) - heats().fold(1.0, f32::min);
            (mean, span)
        };
        let normal = of(1.0, 1.0, 1.0);
        assert!(of(1.0, 1.0, 0.8).0 > normal.0 + 0.03 && of(1.0, 1.0, 1.2).0 < normal.0 - 0.03);
        assert!(of(1.1, 1.0, 1.0).0 > normal.0 + 0.03, "a hotter sun");
        assert!(of(1.0, 1.15, 1.0).1 > 1.1 * normal.1);
    }

    #[test]
    fn planets_that_share_a_sun_end_together() {
        let sun = |spent| {
            let mut sun = Sun::new(&mut Rng::new(3), &World::default());
            sun.join(spent);
            sun
        };
        let (first, late) = (sun(0.0), sun(150.0));
        assert_eq!(late.life + 150.0, first.life);
        for minute in [150.0, 170.0, 197.0, 199.0, 200.0] {
            let [a, b] = [first.climate(minute), late.climate(minute - 150.0)];
            assert!((a.swelling - b.swelling).abs() < 1e-3);
            assert!((first.age(minute) - late.age(minute - 150.0)).abs() < 1e-4);
        }
        assert_eq!(
            first.climate(20.0).heat,
            late.climate(20.0).heat,
            "the same weather"
        );
        assert!(late.climate(late.life).heat > 0.99);
    }

    #[test]
    fn the_forecast_comes_true() {
        let sun = Sun::new(&mut Rng::new(3), &World::default());
        for i in 0..500 {
            let minute = i as f32 * 0.1;
            let (wait, heat) = sun.forecast(minute);
            assert!((0.0..=GAP.1.max(COLD_START)).contains(&wait));
            assert!((sun.climate(minute + wait).heat - heat).abs() < 1e-3);
        }
    }
}

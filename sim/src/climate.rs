//! How hot the planet is. The heat eases from one turning point to the next, never quite the same way
//! twice, until the sun swells. Times are in real minutes since the glacier set out.

pub use crate::params::climate::*;
use crate::{MINUTES_PER_TURN, Rng, World};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Sun {
    /// When it has burnt the planet.
    pub life: f32,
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
        let life = LIFE * world.life * rng.between(0.95, 1.05);
        let lit = |heat: f32| {
            let middle = 0.5 * (mild + warm);
            (middle + (heat - middle) * world.swings + world.warmth).clamp(0.0, 0.95)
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
        Self { life, turns }
    }

    pub fn climate(&self, minute: f32) -> Climate {
        let [from, to] = self.around(minute);
        let heat = from.1 + (to.1 - from.1) * ease(from.0, to.0, minute);
        let swelling = ease(SWELLING * self.life, self.life, minute);
        Climate {
            minute,
            heat: heat + (1.0 - heat) * swelling,
            swelling,
        }
    }

    /// Where the heat is going: the next turning point, as (minutes until then, heat).
    pub fn forecast(&self, minute: f32) -> (f32, f32) {
        if minute > SWELLING * self.life {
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

//! The state of a planet follows from one thing: how hot its sun is. The sun swings between hot
//! and cold, never quite the same way twice, and finally expands. Ages are in millions of years.

use crate::Rng;
pub use crate::params::climate::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Sun {
    pub lifespan: f32,
    /// The hottest and coldest moments, in turn, as (age, heat). In between it eases from one to
    /// the next.
    extremes: Vec<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Climate {
    /// Age of the galaxy when it is like this.
    pub age: f32,
    /// 0 frozen, about 0.4 temperate, 1 molten.
    pub heat: f32,
    /// How far the dying sun has swollen, 0 to 1.
    pub sun_expansion: f32,
    /// An ice age has just ended, and what it froze comes down at once.
    pub deluge: bool,
}

/// Eases from 0 to 1 as `x` goes from `from` to `to`.
fn ease(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Sun {
    pub fn new(rng: &mut Rng) -> Self {
        let lifespan = rng.range(LIFESPAN);
        // Too hot for water at first, and then the first ice age.
        let mut extremes = vec![(START * lifespan, rng.range(FIRST_HEAT))];
        let mut age = rng.range(FIRST_COLD) * lifespan;
        let mut cold = true;
        while age < lifespan {
            let heat = if cold {
                rng.range(COLD_HEAT)
            } else {
                rng.range(HOT_HEAT)
            };
            extremes.push((age, heat));
            // From hot to cold in 2 to 5 real minutes, so a glacier sees many ice ages.
            age += rng.range(SWING);
            cold = !cold;
        }
        extremes.push((age, 0.6));
        Self { lifespan, extremes }
    }

    fn expansion(&self, age: f32) -> f32 {
        ease(SWELLING, 1.0, age / self.lifespan)
    }

    pub fn climate(&self, age: f32) -> Climate {
        let spans = self.extremes.windows(2);
        let span = spans.into_iter().find(|w| age <= w[1].0);
        let cycle = span.map_or(0.6, |w| {
            w[0].1 + (w[1].1 - w[0].1) * ease(w[0].0, w[1].0, age)
        });
        let sun_expansion = self.expansion(age);
        Climate {
            age,
            heat: cycle + (1.0 - cycle) * sun_expansion,
            sun_expansion,
            deluge: span.is_some_and(|w| w[0].1 < w[1].1)
                && (ICE_AGE..DELUGE_UNTIL).contains(&cycle),
        }
    }

    /// The age at which planets take their first glaciers: still bare rock.
    pub fn start(&self) -> f32 {
        START * self.lifespan
    }
}

impl Climate {
    /// Cool enough for water. In a hot age whatever melts boils away, and lakes dry up.
    pub fn has_water(&self) -> bool {
        self.heat < WARM_AGE
    }

    /// The state of the world, which is only a name for its temperature.
    pub fn state(&self) -> &'static str {
        if self.sun_expansion > 0.2 {
            "Expanding sun"
        } else if self.heat < ICE_AGE {
            "Ice age"
        } else if self.heat < COOL_AGE {
            "Cool age"
        } else if self.heat < WARM_AGE {
            "Warm age"
        } else {
            "Hot age"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suns() -> impl Iterator<Item = Sun> {
        (0..200).map(|seed| Sun::new(&mut Rng::new(seed)))
    }

    #[test]
    fn worlds_swing_between_hot_and_cold_until_the_sun_expands() {
        let mut stories = std::collections::HashSet::new();
        for sun in suns() {
            let mut names = Vec::new();
            let mut last = sun.climate(sun.start()).heat;
            for step in 60..=1000 {
                let now = sun.climate(sun.lifespan * step as f32 / 1000.0);
                assert!((0.0..=1.0).contains(&now.heat) && (now.heat - last).abs() < 0.08);
                last = now.heat;
                if names.last() != Some(&now.state()) {
                    names.push(now.state());
                }
            }
            assert_eq!(names[..4], ["Hot age", "Warm age", "Cool age", "Ice age"]);
            assert!(names.iter().filter(|&&n| n == "Ice age").count() >= 5);
            assert_eq!(names.last(), Some(&"Expanding sun"));
            assert!(last > 0.95);
            stories.insert(names);
        }
        println!("{} different stories", stories.len());
        assert!(stories.len() > 30);
    }

    #[test]
    fn the_first_ice_age_comes_early_in_the_planets_life() {
        for sun in suns() {
            assert!(!sun.climate(sun.start()).has_water(), "dry at first");
            let first = |cold: fn(&Climate) -> bool| {
                let mut shares = (0..1000)
                    .map(|i| i as f32 / 1000.0)
                    .skip_while(|s| *s < START);
                shares.find(|share| cold(&sun.climate(share * sun.lifespan)))
            };
            let water = first(Climate::has_water).unwrap();
            let ice = first(|climate| climate.heat < ICE_AGE).unwrap();
            assert!(
                water < 0.17 && (water..0.22).contains(&ice),
                "{water} {ice}"
            );
        }
    }
}

//! How a planet changes over its life, driven by the age of its galaxy and the heat of its sun.
//! Ages are in millions of years. Every attribute is on a 0..=1 scale.

use crate::Rng;
use std::f32::consts::TAU;

/// The galaxy's sun. It warms slowly, swings through hot and cold cycles, then expands.
pub struct Sun {
    pub lifespan: f32,
    cycle: f32,
    swing: f32,
    phase: f32,
}

/// The ages a planet drifts between once its first ice age has come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Era {
    Ice,
    Volcanic,
    Living,
}

impl Era {
    /// Which era follows: a Markov chain, so only the current era matters.
    fn next(self, rng: &mut Rng) -> Self {
        let (likely, other, chance) = match self {
            Era::Ice => (Era::Living, Era::Volcanic, 0.6),
            Era::Volcanic => (Era::Living, Era::Ice, 0.55), // ash can block out the sun
            Era::Living => (Era::Volcanic, Era::Ice, 0.55),
        };
        if rng.unit() < chance { likely } else { other }
    }

    /// How long it lasts: two to five real hours for a glacier.
    fn duration(self, rng: &mut Rng) -> f32 {
        match self {
            Era::Ice => rng.between(700.0, 1_300.0),
            Era::Volcanic => rng.between(600.0, 1_000.0),
            Era::Living => rng.between(800.0, 1_500.0),
        }
    }
}

/// How long one era takes to fade into the next.
const FADE: f32 = 150.0;

/// One planet's life. Water and life arrive while it is young, then the eras take over.
pub struct History {
    water: f32,
    life: f32,
    /// Each era with the age it begins at. The first is the living world of the rivers, and the
    /// second is always the ice age that freezes them.
    eras: Vec<(f32, Era)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Climate {
    /// 0 frozen, about 0.4 temperate, 1 molten.
    pub heat: f32,
    pub water: f32,
    pub life: f32,
    pub volcanism: f32,
    /// How far the dying sun has swollen.
    pub sun_expansion: f32,
}

/// Eases from 0 to 1 as `x` goes from `from` to `to`.
fn ease(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Sun {
    pub fn new(rng: &mut Rng) -> Self {
        Self {
            lifespan: rng.between(9_000.0, 12_000.0),
            cycle: rng.between(900.0, 1_800.0),
            swing: rng.between(0.07, 0.12),
            phase: rng.between(0.0, TAU),
        }
    }

    fn expansion(&self, age: f32) -> f32 {
        ease(0.85, 1.0, age / self.lifespan)
    }

    pub fn heat(&self, age: f32) -> f32 {
        let warming = 0.28 + 0.35 * age / self.lifespan;
        let cycle = self.swing * (age / self.cycle * TAU + self.phase).sin();
        (warming + cycle + 0.6 * self.expansion(age)).clamp(0.0, 1.0)
    }
}

impl History {
    pub fn new(rng: &mut Rng, sun: &Sun) -> Self {
        let mut eras = vec![(0.0, Era::Living)];
        let (water, life) = (rng.between(0.04, 0.07), rng.between(0.12, 0.17));
        let (mut start, mut era) = (rng.between(0.25, 0.28) * sun.lifespan, Era::Ice);
        while start < sun.lifespan {
            eras.push((start, era));
            start += era.duration(rng);
            era = era.next(rng);
        }
        Self { water, life, eras }
    }

    /// The era at this age, from its place in the chain alone.
    fn era_at(&self, age: f32) -> Era {
        let now = self.eras.iter().rev().find(|(start, _)| *start <= age);
        now.expect("the first era begins at 0").1
    }

    /// How strongly the planet is in the grip of an era, 0 to 1.
    fn grip(&self, era: Era, age: f32) -> f32 {
        let ends = self.eras.iter().skip(1).map(|&(start, _)| start);
        let ends = ends.chain([f32::MAX]);
        self.eras
            .iter()
            .zip(ends)
            .filter(|((_, e), _)| *e == era)
            .map(|(&(start, _), end)| {
                ease(start - FADE, start + FADE, age) - ease(end - FADE, end + FADE, age)
            })
            .sum::<f32>()
            .clamp(0.0, 1.0)
    }

    pub fn climate(&self, sun: &Sun, age: f32) -> Climate {
        let t = age / sun.lifespan;
        let [ice, volcanism, living] =
            [Era::Ice, Era::Volcanic, Era::Living].map(|era| self.grip(era, age));
        let warm = sun.heat(age) + 0.08 * volcanism;
        let heat = (warm + (0.08 - warm) * 0.9 * ice * (1.0 - sun.expansion(age))).min(1.0);
        let water = ease(self.water, self.water + 0.06, t) * (1.0 - ease(0.6, 0.95, heat));
        let life =
            ease(self.life, self.life + 0.07, t) * ease(0.0, 0.9, water) * (0.25 + 0.75 * living);
        Climate {
            heat,
            water,
            life,
            volcanism,
            sun_expansion: sun.expansion(age),
        }
    }

    /// The age at which there is enough water for the first glaciers.
    pub fn first_water(&self, sun: &Sun) -> f32 {
        let mut age = 0.0;
        while self.climate(sun, age).water < 0.3 && age < sun.lifespan {
            age += 10.0;
        }
        age
    }

    /// The age at which the first ice age freezes rivers into glaciers.
    pub fn freeze(&self) -> f32 {
        self.eras[1].0
    }

    /// A name for whatever currently dominates. Only a label: the attributes drive the rules.
    pub fn era(&self, sun: &Sun, age: f32) -> &'static str {
        let now = self.climate(sun, age);
        if now.sun_expansion > 0.2 {
            return "Expanding sun";
        }
        match self.era_at(age) {
            Era::Ice => "Ice age",
            Era::Volcanic => "Volcanic age",
            Era::Living if now.life > 0.5 => "Flourishing age",
            Era::Living if now.water > 0.5 => "Water age",
            Era::Living if age < self.freeze() => "Barren age",
            Era::Living => "Desert age",
        }
    }
}

impl Climate {
    /// Ground at least this high runs with magma, if there is any.
    pub fn magma_line(&self) -> Option<f32> {
        (self.volcanism > 0.3).then_some(0.07 - 0.055 * self.volcanism)
    }

    /// How easily the ground erodes: wet, living soil is soft and fresh lava rock is hard.
    pub fn softness(&self) -> f32 {
        0.65 + 0.2 * self.water + 0.15 * self.life - 0.2 * self.volcanism
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worlds() -> impl Iterator<Item = (Sun, History)> {
        (0..200).map(|seed| {
            let mut rng = Rng::new(seed);
            {
                let sun = Sun::new(&mut rng);
                let history = History::new(&mut rng, &sun);
                (sun, history)
            }
        })
    }

    #[test]
    fn eras_follow_one_another_at_random_until_the_sun_expands() {
        let mut follows = std::collections::HashMap::new();
        let mut stories = std::collections::HashSet::new();
        for (sun, history) in worlds() {
            let mut names = Vec::new();
            for step in 0..1000 {
                let name = history.era(&sun, sun.lifespan * step as f32 / 1000.0);
                if names.last() != Some(&name) {
                    names.push(name);
                }
            }
            assert_eq!(
                names[..4],
                ["Barren age", "Water age", "Flourishing age", "Ice age"]
            );
            assert_eq!(names.last(), Some(&"Expanding sun"));
            assert!(names.len() >= 7, "too few eras: {names:?}");
            for pair in history.eras[1..].windows(2) {
                assert_ne!(pair[0].1, pair[1].1);
                *follows
                    .entry(format!("{:?} {:?}", pair[0].1, pair[1].1))
                    .or_insert(0) += 1;
            }
            stories.insert(names);
        }
        assert_eq!(
            follows.len(),
            6,
            "every era can follow every other: {follows:?}"
        );
        assert!(
            stories.len() > 40,
            "planets should differ, not {}",
            stories.len()
        );
    }

    #[test]
    fn attributes_stay_on_scale_and_change_gradually() {
        for (sun, history) in worlds() {
            let at = |step: u32| {
                let c = history.climate(&sun, sun.lifespan * step as f32 / 5000.0);
                assert!((0.4..=1.0).contains(&c.softness()));
                [c.heat, c.water, c.life, c.volcanism, c.sun_expansion]
            };
            for step in 0..5000 {
                for (a, b) in at(step).into_iter().zip(at(step + 1)) {
                    assert!(
                        (0.0..=1.0).contains(&a) && (a - b).abs() < 0.05,
                        "{:?} then {:?}",
                        at(step),
                        at(step + 1)
                    );
                }
            }
        }
    }

    #[test]
    fn the_sun_runs_through_hot_and_cold_cycles_then_expands() {
        for (sun, _) in worlds() {
            let heat = |step: u32| sun.heat(sun.lifespan * step as f32 / 1000.0);
            let peaks = (1..850).filter(|&s| heat(s) > heat(s - 1) && heat(s) >= heat(s + 1));
            assert!(peaks.count() >= 3);
            assert!(heat(1000) > 0.95);
        }
    }

    #[test]
    fn glaciers_arrive_early_and_in_water() {
        for (sun, history) in worlds() {
            let age = history.first_water(&sun);
            assert!(age < sun.lifespan * 0.15);
            assert!(history.climate(&sun, age).water >= 0.3);
            let cold = history.climate(&sun, history.freeze() + 200.0).heat;
            assert!(cold < 0.2, "an ice age is cold, not {cold}");
        }
    }
}

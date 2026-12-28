//! Small artifacts to absorb, and what each one does.

use crate::{Rng, climate::Climate, tiles::TILE_WIDTH};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickupKind {
    Spore,
    Meteor,
    Starlight,
    Moonlight,
    MagneticRock,
}

pub struct Effect {
    /// Multiplies top speed.
    pub speed: f32,
    /// Added to the hexagons a glacier must cross between turns.
    pub turn_wait: f32,
    /// How close the glacier's edge must come, in hexagons. Pools of light are wider than objects.
    pub reach: f32,
}

impl PickupKind {
    pub const ALL: [Self; 5] = [
        Self::Spore,
        Self::Meteor,
        Self::Starlight,
        Self::Moonlight,
        Self::MagneticRock,
    ];

    pub fn effect(self) -> Effect {
        let (speed, turn_wait, reach) = match self {
            Self::Spore => (1.0, -0.15, 0.25),
            Self::Meteor => (1.10, 0.08, 0.25),
            Self::Starlight => (1.06, 0.0, 0.5),
            Self::Moonlight => (1.0, -0.1, 0.5),
            Self::MagneticRock => (0.95, -0.25, 0.25),
        };
        Effect {
            speed,
            turn_wait,
            reach,
        }
    }
}

/// How many ordinary drops a big one is worth, and how often drops are big.
const BIG: u32 = 3;
const BIG_CHANCE: f32 = 0.12;
/// How far the signal of an ordinary drop carries.
const SIGNAL_RANGE: f32 = 4.5 * TILE_WIDTH;

pub struct Pickup {
    pub kind: PickupKind,
    pub pos: Vec3,
    /// 1, or `BIG`. The effect applies this many times.
    pub size: u32,
}

impl Pickup {
    pub fn reach(&self) -> f32 {
        self.kind.effect().reach * TILE_WIDTH * (self.size as f32).sqrt()
    }

    /// How strongly a glacier at `pos` senses this drop: 1 beside it, 0 or less out of range.
    /// Bigger drops are sensed from further away, so rivals converge on them.
    pub fn signal(&self, pos: Vec3) -> f32 {
        1.0 - pos.angle_between(self.pos) / (SIGNAL_RANGE * self.size as f32)
    }
}

/// Creates a drop at `pos`, of a kind that suits its current climate.
pub fn spawn(rng: &mut Rng, climate: &Climate, pos: Vec3) -> Pickup {
    let Climate {
        heat,
        water,
        life,
        volcanism,
        ..
    } = *climate;
    // Relative frequency, in the order of PickupKind::ALL.
    let weights = [
        0.5 + 8.0 * life,
        1.0 + 3.0 * (1.0 - water), // seas swallow most meteors
        0.5 + 5.0 * heat,
        0.5 + 3.0 * (1.0 - heat),
        0.5 + 6.0 * volcanism,
    ];
    let mut roll = rng.unit() * weights.iter().sum::<f32>();
    let mut kind = PickupKind::Spore;
    for (k, weight) in PickupKind::ALL.into_iter().zip(weights) {
        kind = k;
        if roll < weight {
            break;
        }
        roll -= weight;
    }
    let size = if rng.unit() < BIG_CHANCE { BIG } else { 1 };
    Pickup { kind, pos, size }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MILD: Climate = Climate {
        heat: 0.4,
        water: 1.0,
        life: 0.0,
        volcanism: 0.0,
        sun_expansion: 0.0,
    };

    fn spawn_many(climate: Climate, count: usize) -> Vec<Pickup> {
        let mut rng = Rng::new(5);
        (0..count)
            .map(|_| spawn(&mut rng, &climate, Vec3::X))
            .collect()
    }

    #[test]
    fn big_drops_signal_further_and_stronger() {
        let drop = |size| Pickup {
            kind: PickupKind::Spore,
            pos: Vec3::X,
            size,
        };
        let at = |share: f32| {
            let (sin, cos) = (share * SIGNAL_RANGE).sin_cos();
            Vec3::new(cos, sin, 0.0)
        };
        assert!(drop(1).signal(at(0.3)) > drop(1).signal(at(0.6)));
        assert!(drop(BIG).signal(at(0.6)) > drop(1).signal(at(0.6)));
        assert!(drop(BIG).signal(at(1.5)) > 0.0 && drop(1).signal(at(1.5)) < 0.0);
        let all = spawn_many(MILD, 1000);
        let big = all.iter().filter(|p| p.size == BIG).count();
        assert!((80..160).contains(&big));
    }

    #[test]
    fn the_climate_decides_the_mix() {
        let share = |climate, kind| {
            spawn_many(climate, 3000)
                .iter()
                .filter(|p| p.kind == kind)
                .count() as f32
                / 3000.0
        };
        let living = Climate { life: 1.0, ..MILD };
        let volcanic = Climate {
            volcanism: 1.0,
            ..MILD
        };
        let dry = Climate { water: 0.0, ..MILD };
        let hot = Climate { heat: 1.0, ..MILD };
        assert!(share(living, PickupKind::Spore) > 0.4);
        assert!(share(volcanic, PickupKind::MagneticRock) > 0.4);
        assert!(share(dry, PickupKind::Meteor) > 1.5 * share(MILD, PickupKind::Meteor));
        assert!(share(hot, PickupKind::Starlight) > 1.5 * share(MILD, PickupKind::Starlight));
        assert!(share(hot, PickupKind::Moonlight) < share(MILD, PickupKind::Moonlight));
        for kind in PickupKind::ALL {
            assert!(share(MILD, kind) > 0.0);
        }
    }
}

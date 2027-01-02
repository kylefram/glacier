//! Small forms for what a planet remembers about each of its half a million hexagons. A byte saved on
//! each is half a megabyte less to keep for every planet, and to send to everyone who joins it.

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// One yes or no for each hexagon, eight to a byte.
#[derive(Clone, Serialize, Deserialize)]
pub struct Bits(Vec<u8>);

impl Bits {
    pub fn new(count: usize) -> Self {
        Self(vec![0; count.div_ceil(8)])
    }

    pub fn get(&self, i: usize) -> bool {
        self.0[i / 8] >> (i % 8) & 1 == 1
    }

    pub fn set(&mut self, i: usize, yes: bool) {
        let bit = 1 << (i % 8);
        if yes {
            self.0[i / 8] |= bit;
        } else {
            self.0[i / 8] &= !bit;
        }
    }

    /// Sets it to no, and returns what it was.
    pub fn take(&mut self, i: usize) -> bool {
        let was = self.get(i);
        self.set(i, false);
        was
    }

    #[cfg(test)]
    pub fn fill(&mut self, yes: bool) {
        self.0.fill(if yes { u8::MAX } else { 0 });
    }

    #[cfg(test)]
    pub fn count(&self) -> u32 {
        self.0.iter().map(|byte| byte.count_ones()).sum()
    }
}

/// Parts of a level that heights and drifts are counted in.
pub const PARTS: f32 = 512.0;

/// Levels as whole parts, the nearest. `as` stops at the ends of the range rather than wrapping round.
pub fn parts(levels: f32) -> i32 {
    (levels * PARTS).round() as i32
}

/// A direction in 6 bytes, good to a hundredth of a hexagon.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dir([i16; 3]);

impl From<Vec3> for Dir {
    fn from(dir: Vec3) -> Self {
        Self(dir.to_array().map(|x| (x * 32767.0).round() as i16))
    }
}

impl From<Dir> for Vec3 {
    fn from(dir: Dir) -> Self {
        Vec3::from_array(dir.0.map(f32::from)).normalize()
    }
}

/// Which glacier a hexagon froze under, and when: one number, 0 for bare ground. The slot of the glacier
/// is in the top bits. Below it is how many points of its trail that slot had laid by then.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frost(u32);

/// The most glaciers on a planet.
pub const SLOTS: usize = 64;
const AGE_BITS: u32 = 26;

impl Frost {
    pub fn new(slot: u8, at: u32) -> Self {
        Self((slot as u32) << AGE_BITS | at)
    }

    pub fn is_ice(self) -> bool {
        self.0 != 0
    }

    pub fn slot(self) -> u8 {
        (self.0 >> AGE_BITS) as u8
    }

    pub fn at(self) -> u32 {
        self.0 & ((1 << AGE_BITS) - 1)
    }
}

/// Mathematics that gives the same bits on every machine. The standard library leaves these to the system
/// it runs on, and the smallest difference would grow until two copies of a planet had nothing in common.
pub mod exact {
    pub use libm::{asinf as asin, powf, sincosf as sin_cos};

    pub fn squared(x: f32) -> f32 {
        x * x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_forms_keep_what_matters() {
        let mut bits = Bits::new(20);
        bits.set(9, true);
        assert!(bits.get(9) && !bits.get(8) && bits.count() == 1);
        assert!(bits.take(9) && !bits.get(9));

        let dir = Vec3::new(0.3, -0.5, 0.8).normalize();
        assert!(Vec3::from(Dir::from(dir)).distance(dir) < 1e-4);

        let frost = Frost::new(63, 60_000_000);
        assert_eq!((frost.slot(), frost.at()), (63, 60_000_000));
        assert!(!Frost::default().is_ice() && Frost::new(0, 1).is_ice());
        assert_eq!(size_of::<Frost>() + size_of::<Dir>(), 10);
    }
}

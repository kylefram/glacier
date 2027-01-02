//! What grows on the land: one stage for each hexagon. Grass sprouts where it is damp, and in good
//! weather spreads from there over all the land. It becomes forest, and near water farms and here and
//! there a town, which `town.rs` takes further. Cold only holds it up. Floods and desert kill it.

use crate::Rng;
use crate::climate::{BOILS, Climate, FREEZES};
use crate::params::life::*;
use crate::planet::{Cover, Planet};
use crate::tiles::{TILE_COUNT, TILE_WIDTH};
use crate::town::People;
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Turns in which every hexagon and town is looked at once.
pub const LOOKS_EVERY: u32 = 3;
/// How likely damp bare ground is to sprout grass by itself.
const SPROUTS: f32 = 0.004;
/// Living neighbours, at least as far along, that grass, forest and farms need to reach the next stage.
const NEEDS: [usize; 3] = [4, 5, 5];
/// Forest is cleared for farms only where the weather is at least this mild.
const FARMLAND: f32 = -0.02;
/// How likely life is to take a hexagon beside it in good weather, and to send a seed further, this many
/// hexagons at most.
const CREEPS: f32 = 0.6;
const SEEDS: f32 = 0.006;
const SEEDS_REACH: f32 = 25.0;
/// How likely life is to die back one stage on scorching dry land, and desert to become fertile again.
const DIES: f32 = 0.2;
const RECOVERS: f32 = 0.08;

pub const BARE: u8 = 0;
pub const GRASS: u8 = 1;
pub const FOREST: u8 = 2;
pub const FARM: u8 = 3;
pub const MEGA: u8 = 8;

#[derive(Serialize, Deserialize)]
pub struct Life {
    /// 0 for bare ground, then grass, forest, farm, town, city, metropolis, city of the
    /// future and mega-city.
    pub stage: Vec<u8>,
    /// The town that each built hexagon belongs to, or did.
    pub owner: Vec<u16>,
    pub people: People,
}

impl Default for Life {
    fn default() -> Self {
        Self {
            stage: vec![BARE; TILE_COUNT],
            owner: vec![0; TILE_COUNT],
            people: People::default(),
        }
    }
}

/// Whether a town can ever begin here. Always the same for a hexagon, and never two side by side.
fn is_site(planet: &Planet, tile: usize) -> bool {
    let luck = |t: usize| (t as u32).wrapping_mul(0x9E37_79B9) as f32 / u32::MAX as f32;
    let mut ring = planet.tiles.ring(tile);
    luck(tile) < CITY_SITES && ring.all(|t| luck(t) > luck(tile))
}

impl Life {
    pub fn cover(&self, tile: usize) -> Option<Cover> {
        let covers = [
            Cover::Grass,
            Cover::Forest,
            Cover::Farm,
            Cover::Town,
            Cover::City,
            Cover::Metropolis,
            Cover::Future,
            Cover::Mega,
        ];
        (self.stage[tile] > BARE).then(|| covers[self.stage[tile] as usize - 1])
    }

    /// Clears a hexagon. Returns the stage it had reached.
    pub fn kill(&mut self, tile: usize) -> u8 {
        std::mem::take(&mut self.stage[tile])
    }

    pub fn count(&self, stage: u8) -> usize {
        self.stage.iter().filter(|&&s| s == stage).count()
    }

    fn sprout(&mut self, planet: &mut Planet, tile: usize) {
        planet.soil.set(tile, true);
        self.stage[tile] = GRASS;
    }

    /// Whether grass can take hold here. Desert must first become fertile again.
    fn takes(&self, rng: &mut Rng, climate: &Climate, planet: &mut Planet, tile: usize) -> bool {
        let warmth = planet.warmth(climate, tile);
        if self.stage[tile] > BARE
            || planet.is_sea(tile)
            || planet.is_molten(climate, tile)
            || planet.under_ice(tile)
            || planet.tiles.is_peak(tile)
            || !(FREEZES..BOILS).contains(&warmth)
        {
            return false;
        }
        if planet.desert.get(tile) {
            planet.desert.set(tile, rng.unit() > RECOVERS);
        }
        !planet.desert.get(tile)
    }

    /// Looks at the hexagons that are damp or alive, a share of them each turn: `phase` counts to
    /// LOOKS_EVERY.
    pub fn grow(&mut self, rng: &mut Rng, climate: &Climate, planet: &mut Planet, phase: u32) {
        let looks = || (phase as usize..TILE_COUNT).step_by(LOOKS_EVERY as usize);
        for tile in looks() {
            if !planet.has_water(tile) || !self.takes(rng, climate, planet, tile) {
                continue;
            }
            let ring = planet.tiles.ring(tile);
            let alive = ring.filter(|&t| self.stage[t] > BARE).count();
            if rng.unit() < SPROUTS + SPREADS * alive as f32 {
                self.sprout(planet, tile);
            }
        }

        for tile in looks() {
            let stage = self.stage[tile];
            if stage == BARE || planet.is_cold(climate, tile) {
                continue;
            }
            let damp = planet.is_damp(climate, tile);
            let boils = planet.is_boiling(climate, tile);
            if !boils {
                self.spread(rng, climate, planet, tile);
            }
            if stage < MEGA && !damp && boils && rng.unit() < DIES {
                // Buildings are left to the sand all at once.
                self.stage[tile] = if stage > FARM { BARE } else { stage - 1 };
                planet.desert.set(tile, self.stage[tile] == BARE);
            }
            let grows = damp || (!boils && stage == GRASS);
            if !grows || stage > FARM || rng.unit() > GROWS[stage as usize - 1] {
                continue;
            }
            let ring = planet.tiles.ring(tile);
            let along = ring.filter(|&t| self.stage[t] >= stage).count();
            let suits = match stage {
                1 => true,
                2 => planet.weather(tile) > FARMLAND,
                _ => is_site(planet, tile) && self.people.has_room(planet, tile),
            };
            if suits && along >= NEEDS[stage as usize - 1] {
                self.stage[tile] += 1;
                if stage == FARM {
                    self.people.found(tile);
                }
            }
        }
        self.live(rng, climate, planet, phase);
    }

    /// In good weather life needs no water near: it creeps on, and the wind carries its seeds.
    fn spread(&mut self, rng: &mut Rng, climate: &Climate, planet: &mut Planet, tile: usize) {
        let beside = planet.tiles.any_beside(rng, tile);
        if self.stage[beside] == BARE
            && rng.unit() < CREEPS
            && self.takes(rng, climate, planet, beside)
        {
            self.sprout(planet, beside);
        }
        if rng.unit() < SEEDS {
            let mut blown = || rng.between(-1.0, 1.0) * SEEDS_REACH * TILE_WIDTH;
            let aside = Vec3::new(blown(), blown(), blown());
            let far = planet
                .tiles
                .at((planet.tiles.centres[tile] + aside).normalize());
            if self.takes(rng, climate, planet, far) {
                self.sprout(planet, far);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MINUTES_PER_TURN as TURN;

    #[test]
    fn life_follows_water_outlasts_an_ice_age_and_dies_with_the_desert() {
        let mut planet = Planet::new(4);
        planet.shut_rifts();
        let (mut rng, mut life) = (Rng::new(4), Life::default());
        let mut minute = 0.0;
        let mut turns = |planet: &mut Planet, life: &mut Life, heat: f32, minutes: f32, water| {
            for i in 0..(minutes / TURN) as u32 {
                minute += TURN;
                let climate = Climate {
                    minute,
                    heat,
                    swelling: 0.0,
                };
                if water > 0.0 {
                    planet.pour(&climate, 1000, water);
                }
                planet.turn(&mut rng, &climate, life);
                if i.is_multiple_of(LOOKS_EVERY) {
                    planet.find_damp(&climate);
                }
                life.grow(&mut rng, &climate, planet, i % LOOKS_EVERY);
            }
        };
        let counts = |life: &Life| [1, 2, 3, 4].map(|stage| life.count(stage));
        turns(&mut planet, &mut life, 0.45, 5.0, 0.0);
        assert_eq!(counts(&life), [0; 4], "nothing without water");
        turns(&mut planet, &mut life, 0.45, 4.0, 200.0);
        let early = counts(&life);
        turns(&mut planet, &mut life, 0.45, 8.0, 100.0);
        let late = counts(&life);
        println!("after 4 minutes {early:?}, after 12 {late:?}");
        assert!(early[0] + early[1] > 200 && late.iter().all(|&n| n > 0));
        for tile in (0..TILE_COUNT).filter(|&t| life.stage[t] > BARE) {
            assert!(!planet.is_sea(tile));
        }
        let dry = |t: &usize| !planet.has_water(*t);
        let green = (0..TILE_COUNT).filter(|&t| life.stage[t] > BARE);
        let far = green.filter(dry).count();
        println!("{far} of them far from water");
        assert!(far > 20_000, "it spreads over dry land");

        let before = life.stage.clone();
        turns(&mut planet, &mut life, -0.4, 8.0, 0.0);
        let held =
            |t: usize| life.stage[t] == before[t] || planet.basalt.get(t) || before[t] > FARM;
        assert!((0..TILE_COUNT).all(held), "ice only holds it up");

        turns(&mut planet, &mut life, 0.85, 12.0, 0.0);
        let tropics = |stage: &[u8]| {
            let hot = |&t: &usize| planet.tiles.centres[t].y.abs() < 0.3 && stage[t] > BARE;
            (0..TILE_COUNT).filter(hot).count()
        };
        let (left, whole) = (tropics(&life.stage), tropics(&before));
        println!("{left} of {whole} left in the heat");
        assert!(left * 4 < whole);
    }
}

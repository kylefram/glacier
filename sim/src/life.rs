//! What lies on the ground to be absorbed: rocks that asteroids left in their craters, and patches
//! of life, which begin near water, spread, and turn into civilizations with time. A forest pays
//! Settlements found others close by, so they grow in clusters, and only a cluster can support cities
//! and, at its heart, a citadel. A forest pays
//! out when its last hexagon is extinguished, and a civilization when its centre is taken.

use crate::glacier::Steer;
use crate::params::life;
use crate::params::life::*;
use crate::params::planet::CITADEL;
use crate::planet::Planet;
use crate::{Rng, climate::Climate, tiles::TILE_COUNT, tiles::TILE_WIDTH};
use glam::Vec3;
use serde::{Deserialize, Serialize};

// Lengths, which params.csv has in hexagon widths.
const ROOM: f32 = life::ROOM * TILE_WIDTH;
const REGION: f32 = life::REGION * TILE_WIDTH;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Prize {
    Meteorite,
    MagneticRock,
    Forest,
    /// Farms around a castle.
    Castle,
    /// Farmland, towns and highways around a city.
    City,
    /// A citadel on levelled ground, inside a moat of magma.
    Citadel,
}

/// What covers the ground of a civilization, in the order that COVERS in look.ts has them.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Work {
    Farm,
    Town,
    District,
    Highway,
}

pub struct Effect {
    /// Multiplies top speed.
    pub speed: f32,
    /// Added to the hexagons a glacier must cross between turns.
    pub turn_wait: f32,
    pub mass: f32,
}

impl Prize {
    pub const ALL: [Self; 6] = [
        Self::Meteorite,
        Self::MagneticRock,
        Self::Forest,
        Self::Castle,
        Self::City,
        Self::Citadel,
    ];

    /// `power` is 1 for life, and follows the size of the crater for rocks.
    pub fn effect(self, power: f32) -> Effect {
        let kind = self as usize;
        let (speed, turn_wait, mass) = (PRIZE_SPEED[kind], PRIZE_TURN_WAIT[kind], PRIZE_MASS[kind]);
        Effect {
            speed: 1.0 + (speed - 1.0) * power,
            turn_wait: turn_wait * power,
            mass: mass * power.powf(POWER_CURVE),
        }
    }

    /// The most hexagons a patch of this kind spreads over.
    fn full_size(self) -> usize {
        PRIZE_SPREAD[self as usize] as usize
    }

    /// What a patch of this kind turns into, and how many turns after it began.
    fn next(self) -> Option<(Self, f32)> {
        let next = match self {
            Self::Forest => Self::Castle,
            Self::Castle => Self::City,
            Self::City => Self::Citadel,
            _ => return None,
        };
        Some((next, PRIZE_AGE[next as usize]))
    }

    /// How far away it can be sensed, in hexagons.
    fn signal_range(self) -> f32 {
        PRIZE_SIGNAL[self as usize]
    }
}

/// A rock from space, in one hexagon.
#[derive(Serialize, Deserialize)]
pub struct Rock {
    pub prize: Prize,
    /// 1 from a middling impact, more from a larger one.
    pub power: f32,
    pub tile: usize,
}

/// A stretch of hexagons with one kind of life on them.
#[derive(Serialize, Deserialize)]
pub struct Patch {
    pub prize: Prize,
    /// The oldest hexagon left of a forest, or where the castle, city or citadel stands.
    pub centre: usize,
    /// Hexagons that are left.
    pub left: Vec<usize>,
    /// How far it has come, in turns of life at a middling pace.
    turns: f32,
    /// A glacier has been here, so it no longer spreads.
    pub struck: bool,
}

/// Something a glacier can absorb, as seen from where it is.
pub struct Sighting {
    pub prize: Prize,
    /// Hexagons left of a patch, or the power of a rock.
    pub size: f32,
    pub at: Vec3,
    /// 1 beside it, falling to 0 at the furthest it can be sensed from, and below 0 beyond.
    pub signal: f32,
}

/// What is in a hexagon, as a place in one of the lists of `Life`.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Slot {
    Empty,
    Rock(u32),
    Patch(u32),
}

#[derive(Serialize, Deserialize)]
pub struct Life {
    slots: Vec<Slot>,
    /// What a civilization makes of each hexagon, where there is one.
    works: Vec<Work>,
    /// Where citadels fell since the last turn.
    fallen: Vec<usize>,
    pub rocks: Vec<Rock>,
    pub patches: Vec<Patch>,
}

fn signal(prize: Prize, power: f32, from: Vec3, here: Vec3) -> f32 {
    1.0 - here.distance(from) / (prize.signal_range() * power.sqrt() * TILE_WIDTH)
}

impl Default for Life {
    fn default() -> Self {
        Self {
            slots: vec![Slot::Empty; TILE_COUNT],
            works: vec![Work::Farm; TILE_COUNT],
            fallen: Vec::new(),
            rocks: Vec::new(),
            patches: Vec::new(),
        }
    }
}

impl Life {
    /// What life has made of a hexagon: 0 for forest, then `Work`.
    pub fn cover(&self, tile: usize) -> Option<u8> {
        match self.slots[tile] {
            Slot::Patch(i) if self.patches[i as usize].prize == Prize::Forest => Some(0),
            Slot::Patch(_) => Some(1 + self.works[tile] as u8),
            _ => None,
        }
    }

    pub fn is_empty(&self, tile: usize) -> bool {
        self.slots[tile] == Slot::Empty
    }

    /// Hexagons that are alive.
    pub fn count_living(&self) -> usize {
        self.patches.iter().map(|p| p.left.len()).sum()
    }

    /// Everything there is to absorb, near or far.
    pub fn sightings(&self, planet: &Planet, here: Vec3) -> impl Iterator<Item = Sighting> {
        let centres = &planet.tiles.centres;
        let rocks = self
            .rocks
            .iter()
            .map(|r| (r.prize, r.power, r.power, r.tile));
        let patches = self.patches.iter();
        let patches = patches.map(|p| (p.prize, 1.0, p.left.len() as f32, p.centre));
        rocks
            .chain(patches)
            .map(move |(prize, power, size, tile)| Sighting {
                prize,
                size,
                at: centres[tile],
                signal: signal(prize, power, centres[tile], here),
            })
    }

    /// An asteroid clears everything on these hexagons and leaves a rock on one of them.
    pub fn strike(&mut self, tiles: &[usize], centre: usize, prize: Prize, power: f32) {
        for &tile in tiles {
            self.clear(tile);
        }
        self.slots[centre] = Slot::Rock(self.rocks.len() as u32);
        self.rocks.push(Rock {
            prize,
            power,
            tile: centre,
        });
    }

    fn remove_rock(&mut self, i: usize) -> Rock {
        let rock = self.rocks.swap_remove(i);
        self.slots[rock.tile] = Slot::Empty;
        if let Some(moved) = self.rocks.get(i) {
            self.slots[moved.tile] = Slot::Rock(i as u32);
        }
        rock
    }

    /// Empties a hexagon. Returns the rock that was there and its power, or the patch if that fell:
    /// a forest with its last hexagon, and a civilization, all of it, with its centre.
    fn clear(&mut self, tile: usize) -> Option<(Prize, f32)> {
        match self.slots[tile] {
            Slot::Empty => None,
            Slot::Rock(i) => {
                let rock = self.remove_rock(i as usize);
                Some((rock.prize, rock.power))
            }
            Slot::Patch(i) => {
                let i = i as usize;
                self.slots[tile] = Slot::Empty;
                let patch = &mut self.patches[i];
                patch.left.retain(|&t| t != tile);
                if let Some(&oldest) = patch.left.first() {
                    if patch.centre != tile {
                        return None;
                    }
                    if patch.prize == Prize::Forest {
                        patch.centre = oldest;
                        return None;
                    }
                }
                let gone = self.patches.swap_remove(i);
                for &tile in &gone.left {
                    self.slots[tile] = Slot::Empty;
                }
                if gone.prize == Prize::Citadel {
                    self.fallen.push(gone.centre);
                }
                if let Some(moved) = self.patches.get(i) {
                    for &tile in &moved.left {
                        self.slots[tile] = Slot::Patch(i as u32);
                    }
                }
                Some((gone.prize, 1.0))
            }
        }
    }

    /// Spreads a patch by one hexagon, if the way it tries is free.
    fn spread(&mut self, i: usize, rng: &mut Rng, climate: &Climate, planet: &Planet) {
        let left = &self.patches[i].left;
        // Mostly from the oldest hexagons, so patches stay round.
        let from = left[(rng.unit() * rng.unit() * left.len() as f32) as usize];
        let ring = &planet.tiles.neighbours[from];
        let next = ring[(rng.unit() * ring.len() as f32) as usize];
        if self.is_empty(next) && planet.is_habitable(climate, next) {
            self.slots[next] = Slot::Patch(i as u32);
            self.patches[i].left.push(next);
        }
    }

    /// Whether what lies around a patch can support it as this. A city needs smaller
    /// settlements around it, as many again for each other city that shares them. A
    /// citadel needs many, some of them cities, all around it, and no other citadel in its region.
    fn is_supported(&self, i: usize, next: Prize, planet: &Planet) -> bool {
        let centre = |p: &Patch| planet.tiles.centres[p.centre];
        let here = centre(&self.patches[i]);
        let (mut count, mut cities, mut sum) = (0, 0, Vec3::ZERO);
        for (j, other) in self.patches.iter().enumerate() {
            let off = centre(other) - here;
            if j == i || other.prize == Prize::Forest || off.length() > REGION {
                continue;
            }
            if other.prize == Prize::Citadel && next == Prize::Citadel {
                return false;
            }
            count += 1;
            cities += (other.prize == Prize::City) as usize;
            sum += off;
        }
        match next {
            Prize::City => count - cities >= CITY_NEEDS * (cities + 1),
            Prize::Citadel => {
                count >= CITADEL_NEEDS
                    && cities >= CITADEL_CITIES
                    && (sum / count as f32).length() < CENTRAL * REGION
            }
            _ => true,
        }
    }

    /// The hexagons of a citadel's moat that lie toward settlements close by.
    fn crossings(&self, i: usize, planet: &Planet) -> Vec<usize> {
        let centres = &planet.tiles.centres;
        let centre = self.patches[i].centre;
        let moat = planet
            .tiles
            .rings(centre, CITADEL + 1)
            .swap_remove(CITADEL + 1);
        let close = self.patches.iter().filter(|p| {
            let off = centres[p.centre].distance(centres[centre]) / TILE_WIDTH;
            p.centre != centre && p.prize != Prize::Forest && off < JOIN
        });
        let toward = close.flat_map(|p| {
            let gap = |t: usize| centres[t].distance(centres[p.centre]);
            let least = moat.iter().map(|&t| gap(t)).fold(f32::MAX, f32::min);
            let near = moat.iter().copied();
            near.filter(move |&t| gap(t) < least + 0.6 * TILE_WIDTH)
                .collect::<Vec<_>>()
        });
        toward.collect()
    }

    /// A citadel fills its moat where it stands between it and its neighbours.
    fn join(&self, i: usize, planet: &mut Planet) {
        for tile in self.crossings(i, planet) {
            planet.fill_moat(tile);
        }
    }

    /// Both ends of every stretch of wall around the farmland of castles near `at`. Farmland that
    /// touches shares one wall around all of it.
    pub fn walls(&self, planet: &Planet, at: Vec3, radius: f32) -> Vec<Vec3> {
        let centres = &planet.tiles.centres;
        let farmed = |tile: usize| matches!(self.slots[tile], Slot::Patch(i) if self.patches[i as usize].prize == Prize::Castle);
        let castles = self
            .patches
            .iter()
            .filter(|p| p.prize == Prize::Castle && centres[p.centre].distance(at) < radius);
        let mut ends = Vec::new();
        for &tile in castles.flat_map(|p| &p.left) {
            let ring = &planet.tiles.neighbours[tile];
            for (k, &next) in ring.iter().enumerate() {
                if farmed(next) {
                    continue;
                }
                let corner = |beside: usize| {
                    (centres[tile] + centres[next] + centres[ring[beside % ring.len()]]).normalize()
                };
                ends.extend([corner(k + ring.len() - 1), corner(k + 1)]);
            }
        }
        ends
    }

    /// New life begins here, if there is living soil and room for it.
    fn begin(&mut self, centre: usize, rng: &mut Rng, climate: &Climate, planet: &Planet) {
        let around = || planet.tiles.within(planet.tiles.centres[centre], ROOM);
        if planet.soil[centre] < 1.0
            || !planet.is_habitable(climate, centre)
            || !around().iter().all(|&t| self.is_empty(t))
        {
            return;
        }
        let i = self.patches.len();
        self.slots[centre] = Slot::Patch(i as u32);
        self.patches.push(Patch {
            prize: Prize::Forest,
            centre,
            left: vec![centre],
            turns: 0.0,
            struck: false,
        });
        for _ in 1..SEEDLING {
            self.spread(i, rng, climate, planet);
        }
    }

    /// Lays out the land of a civilization around its centre.
    fn lay_out(&mut self, i: usize, planet: &Planet) {
        let Patch { prize, centre, .. } = self.patches[i];
        let built = match prize {
            Prize::City => 1,
            Prize::Citadel => CITADEL,
            _ => 0,
        };
        for (off, ring) in planet.tiles.rings(centre, HINTERLAND).iter().enumerate() {
            for &tile in ring {
                // The same random number for a tile every time.
                let luck = (tile as u32).wrapping_mul(0x9E37_79B9) as f32 / u32::MAX as f32;
                self.works[tile] = match prize {
                    Prize::Castle => Work::Farm,
                    _ if off <= built => Work::District,
                    _ if luck < TOWN_SHARE => Work::Town,
                    _ => Work::Farm,
                };
            }
        }
        if prize == Prize::Castle {
            return;
        }
        // Three highways run straight out.
        for &first in planet.tiles.neighbours[centre].iter().step_by(2) {
            let (mut from, mut tile) = (centre, first);
            for off in 1..=HINTERLAND {
                if planet.tiles.is_peak(tile) {
                    break;
                }
                if off > built {
                    self.works[tile] = Work::Highway;
                }
                (from, tile) = (tile, planet.tiles.exit(from, tile, Steer::Straight));
            }
        }
    }

    /// One turn: life begins on soil and spreads, and what lasts long enough turns into
    /// farms, towns and at last a citadel. Floods, magma and great heat kill it. Under snow it
    /// only waits.
    pub fn turn(&mut self, rng: &mut Rng, climate: &Climate, planet: &mut Planet) {
        for centre in self.fallen.drain(..) {
            planet.abandon_citadel(centre);
        }
        for i in (0..self.rocks.len()).rev() {
            if planet.magma[self.rocks[i].tile] > 0.0 {
                self.remove_rock(i);
            }
        }
        let mut dying = Vec::new();
        for tile in self.patches.iter().flat_map(|p| p.left.iter().copied()) {
            let scorched = !planet.is_habitable(climate, tile) && !planet.is_cold(climate, tile);
            if planet.is_barren(tile) || (scorched && rng.unit() < SCORCHED) {
                dying.push(tile);
            }
        }
        for tile in dying {
            self.clear(tile);
        }

        for i in 0..self.patches.len() {
            let patch = &mut self.patches[i];
            if patch.struck || planet.is_cold(climate, patch.centre) {
                continue;
            }
            let tropical = 1.0 - planet.tiles.centres[patch.centre].y.powi(2);
            patch.turns += PACE.0 + PACE.1 * tropical.powi(2);
            if let Some((next, turns)) = patch.prize.next()
                && patch.turns >= turns
                && patch.left.len() * 3 >= patch.prize.full_size() * 2
                && rng.unit() < BUILDS
                && self.is_supported(i, next, planet)
                && (next != Prize::Citadel || planet.build_citadel(climate, self.patches[i].centre))
            {
                self.patches[i].prize = next;
                self.lay_out(i, planet);
            }
            for _ in 0..2 {
                if self.patches[i].left.len() < self.patches[i].prize.full_size() {
                    self.spread(i, rng, climate, planet);
                }
            }
        }

        for i in 0..self.patches.len() {
            if self.patches[i].prize == Prize::Citadel && rng.unit() < BUILDS {
                self.join(i, planet);
            }
        }

        // Life begins beside water.
        let shore = &planet.damp_tiles;
        for _ in 0..shore.len().div_ceil(SHORE_PER_TRY).min(MOST_TRIES) {
            if let Some(&centre) = shore.get((rng.unit() * shore.len() as f32) as usize) {
                self.begin(centre, rng, climate, planet);
            }
        }
        // From there on, settlements found others not far away.
        for i in 0..self.patches.len() {
            let Patch {
                prize,
                centre,
                struck,
                ..
            } = self.patches[i];
            if prize == Prize::Forest || struck || rng.unit() > SETTLES {
                continue;
            }
            let here = planet.tiles.centres[centre];
            let east = here.any_orthonormal_vector();
            let bearing = rng.between(0.0, std::f32::consts::TAU);
            let way = east * bearing.cos() + here.cross(east) * bearing.sin();
            let to = here + way * rng.range(SETTLE) * TILE_WIDTH;
            self.begin(planet.tiles.at(to.normalize()), rng, climate, planet);
        }
    }

    /// Clears these hexagons under a glacier. Returns what that earns: every rock and each
    /// patch that fell, with its power.
    pub fn sweep(&mut self, tiles: &[usize]) -> Vec<(Prize, f32)> {
        let mut won = Vec::new();
        for &tile in tiles {
            if let Slot::Patch(i) = self.slots[tile] {
                self.patches[i as usize].struck = true;
            }
            won.extend(self.clear(tile));
        }
        won
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MILD: Climate = Climate {
        age: 5_000.0,
        heat: 0.45,
        sun_expansion: 0.0,
        deluge: false,
    };

    /// A planet with a river running into lakes, and the life that gathers there.
    fn world(turns: u32) -> (Planet, Life, Rng) {
        let (mut planet, mut rng) = (Planet::new(5), Rng::new(5));
        let mut life = Life::default();
        let source = planet.tiles.at(Vec3::new(0.7, 0.1, 0.5).normalize());
        for turn in 0..turns {
            let climate = Climate {
                age: MILD.age + 20.0 * turn as f32,
                ..MILD
            };
            planet.pour(source, 20.0, climate.age);
            planet.turn(&mut rng, &climate);
            life.turn(&mut rng, &climate, &mut planet);
        }
        (planet, life, rng)
    }

    /// Every hexagon and list entry must agree about what is where.
    fn check(life: &Life) {
        let mut covered = 0;
        for (i, rock) in life.rocks.iter().enumerate() {
            assert!(life.slots[rock.tile] == Slot::Rock(i as u32));
            covered += 1;
        }
        for (i, patch) in life.patches.iter().enumerate() {
            assert!(!patch.left.is_empty());
            for &tile in &patch.left {
                assert!(life.slots[tile] == Slot::Patch(i as u32));
                covered += 1;
            }
        }
        let filled = life.slots.iter().filter(|s| **s != Slot::Empty).count();
        assert_eq!(filled, covered);
    }

    #[test]
    fn forests_fall_with_their_last_hexagon_and_civilizations_with_their_centre() {
        let (_, mut life, _) = world(150);
        let mut fallen = [0; 6];
        while let Some(patch) = life.patches.last() {
            let (prize, centre, mut tiles) = (patch.prize, patch.centre, patch.left.clone());
            tiles.retain(|&t| t != centre);
            let outskirts = if prize == Prize::Forest {
                tiles.len()
            } else {
                2
            };
            for tile in &tiles[..outskirts] {
                assert!(life.sweep(&[*tile]).is_empty(), "{prize:?} paid too early");
            }
            let last = life.patches.last().unwrap().centre;
            assert_eq!(life.sweep(&[last]), [(prize, 1.0)]);
            assert!(tiles.iter().all(|&t| life.is_empty(t)), "nothing is left");
            fallen[prize as usize] += 1;
            check(&life);
        }
        assert!(fallen[2..5].iter().all(|&n| n > 0), "{fallen:?}");
    }

    #[test]
    fn citadels_stand_on_flat_ground_inside_a_moat_of_magma() {
        let (mut planet, mut life, mut rng) = world(420);
        let citadels = life.patches.iter().filter(|p| p.prize == Prize::Citadel);
        let centres: Vec<usize> = citadels.map(|p| p.centre).collect();
        assert!(!centres.is_empty());
        let mut filled = 0;
        for (i, patch) in life.patches.iter().enumerate() {
            if patch.prize != Prize::Citadel {
                continue;
            }
            let crossings = life.crossings(i, &planet);
            for t in planet
                .tiles
                .rings(patch.centre, CITADEL + 1)
                .swap_remove(CITADEL + 1)
            {
                assert!(planet.magma[t] > 1.0 || crossings.contains(&t) || !planet.is_moat(t));
                filled += (planet.magma[t] == 0.0) as usize;
            }
        }
        println!(
            "{} citadels, {filled} hexagons of moat filled",
            centres.len()
        );
        assert!(filled > 0, "neighbours are joined");
        let moat = planet
            .tiles
            .rings(centres[0], CITADEL + 1)
            .swap_remove(CITADEL + 1);
        life.sweep(&[centres[0]]);
        life.turn(&mut rng, &MILD, &mut planet);
        // From here without life, as a city nearby may now raise a citadel of its own.
        for _ in 0..40 {
            planet.turn(&mut rng, &MILD);
        }
        // A city nearby may at once raise a citadel of its own, whose moat can share a side with this.
        let standing = life.patches.iter().filter(|p| p.prize == Prize::Citadel);
        let shared: Vec<usize> = standing
            .flat_map(|p| {
                planet
                    .tiles
                    .rings(p.centre, CITADEL + 1)
                    .swap_remove(CITADEL + 1)
            })
            .collect();
        let mut old = moat.iter().filter(|t| !shared.contains(t));
        assert!(old.all(|&t| planet.magma[t] < 0.5), "it sets again");
    }

    #[test]
    fn life_begins_near_water_and_grows_into_civilizations() {
        let mut dry = Planet::new(5);
        let mut life = Life::default();
        life.turn(&mut Rng::new(1), &MILD, &mut dry);
        assert!(life.patches.is_empty(), "bare rock has no life");
        let mut best = 0;
        for turns in [20, 60, 180, 420] {
            let (planet, life, _) = world(turns);
            check(&life);
            let count = |prize| life.patches.iter().filter(|p| p.prize == prize).count();
            let counts = Prize::ALL.map(count);
            println!(
                "{turns} turns: {counts:?}, {} hexagons under water, {} alive",
                planet.count_water(),
                life.count_living()
            );
            let stage = counts.iter().rposition(|&n| n > 0).unwrap();
            assert!(stage >= best, "life moves on");
            best = stage;
            for patch in &life.patches {
                assert!(patch.left.iter().all(|&t| !planet.is_barren(t)));
                assert!(patch.left.len() <= patch.prize.full_size());
            }
        }
        assert_eq!(best, Prize::Citadel as usize);
    }

    #[test]
    fn civilizations_cluster_with_citadels_at_the_heart() {
        let (planet, life, _) = world(420);
        let at = |p: &Patch| planet.tiles.centres[p.centre];
        let near = |p: &Patch, reach: f32| -> Vec<&Patch> {
            let others = life.patches.iter().filter(|o| o.centre != p.centre);
            others.filter(|o| at(o).distance(at(p)) < reach).collect()
        };
        let lonely = life
            .patches
            .iter()
            .filter(|p| near(p, 16.0 * TILE_WIDTH).is_empty());
        let lonely = lonely.count();
        println!("{lonely} of {} stand alone", life.patches.len());
        assert!(lonely * 10 < life.patches.len());
        let citadels = life.patches.iter().filter(|p| p.prize == Prize::Citadel);
        let mut seen = 0;
        for citadel in citadels {
            let around = near(citadel, REGION);
            let cities = around.iter().filter(|p| p.prize == Prize::City).count();
            println!("a citadel among {}, {cities} of them cities", around.len());
            assert!(around.len() >= CITADEL_NEEDS && cities >= CITADEL_CITIES);
            assert!(around.iter().all(|p| p.prize != Prize::Citadel));
            seen += 1;
        }
        assert!(seen > 0);
    }

    #[test]
    fn castles_wall_in_their_farmland_and_neighbours_share_a_wall() {
        let planet = Planet::new(5);
        let tiles = planet.tiles;
        let here = tiles.at(Vec3::new(0.7, 0.1, 0.5).normalize());
        let next = tiles.exit(tiles.neighbours[here][0], here, Steer::Straight);
        let mut life = Life::default();
        let mut settle = |centre: usize| {
            life.slots[centre] = Slot::Patch(life.patches.len() as u32);
            life.patches.push(Patch {
                prize: Prize::Castle,
                centre,
                left: vec![centre],
                turns: 0.0,
                struck: false,
            });
            life.walls(&planet, tiles.centres[here], 0.1).len() / 2
        };
        assert_eq!(settle(here), 6);
        assert_eq!(settle(next), 10, "none between the two");
    }

    #[test]
    fn asteroids_clear_life_and_leave_one_rock() {
        let (planet, mut life, _) = world(60);
        let centre = life.patches[0].centre;
        let tiles = planet
            .tiles
            .within(planet.tiles.centres[centre], 9.0 * TILE_WIDTH);
        life.strike(&tiles, centre, Prize::Meteorite, 2.0);
        check(&life);
        assert_eq!(life.sweep(&tiles), [(Prize::Meteorite, 2.0)]);
        assert!(tiles.iter().all(|&t| life.is_empty(t)));
    }

    #[test]
    fn a_struck_patch_stops_spreading_and_cold_only_pauses_it() {
        let (mut planet, mut life, mut rng) = world(60);
        // Not its centre, or a civilization would fall.
        let first = *life.patches[0].left.last().unwrap();
        life.sweep(&[first]);
        let left = life.patches[0].left.len();
        life.turn(
            &mut rng,
            &Climate {
                age: 6_200.0,
                ..MILD
            },
            &mut planet,
        );
        assert!(life.patches[0].left.len() <= left);
        let alive = life.count_living();
        let ice = Climate {
            age: 6_220.0,
            heat: -0.5,
            ..MILD
        };
        for _ in 0..50 {
            life.turn(&mut rng, &ice, &mut planet);
        }
        assert_eq!(life.count_living(), alive);
    }
}

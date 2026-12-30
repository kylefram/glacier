//! What people and animals do on the living land. Herds roam it, settlements live off the farms
//! around them and grow outward from town to city to metropolis and beyond, and roads join them.
//! Ice, floods and magma undo all of it, one hexagon at a time.

use crate::Rng;
use crate::climate::Climate;
use crate::life::{FARM, FOREST, GRASS, Life};
use crate::params::town::*;
use crate::planet::{DAMP_EVERY, FREEZING, Planet};
use crate::tiles::{TILE_WIDTH, TileHasher};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::BuildHasherDefault;

#[derive(Clone, Serialize, Deserialize)]
pub struct Herd {
    /// Never used again, to tell herds apart.
    pub id: u32,
    pub tile: u32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Town {
    /// The hexagon in its middle.
    pub tile: u32,
    pub people: f32,
    /// 0 for a town, then city, metropolis and city of the future.
    pub level: u8,
}

impl Town {
    pub fn reach(&self) -> f32 {
        (FOOTPRINT[self.level as usize] + 0.2) * TILE_WIDTH
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Road {
    pub from: u32,
    pub to: u32,
    pub tiles: Vec<u32>,
    /// The planet minute it was built.
    pub since: f32,
}

#[derive(Default, Serialize, Deserialize)]
pub struct People {
    pub herds: Vec<Herd>,
    named: u32,
    pub towns: Vec<Town>,
    pub roads: Vec<Road>,
    /// The town that looks for a road next.
    turn: usize,
}

/// Whether people can build here at all.
fn is_land(planet: &Planet, climate: &Climate, tile: usize) -> bool {
    !planet.is_sea(tile)
        && !planet.under_ice[tile]
        && !planet.is_molten(climate, tile)
        && !planet.tiles.is_peak(tile)
}

impl People {
    /// Whether a new town would have room here.
    pub fn has_room(&self, planet: &Planet, tile: usize) -> bool {
        let centres = &planet.tiles.centres;
        let near = |t: &Town| centres[t.tile as usize].distance(centres[tile]) < APART * TILE_WIDTH;
        self.towns.len() < MOST && !self.towns.iter().any(near)
    }

    pub fn found(&mut self, tile: usize) {
        self.towns.push(Town {
            tile: tile as u32,
            people: 0.0,
            level: 0,
        });
    }
}

impl Life {
    /// Looks at every herd, town and road once in DAMP_EVERY turns, which `phase` counts.
    pub fn live(&mut self, rng: &mut Rng, climate: &Climate, planet: &Planet, phase: u32) {
        let mut people = std::mem::take(&mut self.people);
        let mut i = 0;
        people.towns.retain_mut(|town| {
            i += 1;
            i % DAMP_EVERY != phase || self.settle(town, climate, planet)
        });
        if phase == 0 {
            self.roam(&mut people, rng, planet);
            let stands = |t: &u32| self.stage[*t as usize] > FARM;
            let open = |t: &u32| is_land(planet, climate, *t as usize);
            let whole = |r: &Road| [r.from, r.to].iter().all(stands) && r.tiles.iter().all(open);
            people.roads.retain(whole);
            people.join(climate, planet);
        }
        self.people = people;
    }

    /// Herds appear once enough is alive, and wander from green hexagon to green hexagon.
    fn roam(&self, people: &mut People, rng: &mut Rng, planet: &Planet) {
        let green = |t: usize| (GRASS..=FOREST).contains(&self.stage[t]);
        people.herds.retain_mut(|herd| {
            if rng.unit() < ROAMS {
                let ring = &planet.tiles.neighbours[herd.tile as usize];
                let next = ring[(rng.unit() * ring.len() as f32) as usize];
                if green(next) {
                    herd.tile = next as u32;
                }
            }
            green(herd.tile as usize)
        });
        let alive = self.living();
        let room = (alive.len() / HERD_SPACE).min(HERDS);
        for _ in people.herds.len()..room.min(people.herds.len() + 2) {
            let tile = alive[(rng.unit() * alive.len() as f32) as usize];
            if green(tile as usize) {
                people.named += 1;
                people.herds.push(Herd {
                    id: people.named,
                    tile,
                });
            }
        }
    }

    /// A town grows with the farms around it, and shrinks with every hexagon it loses. Returns false
    /// once its middle is gone.
    fn settle(&mut self, town: &mut Town, climate: &Climate, planet: &Planet) -> bool {
        let tile = town.tile as usize;
        let middle = planet.tiles.centres[tile];
        let own = planet.tiles.within(middle, town.reach());
        if self.stage[tile] <= FARM {
            // The rest of it falls to ruin.
            for t in own {
                self.stage[t] = self.stage[t].min(GRASS);
            }
            return false;
        }
        if planet.warmth(climate, tile) < FREEZING {
            return true;
        }
        let stands = |&&t: &&usize| self.stage[t] > FARM;
        let lost = 1.0 - own.iter().filter(stands).count() as f32 / own.len() as f32;
        // Land that cannot be built on is no loss, so only a sudden hole is felt.
        let could = own.iter().filter(|&&t| is_land(planet, climate, t)).count() as f32;
        let could = 1.0 - could / own.len() as f32;
        town.people *= 1.0 - 0.5 * (lost - could).max(0.0);
        let around = planet
            .tiles
            .within(middle, town.reach() + FIELDS * TILE_WIDTH);
        let fields = around.iter().filter(|&&t| self.stage[t] >= FARM).count();
        town.people += GROWTH * fields as f32 / around.len() as f32;

        let level = PEOPLE.iter().rposition(|&least| town.people >= least);
        let before = town.reach();
        town.level = level.unwrap_or(0) as u8;
        for &t in &own {
            // What a shrinking town gives up goes back to the farmers.
            if planet.tiles.centres[t].distance(middle) > town.reach() && before > town.reach() {
                self.stage[t] = self.stage[t].min(FARM);
            }
        }
        let stage = FARM + 1 + town.level;
        for t in planet.tiles.within(middle, town.reach()) {
            if is_land(planet, climate, t) && self.stage[t] != stage {
                self.build(t, stage);
            }
        }
        true
    }

    /// The head of a glacier eats the herds within `reach` of a place. Returns how many.
    pub fn hunt(&mut self, planet: &Planet, at: glam::Vec3, reach: f32) -> usize {
        let before = self.people.herds.len();
        let centres = &planet.tiles.centres;
        let herds = &mut self.people.herds;
        herds.retain(|herd| centres[herd.tile as usize].distance(at) > reach);
        before - herds.len()
    }
}

impl People {
    /// One town at a time looks for the nearest others that it has no road to yet.
    fn join(&mut self, climate: &Climate, planet: &Planet) {
        if self.towns.len() < 2 {
            return;
        }
        self.turn = (self.turn + 1) % self.towns.len();
        let from = self.towns[self.turn].tile;
        let centres = &planet.tiles.centres;
        let away = |t: u32| centres[t as usize].distance(centres[from as usize]) / TILE_WIDTH;
        let near = self.towns.iter().map(|t| t.tile).filter(|&t| t != from);
        let mut near: Vec<u32> = near.filter(|&t| away(t) < ROAD_REACH).collect();
        near.sort_by(|&a, &b| away(a).total_cmp(&away(b)));
        let joined = |a: u32, b: u32| {
            let mut roads = self.roads.iter();
            roads.any(|r| (r.from, r.to) == (a, b) || (r.from, r.to) == (b, a))
        };
        let next = near.into_iter().take(ROADS_EACH);
        let to = next.into_iter().find(|&t| !joined(from, t));
        if let Some(to) = to
            && let Some(tiles) = way(climate, planet, from as usize, to as usize)
        {
            self.roads.push(Road {
                from,
                to,
                tiles,
                since: climate.minute,
            });
        }
    }
}

/// The easiest way for a road between two hexagons: over dry land, around steep ground. None if there
/// is none nearby.
fn way(climate: &Climate, planet: &Planet, from: usize, to: usize) -> Option<Vec<u32>> {
    let tiles = planet.tiles;
    let left = |t: usize| tiles.centres[t].distance(tiles.centres[to]) / TILE_WIDTH;
    let rank = |cost: f32, t: usize| Reverse(((cost + left(t)) * 1000.0) as u64);
    let mut reached: HashMap<usize, (f32, usize), BuildHasherDefault<TileHasher>> =
        HashMap::default();
    reached.insert(from, (0.0, from));
    let mut open = BinaryHeap::from([(rank(0.0, from), from)]);
    for _ in 0..ROAD_SEARCH {
        let (_, tile) = open.pop()?;
        if tile == to {
            let mut way = vec![to as u32];
            let mut at = to;
            while at != from {
                at = reached[&at].1;
                way.push(at as u32);
            }
            way.reverse();
            return Some(way);
        }
        let cost = reached[&tile].0;
        for &next in &tiles.neighbours[tile] {
            if !is_land(planet, climate, next) {
                continue;
            }
            let cost = cost + 1.0 + ROAD_CLIMB * planet.slope(tile, next).abs();
            if reached.get(&next).is_none_or(|known| cost < known.0) {
                reached.insert(next, (cost, tile));
                open.push((rank(cost, next), next));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::life::BARE;
    use crate::planet::TURN;

    #[test]
    fn a_town_grows_through_every_stage_joins_others_and_falls_to_ice() {
        let mut planet = Planet::new(4);
        planet.shut_rifts();
        let (mut rng, mut life) = (Rng::new(4), Life::default());
        let tiles = planet.tiles;
        let at = |minute: f32| Climate {
            minute,
            heat: 0.45,
            swelling: 0.0,
        };
        // Two villages amid farms on the flat.
        let middle = (0..tiles.centres.len())
            .filter(|&t| tiles.centres[t].y.abs() < 0.3 && !tiles.is_peak(t))
            .find(|&t| planet.warmth(&at(0.0), t) > FREEZING)
            .unwrap();
        let place = tiles.centres[middle];
        for tile in tiles.within(place, 40.0 * TILE_WIDTH) {
            life.build(tile, FARM);
        }
        let other = tiles.at((place + place.cross(glam::Vec3::Y) * 25.0 * TILE_WIDTH).normalize());
        for tile in [middle, other] {
            life.build(tile, FARM + 1);
            life.people.found(tile);
        }
        let mut reached = vec![];
        for i in 0..(40.0 / TURN) as u32 {
            let minute = i as f32 * TURN;
            life.live(&mut rng, &at(minute), &planet, i % DAMP_EVERY);
            if life.people.towns[0].level as usize == reached.len() {
                reached.push(minute);
            }
        }
        println!("levels at {reached:.1?}, {} roads", life.people.roads.len());
        assert_eq!(reached.len(), 4);
        assert_eq!(life.people.roads.len(), 1);
        let road = &life.people.roads[0].tiles;
        assert!(
            road.windows(2)
                .all(|w| tiles.neighbours[w[0] as usize].contains(&(w[1] as usize)))
        );
        assert!(life.count(FARM + 4) > 40);

        // Losing a part shrinks it, and losing the middle ends it and its road.
        let before = life.people.towns[0].people;
        for &tile in &tiles.within(place, 9.0 * TILE_WIDTH) {
            if tiles.centres[tile].y > place.y + TILE_WIDTH {
                planet.under_ice[tile] = true;
                life.kill(tile);
            }
        }
        // Water and ice both take land for good while they lie there.
        (0..DAMP_EVERY).for_each(|p| life.live(&mut rng, &at(41.0), &planet, p));
        assert!(life.people.towns[0].people <= before + 1.0);
        life.kill(middle);
        (1..=DAMP_EVERY).for_each(|p| life.live(&mut rng, &at(41.1), &planet, p % DAMP_EVERY));
        assert!(life.people.towns.len() == 1 && life.people.roads.is_empty());
        assert!(
            tiles
                .within(place, 3.0 * TILE_WIDTH)
                .iter()
                .all(|&t| life.stage[t] <= GRASS)
        );
        assert!(life.stage[middle] == BARE);
    }
}

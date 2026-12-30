//! What people and animals do on the living land. Herds roam it, settlements live off the farms
//! around them and grow outward from town to city to metropolis and beyond, and roads join them.
//! Ice, floods and magma undo all of it, one hexagon at a time.

use crate::Rng;
use crate::climate::Climate;
use crate::life::{FARM, FOREST, GRASS, Life, MEGA};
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
    /// Never used again, to tell towns apart.
    pub id: u32,
    /// The hexagon in its middle.
    pub tile: u32,
    pub people: f32,
    /// 0 for a town, then city, metropolis, city of the future and mega-city.
    pub level: u8,
    /// The hexagons that magma added beyond its round shape. All of them, for a mega-city.
    pub sprawl: Vec<u32>,
    /// The most hexagons it has had as a mega-city.
    pub most: usize,
}

impl Town {
    pub fn is_mega(&self) -> bool {
        FARM + 1 + self.level == MEGA
    }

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
    /// Magma beside cities, which becomes part of them once it has set.
    pub forge: Vec<u32>,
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
        self.named += 1;
        self.towns.push(Town {
            id: self.named,
            tile: tile as u32,
            people: 0.0,
            level: 0,
            sprawl: Vec::new(),
            most: 0,
        });
    }
}

impl Life {
    /// Looks at every herd, town and road once in DAMP_EVERY turns, which `phase` counts.
    pub fn live(&mut self, rng: &mut Rng, climate: &Climate, planet: &mut Planet, phase: u32) {
        let mut people = std::mem::take(&mut self.people);
        let mut i = 0;
        people.towns.retain_mut(|town| {
            i += 1;
            if i % DAMP_EVERY != phase {
                true
            } else if town.is_mega() {
                self.sprawl(town, &mut people.forge, rng, climate, planet)
            } else {
                self.settle(town, climate, planet)
            }
        });
        self.harden(&mut people, climate, planet);
        let planet = &*planet;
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
            let sprawl = town.sprawl.iter().map(|&t| t as usize);
            for t in own.into_iter().chain(sprawl) {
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
                self.owner[t] = town.id;
            }
        }
        town.sprawl.retain(|&t| self.stage[t as usize] > FARM);
        for &t in &town.sprawl {
            self.stage[t as usize] = stage;
        }
        if town.is_mega() {
            // From here on it has no middle that it depends on.
            let own = own.iter().filter(|&&t| self.stage[t] == MEGA);
            town.sprawl.extend(own.map(|&t| t as u32));
            town.sprawl.sort_unstable();
            town.sprawl.dedup();
        }
        true
    }

    /// A mega-city pours magma onto the land around it. Returns false once nothing is left of it.
    fn sprawl(
        &mut self,
        town: &mut Town,
        forge: &mut Vec<u32>,
        rng: &mut Rng,
        climate: &Climate,
        planet: &mut Planet,
    ) -> bool {
        town.sprawl.retain(|&t| self.stage[t as usize] == MEGA);
        let count = town.sprawl.len();
        if count == 0 {
            return false;
        }
        town.most = town.most.max(count);
        if self.stage[town.tile as usize] != MEGA {
            town.tile = town.sprawl[count / 2];
        }
        if count >= MEGA_MOST {
            return true;
        }
        for _ in 0..(count as f32 * FORGES).ceil() as usize {
            let from = town.sprawl[(rng.unit() * count as f32) as usize] as usize;
            let ring = &planet.tiles.neighbours[from];
            let to = ring[(rng.unit() * ring.len() as f32) as usize];
            let free = self.stage[to] <= FARM && is_land(planet, climate, to);
            if free && !planet.is_cold(climate, to) {
                planet.glow(to, climate, self);
                forge.push(to as u32);
            }
        }
        true
    }

    /// Magma that has set beside a city becomes another hexagon of it.
    fn harden(&mut self, people: &mut People, climate: &Climate, planet: &Planet) {
        let towns = &mut people.towns;
        people.forge.retain(|&t| {
            let tile = t as usize;
            if planet.is_molten(climate, tile) {
                return true;
            }
            let ring = planet.tiles.neighbours[tile].iter();
            let beside = ring.copied().find(|&n| self.stage[n] > FARM);
            if let Some(beside) = beside
                && self.stage[tile] <= FARM
                && is_land(planet, climate, tile)
                && let Some(town) = towns.iter_mut().find(|t| t.id == self.owner[beside])
                && (town.is_mega() || town.sprawl.len() < FED)
            {
                self.build(tile, FARM + 1 + town.level);
                self.owner[tile] = town.id;
                town.sprawl.push(t);
                town.people += FEEDS;
            }
            false
        });
    }

    pub fn is_beside_city(&self, planet: &Planet, tile: usize) -> bool {
        let mut ring = planet.tiles.neighbours[tile].iter();
        ring.any(|&t| self.stage[t] > FARM)
    }

    /// Whether the hexagon that a glacier just ate was the last one of a great mega-city.
    pub fn has_fallen(&mut self, tile: usize) -> bool {
        let towns = &mut self.people.towns;
        let Some(i) = towns.iter().position(|t| t.id == self.owner[tile]) else {
            return false;
        };
        let stands = |&t: &u32| self.stage[t as usize] == MEGA;
        let fallen = !towns[i].sprawl.iter().any(stands);
        fallen && towns.remove(i).most >= PORTAL_FROM
    }

    /// Puts a mega-city on these hexagons, for tests.
    #[cfg(test)]
    pub fn raise_mega(&mut self, tiles: &[usize]) {
        self.people.found(tiles[0]);
        let town = self.people.towns.last_mut().unwrap();
        (town.level, town.people, town.most) = (MEGA - FARM - 1, 1e3, PORTAL_FROM);
        town.sprawl = tiles.iter().map(|&t| t as u32).collect();
        let id = town.id;
        for &tile in tiles {
            self.build(tile, MEGA);
            self.owner[tile] = id;
        }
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
            life.live(&mut rng, &at(minute), &mut planet, i % DAMP_EVERY);
            if life.people.towns[0].level as usize == reached.len() {
                reached.push(minute);
            }
            if reached.len() == 4 {
                break;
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
        (0..DAMP_EVERY).for_each(|p| life.live(&mut rng, &at(41.0), &mut planet, p));
        assert!(life.people.towns[0].people <= before + 1.0);
        life.kill(middle);
        (1..=DAMP_EVERY).for_each(|p| life.live(&mut rng, &at(41.1), &mut planet, p % DAMP_EVERY));
        assert!(life.people.towns.len() == 1 && life.people.roads.is_empty());
        assert!(
            tiles
                .within(place, 3.0 * TILE_WIDTH)
                .iter()
                .all(|&t| life.stage[t] <= GRASS)
        );
        assert!(life.stage[middle] == BARE);

        // The other one goes on to become a mega-city, and keeps every hexagon it had.
        for i in 0..(20.0 / TURN) as u32 {
            let climate = at(42.0 + i as f32 * TURN);
            life.live(&mut rng, &climate, &mut planet, i % DAMP_EVERY);
        }
        assert!(life.people.towns[0].is_mega() && life.count(MEGA) > 60);
        assert_eq!(life.count(FARM + 4), 0);
    }

    #[test]
    fn magma_becomes_city_beside_a_city_and_mega_cities_spread_and_heal() {
        let mut planet = Planet::new(4);
        planet.shut_rifts();
        let (mut rng, mut life) = (Rng::new(4), Life::default());
        let at = |minute: f32| Climate {
            minute,
            heat: 0.45,
            swelling: 0.0,
        };
        let tiles = planet.tiles;
        let flat = |&t: &usize| tiles.centres[t].y.abs() < 0.3 && !tiles.is_peak(t);
        let middle = (0..tiles.centres.len()).find(flat).unwrap();
        let near = tiles.within(tiles.centres[middle], 2.2 * TILE_WIDTH);
        life.raise_mega(&near);
        let mut minute = 0.0;
        let mut turns = |planet: &mut Planet, life: &mut Life, minutes: f32| {
            for i in 0..(minutes / TURN) as u32 {
                minute += TURN;
                life.live(&mut rng, &at(minute), planet, i % DAMP_EVERY);
            }
        };
        turns(&mut planet, &mut life, 5.0);
        let grown = life.count(MEGA);
        println!("{} hexagons became {grown}", near.len());
        assert!(grown > 3 * near.len());
        // It outlives the loss of its middle, and closes the hole.
        for &tile in &near {
            life.kill(tile);
        }
        turns(&mut planet, &mut life, 5.0);
        assert!(life.count(MEGA) > grown && life.stage[middle] == MEGA);

        // An ordinary town only grows this way where magma reaches it.
        let mut life = Life::default();
        life.people.found(middle);
        life.build(middle, FARM + 1);
        life.owner[middle] = life.people.towns[0].id;
        let beside = tiles.neighbours[middle][0];
        planet.glow(beside, &at(20.0), &mut life);
        life.people.forge.push(beside as u32);
        life.live(&mut rng, &at(20.0), &mut planet, 0);
        assert!(life.stage[beside] <= FARM, "still hot");
        life.live(&mut rng, &at(21.0), &mut planet, 0);
        assert!(life.stage[beside] > FARM && life.people.towns[0].sprawl.len() == 1);
    }
}

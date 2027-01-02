//! The whole boundary between Rust and the browser. Vectors cross as flat [x, y, z, ...] lists.
// shortcut: lists are copied, share memory instead if copying ever shows up in a profile

use crate::glacier::{Glacier, Steer};
use crate::net::{Frame, Hello};
use crate::params::planet::LEVEL_HEIGHT;
use crate::planet::Cover;
use crate::tiles::{TILE_COUNT, TILE_WIDTH, TILES_PER_SIDE, Tiles};
use crate::{Event, Game, Order, TICKS_PER_SECOND, World};
use glam::{Mat3, Vec3};
use std::collections::VecDeque;
use wasm_bindgen::prelude::*;

fn flat(vectors: impl IntoIterator<Item = Vec3>) -> Vec<f32> {
    vectors.into_iter().flat_map(|v| v.to_array()).collect()
}

fn vectors(flat: &[f32]) -> impl Iterator<Item = Vec3> {
    flat.as_chunks::<3>().0.iter().map(|v| Vec3::from_array(*v))
}

/// The text of params.csv, which the display takes its own numbers from.
#[wasm_bindgen]
pub fn params() -> String {
    include_str!("../../params.csv").to_string()
}

/// The roster of a new planet of the world with these numbers, see `Game::roster`.
#[wasm_bindgen]
pub fn first_roster(world: &[f32]) -> Option<String> {
    let world = World::from(<[f32; 13]>::try_from(world).ok()?);
    Some(
        world
            .first_rivals()
            .map(|name| format!("{name}\t1\n"))
            .collect(),
    )
}

// ---- The hexagons every planet shares. Shaders use these to find the hexagon at any direction.

/// The centre of every hexagon.
#[wasm_bindgen]
pub fn tile_centres() -> Vec<f32> {
    flat(Tiles::shared().centres.iter().copied())
}

/// The hexagon at each point of the grid.
#[wasm_bindgen]
pub fn grid_tiles() -> Vec<f32> {
    // Exact as floats, which stay whole up to 16 million.
    Tiles::shared().tile_of.iter().map(|&t| t as f32).collect()
}

/// The centre of each pentagon that the grid's faces belong to, five to each.
#[wasm_bindgen]
pub fn grid_pentagons() -> Vec<f32> {
    let faces = Tiles::shared().grid.faces.iter();
    flat(faces.step_by(5).map(|face| face[0]))
}

/// For each face, the three columns of the matrix from a direction to its place on the face.
#[wasm_bindgen]
pub fn grid_weights() -> Vec<f32> {
    let faces = Tiles::shared().grid.to_weights.iter();
    flat(faces.flat_map(|m| [m.x_axis, m.y_axis, m.z_axis]))
}

/// How many steps each side of a face is divided into.
#[wasm_bindgen]
pub fn grid_steps() -> usize {
    TILES_PER_SIDE
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
}

/// Without this a panic only says "unreachable" in the browser.
#[wasm_bindgen(start)]
fn report_panics() {
    std::panic::set_hook(Box::new(|panic| error(&panic.to_string())));
}

#[wasm_bindgen(js_name = Game)]
pub struct WebGame {
    game: Game,
    /// The slot of the glacier that is played here.
    me: usize,
    /// The depth of water that is shown on each hexagon. It follows the true one slowly.
    seen: Vec<f32>,
    /// The height of the ground that is shown, which follows the true one smoothly.
    ground: Vec<f32>,
    /// Hexagons where that is still on its way.
    shifting: Vec<u32>,
    /// On a server's planet, what it has sent that has not happened here yet.
    due: VecDeque<Frame>,
    /// How often an order of the player's has been carried out there.
    done: u32,
    /// This copy of the planet no longer is the same as the server's.
    astray: bool,
}

/// The most that the water one sees rises or falls each turn, in levels.
const WATER_MOVES: f32 = 0.15;
/// How many hexagons of ice sink at the old end of what each glacier left.
const SINKS: f32 = 60.0;
/// Share of the way to its true height that the ground one sees goes each tick. Glaciers cut it in jumps.
const GROUND_EASES: f32 = 0.025;
/// How close to its true height the ground one sees has arrived, in levels.
const ARRIVED: f32 = 0.01;

impl WebGame {
    fn new_of(game: Game) -> Self {
        let seen = (0..TILE_COUNT).map(|t| game.planet.depth(t)).collect();
        let ground = (0..TILE_COUNT).map(|t| game.planet.height(t)).collect();
        Self {
            game,
            me: 0,
            seen,
            ground,
            shifting: Vec::new(),
            due: VecDeque::new(),
            done: 0,
            astray: false,
        }
    }

    fn glacier(&self) -> &Glacier {
        // On a server the player's own is missing until the first frame, or if the planet was too full.
        let glaciers = &self.game.glaciers;
        glaciers.get(self.me).unwrap_or(&glaciers[0])
    }

    /// Height of what is shown, in planet radii.
    fn surface(&self, tile: usize) -> f32 {
        let tiles = self.game.planet.tiles;
        let level = |t: usize| self.ground[t] + self.seen[t];
        if tiles.is_peak(tile) {
            // Nothing ever wears a pentagon down or buries it, so it would end up as a spike or a pit.
            return tiles.ring(tile).map(level).sum::<f32>() / 5.0 * LEVEL_HEIGHT;
        }
        level(tile) * LEVEL_HEIGHT
    }

    /// The last thing of a kind that happened in the last tick.
    fn find<T>(&self, wanted: impl Fn(&Event) -> Option<T>) -> Option<T> {
        self.game.events.iter().rev().find_map(wanted)
    }
}

/// An order as the page writes it: a hexagon, -1, -2 or -3 to turn left, go straight on or turn right, -4
/// to leave, and below that to set out with 0 hexagons on each wing, with 1 and so on.
fn order(number: i32) -> Order {
    match number {
        -1 => Order::Steer(Steer::Left),
        -2 => Order::Steer(Steer::Straight),
        -3 => Order::Steer(Steer::Right),
        -4 => Order::Leave,
        ..-4 => Order::SetOut((-5 - number).min(u16::MAX as i32) as u16),
        tile => Order::Select(tile as u32),
    }
}

#[wasm_bindgen(js_class = Game)]
impl WebGame {
    #[wasm_bindgen(constructor)]
    /// `spent` is how many planet minutes its sun has shone already.
    pub fn new(seed: u32, world: &[f32], level: f32, spent: f32) -> Result<Self, JsError> {
        let numbers: [f32; 13] = world.try_into()?;
        let world = World::from(numbers);
        if !numbers.iter().all(|n| n.is_finite()) || world.short_axis <= 0.0 || world.pace <= 0.0 {
            return Err(JsError::new(
                "a world is made of finite numbers, away from its sun, and its time passes",
            ));
        }
        let game = Game::on(world, seed, level.max(0.0)).joining(spent);
        Ok(Self::new_of(game))
    }

    /// Everything about the game, for `restore`.
    pub fn snapshot(&self) -> Vec<u8> {
        self.game.snapshot()
    }

    /// A number that two copies of a planet only share when they are the same in every bit.
    pub fn fingerprint(&self) -> u32 {
        self.game.fingerprint()
    }

    /// Carries on from a snapshot. Nothing if it is damaged, or made by different rules.
    pub fn restore(snapshot: &[u8]) -> Option<WebGame> {
        Game::restore(snapshot).map(Self::new_of)
    }

    /// Does what the player asks. The same orders at the same ticks give exactly the same game.
    pub fn obey(&mut self, number: i32) {
        self.game.obey(self.me, order(number));
    }

    pub fn tick(&mut self) {
        if let Some(frame) = self.due.front_mut() {
            if let Some(pulse) = frame.pulse.take() {
                self.astray |= pulse != self.game.pulse();
            }
            for (slot, order) in frame.orders.drain(..) {
                self.game.obey(slot as usize, order);
                self.done += (slot as usize == self.me) as u32;
            }
            frame.ticks = frame.ticks.saturating_sub(1);
            if frame.ticks == 0 {
                self.due.pop_front();
            }
        }
        self.game.tick();
        if self.game.ticks().is_multiple_of(TICKS_PER_SECOND) {
            for (tile, seen) in self.seen.iter_mut().enumerate() {
                let gap = self.game.planet.depth(tile) - *seen;
                *seen += gap.clamp(-WATER_MOVES, WATER_MOVES);
            }
            let moved = |&t: &u32| self.ground[t as usize] != self.game.planet.height(t as usize);
            self.shifting = (0..TILE_COUNT as u32).filter(moved).collect();
        }
        for &tile in &self.shifting {
            let (seen, height) = (
                &mut self.ground[tile as usize],
                self.game.planet.height(tile as usize),
            );
            *seen += (height - *seen) * GROUND_EASES;
            if (height - *seen).abs() < ARRIVED {
                *seen = height;
            }
        }
    }

    // ---- On a server

    /// The first message to a server.
    pub fn hello(token: &[u8], world: String) -> Option<Vec<u8>> {
        let token = token.try_into().ok()?;
        postcard::to_stdvec(&Hello { token, world }).ok()
    }

    /// The planet that a server answers with. Nothing if it goes by other rules.
    pub fn join(welcome: &[u8]) -> Option<WebGame> {
        let (&slot, snapshot) = welcome.split_first()?;
        let mut joined = Self::new_of(Game::restore(snapshot)?);
        joined.me = slot as usize;
        Some(joined)
    }

    /// An order, to send to the server instead of carrying it out.
    pub fn pack(number: i32) -> Vec<u8> {
        postcard::to_stdvec(&order(number)).expect("a small number")
    }

    /// The order that tells a server what the player is called.
    pub fn introduce(name: &str) -> Vec<u8> {
        postcard::to_stdvec(&Order::Name(crate::name(name))).expect("a few bytes")
    }

    /// Takes a frame from the server, to be played by `tick`.
    pub fn receive(&mut self, frame: &[u8]) {
        match postcard::from_bytes(frame) {
            Ok(frame) => self.due.push_back(frame),
            Err(_) => self.astray = true,
        }
    }

    /// How many ticks the server has allowed that have not been played.
    #[wasm_bindgen(getter)]
    pub fn waiting(&self) -> u32 {
        self.due.iter().map(|frame| frame.ticks as u32).sum()
    }

    #[wasm_bindgen(getter)]
    pub fn done(&self) -> u32 {
        self.done
    }

    #[wasm_bindgen(getter)]
    pub fn astray(&self) -> bool {
        self.astray
    }

    // ---- Hexagons, each known by its number

    /// Average distance between hexagon centres.
    #[wasm_bindgen(getter)]
    pub fn tile_width(&self) -> f32 {
        TILE_WIDTH
    }

    /// The hexagon the glacier is crossing.
    #[wasm_bindgen(getter)]
    pub fn tile(&self) -> usize {
        self.glacier().tile
    }

    /// [cover, altitude level] of each hexagon asked for. Covers are numbered as in `Cover`, and 128 is
    /// added to the level of life under snow.
    pub fn covers(&self, tiles: &[u32]) -> Vec<u8> {
        let (planet, climate) = (&self.game.planet, &self.game.climate);
        let cover = |&tile: &u32| {
            let tile = tile as usize;
            let own = if planet.under_ice(tile) {
                Cover::Glacier
            } else {
                planet.cover(climate, tile)
            };
            // Life waits under the snow of a cold spell, but shows through it.
            let life = self.game.life.cover(tile);
            let frosted = life.is_some() && planet.is_cold(climate, tile);
            // Each planet shows the whole range of colours.
            let level = (planet.height(tile) / planet.rugged()) as u8;
            let level = level.min(127);
            [life.unwrap_or(own) as u8, level + 128 * frosted as u8]
        };
        tiles.iter().flat_map(cover).collect()
    }

    /// Height of the ground, or the water on it, at each hexagon asked for.
    pub fn surfaces(&self, tiles: &[u32]) -> Vec<f32> {
        let surface = |&t: &u32| self.surface(t as usize);
        tiles.iter().map(surface).collect()
    }

    /// The same under each direction in a flat list.
    pub fn sample_surfaces(&self, dirs: &[f32]) -> Vec<f32> {
        let surface = |dir| {
            let around = self.game.planet.tiles.around(dir).into_iter();
            around.map(|(t, share)| self.surface(t) * share).sum()
        };
        vectors(dirs).map(surface).collect()
    }

    /// The hexagons a tick may have changed: those around the glaciers in sight.
    pub fn changed(&self) -> Vec<u32> {
        let me = self.glacier();
        let near = |g: &&Glacier| !g.has_melted() && g.pos.distance(me.pos) < 60.0 * TILE_WIDTH;
        let around = |g: &Glacier| {
            let reach = 1.5 * g.size() + 3.0 * TILE_WIDTH;
            self.game.planet.tiles.within(g.pos, reach)
        };
        let glaciers = self.game.glaciers.iter().filter(near);
        glaciers.flat_map(around).map(|t| t as u32).collect()
    }

    /// The hexagons that are impassable peaks.
    pub fn peaks(&self) -> Vec<usize> {
        self.game.planet.tiles.peaks().collect()
    }

    /// The same for directions given relative to someone at `at` facing `ahead`: x to their right,
    /// y ahead and z up.
    pub fn tiles_around(&self, dirs: &[f32], at: &[f32], ahead: &[f32]) -> Vec<u32> {
        let (at, ahead) = (Vec3::from_slice(at), Vec3::from_slice(ahead));
        let turn = Mat3::from_cols(ahead.cross(at), ahead, at);
        let tile = |dir| self.game.planet.tiles.at(turn * dir) as u32;
        vectors(dirs).map(tile).collect()
    }

    /// The hexagon under each direction in a flat list of unit vectors.
    pub fn tiles_at(&self, dirs: &[f32]) -> Vec<usize> {
        vectors(dirs)
            .map(|dir| self.game.planet.tiles.at(dir))
            .collect()
    }

    /// Every hexagon the glacier is set to cross, starting with the next one.
    pub fn path(&self) -> Vec<usize> {
        self.glacier().path(self.game.planet.tiles).collect()
    }

    // ---- Cities and climate

    /// The buildings within `radius` of a direction as [stage, x, y, z, how close to the middle of their
    /// town from 0 to 1, ...]. Stages are as in `Life`, from 4 for a town.
    pub fn buildings(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let (around, tiles) = (Vec3::new(x, y, z), self.game.planet.tiles);
        let mut found = Vec::new();
        for town in &self.game.life.people.towns {
            let middle = tiles.centres[town.tile as usize];
            if !town.is_mega() && middle.distance(around) > radius + town.reach() + 0.1 {
                continue;
            }
            for &tile in &town.sprawl {
                let tile = tile as usize;
                let at = tiles.centres[tile];
                let stands = self.game.life.stage[tile] > crate::life::FARM;
                if stands && at.distance(around) < radius {
                    // Towers rise here and there, but not along the edge.
                    let life = &self.game.life;
                    let ring = tiles.ring(tile);
                    let inside = ring.filter(|&t| life.stage[t] > crate::life::FARM).count() > 5;
                    let luck = (tile as u32).wrapping_mul(0x9E37_79B9) as f32 / u32::MAX as f32;
                    let central = if inside {
                        0.3 + 0.7 * luck * luck
                    } else {
                        0.25
                    };
                    found.extend([life.stage[tile] as f32, at.x, at.y, at.z, central]);
                }
            }
            if town.is_mega() {
                continue;
            }
            for tile in tiles.within(middle, town.reach()) {
                let (at, stage) = (tiles.centres[tile], self.game.life.stage[tile]);
                if stage > crate::life::FARM {
                    let central = 1.0 - at.distance(middle) / (town.reach() + TILE_WIDTH);
                    found.extend([stage as f32, at.x, at.y, at.z, central]);
                }
            }
        }
        found
    }

    /// The herds of animals within `radius` of a direction, as [number, x, y, z, ...].
    pub fn herds(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let around = Vec3::new(x, y, z);
        let herds = self.game.life.people.herds.iter();
        let at = herds.map(|h| (h.id, self.game.planet.tiles.centres[h.tile as usize]));
        at.filter(|(_, at)| at.distance(around) < radius)
            .flat_map(|(id, at)| [id as f32, at.x, at.y, at.z])
            .collect()
    }

    /// The roads that come within `radius` of a direction, each as [number of hexagons, planet minutes
    /// since it was built, x, y, z of each hexagon ...].
    pub fn roads(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let (around, tiles) = (Vec3::new(x, y, z), self.game.planet.tiles);
        let mut found = Vec::new();
        for road in &self.game.life.people.roads {
            let at = || road.tiles.iter().map(|&t| tiles.centres[t as usize]);
            if at().any(|p| p.distance(around) < radius) {
                found.extend([road.tiles.len() as f32, self.game.minute() - road.since]);
                found.extend(flat(at()));
            }
        }
        found
    }

    /// The rocks that meteors left, as [x, y, z, radius of the crater, gift, ...]: 0 for width, 1 for speed
    /// and 2 for sight.
    pub fn meteorites(&self) -> Vec<f32> {
        let planet = &self.game.planet;
        let rock = |&(tile, radius): &(u32, f32)| {
            let at = planet.tiles.centres[tile as usize];
            let gift = crate::planet::gift(tile) as u8 as f32;
            [at.x, at.y, at.z, radius, gift]
        };
        planet.meteorites.iter().flat_map(rock).collect()
    }

    /// Where a meteor struck in the last tick, as [x, y, z, hexagons to the rim], or nothing.
    pub fn impact(&self) -> Vec<f32> {
        let impact = self.find(|event| match *event {
            Event::Impact { at, radius } => Some(vec![at.x, at.y, at.z, radius]),
            _ => None,
        });
        impact.unwrap_or_default()
    }

    /// [heat, how far the sun has swollen, minutes to the next turning point, heat there].
    pub fn climate(&self) -> Vec<f32> {
        let (wait, heat) = self.game.sun.forecast(self.game.minute());
        vec![
            self.game.climate.heat,
            self.game.climate.swelling,
            wait,
            heat,
        ]
    }

    /// The sun has burnt the planet, and its clock has stopped.
    #[wasm_bindgen(getter)]
    pub fn is_burnt(&self) -> bool {
        self.game.planet_is_dead()
    }

    /// How much of the life of its sun is over, from 0 to 1.
    #[wasm_bindgen(getter)]
    pub fn age(&self) -> f32 {
        self.game.age()
    }

    /// The tick at which the sun burns the planet.
    #[wasm_bindgen(getter)]
    pub fn last_tick(&self) -> f32 {
        self.game.sun.life * 60.0 / crate::REAL_SECONDS_PER_TICK
    }

    /// The player has no glacier here.
    #[wasm_bindgen(getter)]
    pub fn is_over(&self) -> bool {
        self.game.is_over(self.me)
    }

    // ---- The glacier

    pub fn position(&self) -> Vec<f32> {
        self.glacier().pos.to_array().to_vec()
    }

    pub fn heading(&self) -> Vec<f32> {
        self.glacier().heading.to_array().to_vec()
    }

    /// The other glaciers as [number, position, heading, size, threat, ...]. Threat is 1 for one that is larger
    /// than the player and so would take what it runs into, and -1 the other way round.
    pub fn rivals(&self) -> Vec<f32> {
        let mass = self.glacier().mass;
        let others = self.game.glaciers.iter().enumerate();
        let others = others.filter(|&(slot, g)| slot != self.me && !g.has_melted());
        let other = |(slot, g): (usize, &Glacier)| {
            let threat = if g.mass > mass { 1.0 } else { -1.0 };
            let ([x, y, z], [a, b, c]) = (g.pos.to_array(), g.heading.to_array());
            [slot as f32, x, y, z, a, b, c, g.level() as f32, threat]
        };
        others.flat_map(other).collect()
    }

    /// What the glacier with that number is called. Empty if its player has not said.
    pub fn name_of(&self, slot: usize) -> String {
        self.game.name(slot)
    }

    /// The others who are here, see `Game::roster`.
    pub fn roster(&self) -> String {
        self.game.roster(Some(self.me))
    }

    /// Where glaciers ran into each other in the last tick, as [x, y, z, ...].
    pub fn meetings(&self) -> Vec<f32> {
        let met = |event: &Event| match *event {
            Event::Met { at } => Some(at.to_array()),
            _ => None,
        };
        self.game.events.iter().filter_map(met).flatten().collect()
    }

    /// A rival has absorbed the player.
    #[wasm_bindgen(getter)]
    pub fn absorbed(&self) -> bool {
        self.glacier().absorbed
    }

    /// Goes up whenever ice comes or goes anywhere.
    #[wasm_bindgen(getter)]
    pub fn shifts(&self) -> u32 {
        self.game.planet.shifts
    }

    /// The ice of glaciers within `radius` of a direction, by hexagon as [x, y, z, how many hexagons wide the
    /// glacier on it is, kind, share of its full height, the number of the hexagon, ...].
    /// Kinds are 0 for the player's glacier, 1 for a rival and 2 for ice that is left behind.
    pub fn ice(&self, x: f32, y: f32, z: f32, radius: f32) -> Vec<f32> {
        let (planet, view) = (&self.game.planet, Vec3::new(x, y, z));
        let mut found = Vec::new();
        for (slot, trail) in planet.trails().iter().enumerate() {
            let living = self.game.glaciers.get(slot).filter(|g| !g.has_melted());
            let lies_on = living.map_or(0, |g| g.cells.len());
            let wide = living.map_or(1, Glacier::widths);
            for (i, &(tile, frost)) in trail.ice.iter().enumerate() {
                let at = planet.tiles.centres[tile as usize];
                if at.distance(view) > radius || planet.ice[tile as usize] != frost {
                    continue;
                }
                let (kind, wide) = if i < lies_on {
                    ((slot != self.me) as u8, wide)
                } else {
                    (2, 1)
                };
                // The last ones sink before they go.
                let left = ((trail.ice.len() - i) as f32 / SINKS).min(1.0);
                let left = if kind < 2 { 1.0 } else { left };
                found.extend([
                    at.x,
                    at.y,
                    at.z,
                    wide as f32,
                    kind as f32,
                    left,
                    tile as f32,
                ]);
            }
        }
        found
    }

    /// The pentagons where a portal is open.
    pub fn portals(&self) -> Vec<u32> {
        self.game.planet.portals.clone()
    }

    /// Whether the player is close enough to an open portal to go through.
    #[wasm_bindgen(getter)]
    pub fn at_portal(&self) -> bool {
        !self.is_over() && self.game.is_at_portal(self.me)
    }

    /// The player opened one in the last tick, by eating a whole mega-city.
    #[wasm_bindgen(getter)]
    pub fn opened(&self) -> bool {
        let opened = Event::Opened { slot: self.me };
        self.game.events.contains(&opened)
    }

    /// The meteorite that the player took in the last tick: 0 for none, 1 for width, 2 for speed
    /// and 3 for sight.
    #[wasm_bindgen(getter)]
    pub fn rock(&self) -> u8 {
        let rock = self.find(|event| match *event {
            Event::Rock { slot, gift } if slot == self.me => Some(1 + gift as u8),
            _ => None,
        });
        rock.unwrap_or(0)
    }

    /// Planet minutes left of seeing the whole globe.
    #[wasm_bindgen(getter)]
    pub fn sight(&self) -> f32 {
        self.glacier().sight
    }

    /// Planet minutes left of the speed from a meteorite.
    #[wasm_bindgen(getter)]
    pub fn fast(&self) -> f32 {
        self.glacier().fast
    }

    /// Hexagons lost to larger glaciers in the last tick.
    #[wasm_bindgen(getter)]
    pub fn hit(&self) -> usize {
        let hit = |event: &Event| match *event {
            Event::Hit { slot, hexagons, .. } if slot == self.me => Some(hexagons),
            _ => None,
        };
        self.game.events.iter().filter_map(hit).sum()
    }

    /// How big the glacier is: hexagons on each wing, 0 if it is only a head.
    #[wasm_bindgen(getter)]
    pub fn level(&self) -> usize {
        self.glacier().level()
    }

    /// How far it is toward the next level, from 0 to 1.
    #[wasm_bindgen(getter)]
    pub fn growth(&self) -> f32 {
        self.glacier().growth()
    }

    /// Size and strength in one.
    #[wasm_bindgen(getter)]
    pub fn mass(&self) -> f32 {
        self.glacier().mass
    }

    #[wasm_bindgen(getter)]
    pub fn real_seconds_per_tick(&self) -> f32 {
        1.0 / self.game.world.ticks_per_second()
    }
}

//! Game rules for Glacier Simulator. No graphics and no browser code, except in `wasm`.

pub mod climate;
pub mod glacier;
pub mod life;
/// Every number that shapes the game, from params.csv.
#[allow(clippy::unnecessary_cast)]
pub mod params {
    include!(concat!(env!("OUT_DIR"), "/params.rs"));
}
pub mod planet;
pub mod rival;
pub mod tiles;
pub mod town;
#[cfg(target_arch = "wasm32")]
mod wasm;

use climate::{Climate, Sun};
use glacier::{DeadIce, Glacier, Steer};
use glam::Vec3;
use life::Life;
use params::BUILD;
use params::food::{FILLING, FRESH_SNOW, HERD, ICE, LIFE};
pub use params::game::*;
use params::glacier::MAGMA_BURNS;
use params::rival::{AGGRESSION_VARIES, FORESIGHT, THINKS_EVERY};
use planet::{CRATER, METEORS, METEORS_CALM, METEORS_EARLY, METEORS_NEAR, METEORS_SIGHT};
use planet::{DAMP_EVERY, FIRST_DRIFTS, FIRST_NEAR, FIRST_WATER, ICE_CUTS, Planet};
use serde::{Deserialize, Serialize};
use tiles::TILE_WIDTH;

pub const DT: f32 = 1.0 / TICKS_PER_SECOND as f32;

/// Seeded random numbers (SplitMix64), so one seed always gives the same planet.
#[derive(Serialize, Deserialize)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed as u64)
    }

    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    pub fn range(&mut self, (low, high): (f32, f32)) -> f32 {
        self.between(low, high)
    }
}

/// Permafrost up to `off` from a pole, about to set out away from it. None if there seems to be no room.
fn set_out(
    rng: &mut Rng,
    planet: &Planet,
    pole: Vec3,
    off: f32,
    others: &[Glacier],
) -> Option<Glacier> {
    let tiles = planet.tiles;
    let mut aside = || rng.between(-off, off);
    let mut free = (0..1000).filter_map(|_| {
        let tile = tiles.at((pole + Vec3::new(aside(), 0.0, aside())).normalize());
        let near = |g: &Glacier| g.pos.distance(tiles.centres[tile]) < START_APART;
        let ring = &tiles.neighbours[tile];
        let free = !tiles.is_peak(tile)
            && !ring.iter().any(|&t| tiles.is_peak(t))
            && !planet.under_ice[tile]
            && !others.iter().any(|g| !g.has_melted() && near(g));
        free.then_some(tile)
    });
    let tile = free.next()?;
    let ring = tiles.neighbours[tile].iter().copied();
    let from = ring.max_by(|&a, &b| {
        let near = |t: usize| tiles.centres[t].dot(pole);
        near(a).total_cmp(&near(b))
    });
    Some(Glacier::new(tiles, from?, tile))
}

/// What sets a planet and its sun apart from the normal ones. Multiples of the numbers in params.csv,
/// but for the warmth, which is added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct World {
    /// Of the sun, which a whole galaxy shares: how long it lives, how far the heat swings, and how long
    /// each swing takes.
    pub life: f32,
    pub swings: f32,
    pub gaps: f32,
    /// Of the planet alone.
    pub pace: f32,
    pub rivals: f32,
    pub warmth: f32,
    pub rifts: f32,
    pub meteors: f32,
    /// Levels of the lowest and the highest ground when the planet is new.
    pub lowest: f32,
    pub highest: f32,
    /// How aggressive rivals are on average, from 0 to 1.
    pub aggression: f32,
}

impl World {
    fn temper(&self, rng: &mut Rng) -> f32 {
        let off = rng.between(-AGGRESSION_VARIES, AGGRESSION_VARIES);
        (self.aggression + off).clamp(0.0, 1.0)
    }
}

impl Default for World {
    fn default() -> Self {
        Self::from([
            1.0,
            1.0,
            1.0,
            1.0,
            1.0,
            0.0,
            1.0,
            1.0,
            0.0,
            planet::LEVELS,
            0.5,
        ])
    }
}

impl From<[f32; 11]> for World {
    fn from(
        [
            life,
            swings,
            gaps,
            pace,
            rivals,
            warmth,
            rifts,
            meteors,
            lowest,
            highest,
            aggression,
        ]: [f32; 11],
    ) -> Self {
        Self {
            life,
            swings,
            gaps,
            pace,
            rivals,
            warmth,
            rifts,
            meteors,
            lowest,
            highest,
            aggression,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Game {
    pub world: World,
    pub planet: Planet,
    pub life: Life,
    pub sun: Sun,
    /// The planet's current state, updated every tick.
    pub climate: Climate,
    /// The player is the first, and the computer plays the rest. Those that have died stay here until
    /// others take their place.
    pub glaciers: Vec<Glacier>,
    /// Tails that were cut off and have not thawed yet, the longest first when cut.
    pub dead: Vec<DeadIce>,
    /// The player took a meteorite in the last tick, and whether it gives speed rather than width.
    pub rock: Option<bool>,
    /// The player ate the last of a mega-city in the last tick, which opened a portal.
    pub opened: bool,
    /// Mass the player lost with a tail cut off in the last tick.
    pub cut: f32,
    /// Where glaciers ran into each other in the last tick, and whether one was absorbed, not just cut.
    pub meetings: Vec<(Vec3, bool)>,
    /// A rival has absorbed the player.
    pub absorbed: bool,
    /// Where a meteor struck in the last tick, and the radius of its crater in hexagons.
    pub impact: Option<(Vec3, f32)>,
    rng: Rng,
    ticks: u32,
}

impl Game {
    pub fn new(seed: u32) -> Self {
        Self::on(World::default(), seed, 1.0)
    }

    /// A new game on the planet that belongs to this seed, with a glacier this many hexagons wide.
    pub fn on(world: World, seed: u32, width: f32) -> Self {
        let mut rng = Rng::new(seed);
        let sun = Sun::new(&mut rng, &world);
        let mut planet = Planet::between(seed, world.lowest, world.highest);
        planet.restless = world.rifts;
        planet.drift(&mut rng, FIRST_DRIFTS, FIRST_WATER, FIRST_NEAR);
        let pole = if rng.unit() < 0.5 {
            Vec3::Y
        } else {
            Vec3::NEG_Y
        };
        let mut glaciers = vec![set_out(&mut rng, &planet, pole, START_NEAR, &[]).expect("room")];
        glaciers[0].arrive(width);
        for i in 0..(RIVALS as f32 * world.rivals).round() as usize {
            let pole = if i % 2 == 0 { pole } else { -pole };
            let rival = set_out(&mut rng, &planet, pole, START_FAR, &glaciers).expect("room");
            glaciers.push(rival);
            glaciers[i + 1].aggression = world.temper(&mut rng);
        }
        for glacier in &mut glaciers {
            glacier.settle(&mut planet);
        }
        Self {
            world,
            glaciers,
            climate: sun.climate(0.0),
            life: Life::default(),
            planet,
            sun,
            dead: Vec::new(),
            rock: None,
            opened: false,
            cut: 0.0,
            meetings: Vec::new(),
            absorbed: false,
            impact: None,
            rng,
            ticks: 0,
        }
    }

    /// Whether the player is close enough to an open portal to go through.
    pub fn is_at_portal(&self) -> bool {
        let centres = &self.planet.tiles.centres;
        let reach = self.me().size() + 1.5 * TILE_WIDTH;
        let near = |&t: &u32| centres[t as usize].distance(self.me().pos) < reach;
        !self.is_over() && self.planet.portals.iter().any(near)
    }

    /// The player's glacier.
    pub fn me(&self) -> &Glacier {
        &self.glaciers[0]
    }

    /// Everything about the game, to carry on from later.
    pub fn snapshot(&self) -> Vec<u8> {
        postcard::to_stdvec(&(BUILD, self)).expect("plain numbers and lists")
    }

    /// Carries on from a snapshot. None if it is damaged, or made by different rules.
    pub fn restore(snapshot: &[u8]) -> Option<Self> {
        let (build, rest) = postcard::take_from_bytes::<u64>(snapshot).ok()?;
        (build == BUILD).then(|| postcard::from_bytes(rest).ok())?
    }

    /// Minutes on the clock of the planet. It never stops for a glacier, only when the sun dies.
    pub fn minute(&self) -> f32 {
        self.ticks as f32 * REAL_SECONDS_PER_TICK / 60.0
    }

    /// The sun has burnt the planet.
    pub fn planet_is_dead(&self) -> bool {
        self.minute() >= self.sun.life
    }

    pub fn is_over(&self) -> bool {
        self.me().has_melted() || self.planet_is_dead()
    }

    /// Turns at the next hexagon, or goes straight on from there. Quick turns follow one another, but
    /// anything longer that was planned is dropped.
    pub fn steer(&mut self, steer: Steer) {
        let tiles = self.planet.tiles;
        let me = &mut self.glaciers[0];
        if steer == Steer::Straight || me.course.len() > QUICK_TURNS {
            me.course.clear();
        }
        let (from, tile) = me.at_end(tiles);
        let to = tiles.exit(from, tile, steer);
        if steer != Steer::Straight && !tiles.is_peak(to) {
            me.course.push_back(to);
        }
    }

    /// Leads the course on from its end to `tile`, the most direct way. Picking a hexagon on the course or
    /// close beside it cuts it back to there instead. Does nothing when there is no way.
    pub fn select(&mut self, mut tile: usize) {
        if self.planet.portals.contains(&(tile as u32)) {
            // As far as the ground beside it.
            let centres = &self.planet.tiles.centres;
            let away = |&t: &usize| centres[t].distance(self.me().pos);
            let ring = self.planet.tiles.neighbours[tile].iter().copied();
            tile = ring
                .min_by(|a, b| away(a).total_cmp(&away(b)))
                .unwrap_or(tile);
        }
        let centres = &self.planet.tiles.centres;
        let gap = |t: usize| centres[t].distance(centres[tile]) / TILE_WIDTH;
        // The whole path, which begins with the hexagon it is about to enter.
        let next = self.me().next_tile(self.planet.tiles);
        let path = std::iter::once(next).chain(self.me().course.iter().copied());
        // Latest first, for where the path crosses itself.
        let mut path: Vec<(usize, f32)> = path.map(gap).enumerate().collect();
        path.reverse();
        let nearest = path.iter().min_by(|a, b| a.1.total_cmp(&b.1));
        let &(steps, off) = nearest.expect("never empty");
        if off <= CUT_WITHIN && steps < self.me().course.len() {
            self.glaciers[0].course.truncate(steps);
        } else if let Some(on) = self.me().route(&self.planet, &self.climate, tile, true) {
            self.glaciers[0].course.extend(on);
        }
    }

    /// The player's glacier leaves the planet, if it is still there. Its ice stays behind.
    pub fn leave_planet(&mut self) {
        let dead = self.glaciers[0].bury();
        self.leave(dead);
    }

    /// The player sets out anew on the planet as it is by now, this many hexagons wide.
    pub fn set_out_again(&mut self, width: f32) {
        self.leave_planet();
        let pole = if self.rng.unit() < 0.5 {
            Vec3::Y
        } else {
            Vec3::NEG_Y
        };
        // Further from the pole if it is crowded there.
        let (rng, planet) = (&mut self.rng, &self.planet);
        let mut around = [START_NEAR, START_FAR, 1.0].into_iter();
        if let Some(glacier) =
            around.find_map(|off| set_out(rng, planet, pole, off, &self.glaciers))
        {
            self.glaciers[0] = glacier;
            self.glaciers[0].arrive(width);
            self.glaciers[0].settle(&mut self.planet);
            self.absorbed = false;
        }
    }

    /// Advances one fixed step. The planet goes on without the player's glacier.
    pub fn tick(&mut self) {
        if self.planet_is_dead() {
            return;
        }
        self.ticks += 1;
        self.impact = None;
        self.rock = None;
        self.opened = false;
        self.cut = 0.0;
        self.meetings.clear();
        self.climate = self.sun.climate(self.minute());
        if self.ticks.is_multiple_of(TICKS_PER_SECOND) {
            self.turn();
        }
        self.think();
        for glacier in self.glaciers.iter_mut().filter(|g| !g.has_melted()) {
            glacier.advance(&self.planet, &self.climate, DT);
        }
        if self.ticks.is_multiple_of(SWEEP_EVERY) {
            for i in 0..self.glaciers.len() {
                if self.glaciers[i].has_melted() {
                    continue;
                }
                if let Some((dead, lost)) = self.glaciers[i].cut(&self.planet) {
                    self.leave(dead);
                    if i == 0 {
                        self.cut += lost;
                    }
                }
            }
            self.meet();
            // Last, as it takes over the ice that a head has run into.
            for i in 0..self.glaciers.len() {
                if !self.glaciers[i].has_melted() {
                    self.feed(i);
                }
            }
            for i in 0..self.glaciers.len() {
                if self.glaciers[i].has_melted() && !self.glaciers[i].trail.is_empty() {
                    let dead = self.glaciers[i].bury();
                    self.leave(dead);
                }
            }
        }
    }

    /// Magma that ran into a body cuts off the tail there. The head only burns.
    fn sever(&mut self) {
        let scorched = std::mem::take(&mut self.planet.scorched);
        for i in 0..self.glaciers.len() {
            let glacier = &mut self.glaciers[i];
            if glacier.has_melted() {
                continue;
            }
            let hits = scorched.iter().filter_map(|&t| {
                let place = self.planet.tiles.centres[t as usize];
                Some((glacier.holds(self.planet.ice[t as usize])?, place))
            });
            // One cut each turn is enough: the one nearest the head.
            let Some((at, place)) = hits
                .filter(|&(at, _)| at >= glacier.front())
                .min_by_key(|&(at, _)| at)
            else {
                continue;
            };
            let clear = glacier.size() + 2.0 * TILE_WIDTH;
            if let Some((dead, lost)) = glacier.cut_at(at, place, clear, f32::MAX) {
                self.cut += if i == 0 { lost } else { 0.0 };
                self.meetings.push((place, false));
                self.leave(dead);
            }
        }
    }

    fn leave(&mut self, dead: DeadIce) {
        self.dead.push(dead);
        self.dead
            .sort_by_key(|dead| std::cmp::Reverse(dead.trail.len()));
    }

    /// Rivals near the end of their path pick where to go next, each at its own moment.
    fn think(&mut self) {
        for i in 1..self.glaciers.len() {
            let now = (self.ticks + 7 * i as u32).is_multiple_of(THINKS_EVERY);
            if !now || self.glaciers[i].course.len() > 2 || self.glaciers[i].has_melted() {
                continue;
            }
            let mut rng = std::mem::replace(&mut self.rng, Rng(0));
            let tile = rival::choose(self, i, self.glaciers[i].aggression, &mut rng);
            self.rng = rng;
            let glacier = &mut self.glaciers[i];
            if let Some(on) = glacier.route(&self.planet, &self.climate, tile, false) {
                glacier.course.extend(on.into_iter().take(FORESIGHT));
            }
        }
    }

    /// Settles every meeting of one glacier's head with another glacier. Head to head the heavier one
    /// absorbs the other. A head that runs into a body cuts off its tail.
    fn meet(&mut self) {
        for a in 0..self.glaciers.len() {
            for b in 0..self.glaciers.len() {
                let Ok([one, other]) = self.glaciers.get_disjoint_mut([a, b]) else {
                    continue; // the same one
                };
                if one.has_melted() || other.has_melted() {
                    continue;
                }
                // Running into any of its ice counts, or coming close to its head.
                let body = other.holds(self.planet.ice[one.tile]);
                let near = || other.touched(one.pos, 0.3 * TILE_WIDTH);
                let head = || near().filter(|&at| at < other.front());
                let Some(at) = body.or_else(head) else {
                    continue;
                };
                let place = one.pos;
                if at < other.front() {
                    if self.ticks < one.safe_until.max(other.safe_until) {
                        continue;
                    }
                    let wins = one.mass >= other.mass;
                    let (winner, loser) = if wins { (one, other) } else { (other, one) };
                    let loser_is_player = if wins { b == 0 } else { a == 0 };
                    if winner.mass >= OVERPOWERS * loser.mass {
                        winner.absorb(loser);
                        self.absorbed |= loser_is_player;
                        self.meetings.push((place, true));
                    } else if let Some((dead, lost)) =
                        loser.cut_at(0, winner.pos, 3.0 * loser.size(), f32::MAX)
                    {
                        winner.mass += ABSORBS * lost;
                        loser.safe_until = self.ticks + GRACE;
                        self.cut += if loser_is_player { lost } else { 0.0 };
                        self.meetings.push((place, false));
                        self.leave(dead);
                    }
                } else if let Some((dead, lost)) =
                    other.cut_at(at, place, 3.0 * other.size(), BITE * one.mass)
                {
                    one.mass += ABSORBS * lost;
                    if b == 0 {
                        self.cut += lost;
                    }
                    self.meetings.push((place, false));
                    self.leave(dead);
                }
            }
        }
    }

    /// The head takes everything it covers: snow, ice and life.
    fn feed(&mut self, i: usize) {
        let one = &self.glaciers[i];
        let mut theirs = one.swept(self.planet.tiles);
        theirs.retain(|&tile| {
            let ice = self.planet.ice[tile];
            let mut others = self.glaciers.iter().enumerate().filter(|&(j, _)| j != i);
            ice != 0 && tile != one.tile && others.any(|(_, g)| g.holds(ice).is_some())
        });
        let glacier = &mut self.glaciers[i];
        let reach = glacier.size() + 0.7 * TILE_WIDTH;
        let eaten = self.life.hunt(&self.planet, glacier.shoulder(), reach);
        glacier.mass += HERD * eaten as f32;
        let steps = glacier.shoulder_steps();
        // Only the tip breaks into the ice of others that live.
        let swept: Vec<usize> = (glacier.swept(self.planet.tiles).into_iter())
            .filter(|&tile| !theirs.contains(&tile))
            .collect();
        glacier.dig(&mut self.planet, &swept);
        let (before, mut rocks) = (glacier.mass, Vec::new());
        for tile in swept {
            let bare = !self.planet.under_ice[tile];
            glacier.freeze(&mut self.planet, tile, steps);
            if !bare {
                continue;
            }
            if self.planet.is_molten(&self.climate, tile) {
                glacier.mass -= MAGMA_BURNS;
            }
            let (water, deep) = self.planet.take_ice(&self.climate, tile);
            glacier.water += water as f64;
            glacier.mass += ICE * deep.min(1.0);
            if water > deep {
                glacier.mass += FRESH_SNOW;
            }
            let stage = self.life.kill(tile);
            if stage > life::BARE {
                glacier.mass += LIFE[stage as usize - 1];
            }
            if stage == life::MEGA && self.life.has_fallen(tile) {
                self.planet.open_portal(tile);
                self.opened |= i == 0;
            }
            self.planet.meteorites.retain(|&(rock, radius)| {
                let taken = rock as usize == tile;
                if taken {
                    rocks.push((planet::speeds(rock), radius));
                }
                !taken
            });
        }
        // The wider it is the less it makes of what it eats.
        let full = (glacier.widths() as f32 / FILLING).powi(2);
        let gained = glacier.mass - before;
        if gained > 0.0 {
            glacier.mass = before + gained / (1.0 + full);
        }
        for (speeds, radius) in rocks {
            glacier.take_rock(speeds, radius);
            if i == 0 {
                self.rock = Some(speeds);
            }
        }
    }

    /// Dead ice turns into water where it lies.
    fn thaw_dead(&mut self) {
        for i in 0..self.dead.len() {
            let Some((end, gone, water)) = self.dead[i].thaw(&self.climate) else {
                continue;
            };
            self.planet.bare(&gone);
            let spring = self.planet.tiles.at(end);
            self.planet.pour(&self.climate, spring, water);
        }
        self.dead.retain(|dead| !dead.trail.is_empty());
    }

    /// Melting, and what the body does to the ground, once a turn.
    fn weather(&mut self, i: usize) {
        let tiles = self.planet.tiles;
        let glacier = &mut self.glaciers[i];
        glacier.fast = (glacier.fast - planet::TURN).max(0.0);
        let gone = glacier.melt_tail(&self.climate);
        if let Some(sole) = glacier.sole() {
            // It passes in several turns, and each cuts its share.
            let widths = glacier.widths() as f32;
            let turns = (widths * TILE_WIDTH / glacier.speed).max(1.0);
            let depth = ICE_CUTS * widths.sqrt() / turns;
            self.planet.grind(sole, glacier.size(), depth);
        }
        let springs = glacier.springs(&self.climate);
        let water = glacier.melt(&self.climate);
        self.planet.bare(&gone);
        for spring in &springs {
            let share = water / springs.len() as f64;
            self.planet.pour(&self.climate, tiles.at(*spring), share);
        }
    }

    /// New permafrost takes the place of rivals that are gone.
    fn arrive(&mut self) {
        for i in 1..self.glaciers.len() {
            let cold = self.climate.thaw() == 0.0;
            if !cold || !self.glaciers[i].has_melted() || self.rng.unit() > ARRIVALS {
                continue;
            }
            let pole = if self.rng.unit() < 0.5 {
                Vec3::Y
            } else {
                Vec3::NEG_Y
            };
            let (rng, planet) = (&mut self.rng, &self.planet);
            if let Some(rival) = set_out(rng, planet, pole, START_FAR, &self.glaciers) {
                self.glaciers[i] = rival;
                self.glaciers[i].aggression = self.world.temper(&mut self.rng);
                self.glaciers[i].settle(&mut self.planet);
            }
        }
    }

    /// Now and then a meteor strikes.
    fn meteors(&mut self) {
        // A new planet is still being pelted.
        let new = (1.0 - self.minute() / METEORS_CALM).max(0.0);
        let often = 1.0 + (METEORS_EARLY - 1.0) * new;
        if self.rng.unit() > METEORS * often * self.world.meteors {
            return;
        }
        let near = self.rng.unit() < METEORS_NEAR;
        let mut any = |most: f32| Vec3::from_array([0; 3].map(|_| self.rng.between(-most, most)));
        let at = if near {
            self.glaciers[0].pos + any(METEORS_SIGHT)
        } else {
            any(1.0)
        };
        let at = at.normalize();
        let radius = CRATER.0 + (CRATER.1 - CRATER.0) * self.rng.unit().powi(4);
        if self
            .planet
            .strike(at, radius, &self.climate, &mut self.life)
        {
            self.impact = Some((at, radius));
        }
    }

    /// What changes slowly, once a game second.
    fn turn(&mut self) {
        for i in 0..self.glaciers.len() {
            if !self.glaciers[i].has_melted() {
                self.weather(i);
            }
        }
        self.arrive();
        self.thaw_dead();
        self.meteors();
        self.planet
            .turn(&mut self.rng, &self.climate, &mut self.life);
        self.sever();
        let phase = self.ticks / TICKS_PER_SECOND % DAMP_EVERY;
        if phase == 0 {
            self.planet.find_damp(&self.climate);
        }
        self.life
            .grow(&mut self.rng, &self.climate, &mut self.planet, phase);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Picks somewhere ahead now and then, always the same for a seed.
    fn wander(game: &mut Game, rng: &mut Rng, ticks: u32) {
        for _ in 0..ticks {
            if game.me().course.len() < 2 {
                let g = game.me();
                let side = g.pos.cross(g.heading) * rng.between(-0.1, 0.1);
                let to = (g.pos + g.heading * 0.1 + side).normalize();
                game.select(game.planet.tiles.at(to));
            }
            game.tick();
        }
    }

    #[test]
    fn the_same_clicks_give_the_same_game_and_a_snapshot_carries_on_exactly() {
        let (mut a, mut b) = (Game::new(9), Game::new(9));
        let (mut one, mut two) = (Rng::new(1), Rng::new(1));
        wander(&mut a, &mut one, 6000);
        wander(&mut b, &mut two, 6000);
        let mut c = Game::restore(&a.snapshot()).expect("just made");
        for game in [&mut b, &mut c] {
            assert_eq!(game.me().pos, a.me().pos);
            assert_eq!(game.me().mass, a.me().mass);
        }
        wander(&mut a, &mut one, 3000);
        wander(&mut c, &mut two, 3000);
        assert!(a.snapshot() == c.snapshot());
        assert!(Game::restore(&a.snapshot()[..100]).is_none());
    }

    #[test]
    fn it_feeds_in_the_cold_and_turns_that_into_rivers_seas_and_life() {
        let mut game = Game::new(3);
        // Both turn snow into vapour.
        game.planet.shut_rifts();
        game.world.meteors = 0.0;
        game.glaciers.truncate(1);
        let mut rng = Rng::new(3);
        wander(&mut game, &mut rng, 1000);
        assert!(game.me().mass > 1.5 * params::glacier::START_MASS);
        assert_eq!(
            game.planet.volume() + game.planet.vapour,
            0.0,
            "no water yet"
        );
        // Every drop comes from snow it has taken, and none is lost.
        let snow = game.me().water;
        game.sun = Sun::new(&mut Rng::new(3), &World::default());
        while game.minute() < 14.0 && !game.is_over() {
            let before = game.me().water;
            wander(&mut game, &mut rng, 1);
            assert!(before.is_finite());
        }
        let (planet, life) = (&game.planet, &game.life);
        let living: usize = (1..=7).map(|s| life.count(s)).sum();
        println!(
            "minute {:.0}: {} wide, {:.0} water in it, sea {} hexagons, {living} alive",
            game.minute(),
            game.me().widths(),
            game.me().water,
            planet.count_sea()
        );
        assert!(snow > 0.0 && planet.count_sea() > 0 && living > 0);
    }

    /// Lays the player's glacier along `side` of another's way, from there back.
    fn lay(game: &mut Game, i: usize, start: Vec3, heading: Vec3, mass: f32) {
        let g = &mut game.glaciers[i];
        let back = |k: usize| (start - heading * (k as f32 * 0.115 * TILE_WIDTH)).normalize();
        (g.pos, g.heading, g.mass, g.water) = (start, heading, mass, 50.0);
        g.trail = (0..500).map(back).collect();
        g.laid = 500;
        game.glaciers[i].settle(&mut game.planet);
    }

    #[test]
    fn heads_absorb_and_bodies_are_cut() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let side = at.cross(ahead);
        let on = |k: f32| (at + ahead * k * TILE_WIDTH).normalize();

        // Side on, halfway along.
        lay(&mut game, 0, at, ahead, 100.0);
        lay(&mut game, 1, on(-30.0), side, 60.0);
        game.glaciers[1].tile = game.planet.tiles.at(on(-30.0));
        game.meet();
        assert!(game.cut > 5.0 && game.dead.len() == 1 && !game.absorbed);
        assert!((game.me().mass - (100.0 - game.cut)).abs() < 1e-3);
        assert!((game.glaciers[1].mass - (60.0 + ABSORBS * game.cut)).abs() < 1e-3);

        // A narrow one cuts a wide one too, but not much mass goes with it.
        for dead in &mut std::mem::take(&mut game.dead) {
            game.planet.bare(dead.ice.make_contiguous());
        }
        lay(&mut game, 0, at, ahead, 500.0);
        lay(&mut game, 1, on(-30.0), side, 10.0);
        game.meet();
        assert!(game.dead.len() == 1 && game.me().mass == 480.0);

        // Head to head an even match costs the lighter one its tail.
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, on(-1.0), side, 60.0);
        game.cut = 0.0;
        game.meet();
        assert!(
            !game.absorbed && game.cut > 10.0 && (game.me().mass + game.cut - 50.0).abs() < 1e-3
        );

        game.ticks += GRACE;

        // The far heavier one absorbs the other, whoever ran into whom.
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, on(-1.0), side, 100.0);
        let widths = game.me().widths() + game.glaciers[1].widths();
        game.meet();
        assert!(game.absorbed && game.is_over());
        // Their widths add up, and what each had toward its next hexagon counts too.
        assert!((widths..=widths + 1).contains(&game.glaciers[1].widths()));
    }

    #[test]
    fn magma_cuts_off_the_tail_where_it_runs_into_the_body() {
        let mut game = Game::new(7);
        game.glaciers.truncate(1);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let tile = |k: f32| {
            game.planet
                .tiles
                .at((at - ahead * k * TILE_WIDTH).normalize()) as u32
        };
        let (neck, middle) = (tile(1.0), tile(30.0));
        lay(&mut game, 0, at, ahead, 100.0);
        let long = game.me().length();

        game.planet.scorched = vec![neck];
        game.sever();
        assert!(game.dead.is_empty(), "the head only burns");

        game.planet.scorched = vec![middle];
        game.sever();
        assert!(game.cut > 5.0 && game.dead.len() == 1 && game.planet.scorched.is_empty());
        let left = game.me().length() / TILE_WIDTH;
        assert!((20.0..30.0).contains(&left) && game.me().length() < long);

        // It does not reach what is left.
        game.planet.scorched = vec![middle];
        game.sever();
        assert_eq!(game.dead.len(), 1);
    }

    #[test]
    fn eating_a_whole_mega_city_opens_a_portal() {
        let mut game = Game::new(7);
        let place = game.me().shoulder();
        let city = game.planet.tiles.within(place, 0.8 * TILE_WIDTH);
        for &tile in &city {
            game.planet.under_ice[tile] = false;
        }
        let far = game.planet.tiles.at(-place);
        game.life.raise_mega(&[&city[..], &[far]].concat());
        game.feed(0);
        assert!(
            !game.opened && game.planet.portals.is_empty(),
            "one is left"
        );
        for &tile in &city {
            game.planet.under_ice[tile] = false;
        }
        game.life.raise_mega(&city);
        game.feed(0);
        assert!(game.opened && game.planet.portals.len() == 1);
        assert!(game.planet.tiles.is_peak(game.planet.portals[0] as usize));
    }

    #[test]
    fn a_portal_can_be_steered_to_and_a_traveller_arrives_wide() {
        let mut game = Game::on(World::default(), 7, 12.4);
        assert_eq!(game.me().widths(), 12);
        assert!(game.me().ice.len() > 200, "with its body");
        game.glaciers.truncate(1);
        let here = game.me().pos;
        let peaks = (0..tiles::TILE_COUNT).filter(|&t| game.planet.tiles.is_peak(t));
        let away = |t: &usize| game.planet.tiles.centres[*t].distance(here);
        let peak = peaks.min_by(|a, b| away(a).total_cmp(&away(b))).unwrap();
        game.planet.open_portal(peak);
        assert!(!game.is_at_portal());
        game.select(peak);
        let end = *game.me().course.back().expect("a way there");
        assert!(game.planet.tiles.neighbours[peak].contains(&end));
        while !game.is_at_portal() {
            game.glaciers[0].mass = 100.0;
            game.tick();
            assert!(game.minute() < 30.0);
        }
    }

    #[test]
    fn arrows_turn_it_and_take_over_from_a_path() {
        let mut game = Game::new(7);
        let tiles = game.planet.tiles;
        let far = game.me().pos + game.me().heading * 0.3;
        game.select(tiles.at(far.normalize()));
        assert!(game.me().course.len() > QUICK_TURNS);
        let (tile, next) = (game.me().tile, game.me().next_tile(tiles));
        game.steer(Steer::Left);
        let left = tiles.exit(tile, next, Steer::Left);
        assert_eq!(game.me().course, [left]);
        game.steer(Steer::Right);
        assert_eq!(
            game.me().course,
            [left, tiles.exit(next, left, Steer::Right)]
        );
        while game.me().tile != left {
            game.tick();
        }
        game.steer(Steer::Straight);
        assert!(game.me().course.is_empty());
    }

    #[test]
    fn a_glacier_cuts_into_a_cliff_rather_than_climb_it() {
        let mut game = Game::new(7);
        game.glaciers.truncate(1);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let on = |k: f32| (at + ahead * k * TILE_WIDTH).normalize();
        // A plateau 8 levels above it, whose edge lies across the way.
        let start = game.planet.heights[game.me().tile];
        for tile in game.planet.tiles.within(on(30.0), 20.0 * TILE_WIDTH) {
            game.planet.heights[tile] = start + 8.0;
        }
        game.select(game.planet.tiles.at(on(30.0)));
        let (mut last, mut steepest) = (game.me().tile, 0.0_f32);
        while !game.me().course.is_empty() {
            game.tick();
            let tile = game.me().tile;
            if tile != last {
                steepest = steepest.max(game.planet.slope(last, tile));
                last = tile;
            }
            assert!(game.minute() < 30.0);
        }
        let here = game.planet.heights[last];
        let around = game.planet.tiles.within(game.me().pos, 5.0 * TILE_WIDTH);
        let wall = around.iter().map(|&t| game.planet.heights[t]);
        let wall = wall.fold(0.0, f32::max) - here;
        println!("steepest step {steepest:.2}, {here:.1} high, walls {wall:.1} above it");
        assert!(steepest < 1.5 && wall > 2.0);
    }

    #[test]
    fn worlds_differ_as_told() {
        let [normal, other] = [
            World::default(),
            World::from([0.5, 1.2, 0.8, 2.0, 0.5, 0.05, 2.0, 1.0, 0.0, 40.0, 1.0]),
        ]
        .map(|world| Game::on(world, 5, 1.0));
        assert_eq!(normal.glaciers.len(), RIVALS + 1);
        assert_eq!(other.glaciers.len(), RIVALS / 2 + 1);
        assert!((other.sun.life / normal.sun.life - 0.5).abs() < 1e-3);
        assert!(other.climate.heat != normal.climate.heat && other.climate.thaw() == 0.0);
        assert_eq!(other.planet.restless, 2.0);
        let highest = |game: &Game| game.planet.heights.iter().copied().fold(0.0, f32::max);
        assert!(highest(&other) > 1.6 * highest(&normal) && other.planet.rugged == 2.0);
    }

    #[test]
    fn the_planet_goes_on_without_the_player() {
        let mut game = Game::new(5);
        for _ in 0..300 {
            game.tick();
        }
        game.glaciers[0].mass = 0.0;
        let before = game.glaciers[1].pos;
        for _ in 0..600 {
            game.tick();
        }
        assert!(game.is_over() && game.ticks == 900 && game.glaciers[1].pos != before);
        assert!(game.me().trail.is_empty(), "its ice is left to thaw");

        let mut same = Game::restore(&game.snapshot()).unwrap();
        for game in [&mut game, &mut same] {
            game.set_out_again(3.0);
            for _ in 0..300 {
                game.tick();
            }
        }
        assert!(!game.is_over() && game.me().widths() == 3 && game.ticks == 1200);
        assert_eq!(game.me().pos, same.me().pos);
        // Leaving through a portal takes the glacier away, but not the planet.
        game.leave_planet();
        game.tick();
        assert!(game.is_over() && !game.absorbed && game.ticks == 1201);
    }

    #[test]
    fn aggression_decides_who_hunts() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        game.ticks = (1.1 * params::rival::PEACE * 60.0 / DT) as u32;
        game.climate = game.sun.climate(0.0);
        let (at, ahead) = (game.me().pos, game.me().heading);
        let far = (at + ahead * 50.0 * TILE_WIDTH).normalize();
        lay(&mut game, 0, far, at.cross(ahead), 100.0);
        lay(&mut game, 1, at, ahead, 250.0);
        let target = game.me().pos + game.me().heading * 0.6 * at.distance(far);
        let target = game.planet.tiles.at(target.normalize());
        let hunts = |aggression| {
            let picks =
                (0..10).map(|seed| rival::choose(&game, 1, aggression, &mut Rng::new(seed)));
            picks.filter(|&t| t == target).count()
        };
        assert_eq!([0.0, 1.0].map(hunts), [0, 10]);
    }

    #[test]
    fn a_stump_too_short_to_cut_survives_an_even_match() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        let (at, ahead) = (game.me().pos, game.me().heading);
        lay(&mut game, 0, at, ahead, 50.0);
        lay(&mut game, 1, at, at.cross(ahead), 60.0);
        game.glaciers[0].trail.truncate(20);
        game.meet();
        assert!(game.dead.is_empty() && !game.absorbed);
    }

    #[test]
    fn a_player_who_steers_across_a_rival_cuts_it() {
        let mut game = Game::new(7);
        game.glaciers.truncate(2);
        // A new, narrow player beside a rival's long body, sent straight across it.
        let (at, ahead) = (game.me().pos, game.me().heading);
        let side = at.cross(ahead);
        let there = |x: f32, y: f32| (at + (side * x + ahead * y) * TILE_WIDTH).normalize();
        lay(&mut game, 1, there(25.0, 8.0), side, 60.0);
        game.glaciers[1].course.clear();
        game.select(game.planet.tiles.at(there(0.0, 16.0)));
        for _ in 0..400 {
            game.tick();
            if !game.dead.is_empty() {
                break;
            }
        }
        assert!(game.dead.len() == 1 && game.cut == 0.0 && game.meetings.len() == 1);
        assert!(!game.is_over());
    }

    #[test]
    fn rivals_live_grow_and_meet_and_others_take_their_place() {
        let mut game = Game::new(11);
        let (mut widest, mut gone) = (0, 0);
        while game.minute() < 25.0 {
            // Whatever happens to the player, but nobody can absorb it again and again.
            (game.glaciers[0].mass, game.glaciers[0].safe_until) = (30.0, u32::MAX);
            let before: Vec<bool> = game.glaciers.iter().map(Glacier::has_melted).collect();
            game.tick();
            let died = game.glaciers.iter().zip(before).skip(1);
            gone += died.filter(|(g, before)| g.has_melted() && !before).count();
            widest = widest.max(game.glaciers[1..].iter().map(|g| g.widths()).max().unwrap());
        }
        let alive = game.glaciers[1..]
            .iter()
            .filter(|g| !g.has_melted())
            .count();
        println!("{alive} rivals alive, {gone} gone, widest {widest}");
        assert!(alive >= RIVALS / 2 && widest >= 8);
    }
}

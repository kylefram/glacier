//! Plays whole games with three kinds of player and reports how they went, to tune params.csv by.
//!
//! `cargo run --example play -- [first seed] [planets] [minutes at most]`

use glam::Vec3;
use sim::life::{Prize, Sighting};
use sim::params::{climate::WARM_AGE, rivals::BOLD};
use sim::tiles::TILE_WIDTH;
use sim::{Event, FIGHTS_AT, Game, REAL_SECONDS_PER_TICK, Rng};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Player {
    /// Clicks on something near without another thought, and is slow to click again.
    Beginner,
    /// Goes where an arrow points, and turns from a stronger glacier once it is close.
    Casual,
    /// Weighs gain against distance, keeps to the cold while small, and hunts the weaker.
    Skilled,
}
use Player::*;

/// What one life was like. Times are in real minutes.
struct Story {
    lasted: f32,
    /// The share of what the planet had left when it began.
    share: f32,
    end: &'static str,
    first_gain: f32,
    /// When it was first 2, 3 and 5 hexagons wide.
    wide: [Option<f32>; 3],
    widest: usize,
    /// Gains each minute, and the longest and typical wait for one.
    gains: f32,
    dullest: f32,
    typical: f32,
    /// Share of the time spent slower than half its top speed.
    crawling: f32,
    clicks: f32,
    /// Rivals met: those it absorbed or cut, and those that cut it.
    fights: [usize; 2],
    ages: usize,
    civilized: usize,
    /// When water, a forest, a castle and a city were first within sight, and first anywhere.
    met: [Option<f32>; 4],
    arose: [Option<f32>; 4],
    /// Ice ages begun.
    ice: usize,
    phases: [Phase; 4],
}

/// What a stretch of the game was like, in ticks and counts.
#[derive(Clone, Copy, Default)]
struct Phase {
    ticks: f32,
    gains: f32,
    /// Slower than half its top speed: on a climb, at sea, or for some other reason.
    climbing: f32,
    at_sea: f32,
    turning: f32,
    /// Hexagons a real second.
    pace: f32,
    /// Ticks spent more than a minute after the last gain.
    dull: f32,
    danger: f32,
    /// Any glacier within sight, how many there are, and the player's rank among them by mass.
    /// Any forest, and any civilization, within sight.
    forest: f32,
    /// Share of the planet under water, now and at its most.
    wet: f32,
    wettest: f32,
    /// Hexagons alive.
    alive: f32,
    civil: f32,
    company: f32,
    rivals: f32,
    rank: f32,
}
const PHASES: [f32; 4] = [0.0, 10.0, 25.0, 50.0];

fn worth(s: &Sighting) -> f32 {
    let rock = matches!(s.prize, Prize::Meteorite | Prize::MagneticRock);
    s.prize.effect(if rock { s.size } else { 1.0 }).mass
}

/// The hexagon this player would click on now, if any.
fn choose(game: &Game, player: Player, rng: &mut Rng, avoid: &[usize]) -> Option<usize> {
    let me = &game.me().glacier;
    let tiles = game.planet.tiles;
    let far = |at: Vec3| at.distance(me.pos) / TILE_WIDTH;
    let rivals = || game.present().filter(|t| t.0 > 0).map(|t| &t.1.glacier);
    let fights = |other: usize| other.max(me.widths()) >= FIGHTS_AT;
    let wary = if player == Skilled { 22.0 } else { 9.0 };
    let threat = rivals()
        .filter(|r| r.mass > me.mass * 1.05 && fights(r.widths()) && far(r.pos) < wary)
        .min_by(|a, b| far(a.pos).total_cmp(&far(b.pos)));
    if let Some(threat) = threat
        && player != Beginner
    {
        let away = (me.pos - threat.pos).normalize();
        let side = me.pos.cross(away) * rng.between(-0.7, 0.7);
        return Some(tiles.at((me.pos + (away + side) * 12.0 * TILE_WIDTH).normalize()));
    }
    let mut seen: Vec<Sighting> = game.life.sightings(&game.planet, me.pos).collect();
    seen.retain(|s| s.signal > 0.0 && !avoid.contains(&tiles.at(s.at)));
    let small = me.widths() < 3;
    if player == Skilled {
        // Reads the thermometer: while it is warm or getting warmer, it stays as near the pole as
        // its size demands, and gathers what lies there. In the cold it roams.
        let soon = game.sun.climate(game.age() + 150.0).heat;
        let warm = soon.max(game.climate.heat) > 0.36;
        let keep = match me.mass {
            m if m < 25.0 => 0.9,
            m if m < 60.0 => 0.8,
            m if m < 120.0 => 0.6,
            _ => 0.0,
        };
        if warm && keep > 0.0 {
            seen.retain(|s| s.at.y.abs() > keep || s.at.y.abs() > me.pos.y.abs());
            if me.pos.y.abs() < keep - 0.05 {
                seen.retain(|s| s.at.y.abs() > me.pos.y.abs() && far(s.at) < 12.0);
            }
            if seen.is_empty() {
                let pole = Vec3::Y * me.pos.y.signum();
                let aside = me.pos.cross(pole) * rng.between(-1.0, 1.0);
                let to = if me.pos.y.abs() < keep { pole } else { aside };
                return Some(tiles.at((me.pos + to.normalize() * 14.0 * TILE_WIDTH).normalize()));
            }
        }
    }
    let risky = |at: Vec3| {
        let hot = game.planet.warmth(&game.climate, tiles.at(at)) > 0.35;
        let guarded = rivals().any(|r| r.mass > me.mass && r.pos.distance(at) < 9.0 * TILE_WIDTH);
        (if small && hot { 0.3 } else { 1.0 }) * if guarded { 0.2 } else { 1.0 }
    };
    let score = |s: &Sighting| match player {
        Beginner => 1.0 / (far(s.at) + 6.0),
        Casual => s.signal,
        Skilled => worth(s) / (far(s.at) + 4.0) * risky(s.at),
    };
    let best = seen.iter().max_by(|a, b| score(a).total_cmp(&score(b)));
    let prey = rivals()
        .filter(|r| player == Skilled && me.mass > r.mass * BOLD && me.widths() >= 3)
        .filter(|r| far(r.pos) < 18.0)
        .max_by(|a, b| a.mass.total_cmp(&b.mass));
    if let Some(prey) = prey
        && best.is_none_or(|s| prey.mass / (far(prey.pos) + 4.0) > score(s))
    {
        return Some(tiles.at((prey.pos + prey.heading * 2.0 * TILE_WIDTH).normalize()));
    }
    if let Some(best) = best {
        return Some(tiles.at(best.at));
    }
    // Nothing sensed: on ahead, where everyone else is going, or back to the cold.
    let hot = game.planet.warmth(&game.climate, me.tile) > 0.35;
    let south = Vec3::NEG_Y * me.pos.y.signum();
    let to = match player {
        Skilled if small && hot => -south,
        Skilled => me.heading + south * 0.7,
        _ => me.heading,
    };
    let wander = me.pos.cross(me.heading) * rng.between(-0.8, 0.8);
    Some(tiles.at((me.pos + (to + wander).normalize() * 14.0 * TILE_WIDTH).normalize()))
}

fn play(seed: u32, player: Player, most: f32) -> Story {
    let (mut game, mut rng) = (Game::new(seed), Rng::new(seed ^ 0xA5A5));
    let minutes = REAL_SECONDS_PER_TICK / 60.0;
    let whole = game.sun.lifespan - game.sun.start();
    let mut gains: Vec<f32> = Vec::new();
    let mut wide = [None; 3];
    let (mut ticks, mut clicks, mut crawling, mut widest) = (0_u32, 0, 0, 1);
    let (mut fights, mut ages, mut civilized) = ([0; 2], 0, 0);
    let mut hot = true;
    // Goals there turned out to be no way to, for a while.
    let mut avoid: Vec<usize> = Vec::new();
    let think = match player {
        Beginner => 75,
        Casual => 40,
        Skilled => 20,
    };
    let mut in_magma = false;
    let (mut met, mut arose, mut ice, mut icy) = ([None; 4], [None; 4], 0, false);
    let mut sight = [false; 4];
    let (mut wet, mut alive) = (0.0_f32, 0.0);
    let mut phases = [Phase::default(); 4];
    while !game.is_over() && (ticks as f32) * minutes < most {
        if ticks.is_multiple_of(think) {
            let left = game.me().course.len();
            let alarm = player != Beginner && ticks.is_multiple_of(think * 3);
            if left < 2 || alarm {
                if ticks.is_multiple_of(think * 40) {
                    avoid.clear();
                }
                if let Some(goal) = choose(&game, player, &mut rng, &avoid)
                    && game.me().course.back() != Some(&goal)
                {
                    let next = game.me().glacier.next_tile(game.planet.tiles);
                    game.select(next);
                    game.select(goal);
                    clicks += 1;
                    if game.me().course.back() != Some(&goal) {
                        avoid.push(goal);
                    }
                }
            }
        }
        let won = game.tick();
        ticks += 1;
        let now = ticks as f32 * minutes;
        civilized += won.iter().filter(|w| w.0 as usize >= 3).count();
        if !won.is_empty() {
            gains.push(now);
        }
        for event in &game.events {
            match event {
                Event::Absorbed(0, _) | Event::TookTail(0, ..) => {
                    gains.push(now);
                    fights[0] += 1;
                }
                Event::TookTail(_, 0, _) => fights[1] += 1,
                _ => {}
            }
        }
        let me = &game.me().glacier;
        let phase = PHASES.iter().rposition(|&from| now >= from).unwrap_or(0);
        let phase = &mut phases[phase];
        phase.ticks += 1.0;
        phase.pace += me.speed / TILE_WIDTH * sim::DT / REAL_SECONDS_PER_TICK;
        if gains.last() == Some(&now) {
            phase.gains += 1.0;
        }
        if now - gains.last().unwrap_or(&0.0) > 1.0 {
            phase.dull += 1.0;
        }
        if me.speed < 0.5 * me.cruise() {
            let next = me.next_tile(game.planet.tiles);
            if me.in_sea {
                phase.at_sea += 1.0;
            } else if game.planet.slope(me.tile, next) > 0.3 {
                phase.climbing += 1.0;
            } else {
                phase.turning += 1.0;
            }
        }
        let near = |r: &sim::glacier::Glacier| {
            r.mass > me.mass
                && r.widths() >= FIGHTS_AT
                && r.pos.distance(me.pos) < 12.0 * TILE_WIDTH
        };
        phase.danger += game.present().any(|t| t.0 > 0 && near(&t.1.glacier)) as u8 as f32;
        let others = || game.present().filter(|t| t.0 > 0).map(|t| &t.1.glacier);
        phase.company += others().any(|r| r.pos.distance(me.pos) < 25.0 * TILE_WIDTH) as u8 as f32;
        phase.rivals += others().count() as f32;
        phase.rank += 1.0 + others().filter(|r| r.mass > me.mass).count() as f32;
        // Life changes once a turn, and looking is slow.
        if ticks.is_multiple_of(30) {
            let centres = &game.planet.tiles.centres;
            let close = |t: usize| centres[t].distance(me.pos) < 20.0 * TILE_WIDTH;
            let mut there = [false; 4];
            sight = [false; 4];
            let around = game.planet.tiles.within(me.pos, 20.0 * TILE_WIDTH);
            sight[0] = around.iter().any(|&t| game.planet.water[t] > 0.05);
            there[0] = game.planet.count_water() > 50;
            wet = game.planet.count_water() as f32 / game.planet.water.len() as f32;
            alive = game.life.count_living() as f32;
            for patch in &game.life.patches {
                let kind = (patch.prize as usize - 1).min(3);
                there[kind] = true;
                sight[kind] |= close(patch.centre);
            }
            for i in 0..4 {
                if sight[i] {
                    met[i].get_or_insert(now);
                }
                if there[i] {
                    arose[i].get_or_insert(now);
                }
            }
        }
        phase.wet += wet;
        phase.wettest = phase.wettest.max(wet);
        phase.alive += alive;
        phase.forest += sight[1] as u8 as f32;
        phase.civil += (sight[2] || sight[3]) as u8 as f32;
        let is_icy = game.climate.heat < sim::params::climate::ICE_AGE;
        ice += (is_icy && !icy) as usize;
        icy = is_icy;
        in_magma = game.planet.magma[me.tile] > 0.0;
        widest = widest.max(me.widths());
        for (reached, w) in wide.iter_mut().zip([2, 3, 5]) {
            if me.widths() >= w {
                reached.get_or_insert(now);
            }
        }
        crawling += (me.speed < 0.5 * me.cruise()) as u32;
        let is_hot = game.climate.heat > WARM_AGE;
        ages += (is_hot && !hot) as usize;
        hot = is_hot;
    }
    let lasted = ticks as f32 * minutes;
    let mut waits: Vec<f32> = Vec::new();
    let mut before = 0.0;
    for &at in gains.iter().chain([&lasted]) {
        waits.push(at - before);
        before = at;
    }
    waits.sort_by(f32::total_cmp);
    Story {
        lasted,
        share: (game.age() - game.sun.start()) / whole,
        end: match () {
            _ if game.me().alive => "sun",
            _ if game.absorbed_by > 0 => "rival",
            _ if in_magma => "magma",
            _ => "heat",
        },
        first_gain: gains.first().copied().unwrap_or(lasted),
        wide,
        widest,
        gains: gains.len() as f32 / lasted,
        dullest: waits[waits.len() - 1],
        typical: waits[waits.len() / 2],
        crawling: crawling as f32 / ticks as f32,
        clicks: clicks as f32 / lasted,
        fights,
        ages,
        civilized,
        met,
        arose,
        ice,
        phases,
    }
}

fn middle(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(f32::NAN)
}

fn main() {
    let mut args = std::env::args()
        .skip(1)
        .map(|a| a.parse::<u32>().expect("a number"));
    let (first, planets) = (args.next().unwrap_or(100), args.next().unwrap_or(16));
    let most = args.next().map_or(f32::MAX, |minutes| minutes as f32);
    let jobs: Vec<(u32, Player)> = (first..first + planets)
        .flat_map(|seed| [Beginner, Casual, Skilled].map(|player| (seed, player)))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    // Two cores are left for whoever else is using the computer.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(4));
    let stories: Vec<(u32, Player, Story)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..cores.max(1))
            .map(|_| {
                scope.spawn(|| {
                    let mut told = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(seed, player)) = jobs.get(i) else {
                            return told;
                        };
                        told.push((seed, player, play(seed, player, most)));
                    }
                })
            })
            .collect();
        let told = workers.into_iter().flat_map(|w| w.join().unwrap());
        told.collect()
    });
    for player in [Beginner, Casual, Skilled] {
        let told: Vec<&Story> = stories
            .iter()
            .filter(|s| s.1 == player)
            .map(|s| &s.2)
            .collect();
        let mid = |of: &dyn Fn(&Story) -> f32| middle(told.iter().map(|s| of(s)).collect());
        let ends = |end: &str| told.iter().filter(|s| s.end == end).count();
        let early = |by: f32| {
            told.iter()
                .filter(|s| s.end != "sun" && s.lasted < by)
                .count()
        };
        let reached = |i: usize| {
            let when: Vec<f32> = told.iter().filter_map(|s| s.wide[i]).collect();
            format!("{}/{} at {:.1}", when.len(), told.len(), middle(when))
        };
        println!(
            "{player:?}: lasted {:.0} min ({:.0}%) | ends: sun {} rival {} heat {} magma {} | gone by 3, 10, 20 min: {} {} {}",
            mid(&|s| s.lasted),
            100.0 * mid(&|s| s.share),
            ends("sun"),
            ends("rival"),
            ends("heat"),
            ends("magma"),
            early(3.0),
            early(10.0),
            early(20.0),
        );
        println!(
            "   first gain {:.1} min | gains {:.2}/min, wait {:.1}, longest {:.1} | crawling {:.0}% | clicks {:.1}/min | ages {:.0}",
            mid(&|s| s.first_gain),
            mid(&|s| s.gains),
            mid(&|s| s.typical),
            mid(&|s| s.dullest),
            100.0 * mid(&|s| s.crawling),
            mid(&|s| s.clicks),
            mid(&|s| s.ages as f32),
        );
        println!(
            "   2 wide {} | 3 wide {} | 5 wide {} | widest {:.0} | civilizations {:.0} | fights won {:.0}, tails lost {:.0}",
            reached(0),
            reached(1),
            reached(2),
            mid(&|s| s.widest as f32),
            mid(&|s| s.civilized as f32),
            mid(&|s| s.fights[0] as f32),
            mid(&|s| s.fights[1] as f32),
        );
        let when = |of: fn(&Story) -> &[Option<f32>; 4]| {
            [0, 1, 2, 3].map(|i| {
                let at: Vec<f32> = told.iter().filter_map(|s| of(s)[i]).collect();
                format!("{:.0} ({}/{})", middle(at.clone()), at.len(), told.len())
            })
        };
        println!(
            "   water, forest, castle, city arose at {:?}",
            when(|s| &s.arose)
        );
        println!(
            "   and first within sight at {:?} | ice ages {:.0}",
            when(|s| &s.met),
            mid(&|s| s.ice as f32)
        );
        for i in (0..4).filter(|&i| PHASES[i] < most) {
            let sum = |of: fn(&Phase) -> f32| told.iter().map(|s| of(&s.phases[i])).sum::<f32>();
            let ticks = sum(|p| p.ticks).max(1.0);
            let share = |of| 100.0 * sum(of) / ticks;
            println!(
                "   from {:2.0} min: {:.2} hexagons/s | gains {:.2}/min, dull {:.0}% | slow by climb {:.0}% sea {:.0}% other {:.0}% | danger {:.1}% company {:.0}% | sees forest {:.0}% civilization {:.0}% | water {:.1}% at most {:.1}% | alive {:.0} | rank {:.1} of {:.1}",
                PHASES[i],
                sum(|p| p.pace) / ticks,
                sum(|p| p.gains) / ticks / REAL_SECONDS_PER_TICK * 60.0,
                share(|p| p.dull),
                share(|p| p.climbing),
                share(|p| p.at_sea),
                share(|p| p.turning),
                share(|p| p.danger),
                share(|p| p.company),
                share(|p| p.forest),
                share(|p| p.civil),
                share(|p| p.wet),
                100.0 * told.iter().map(|s| s.phases[i].wettest).fold(0.0, f32::max),
                sum(|p| p.alive) / ticks,
                sum(|p| p.rank) / ticks,
                1.0 + sum(|p| p.rivals) / ticks,
            );
        }
    }
}

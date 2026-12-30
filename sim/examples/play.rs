//! Plays whole games with two kinds of player and reports how they went, to tune params.csv by.
//!
//! `cargo run --release --example play -- [first seed] [planets] [minutes at most] [1 to log]`
//!
//! A log ends with the save of each game: its ticks and clicks, for localStorage in the browser.

use sim::rival::choose;
use sim::tiles::TILE_WIDTH;
use sim::{Event, Game, REAL_SECONDS_PER_TICK, Rng};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Player {
    /// Clicks toward the most food in sight, whatever the thermometer says.
    Careless,
    /// Heads for the pole in time for each hot spell, and otherwise eats as well as it can.
    Careful,
}

const PHASES: [f32; 5] = [0.0, 5.0, 10.0, 20.0, 40.0];

#[derive(Default)]
struct Story {
    lasted: f32,
    share: f32,
    end: &'static str,
    /// When it first gained, was 2, 5, 10, 20 and 30 wide.
    wide: [Option<f32>; 6],
    /// When there was first a river, a sea of 300 hexagons, 100 of forest, a herd, a town, a road, a
    /// city, a metropolis, a city of the future, a range, a mega-city, and an open portal.
    seen: [Option<f32>; 12],
    /// Longest stretch without gaining, and longest nearly at a standstill, in minutes.
    dull: f32,
    still: f32,
    /// For each phase: ticks, hexagons a real second, width, gains a minute as a share of mass.
    phases: [[f32; 4]; PHASES.len()],
    sea: f32,
    alive: f32,
    mega: f32,
    slowest: f32,
    /// Ticks that took more than 8 ms, for each 1000.
    slow: f32,
    slowest_click: f32,
    /// Times it cut off its own tail.
    cuts: f32,
    /// Hexagons of basalt at the end, and rivals: the widest, and how many were gone, on average.
    basalt: f32,
    widest: f32,
    gone: f32,
}

fn basalt(game: &Game) -> usize {
    let tiles = 0..game.planet.tiles.centres.len();
    tiles.filter(|&t| game.planet.basalt.get(t)).count()
}

fn play(seed: u32, player: Player, most: f32, log: bool) -> Story {
    let (mut game, mut rng) = (Game::new(seed), Rng::new(seed ^ 0xA5A5));
    let mut story = Story::default();
    let mut clicks = Vec::new();
    let (mut ticks, mut fed, mut moved) = (0u32, 0.0, 0.0);
    while !game.is_over(0) && game.minute() < most {
        if ticks.is_multiple_of(25) && game.me().course.len() < 3 {
            let tile = choose(
                &game,
                0,
                if player == Player::Careful { 0.35 } else { 0.9 },
                &mut rng,
            );
            let clock = std::time::Instant::now();
            game.select(0, tile);
            story.slowest_click = story.slowest_click.max(clock.elapsed().as_secs_f32() * 1e3);
            clicks.push([ticks as usize, tile]);
        }
        let before = game.me().mass;
        let clock = std::time::Instant::now();
        game.tick();
        let took = clock.elapsed().as_secs_f32() * 1e3;
        story.slowest = story.slowest.max(took);
        story.slow += (took > 8.0) as u8 as f32;
        ticks += 1;
        let cut = |event: &Event| match *event {
            Event::Cut { slot: 0, mass } => Some(mass),
            _ => None,
        };
        let cut: f32 = game.events.iter().filter_map(cut).sum();
        story.cuts += (cut > 0.0) as u8 as f32;
        if log && cut > 0.0 {
            let g = game.me();
            println!(
                "CUT at {:.1} min, {} wide, {:.0} hexagons left, {:.0} mass lost, path {}",
                game.minute(),
                g.widths(),
                g.length() / TILE_WIDTH,
                cut,
                game.me().course.len()
            );
        }
        let (now, g) = (game.minute(), game.me());
        if g.mass > before {
            fed = now;
            story.wide[0].get_or_insert(now);
        }
        // Nothing moves once the sun has swollen.
        let burning = game.climate.swelling > 0.0;
        if !burning {
            story.dull = story.dull.max(now - fed);
        }
        if g.speed > 0.15 * TILE_WIDTH * 2.0 {
            moved = now;
        }
        if !burning {
            story.still = story.still.max(now - moved);
        }
        for (reached, w) in story.wide[1..].iter_mut().zip([2, 5, 10, 20, 30]) {
            if g.widths() >= w {
                reached.get_or_insert(now);
            }
        }
        let phase = PHASES.iter().rposition(|&p| now >= p).unwrap();
        let phase = &mut story.phases[phase];
        phase[0] += 1.0;
        phase[1] += g.speed / TILE_WIDTH * sim::DT / REAL_SECONDS_PER_TICK;
        phase[2] += g.widths() as f32;
        phase[3] += (g.mass > before) as u8 as f32;
        if ticks.is_multiple_of(150) {
            let there = [
                game.climate.thaw() > 0.0 && game.climate.thaw() < 0.7,
                game.planet.count_sea() > 300,
                game.life.count(2) > 100,
                !game.life.people.herds.is_empty(),
                game.life.count(4) > 0,
                !game.life.people.roads.is_empty(),
                game.life.count(5) > 0,
                game.life.count(6) > 0,
                game.life.count(7) > 0,
                basalt(&game) > 500,
                game.life.count(8) > 0,
                !game.planet.portals.is_empty(),
            ];
            for (seen, there) in story.seen.iter_mut().zip(there) {
                if there {
                    seen.get_or_insert(now);
                }
            }
            let rivals = &game.glaciers[1..];
            let widest = rivals.iter().map(|g| g.widths()).max().unwrap_or(0);
            story.widest = story.widest.max(widest as f32);
            let gone = rivals.iter().filter(|g| g.has_melted()).count() as f32;
            story.gone += (gone - story.gone) * 150.0 / ticks as f32;
            story.sea = story.sea.max(game.planet.count_sea() as f32);
            story.mega = story.mega.max(game.life.count(8) as f32);
            let alive: usize = (1..=8).map(|s| game.life.count(s)).sum();
            story.alive = story.alive.max(alive as f32);
            if log && ticks.is_multiple_of(750) {
                println!(
                    "{now:5.1} heat {:.2} | {:2} wide {:6.0} mass, latitude {:.2}, {:4.0} long, {:.2} hex/s | sea {:6} vapour {:6.0} | life {:?}",
                    game.climate.heat,
                    g.widths(),
                    g.mass,
                    g.pos.y,
                    g.length() / TILE_WIDTH,
                    g.speed / TILE_WIDTH / 2.4,
                    game.planet.count_sea(),
                    game.planet.vapour,
                    [1, 2, 3, 4, 5, 6, 7, 8].map(|s| game.life.count(s)),
                );
            }
        }
    }
    if log {
        println!("SAVE {{\"ticks\":{ticks},\"commands\":{clicks:?}}}");
    }
    story.slow *= 1000.0 / ticks as f32;
    story.lasted = game.minute();
    story.basalt = basalt(&game) as f32;
    story.share = game.minute() / game.sun.life;
    story.end = if game.me().absorbed {
        "absorbed"
    } else if game.me().has_melted() {
        "melted"
    } else {
        "sun"
    };
    story
}

fn middle(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(f32::NAN)
}

fn main() {
    let args: Vec<u32> = std::env::args()
        .skip(1)
        .map(|a| a.parse().expect("a number"))
        .collect();
    let (first, planets) = (*args.first().unwrap_or(&100), *args.get(1).unwrap_or(&8));
    let most = args.get(2).map_or(f32::MAX, |&m| m as f32);
    let log = args.get(3) == Some(&1);
    let jobs: Vec<(u32, Player)> = (first..first + planets)
        .flat_map(|seed| [(seed, Player::Careless), (seed, Player::Careful)])
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    // Some cores are left for whoever else is using the computer.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(4));
    let told: Vec<(Player, Story)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..if log { 1 } else { cores.max(1) })
            .map(|_| {
                scope.spawn(|| {
                    let mut told = Vec::new();
                    while let Some(&(seed, player)) =
                        jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        if log {
                            println!("--- {player:?} on {seed}");
                        }
                        told.push((player, play(seed, player, most, log)));
                    }
                    told
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    for player in [Player::Careless, Player::Careful] {
        let told: Vec<&Story> = told
            .iter()
            .filter(|t| t.0 == player)
            .map(|t| &t.1)
            .collect();
        let mid = |of: &dyn Fn(&Story) -> f32| middle(told.iter().map(|s| of(s)).collect());
        let when = |of: &dyn Fn(&Story) -> Option<f32>| {
            let at: Vec<f32> = told.iter().filter_map(|s| of(s)).collect();
            format!("{:.1} ({}/{})", middle(at.clone()), at.len(), told.len())
        };
        let ended = |by: &str| -> Vec<f32> {
            let ended = told.iter().filter(|s| s.end == by);
            ended.map(|s| s.lasted).collect()
        };
        let (absorbed, melted) = (ended("absorbed"), ended("melted"));
        println!(
            "{player:?}: lasted {:.0} min ({:.0}%), absorbed {}: {absorbed:.0?}, melted {}: {melted:.0?}",
            mid(&|s| s.lasted),
            100.0 * mid(&|s| s.share),
            absorbed.len(),
            melted.len()
        );
        println!(
            "   first gain {}, 2 wide {}, 5 wide {}, 10 wide {}, 20 wide {}, 30 wide {}",
            when(&|s| s.wide[0]),
            when(&|s| s.wide[1]),
            when(&|s| s.wide[2]),
            when(&|s| s.wide[3]),
            when(&|s| s.wide[4]),
            when(&|s| s.wide[5]),
        );
        println!(
            "   river {}, sea {}, forest {}, herd {}, town {}, road {}, city {}, metropolis {}, future {}, range {}, mega {} (most {:.0}), portal {}",
            when(&|s| s.seen[0]),
            when(&|s| s.seen[1]),
            when(&|s| s.seen[2]),
            when(&|s| s.seen[3]),
            when(&|s| s.seen[4]),
            when(&|s| s.seen[5]),
            when(&|s| s.seen[6]),
            when(&|s| s.seen[7]),
            when(&|s| s.seen[8]),
            when(&|s| s.seen[9]),
            when(&|s| s.seen[10]),
            mid(&|s| s.mega),
            when(&|s| s.seen[11]),
        );
        println!(
            "   longest without food {:.1} min, standing still {:.1} | most sea {:.0}, most alive {:.0} | slowest tick {:.0} ms, {:.1} in 1000 over 8 ms | {:.0} tails cut, slowest click {:.0} ms",
            mid(&|s| s.dull),
            mid(&|s| s.still),
            mid(&|s| s.sea),
            mid(&|s| s.alive),
            mid(&|s| s.slowest),
            mid(&|s| s.slow),
            mid(&|s| s.cuts),
            mid(&|s| s.slowest_click),
        );
        println!(
            "   basalt {:.0} hexagons | widest rival {:.0}, {:.1} of them gone on average",
            mid(&|s| s.basalt),
            mid(&|s| s.widest),
            mid(&|s| s.gone),
        );
        for (i, from) in PHASES.iter().enumerate() {
            let sum = |k: usize| told.iter().map(|s| s.phases[i][k]).sum::<f32>();
            let ticks = sum(0).max(1.0);
            println!(
                "   from {from:2.0} min: {:.2} hexagons/s, {:.1} wide, feeding {:.0}% of ticks",
                sum(1) / ticks,
                sum(2) / ticks,
                300.0 * sum(3) / ticks,
            );
        }
    }
}

//! How a glacier that the computer plays decides where to go. It sees the planet as a player does and
//! gives the same commands, so everything after that follows the same rules.

use crate::pack::exact::{asin, sin_cos};
use crate::params::food::{FRESH_SNOW, ICE, LIFE};
use crate::params::game::YOUNG;
use crate::params::rival::*;
use crate::planet::Cover;
use crate::tiles::TILE_WIDTH;
use crate::{Game, Rng};
use glam::Vec3;

/// Three for each of the most rivals that a planet has, so that no two there share one.
#[rustfmt::skip]
const NAMES: [&str; 3 * 24] = [
    "Maya", "Finn", "Olive", "Theo", "Ruby", "Oscar", "Nora", "Felix", "Ivy", "Leo", "Hazel", "Max",
    "Luna", "Otto", "Willa", "Jasper", "Piper", "Hugo", "Clara", "Milo", "Stella", "Arlo", "Daisy",
    "Gus", "Cleo", "Rufus", "Mabel", "Ziggy", "Poppy", "Boris", "Greta", "Axel", "Juno", "Bruno",
    "Elsie", "Rex", "Nala", "Kit", "Freya", "Sven", "Astrid", "Bjorn", "Ingrid", "Lars", "Sigrid",
    "Olaf", "Tundra", "Frosty", "Yeti", "Mammoth", "Glacius", "Icicle", "Snowball", "Blizzard",
    "Avalanche", "Pebble", "Boulder", "Chilly", "Slush", "Drifter", "Nimbus", "Comet", "Bandit",
    "Pickles", "Waffles", "Biscuit", "Noodle", "Turbo", "Tank", "Ghost", "Shadow", "Rocket",
];

/// The name of the rival in a slot, one of three as the turn has it.
pub fn name(slot: usize, turn: usize) -> &'static str {
    NAMES[(slot + 24 * (turn % 3)) % NAMES.len()]
}

/// Weight of staying away from stronger glaciers, against the food on each hexagon.
const FEAR: f32 = 0.5;
/// They notice prey from afar but danger only from this share of that, or nobody would ever be caught.
const ALERT: f32 = 0.35;
/// How much heavier it wants to be than its prey, as a share.
const SURE: f32 = 0.3;

/// Mass on a hexagon.
fn food(game: &Game, tile: usize) -> f32 {
    let (planet, climate) = (&game.planet, &game.climate);
    if planet.under_ice(tile) {
        return 0.0;
    }
    if planet.is_molten(climate, tile) {
        return -1.0;
    }
    let ground = match planet.cover(climate, tile) {
        Cover::Snow => FRESH_SNOW,
        Cover::IceSheet => ICE * planet.depth(tile).min(1.0),
        Cover::DeepSnow => ICE * planet.drift(tile).min(1.0),
        _ => 0.0,
    };
    let stage = game.life.stage[tile] as usize;
    ground + if stage > 0 { LIFE[stage - 1] } else { 0.0 }
}

/// The hexagon that glacier `me` would pick next: toward the most food in sight, away from stronger
/// glaciers and after weaker ones, and for its pole in time for each hot spell.
///
/// Its aggression runs from 0 to 1. At 0 it never attacks, fears much and goes home early. At 1 it hunts from
/// the start, further off and almost its own size, fears nothing and stays out late. The numbers in params.csv
/// are for one at 0.5.
pub fn choose(game: &Game, me: usize, aggression: f32, rng: &mut Rng) -> usize {
    let (hot, cool) = (2.0 * aggression, 2.0 * (1.0 - aggression));
    let (g, tiles) = (&game.glaciers[me], game.planet.tiles);
    let (wait, heat) = game.sun.forecast(game.minute());
    let north = Vec3::Y
        .reject_from_normalized(g.pos)
        .normalize_or(g.heading);
    let east = north.cross(g.pos);
    let pole = g.pos.y.signum();
    // Minutes home to the ice at a steady pace, with some to spare, against those until the heat.
    let home = 1.4 * (asin(0.93) - asin(g.pos.y.abs())).max(0.0) / 0.24;
    let hot_soon = heat > 0.5 && home * (0.5 + 0.5 * cool) > wait;
    let hot_now = game.climate.heat > 0.35 + 0.1 * hot && heat > 0.35;
    let retreat = home > 0.0 && (hot_soon || hot_now);

    let (mut fear, mut danger) = (Vec3::ZERO, f32::MAX);
    let mut prey = (hot * WARY * TILE_WIDTH, None);
    for (i, other) in game.glaciers.iter().enumerate() {
        let away = other.pos.distance(g.pos);
        if i == me || other.has_melted() || away > hot.max(1.0) * WARY * TILE_WIDTH {
            continue;
        }
        if other.mass > g.mass {
            let near = (1.0 - away / (ALERT * WARY * TILE_WIDTH)).max(0.0);
            if near > 0.0 {
                danger = danger.min(away);
            }
            fear += (g.pos - other.pos) / away * near * cool;
        } else if game.minute() > YOUNG
            && g.level() as f32 >= HUNTS_AT * cool
            && g.mass > other.mass * (1.0 + SURE * cool)
            && away < prey.0
        {
            prey = (away, Some(other));
        }
    }
    if let (away, Some(prey)) = prey
        && !retreat
        && away < danger
    {
        // Where it will be, to cut across its way.
        let ahead = tiles.at((prey.pos + prey.heading * 0.6 * away).normalize());
        if !tiles.is_peak(ahead) {
            return ahead;
        }
    }

    // Meteorites are worth a race.
    let rocks = game.planet.meteorites.iter();
    let rocks = rocks.map(|&(t, _)| (tiles.centres[t as usize].distance(g.pos), t as usize));
    let nearest = rocks.min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((away, rock)) = nearest
        && away < 0.65 * hot * WARY * TILE_WIDTH
        && game.minute() > YOUNG
        && !retreat
        && away < danger
        && !tiles.is_peak(rock)
    {
        return rock;
    }

    // Something that wide needs room to turn.
    let reach = 14.0 + 1.5 * g.widths() as f32;
    let mut best = (f32::MIN, g.tile);
    for i in 0..20 {
        let angle = (i as f32 + rng.unit()) / 20.0 * std::f32::consts::TAU;
        let (sin, cos) = sin_cos(angle);
        let way = east * cos + north * sin;
        // Its wings would have to swing right round, over ice it left itself.
        if way.dot(g.heading) < -0.5 {
            continue;
        }
        for far in [reach, 2.0 * reach] {
            let at = |d: f32| tiles.at((g.pos + way * d * TILE_WIDTH).normalize());
            if tiles.is_peak(at(far)) {
                continue;
            }
            let steps = (1..=7).map(|k| food(game, at(far * k as f32 / 7.0)));
            let mut score = steps.sum::<f32>() / 7.0 + 0.004 * rng.unit();
            if retreat {
                score += 0.15 * way.dot(north) * pole;
            }
            score += FEAR * way.dot(fear);
            if score > best.0 {
                best = (score, at(far));
            }
        }
    }
    best.1
}

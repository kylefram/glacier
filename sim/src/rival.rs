//! How a glacier that the computer plays decides where to go. It sees the planet as a player does and
//! gives the same commands, so everything after that follows the same rules.

use crate::params::food::{FRESH_SNOW, ICE, LIFE};
use crate::params::rival::*;
use crate::planet::Cover;
use crate::tiles::TILE_WIDTH;
use crate::{Game, Rng};
use glam::Vec3;

/// Mass on a hexagon.
fn food(game: &Game, tile: usize) -> f32 {
    let (planet, climate) = (&game.planet, &game.climate);
    if planet.under_ice[tile] {
        return 0.0;
    }
    if planet.is_molten(climate, tile) {
        return -1.0;
    }
    let ground = match planet.cover(climate, tile) {
        Cover::Snow => FRESH_SNOW,
        Cover::IceSheet => ICE * planet.depth(tile).min(1.0),
        Cover::DeepSnow => ICE * planet.drifts[tile].min(1.0),
        _ => 0.0,
    };
    let stage = game.life.stage[tile] as usize;
    ground + if stage > 0 { LIFE[stage - 1] } else { 0.0 }
}

/// The hexagon that glacier `me` would pick next: toward the most food in sight, away from stronger
/// glaciers and after weaker ones. A careful one also heads for its pole in time for each hot spell.
pub fn choose(game: &Game, me: usize, careful: bool, rng: &mut Rng) -> usize {
    let (g, tiles) = (&game.glaciers[me], game.planet.tiles);
    let (wait, heat) = game.sun.forecast(game.minute());
    let north = Vec3::Y
        .reject_from_normalized(g.pos)
        .normalize_or(g.heading);
    let east = north.cross(g.pos);
    let pole = g.pos.y.signum();
    // Minutes home to the ice at a steady pace, with some to spare, against those until the heat.
    let home = 1.4 * (0.93f32.asin() - g.pos.y.abs().asin()).max(0.0) / 0.24;
    let hot_soon = heat > 0.5 && home > wait;
    let hot_now = game.climate.heat > 0.45 && heat > 0.35;
    let retreat = careful && home > 0.0 && (hot_soon || hot_now);

    let mut fear = Vec3::ZERO;
    let mut prey = (WARY * TILE_WIDTH, None);
    for (i, other) in game.glaciers.iter().enumerate() {
        let away = other.pos.distance(g.pos);
        if i == me || other.has_melted() || away > WARY * TILE_WIDTH {
            continue;
        }
        if other.mass > g.mass * BOLD {
            fear += (g.pos - other.pos) / away * (1.0 - away / (WARY * TILE_WIDTH));
        } else if game.minute() > PEACE
            && g.widths() >= HUNTS_AT
            && g.mass > other.mass * BOLD
            && away < prey.0
        {
            prey = (away, Some(other));
        }
    }
    if let (away, Some(prey)) = prey
        && !retreat
        && fear == Vec3::ZERO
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
        && away < ROCKS * TILE_WIDTH
        && game.minute() > PEACE
        && !retreat
        && fear == Vec3::ZERO
        && !tiles.is_peak(rock)
    {
        return rock;
    }

    // Something that wide needs room to turn.
    let reach = 14.0 + 1.5 * g.widths() as f32;
    let mut best = (f32::MIN, g.tile);
    for i in 0..20 {
        let angle = (i as f32 + rng.unit()) / 20.0 * std::f32::consts::TAU;
        let way = east * angle.cos() + north * angle.sin();
        // Behind lies its own body.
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

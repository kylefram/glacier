//! What a planet costs to run and to send: time for each tick, and the size of a snapshot.

use sim::{Game, TICKS_PER_SECOND};
use std::time::Instant;

fn main() {
    let minutes: u32 = std::env::args().nth(1).map_or(60, |n| n.parse().unwrap());
    let mut game = Game::new(5);
    println!("minute  ms/turn  slowest tick ms  snapshot KB");
    for stretch in 1..=minutes / 15 {
        let turns = 15 * 25;
        let (from, mut slowest) = (Instant::now(), 0.0f32);
        for _ in 0..turns * TICKS_PER_SECOND {
            let tick = Instant::now();
            game.tick();
            slowest = slowest.max(tick.elapsed().as_secs_f32() * 1e3);
        }
        let each = from.elapsed().as_secs_f32() * 1e3 / turns as f32;
        let size = game.snapshot().len() / 1000;
        println!("{:6}  {each:7.1}  {slowest:15.1}  {size:11}", stretch * 15);
    }
}

//! A number for the state of a planet at several moments. The browser must get the same ones, see
//! `web/check.mjs`.

use sim::Game;

fn main() {
    let mut game = Game::new(5);
    for _ in 0..4 {
        (0..7500).for_each(|_| game.tick());
        println!("{:08x}", game.fingerprint());
    }
}

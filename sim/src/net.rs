//! What the server and the players tell each other. Everyone computes the whole planet, so only orders and
//! the passing of time have to be sent.

use crate::{Game, Order};
use serde::{Deserialize, Serialize};

/// The first thing a player sends.
#[derive(Serialize, Deserialize)]
pub struct Hello {
    /// Chosen at random by the player's browser, which is known by it from then on. A secret.
    pub token: [u8; 16],
    /// Empty to only ask who is where: the server then answers with a text instead, in which each planet has
    /// a line with its name, a space and its `Game::age`, and then its `Game::roster`, and hangs up.
    pub world: String,
}

/// A tenth of a second on the planet. The server answers a Hello with the player's slot and a snapshot,
/// and from then on sends only these: 3 bytes when nobody does anything.
#[derive(Default, Serialize, Deserialize)]
pub struct Frame {
    /// What people did, each by their slot. It happens before the ticks.
    pub orders: Vec<(u8, Order)>,
    pub ticks: u8,
    /// Now and then the pulse of the planet before all this, to notice if someone's differs.
    pub pulse: Option<u32>,
}

impl Game {
    /// A number that soon differs if two copies of a planet do. Much quicker than the fingerprint.
    pub fn pulse(&self) -> u32 {
        crate::hash(&(&self.rng, self.ticks, &self.glaciers))
    }
}

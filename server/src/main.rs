//! cargo run --release -- [address] [folder for saves]

use std::{net::TcpListener, path::PathBuf};

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    // shortcut: unencrypted and only for this computer, put a proxy with TLS in front to go public
    let address = args.next().unwrap_or("127.0.0.1:4004".into());
    let saves = PathBuf::from(args.next().unwrap_or("saves".into()));
    std::fs::create_dir_all(&saves)?;
    let listener = TcpListener::bind(address)?;
    println!("Listening on {}", listener.local_addr()?);
    server::Server::new(listener, saves)?.run()
}

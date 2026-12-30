use sim::net::{Frame, Hello};
use sim::{Game, Order};
use std::net::{SocketAddr, TcpListener, TcpStream};
use tungstenite::{Message, WebSocket};

/// What a browser does, without the pictures.
struct Player {
    socket: WebSocket<TcpStream>,
    slot: usize,
    game: Game,
}

fn connect(server: SocketAddr, world: &str, token: u8) -> WebSocket<TcpStream> {
    let stream = TcpStream::connect(server).unwrap();
    let (mut socket, _) = tungstenite::client(format!("ws://{server}"), stream).unwrap();
    let hello = Hello {
        token: [token; 16],
        world: world.into(),
    };
    let hello = postcard::to_stdvec(&hello).unwrap();
    socket.send(Message::binary(hello)).unwrap();
    socket
}

impl Player {
    fn join(server: SocketAddr, token: u8) -> Self {
        let mut socket = connect(server, "SPARK", token);
        let welcome = socket.read().unwrap().into_data();
        Self {
            socket,
            slot: welcome[0] as usize,
            game: Game::restore(&welcome[1..]).unwrap(),
        }
    }

    fn give(&mut self, order: Order) {
        let order = postcard::to_stdvec(&order).unwrap();
        self.socket.send(Message::binary(order)).unwrap();
    }

    /// Plays frames up to a tick and the rest of that frame. Returns the fingerprint at that tick, and how
    /// many bytes it all took.
    fn play_until(&mut self, tick: u32) -> (u32, usize) {
        let (mut print, mut bytes) = (0, 0);
        while self.game.ticks() < tick {
            let message = self.socket.read().unwrap().into_data();
            bytes += message.len();
            let frame: Frame = postcard::from_bytes(&message).unwrap();
            assert!(frame.pulse.is_none_or(|pulse| pulse == self.game.pulse()));
            for (slot, order) in frame.orders {
                self.game.obey(slot as usize, order);
            }
            for _ in 0..frame.ticks {
                self.game.tick();
                if self.game.ticks() == tick {
                    print = self.game.fingerprint();
                }
            }
        }
        (print, bytes)
    }
}

#[test]
fn people_share_a_planet_leave_and_come_back() {
    let saves = std::env::temp_dir().join(format!("glacier-{}", std::process::id()));
    std::fs::create_dir_all(&saves).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = server::Server::new(listener, saves.clone()).unwrap();
    std::thread::spawn(|| server.run());

    let mut one = Player::join(address, 1);
    one.play_until(400);
    let mut two = Player::join(address, 2);
    assert_ne!(one.slot, two.slot);
    // Everyone sees what each does.
    let me = &one.game.glaciers[one.slot];
    let ahead = (me.pos + me.heading * 0.6).normalize();
    let to = one.game.planet.tiles.at(ahead);
    one.give(Order::Select(to as u32));
    // Nobody sets out while they still have a glacier, nor as wide as they like.
    two.give(Order::SetOut(500));
    let until = two.game.ticks() + 900;
    let (print, bytes) = one.play_until(until);
    assert_eq!(print, two.play_until(until).0);
    assert!(two.game.glaciers[one.slot].course.len() > 3);
    assert!(two.game.glaciers[two.slot].widths() < 5);
    println!("{bytes} bytes for 7 seconds");
    assert!(bytes < 1000);

    // Whoever comes back finds their glacier where it is by now, and nobody else gets it.
    let slot = one.slot;
    drop(one);
    let mut three = Player::join(address, 3);
    let mut one = Player::join(address, 1);
    assert!(one.slot == slot && three.slot != slot);

    // After leaving one can set out again, but only 1 wide.
    one.give(Order::Leave);
    one.play_until(one.game.ticks() + 200);
    assert!(one.game.is_over(slot));
    one.give(Order::SetOut(500));
    let until = one.game.ticks() + 200;
    one.play_until(until);
    assert!(!one.game.is_over(slot) && one.game.glaciers[slot].widths() < 5);

    // Nonsense only closes the connection of whoever sends it.
    assert!(connect(address, "NOWHERE", 4).read().is_err());
    two.socket.send(Message::binary(vec![99; 200])).unwrap();
    while two.socket.read().is_ok() {}
    three.play_until(until + 100);
    std::fs::remove_dir_all(&saves).unwrap();
}

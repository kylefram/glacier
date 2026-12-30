//! Keeps planets going and passes on what people do there. The server plays every planet itself, so nobody
//! can cheat with the rules, but it only ever sends orders: every browser computes the same planet.
//!
//! One thread does everything in turns, so nothing needs a lock.
// shortcut: one thread for all planets, give each its own once they no longer fit into a tenth of a second

use sim::net::{Frame, Hello};
use sim::{Game, KEEPS, Order, World};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, ErrorKind};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tungstenite::handshake::server::{NoCallback, ServerHandshake};
use tungstenite::handshake::{HandshakeError, MidHandshake};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Error, Message, WebSocket};

const FRAME: Duration = Duration::from_millis(100);
/// How much a planet can lose if the server is stopped.
const SAVE_EVERY: Duration = Duration::from_secs(30);
/// Frames between pulses, by which players notice that their copy of the planet differs.
const PULSE_EVERY: u32 = 50;
/// Orders that one person may give in a frame. More wait for the next.
const ORDERS: usize = 4;
/// How long someone may take to say hello, and how many may be about to.
const PATIENCE: Duration = Duration::from_secs(5);
const NEWCOMERS: usize = 64;
/// Connections to one planet. A person may have several, but only one glacier.
const CROWD: usize = 128;
/// How long a glacier can still go through a portal that it has passed, as its player chooses a planet.
const PORTAL_WAITS: Duration = Duration::from_secs(60);
/// How long the last frames of a burnt planet stay before a new one takes its place.
const ASHES: Duration = Duration::from_secs(10);

type Token = [u8; 16];
type Socket = WebSocket<TcpStream>;
type Shaking = ServerHandshake<TcpStream, NoCallback>;

/// Someone who has connected but not said which planet they want.
enum Newcomer {
    Shaking(MidHandshake<Shaking>),
    Silent(Socket),
}

struct Person {
    socket: Socket,
    slot: usize,
}

/// A planet and those who are there.
struct Room {
    galaxy: &'static str,
    game: Game,
    /// Whose slot it is.
    owners: HashMap<usize, Token>,
    people: Vec<Person>,
    /// Orders for the next frame.
    orders: Vec<(u8, Order)>,
    /// Ticks that are due, as they do not fit evenly into frames.
    owed: f32,
    frames: u32,
    /// When each glacier was last at a portal.
    at_portal: HashMap<usize, Instant>,
    burnt: Option<Instant>,
    saved: Instant,
}

pub struct Server {
    listener: TcpListener,
    saves: PathBuf,
    newcomers: Vec<(Instant, Newcomer)>,
    rooms: BTreeMap<&'static str, Room>,
    /// Those who went through a portal: the galaxy and the planet they left, and how wide they were.
    // shortcut: forgotten when the server restarts, save them once that costs people their glaciers
    travellers: HashMap<Token, (&'static str, &'static str, usize)>,
}

/// The worlds in params.csv: name, galaxy and numbers.
fn worlds() -> impl Iterator<Item = (&'static str, &'static str, World)> {
    let rows = |section: &'static str| {
        let lines = include_str!("../../params.csv").lines();
        lines.filter_map(move |line| {
            let mut columns = line.splitn(5, ',');
            (columns.next() == Some(section)).then_some(())?;
            let (name, value) = (columns.next()?, columns.nth(1)?);
            Some((name, value.split_once(' ')?))
        })
    };
    rows("world").filter_map(move |(name, (galaxy, own))| {
        // The first column of a galaxy is its colour.
        let (_, (_, sun)) = rows("galaxy").find(|row| row.0 == galaxy)?;
        let numbers = sun.split(' ').chain(own.split(' ')).map(str::parse);
        let numbers: Vec<f32> = numbers.collect::<Result<_, _>>().ok()?;
        let numbers: [f32; 11] = numbers.try_into().ok()?;
        Some((name, galaxy, World::from(numbers)))
    })
}

impl Room {
    fn new(galaxy: &'static str, game: Game, owners: HashMap<usize, Token>) -> Self {
        Self {
            galaxy,
            game,
            owners,
            people: Vec::new(),
            orders: Vec::new(),
            owed: 0.0,
            frames: 0,
            at_portal: HashMap::new(),
            burnt: None,
            saved: Instant::now(),
        }
    }

    fn form(galaxy: &'static str, world: World) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let seed = now.map_or(1, |time| time.subsec_nanos() ^ time.as_secs() as u32);
        let mut game = Game::on(world, seed, 1.0);
        // The first slot is for whoever comes first.
        game.obey(0, Order::Leave);
        Self::new(galaxy, game, HashMap::new())
    }

    /// Reads what people did since the last frame. Returns those who went through a portal.
    fn listen(&mut self) -> Vec<(Token, usize)> {
        let mut travellers = Vec::new();
        for mut person in std::mem::take(&mut self.people) {
            let mut stays = true;
            for _ in 0..ORDERS {
                match person.socket.read() {
                    Ok(Message::Binary(bytes)) => match postcard::from_bytes(&bytes) {
                        Ok(order) => travellers.extend(self.hear(person.slot, order)),
                        Err(_) => stays = false,
                    },
                    Ok(Message::Ping(_) | Message::Pong(_)) => {}
                    Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                    _ => stays = false,
                }
                if !stays {
                    break;
                }
            }
            if stays {
                self.people.push(person);
            }
        }
        travellers
    }

    /// Takes one order. Returns who it was and their width if they left through a portal.
    fn hear(&mut self, slot: usize, order: Order) -> Option<(Token, usize)> {
        let mut traveller = None;
        let order = match order {
            // People begin 1 wide, whatever they ask for, and only once the last glacier is gone.
            Order::SetOut(_) => {
                let again = (slot as u8, Order::SetOut(1));
                if !self.game.is_over(slot) || self.orders.contains(&again) {
                    return None;
                }
                again.1
            }
            Order::Leave if !self.game.is_over(slot) => {
                let passed = self.at_portal.remove(&slot);
                if passed.is_some_and(|at| at.elapsed() < PORTAL_WAITS) {
                    let widths = self.game.glaciers[slot].widths();
                    traveller = self.owners.get(&slot).map(|&token| (token, widths));
                }
                order
            }
            _ => order,
        };
        self.orders.push((slot as u8, order));
        traveller
    }

    /// Lets someone in. Those who were here before get their glacier back. A width is for travellers.
    fn welcome(&mut self, mut socket: Socket, token: Token, width: Option<u16>) {
        if self.people.len() >= CROWD {
            return;
        }
        let before = self.owners.iter().find(|(_, owner)| **owner == token);
        let before = before.map(|(&slot, _)| slot);
        // Kept for those who are here, and for those who have just come and set out with the next frame.
        let here = |slot| self.people.iter().any(|person| person.slot == slot);
        let coming = |slot| self.orders.iter().any(|order| order.0 as usize == slot);
        let free = || self.game.free_slot(|slot| here(slot) || coming(slot));
        let Some(slot) = before.or_else(free) else {
            return; // the planet is full
        };
        let mut welcome = vec![slot as u8];
        welcome.extend(self.game.snapshot());
        if !sent(&mut socket, welcome) {
            return;
        }
        self.people.push(Person { socket, slot });
        if before.is_none() || (width.is_some() && self.game.is_over(slot)) {
            self.owners.insert(slot, token);
            let width = width.unwrap_or(1);
            self.orders.push((slot as u8, Order::SetOut(width)));
        }
    }

    /// Plays the next frame here and sends it to everyone.
    fn play(&mut self, seconds: f32) {
        if self.game.planet_is_dead() {
            self.burnt.get_or_insert_with(Instant::now);
            self.people.retain_mut(|person| flushed(&mut person.socket));
            return;
        }
        self.owed += seconds / self.game.real_seconds_per_tick();
        let ticks = self.owed.min(u8::MAX as f32) as u8;
        if ticks == 0 {
            return;
        }
        self.owed -= ticks as f32;
        self.frames += 1;
        let pulse = self.frames.is_multiple_of(PULSE_EVERY);
        let frame = Frame {
            orders: std::mem::take(&mut self.orders),
            ticks,
            pulse: pulse.then(|| self.game.pulse()),
        };
        let bytes = postcard::to_stdvec(&frame).expect("small numbers");
        self.people
            .retain_mut(|person| sent(&mut person.socket, bytes.clone()));
        for (slot, order) in frame.orders {
            self.game.obey(slot as usize, order);
        }
        for _ in 0..ticks {
            self.game.tick();
        }
        for person in &self.people {
            if !self.game.is_over(person.slot) && self.game.is_at_portal(person.slot) {
                self.at_portal.insert(person.slot, Instant::now());
            }
        }
    }

    fn save(&mut self, whole: &Path) {
        self.saved = Instant::now();
        let mut file = postcard::to_stdvec(&self.owners).expect("plain numbers");
        file.extend(self.game.snapshot());
        // Only a complete file takes the place of the last one.
        let part = whole.with_extension("part");
        let written = std::fs::write(&part, file).and_then(|()| std::fs::rename(part, whole));
        if let Err(error) = written {
            eprintln!("{} cannot be saved: {error}", whole.display());
        }
    }
}

/// Sends as much as goes out now, and keeps the rest for later. False if they are gone, or too far behind.
fn sent(socket: &mut Socket, bytes: Vec<u8>) -> bool {
    match socket.write(Message::binary(bytes)) {
        Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => true,
        Err(_) => false,
        Ok(()) => flushed(socket),
    }
}

fn flushed(socket: &mut Socket) -> bool {
    match socket.flush() {
        Err(Error::Io(e)) => e.kind() == ErrorKind::WouldBlock,
        other => other.is_ok(),
    }
}

fn shaken(result: Result<Socket, HandshakeError<Shaking>>) -> Option<Newcomer> {
    match result {
        Ok(socket) => Some(Newcomer::Silent(socket)),
        Err(HandshakeError::Interrupted(shaking)) => Some(Newcomer::Shaking(shaking)),
        Err(HandshakeError::Failure(_)) => None,
    }
}

impl Server {
    /// Goes on with the planets in the folder.
    // shortcut: time stands still while the server is down, play the time since on starting if that matters
    pub fn new(listener: TcpListener, saves: PathBuf) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let mut rooms = BTreeMap::new();
        for (name, galaxy, _) in worlds() {
            let Ok(file) = std::fs::read(saves.join(name)) else {
                continue;
            };
            let saved = postcard::take_from_bytes(&file).ok();
            let room = saved.and_then(|(owners, rest)| Some((owners, Game::restore(rest)?)));
            match room {
                Some((owners, game)) => drop(rooms.insert(name, Room::new(galaxy, game, owners))),
                None => eprintln!("{name} was saved by other rules, so a new planet will form"),
            }
        }
        Ok(Self {
            listener,
            saves,
            newcomers: Vec::new(),
            rooms,
            travellers: HashMap::new(),
        })
    }

    pub fn run(mut self) -> io::Result<()> {
        let mut last = Instant::now();
        loop {
            std::thread::sleep(FRAME.saturating_sub(last.elapsed()));
            let seconds = last.elapsed().as_secs_f32();
            last = Instant::now();
            for (name, room) in &mut self.rooms {
                for (token, widths) in room.listen() {
                    self.travellers.insert(token, (room.galaxy, name, widths));
                }
            }
            self.meet_newcomers();
            for room in self.rooms.values_mut() {
                room.play(seconds);
            }
            self.rooms
                .retain(|_, room| room.burnt.is_none_or(|at| at.elapsed() < ASHES));
            // One in each frame, as packing them all at once would hold everyone up.
            let mut rooms = self.rooms.iter_mut();
            if let Some((name, room)) = rooms.find(|(_, room)| room.saved.elapsed() > SAVE_EVERY) {
                room.save(&self.saves.join(name));
            }
        }
    }

    fn meet_newcomers(&mut self) {
        while self.newcomers.len() < NEWCOMERS
            && let Ok((stream, _)) = self.listener.accept()
        {
            if stream.set_nonblocking(true).is_err() || stream.set_nodelay(true).is_err() {
                continue;
            }
            // Nobody has much to say, and a snapshot has to fit on its way out.
            let config = WebSocketConfig::default()
                .max_message_size(Some(256))
                .max_frame_size(Some(256))
                .max_write_buffer_size(16 << 20);
            let shaking = tungstenite::accept_with_config(stream, Some(config));
            let newcomer = shaken(shaking).map(|newcomer| (Instant::now(), newcomer));
            self.newcomers.extend(newcomer);
        }
        for (since, newcomer) in std::mem::take(&mut self.newcomers) {
            let left = match newcomer {
                _ if since.elapsed() > PATIENCE => None,
                Newcomer::Shaking(shaking) => shaken(shaking.handshake()),
                Newcomer::Silent(mut socket) => match socket.read() {
                    Ok(Message::Binary(bytes)) => {
                        if let Ok(hello) = postcard::from_bytes(&bytes) {
                            self.let_in(socket, hello);
                        }
                        None
                    }
                    Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                        Some(Newcomer::Silent(socket))
                    }
                    _ => None,
                },
            };
            self.newcomers.extend(left.map(|left| (since, left)));
        }
    }

    fn let_in(&mut self, socket: Socket, hello: Hello) {
        let Some((name, galaxy, world)) = worlds().find(|row| row.0 == hello.world) else {
            return;
        };
        let room = self.rooms.entry(name);
        let room = room.or_insert_with(|| Room::form(galaxy, world));
        let traveller = self.travellers.remove(&hello.token);
        let traveller = traveller.filter(|&(_, planet, _)| planet != name);
        let width = traveller.map(|(from, _, widths)| {
            let keeps = if from == galaxy { KEEPS.0 } else { KEEPS.1 };
            (widths as f32 * keeps).max(1.0) as u16
        });
        room.welcome(socket, hello.token, width);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planets_outlive_the_server_and_portals_only_help_those_who_are_there() {
        assert_eq!(worlds().count(), 10);
        let saves = std::env::temp_dir().join(format!("glacier-saves-{}", std::process::id()));
        std::fs::create_dir_all(&saves).unwrap();
        let start = || Server::new(TcpListener::bind("127.0.0.1:0").unwrap(), saves.clone());
        let (name, galaxy, world) = worlds().next().unwrap();
        let mut room = Room::form(galaxy, world);
        room.game.obey(0, Order::SetOut(8));
        room.owners.insert(0, [7; 16]);
        room.play(1.0);
        // Away from a portal nothing goes along.
        assert_eq!(room.hear(0, Order::Leave), None);
        room.at_portal.insert(0, Instant::now());
        assert_eq!(room.hear(0, Order::Leave), Some(([7; 16], 8)));

        let print = room.game.fingerprint();
        room.save(&saves.join(name));
        let again = start().unwrap();
        assert_eq!(again.rooms[name].game.fingerprint(), print);
        assert_eq!(again.rooms[name].owners[&0], [7; 16]);
        std::fs::remove_dir_all(&saves).unwrap();
    }

    #[test]
    fn a_traveller_arrives_with_what_a_portal_leaves_and_only_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut server = Server::new(listener, "nowhere".into()).unwrap();
        let from = |i: usize| worlds().nth(i).map(|(name, galaxy, _)| (galaxy, name, 8));
        // To the first planet, from another of its galaxy and from another galaxy.
        server.travellers.insert([1; 16], from(1).unwrap());
        server.travellers.insert([2; 16], from(9).unwrap());
        std::thread::spawn(|| server.run());
        for (token, width) in [(1, 6), (2, 2), (3, 1)] {
            let stream = TcpStream::connect(address).unwrap();
            let (mut socket, _) = tungstenite::client("ws://localhost", stream).unwrap();
            let hello = Hello {
                token: [token; 16],
                world: worlds().next().unwrap().0.into(),
            };
            let hello = postcard::to_stdvec(&hello).unwrap();
            socket.send(Message::binary(hello)).unwrap();
            let slot = socket.read().unwrap().into_data()[0];
            let frame = socket.read().unwrap().into_data();
            let frame: Frame = postcard::from_bytes(&frame).unwrap();
            assert_eq!(frame.orders, [(slot, Order::SetOut(width))]);
        }
    }
}

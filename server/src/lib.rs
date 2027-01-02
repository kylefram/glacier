//! Keeps planets going and passes on what people do there. The server plays every planet itself, so nobody
//! can cheat with the rules, but it only ever sends orders: every browser computes the same planet.
//!
//! One thread does everything in turns, so nothing needs a lock. A planet without people stands still, and its
//! rivals only seem to have gone on: when someone comes, another thread quickly plays what it missed.
// shortcut: one thread for all planets, give each its own once they no longer fit into a tenth of a second

use sim::net::{Frame, Hello};
use sim::params::climate::LIFE;
use sim::{Game, KEEPS, Order, REAL_SECONDS_PER_TICK, World};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, ErrorKind};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;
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
/// Ticks that a planet may be behind and still catch up between frames, which takes a moment for everyone.
const NEARLY: u32 = 300;
/// Seconds that a planet for beginners may be behind while nobody is there.
const READY: f32 = 60.0;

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
    /// Which sun of its galaxy it formed under, see `Clock`.
    sun: u32,
    game: Game,
    /// Whose slot it is.
    owners: HashMap<usize, Token>,
    people: Vec<Person>,
    /// Orders for the next frame.
    orders: Vec<(u8, Order)>,
    frames: u32,
    /// When each glacier was last at a portal.
    at_portal: HashMap<usize, Instant>,
    burnt: Option<Instant>,
    saved: Instant,
    /// The tick of the last save.
    saved_at: u32,
}

/// Time as all suns share it. It never stops, not even while the server is down. The suns of a galaxy follow one
/// another without a gap, so the time alone tells how old each is.
#[derive(Clone, Copy)]
struct Clock {
    start: Instant,
    /// Seconds before that.
    before: f64,
}

impl Clock {
    /// Ticks of a world since the beginning of time.
    fn ticks(&self, world: &World) -> f64 {
        let seconds = self.before + self.start.elapsed().as_secs_f64();
        seconds * world.ticks_per_second() as f64
    }

    /// Which sun shines on a world now, and for how many ticks it has.
    fn sun(&self, world: &World) -> (u32, u32) {
        let (ticks, life) = (self.ticks(world), lasts(world));
        ((ticks / life) as u32, (ticks % life) as u32)
    }

    /// Ticks that a planet should have played by now.
    fn due(&self, room: &Room, world: &World) -> u32 {
        (self.ticks(world) - room.sun as f64 * lasts(world)).max(0.0) as u32
    }
}

/// Ticks in the life of a sun.
fn lasts(world: &World) -> f64 {
    (LIFE * world.life * 60.0 / REAL_SECONDS_PER_TICK) as f64
}

/// A planet that catches up on another thread, and those who wait for it.
struct Coming {
    /// Percent that is done, and the last that they were told.
    done: Arc<AtomicU32>,
    told: u32,
    thread: JoinHandle<Room>,
    waiting: Vec<(Socket, Hello)>,
}

pub struct Server {
    listener: TcpListener,
    saves: PathBuf,
    newcomers: Vec<(Instant, Newcomer)>,
    clock: Clock,
    rooms: BTreeMap<&'static str, Room>,
    coming: BTreeMap<&'static str, Coming>,
    /// Those who went through a portal: the galaxy and the planet they left, and how big they were.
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
        let numbers: [f32; 13] = numbers.try_into().ok()?;
        Some((name, galaxy, World::from(numbers)))
    })
}

impl Room {
    fn new(galaxy: &'static str, sun: u32, game: Game, owners: HashMap<usize, Token>) -> Self {
        Self {
            galaxy,
            sun,
            saved_at: game.ticks(),
            game,
            owners,
            people: Vec::new(),
            orders: Vec::new(),
            frames: 0,
            at_portal: HashMap::new(),
            burnt: None,
            saved: Instant::now(),
        }
    }

    fn form(galaxy: &'static str, sun: u32, world: World) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let seed = now.map_or(1, |time| time.subsec_nanos() ^ time.as_secs() as u32);
        let mut game = Game::on(world, seed, 1.0);
        // The first slot is for whoever comes first.
        game.obey(0, Order::Leave);
        Self::new(galaxy, sun, game, HashMap::new())
    }

    /// Plays without anyone there until it is the time of the clock, or the planet burns.
    fn catch_up(mut self, world: World, clock: Clock, done: &AtomicU32) -> Self {
        let from = self.game.ticks();
        loop {
            let due = clock.due(&self, &world);
            let left = due.saturating_sub(self.game.ticks());
            if left < NEARLY || self.game.planet_is_dead() {
                return self;
            }
            done.store(100 - 100 * left / (due - from), Ordering::Relaxed);
            for _ in 0..NEARLY {
                self.game.tick();
            }
        }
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

    /// Takes one order. Returns who it was and their size if they left through a portal.
    fn hear(&mut self, slot: usize, order: Order) -> Option<(Token, usize)> {
        let mut traveller = None;
        let order = match order {
            // People begin as only a head, whatever they ask for, and only once the last glacier is gone.
            Order::SetOut(_) if !self.game.world.is_for_beginners() => return None,
            Order::SetOut(_) => {
                let again = (slot as u8, Order::SetOut(0));
                if !self.game.is_over(slot) || self.orders.contains(&again) {
                    return None;
                }
                again.1
            }
            Order::Leave if !self.game.is_over(slot) => {
                let passed = self.at_portal.remove(&slot);
                if passed.is_some_and(|at| at.elapsed() < PORTAL_WAITS) {
                    let level = self.game.glaciers[slot].level();
                    traveller = self.owners.get(&slot).map(|&token| (token, level));
                }
                order
            }
            _ => order,
        };
        self.orders.push((slot as u8, order));
        traveller
    }

    /// Whose slot is whose: that of someone who has been here since the planet formed.
    fn slot_of(&self, token: Token) -> Option<usize> {
        let mut owners = self.owners.iter();
        owners
            .find(|(_, owner)| **owner == token)
            .map(|(&slot, _)| slot)
    }

    /// Lets someone in. Those who were here before get their glacier back. A size is for travellers.
    fn welcome(&mut self, mut socket: Socket, token: Token, level: Option<u16>) {
        if self.people.len() >= CROWD {
            return;
        }
        let before = self.slot_of(token);
        // Kept for those who are here, and for those who have just come and set out with the next frame.
        let here = |slot| self.people.iter().any(|person| person.slot == slot);
        let coming = |slot| self.orders.iter().any(|order| order.0 as usize == slot);
        let free = || self.game.free_slot(|slot| here(slot) || coming(slot));
        let Some(slot) = before.or_else(free) else {
            return; // the planet is full
        };
        let mut welcome = vec![slot as u8];
        welcome.extend(self.game.snapshot());
        if !sent(&mut socket, Message::binary(welcome)) {
            return;
        }
        self.people.push(Person { socket, slot });
        if before.is_none() || (level.is_some() && self.game.is_over(slot)) {
            self.owners.insert(slot, token);
            let level = level.unwrap_or(0);
            self.orders.push((slot as u8, Order::SetOut(level)));
        }
    }

    /// Plays the next frame here, up to a tick, and sends it to everyone. Without anyone there time stands still.
    fn play(&mut self, due: u32) {
        if self.people.is_empty() && self.orders.is_empty() {
            return;
        }
        if self.game.planet_is_dead() {
            self.burnt.get_or_insert_with(Instant::now);
            self.people.retain_mut(|person| flushed(&mut person.socket));
            return;
        }
        let behind = due.saturating_sub(self.game.ticks());
        let ticks = behind.min(u8::MAX as u32) as u8;
        if ticks == 0 {
            return;
        }
        self.frames += 1;
        let pulse = self.frames.is_multiple_of(PULSE_EVERY);
        let frame = Frame {
            orders: std::mem::take(&mut self.orders),
            ticks,
            pulse: pulse.then(|| self.game.pulse()),
        };
        let bytes = postcard::to_stdvec(&frame).expect("small numbers");
        self.people
            .retain_mut(|person| sent(&mut person.socket, Message::binary(bytes.clone())));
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
        self.saved_at = self.game.ticks();
        let mut file = postcard::to_stdvec(&(self.sun, &self.owners)).expect("plain numbers");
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
fn sent(socket: &mut Socket, message: Message) -> bool {
    match socket.write(message) {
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
    /// Goes on with the planets in the folder. `before` is the time by now, in seconds since the first suns.
    pub fn new(listener: TcpListener, saves: PathBuf, before: f64) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let mut rooms = BTreeMap::new();
        for (name, galaxy, _) in worlds() {
            let Ok(file) = std::fs::read(saves.join(name)) else {
                continue;
            };
            let saved = postcard::take_from_bytes(&file).ok();
            let room = saved.and_then(|(head, rest)| Some((head, Game::restore(rest)?)));
            match room {
                Some(((sun, owners), game)) => {
                    rooms.insert(name, Room::new(galaxy, sun, game, owners));
                }
                None => eprintln!("{name} was saved by other rules, so a new planet will form"),
            }
        }
        Ok(Self {
            listener,
            saves,
            newcomers: Vec::new(),
            clock: Clock {
                start: Instant::now(),
                before,
            },
            rooms,
            coming: BTreeMap::new(),
            travellers: HashMap::new(),
        })
    }

    pub fn run(mut self) -> io::Result<()> {
        let mut last = Instant::now();
        loop {
            std::thread::sleep(FRAME.saturating_sub(last.elapsed()));
            last = Instant::now();
            for (name, room) in &mut self.rooms {
                for (token, level) in room.listen() {
                    self.travellers.insert(token, (room.galaxy, name, level));
                }
            }
            self.meet_newcomers();
            self.meet_waiting();
            self.keep_ready();
            for (name, _, world) in worlds() {
                if let Some(room) = self.rooms.get_mut(name) {
                    room.play(self.clock.due(room, &world));
                }
            }
            self.rooms
                .retain(|_, room| room.burnt.is_none_or(|at| at.elapsed() < ASHES));
            // One in each frame, as packing them all at once would hold everyone up.
            let mut rooms = self.rooms.iter_mut();
            if let Some((name, room)) = rooms.find(|(_, room)| {
                room.saved.elapsed() > SAVE_EVERY && room.saved_at != room.game.ticks()
            }) {
                room.save(&self.saves.join(name));
            }
        }
    }

    /// Lets those in whose planet has caught up, and tells the others how far it is.
    fn meet_waiting(&mut self) {
        for (name, mut coming) in std::mem::take(&mut self.coming) {
            if !coming.thread.is_finished() {
                let done = coming.done.load(Ordering::Relaxed);
                if done != coming.told {
                    coming.told = done;
                    let tell = |(socket, _): &mut (Socket, _)| {
                        sent(socket, Message::text(done.to_string()))
                    };
                    coming.waiting.retain_mut(tell);
                }
                self.coming.insert(name, coming);
                continue;
            }
            // If it broke, those who wait lose their connection and call again.
            let Ok(room) = coming.thread.join() else {
                continue;
            };
            self.rooms.insert(name, room);
            // Should the sun have died meanwhile, they go on waiting for the next planet.
            for (socket, hello) in coming.waiting {
                self.let_in(socket, hello);
            }
        }
    }

    /// Lets another thread play what a planet missed, or all since its sun was new.
    fn bring(
        &mut self,
        name: &'static str,
        galaxy: &'static str,
        world: World,
        room: Option<Room>,
        waiting: Vec<(Socket, Hello)>,
    ) {
        let done = Arc::new(AtomicU32::new(0));
        let (tells, clock) = (done.clone(), self.clock);
        let thread = std::thread::spawn(move || {
            let room = room.unwrap_or_else(|| Room::form(galaxy, clock.sun(&world).0, world));
            room.catch_up(world, clock, &tells)
        });
        let coming = Coming {
            done,
            told: 0,
            thread,
            waiting,
        };
        self.coming.insert(name, coming);
    }

    /// Everyone begins on the same few planets, so these never fall far behind, and nobody has to wait there for
    /// minutes. One at a time, so that it takes at most one core.
    fn keep_ready(&mut self) {
        if !self.coming.is_empty() {
            return;
        }
        for (name, galaxy, world) in worlds().filter(|row| row.2.is_for_beginners()) {
            let sun = self.clock.sun(&world).0;
            let room = self.rooms.get(name);
            let is_near = |room: &Room| {
                let late = self
                    .clock
                    .due(room, &world)
                    .saturating_sub(room.game.ticks());
                room.sun == sun && (late as f32) < READY * world.ticks_per_second()
            };
            // Whoever is still there may be watching the last moments of the planet.
            if room.is_some_and(|room| is_near(room) || !room.people.is_empty()) {
                continue;
            }
            let room = self.rooms.remove(name).filter(|room| room.sun == sun);
            return self.bring(name, galaxy, world, room, Vec::new());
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

    fn let_in(&mut self, mut socket: Socket, hello: Hello) {
        if hello.world.is_empty() {
            // Whoever is on a planet that stands still or has not formed is as good as unknown.
            let of = |(name, _, world): (&str, _, World)| {
                let age = self.clock.sun(&world).1 as f64 / lasts(&world);
                let room = self.rooms.get(name);
                let room = room.filter(|room| room.sun == self.clock.sun(&world).0);
                let roster = room.map_or(String::new(), |room| room.game.roster(None));
                // Their own glacier is still there, so they may go back whatever its galaxy asks.
                let slot = room.and_then(|room| Some((room, room.slot_of(hello.token)?)));
                let home = slot.is_some_and(|(room, slot)| !room.game.is_over(slot));
                format!(
                    "{name} {age:.4}{}\n{roster}",
                    if home { " home" } else { "" }
                )
            };
            let rosters: String = worlds().map(of).collect();
            // It is small enough to go out at once, and whoever does not get it only sees less.
            let _ = socket.send(Message::text(rosters));
            let _ = socket.close(None);
            return;
        }
        let Some((name, galaxy, world)) = worlds().find(|row| row.0 == hello.world) else {
            return;
        };
        if let Some(coming) = self.coming.get_mut(name) {
            coming.waiting.push((socket, hello));
            return;
        }
        let clock = self.clock;
        let (sun, _) = clock.sun(&world);
        let room = self.rooms.remove(name).filter(|room| room.sun == sun);
        // Only big glaciers may come from another galaxy, and new ones only begin on easy planets.
        let traveller = self.travellers.get(&hello.token).copied();
        let traveller = traveller.filter(|&(from, planet, level)| {
            planet != name && (from == galaxy || level as f32 >= world.entry)
        });
        let was_here = |room: &Room| room.slot_of(hello.token).is_some();
        if !world.is_for_beginners() && traveller.is_none() && !room.as_ref().is_some_and(was_here)
        {
            self.rooms.extend(room.map(|room| (name, room)));
            let _ = socket.send(Message::text("no"));
            let _ = socket.close(None);
            return;
        }
        let is_ready = |room: &Room| clock.due(room, &world) < room.game.ticks() + NEARLY;
        if !room.as_ref().is_some_and(is_ready) {
            self.bring(name, galaxy, world, room, vec![(socket, hello)]);
            return;
        }
        let room = self.rooms.entry(name).or_insert(room.expect("it is ready"));
        self.travellers.remove(&hello.token);
        let level = traveller.map(|(from, _, level)| {
            let keeps = if from == galaxy { KEEPS.0 } else { KEEPS.1 };
            (level as f32 * keeps) as u16
        });
        room.welcome(socket, hello.token, level);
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
        let start = || {
            Server::new(
                TcpListener::bind("127.0.0.1:0").unwrap(),
                saves.clone(),
                0.0,
            )
        };
        let (name, galaxy, world) = worlds().next().unwrap();
        let mut room = Room::form(galaxy, 0, world);
        room.game.obey(0, Order::SetOut(8));
        room.owners.insert(0, [7; 16]);
        (0..60).for_each(|_| room.game.tick());
        // Away from a portal nothing goes along.
        assert_eq!(room.hear(0, Order::Leave), None);
        room.at_portal.insert(0, Instant::now());
        assert_eq!(room.hear(0, Order::Leave), Some(([7; 16], 8)));

        let print = room.game.fingerprint();
        room.save(&saves.join(name));
        let again = start().unwrap();
        assert_eq!(again.rooms[name].game.fingerprint(), print);
        assert_eq!(again.rooms[name].owners[&0], [7; 16]);
        assert_eq!(again.rooms[name].game.ticks(), 60);
        std::fs::remove_dir_all(&saves).unwrap();
    }

    #[test]
    fn a_traveller_arrives_with_what_a_portal_leaves_and_only_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut server = Server::new(listener, "nowhere".into(), 0.0).unwrap();
        let from = |i: usize| worlds().nth(i).map(|(name, galaxy, _)| (galaxy, name, 8));
        // To the first planet, from another of its galaxy and from another galaxy.
        server.travellers.insert([1; 16], from(1).unwrap());
        server.travellers.insert([2; 16], from(9).unwrap());
        std::thread::spawn(|| server.run());
        for (token, level) in [(1, 6), (2, 2), (3, 0)] {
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
            assert_eq!(frame.orders, [(slot, Order::SetOut(level))]);
        }
    }

    #[test]
    fn suns_follow_one_another_and_a_planet_catches_up_with_its_own() {
        let (_, galaxy, world) = worlds().next().unwrap();
        let life = lasts(&world) / world.ticks_per_second() as f64;
        let clock = |before: f64| Clock {
            start: Instant::now(),
            before,
        };
        let (sun, shone) = clock(2.5 * life).sun(&world);
        assert!(sun == 2 && (shone as f64 / lasts(&world) - 0.5).abs() < 0.001);

        // Half a minute into the third sun, in ticks.
        let late = clock(2.0 * life + 30.0);
        let done = AtomicU32::new(0);
        let mut room = Room::form(galaxy, 2, world).catch_up(world, late, &done);
        let due = late.due(&room, &world);
        assert!(
            due >= (30.0 * world.ticks_per_second()) as u32
                && due - room.game.ticks() < NEARLY + 60
        );
        assert!(done.into_inner() > 50);
        // Then it stands still until someone does something.
        let ticks = room.game.ticks();
        room.play(ticks + 50);
        assert_eq!(room.game.ticks(), ticks);
        room.orders.push((0, Order::Leave));
        room.play(ticks + 50);
        assert_eq!(room.game.ticks(), ticks + 50);
    }

    #[test]
    fn only_big_glaciers_reach_harder_galaxies_and_new_ones_begin_on_easy_planets() {
        let easy = worlds().filter(|(_, _, world)| world.is_for_beginners());
        assert!((1..10).contains(&easy.count()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut server = Server::new(listener, "nowhere".into(), 0.0).unwrap();
        let (name, galaxy, world) = worlds().nth(9).unwrap();
        let entry = world.entry as usize;
        server
            .travellers
            .insert([1; 16], ("RED", "HEARTH", entry - 1));
        server.travellers.insert([2; 16], ("RED", "HEARTH", entry));
        // Whoever has come that far may go on however big they are, and come back to a glacier they left there.
        server.travellers.insert([3; 16], (galaxy, "SPARK", 2));
        let mut room = Room::form(galaxy, 0, world);
        assert_eq!(room.hear(0, Order::SetOut(0)), None);
        assert!(room.orders.is_empty());
        room.game.obey(0, Order::SetOut(3));
        room.owners.insert(0, [4; 16]);
        server.rooms.insert(name, room);
        std::thread::spawn(|| server.run());
        for (token, enters) in [(0, false), (1, false), (2, true), (3, true), (4, true)] {
            let call = |world: &str| {
                let stream = TcpStream::connect(address).unwrap();
                let (mut socket, _) = tungstenite::client("ws://localhost", stream).unwrap();
                let hello = Hello {
                    token: [token; 16],
                    world: world.into(),
                };
                let hello = postcard::to_stdvec(&hello).unwrap();
                socket.send(Message::binary(hello)).unwrap();
                socket.read().unwrap()
            };
            assert_eq!(call(name).is_binary(), enters, "{token}");
            let homes = call("").to_string().contains(" home\n");
            assert_eq!(homes, enters && token > 1, "{token}");
        }
    }

    #[test]
    fn planets_for_beginners_are_ready_before_anyone_comes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut server = Server::new(listener, "nowhere".into(), 20.0).unwrap();
        let beginners = worlds().filter(|row| row.2.is_for_beginners()).count();
        while server.rooms.len() < beginners {
            server.keep_ready();
            assert!(server.coming.len() <= 1);
            std::thread::sleep(Duration::from_millis(20));
            server.meet_waiting();
        }
        let ready = |(name, room): (&&str, &Room)| {
            let (_, _, world) = worlds().find(|row| row.0 == *name).unwrap();
            world.is_for_beginners() && server.clock.due(room, &world) < room.game.ticks() + 1500
        };
        assert!(server.rooms.iter().all(ready));
        server.keep_ready();
        assert!(server.coming.is_empty(), "they are near enough");
    }
}

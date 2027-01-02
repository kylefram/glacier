import { Vector3, WebGLRenderer } from "three";
import { Game } from "../pkg/sim.js";
import { Board } from "./board";
import { GIFTS, readClimate } from "./look";
import { PlanetMap } from "./map";
import { askAround, dial, type Line, SERVER, TOO_LATE } from "./net";
import { number, text } from "./params";
import { bear, born, keep, kept, load, remove, type Save, store, visited } from "./save";
import { PlanetScene } from "./scene";
import { type News, numbers, showWorlds, sunColor, type World, WORLDS, minutesOf } from "./worlds";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const setText = (id: string, text: string) => {
  if ($(id).textContent !== text) $(id).textContent = text;
};

const query = new URLSearchParams(location.search);
const fast = $("fast");
/** How many times faster than real time to run: the developer's button, or 1. */
const warp = () => (fast.ariaPressed === "true" ? 3 : 1);
fast.hidden = !import.meta.env.DEV || !!SERVER;
fast.onclick = () => (fast.ariaPressed = String(fast.ariaPressed !== "true"));
const renderer = new WebGLRenderer({ canvas: $<HTMLCanvasElement>("view"), antialias: true });
renderer.setPixelRatio(Math.min(devicePixelRatio, 2));

/** Lights the edges of the screen for a moment: what happened is told in colour. */
function glow(color: string) {
  $("glow").style.setProperty("--glow", color);
  $("glow").animate({ opacity: [0, 0.7, 0] }, { duration: 2200, easing: "ease-out" });
}
/** Shakes or swells the hexagon that shows the glacier's size. */
function stir(grew: boolean) {
  $("glacier").animate(grew ? { scale: [1, 1.5, 1] } : { translate: ["0", "-9px", "9px", "-6px", "6px", "0"] }, { duration: 600 });
}
const COLD = "#8fd8ff";
const HARM = "#ff3b1f";
const GAIN = "#ffe9a8";
/** Gains float up once they add up to this share of the mass. */
const FLOAT_FROM = 0.04;
const randomSeed = () => Math.floor(Math.random() * 2 ** 32);

function read(game: Game) {
  return { pos: new Vector3().fromArray(game.position()), heading: new Vector3().fromArray(game.heading()) };
}

let game: Game;
let save: Save;
/** Which planet this is. */
let [world, seed]: [World, number] = [WORLDS[0], 0];
let scene: PlanetScene | undefined;
let map: PlanetMap;
let board: Board;
let previous: ReturnType<typeof read>;
let current: ReturnType<typeof read>;
let plannedFrom = -1;
/** Its mass a moment ago, to show when it is shrinking. */
let weighed = { mass: 0, at: 0 };

/** Real seconds since the last tick. */
let unspent = 0;
/** The most that was left of what meteorites gave for a while. */
const most = { boost: 0, sight: 0 };
/** Mass eaten since the last number that rose. */
let gained = 0;

/** Goes up with each start, so that one overtaken by the next gives up. */
let starts = 0;
/** A planet is being rebuilt, so there is nothing to play or save yet. */
let loading = true;
/** To the server, when playing on one. */
let line: Line | undefined;
/** How many of the player's orders the server has carried out so far. */
let done = 0;
/** Milliseconds of work before the page may draw again. */
const SLICE = 40;

/** Real seconds that the sun of a galaxy lasts, and for how many of them it has shone. All its planets share that clock. */
const lasts = (galaxy: World["galaxy"]) => minutesOf(galaxy) * 60;
function shone(galaxy: World["galaxy"]): number {
  const seconds = (Date.now() - (born(galaxy.name) ?? Date.now())) / 1000;
  // In its last moments it counts as gone, as clocks are never quite equal.
  return seconds < lasts(galaxy) - 2 ? Math.max(seconds, 0) : 0;
}

/**
 * Opens a planet as it is by now: its clock went on all the time. With a size, from 0, a new glacier sets out there,
 * and otherwise the one that was there goes on.
 */
async function start(nextWorld: World, nextSeed: number, level?: number): Promise<void> {
  const mine = ++starts;
  loading = true;
  const found = load(nextWorld.name, nextSeed);
  const saved: Save = found ?? { ticks: 0, seenAt: Date.now(), commands: [], level: level ?? 0, spent: (shone(nextWorld.galaxy) * number("game", "PACE") * nextWorld.galaxy.pace) / 60 };
  // New glaciers begin on easy planets. Developers may look at any.
  if (!found && level === undefined && !reaches(nextWorld) && !import.meta.env.DEV) return openMenu(false);
  if (!found && !saved.spent) bear(nextWorld.galaxy.name);
  // The same commands at the same ticks rebuild the same game. A snapshot saves most of that work.
  const snapshot = await kept(nextWorld.name);
  if (mine !== starts) return;
  const usable = snapshot?.seed === nextSeed && snapshot.ticks <= saved.ticks && snapshot.given <= saved.commands.length;
  const restored = usable ? Game.restore(snapshot.game) : undefined;
  const fresh = restored ?? new Game(nextSeed, numbers(nextWorld), saved.level ?? 0, saved.spent ?? 0);
  let next = restored ? snapshot!.given : 0;
  let tick = restored ? snapshot!.ticks : 0;
  const from = tick;
  const now = Math.max(Date.now() - saved.seenAt, 0) / 1000 / fresh.real_seconds_per_tick + saved.ticks;
  if (found && now >= fresh.last_tick) {
    // Its sun died in the meantime, and another planet has formed.
    fresh.free();
    remove(nextWorld.name, nextSeed);
    return start(nextWorld, randomSeed(), level);
  }
  let sliced = performance.now();
  /** Lets the page draw now and then. Returns false if another planet has been asked for. */
  const breathe = async () => {
    if (performance.now() - sliced < SLICE) return true;
    $("loading").hidden = false;
    $<HTMLProgressElement>("loading").value = (tick - from) / Math.max(now - from, 1);
    await new Promise((resolve) => setTimeout(resolve));
    sliced = performance.now();
    if (mine === starts) return true;
    fresh.free();
    return false;
  };
  const step = () => {
    fresh.tick();
    tick++;
  };
  while (true) {
    while (saved.commands[next]?.[0] === tick) fresh.obey(saved.commands[next++][1]);
    if (tick >= saved.ticks || fresh.is_burnt) break;
    step();
    if (!(await breathe())) return;
  }

  // Then play on through the time since.
  const away = Math.max(Date.now() - saved.seenAt, 0) / 1000;
  let left = away;
  while (left >= fresh.real_seconds_per_tick && !fresh.is_burnt) {
    left -= fresh.real_seconds_per_tick;
    step();
    if (!(await breathe())) return;
  }
  saved.ticks = tick;
  if (found && level !== undefined) {
    fresh.obey(-5 - level);
    saved.commands.push([tick, -5 - level]);
  }

  enter(fresh, saved, left, nextWorld, nextSeed);
}

/** Joins a planet on the server, where the player's glacier has its place, or sets out if they are new. Whoever
 * `chose` it also sets out if their last glacier there is gone. */
async function join(to: World, chose = false): Promise<void> {
  const mine = ++starts;
  loading = true;
  line?.close();
  line = undefined;
  const bar = $<HTMLProgressElement>("loading");
  bar.hidden = false;
  bar.removeAttribute("value"); // until the server knows how long
  const wanted = () => mine === starts;
  const answer = await dial(to.name, wanted, () => wanted() && !game.is_burnt && join(to), (share) => (bar.value = share));
  if (answer === null && wanted()) {
    bar.hidden = true;
    return openMenu(false);
  }
  if (!answer) return;
  const [fresh, nextLine] = answer;
  // Someone new sets out with the first frame.
  while (wanted() && !fresh.waiting) await new Promise((resolve) => setTimeout(resolve, 20));
  if (!wanted()) return nextLine.close(), fresh.free();
  fresh.tick();
  [line, done] = [nextLine, fresh.done];
  enter(fresh, { ticks: 0, seenAt: Date.now(), commands: [] }, 0, to, 0);
  if (chose && game.is_over) command(-5);
}

function enter(fresh: Game, saved: Save, left: number, nextWorld: World, nextSeed: number) {
  const old = game;
  [game, save, unspent, world, seed] = [fresh, saved, left, nextWorld, nextSeed];
  closeMenu();
  end.close();
  $("loading").hidden = true;
  show();
  old?.free();
  // The address always names this planet, so a reload or shared link gives the same one.
  query.set("world", world.name);
  if (!SERVER) query.set("seed", String(seed));
  history.replaceState(null, "", `?${query}`);
  loading = false;
  last = Date.now();
  remember();
  photograph();
  refreshPlan();
  showStatus();
  introduce();
  checkEnd();
}

function show() {
  scene?.dispose();
  board = new Board(game);
  scene = new PlanetScene(renderer, $<HTMLCanvasElement>("marks"), game, board, select);
  scene.showMap(document.body.classList.contains("map"));
  map = new PlanetMap($<HTMLCanvasElement>("map"), game, board);
  previous = current = read(game);
  board.readAll();
}

/** Keeps the whole game as it is now, so that opening it again is quick. */
function photograph() {
  if (SERVER || loading || game.is_burnt) return;
  const dies = Date.now() + (game.last_tick - save.ticks) * game.real_seconds_per_tick * 1000;
  keep(world.name, { seed, ticks: save.ticks, given: save.commands.length, game: game.snapshot(), roster: game.roster(), dies });
}
setInterval(photograph, 60_000);
document.addEventListener("visibilitychange", () => document.hidden && photograph());

function remember() {
  if (SERVER || loading) return;
  save.seenAt = Date.now() - (unspent / warp()) * 1000;
  store(world.name, seed, save);
}
addEventListener("pagehide", remember);

/** Everything the player does goes through here, so that it is saved, or sent to the server. */
function command(order: number) {
  if (SERVER) return line?.send(order);
  game.obey(order);
  save.commands.push([save.ticks, order]);
  remember();
  refreshPlan();
}

/** Leads the path on to a hexagon the most direct way, or cuts it back if that is on or beside it. */
function select(tile: number) {
  if (loading || end.open) return;
  const before = board.path.at(-1);
  command(tile);
  if (!SERVER && tile !== before && board.path.at(-1) === before) scene?.float(board.centre(tile), "✕", HARM);
}

$("recenter").onclick = () => scene?.recenter();

function resizeMap() {
  const large = document.body.classList.toggle("map");
  scene?.showMap(large);
}
$("map-button").onclick = $("close-map").onclick = resizeMap;
const STEERS: Record<string, number> = { ArrowLeft: -1, ArrowUp: -2, ArrowRight: -3 };
addEventListener("keydown", (e) => {
  if (loading || document.body.classList.contains("menu") || e.metaKey || e.ctrlKey || e.repeat) return;
  if (e.key === "m" || (e.key === "Escape" && document.body.classList.contains("map"))) resizeMap();
  if (e.key in STEERS && !end.open) {
    e.preventDefault();
    command(STEERS[e.key]);
  }
});

function refreshPlan() {
  plannedFrom = game.tile;
  board.readPath();
}

const [FREEZES, BOILS] = [number("climate", "FREEZES"), number("climate", "BOILS")];
// Below the snowflake glaciers run freely; above the steam water boils away, first at the equator, which is warmer.
$("snows").style.bottom = `${heightOf(FREEZES)}px`;
$("boils").style.bottom = `${heightOf(BOILS - number("planet", "POLE_COLD") / 2)}px`;
/** Pixels up the thermometer, which starts above its bulb. */
function heightOf(heat: number) {
  return 27 + heat * 120;
}
/** From ice blue through mild yellow to red. */
function heatColor(heat: number) {
  const hue = heat < FREEZES ? 210 - (30 * heat) / FREEZES : 60 * (1 - Math.min((heat - FREEZES) / (BOILS - FREEZES), 1));
  return `hsl(${Math.round(hue)} 85% 58%)`;
}
/** The longest wait that the forecast shows, in minutes. */
const LONGEST = Number(text("climate", "GAP").split(" ")[1]);

function showStatus() {
  const { heat, swelling, wait, next } = readClimate(game);
  const thermometer = $("thermometer");
  thermometer.ariaValueNow = String(Math.round(heat * 100));
  const { style } = $("planet");
  style.setProperty("--heat", heatColor(heat));
  $("mercury").style.height = `${heat * 100}%`;
  // Where the heat is going, on a clock that empties until it gets there.
  const forecast = $("forecast").style;
  forecast.bottom = `${heightOf(next)}px`;
  forecast.setProperty("--next", heatColor(next));
  forecast.setProperty("--wait", `${Math.min(wait / LONGEST, 1) * 360}deg`);
  style.setProperty("--sun", `${20 + 40 * swelling}px`);
  style.setProperty("--sunlight", sunColor(game.age));
  const now = performance.now();
  if (now - weighed.at > 1500) {
    // Losing a hundredth of itself in this time is a danger; less is just weather.
    $("glacier").classList.toggle("melting", game.mass < weighed.mass * 0.99);
    weighed = { mass: game.mass, at: now };
  }
  // What a meteorite gave, on a clock that empties.
  for (const [id, left] of [["boost", game.fast], ["sight", game.sight]] as const) {
    most[id] = left ? Math.max(most[id], left) : 0;
    $(id).hidden = !left;
    $(id).style.setProperty("--left", `${(left / (most[id] || 1)) * 360}deg`);
  }
  setText("level", String(game.level));
  $("glacier").ariaValueNow = String(game.level);
  $("glacier").style.setProperty("--grown", `${game.growth * 100}%`);
}

const end = $<HTMLDialogElement>("end");
/** The glacier is gone, while its planet and the others there go on, unless the sun has burnt them all. */
function checkEnd() {
  if (!game.is_over || document.body.classList.contains("menu")) return;
  // A rival absorbed it, it melted, or the sun swallowed the planet.
  setText("fate", game.is_burnt ? "☼" : game.absorbed ? "×" : "≈");
  $("again").hidden = !reaches(world);
  if (!end.open) end.show(); // not as a modal, so that one can still look around the planet
}
$("again").onclick = () => {
  setOut(world, 0);
};

/** Sets out on the planet of a world as it is by now, or on a new one if there is none. */
function setOut(to: World, level: number) {
  if (SERVER) {
    // The server knows how big a traveller may arrive.
    if (game && line && to === world && !game.is_burnt) return closeMenu(), command(-5), introduce();
    if (game && !game.is_over) command(-4);
    end.close();
    // The menu stays until the planet is ready, as that can take a minute and minds change.
    $("stay").hidden = true;
    return void join(to, true);
  }
  if (game?.is_burnt) remove(world.name, seed);
  else if (game && to === world) {
    command(-5 - level);
    end.close();
    closeMenu();
    show();
    refreshPlan();
    showStatus();
    return;
  } else if (game && !game.is_over) command(-4);
  if (game) photograph();
  start(to, visited(to.name) ?? randomSeed(), level);
}

/** The share of its size that a glacier takes along to another planet. */
const keeps = (to: World) => Number(text("game", "KEEPS").split(" ")[to.galaxy === world.galaxy ? 0 : 1]);

/** Who is on each planet and how old its sun is: as it is now, or for who is there as it was when last seen here.
 * Nothing for those that nobody has been to. */
async function news(planets: World[]): Promise<(News | undefined)[]> {
  if (SERVER) {
    const lines = (await askAround()).split("\n");
    return planets.map(({ name }) => {
      const from = lines.findIndex((line) => line.startsWith(`${name} `));
      const to = lines.findIndex((line, i) => i > from && !line.includes("\t"));
      const [, age, home] = from < 0 ? [] : lines[from].split(" ");
      return from < 0 ? undefined : { age: Number(age), home: !!home, roster: lines.slice(from + 1, to).join("\n") || undefined };
    });
  }
  return Promise.all(planets.map(async (to) => {
    const age = shone(to.galaxy) / lasts(to.galaxy);
    if (game && to === world && !game.is_burnt) return { age, roster: game.roster() };
    const seen = await kept(to.name);
    const there = seen && seen.seed === visited(to.name) && seen.dies > Date.now();
    return { age, roster: there ? seen.roster : undefined };
  }));
}

/** Whether a glacier may go to a planet: a new one only where it is easy, and one that comes through a portal to
 * another galaxy only if it is big enough. */
const reaches = (to: World, portal = false) => !to.galaxy.entry || (portal && (to.galaxy === world.galaxy || game.level >= to.galaxy.entry));

/** Shows the planets to choose from. Through a portal the glacier goes along, and until then time goes on here. */
function openMenu(portal: boolean) {
  end.close();
  if (document.body.classList.contains("map")) resizeMap();
  document.body.classList.add("menu");
  const levelOn = (to: World) => Math.floor(game.level * keeps(to));
  showWorlds($("menu"), portal ? world : undefined, portal ? levelOn : undefined, (to) => {
    setOut(to, portal && !game.is_over ? levelOn(to) : 0);
  }, news, (to) => reaches(to, portal && !game.is_over));
  $("stay").hidden = !portal;
}
const closeMenu = () => document.body.classList.remove("menu");
$("stay").onclick = closeMenu;
$("leave").onclick = () => openMenu(false);
let unsure = 0;
/** Leaving gives the glacier up, so the first press only turns the button red for a moment. */
$("exit").onclick = () => {
  if (loading) return;
  const sure = $("exit").ariaPressed === "true";
  clearTimeout(unsure);
  $("exit").ariaPressed = String(!sure);
  if (!sure) return void (unsure = setTimeout(() => ($("exit").ariaPressed = "false"), 3000));
  command(-4);
  openMenu(false);
};
const NAME = "glacier2:name";
const nameBox = $<HTMLInputElement>("name");
// shortcut: anyone can take any name, until there are logins
try {
  nameBox.value = localStorage.getItem(NAME) ?? "";
} catch {
  // Blocked: nameless until they type one.
}
/** Shows the player's name, and tells the others. A server forgets it with each glacier. */
function introduce() {
  const name = nameBox.value.trim();
  setText("who", name);
  line?.introduce(name);
}
nameBox.onchange = () => {
  try {
    localStorage.setItem(NAME, nameBox.value.trim());
  } catch {
    // Only for this visit, then.
  }
  introduce();
};
// In braces, as a handler that returns false takes the key away.
nameBox.onkeydown = ({ key }) => {
  if (key === "Enter") nameBox.blur();
};
/** The portal it stands at has been noticed. */
let noticed = false;

const asked = query.get("seed");
let last = Date.now();
let mapDrawn = 0;
let remembered = 0;
const askedWorld = WORLDS.find(({ name }) => name === query.get("world"));
if (SERVER) askedWorld ? join(askedWorld) : openMenu(false);
else if (asked && /^\d+$/.test(asked)) await start(askedWorld ?? WORLDS[0], Number(asked) >>> 0);
else {
  const [name, lastSeed] = load.last() ?? [];
  const lastWorld = WORLDS.find((world) => world.name === name);
  // The very first planet is chosen freely.
  if (lastWorld) await start(lastWorld, lastSeed!);
  else openMenu(false);
}

function frame(now: number) {
  requestAnimationFrame(frame);
  if (loading) return;
  // Wall-clock time, so the glacier keeps going while the tab is hidden or the computer sleeps.
  const seconds = Math.max(Date.now() - last, 0) / 1000;
  last = Date.now();
  if (!game.is_burnt) unspent += seconds * warp();
  if (SERVER) {
    // As far as the server allows and no further, but not much behind it either.
    const behind = game.waiting * game.real_seconds_per_tick;
    if (behind > TOO_LATE || game.astray) return void join(world);
    unspent = Math.max(Math.min(unspent, behind), behind - 0.3);
  }
  let ticked = false;
  let [shrank, grew, hit] = [false, false, 0];
  const began = performance.now();
  // After a long absence it catches up over several frames.
  while (unspent >= game.real_seconds_per_tick && !game.is_burnt && performance.now() - began < SLICE) {
    unspent -= game.real_seconds_per_tick;
    save.ticks++;
    ticked = true;
    previous = current;
    const { level, mass } = game;
    game.tick();
    current = read(game);
    const [x, y, z, radius] = game.impact();
    if (radius) scene!.strike(new Vector3(x, y, z), radius);
    const met = game.meetings();
    for (let i = 0; i < met.length; i += 3) scene!.float(new Vector3().fromArray(met, i), "✹", GAIN);
    gained += Math.max(game.mass - mass, 0);
    hit += game.hit;
    if (game.opened) scene!.float(current.pos, "◎", GAIN);
    if (game.rock) scene!.float(current.pos, GIFTS[game.rock - 1], GAIN);
    if (game.level < level) shrank = true;
    if (game.level > level) grew = true;
  }
  if (ticked) {
    if (game.done !== done) {
      done = game.done;
      if (end.open && !game.is_over) {
        end.close();
        show();
      }
      refreshPlan();
    }
    if (now - remembered > 1000) {
      remembered = now;
      remember();
    }
    if (gained >= Math.max(1, FLOAT_FROM * game.mass)) {
      scene!.float(current.pos, `+${gained.toFixed(0)}`, GAIN);
      gained = 0;
    }
    if (hit) scene!.float(current.pos, `−${hit}`, HARM);
    if (game.is_over) checkEnd();
    else if (shrank || grew) {
      glow(shrank ? HARM : COLD);
      stir(!shrank);
    }
    board.tick();
    if (game.at_portal && !noticed) openMenu(true);
    noticed = game.at_portal;
    if (game.tile !== plannedFrom) refreshPlan();
  }

  // Glacier ticks are seconds apart; blend between them so motion is smooth.
  const blend = Math.min(unspent / game.real_seconds_per_tick, 1);
  const pos = previous.pos.clone().lerp(current.pos, blend).normalize();
  const heading = previous.heading.clone().lerp(current.heading, blend).normalize();
  board.readSome();
  scene!.render(pos, heading, seconds);

  $("recenter").hidden = !scene!.adrift;
  if (now - mapDrawn > 100) {
    mapDrawn = now;
    map.draw(pos, heading, scene!.at);
    showStatus();
  }
}
requestAnimationFrame(frame);

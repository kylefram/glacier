import { Vector3, WebGLRenderer } from "three";
import { Game } from "../pkg/sim.js";
import { Board } from "./board";
import { readClimate } from "./look";
import { PlanetMap } from "./map";
import { dial, type Line, SERVER, TOO_LATE } from "./net";
import { number, text } from "./params";
import { keep, kept, load, remove, type Save, store, visited } from "./save";
import { PlanetScene } from "./scene";
import { numbers, showWorlds, type World, WORLDS } from "./worlds";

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
/** Shakes or swells the hexagon that shows the glacier's width. */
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
/** The most that was left of the speed from a meteorite. */
let boost = 0;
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

/**
 * Opens a planet as it is by now: its clock went on all the time. With a width a new glacier sets out there,
 * and otherwise the one that was there goes on.
 */
async function start(nextWorld: World, nextSeed: number, width?: number): Promise<void> {
  const mine = ++starts;
  loading = true;
  const found = load(nextWorld.name, nextSeed);
  const saved: Save = found ?? { ticks: 0, seenAt: Date.now(), commands: [], width: width ?? 1 };
  // The same commands at the same ticks rebuild the same game. A snapshot saves most of that work.
  const snapshot = await kept(nextWorld.name);
  if (mine !== starts) return;
  const usable = snapshot?.seed === nextSeed && snapshot.ticks <= saved.ticks && snapshot.given <= saved.commands.length;
  const restored = usable ? Game.restore(snapshot.game) : undefined;
  const fresh = restored ?? new Game(nextSeed, numbers(nextWorld), saved.width ?? 1);
  let next = restored ? snapshot!.given : 0;
  let tick = restored ? snapshot!.ticks : 0;
  const from = tick;
  const now = Math.max(Date.now() - saved.seenAt, 0) / 1000 / fresh.real_seconds_per_tick + saved.ticks;
  if (found && now >= fresh.last_tick) {
    // Its sun died in the meantime, and another planet has formed.
    fresh.free();
    remove(nextWorld.name, nextSeed);
    return start(nextWorld, randomSeed(), width);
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
  if (found && width) {
    fresh.obey(-4 - width);
    saved.commands.push([tick, -4 - width]);
  }

  enter(fresh, saved, left, nextWorld, nextSeed);
}

/** Joins a planet on the server, where the player's glacier has its place, or sets out if they are new. */
async function join(to: World): Promise<void> {
  const mine = ++starts;
  loading = true;
  line?.close();
  const bar = $<HTMLProgressElement>("loading");
  bar.hidden = false;
  bar.removeAttribute("value"); // nobody knows how long
  const wanted = () => mine === starts;
  const answer = await dial(to.name, wanted, () => wanted() && !game.is_burnt && join(to));
  if (!answer) return;
  const [fresh, nextLine] = answer;
  // Someone new sets out with the first frame.
  while (wanted() && !fresh.waiting) await new Promise((resolve) => setTimeout(resolve, 20));
  if (!wanted()) return nextLine.close(), fresh.free();
  fresh.tick();
  [line, done] = [nextLine, fresh.done];
  enter(fresh, { ticks: 0, seenAt: Date.now(), commands: [] }, 0, to, 0);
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
  checkEnd();
}

function show() {
  scene?.dispose();
  board = new Board(game);
  scene = new PlanetScene(renderer, $<HTMLCanvasElement>("marks"), game, board, select, world.galaxy.color);
  scene.showMap(document.body.classList.contains("map"));
  map = new PlanetMap($<HTMLCanvasElement>("map"), game, board);
  previous = current = read(game);
  board.readAll();
}

/** Keeps the whole game as it is now, so that opening it again is quick. */
function photograph() {
  if (SERVER || loading || game.is_burnt) return;
  keep(world.name, { seed, ticks: save.ticks, given: save.commands.length, game: game.snapshot() });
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
  style.setProperty("--sunlight", `color-mix(in srgb, #ff4a20 ${Math.round(100 * swelling)}%, ${world.galaxy.color})`);
  const now = performance.now();
  if (now - weighed.at > 1500) {
    // Losing a hundredth of itself in this time is a danger; less is just weather.
    $("glacier").classList.toggle("melting", game.mass < weighed.mass * 0.99);
    weighed = { mass: game.mass, at: now };
  }
  // The speed from a meteorite, on a clock that empties.
  boost = game.fast ? Math.max(boost, game.fast) : 0;
  $("boost").hidden = !game.fast;
  $("boost").style.setProperty("--left", `${(game.fast / (boost || 1)) * 360}deg`);
  setText("widths", String(game.widths));
  $("glacier").ariaValueNow = String(game.widths);
  $("glacier").style.setProperty("--grown", `${game.growth * 100}%`);
}

const end = $<HTMLDialogElement>("end");
/** The glacier is gone, while its planet and the others there go on, unless the sun has burnt them all. */
function checkEnd() {
  if (!game.is_over || document.body.classList.contains("menu")) return;
  // A rival absorbed it, it melted, or the sun swallowed the planet.
  setText("fate", game.is_burnt ? "☼" : game.absorbed ? "×" : "≈");
  if (!end.open) end.show(); // not as a modal, so that one can still look around the planet
}
$("again").onclick = () => {
  setOut(world, 1);
};

/** Sets out on the planet of a world as it is by now, or on a new one if there is none. */
function setOut(to: World, width: number) {
  if (SERVER) {
    closeMenu();
    // The server knows how wide a traveller may arrive.
    if (game && to === world && !game.is_burnt) return command(-5);
    if (game && !game.is_over) command(-4);
    end.close();
    return void join(to);
  }
  if (game?.is_burnt) remove(world.name, seed);
  else if (game && to === world) {
    command(-4 - width);
    end.close();
    closeMenu();
    show();
    refreshPlan();
    showStatus();
    return;
  } else if (game && !game.is_over) command(-4);
  if (game) photograph();
  start(to, visited(to.name) ?? randomSeed(), width);
}

/** The share of its width that a glacier takes along to another planet. */
const keeps = (to: World) => Number(text("game", "KEEPS").split(" ")[to.galaxy === world.galaxy ? 0 : 1]);

/** Shows the planets to choose from. Through a portal the glacier goes along, and until then time goes on here. */
function openMenu(portal: boolean) {
  end.close();
  if (document.body.classList.contains("map")) resizeMap();
  document.body.classList.add("menu");
  const widthOn = (to: World) => Math.max(1, Math.floor(game.widths * keeps(to)));
  showWorlds($("menu"), portal ? world : undefined, portal ? widthOn : undefined, (to) => {
    const width = portal && !game.is_over ? widthOn(to) : 1;
    setOut(to, width);
  });
  $("stay").hidden = !portal;
}
const closeMenu = () => document.body.classList.remove("menu");
$("stay").onclick = closeMenu;
$("leave").onclick = () => openMenu(false);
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
  let [melted, grew, cut] = [false, false, 0];
  const began = performance.now();
  // After a long absence it catches up over several frames.
  while (unspent >= game.real_seconds_per_tick && !game.is_burnt && performance.now() - began < SLICE) {
    unspent -= game.real_seconds_per_tick;
    save.ticks++;
    ticked = true;
    previous = current;
    const { widths, mass } = game;
    game.tick();
    current = read(game);
    const [x, y, z, radius] = game.impact();
    if (radius) scene!.strike(new Vector3(x, y, z), radius);
    const met = game.meetings();
    for (let i = 0; i < met.length; i += 4) scene!.float(new Vector3().fromArray(met, i), met[i + 3] ? "✹" : "✂", GAIN);
    gained += Math.max(game.mass - mass, 0);
    cut += game.cut;
    if (game.opened) scene!.float(current.pos, "◎", GAIN);
    if (game.rock) scene!.float(current.pos, game.rock === 2 ? "↯" : "⬢", GAIN);
    if (game.widths < widths) melted = true;
    if (game.widths > widths) grew = true;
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
    if (cut) scene!.float(current.pos, `−${Math.ceil(cut)}`, HARM);
    if (game.is_over) checkEnd();
    else if (melted || grew) {
      glow(melted ? HARM : COLD);
      stir(!melted);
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

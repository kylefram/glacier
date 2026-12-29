import { Vector3, WebGLRenderer } from "three";
import { Game, prize_mass } from "../pkg/sim.js";
import { Board } from "./board";
import { PRIZES, readClimate, readRivals, type Rival, type Skin } from "./look";
import { PlanetMap } from "./map";
import { number } from "./params";
import { keep, kept, load, type Command, remove, type Save, store } from "./save";
import { PlanetScene } from "./scene";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const setText = (id: string, text: string) => {
  if ($(id).textContent !== text) $(id).textContent = text;
};

const query = new URLSearchParams(location.search);
const fast = $("fast");
/** How many times faster than real time to run: the developer's button, or 1. */
const warp = () => (fast.ariaPressed === "true" ? 3 : 1);
fast.hidden = !import.meta.env.DEV;
fast.onclick = () => (fast.ariaPressed = String(fast.ariaPressed !== "true"));
const renderer = new WebGLRenderer({ canvas: $<HTMLCanvasElement>("view"), antialias: true });
renderer.setPixelRatio(Math.min(devicePixelRatio, 2));

/** As on a clock: 4:05 or 1:04:05. */
function duration(seconds: number): string {
  const two = (n: number) => String(Math.floor(n) % 60).padStart(2, "0");
  return seconds < 3600 ? `${Math.floor(seconds / 60)}:${two(seconds)}` : `${Math.floor(seconds / 3600)}:${two(seconds / 60)}:${two(seconds)}`;
}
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
const randomSeed = () => Math.floor(Math.random() * 2 ** 32);

function read(game: Game) {
  return { pos: new Vector3().fromArray(game.position()), heading: new Vector3().fromArray(game.heading()), rivals: readRivals(game) };
}

let game: Game;
let save: Save;
let scene: PlanetScene | undefined;
let map: PlanetMap;
let board: Board;
let previous: ReturnType<typeof read>;
let current: ReturnType<typeof read>;
let plannedFrom = -1;
/** The rear-view mirror is up. */
let mirror = false;
/** The age the planet was in when last looked at, to show a new one. */
let state = "";
let lastHeat = 0;
/** Its mass a moment ago, to show when it is shrinking. */
let weighed = { mass: 0, at: 0 };

const IDLE = number("view", "IDLE");
/** Real seconds since the last tick. */
let unspent = 0;

/** Goes up with each start, so that one overtaken by the next gives up. */
let starts = 0;
/** A planet is being rebuilt, so there is nothing to play or save yet. */
let loading = true;
/** Milliseconds of work before the page may draw again. */
const SLICE = 40;

/** Starts this seed's planet, or picks it up where it would be by now. */
async function start(seed: number) {
  const mine = ++starts;
  loading = true;
  const saved: Save = load(seed) ?? { ticks: 0, seenAt: Date.now(), commands: [] };
  // The same commands at the same ticks rebuild the same game. A snapshot saves most of that work.
  const snapshot = await kept();
  if (mine !== starts) return;
  const usable = snapshot?.seed === seed && snapshot.ticks <= saved.ticks && snapshot.given <= saved.commands.length;
  const restored = usable ? Game.restore(snapshot.game) : undefined;
  const fresh = restored ?? new Game(seed);
  let next = restored ? snapshot!.given : 0;
  let tick = restored ? snapshot!.ticks : 0;
  const from = tick;
  const now = Math.max(Date.now() - saved.seenAt, 0) / 1000 / fresh.real_seconds_per_tick + saved.ticks;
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
    while (saved.commands[next]?.[0] === tick) apply(fresh, saved.commands[next++]);
    if (tick >= saved.ticks || fresh.is_over) break;
    step();
    if (!(await breathe())) return;
  }

  // Then play on through the time since.
  const away = Math.max(Date.now() - saved.seenAt, 0) / 1000;
  let left = away;
  while (left >= fresh.real_seconds_per_tick && !fresh.is_over) {
    left -= fresh.real_seconds_per_tick;
    step();
    if (!(await breathe())) return;
  }
  saved.ticks = tick;

  const old = game;
  [game, save, unspent] = [fresh, saved, left];
  $("loading").hidden = true;
  show();
  old?.free();
  // The address always names this planet, so a reload or shared link gives the same one.
  query.set("seed", String(seed));
  history.replaceState(null, "", `?${query}`);
  loading = false;
  last = Date.now();
  remember();
  photograph();
  refreshPlan();
  showStatus();
  state = game.state;
  checkEnd();
}

/** Draws the game in the chosen skin. */
function show() {
  scene?.dispose();
  board = new Board(game);
  scene = new PlanetScene(renderer, $<HTMLCanvasElement>("marks"), game, board, select, skin);
  scene.mirror = mirror;
  scene.showMap(document.body.classList.contains("map"));
  map = new PlanetMap($<HTMLCanvasElement>("map"), game, board);
  previous = current = read(game);
  board.readAll();
}

/** Keeps the whole game as it is now, so that opening it again is quick. */
function photograph() {
  if (loading || game.is_over) return;
  keep({ seed: Number(query.get("seed")), ticks: save.ticks, given: save.commands.length, game: game.snapshot() });
}
setInterval(photograph, number("view", "SNAPSHOT_EVERY") * 1000);
document.addEventListener("visibilitychange", () => document.hidden && photograph());

function remember() {
  if (loading) return;
  save.seenAt = Date.now() - (unspent / warp()) * 1000;
  store(Number(query.get("seed")), save);
}
addEventListener("pagehide", remember);

function apply(game: Game, [, name, ...args]: Command) {
  if (name === "steer") game.steer(args[0]);
  else if (name === "select") game.select(args[0]);
  else game.clear_course();
}

/** Everything the player does goes through here, so that it is saved. */
function command(name: Command[1], ...args: number[]) {
  if (loading) return;
  const entry: Command = [save.ticks, name, ...args];
  apply(game, entry);
  save.commands.push(entry);
  remember();
  refreshPlan();
}

/** Leads the path on to a hexagon the quickest way, or cuts it back if that is on or beside it. */
function select(tile: number) {
  const before = board.path.at(-1);
  command("select", tile);
  if (tile !== before && board.path.at(-1) === before) scene?.float(board.centre(tile), "✕", HARM);
}
const STEERS: Record<string, number> = { ArrowLeft: 1, ArrowUp: 0, ArrowRight: -1 };
addEventListener("keydown", (e) => {
  if (!(e.key in STEERS) || e.repeat || end.open) return;
  e.preventDefault();
  command("steer", STEERS[e.key]);
});
$("clear").onclick = () => command("clear");
// The skin is chosen once for all planets.
const SKIN = "glacier:skin";
const SKINS: Skin[] = ["wild", "detailed", "flash"];
let skin: Skin = "wild";
try {
  skin = SKINS.find((name) => name === localStorage.getItem(SKIN)) ?? skin;
} catch {
  // Storage is blocked: use the default skin.
}
$("skin").onclick = () => {
  if (loading) return;
  skin = SKINS[(SKINS.indexOf(skin) + 1) % SKINS.length];
  try {
    localStorage.setItem(SKIN, skin);
  } catch {
    // Storage is blocked: the choice lasts until the page closes.
  }
  show();
  refreshPlan();
};

// In the wild skin the controls fade away until the mouse or a key is touched.
let touched = performance.now();
for (const kind of ["pointermove", "pointerdown", "keydown", "wheel", "focusin"]) addEventListener(kind, () => (touched = performance.now()), { passive: true });

$("recenter").onclick = () => scene?.recenter();

function resizeMap() {
  const large = document.body.classList.toggle("map");
  scene?.showMap(large);
}
$("map-button").onclick = $("close-map").onclick = resizeMap;
addEventListener("keydown", (e) => {
  if (end.open || e.metaKey || e.ctrlKey || e.repeat) return;
  if (e.key === "m" || (e.key === "Escape" && document.body.classList.contains("map"))) resizeMap();
});

// Space shows or hides the rear-view mirror.
addEventListener("keydown", (e) => {
  if (e.key !== " " || end.open || e.repeat || (e.target as Element).closest("button, input, select, summary")) return;
  e.preventDefault();
  mirror = !mirror;
  if (scene) scene.mirror = mirror;
});
// A button clicked with the mouse must not keep the space bar to itself.
addEventListener("click", (e) => {
  if (e.detail) (document.activeElement as HTMLElement | null)?.blur();
});

const secondsPerHexagon = (speed: number) => (game.tile_width / speed) * game.real_seconds_per_tick;

function refreshPlan() {
  plannedFrom = game.tile;
  board.readPath();
  const count = board.path.length;
  $("path").hidden = count < 2; // it is always bound for the next hexagon
  setText("arrival", `⏱ ${duration(count * secondsPerHexagon(game.top_speed))}`);
}

// Below the snowflake snow spreads from the poles; above the steam water boils away.
$("snows").style.bottom = `${heightOf(number("climate", "ICE_AGE"))}px`;
$("boils").style.bottom = `${heightOf(number("climate", "WARM_AGE"))}px`;
/** Pixels up the thermometer, which starts above its bulb. */
function heightOf(heat: number) {
  return 27 + heat * 120;
}

function showStatus() {
  const { heat, sunExpansion } = readClimate(game);
  const thermometer = $("thermometer");
  thermometer.ariaValueNow = String(Math.round(heat * 100));
  const { style } = $("planet");
  // From ice blue through mild yellow to red.
  style.setProperty("--heat", `hsl(${Math.round(210 - 210 * Math.min(heat / 0.75, 1))} 85% 58%)`);
  $("mercury").style.height = `${heat * 100}%`;
  if (heat !== lastHeat) setText("trend", heat > lastHeat ? "▲" : "▼");
  lastHeat = heat;
  style.setProperty("--sun", `${20 + 40 * sunExpansion}px`);
  style.setProperty("--sunlight", `hsl(${Math.round(48 - 40 * sunExpansion)} 100% 60%)`);
  const now = performance.now();
  if (now - weighed.at > 1500) {
    // Losing a hundredth of itself in this time is a danger; less is just weather.
    $("glacier").classList.toggle("melting", game.mass < weighed.mass * 0.99);
    weighed = { mass: game.mass, at: now };
  }
  setText("widths", String(game.widths));
  $("glacier").ariaValueNow = String(game.widths);
  $("glacier").style.setProperty("--grown", `${game.growth * 100}%`);
}

const end = $<HTMLDialogElement>("end");
/** Only the end of the glacier stops the game. */
function checkEnd() {
  if (!game.is_over || end.open) return;
  // The sun swallowed the planet, a stronger glacier the player, or it melted.
  setText("fate", !game.is_lost ? "☀️" : game.absorbed_by ? "▲" : "🔥");
  end.showModal();
}
end.addEventListener("cancel", (e) => e.preventDefault()); // the only way on is a new planet
$("again").onclick = () => {
  end.close();
  remove(Number(query.get("seed")));
  start(randomSeed());
};

const AGES: Record<string, string> = { "Ice age": COLD, "Hot age": "#ff8a2b", "Expanding sun": HARM };
/** Ages come and go while everyone plays on, so they only tint the screen for a moment. */
function showAge() {
  if (game.state === state) return;
  // Once it is cool enough for water, the edges turn blue.
  const color = state === "Hot age" ? "#2f9be0" : AGES[game.state];
  state = game.state;
  if (color) glow(color);
}

/** Shows what has happened to the player, who is number 0, among glaciers. */
function showEvents(events: Float32Array) {
  for (let i = 0; i < events.length; i += 4) {
    const [what, a, b, mass] = events.subarray(i, i + 4);
    if (what > 1 || (a !== 0 && b !== 0)) continue;
    glow(a === 0 ? GAIN : HARM);
    if (what === 1) scene!.float(current.pos, `${a === 0 ? "+" : "−"}${mass.toFixed(1)}`, a === 0 ? GAIN : HARM);
  }
}

const asked = query.get("seed");
let last = Date.now();
let mapDrawn = 0;
let remembered = 0;
await start(asked && /^\d+$/.test(asked) ? Number(asked) >>> 0 : (load.last() ?? randomSeed()));

function frame(now: number) {
  requestAnimationFrame(frame);
  if (loading) return;
  // Wall-clock time, so the glacier keeps going while the tab is hidden or the computer sleeps.
  const seconds = Math.max(Date.now() - last, 0) / 1000;
  last = Date.now();
  if (!game.is_over) unspent += seconds * warp();
  let absorbed: number[] = [];
  let ticked = false;
  let [melted, grew] = [false, false];
  while (unspent >= game.real_seconds_per_tick && !game.is_over) {
    unspent -= game.real_seconds_per_tick;
    save.ticks++;
    ticked = true;
    previous = current;
    const widths = game.widths;
    absorbed.push(...game.tick());
    current = read(game);
    showEvents(game.events());
    showAge();
    const [x, y, z, radius] = game.impact();
    if (radius) scene!.strike(new Vector3(x, y, z), radius);
    if (game.widths < widths) melted = true;
    if (game.widths > widths) grew = true;
  }
  if (ticked) {
    if (now - remembered > 1000) {
      remembered = now;
      remember();
    }
    for (let i = 0; i < absorbed.length; i += 2) {
      const [kind, power] = [absorbed[i], absorbed[i + 1]];
      scene!.float(current.pos, `+${prize_mass(kind, power).toFixed(1)}`, PRIZES[kind].color);
    }
    if (game.is_over) checkEnd();
    else if (melted || grew) {
      glow(melted ? HARM : COLD);
      stir(!melted);
    }
    board.tick();
    if (absorbed.length || game.tile !== plannedFrom) refreshPlan();
  }

  // Glacier ticks are seconds apart; blend between them so motion is smooth.
  const blend = Math.min(unspent / game.real_seconds_per_tick, 1);
  const pos = previous.pos.clone().lerp(current.pos, blend).normalize();
  const heading = previous.heading.clone().lerp(current.heading, blend).normalize();
  board.readSome();
  scene!.rivals = current.rivals.map((rival): Rival => {
    const before = previous.rivals.find(({ id }) => id === rival.id) ?? rival;
    return { ...rival, pos: before.pos.clone().lerp(rival.pos, blend).normalize(), heading: before.heading.clone().lerp(rival.heading, blend).normalize() };
  });
  const idle = skin === "wild" && (now - touched) / 1000 > IDLE && !end.open && !document.body.classList.contains("map");
  document.body.classList.toggle("idle", idle);
  scene!.guide += (Number(!idle) - scene!.guide) * (1 - Math.exp(-4 * seconds));
  scene!.render(pos, heading, seconds);

  $("recenter").hidden = !scene!.adrift;
  if (now - mapDrawn > 100) {
    mapDrawn = now;
    map.draw(pos, heading, scene!.at, scene!.rivals, game.mass);
    showStatus();
  }
}
requestAnimationFrame(frame);

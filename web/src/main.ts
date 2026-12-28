import { Vector3, WebGLRenderer } from "three";
import init, { Game, pickup_effects } from "../pkg/sim.js";
import { Board } from "./board";
import { PICKUPS, readClimate } from "./look";
import { PlanetMap } from "./map";
import { load, type Command, remove, type Save, store } from "./save";
import { PlanetScene } from "./scene";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const setText = (id: string, text: string) => {
  if ($(id).textContent !== text) $(id).textContent = text;
};

await init();
const query = new URLSearchParams(location.search);
/** How many times faster than real time to run: the developer's "extra fast" box, or 1. */
const warp = () => ($<HTMLInputElement>("fast").checked ? (game.is_glacier ? 300 : 5) : 1);
$("dev").hidden = !import.meta.env.DEV;
const renderer = new WebGLRenderer({ canvas: $<HTMLCanvasElement>("view"), antialias: true });
renderer.setPixelRatio(Math.min(devicePixelRatio, 2));

const percent = (factor: number) => `${factor > 1 ? "+" : "−"}${Math.round(Math.abs(factor - 1) * 100)}%`;
const effects = pickup_effects();
const effectText = PICKUPS.map((_, kind) => {
  const [speed, wait] = [effects[kind * 2], effects[kind * 2 + 1]];
  return [
    speed !== 1 && `${percent(speed)} speed`,
    wait !== 0 && `${wait > 0 ? "+" : "−"}${Math.abs(wait).toFixed(2)} turn wait`,
  ].filter(Boolean).join(", ");
});
$("legend").innerHTML = PICKUPS.map(({ name, color }, kind) =>
  `<li><i style="background:${color}"></i>${name}<span id="count-${kind}"></span><small>${effectText[kind]}</small></li>`,
).join("");

function duration(seconds: number): string {
  if (seconds < 90) return `${seconds < 10 ? seconds.toFixed(1) : Math.round(seconds)} s`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}
const billions = (age: number) => `${(age / 1000).toFixed(2)} billion years`;
const randomSeed = () => Math.floor(Math.random() * 2 ** 32);

function read(game: Game) {
  return { pos: new Vector3().fromArray(game.position()), heading: new Vector3().fromArray(game.heading()) };
}

let game: Game;
let save: Save;
let scene: PlanetScene | undefined;
let map: PlanetMap;
let board: Board;
let previous: ReturnType<typeof read>;
let current: ReturnType<typeof read>;
let counts: number[];
let plannedFrom = -1;
let toastTimer = 0;

/** Real seconds since the last tick. */
let unspent = 0;

/** Starts this seed's planet, or picks it up where it would be by now. */
function start(seed: number) {
  scene?.dispose();
  game?.free();
  game = new Game(seed);
  counts = PICKUPS.map(() => 0);
  setText("toast", "");
  save = load(seed) ?? { ticks: 0, seenAt: Date.now(), commands: [], celebrated: false };

  // Made before replaying, while the ground is untouched, so they can tell what gets carved.
  board = new Board(game);
  board.readPickups();
  scene = new PlanetScene(renderer, $<HTMLCanvasElement>("marks"), game, board, select, !$<HTMLInputElement>("flash").checked);
  map = new PlanetMap($<HTMLCanvasElement>("map"), game, board, select, () => scene!.recenter());

  // The same commands at the same ticks rebuild the same game, so that is all we save.
  let next = 0;
  let tick = 0;
  const replay = () => {
    while (save.commands[next]?.[0] === tick) apply(save.commands[next++]);
  };
  const step = () => {
    const drop = game.tick();
    if (drop) counts[drop[0]] += drop[1];
    tick++;
    return drop !== undefined;
  };
  for (replay(); tick < save.ticks && !game.is_over; replay()) step();

  // Then play on through the time since.
  const away = Math.max(Date.now() - save.seenAt, 0) / 1000;
  let collected = 0;
  const before = game.widths;
  unspent = away;
  while (unspent >= game.real_seconds_per_tick && !game.is_over) {
    unspent -= game.real_seconds_per_tick;
    if (step()) collected++;
  }
  save.ticks = tick;

  previous = current = read(game);
  board.readPickups();
  board.paint();
  scene.refresh(true);
  // The address always names this planet, so a reload or shared link gives the same one.
  query.set("seed", String(seed));
  history.replaceState(null, "", `?${query}`);
  remember();
  refreshPlan();
  showStatus();
  if (away > 60) {
    const drops = collected === 1 ? "1 drop" : `${collected} drops`;
    toast(`Welcome back. In ${duration(away)} you absorbed ${drops}${game.widths < before ? ", and magma melted you narrower" : ""}.`, 8000);
  }
  checkMilestones();
}

function remember() {
  save.seenAt = Date.now() - (unspent / warp()) * 1000;
  store(Number(query.get("seed")), save);
}
addEventListener("pagehide", remember);

function apply([, name, ...args]: Command) {
  if (name === "steer") game.steer(args[0]);
  else if (name === "select") game.select(args[0]);
  else game.clear_course();
}

/** Everything the player does goes through here, so that it is saved. */
function command(name: Command[1], ...args: number[]) {
  const entry: Command = [save.ticks, name, ...args];
  apply(entry);
  save.commands.push(entry);
  remember();
  refreshPlan();
}

/** Picks a hexagon: the path grows straight to it, or is cut back to it. */
function select(tile: number) {
  if (board.path.includes(tile) || board.canAdd(tile)) command("select", tile);
  else toast("Pick a light pink hexagon, straight on from the end of your path.", 2500);
}
const STEERS: Record<string, number> = { ArrowLeft: 1, ArrowUp: 0, ArrowRight: -1 };
addEventListener("keydown", (e) => {
  if (!(e.key in STEERS) || e.repeat || end.open) return;
  e.preventDefault();
  command("steer", STEERS[e.key]);
});
$("clear").onclick = () => command("clear");
// The skin is chosen once for all planets. Starting this one again rebuilds it in the new skin.
const SKIN = "glacier:skin";
const flash = $<HTMLInputElement>("flash");
flash.onchange = () => {
  try {
    localStorage.setItem(SKIN, flash.checked ? "flash" : "fancy");
  } catch {
    // Storage is blocked: the choice lasts until the page closes.
  }
  remember();
  start(Number(query.get("seed")));
};
try {
  flash.checked = localStorage.getItem(SKIN) === "flash";
} catch {
  // Storage is blocked: use the default skin.
}
$("recenter").onclick = () => scene!.recenter();

function resizeMap() {
  const large = $("map-panel").classList.toggle("large");
  setText("resize", large ? "Close map" : "Open map");
}
$("resize").onclick = resizeMap;
addEventListener("keydown", (e) => {
  if (end.open || e.metaKey || e.ctrlKey || e.repeat) return;
  if (e.key === "m" || (e.key === "Escape" && $("map-panel").classList.contains("large"))) resizeMap();
});

const secondsPerHexagon = (speed: number) => (game.tile_width / speed) * game.real_seconds_per_tick;

function refreshPlan() {
  plannedFrom = game.tile;
  board.readPath();
  const count = board.path.length;
  setText("arrival", `${count} ${count === 1 ? "hexagon" : "hexagons"} · ${duration(count * secondsPerHexagon(game.top_speed))}`);
}

function showStatus() {
  setText("era", game.era);
  setText("age", `Galaxy age ${billions(game.age)}`);
  const climate = readClimate(game);
  for (const name of ["heat", "water", "life", "volcanism"] as const) {
    $<HTMLProgressElement>(name).value = climate[name];
  }
  const glacier = game.is_glacier;
  const length = game.length / game.tile_width;
  setText("form", glacier ? `Glacier, ${game.widths} wide` : length < 0.5 ? "Droplet" : length < 2 ? "Stream" : "River");
  $("river-age").hidden = glacier;
  $<HTMLProgressElement>("until-ice").value = game.river_age;
  setText("speed", game.speed > 0 ? duration(secondsPerHexagon(game.speed)) : "–");
  setText("top-speed", duration(secondsPerHexagon(game.top_speed)));
  setText("turn-gap", `${game.turn_gap} (${game.turn_wait.toFixed(2)})`);
  setText("length", length.toFixed(1));
  counts.forEach((count, kind) => setText(`count-${kind}`, String(count)));
}

function toast(text: string, milliseconds: number) {
  setText("toast", text);
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => setText("toast", ""), milliseconds);
}

function checkMilestones() {
  if (game.melted) {
    ask("Magma has melted your glacier",
      "It was only one hexagon wide, so nothing is left. You will begin again as a droplet on a new planet.",
      { new: "Begin again" });
  } else if (game.is_over) {
    ask("The sun has consumed your planet",
      "Your glacier could not leave, so it is gone. You will begin again as a droplet on a new planet.",
      { new: "Begin again" });
  } else if (game.is_glacier && !save.celebrated) {
    save.celebrated = true;
    remember();
    refreshPlan();
    const favourite = PICKUPS[counts.indexOf(Math.max(...counts))].name.toLowerCase();
    ask("The ice age has begun",
      `Your river has frozen into a glacier ${(game.length / game.tile_width).toFixed(1)} hexagons long, ` +
      `shaped mostly by ${favourite}. Each hexagon now takes about ${duration(secondsPerHexagon(game.top_speed))}, ` +
      "so plot a long course and come back later.",
      { stay: "Continue", new: "New planet" });
  }
}

const end = $<HTMLDialogElement>("end");
function ask(title: string, text: string, choices: Record<string, string>) {
  if ($("end-title").textContent === title && end.open) return;
  setText("end-title", title);
  setText("summary", text);
  $("next").innerHTML = Object.entries(choices).map(([value, label]) => `<button value="${value}">${label}</button>`).join("");
  if (!end.open) end.showModal();
}
end.addEventListener("cancel", (e) => e.preventDefault()); // every choice has a button
// Restart as the button is pressed; the dialog's own close event arrives a little later.
$("next").addEventListener("submit", (e) => {
  if ((e.submitter as HTMLButtonElement | null)?.value !== "new") return;
  if (game.is_over) remove(Number(query.get("seed")));
  start(randomSeed());
});

const asked = query.get("seed");
start(asked && /^\d+$/.test(asked) ? Number(asked) >>> 0 : (load.last() ?? randomSeed()));

let last = Date.now();
let mapDrawn = 0;
let painted = 0;
let remembered = 0;
function frame(now: number) {
  requestAnimationFrame(frame);
  // Wall-clock time, so the glacier keeps going while the tab is hidden or the computer sleeps.
  const seconds = Math.max(Date.now() - last, 0) / 1000;
  last = Date.now();
  if (!game.is_over) unspent += seconds * warp();
  let absorbed: Uint32Array | undefined;
  let ticked = false;
  let [melted, grew] = [false, false];
  while (unspent >= game.real_seconds_per_tick && !game.is_over) {
    unspent -= game.real_seconds_per_tick;
    save.ticks++;
    ticked = true;
    previous = current;
    const widths = game.widths;
    const drop = game.tick();
    current = read(game);
    if (game.widths < widths) melted = true;
    if (game.widths > widths && widths) grew = true;
    if (drop) {
      counts[drop[0]] += drop[1];
      absorbed = drop;
    }
  }
  if (ticked) {
    if (now - remembered > 1000) {
      remembered = now;
      remember();
    }
    if (absorbed) {
      const [kind, size] = absorbed;
      toast(`${size > 1 ? `Big drop, ${size}× ` : ""}${PICKUPS[kind].name}: ${effectText[kind]}`, 4000);
    }
    if (melted) toast(`Magma! Your glacier is now ${game.widths} wide.`, 6000);
    else if (grew) toast(`Your glacier is now ${game.widths} hexagons wide.`, 6000);
    board.readPickups();
    scene!.refresh();
    if (absorbed || game.tile !== plannedFrom) refreshPlan();
    checkMilestones();
  }

  // Glacier ticks are seconds apart; blend between them so motion is smooth.
  const blend = Math.min(unspent / game.real_seconds_per_tick, 1);
  const pos = previous.pos.clone().lerp(current.pos, blend).normalize();
  const heading = previous.heading.clone().lerp(current.heading, blend).normalize();
  scene!.render(pos, heading, seconds);

  $("recenter").hidden = !scene!.adrift;
  if (now - mapDrawn > 100) {
    mapDrawn = now;
    map.draw(pos, heading);
    showStatus();
  }
  // The climate drifts slowly.
  if (now - painted > 1000) {
    painted = now;
    board.paint();
  }
}
requestAnimationFrame(frame);

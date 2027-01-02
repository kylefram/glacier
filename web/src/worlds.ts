// The worlds to choose from, as params.csv lists them, and the menu that shows them without a word.
import { first_roster } from "../pkg/sim.js";
import { number, section, text } from "./params";

interface Galaxy { name: string; about: string; color: string; sun: number[]; /** The long axis of its orbits for each short one. */ ellipse: number; asteroids: number; /** How fast time passes, as a multiple. */ pace: number; /** How big a glacier has to be to come from another. */ entry: number }
export interface World {
  name: string;
  galaxy: Galaxy;
  about: string;
  rivals: number;
  /** Of its orbit: how near its sun it is. */
  shortAxis: number;
  rifts: number;
  /** Levels of the lowest and the highest ground. */
  lowest: number;
  highest: number;
  /** Of its rivals, from 0 to 1. */
  aggression: number;
}

const about = (meaning: string) => meaning.split(". ")[0];
const galaxies: Galaxy[] = section("galaxy").map(({ name, value, meaning }) => {
  const [color, ...sun] = value.split(" ");
  return { name, about: about(meaning), color, sun: sun.map(Number), ellipse: Number(sun[3]), asteroids: Number(sun[4]), pace: Number(sun[5]), entry: Number(sun[6]) };
});
export const WORLDS: World[] = section("world").map(({ name, value, meaning }) => {
  const [home, ...rest] = value.split(" ");
  const galaxy = galaxies.find((galaxy) => galaxy.name === home);
  if (!galaxy) throw new Error(`params.csv has no galaxy ${home} for ${name}`);
  const [rivals, shortAxis, rifts, lowest, highest, aggression] = rest.map(Number);
  if (!(galaxy.ellipse >= 1 && shortAxis > 0)) throw new Error(`params.csv has a wrong orbit for ${name}`);
  if (!(lowest >= 0 && highest > lowest && aggression >= 0 && aggression <= 1)) throw new Error(`params.csv has a wrong height or aggression for ${name}`);
  return { name, galaxy, about: about(meaning), rivals, shortAxis, rifts, lowest, highest, aggression };
});

/** Real minutes that the sun of a galaxy lasts. */
export const minutesOf = ({ sun, pace }: Galaxy) => (number("climate", "LIFE") * sun[0]) / number("game", "PACE") / pace;

/** In the order of World in lib.rs. */
export const numbers = ({ galaxy, rivals, shortAxis, rifts, lowest, highest, aggression }: World) =>
  new Float32Array([...galaxy.sun, rivals, shortAxis, rifts, lowest, highest, aggression]);

/** How much warmer than normal it is there on average, as Sun::new in climate.rs has it. */
const HEATS = text("climate", "HEATS").split(" ").map(Number);
const warmth = ({ galaxy, shortAxis }: World) => ((HEATS[2] + HEATS[3]) / 2) * (galaxy.sun[1] / Math.sqrt(shortAxis) - 1);

/** How large globes are drawn, in pixels. */
const SIZE = 200;
const globes = new Map<string, ImageData>();
/** The planet after its numbers: ice where it is cold, sand where it is hot, glowing cracks for its volcanoes, and
 * ridges as broad as its mountains are high. */
function globe(world: World): HTMLCanvasElement {
  const { name } = world;
  const canvas = Object.assign(document.createElement("canvas"), { width: SIZE, height: SIZE });
  const ctx = canvas.getContext("2d")!;
  const picture = globes.get(name) ?? paint(world, ctx.createImageData(SIZE, SIZE));
  globes.set(name, picture);
  ctx.putImageData(picture, 0, 0);
  return canvas;
}

function paint(world: World, picture: ImageData): ImageData {
  const { name, rifts, lowest, highest } = world;
  const warm = warmth(world);
  const rugged = (highest - lowest) / number("planet", "LEVELS");
  const seed = [...name].reduce((sum, letter) => sum * 31 + letter.charCodeAt(0), 7) % 1000;
  // Waves from all sides, the finer the weaker. About -1 to 1.
  const waves = Array.from({ length: 14 }, (_, i) => {
    const [up, around, fine] = [((i * 0.618 + seed * 0.37) % 1) * 2 - 1, seed + i * 2.4, 1.6 * 1.17 ** i];
    const out = Math.sqrt(1 - up * up);
    return [out * Math.cos(around) * fine, up * fine, out * Math.sin(around) * fine, seed * i, 0.45 / 1.09 ** i];
  });
  const noise = (x: number, y: number, z: number) => waves.reduce((sum, [a, b, c, shift, much]) => sum + much * Math.sin(a * x + b * y + c * z + shift), 0);
  /** Lines that break off here and there: how far each point is from one, where 1 is the edge of those that cover this
   * share of the globe. */
  const lines = (share: number, shift: number) => {
    const all = new Float32Array(SIZE * SIZE).fill(Infinity);
    for (let i = 0; i < all.length; i++) {
      const [x, y] = [((i % SIZE) + 0.5) / SIZE * 2 - 1, 1 - (Math.floor(i / SIZE) + 0.5) / SIZE * 2];
      const z = Math.sqrt(1 - x * x - y * y);
      if (z >= 0) all[i] = noise(y + shift, z, x) / Math.max(0.1, 0.6 + noise(z, x, y + shift));
    }
    const sorted = all.map(Math.abs).sort();
    const edge = sorted[Math.floor(share * SIZE * SIZE * Math.PI / 4)];
    return all.map((off) => off / edge);
  };
  const [crests, cracks] = [lines(0.07 * rugged, 3), lines(0.035 * rifts, 8)];
  for (let i = 0; i < SIZE * SIZE; i++) {
    const [x, y] = [((i % SIZE) + 0.5) / SIZE * 2 - 1, 1 - (Math.floor(i / SIZE) + 0.5) / SIZE * 2];
    const flat = x * x + y * y;
    if (flat > 1) continue;
    const z = Math.sqrt(1 - flat);
    const high = noise(x, y, z);
    const sea = high < -0.25;
    let color = Math.abs(y) + 0.12 * high > 0.62 + 4 * warm ? [232, 243, 250] : sea ? [58, 142, 205] : warm > 0.02 && high > 0.1 ? [222, 180, 104] : [104, 168, 82];
    let lit = 0.25 + 0.85 * Math.max(0, -0.5 * x + 0.45 * y + 0.74 * z);
    // One flank of a range lies in the light and the other in the shade.
    const crest = crests[i];
    if (!sea && Math.abs(crest) < 1) {
      color = Math.abs(crest) < 0.3 && rugged > 1.2 ? [245, 248, 250] : [139, 120, 104];
      lit *= crest > 0 ? 1.15 : 0.6;
    }
    if (Math.abs(cracks[i]) < 1) [color, lit] = [[255, 106, 40], 1];
    picture.data.set([...color.map((c) => c * lit), 255 * Math.min(1, (1 - Math.sqrt(flat)) * SIZE / 2)], i * 4);
  }
  return picture;
}

function make<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, ...children: (Node | string)[]) {
  const element = document.createElement(tag);
  element.className = className;
  element.append(...children);
  return element;
}

/** A spiral of stars in the colour of its suns. */
function spiral({ color }: Galaxy): HTMLCanvasElement {
  const size = 400;
  const canvas = Object.assign(document.createElement("canvas"), { width: size, height: size });
  const ctx = canvas.getContext("2d")!;
  const { random } = Math;
  for (let i = 0; i < 1500; i++) {
    const out = random() ** 0.7;
    const angle = (i % 2) * Math.PI + out * 6 + (random() - 0.5) * (1.6 - out);
    ctx.globalAlpha = (1 - out) * 0.8 + 0.1;
    ctx.fillStyle = random() < 0.75 ? color : "#fff";
    ctx.beginPath();
    ctx.arc(size / 2 * (1 + out * 0.96 * Math.cos(angle)), size / 2 * (1 + out * 0.96 * Math.sin(angle)), 0.6 + 1.6 * random(), 0, 7);
    ctx.fill();
  }
  return canvas;
}

/** Who is on a planet, see `Game::roster`, how much of the life of its sun is over, and whether the player's glacier is there. */
export interface News { roster?: string; age: number; home?: boolean }
/** Finds that out. Nothing for planets that nobody has been to. */
type NewsOf = (planets: World[]) => Promise<(News | undefined)[]>;

/** White when it is new, and ever more orange until it dies. */
export const sunColor = (age: number) => `color-mix(in srgb, #ff7a14 ${Math.round(100 * age)}%, #ffffff)`;

/** How many others there are, in a colour from calm to furious, and on pointing at it each with its size. */
function rivalsOf(world: World): [count: HTMLElement, tell: (roster: string | undefined) => void] {
  const count = make("button", "count");
  count.style.setProperty("--anger", `${100 * world.aggression}%`);
  const roster = make("span", "roster");
  const tell = (known: string | undefined) => {
    const lines = (known ?? first_roster(numbers(world))!).split("\n").filter(Boolean);
    const rows = lines.map((line) => {
      const [name, level] = line.split("\t");
      return make("span", "", name, make("b", "", level));
    });
    roster.replaceChildren(...rows);
    count.replaceChildren(String(rows.length), roster);
    count.ariaLabel = `${rows.length} rivals`;
  };
  // Beside the number, but always wholly on the screen.
  count.onpointerenter = count.onfocus = () => {
    const { right, top } = count.getBoundingClientRect();
    const { offsetWidth, offsetHeight } = roster;
    roster.style.left = `${Math.max(8, Math.min(right + 8, innerWidth - offsetWidth - 8)) - right}px`;
    roster.style.top = `${Math.max(8, Math.min(top, innerHeight - offsetHeight - 8)) - top}px`;
  };
  tell(undefined);
  return [count, tell];
}

/** The planets of a galaxy on their orbits: all of one shape, and each as wide as its short axis tells. */
function orbits(galaxy: Galaxy, here: World | undefined, levelOn: ((world: World) => number) | undefined, choose: (world: World) => void, news: Promise<(News | undefined)[]>, opens: (world: World) => boolean) {
  const planets = WORLDS.filter((world) => world.galaxy === galaxy).sort((a, b) => a.shortAxis - b.shortAxis);
  const [nearest, farthest] = [planets[0].shortAxis, planets[planets.length - 1].shortAxis];
  return planets.flatMap((world, i) => {
    const planet = make("button", "planet", globe(world));
    planet.disabled = world === here || !opens(world);
    const level = planet.disabled ? undefined : levelOn?.(world);
    if (level !== undefined) planet.append(make("b", "", String(level)));
    planet.ariaLabel = `${world.name}: ${world.about}.${level === undefined ? "" : ` You would arrive at size ${level}.`}`;
    planet.onclick = () => choose(world);
    const [count, tell] = rivalsOf(world);
    news.then((all) => {
      const known = all[WORLDS.indexOf(world)];
      tell(known?.roster);
      if (known?.home && world !== here) planet.disabled = false;
    });
    const place = make("div", "place", planet, count);
    // Half the height of the orbit, as a share of the room for it. Its length follows from its shape.
    const high = 0.5 + 0.5 * (world.shortAxis - nearest) / (farthest - nearest || 1);
    // Neighbours stand on different sides, so that none hides another.
    const angle = [0.8, 3.9, 5.6, 2.5][i % 4];
    const [x, y] = [high * galaxy.ellipse * Math.cos(angle), high * Math.sin(angle)];
    // The asteroids of the galaxy, shared out among its orbits. The farther out the slower.
    const rocks = Array.from({ length: Math.round(12 * galaxy.asteroids) }, (_, n) => n).filter((n) => n % planets.length === i);
    const orbit = make("i", "orbit", ...rocks.map((n) => {
      const rock = make("i", "rock");
      const lap = (90 * high ** 1.5) / galaxy.pace;
      rock.style.cssText = `--start: ${(n * 0.618) % 1}; --lap: ${lap}s; --size: ${5 + 9 * ((n * 0.382 + 0.2) % 1)}px; --off: ${10 * ((n * 0.73) % 1) - 5}px`;
      return rock;
    }));
    for (const [element, name, value] of [[orbit, "--high", high], [orbit, "--ellipse", galaxy.ellipse], [place, "--x", x], [place, "--y", y]] as const) {
      element.style.setProperty(name, String(value));
    }
    return [orbit, place];
  });
}

/** Fills the menu with the universe, from which one zooms into a galaxy. `here` is the planet to leave, and
 * `levelOn` how big the glacier would be on another. Only those that it `opens` can be chosen. */
export function showWorlds(menu: HTMLElement, here: World | undefined, levelOn: ((world: World) => number) | undefined, choose: (world: World) => void, newsOf: NewsOf, opens: (world: World) => boolean) {
  let news = newsOf(WORLDS);
  const universe = make("section", "universe", ...galaxies.map((galaxy, i) => {
    const minutes = Math.round(minutesOf(galaxy));
    const ageOf = (all: (News | undefined)[]) => Math.max(...all.map((one, k) => (WORLDS[k].galaxy === galaxy && one?.age) || 0));
    const sun = () => {
      const sun = make("span", "sun");
      news.then((all) => sun.style.setProperty("--age", sunColor(ageOf(all))));
      return sun;
    };
    const own = WORLDS.filter((world) => world.galaxy === galaxy);
    const planets = own.length;
    // Minutes that its sun has shone and will shine in all, how many planets it has, how fast time passes, and how
    // big one has to be.
    const facts = () => {
      const age = make("span", "age", `0 / ${minutes} min`);
      news.then((all) => {
        const old = ageOf(all);
        age.style.setProperty("--age", sunColor(old));
        age.textContent = `${Math.floor(old * minutes)} / ${minutes} min`;
      });
      const entry = galaxy.entry ? [make("span", "entry", String(galaxy.entry))] : [];
      return make("span", "facts", age, make("span", "planets", String(planets)), make("span", "pace", `${galaxy.pace}×`), ...entry);
    };
    const far = make("button", "galaxy", spiral(galaxy), sun(), facts());
    far.ariaLabel = `${galaxy.about}. ${planets} planets. Its sun lasts about ${minutes} minutes. Time passes ${galaxy.pace} times as fast.${galaxy.entry ? ` Glaciers from elsewhere must be of size ${galaxy.entry}.` : ""}`;
    far.classList.toggle("closed", !own.some(opens));
    news.then((all) => own.some((world) => all[WORLDS.indexOf(world)]?.home) && far.classList.remove("closed"));
    far.style.setProperty("--color", galaxy.color);
    // Scattered, but always in the same places: each has its own stretch of the longer side of the screen, so that
    // none overlap, and steps of the golden ratio look random without ever bunching up.
    const scatter = (start: number) => (start + i * 0.618) % 1;
    far.style.setProperty("--along", `${(100 * (i + 0.4 + 0.2 * scatter(0.7))) / galaxies.length}%`);
    far.style.setProperty("--across", `${28 + 44 * scatter(0.2)}%`);
    far.style.setProperty("--size", String(0.7 + 0.45 * scatter(0.4)));
    far.onclick = () => {
      news = newsOf(WORLDS);
      const back = make("button", "round back", "↩︎");
      back.ariaLabel = "Back to all galaxies";
      const near = make("section", "system", sun(), facts(), ...orbits(galaxy, here, levelOn, choose, news, opens), back);
      near.style.setProperty("--color", galaxy.color);
      // Zooms in until the galaxy that was clicked fills the middle, and back out of it.
      const { left, top, width, height } = far.getBoundingClientRect();
      const [x, y] = [left + width / 2, top + height / 2];
      menu.style.setProperty("--at", `${x}px ${y}px`);
      menu.style.setProperty("--to-middle", `${innerWidth / 2 - x}px, ${innerHeight / 2 - y}px`);
      const leave = () => {
        near.inert = true;
        menu.classList.remove("near");
        universe.inert = false;
        far.focus({ preventScroll: true });
        setTimeout(() => near.remove(), 600); // once it has faded
      };
      back.onclick = leave;
      near.onkeydown = ({ key }) => {
        if (key === "Escape") leave();
      };
      menu.append(near);
      near.getBoundingClientRect(); // so that it starts out small
      menu.classList.add("near");
      universe.inert = true;
      back.focus({ preventScroll: true });
    };
    return far;
  }));
  menu.classList.remove("near");
  menu.replaceChildren(universe);
  // Painted one by one ahead of time, so that zooming in does not wait for them.
  for (const world of WORLDS) setTimeout(() => globe(world));
}

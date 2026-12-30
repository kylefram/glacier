// The worlds to choose from, as params.csv lists them, and the menu that shows them without a word.
import { number, section } from "./params";

interface Galaxy { name: string; about: string; color: string; sun: number[] }
export interface World {
  name: string;
  galaxy: Galaxy;
  about: string;
  pace: number;
  rivals: number;
  warmth: number;
  rifts: number;
  meteors: number;
}

const about = (meaning: string) => meaning.split(". ")[0];
const galaxies: Galaxy[] = section("galaxy").map(({ name, value, meaning }) => {
  const [color, ...sun] = value.split(" ");
  return { name, about: about(meaning), color, sun: sun.map(Number) };
});
export const WORLDS: World[] = section("world").map(({ name, value, meaning }) => {
  const [home, ...rest] = value.split(" ");
  const galaxy = galaxies.find((galaxy) => galaxy.name === home);
  if (!galaxy) throw new Error(`params.csv has no galaxy ${home} for ${name}`);
  const [pace, rivals, warmth, rifts, meteors] = rest.map(Number);
  return { name, galaxy, about: about(meaning), pace, rivals, warmth, rifts, meteors };
});

/** In the order of World in lib.rs. */
export const numbers = ({ galaxy, pace, rivals, warmth, rifts, meteors }: World) =>
  new Float32Array([...galaxy.sun, pace, rivals, warmth, rifts, meteors]);

/** What tells planets apart: a sign, what it means, and how much of it there is. */
const TRAITS: [sign: string, name: string, of: (world: World) => number][] = [
  ["⏩", "speed", ({ pace }) => pace],
  ["🔺", "rivals", ({ rivals }) => rivals],
  ["🔥", "heat", ({ warmth }) => warmth + 0.06],
  ["🌋", "volcanoes", ({ rifts }) => rifts],
  ["☄️", "meteors", ({ meteors }) => meteors],
];

/** A small picture of the planet, after its numbers. */
function globe({ name, warmth, rifts, meteors }: World): HTMLCanvasElement {
  const size = 128;
  const canvas = Object.assign(document.createElement("canvas"), { width: size, height: size });
  const ctx = canvas.getContext("2d")!;
  const picture = ctx.createImageData(size, size);
  const seed = [...name].reduce((sum, letter) => sum * 31 + letter.charCodeAt(0), 7) % 1000;
  const noise = (x: number, y: number, z: number) =>
    [2, 4.3, 9.1].reduce((sum, k, i) => sum + Math.sin(x * k + seed + i) * Math.cos(y * k * 1.1 - seed * i) * Math.sin(z * k + seed * 2) / (i + 1), 0);
  for (let i = 0; i < size * size; i++) {
    const [x, y] = [((i % size) + 0.5) / size * 2 - 1, 1 - (Math.floor(i / size) + 0.5) / size * 2];
    const flat = x * x + y * y;
    if (flat > 1) continue;
    const z = Math.sqrt(1 - flat);
    const high = noise(x, y, z);
    const ice = Math.abs(y) + 0.12 * high > 0.62 + 4 * warmth;
    const lava = Math.abs(noise(z, x, y)) < 0.028 * rifts && high < 0.3;
    const pit = noise(x * 3, z * 3, y * 3) > 1.25 - 0.09 * meteors;
    const color = lava ? [255, 106, 40] : ice ? [232, 243, 250] : pit ? [96, 84, 80] : high < -0.25 ? [58, 142, 205] : warmth > 0.02 && high > 0.1 ? [222, 180, 104] : [104, 168, 82];
    const lit = lava ? 1 : 0.25 + 0.85 * Math.max(0, -0.5 * x + 0.45 * y + 0.74 * z);
    picture.data.set([...color.map((c) => c * lit), 255 * Math.min(1, (1 - Math.sqrt(flat)) * size / 2)], i * 4);
  }
  ctx.putImageData(picture, 0, 0);
  return canvas;
}

function make<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, ...children: (Node | string)[]) {
  const element = document.createElement(tag);
  element.className = className;
  element.append(...children);
  return element;
}

/** Fills the menu. `here` is the planet to leave, and `widthOn` how wide the glacier would be on another. */
export function showWorlds(menu: HTMLElement, here: World | undefined, widthOn: ((world: World) => number) | undefined, choose: (world: World) => void) {
  menu.replaceChildren(...galaxies.map((galaxy) => {
    const planets = WORLDS.filter((world) => world.galaxy === galaxy).map((world) => {
      const traits = TRAITS.map(([sign, , of]) => {
        const bar = make("i", "");
        bar.style.setProperty("--much", `${100 * of(world) / Math.max(...WORLDS.map(of))}%`);
        return make("span", "trait", sign, bar);
      });
      const planet = make("button", "planet", globe(world), ...traits);
      planet.disabled = world === here;
      const width = world === here ? undefined : widthOn?.(world);
      if (width) planet.append(make("b", "", String(width)));
      planet.ariaLabel = `${world.name}: ${world.about}.${width ? ` You would arrive ${width} wide.` : ""}`;
      planet.onclick = () => choose(world);
      return planet;
    });
    // The longer a sun lives the larger its ring, with the planet minutes it has as real ones at normal speed.
    const minutes = Math.round((number("climate", "LIFE") * galaxy.sun[0]) / number("game", "PACE"));
    const sun = make("div", "sun", String(minutes));
    sun.role = "img";
    sun.ariaLabel = `${galaxy.about}. It lasts about ${minutes} minutes at normal speed.`;
    const all = make("section", "galaxy", sun, ...planets);
    all.style.setProperty("--color", galaxy.color);
    return all;
  }));
}

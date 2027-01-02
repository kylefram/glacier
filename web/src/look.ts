// Names and colours, from params.csv.
import { Color, ColorManagement, Vector3 } from "three";
import type { Game } from "../pkg/sim.js";
import { number, section, text } from "./params";

// Flat colours go to the screen exactly as written. Must run before any Color is made.
ColorManagement.enabled = false;

export function readClimate(game: Game) {
  const [heat, swelling, wait, next] = game.climate();
  return { heat, swelling, wait, next };
}
export type Climate = ReturnType<typeof readClimate>;

const ROCKS = text("models", "METEORITES").split(" ");
/** What each kind gives: width, speed and sight, as Gift in planet.rs has them. */
export const GIFTS = ["⬢", "↯", "⤢"];
/** The rocks that meteors left, from the flat list of Game.meteorites(). */
export function readMeteorites(game: Game) {
  const list = game.meteorites();
  return Array.from({ length: list.length / 5 }, (_, i) => {
    const gift = list[i * 5 + 4];
    return { pos: new Vector3().fromArray(list, i * 5), radius: list[i * 5 + 3], color: ROCKS[[1, 0, 2][gift]], sign: GIFTS[gift] };
  });
}

/** The other glaciers that are alive. `threat` is 1 for one that is larger than the player, -1 for prey. */
export function readRivals(game: Game) {
  const list = game.rivals();
  return Array.from({ length: list.length / 9 }, (_, i) => {
    const [index, x, y, z, a, b, c, level, threat] = list.subarray(i * 9);
    return { index, pos: new Vector3(x, y, z), heading: new Vector3(a, b, c), level, threat };
  });
}
export type Rival = ReturnType<typeof readRivals>[number];
/** The colour of the sign over a rival. */
export const signOf = ({ threat }: Rival) => text("view", threat > 0 ? "STRONGER" : "WEAKER");

export const LEVELS = number("planet", "LEVELS");
export const LEVEL_HEIGHT = number("planet", "LEVEL_HEIGHT");

/** What can cover a hexagon, in the order of Cover in planet.rs. */
export const COVERS = section("covers").map(({ name, value }) => ({ name, colors: value.split(" ") }));
export function cover(name: string): number {
  const kind = COVERS.findIndex((c) => c.name === name);
  if (kind < 0) throw new Error(`params.csv has no cover ${name}`);
  return kind;
}

/** The colours of each cover on the lowest and the highest ground. */
export const LOW = COVERS.map(({ colors }) => new Color(colors[0]));
export const HIGH = COVERS.map(({ colors }) => new Color(colors[1]));
export const PATH = new Color(text("view", "PATH"));
/** Added to the level of life that lies under snow, as in wasm.rs, and how white that makes it. */
export const FROSTED = 128;
export const FROST = 0.5;
/** Lit shaders work in linear light. */
export const linear = (color: Color) => color.clone().convertSRGBToLinear();

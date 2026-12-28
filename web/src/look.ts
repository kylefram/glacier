// Names and colours. Prize order matches Prize::ALL in the Rust crate.
import { Color, ColorManagement, MathUtils, Vector3 } from "three";
import type { Game } from "../pkg/sim.js";
import { number, section, text } from "./params";

// Flat colours go to the screen exactly as written. Must run before any Color is made.
ColorManagement.enabled = false;

export function readClimate(game: Game) {
  const [heat, sunExpansion] = game.climate();
  return { heat, sunExpansion };
}
export type Climate = ReturnType<typeof readClimate>;

export const PRIZES = section("prizes").map(({ name, value }) => ({ name, color: value }));
/** Prizes from here on are patches of life rather than rocks. */
export const FIRST_PATCH = 2;


/** Unpacks the flat list from Game.prizes(). */
export function readPrizes(game: Game, around: Vector3, radius: number) {
  const list = game.prizes(around.x, around.y, around.z, radius);
  return Array.from({ length: list.length / 6 }, (_, i) => {
    const [kind, size, signal] = list.subarray(i * 6);
    return { kind, size, signal, pos: new Vector3().fromArray(list, i * 6 + 3) };
  });
}

/** The rivals still there, from the flat list of Game.rivals(). */
export function readRivals(game: Game) {
  const list = game.rivals();
  return Array.from({ length: list.length / 11 }, (_, i) => {
    const [id, , , , , , , size, length, widths, mass] = list.subarray(i * 11);
    const vector = (at: number) => new Vector3().fromArray(list, i * 11 + at);
    return { id, pos: vector(1), heading: vector(4), size, length, widths, mass };
  });
}
export type Rival = ReturnType<typeof readRivals>[number];

export const LEVELS = number("planet", "LEVELS");
export const LEVEL_HEIGHT = number("planet", "LEVEL_HEIGHT");
/** Radius of a rock in hexagon widths. */
export const BOULDER = number("view", "BOULDER");

/** The ways the game can look. Each takes its own pair of colours from the covers in params.csv. */
export type Skin = "wild" | "detailed" | "flash";
/** What can cover a hexagon, in the order of Cover in planet.rs and then the works of life. */
export const COVERS = section("covers").map(({ name, value }) => ({ name, colors: value.split(" ") }));
export function cover(name: string): number {
  const kind = COVERS.findIndex((c) => c.name === name);
  if (kind < 0) throw new Error(`params.csv has no cover ${name}`);
  return kind;
}

const shades = (column: number) => COVERS.map(({ colors }) => new Color(colors[column]));
const linear = (column: number) => shades(column).map((c) => c.convertSRGBToLinear());
export const FLASH = { low: shades(0), high: shades(1) };
/** In the linear light that the lit skins' shaders work in. */
export const DETAILED = { low: linear(2), high: linear(3) };
export const WILD = { low: linear(4), high: linear(5) };
export const PATH = new Color(text("view", "PATH"));
const { smoothstep } = MathUtils;

export function skyColor({ heat, sunExpansion }: Climate): Color {
  return new Color("#a9d4ee").lerp(new Color("#8fd0f5"), smoothstep(heat, 0.15, 0.35))
    .lerp(new Color("#f2c987"), smoothstep(heat, 0.5, 0.75) * 0.7)
    .lerp(new Color("#ff7a3d"), sunExpansion);
}

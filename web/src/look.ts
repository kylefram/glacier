// Names and colours. Pickup order matches PickupKind::ALL in the Rust crate.
import { Color, ColorManagement, MathUtils, Vector3 } from "three";
import type { Game } from "../pkg/sim.js";

// Flat colours go to the screen exactly as written. Must run before any Color is made.
ColorManagement.enabled = false;

export function readClimate(game: Game) {
  const [heat, water, life, volcanism, sunExpansion] = game.climate();
  return { heat, water, life, volcanism, sunExpansion };
}
export type Climate = ReturnType<typeof readClimate>;

export const PICKUPS = [
  { name: "Spore", color: "#8df05a", icon: "🍄" },
  { name: "Meteor", color: "#ff9d5c", icon: "☄️" },
  { name: "Starlight", color: "#ffe45c", icon: "⭐" },
  { name: "Moonlight", color: "#a9b8ff", icon: "🌙" },
  { name: "Magnetic rock", color: "#e05cf0", icon: "🧲" },
];

/** Unpacks the flat list from Game.pickups(). */
export function readPickups(game: Game) {
  const list = game.pickups();
  return Array.from({ length: list.length / 6 }, (_, i) => {
    const [kind, size, signal] = list.subarray(i * 6);
    return { kind, size, signal, pos: new Vector3().fromArray(list, i * 6 + 3) };
  });
}

const shades = (...hex: string[]) => hex.map((h) => new Color(h).convertSRGBToLinear());
const [BASALT, SEA_BLUE, DEEP_BLUE, RIVER_BLUE, GLOW, SNOW_WHITE, EMBERS, ICE] =
  shades("#2e2629", "#1c6c9c", "#0c2f5c", "#58b8e0", "#ff4a10", "#f4f8fb", "#c2451f", "#cfeefb");
/** The fancy skin's colours, in the linear light its shaders work in. */
export const PALETTE = {
  rock: shades("#4c4a50", "#857d78", "#c9bfb2"),
  sand: shades("#8f5a30", "#cf9450", "#f0d195"),
  green: shades("#2c5c2e", "#4d8038", "#98a35c"),
  basalt: BASALT, sea: SEA_BLUE, deepSea: DEEP_BLUE, river: RIVER_BLUE,
  lava: GLOW, snow: SNOW_WHITE, ember: EMBERS, ice: ICE,
};

const colors = (...hex: string[]) => hex.map((h) => new Color(h));
// Low, middle and high ground.
const ROCK = colors("#7d7476", "#968b88", "#b3a79f");
const SAND = colors("#d59a55", "#e8b768", "#f5d08a");
const GRASS = colors("#5da845", "#76c04f", "#94cf62");
const ASH = colors("#3f3539", "#54474a", "#6b5a5a");
const [SEA, DEEP_SEA, SEA_ICE, RIVER, GROOVE, SNOW, LAVA, EMBER] =
  colors("#3fa7e0", "#2b82c4", "#bfe6f5", "#5cc4f2", "#a5dcf2", "#ffffff", "#ff6a2b", "#d8431f");
/** Unlike any ground, so that it shows in every climate. */
export const PATH = new Color("#f0409a");
const { lerp, smoothstep } = MathUtils;

/** Height of the sea's surface. */
export const seaLevel = (climate: Climate) => lerp(-0.06, -0.004, climate.water);

/**
 * One flat colour for a hexagon. `luck`, from 0 to 1 and fixed for each, makes hexagons change
 * one by one as the climate shifts rather than all together. `carved` is how far it is worn down.
 */
export function tileColor(climate: Climate, height: number, carved: number, luck: number, frozen: boolean, magma: boolean): Color {
  const { heat, water, life, volcanism, sunExpansion } = climate;
  const sea = seaLevel(climate);
  const deep = height < sea - 0.02;
  const cold = heat + luck * 0.04;
  if (sunExpansion > 0.1 + luck * 0.8) return EMBER;
  if (magma) return LAVA;
  if (carved > 0.001) return frozen ? GROOVE : RIVER;
  if (height < sea) return cold < (deep ? 0.14 : 0.24) ? SEA_ICE : deep ? DEEP_SEA : SEA;
  if (water > 0.5 && volcanism < 0.3 && height > lerp(0.005, 0.06, smoothstep(cold, 0.2, 0.42))) return SNOW;
  const band = height < 0 ? 0 : height < 0.025 ? 1 : 2;
  if (volcanism > 0.2 + luck * 0.6) return ASH[band];
  if (life > 0.1 + luck * 0.4) return GRASS[band];
  return (heat > 0.42 + luck * 0.1 && water < 0.6 ? SAND : ROCK)[band];
}

export function skyColor({ heat, water, volcanism, sunExpansion }: Climate): Color {
  return new Color("#4a4458").lerp(new Color("#8fd0f5"), water)
    .lerp(new Color("#f2c987"), smoothstep(heat, 0.4, 0.6) * (1 - water))
    .lerp(new Color("#8a4a48"), volcanism * 0.8)
    .lerp(new Color("#ff7a3d"), sunExpansion);
}

/** [tick it was given at, what, its numbers] */
export type Command = [number, "steer" | "select" | "clear", ...number[]];

export interface Save {
  ticks: number;
  /** When the last tick happened, in milliseconds since 1970. */
  seenAt: number;
  commands: Command[];
  celebrated: boolean;
}

// Raise the number whenever a change to the rules would replay old commands differently.
const LAST = "glacier3:last";
const key = (seed: number) => `glacier3:${seed}`;

export function load(seed: number): Save | undefined {
  try {
    const save = JSON.parse(localStorage.getItem(key(seed)) ?? "null");
    return save && Number.isFinite(save.ticks) && Number.isFinite(save.seenAt) && Array.isArray(save.commands)
      ? save
      : undefined;
  } catch {
    return undefined; // storage blocked or damaged: begin afresh
  }
}

/** The seed of the planet played most recently. */
load.last = (): number | undefined => {
  try {
    const seed = localStorage.getItem(LAST);
    return seed === null ? undefined : Number(seed);
  } catch {
    return undefined;
  }
};

let warned = false;
export function store(seed: number, save: Save) {
  try {
    localStorage.setItem(key(seed), JSON.stringify(save));
    localStorage.setItem(LAST, String(seed));
  } catch (error) {
    if (!warned) console.error("Progress cannot be saved in this browser", error);
    warned = true;
  }
}

export function remove(seed: number) {
  try {
    localStorage.removeItem(key(seed));
    localStorage.removeItem(LAST);
  } catch {
    // Nothing was saved in the first place.
  }
}

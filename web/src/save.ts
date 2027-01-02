/**
 * [tick it was given at, order]. An order is the hexagon picked, or -1, -2 or -3 for a turn left, straight on or right.
 * -4 leaves the planet, and anything lower sets out anew: -5 with no hexagons on each wing, -6 with 1, and so on.
 */
export type Command = [number, number];

export interface Save {
  ticks: number;
  /** When the last tick happened, in milliseconds since 1970. */
  seenAt: number;
  commands: Command[];
  /** How big the first glacier was. */
  level?: number;
  /** Planet minutes that its sun had shone before the planet formed. */
  spent?: number;
}

// Raise the number whenever a change to the rules would replay old commands differently.
const LAST = "glacier2-25:last";
const key = (world: string, seed: number) => `glacier2-25:${world}:${seed}`;

export function load(world: string, seed: number): Save | undefined {
  try {
    const save = JSON.parse(localStorage.getItem(key(world, seed)) ?? "null");
    return save && Number.isFinite(save.ticks) && Number.isFinite(save.seenAt) && Array.isArray(save.commands)
      ? save
      : undefined;
  } catch {
    return undefined; // storage blocked or damaged: begin afresh
  }
}

/** The seed of the planet of a world that has been visited, and that goes on by itself. */
export function visited(world: string): number | undefined {
  try {
    const seed = localStorage.getItem(`glacier2-25:${world}`);
    return seed ? Number(seed) : undefined;
  } catch {
    return undefined;
  }
}

/** When the sun of a galaxy was born, in milliseconds since 1970. */
export function born(galaxy: string): number | undefined {
  try {
    return Number(localStorage.getItem(`glacier2-25:sun:${galaxy}`)) || undefined;
  } catch {
    return undefined;
  }
}
export function bear(galaxy: string) {
  try {
    localStorage.setItem(`glacier2-25:sun:${galaxy}`, String(Date.now()));
  } catch {
    // Then each planet has a sun of its own.
  }
}

/** The world and the seed of the planet played most recently. */
load.last = (): [string, number] | undefined => {
  try {
    const [world, seed] = (localStorage.getItem(LAST) ?? "").split(":");
    return seed ? [world, Number(seed)] : undefined;
  } catch {
    return undefined;
  }
};

/** The whole game at one moment, so that only what came after needs playing again. */
export interface Snapshot {
  seed: number;
  ticks: number;
  /** How many of the save's commands it already includes. */
  given: number;
  game: Uint8Array;
  /** Who else was there. */
  roster: string;
  /** When its sun burns it, in milliseconds since 1970. */
  dies: number;
}

/** Snapshots are too large for localStorage. Only the latest of each world is kept. */
function shelf<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T>): Promise<T | undefined> {
  return new Promise((resolve) => {
    const failed = (error: unknown) => {
      // Without one the planet is rebuilt from its commands, which only takes longer.
      console.warn("Snapshots do not work in this browser", error);
      resolve(undefined);
    };
    try {
      const open = indexedDB.open("glacier", 2);
      open.onupgradeneeded = () => {
        // Those of the first version were for one world only, and of older rules.
        if (open.result.objectStoreNames.contains("snapshots")) open.result.deleteObjectStore("snapshots");
        open.result.createObjectStore("snapshots");
      };
      open.onerror = () => failed(open.error);
      open.onsuccess = () => {
        const work = open.result.transaction("snapshots", mode);
        const request = use(work.objectStore("snapshots"));
        work.oncomplete = () => (open.result.close(), resolve(request.result));
        work.onabort = () => (open.result.close(), failed(work.error));
      };
    } catch (error) {
      failed(error);
    }
  });
}
export const keep = (world: string, snapshot: Snapshot) => shelf("readwrite", (store) => store.put(snapshot, world));
export const kept = (world: string) => shelf<Snapshot | undefined>("readonly", (store) => store.get(world));

let warned = false;
export function store(world: string, seed: number, save: Save) {
  try {
    localStorage.setItem(key(world, seed), JSON.stringify(save));
    localStorage.setItem(`glacier2-25:${world}`, String(seed));
    localStorage.setItem(LAST, `${world}:${seed}`);
  } catch (error) {
    if (!warned) console.error("Progress cannot be saved in this browser", error);
    warned = true;
  }
}

export function remove(world: string, seed: number) {
  try {
    localStorage.removeItem(key(world, seed));
    localStorage.removeItem(`glacier2-25:${world}`);
    localStorage.removeItem(LAST);
  } catch {
    // Nothing was saved in the first place.
  }
}

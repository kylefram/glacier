/** [tick it was given at, what, its numbers] */
export type Command = [number, "steer" | "select" | "clear", ...number[]];

export interface Save {
  ticks: number;
  /** When the last tick happened, in milliseconds since 1970. */
  seenAt: number;
  commands: Command[];
}

// Raise the number whenever a change to the rules would replay old commands differently.
const LAST = "glacier10:last";
const key = (seed: number) => `glacier10:${seed}`;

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

/** The whole game at one moment, so that only what came after needs playing again. */
export interface Snapshot {
  seed: number;
  ticks: number;
  /** How many of the save's commands it already includes. */
  given: number;
  game: Uint8Array;
}

/** Snapshots are too large for localStorage. Only the latest is kept, whichever planet it is of. */
function shelf<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T>): Promise<T | undefined> {
  return new Promise((resolve) => {
    const failed = (error: unknown) => {
      // Without one the planet is rebuilt from its commands, which only takes longer.
      console.warn("Snapshots do not work in this browser", error);
      resolve(undefined);
    };
    try {
      const open = indexedDB.open("glacier", 1);
      open.onupgradeneeded = () => open.result.createObjectStore("snapshots");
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
export const keep = (snapshot: Snapshot) => shelf("readwrite", (store) => store.put(snapshot, "latest"));
export const kept = () => shelf<Snapshot | undefined>("readonly", (store) => store.get("latest"));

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

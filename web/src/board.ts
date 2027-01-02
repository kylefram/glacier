import { Vector3 } from "three";
import { type Game, tile_centres } from "../pkg/sim.js";

/** Hexagons in each row of the texture that `data` fills. */
export const ROW = 1024;
/** Rows brought up to date each frame, so a whole planet takes about 25 frames. */
const ROWS_AT_ONCE = 20;

/** Every hexagon and how it looks now, shared by the 3D view and the map. */
export class Board {
  readonly count: number;
  readonly peaks: number[];
  /** Four numbers for each hexagon: cover, altitude level, highlight from 0 to 1, and height. */
  readonly data: Float32Array;
  /** Which parts of `data` have changed since they were last drawn, as [start, count]. */
  changes: [number, number][] = [];
  /** Goes up whenever `data` changes. */
  version = 0;
  /** Hexagons to cross, the next one first. */
  path: number[] = [];
  /** The hexagon under the pointer. */
  private pointed: number | undefined;
  private lit: number[] = [];
  private centres = tile_centres();
  private every: Uint32Array;
  private row = 0;
  private stale = true;

  constructor(private game: Game) {
    this.count = this.centres.length / 3;
    this.every = Uint32Array.from({ length: this.count }, (_, i) => i);
    this.data = new Float32Array(Math.ceil(this.count / ROW) * ROW * 4);
    this.peaks = [...game.peaks()];
  }

  centre(tile: number): Vector3 {
    return new Vector3().fromArray(this.centres, tile * 3);
  }

  /** Reads the path from the game after anything changes it. */
  readPath() {
    this.path = [...this.game.path()];
    this.highlight();
  }

  /** The hexagon at `dir`. */
  at(dir: Vector3): number {
    return this.game.tiles_at(new Float32Array(dir.toArray()))[0];
  }

  hover(tile: number | undefined) {
    if (tile === this.pointed) return;
    this.pointed = tile;
    this.highlight();
  }

  private highlight() {
    const light = (tile: number, strength: number) => {
      this.data[tile * 4 + 2] = strength;
      this.changes.push([tile * 4, 4]);
    };
    for (const tile of this.lit) light(tile, 0);
    this.lit = [...this.path];
    if (this.pointed !== undefined) {
      light(this.pointed, 0.7);
      this.lit.push(this.pointed);
    }
    for (const tile of this.path) light(tile, 1);
    this.version++;
  }

  private read(tiles: Uint32Array) {
    const covers = this.game.covers(tiles);
    const heights = this.game.surfaces(tiles);
    tiles.forEach((tile, i) => {
      this.data[tile * 4] = covers[i * 2];
      this.data[tile * 4 + 1] = covers[i * 2 + 1];
      this.data[tile * 4 + 3] = heights[i];
    });
    this.version++;
  }

  readAll() {
    this.read(this.every);
    this.changes = [[0, this.data.length]];
  }

  /** After the game has moved on: reads the hexagons around the glacier now, and the rest soon. */
  tick() {
    const near = this.game.changed();
    this.read(near);
    for (const tile of near) this.changes.push([tile * 4, 4]);
    this.stale = true;
  }

  /** Reads the next few rows if the game has moved on. The climate drifts slowly, so that will do. */
  readSome() {
    if (this.row === 0) {
      if (!this.stale) return;
      this.stale = false;
    }
    const from = this.row * ROW;
    const tiles = this.every.subarray(from, from + ROWS_AT_ONCE * ROW);
    this.read(tiles);
    for (let at = 0; at < tiles.length; at += ROW) {
      this.changes.push([(from + at) * 4, Math.min(ROW, tiles.length - at) * 4]);
    }
    this.row = from + tiles.length < this.count ? this.row + ROWS_AT_ONCE : 0;
  }
}

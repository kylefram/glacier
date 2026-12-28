import { Vector3 } from "three";
import type { Game } from "../pkg/sim.js";
import { readClimate, readPickups, tileColor } from "./look";

/** Added to a hexagon's highlight, 0 to 127, to say it runs with magma. */
export const MAGMA = 128;

/** Every hexagon and how it looks now, shared by the 3D view and the map. */
export class Board {
  readonly centres: Vector3[];
  /** The centre and six corners of every hexagon, as in Game.tile_shapes(). */
  readonly shapes: Float32Array;
  readonly peaks: Set<number>;
  /** Side of the square texture that `data` fills. */
  readonly side: number;
  /** Four bytes for each hexagon: flat colour, then highlight plus MAGMA. */
  readonly data: Uint8Array;
  /** Goes up whenever `data` changes. */
  version = 0;
  /** Hexagons to cross, the next one first. */
  path: number[] = [];
  /** What a click on the hexagon under the pointer would add. */
  preview: number[] = [];
  pickups: ReturnType<typeof readPickups> = [];
  /** Straight lines that could be added to the path. */
  private rays: number[][] = [];
  private original: Float32Array;
  private magma: Uint8Array;
  /** A fixed random number for each hexagon, so they change one by one. */
  private luck: Float32Array;

  /** Must be made before the glacier has moved, to tell which ground it wears down. */
  constructor(private game: Game) {
    this.shapes = game.tile_shapes();
    this.original = game.tile_heights();
    this.magma = game.magma();
    this.peaks = new Set(game.peaks());
    this.centres = Array.from(this.original, (_, i) => new Vector3().fromArray(this.shapes, i * 21));
    this.luck = Float32Array.from(this.original, (_, i) => Math.abs(Math.sin(i * 12.9898) * 43758.5453) % 1);
    this.side = Math.ceil(Math.sqrt(this.centres.length));
    this.data = new Uint8Array(this.side ** 2 * 4);
  }

  /** Reads the path from the game after anything changes it. */
  readPath() {
    this.path = [...this.game.path()];
    const list = this.game.rays();
    this.rays = [];
    for (let i = 0; i < list.length; i += list[i] + 1) this.rays.push([...list.subarray(i + 1, i + 1 + list[i])]);
    this.preview = [];
    this.highlight();
  }

  readPickups() {
    this.pickups = readPickups(this.game);
  }

  /** Whether clicking this hexagon would change the path. */
  canPick(tile: number): boolean {
    return this.path.includes(tile) || this.canAdd(tile);
  }

  /** Whether a straight line from the end of the path leads to this hexagon. */
  canAdd(tile: number): boolean {
    return this.rays.some((ray) => ray.includes(tile));
  }

  /** The hexagon meant by pointing at `dir`: the one there, or the closest pickable within `reach`. */
  aim(dir: Vector3, reach: number): number {
    const exact = this.game.tiles_at(new Float32Array(dir.toArray()))[0];
    if (this.canPick(exact)) return exact;
    let [best, closest] = [exact, Math.cos(reach)];
    for (const tile of [this.path, ...this.rays].flat()) {
      const near = this.centres[tile].dot(dir);
      if (near > closest) [best, closest] = [tile, near];
    }
    return best;
  }

  hover(tile: number | undefined) {
    // Rays can cross; the game takes the shortest, so show that one.
    const lines = tile === undefined || this.path.includes(tile) ? [] : this.rays
      .filter((ray) => ray.includes(tile))
      .map((ray) => ray.slice(0, ray.indexOf(tile) + 1))
      .sort((a, b) => a.length - b.length);
    const preview = lines[0] ?? [];
    if (preview.at(-1) === this.preview.at(-1)) return;
    this.preview = preview;
    this.highlight();
  }

  private highlight() {
    for (let i = 0; i < this.centres.length; i++) this.data[i * 4 + 3] = this.magma[i] * MAGMA;
    const mark = (tile: number, strength: number) => {
      this.data[tile * 4 + 3] = this.magma[tile] * MAGMA + Math.round(strength * 127);
    };
    for (const ray of this.rays) ray.forEach((tile, i) => mark(tile, i ? 0.25 : 0.45));
    for (const tile of this.preview) mark(tile, 0.7);
    for (const tile of this.path) mark(tile, 1);
    this.version++;
  }

  /** Recolours the ground for the current climate. */
  paint() {
    const climate = readClimate(this.game);
    const frozen = this.game.is_glacier;
    this.magma = this.game.magma();
    this.game.tile_heights().forEach((height, i) => {
      const { r, g, b } = tileColor(climate, height, this.original[i] - height, this.luck[i], frozen, this.magma[i] === 1);
      this.data[i * 4] = r * 255;
      this.data[i * 4 + 1] = g * 255;
      this.data[i * 4 + 2] = b * 255;
    });
    this.highlight();
  }
}

import * as THREE from "three";
import type { Game } from "../pkg/sim.js";
import type { Board } from "./board";
import { flashLandMaterial, flashMaterial, landMaterial, landUniforms, RELIEF } from "./materials";

/** Points in each hexagon: its centre, halfway to each corner, the corners, the middles of its edges. */
const POINTS = 19;

/** The planet's surface, one fan of triangles for each hexagon. */
export class Ground {
  readonly mesh: THREE.Mesh;
  private geometry = new THREE.BufferGeometry();
  private dirs: Float32Array;
  private original: Float32Array | undefined;
  private texture: THREE.DataTexture;
  private painted = -1;

  constructor(private game: Game, private board: Board, fancy: boolean) {
    const count = board.centres.length;
    this.dirs = new Float32Array(count * POINTS * 3);
    const tiles = new Float32Array(count * POINTS);
    const rims = new Float32Array(count * POINTS);
    const index = new Uint32Array(count * 24 * 3);
    const point = new THREE.Vector3();
    let used = 0;
    for (let tile = 0; tile < count; tile++) {
      const first = tile * POINTS;
      const [centre, ...corners] = Array.from({ length: 7 }, (_, k) =>
        new THREE.Vector3().fromArray(board.shapes, (tile * 7 + k) * 3));
      const put = (at: number, a: THREE.Vector3, b: THREE.Vector3, rim: number) => {
        point.addVectors(a, b).normalize().toArray(this.dirs, (first + at) * 3);
        tiles[first + at] = tile;
        rims[first + at] = rim;
      };
      put(0, centre, centre, 0);
      for (let k = 0; k < 6; k++) {
        const next = (k + 1) % 6;
        put(1 + k, centre, corners[k], 0.5);
        put(7 + k, corners[k], corners[k], 1);
        put(13 + k, corners[k], corners[next], 1);
        const fan = [0, 1 + k, 1 + next, 1 + k, 7 + k, 13 + k, 1 + k, 13 + k, 1 + next, 1 + next, 13 + k, 7 + next];
        for (const at of fan) index[used++] = first + at;
      }
    }
    this.geometry.setAttribute("position", new THREE.BufferAttribute(this.dirs.slice(), 3));
    this.geometry.setAttribute("tile", new THREE.BufferAttribute(tiles, 1));
    this.geometry.setAttribute("rim", new THREE.BufferAttribute(rims, 1));
    this.geometry.setIndex(new THREE.BufferAttribute(index, 1));
    if (fancy) {
      this.original = game.sample_heights(this.dirs);
      this.geometry.setAttribute("normal", new THREE.BufferAttribute(new Float32Array(this.dirs.length), 3));
      this.geometry.setAttribute("carved", new THREE.BufferAttribute(new Float32Array(count * POINTS), 1));
    }
    this.texture = new THREE.DataTexture(board.data, board.side, board.side);
    landUniforms.tiles.value = this.texture;
    this.mesh = new THREE.Mesh(this.geometry, fancy ? landMaterial() : flashLandMaterial());
  }

  /** Reads the ground's shape again, everywhere or just in some hexagons. The flash skin is flat. */
  reshape(tiles?: number[]) {
    if (!this.original) return;
    const { position, normal, carved } = this.geometry.attributes as Record<string, THREE.BufferAttribute>;
    const spans = tiles?.map((tile) => tile * POINTS) ?? [0];
    const span = tiles ? POINTS : this.original.length;
    for (const first of spans) {
      const dirs = this.dirs.subarray(first * 3, (first + span) * 3);
      const heights = this.game.sample_heights(dirs);
      normal.array.set(this.game.sample_normals(dirs, RELIEF), first * 3);
      for (let i = 0; i < span; i++) {
        for (let k = 0; k < 3; k++) position.array[(first + i) * 3 + k] = dirs[i * 3 + k] * (1 + heights[i]);
        carved.array[first + i] = this.original[first + i] - heights[i];
      }
      for (const attribute of [position, normal, carved]) {
        if (tiles) attribute.addUpdateRange(first * attribute.itemSize, span * attribute.itemSize);
        attribute.needsUpdate = true;
      }
    }
  }

  /** Sends new colours and highlights to the graphics card. */
  paint() {
    if (this.painted === this.board.version) return;
    this.painted = this.board.version;
    this.texture.needsUpdate = true;
  }

  dispose() {
    this.texture.dispose();
  }
}

/** Two-tone cones for the flash skin, on the hexagons nothing can enter. */
export function flashPeaks(board: Board, tileWidth: number): THREE.Mesh {
  const position: number[] = [];
  const colors: number[] = [];
  for (const tile of board.peaks) {
    const centre = board.centres[tile];
    const corner = (k: number) => new THREE.Vector3().fromArray(board.shapes, (tile * 7 + 1 + k) * 3).lerp(centre, 0.1);
    const at = (k: number, up: number) => corner(k).lerp(centre, up).setLength(1 + 1.8 * tileWidth * up).toArray();
    for (let k = 0; k < 5; k++) {
      const [a, b] = [k, (k + 1) % 5];
      position.push(...at(a, 0), ...at(b, 0), ...at(b, 0.65), ...at(a, 0), ...at(b, 0.65), ...at(a, 0.65));
      position.push(...at(a, 0.65), ...at(b, 0.65), ...at(a, 1));
      const shade = k % 2 ? 0.85 : k === 4 ? 0.92 : 1;
      for (let v = 0; v < 9; v++) {
        const { r, g, b } = new THREE.Color(v < 6 ? "#8d8494" : "#ffffff").multiplyScalar(shade);
        colors.push(r, g, b);
      }
    }
  }
  const geometry = new THREE.BufferGeometry()
    .setAttribute("position", new THREE.Float32BufferAttribute(position, 3))
    .setAttribute("color", new THREE.Float32BufferAttribute(colors, 3));
  return new THREE.Mesh(geometry, flashMaterial());
}

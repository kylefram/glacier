import * as THREE from "three";
import { grid_pentagons, grid_steps, grid_tiles, grid_weights } from "../pkg/sim.js";
import { type Board, ROW } from "./board";
import { bendUniforms } from "./bend";
import { CUBE, landMaterial, landUniforms, PATCH, REACH, RELIEF } from "./materials";

/** The smallest patch, in hexagons, and room for more patches than are ever needed at once. */
const SMALLEST = 5;
const MOST_PATCHES = 4096;

/** Three.js wants whole rows, so the last one is padded. */
function dataTexture(data: Float32Array, perPixel: number, format: THREE.PixelFormat, row = ROW) {
  const height = Math.ceil(data.length / perPixel / row);
  const padded = new Float32Array(row * height * perPixel);
  padded.set(data);
  const texture = new THREE.DataTexture(padded, row, height, format, THREE.FloatType);
  texture.needsUpdate = true;
  return texture;
}

/**
 * The planet's surface: a cube blown up to a ball, each side cut into square patches that are smaller the closer they
 * are to the view. Every corner of a triangle belongs to one place on the planet. If they moved along with the view, far
 * mountains would be drawn from other points each frame, and shake. Shaders find the hexagon under each point
 * themselves, so the number of hexagons costs nothing to draw.
 */
export class Ground {
  readonly mesh: THREE.Mesh;
  private geometry = new THREE.InstancedBufferGeometry();
  /** Each patch as [side of the cube, x and y of its corner there from -1 to 1, its length]. */
  private patches = new THREE.InstancedBufferAttribute(new Float32Array(MOST_PATCHES * 4), 4);
  private tiles: THREE.DataTexture;
  private fixed: THREE.DataTexture[];
  private painted = -1;

  constructor(private board: Board) {
    const points: number[] = [];
    const index: number[] = [];
    const row = PATCH + 1;
    for (let y = 0; y <= PATCH; y++) {
      for (let x = 0; x <= PATCH; x++) {
        points.push(x, y, 0);
        if (x === PATCH || y === PATCH) continue;
        const at = y * row + x;
        index.push(at, at + 1, at + row, at + row, at + 1, at + row + 1);
      }
    }
    this.geometry.setAttribute("position", new THREE.Float32BufferAttribute(points, 3));
    // Three.js drops smooth shading without this. The shader works out the real ones.
    this.geometry.setAttribute("normal", this.geometry.getAttribute("position"));
    this.geometry.setAttribute("patch_", this.patches);
    this.geometry.setIndex(index);

    this.tiles = new THREE.DataTexture(board.data, ROW, board.data.length / 4 / ROW, THREE.RGBAFormat, THREE.FloatType);
    const weights = grid_weights();
    const columns = new Float32Array((weights.length / 3) * 4);
    for (let i = 0; i < weights.length / 3; i++) columns.set(weights.subarray(i * 3, i * 3 + 3), i * 4);
    this.fixed = [dataTexture(grid_tiles(), 1, THREE.RedFormat), dataTexture(columns, 4, THREE.RGBAFormat, 3)];
    const pentagons = grid_pentagons();
    landUniforms.tiles.value = this.tiles;
    [landUniforms.gridTiles.value, landUniforms.gridWeights.value] = this.fixed;
    landUniforms.gridSteps.value = grid_steps();
    landUniforms.pentagons.value = Array.from({ length: 12 }, (_, i) => new THREE.Vector3().fromArray(pentagons, i * 3));
    this.mesh = new THREE.Mesh(this.geometry, landMaterial());
    this.mesh.frustumCulled = false;
  }

  /** Cuts the planet up for where the view is now. A patch is split while the view is within `REACH` times its length. */
  cut() {
    const [at, { x: vx, y: vy, z: vz }] = [this.patches.array, bendUniforms.bendAt.value];
    const high = (0.3 * landUniforms.viewScale.value) ** 2;
    const least = SMALLEST * landUniforms.tileWidth.value;
    let n = 0;
    const visit = (side: number, x: number, y: number, long: number) => {
      const [u, v] = [Math.tan((x + long / 2) * Math.PI / 4), Math.tan((y + long / 2) * Math.PI / 4)];
      const [[ax, ay, az], [bx, by, bz], [cx, cy, cz]] = CUBE[side];
      const scale = 1 / Math.hypot(1, u, v);
      const away = Math.hypot(
        (cx + ax * u + bx * v) * scale - vx,
        (cy + ay * u + by * v) * scale - vy,
        (cz + az * u + bz * v) * scale - vz,
      );
      const wide = long * Math.PI / 4;
      const near = Math.max(away - 0.71 * wide, 0);
      if (wide > least && near * near + high < (REACH * wide) ** 2) {
        const half = long / 2;
        for (const [i, j] of [[0, 0], [half, 0], [0, half], [half, half]]) visit(side, x + i, y + j, half);
      } else if (n < MOST_PATCHES) {
        at.set([side, x, y, long], 4 * n++);
      }
    };
    // Each side starts as four, so that no patch reaches across its middle.
    for (let side = 0; side < 6; side++) for (const x of [-1, 0]) for (const y of [-1, 0]) visit(side, x, y, 1);
    this.geometry.instanceCount = n;
    this.patches.clearUpdateRanges();
    this.patches.addUpdateRange(0, 4 * n);
    this.patches.needsUpdate = true;
  }

  /** Sends what has changed to the graphics card. */
  paint() {
    if (this.painted === this.board.version) return;
    this.painted = this.board.version;
    if (this.board.changes[0]?.[1] !== this.board.data.length) {
      for (const [start, count] of this.board.changes) this.tiles.addUpdateRange(start, count);
    } else {
      this.tiles.clearUpdateRanges();
    }
    this.board.changes = [];
    this.tiles.needsUpdate = true;
  }

  dispose() {
    this.geometry.dispose();
    for (const texture of [this.tiles, ...this.fixed]) texture.dispose();
  }
}

/** Heights as they are drawn. */
export const drawn = (heights: Float32Array) => heights.map((h) => h * RELIEF);

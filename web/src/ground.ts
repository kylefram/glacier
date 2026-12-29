import * as THREE from "three";
import { grid_pentagons, grid_steps, grid_tiles, grid_weights } from "../pkg/sim.js";
import { type Board, ROW } from "./board";
import { landMaterial, landUniforms, RELIEF } from "./materials";

const RINGS = 230;
const SPOKES = 256;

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
 * The planet's surface: a disc of triangles centred on the view, fine there and coarser further
 * out, wrapped around the whole planet. Shaders find the hexagon under each point themselves, so
 * the number of hexagons costs nothing to draw.
 */
export class Ground {
  readonly mesh: THREE.Mesh;
  private geometry = new THREE.BufferGeometry();
  private tiles: THREE.DataTexture;
  private fixed: THREE.DataTexture[];
  private painted = -1;

  constructor(private board: Board) {
    const points = new Float32Array((RINGS + 1) * SPOKES * 3);
    const index: number[] = [];
    for (let ring = 0; ring <= RINGS; ring++) {
      for (let spoke = 0; spoke < SPOKES; spoke++) {
        const angle = (spoke / SPOKES) * 2 * Math.PI;
        const at = ring * SPOKES + spoke;
        points.set([Math.cos(angle), Math.sin(angle), ring / RINGS], at * 3);
        if (ring === RINGS) continue;
        const next = ring * SPOKES + ((spoke + 1) % SPOKES);
        index.push(at, at + SPOKES, next, next, at + SPOKES, next + SPOKES);
      }
    }
    this.geometry.setAttribute("position", new THREE.BufferAttribute(points, 3));
    // Three.js drops smooth shading without this. The shader works out the real ones.
    this.geometry.setAttribute("normal", this.geometry.getAttribute("position"));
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
    for (const texture of [this.tiles, ...this.fixed]) texture.dispose();
  }
}

/** Heights as they are drawn. */
export const drawn = (heights: Float32Array) => heights.map((h) => h * RELIEF);

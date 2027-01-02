import * as THREE from "three";
import { bend } from "./bend";
import { number, text } from "./params";
import type { Game } from "../pkg/sim.js";

const UP = new THREE.Vector3(0, 1, 0);
const WHITE = new THREE.Color("#f4fbff");
const BLUE = new THREE.Color("#4fb0ea");
/** From 0 to 1, always the same for the same number. */
const chance = (i: number) => Math.abs(Math.sin(i * 12.9898) * 43758.5453) % 1;

/** A rough block of ice, one unit tall: white on top and blue toward its foot, where light has come through ice. */
function block(): THREE.BufferGeometry {
  const shape = new THREE.CylinderGeometry(0.5, 0.62, 1, 6, 2).translate(0, 0.5, 0);
  const at = shape.getAttribute("position");
  const [foot, top] = [new THREE.Color("#3d9ddb"), new THREE.Color("#ffffff")];
  const colors: number[] = [];
  for (let i = 0; i < at.count; i++) {
    const [x, y, z] = [at.getX(i), at.getY(i), at.getZ(i)];
    // Corners that meet must move alike.
    const luck = chance(Math.round(x * 50) * 7 + Math.round(y * 2) * 31 + Math.round(z * 50) * 13 + 5);
    const out = 0.82 + 0.36 * luck;
    at.setXYZ(i, x * out, y === 1 ? 0.8 + 0.25 * luck : y, z * out);
    colors.push(...foot.clone().lerp(top, Math.min(y * 1.6, 1)).toArray());
  }
  shape.setAttribute("color", new THREE.Float32BufferAttribute(colors, 3));
  return shape;
}

// Each frozen hex stands as a two-level cliff above the ground. Wide glaciers
// gain a little extra height without changing the crisp, block-like profile.
const THICK = (widths: number) => 2 + 0.04 * Math.min(widths, 12);
const DRAWN = number("view", "ICE_DRAWN");
const TINTS = ["#ffffff", text("view", "RIVAL"), text("view", "DEAD")].map((color) => new THREE.Color(color));

/** Numbers for each hexagon in `Game.ice`. */
const STRIDE = 7;

/** The ice on one hexagon, as it is drawn and as it should be. */
interface Piece {
  up: THREE.Vector3;
  /** How wide the glacier was that made it, so that it keeps its height when that has gone on. */
  widths: number;
  kind: number;
  /** How much of its full height it has: it rises when it freezes, and sinks before it is gone. */
  grown: number;
  left: number;
  /** The height it stands at. */
  foot: number;
  ground: number;
  look: Look;
}

/** What makes each hexagon's ice its own. The same place always looks the same. */
interface Look {
  /** Which way the block and the broken one on top are turned and tipped, and how blue they are. */
  turns: THREE.Quaternion[];
  blues: number[];
  tall: number;
  /** Width and height of the broken one. */
  wide: number;
  high: number;
}

function lookOf(up: THREE.Vector3): Look {
  const luck = (k: number) => chance((up.x * 7919 + up.y * 104729 + up.z * 1299709) % 9973 + k);
  const turn = (tip: number, k: number) => {
    const lean = new THREE.Vector3(luck(k) - 0.5, luck(k + 1) - 0.5, luck(k + 2) - 0.5).multiplyScalar(tip).add(up).normalize();
    return new THREE.Quaternion().setFromUnitVectors(UP, lean).multiply(SPIN.setFromAxisAngle(UP, luck(k + 3) * 6.28));
  };
  const blue = (k: number) => (luck(k) < 0.15 ? 0.6 : 0.15) * luck(k + 1);
  return { turns: [turn(0.1, 2), turn(0.5, 11)], blues: [blue(6), blue(15)], tall: 0.8 + 0.3 * luck(1), wide: 0.55 + 0.3 * luck(9), high: 0.25 + 0.35 * luck(10) };
}

/** All glaciers: a block on each hexagon, which rises when the head comes and then stays as it is until it thaws. */
export class IceField {
  readonly mesh: THREE.InstancedMesh;
  private pieces = new Map<number, Piece>();
  /** What was read last, and how far from `at` all ice is known. */
  private drawn = { shifts: -1, at: new THREE.Vector3(), radius: 0, known: 0, time: 0 };

  constructor(private game: Game, private tileWidth: number, private surface: (dirs: Float32Array) => Float32Array) {
    const ice = new THREE.MeshStandardMaterial({ roughness: 0.55, flatShading: true, vertexColors: true, emissive: "#0a3a66", emissiveIntensity: 0.25 });
    this.mesh = new THREE.InstancedMesh(block(), bend(ice, { name: "ice" }), 2 * DRAWN);
    this.mesh.count = 0;
    this.mesh.setColorAt(0, WHITE); // makes room for the colours
  }

  /** Reads the ice again only when some has come or gone, or the view has moved on. */
  update(view: THREE.Vector3, reach: number, now: number, seconds: number) {
    const radius = Math.min(reach, 0.6);
    const { drawn, game } = this;
    const moved = drawn.at.distanceTo(view) > 0.12 * radius || Math.abs(radius / drawn.radius - 1) > 0.1;
    const read = moved || (drawn.shifts !== game.shifts && now - drawn.time >= 0.1);
    if (read) this.read(view, radius, now);

    // Ice builds up over a few steps of the glacier, and then stays as high as it is. It keeps to the ground, which moves
    // smoothly by itself but is only read now and then.
    const [settle, sink] = [2.5, 6].map((rate) => 1 - Math.exp(-rate * seconds));
    const { instanceMatrix } = this.mesh;
    let [n, first, last] = [0, Infinity, -1];
    for (const piece of this.pieces.values()) {
      const [rise, lift] = [piece.left - piece.grown, piece.ground - piece.foot];
      const still = Math.abs(rise) < 0.004 && Math.abs(lift) < 0.004 * this.tileWidth;
      if (!still) {
        piece.grown += rise * settle;
        piece.foot += lift * sink;
      }
      if (read || !still) {
        this.place(n, piece);
        first = Math.min(first, n);
        last = n;
      }
      n++;
    }
    if (last < 0) return;
    // One stretch at once: the newest ice comes first, and many small ones are far slower.
    instanceMatrix.clearUpdateRanges();
    instanceMatrix.addUpdateRange(first * 32, (last - first + 1) * 32);
    instanceMatrix.needsUpdate = true;
  }

  private read(view: THREE.Vector3, radius: number, now: number) {
    const { drawn, game, pieces } = this;
    const list = game.ice(view.x, view.y, view.z, 1.2 * radius);
    const away = (i: number) => Math.hypot(list[i] - view.x, list[i + 1] - view.y, list[i + 2] - view.z);
    let order = Array.from({ length: list.length / STRIDE }, (_, i) => i * STRIDE);
    let known = 1.2 * radius;
    if (order.length > DRAWN) {
      order = order.sort((a, b) => away(a) - away(b)).slice(0, DRAWN);
      known = away(order[DRAWN - 1]);
    }
    const heights = this.surface(new Float32Array(order.flatMap((i) => [list[i], list[i + 1], list[i + 2]])));
    this.pieces = new Map(order.map((i, n) => {
      const [x, y, z, widths, kind, left, tile] = list.subarray(i, i + STRIDE);
      const up = new THREE.Vector3(x, y, z);
      const old = pieces.get(tile);
      // Ice that only came into view has long been there.
      const fresh = up.distanceTo(drawn.at) < 0.98 * drawn.known;
      return [tile, { up, widths: old?.widths ?? widths, kind, left, ground: heights[n], grown: old?.grown ?? (fresh ? 0 : left), foot: old?.foot ?? heights[n], look: old?.look ?? lookOf(up) }];
    }));
    this.drawn = { shifts: game.shifts, at: view.clone(), radius, known, time: now };
    this.mesh.count = 2 * order.length;
    let n = 0;
    for (const piece of this.pieces.values()) this.paint(n++, piece);
    this.mesh.instanceColor!.needsUpdate = true;
  }

  private paint(n: number, { kind, look }: Piece) {
    look.blues.forEach((blue, i) => this.mesh.setColorAt(2 * n + i, TINT.copy(WHITE).lerp(BLUE, blue).multiply(TINTS[kind])));
  }

  /** A block that fills the hexagon, and a broken one that has tipped over on top. */
  private place(n: number, { up, widths, grown, foot, ground, look }: Piece) {
    const unit = this.tileWidth;
    const tall = unit * THICK(widths) * look.tall * grown;
    const put = (at: number, foot: number, turn: THREE.Quaternion, wide: number, high: number) =>
      this.mesh.setMatrixAt(at, MATRIX.compose(AT.copy(up).multiplyScalar(1 + foot), turn, SCALE.set(wide, high, wide)));
    const root = Math.min(foot, ground) - 0.1 * unit;
    put(2 * n, root, look.turns[0], 1.2 * unit, foot + tall - root - 0.1 * unit * (1 - grown));
    put(2 * n + 1, foot + 0.75 * tall, look.turns[1], look.wide * unit * grown, look.high * unit * grown);
  }
}

// Used again for every block, so that thousands of them leave no garbage.
const [AT, SCALE, SPIN, MATRIX, TINT] = [new THREE.Vector3(), new THREE.Vector3(), new THREE.Quaternion(), new THREE.Matrix4(), new THREE.Color()];

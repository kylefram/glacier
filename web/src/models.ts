// What stands at the heart of a civilization: a castle, a city or a citadel. Sizes are in hexagon
// widths, with y up.
import * as THREE from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { bend } from "./bend";
import { number, text } from "./params";

type Shape = [geometry: THREE.BufferGeometry, color: string];

const box = (x: number, z: number, wide: number, tall: number, deep = wide, y = 0) =>
  new THREE.BoxGeometry(wide, tall, deep).translate(x, y + tall / 2, z);
const tower = (x: number, z: number, wide: number, tall: number, top = wide, sides = 8, y = 0) =>
  new THREE.CylinderGeometry(top, wide, tall, sides).translate(x, y + tall / 2, z);
const spire = (x: number, z: number, wide: number, tall: number, y: number) =>
  new THREE.ConeGeometry(wide, tall, 8).translate(x, y + tall / 2, z);
/** The same scatter every time. */
const scatter = (i: number) => (Math.sin(i * 127.1) * 43758.5453) % 1;

function castle(): Shape[] {
  const [stone, roof] = [text("models", "CASTLE_STONE"), text("models", "CASTLE_ROOF")];
  const shapes: Shape[] = [[box(0, 0, 0.42, 0.6), stone], [spire(0, 0, 0.32, 0.3, 0.6), roof]];
  for (const [x, z] of [[-1, -1], [1, -1], [1, 1], [-1, 1]]) {
    shapes.push([tower(x * 0.4, z * 0.4, 0.12, 0.62), stone], [spire(x * 0.4, z * 0.4, 0.16, 0.26, 0.62), roof]);
  }
  for (const side of [-0.4, 0.4]) shapes.push([box(side, 0, 0.07, 0.34, 0.8), stone], [box(0, side, 0.8, 0.34, 0.07), stone]);
  return shapes;
}

function city(): Shape[] {
  const shades = text("models", "CITY").split(" ");
  const shapes: Shape[] = [];
  // Taller toward the middle, over the seven hexagons that districts cover.
  for (let i = 0; i < 64; i++) {
    const off = 1.3 * Math.sqrt((i + 0.5) / 64);
    const angle = i * 2.39996;
    const wide = 0.11 + 0.05 * Math.abs(scatter(i));
    const tall = (0.25 + 1.5 * (1 - off / 1.35) ** 2) * (0.75 + 0.5 * Math.abs(scatter(i + 99)));
    shapes.push([box(off * Math.cos(angle), off * Math.sin(angle), wide, tall), shades[i % shades.length]]);
  }
  return shapes;
}

function citadel(): Shape[] {
  const [wall, glass, light] = ["CITADEL_WALL", "CITADEL_GLASS", "CITADEL_LIGHT"].map((name) => text("models", name));
  const shapes: Shape[] = [
    [tower(0, 0, 1.0, 0.5, 0.85, 12), wall],
    [tower(0, 0, 0.62, 2.4, 0.42, 12, 0.5), glass],
    [tower(0, 0, 0.42, 1.7, 0.2, 12, 2.9), wall],
    [spire(0, 0, 0.2, 1.5, 4.6), light],
  ];
  for (const y of [1.3, 2.9, 4.1]) shapes.push([new THREE.TorusGeometry(0.62 - y * 0.07, 0.05, 6, 24).rotateX(Math.PI / 2).translate(0, y, 0), light]);
  // Six lesser towers, joined to the middle and to each other by skybridges.
  const at = (k: number) => new THREE.Vector2(Math.cos((k * Math.PI) / 3), Math.sin((k * Math.PI) / 3)).multiplyScalar(2.3);
  const bridge = (a: THREE.Vector2, b: THREE.Vector2, y: number): Shape => {
    const middle = a.clone().add(b).multiplyScalar(0.5);
    return [new THREE.BoxGeometry(a.distanceTo(b), 0.07, 0.14).rotateY(-b.clone().sub(a).angle()).translate(middle.x, y, middle.y), light];
  };
  for (let k = 0; k < 6; k++) {
    const { x, y } = at(k);
    const tall = k % 2 ? 2.1 : 2.7;
    shapes.push([tower(x, y, 0.36, tall, 0.2, 8), k % 2 ? wall : glass], [spire(x, y, 0.2, 0.6, tall), wall]);
    shapes.push(bridge(new THREE.Vector2(), at(k), 1.7), bridge(at(k), at(k + 1), 1.2));
  }
  return shapes;
}

function merge(shapes: Shape[], lit: boolean): THREE.BufferGeometry {
  const parts = shapes.map(([geometry, color]) => {
    const flat = geometry.toNonIndexed(); // hard edges
    flat.computeVertexNormals();
    const tint = new THREE.Color(color);
    if (lit) tint.convertSRGBToLinear();
    const normals = flat.getAttribute("normal");
    // Without lights, each side gets a shade of its own.
    flat.setAttribute("color", new THREE.Float32BufferAttribute(Array.from({ length: normals.count }, (_, i) => {
      const shade = lit ? 1 : 0.78 + 0.16 * normals.getX(i) + 0.1 * normals.getY(i);
      return [tint.r * shade, tint.g * shade, tint.b * shade];
    }).flat(), 3));
    geometry.dispose();
    return flat;
  });
  return mergeGeometries(parts);
}

const UP = new THREE.Vector3(0, 1, 0);
const MOST = number("view", "MOST_BUILDINGS");

/** Draws the heart of every civilization in view. */
export class Buildings {
  /** Castles, cities and citadels, in the order of Prize from `first` on. */
  readonly meshes: THREE.InstancedMesh[];

  constructor(private tileWidth: number, private first: number, lit: boolean) {
    const material = lit
      ? bend(new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.7 }), { name: "buildings" })
      : bend(new THREE.MeshBasicMaterial({ vertexColors: true }), { name: "flat buildings" });
    this.meshes = [castle(), city(), citadel()].map((shapes) => new THREE.InstancedMesh(merge(shapes, lit), material, MOST));
  }

  place(prizes: { kind: number; pos: THREE.Vector3 }[], surface: (dirs: Float32Array) => Float32Array) {
    const centres = prizes.filter(({ kind }) => kind >= this.first);
    const heights = surface(new Float32Array(centres.flatMap(({ pos }) => pos.toArray())));
    const matrix = new THREE.Matrix4();
    const turn = new THREE.Quaternion();
    const scale = new THREE.Vector3().setScalar(this.tileWidth);
    for (const mesh of this.meshes) mesh.count = 0;
    centres.forEach(({ kind, pos }, i) => {
      const mesh = this.meshes[kind - this.first];
      if (mesh.count === MOST) return;
      turn.setFromUnitVectors(UP, pos);
      mesh.setMatrixAt(mesh.count++, matrix.compose(pos.clone().multiplyScalar(1 + heights[i]), turn, scale));
    });
    for (const mesh of this.meshes) mesh.instanceMatrix.needsUpdate = true;
  }
}

const MOST_WALLS = number("view", "MOST_WALLS");

/** Low stone walls around the farmland of castles. */
export class Walls {
  readonly mesh: THREE.InstancedMesh;

  constructor(private tileWidth: number, lit: boolean) {
    // A length of wall with a merlon at its middle.
    const stone = text("models", "WALL_STONE");
    const shapes: Shape[] = [[box(0, 0, 1.06, 0.2, 0.12), stone], [box(-0.25, 0, 0.22, 0.07, 0.12, 0.2), stone], [box(0.25, 0, 0.22, 0.07, 0.12, 0.2), stone]];
    const material = lit
      ? bend(new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.95 }), { name: "walls" })
      : bend(new THREE.MeshBasicMaterial({ vertexColors: true }), { name: "flat walls" });
    this.mesh = new THREE.InstancedMesh(merge(shapes, lit), material, MOST_WALLS);
    this.mesh.count = 0;
  }

  /** `ends` holds both ends of each stretch, from Game.walls(). */
  place(ends: Float32Array, surface: (dirs: Float32Array) => Float32Array) {
    this.mesh.count = Math.min(ends.length / 6, MOST_WALLS);
    const heights = surface(ends);
    const [a, b] = [new THREE.Vector3(), new THREE.Vector3()];
    const matrix = new THREE.Matrix4();
    for (let i = 0; i < this.mesh.count; i++) {
      a.fromArray(ends, i * 6).multiplyScalar(1 + heights[i * 2]);
      b.fromArray(ends, i * 6 + 3).multiplyScalar(1 + heights[i * 2 + 1]);
      const middle = a.clone().add(b).multiplyScalar(0.5);
      const along = b.clone().sub(a);
      const across = along.clone().cross(middle).normalize();
      const up = across.clone().cross(along).normalize();
      matrix.makeBasis(along, up.multiplyScalar(this.tileWidth), across.multiplyScalar(this.tileWidth)).setPosition(middle);
      this.mesh.setMatrixAt(i, matrix);
    }
    this.mesh.instanceMatrix.needsUpdate = true;
  }
}

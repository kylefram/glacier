// What stands on the ground: cities, and stones on the pentagons. Sizes are in hexagon widths, y up.
import * as THREE from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { bend } from "./bend";
import { linear } from "./look";
import { number, text } from "./params";

type Shape = [geometry: THREE.BufferGeometry, color: string];

const box = (x: number, z: number, wide: number, tall: number, deep = wide, y = 0) =>
  new THREE.BoxGeometry(wide, tall, deep).translate(x, y + tall / 2, z);
/** The same scatter every time. */
const scatter = (i: number) => (Math.sin(i * 127.1) * 43758.5453) % 1;

/** Places spread evenly over a hexagon, the first in the middle: how far out, and at which angle. */
const spots = (count: number) => Array.from({ length: count }, (_, i) => {
  const [off, angle] = [0.44 * Math.sqrt((i + 0.5) / count), i * 2.39996];
  return { i, off, x: off * Math.cos(angle), z: off * Math.sin(angle), luck: Math.abs(scatter(i)), more: Math.abs(scatter(i + 99)) };
});
const shades = (name: string) => text("models", name).split(" ");

/** Low houses with pitched roofs. */
function town(): Shape[] {
  const [wall, roof, other] = shades("TOWN");
  return spots(9).flatMap(({ i, x, z, luck }): Shape[] => {
    const wide = 0.13 + 0.05 * luck;
    return [
      [box(x, z, wide, 0.1), i % 2 ? wall : other],
      [new THREE.ConeGeometry(wide * 0.8, 0.09, 4).rotateY(Math.PI / 4).translate(x, 0.145, z), roof],
    ];
  });
}

/** Blocks of buildings, taller toward the middle. */
function city(): Shape[] {
  const colors = shades("CITY");
  return spots(18).map(({ i, x, z, off, luck, more }) =>
    [box(x, z, 0.1 + 0.05 * luck, (0.2 + 0.7 * (1 - off / 0.5) ** 2) * (0.75 + 0.5 * more)), colors[i % colors.length]]);
}

/** Stepped towers side by side. */
function metropolis(): Shape[] {
  const colors = shades("METROPOLIS");
  return spots(13).flatMap(({ i, x, z, luck, more }): Shape[] => {
    const [wide, tall] = [0.13 + 0.05 * luck, 0.5 + 1.3 * more ** 2];
    const color = colors[i % colors.length];
    return [[box(x, z, wide, tall), color], [box(x, z, wide * 0.6, 0.22, wide * 0.6, tall), color], [box(x, z, 0.015, 0.2, 0.015, tall + 0.2), colors[3]]];
  });
}

/** Slender spires, domes, and rings that float around the tallest. */
function future(): Shape[] {
  const colors = shades("FUTURE");
  const spires = spots(8).flatMap(({ i, x, z, luck, more }): Shape[] => {
    if (i % 3 === 2) return [[new THREE.SphereGeometry(0.11 + 0.04 * luck, 10, 5, 0, 2 * Math.PI, 0, Math.PI / 2).translate(x, 0, z), colors[1]]];
    const tall = i ? 0.8 + 1.3 * more : 2.6;
    return [
      [new THREE.CylinderGeometry(0.025, 0.075, tall, 8).translate(x, tall / 2, z), colors[i % 2 ? 0 : 3]],
      [new THREE.SphereGeometry(0.06, 8, 6).translate(x, tall, z), colors[1 + (i % 2)]],
    ];
  });
  const rings = [1, 1.6, 2.1].map((y, i): Shape => [new THREE.TorusGeometry(0.24 - 0.05 * i, 0.02, 5, 18).rotateX(Math.PI / 2).translate(spots(8)[0].x, y, spots(8)[0].z), colors[1]]);
  return [...spires, ...rings];
}

/** Dark towers with magma running through them, packed so that hexagons join up. */
function mega(): Shape[] {
  const [tower, magma, block, light] = shades("MEGA");
  const plate: Shape = [new THREE.CylinderGeometry(0.56, 0.58, 0.16, 6).translate(0, 0.08, 0), block];
  return [plate, ...spots(5).flatMap(({ i, x, z, more }): Shape[] => {
    const [wide, tall] = [0.2 - 0.02 * i, i ? 0.35 + 0.6 * more : 1.2];
    return [
      [box(x, z, wide, tall), i % 2 ? block : tower],
      [box(x, z, wide * 1.12, 0.05, wide * 1.12, tall * 0.45), magma],
      [box(x, z, wide * 0.5, 0.06, wide * 0.5, tall), i % 2 ? magma : light],
    ];
  })];
}

/** A ring of light that stands over the stones. */
function portal(): Shape[] {
  const [ring, inside] = shades("PORTAL");
  return [
    [new THREE.TorusGeometry(0.42, 0.06, 8, 32).translate(0, 0.6, 0), ring],
    [new THREE.CylinderGeometry(0.38, 0.38, 0.02, 32).rotateX(Math.PI / 2).translate(0, 0.6, 0), inside],
    [new THREE.CylinderGeometry(0.03, 0.12, 6, 8).translate(0, 3.9, 0), ring],
  ];
}

/** A few animals grazing together. */
function animals(): Shape[] {
  const color = text("models", "ANIMAL");
  return spots(5).flatMap(({ x, z, luck }): Shape[] => {
    const turned = (shape: THREE.BufferGeometry) => shape.rotateY(luck * 6).translate(x, 0, z);
    return [
      [turned(box(0, 0, 0.07, 0.07, 0.15, 0.07)), color],
      [turned(box(0, 0.1, 0.045, 0.06, 0.07, 0.12)), color],
      ...[[-1, -1], [1, -1], [-1, 1], [1, 1]].map(([a, b]): Shape => [turned(box(a * 0.025, b * 0.055, 0.016, 0.08, 0.016)), color]),
    ];
  });
}

/** One hexagon's length of road. Forward is z. */
const road = (): Shape[] => [[box(0, 0, 0.16, 0.1, 1, -0.02), text("models", "ROAD")]];
/** White, to be tinted. */
const car = (): Shape[] => [[box(0, 0, 0.1, 0.07, 0.2, 0.09), "#ffffff"], [box(0, -0.01, 0.08, 0.05, 0.1, 0.16), "#2a3442"]];

function stones(): Shape[] {
  return Array.from({ length: 5 }, (_, i) => {
    const angle = (i / 5) * 2 * Math.PI;
    return [new THREE.BoxGeometry(0.2, 0.9, 0.12).translate(0, 0.45, 0.33).rotateY(angle), text("models", "STONE")];
  });
}

/** White, to be tinted. */
const boulder = (): Shape[] => [[new THREE.SphereGeometry(0.5, 9, 6).translate(0, 0.35, 0), "#ffffff"]];

function merge(shapes: Shape[]): THREE.BufferGeometry {
  const parts = shapes.map(([geometry, color]) => {
    const flat = geometry.toNonIndexed(); // hard edges
    flat.computeVertexNormals();
    const tint = linear(new THREE.Color(color)).toArray();
    const { count } = flat.getAttribute("position");
    flat.setAttribute("color", new THREE.Float32BufferAttribute(Array.from({ length: count }, () => tint).flat(), 3));
    geometry.dispose();
    return flat;
  });
  return mergeGeometries(parts);
}

const SHAPES = { town, city, metropolis, future, mega, portal, animals, road, car, stones, boulder };
const UP = new THREE.Vector3(0, 1, 0);
export const MOST = number("view", "MOST_BUILDINGS");

/** Draws one kind of thing wherever it stands. */
export class Standing {
  readonly mesh: THREE.InstancedMesh;

  constructor(kind: keyof typeof SHAPES, private tileWidth: number, private most = MOST) {
    const material = new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.8 });
    if (kind === "future") material.emissive.set("#0b2f4a"); // it glows a little, even at dusk
    this.mesh = new THREE.InstancedMesh(merge(SHAPES[kind]()), bend(material, { name: kind }), most);
    if (kind === "portal") material.emissive.set("#5a1fb0");
    this.mesh.count = 0;
  }

  /** `at` is a flat list of directions, `surface` gives the drawn height of the ground there, and `size` how large each one is,
   *  or how wide and how tall. With `spin` each is turned its own way, always the same in one place. */
  place(at: Float32Array, surface: (dirs: Float32Array) => Float32Array, size: (i: number) => number | [number, number] = () => 1, spin = false, tint?: (i: number) => THREE.Color) {
    this.mesh.count = Math.min(at.length / 3, this.most);
    const heights = surface(at);
    const matrix = new THREE.Matrix4();
    const turn = new THREE.Quaternion();
    const pos = new THREE.Vector3();
    const scale = new THREE.Vector3();
    const own = new THREE.Quaternion();
    for (let i = 0; i < this.mesh.count; i++) {
      turn.setFromUnitVectors(UP, pos.fromArray(at, i * 3));
      if (spin) turn.multiply(own.setFromAxisAngle(UP, (pos.x + pos.y + pos.z) * 9999));
      const [wide, tall] = [size(i)].flat();
      this.mesh.setMatrixAt(i, matrix.compose(pos.multiplyScalar(1 + heights[i]), turn, scale.set(wide, tall ?? wide, wide).multiplyScalar(this.tileWidth)));
      if (tint) this.mesh.setColorAt(i, tint(i));
    }
    this.mesh.instanceMatrix.needsUpdate = true;
    if (tint && this.mesh.instanceColor) this.mesh.instanceColor.needsUpdate = true;
  }

  /** Lays one along each of these lines, from end to end or, if it is not `stretched`, in its middle. */
  along(lines: [from: THREE.Vector3, to: THREE.Vector3][], stretched: boolean, tint?: (i: number) => THREE.Color) {
    this.mesh.count = Math.min(lines.length, this.most);
    const matrix = new THREE.Matrix4();
    const [side, up, ahead, middle] = Array.from({ length: 4 }, () => new THREE.Vector3());
    const scale = new THREE.Vector3();
    for (let i = 0; i < this.mesh.count; i++) {
      const [from, to] = lines[i];
      middle.addVectors(from, to).divideScalar(2);
      const long = ahead.subVectors(to, from).length();
      ahead.normalize();
      side.crossVectors(middle, ahead).normalize();
      up.crossVectors(ahead, side);
      matrix.makeBasis(side, up, ahead).scale(scale.set(this.tileWidth, this.tileWidth, stretched ? long * 1.1 : this.tileWidth));
      this.mesh.setMatrixAt(i, matrix.setPosition(middle));
      if (tint) this.mesh.setColorAt(i, tint(i));
    }
    this.mesh.instanceMatrix.needsUpdate = true;
    if (tint && this.mesh.instanceColor) this.mesh.instanceColor.needsUpdate = true;
  }
}

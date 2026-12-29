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

function city(): Shape[] {
  const shades = text("models", "CITY").split(" ");
  // Taller toward the middle.
  return Array.from({ length: 22 }, (_, i) => {
    const off = 0.44 * Math.sqrt((i + 0.5) / 22);
    const angle = i * 2.39996;
    const wide = 0.1 + 0.05 * Math.abs(scatter(i));
    const tall = (0.2 + 1.1 * (1 - off / 0.5) ** 2) * (0.75 + 0.5 * Math.abs(scatter(i + 99)));
    return [box(off * Math.cos(angle), off * Math.sin(angle), wide, tall), shades[i % shades.length]];
  });
}

function stones(): Shape[] {
  return Array.from({ length: 5 }, (_, i) => {
    const angle = (i / 5) * 2 * Math.PI;
    return [new THREE.BoxGeometry(0.2, 0.9, 0.12).translate(0, 0.45, 0.33).rotateY(angle), text("models", "STONE")];
  });
}

const boulder = (): Shape[] => [[new THREE.SphereGeometry(0.5, 9, 6).translate(0, 0.35, 0), text("models", "METEORITE")]];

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

const SHAPES = { city, stones, boulder };
const UP = new THREE.Vector3(0, 1, 0);
const MOST = number("view", "MOST_BUILDINGS");

/** Draws one kind of thing wherever it stands. */
export class Standing {
  readonly mesh: THREE.InstancedMesh;

  constructor(kind: keyof typeof SHAPES, private tileWidth: number) {
    const material = new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.8 });
    this.mesh = new THREE.InstancedMesh(merge(SHAPES[kind]()), bend(material, { name: kind }), MOST);
    this.mesh.count = 0;
  }

  /** `at` is a flat list of directions, `surface` gives the drawn height of the ground there, and `size` how large each one is. */
  place(at: Float32Array, surface: (dirs: Float32Array) => Float32Array, size = (_: number) => 1) {
    this.mesh.count = Math.min(at.length / 3, MOST);
    const heights = surface(at);
    const matrix = new THREE.Matrix4();
    const turn = new THREE.Quaternion();
    const pos = new THREE.Vector3();
    const scale = new THREE.Vector3();
    for (let i = 0; i < this.mesh.count; i++) {
      turn.setFromUnitVectors(UP, pos.fromArray(at, i * 3));
      this.mesh.setMatrixAt(i, matrix.compose(pos.multiplyScalar(1 + heights[i]), turn, scale.setScalar(this.tileWidth * size(i))));
    }
    this.mesh.instanceMatrix.needsUpdate = true;
  }
}

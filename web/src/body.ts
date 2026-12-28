import * as THREE from "three";
import { bodyMaterial, flashMaterial } from "./materials";

const MAX_RINGS = 400;
const HEAD_RINGS = 10;
/** Where each point sits across the body. The outer two on each side are the flash skin's outline. */
const ACROSS = [-1, -0.86, -0.84, -0.7, -0.5, -0.25, 0, 0.25, 0.5, 0.7, 0.84, 0.86, 1];
const WIDE = ACROSS.length;
/** An equilateral triangle's height, for each unit of half its side. */
export const HEAD_LENGTH = Math.sqrt(3);

/** The river or glacier: one continuous strip along the trail, with a triangle for a head. */
export class Body {
  readonly mesh: THREE.Mesh;
  private geometry = new THREE.BufferGeometry();
  private position = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 3), 3);
  private normal = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 3), 3);
  private color = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 3), 3);
  private along = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 2), 2);

  /** `surface` gives the drawn height of the ground under each direction. */
  constructor(private fancy: boolean, private tileWidth: number, private surface: (dirs: Float32Array) => Float32Array) {
    this.geometry.setAttribute("position", this.position);
    this.geometry.setAttribute("normal", this.normal);
    this.geometry.setAttribute("color", this.color);
    this.geometry.setAttribute("along", this.along);
    const index: number[] = [];
    for (let ring = 1; ring < MAX_RINGS; ring++) {
      for (let k = 0; k < WIDE - 1; k++) {
        const [a, b] = [(ring - 1) * WIDE + k, ring * WIDE + k];
        index.push(a, b, a + 1, a + 1, b, b + 1);
      }
    }
    this.geometry.setIndex(index);
    this.mesh = new THREE.Mesh(this.geometry, fancy ? bodyMaterial() : flashMaterial());
  }

  /** `size` is half the body's width, and `trail` runs back from the head. */
  update(pos: THREE.Vector3, heading: THREE.Vector3, size: number, length: number, widths: number, trail: Float32Array) {
    // The line the body follows, and how far along it each point is.
    const line = [pos.clone()];
    const reached = [0];
    for (let i = 0; i < trail.length; i += 3) {
      const p = new THREE.Vector3().fromArray(trail, i);
      const gap = p.distanceTo(line[line.length - 1]);
      if (gap < this.tileWidth * 0.03) continue; // the newest point can sit right under the head
      line.push(p);
      reached.push(reached[reached.length - 1] + gap);
    }
    const end = line[line.length - 1];
    const back = line.length > 1 ? end.clone().sub(line[line.length - 2]).normalize() : heading.clone().negate();
    let segment = 1;
    const at = (behind: number): THREE.Vector3 => {
      if (behind <= 0) return pos.clone().addScaledVector(heading, -behind);
      const total = reached[reached.length - 1];
      if (behind >= total) return end.clone().addScaledVector(back, behind - total);
      while (segment > 1 && reached[segment - 1] > behind) segment--;
      while (reached[segment] < behind) segment++;
      const t = (behind - reached[segment - 1]) / (reached[segment] - reached[segment - 1]);
      return line[segment - 1].clone().lerp(line[segment], t);
    };

    const head = size * HEAD_LENGTH;
    const whole = Math.max(length, head + size);
    const taper = Math.min(whole - head, Math.max(size * 2, whole * 0.25));
    const step = Math.max((whole - head) / (MAX_RINGS - HEAD_RINGS - 2), this.tileWidth * 0.2);
    const rings: number[] = Array.from({ length: HEAD_RINGS }, (_, i) => (i / HEAD_RINGS) * head);
    for (let s = head; s < whole; s += step) rings.push(s);
    rings.push(whole);

    const dirs = new Float32Array(rings.length * WIDE * 3);
    const sides: THREE.Vector3[] = [];
    const halves: number[] = [];
    const p = new THREE.Vector3();
    rings.forEach((behind, ring) => {
      const centre = at(behind);
      // Measured over a stretch of the body, so tight turns do not fold a wide one.
      const side = at(behind - size * 0.5).sub(at(behind + size * 0.5)).cross(centre).normalize();
      const left = whole - behind;
      const half = size * Math.min(behind / head, 1) * (left < taper ? Math.sqrt(left / taper) : 1);
      sides.push(side);
      halves.push(half);
      ACROSS.forEach((x, k) => p.copy(centre).addScaledVector(side, x * half).normalize().toArray(dirs, (ring * WIDE + k) * 3));
    });

    const ground = this.surface(dirs);
    const thick = this.fancy ? this.tileWidth * (widths ? 0.3 + 0.1 * widths : 0.09) : 0;
    const fill = new THREE.Color(widths ? "#e6f8ff" : "#2f9be8");
    const outline = new THREE.Color(widths ? "#4f9fc4" : "#155a94");
    const n = new THREE.Vector3();
    rings.forEach((behind, ring) => {
      const tall = thick * Math.min(halves[ring] / size + 0.1, 1);
      ACROSS.forEach((x, k) => {
        const i = ring * WIDE + k;
        const dome = Math.sqrt(1 - x * x);
        p.fromArray(dirs, i * 3);
        n.copy(p).multiplyScalar(halves[ring] + tall * 0.3).addScaledVector(sides[ring], (x * tall) / Math.max(dome, 0.25)).normalize();
        n.toArray(this.normal.array, i * 3);
        p.multiplyScalar(1 + ground[i] + tall * dome + this.tileWidth * (this.fancy ? -0.02 : 0.02)).toArray(this.position.array, i * 3);
        this.along.setXY(i, behind / this.tileWidth, (x * halves[ring]) / this.tileWidth);
        const { r, g, b } = k < 2 || k > WIDE - 3 ? outline : fill;
        this.color.setXYZ(i, r, g, b);
      });
    });
    this.geometry.setDrawRange(0, (rings.length - 1) * (WIDE - 1) * 6);
    for (const attribute of [this.position, this.normal, this.color, this.along]) attribute.needsUpdate = true;
  }
}

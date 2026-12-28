import * as THREE from "three";
import type { Skin } from "./look";
import { bend } from "./bend";
import { bodyMaterial, flashMaterial } from "./materials";
import { number } from "./params";

const HEAD_RINGS = 10;
/** The most points of a trail to draw. */
export const RINGS = number("view", "RINGS");
const MAX_RINGS = RINGS + HEAD_RINGS + 2;
/** Where each point sits across the body. The outer two on each side are the flash skin's outline. */
const ACROSS = [-1, -0.86, -0.84, -0.7, -0.5, -0.25, 0, 0.25, 0.5, 0.7, 0.84, 0.86, 1];
const WIDE = ACROSS.length;
const CRAGS = number("view", "CRAGS");
const CRAG_TALL = number("view", "CRAG_TALL");
/** An equilateral triangle's height, for each unit of half its side. */
export const HEAD_LENGTH = Math.sqrt(3);

/** From 0 to 1, always the same for the same number. */
const chance = (i: number) => Math.abs(Math.sin(i * 12.9898) * 43758.5453) % 1;

/** The glacier: one continuous strip along the trail, with a triangle for a head. */
export class Body {
  readonly mesh: THREE.Mesh;
  /** Splinters of ice that stand on it, leaning the way it travels. */
  private crags: THREE.InstancedMesh | undefined;
  /** Which way the head points: along its middle, from shoulder to tip. */
  readonly axis = new THREE.Vector3();
  /** Where the tip was drawn, and half the width there. */
  readonly tip = new THREE.Vector3();
  size = 0;
  private geometry = new THREE.BufferGeometry();
  private position = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 3), 3);
  private normal = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 3), 3);
  private color = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 3), 3);
  private along = new THREE.BufferAttribute(new Float32Array(MAX_RINGS * WIDE * 3), 3);

  /** `surface` gives the drawn height of the ground under each direction. */
  constructor(private skin: Skin, private tileWidth: number, private surface: (dirs: Float32Array) => Float32Array) {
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
    this.mesh = new THREE.Mesh(this.geometry, skin === "flash" ? flashMaterial() : bodyMaterial(skin === "wild"));
    if (skin !== "flash") {
      const ice = new THREE.MeshStandardMaterial({ roughness: 0.3, flatShading: true, emissive: "#0a3a66", emissiveIntensity: 0.35 });
      // A four-sided splinter with its foot in the ice.
      this.crags = new THREE.InstancedMesh(new THREE.ConeGeometry(0.62, 1, 4, 1, true).translate(0, 0.32, 0), bend(ice, { name: "crags" }), CRAGS);
      for (let i = 0; i < CRAGS; i++) this.crags.setColorAt(i, new THREE.Color("#2f8fd0").lerp(new THREE.Color("#e2f5ff"), chance(i + 0.3)));
      this.mesh.add(this.crags);
    }
  }

  /**
   * `size` is half the body's width. `trail` runs back from the head, as x, y, z and how far along,
   * which stays the same for each point. `view` is the point in view.
   */
  update(pos: THREE.Vector3, heading: THREE.Vector3, size: number, widths: number, trail: Float32Array, view: THREE.Vector3) {
    this.tip.copy(pos);
    this.size = size;
    // The line the body follows, and how far behind the head each point is.
    const line = [pos.clone()];
    const reached = [0];
    const front = trail.length ? trail[3] + pos.distanceTo(new THREE.Vector3().fromArray(trail)) : 0;
    for (let i = 0; i < trail.length; i += 4) {
      const behind = front - trail[i + 3];
      if (behind - reached[reached.length - 1] < this.tileWidth * 0.03) continue; // the newest point can sit right under the head
      line.push(new THREE.Vector3().fromArray(trail, i));
      reached.push(behind);
    }
    const length = reached[reached.length - 1];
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
    const taper = Math.min(whole - head, Math.max(size * 2, Math.min(whole * 0.25, this.tileWidth * 12)));
    const rings: number[] = Array.from({ length: HEAD_RINGS }, (_, i) => (i / HEAD_RINGS) * head);
    rings.push(head);
    for (const behind of reached) if (behind > head && behind < whole) rings.push(behind);
    rings.push(whole);

    const dirs = new Float32Array(rings.length * WIDE * 3);
    const sides: THREE.Vector3[] = [];
    const halves: number[] = [];
    const p = new THREE.Vector3();
    // Rounding off corners tighter than the body is wide keeps it from folding over itself.
    const smooth = (behind: number) => {
      const reach = Math.min(size, behind);
      return at(behind - reach).add(at(behind - reach / 2)).add(at(behind)).add(at(behind + reach / 2)).add(at(behind + reach)).normalize();
    };
    // The head is always a straight triangle, however the path bends.
    const shoulder = smooth(head);
    this.axis.subVectors(pos, shoulder).projectOnPlane(pos).normalize();
    rings.forEach((behind, ring) => {
      const inHead = behind < head;
      const centre = inHead ? pos.clone().lerp(shoulder, behind / head).normalize() : smooth(behind);
      // Measured over a stretch of the body, so tight turns do not fold a wide one.
      const side = (inHead ? this.axis.clone() : smooth(behind - size * 0.5).sub(smooth(behind + size * 0.5))).cross(centre).normalize();
      const left = whole - behind;
      const half = size * Math.min(behind / head, 1) * (left < taper ? Math.sqrt(left / taper) : 1);
      sides.push(side);
      halves.push(half);
      ACROSS.forEach((x, k) => p.copy(centre).addScaledVector(side, x * half * (Math.abs(x) === 1 ? 1 + 0.3 * chance(Math.floor(((front - behind) / this.tileWidth) * 2.5) + k) : 1)).normalize().toArray(dirs, (ring * WIDE + k) * 3));
    });

    const ground = this.surface(dirs);
    const lit = this.skin !== "flash";
    const wild = this.skin === "wild";
    const thick = lit ? this.tileWidth * (0.3 + 0.1 * widths) * (wild ? 1.7 : 1) : 0;
    const fill = new THREE.Color("#e6f8ff");
    const outline = new THREE.Color("#4f9fc4");
    const n = new THREE.Vector3();
    rings.forEach((behind, ring) => {
      const tall = thick * Math.min(halves[ring] / size + 0.1, 1);
      ACROSS.forEach((x, k) => {
        const i = ring * WIDE + k;
        // In the wild skin the ice stands in broken blocks, which travel with it.
        const dome = Math.sqrt(1 - x * x) * (wild ? 0.72 + 0.5 * chance(Math.floor(((front - behind) / this.tileWidth) * 1.6) * 31 + Math.floor(k / 2)) : 1);
        p.fromArray(dirs, i * 3);
        n.copy(p).multiplyScalar(halves[ring] + tall * 0.3).addScaledVector(sides[ring], (x * tall) / Math.max(dome, 0.25)).normalize();
        n.toArray(this.normal.array, i * 3);
        p.multiplyScalar(1 + ground[i] + tall * dome + this.tileWidth * (lit ? -0.02 : 0.02 + 0.05 / (1 + behind / this.tileWidth))).toArray(this.position.array, i * 3);
        this.along.setXYZ(i, (front - behind) / this.tileWidth, (x * halves[ring]) / this.tileWidth, Math.abs(x));
        const { r, g, b } = k < 2 || k > WIDE - 3 ? outline : fill;
        this.color.setXYZ(i, r, g, b);
      });
    });
    this.placeCrags(rings, dirs, sides, halves, ground, thick, size, front, view);
    this.geometry.setDrawRange(0, (rings.length - 1) * (WIDE - 1) * 6);
    for (const attribute of [this.position, this.normal, this.color, this.along]) attribute.needsUpdate = true;
  }

  /** Each splinter keeps its place in the ice. Further from view there are fewer, larger ones. */
  private placeCrags(rings: number[], dirs: Float32Array, sides: THREE.Vector3[], halves: number[], ground: Float32Array, thick: number, size: number, front: number, view: THREE.Vector3) {
    if (!this.crags) return;
    this.crags.count = 0;
    const gap = this.tileWidth * 0.3 + size * 0.16;
    const between = gap * 0.8;
    const matrix = new THREE.Matrix4();
    const [foot, up, ahead, across] = Array.from({ length: 4 }, () => new THREE.Vector3());
    const scale = new THREE.Vector3();
    const middle = (WIDE - 1) / 2;
    let ring = 0;
    // Rows are numbered from where the glacier set out, and looked at from the head back.
    for (let row = Math.floor(front / between); row >= 0; ) {
      const behind = front - row * between;
      while (ring < rings.length - 1 && rings[ring + 1] < behind) ring++;
      if (ring >= rings.length - 2) break;
      const t = (behind - rings[ring]) / (rings[ring + 1] - rings[ring]);
      const centre = (ring * WIDE + middle) * 3;
      up.fromArray(dirs, centre).lerp(foot.fromArray(dirs, centre + WIDE * 3), t);
      ahead.fromArray(dirs, centre).sub(foot).normalize();
      const sparse = 2 ** Math.min(Math.floor(Math.log2(Math.max(up.distanceTo(view) / (this.tileWidth * 14), 1))), 5);
      const here = row;
      row -= row % sparse || sparse;
      if (here % sparse) continue;
      const half = halves[ring] + (halves[ring + 1] - halves[ring]) * t;
      const slots = Math.max(Math.round((2 * half) / gap / Math.sqrt(sparse)), 1);
      if (this.crags.count + slots > CRAGS) break;
      for (let slot = 0; slot < slots; slot++) {
        const luck = (k: number) => chance((here % 9973) * 57 + slot * 13 + k);
        const x = ((slot + 0.15 + 0.7 * luck(1)) / slots) * 2 - 1;
        const k = Math.round((x + 1) * middle);
        const under = ground[ring * WIDE + k] * (1 - t) + ground[(ring + 1) * WIDE + k] * t;
        const tall = thick * CRAG_TALL * (0.5 + 0.8 * luck(2) ** 2) * Math.min(half / size + 0.35, 1);
        foot.copy(up).addScaledVector(sides[ring], x * half).normalize();
        // Leaning ahead, and outward at the sides.
        const lean = foot.clone().addScaledVector(ahead, 0.3 + 0.5 * luck(3)).addScaledVector(sides[ring], x * 0.45 + (luck(4) - 0.5) * 0.4).normalize();
        across.crossVectors(lean, ahead).normalize();
        const front = new THREE.Vector3().crossVectors(across, lean);
        const wide = gap * (0.8 + 0.6 * luck(5)) * Math.sqrt(sparse);
        matrix.makeBasis(across, lean, front).scale(scale.set(wide, tall, wide * (0.6 + 0.6 * luck(6))));
        matrix.setPosition(foot.multiplyScalar(1 + under + thick * 0.55 * Math.sqrt(1 - x * x)));
        this.crags.setMatrixAt(this.crags.count++, matrix);
      }
    }
    this.crags.instanceMatrix.needsUpdate = true;
  }
}

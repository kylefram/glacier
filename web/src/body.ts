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
/** The same for the lit skins, whose sides are sheer walls. */
const SLAB = ACROSS.map((x) => (Math.abs(x) === 0.86 ? Math.sign(x) * 0.97 : Math.abs(x) === 0.84 ? Math.sign(x) * 0.95 : x));
const BLOCKS = number("view", "BLOCKS");
const BLOCK_TALL = number("view", "BLOCK_TALL");
const WHITE = new THREE.Color("#f4fbff");
const BLUE = new THREE.Color("#4fb0ea");
/** An equilateral triangle's height, for each unit of half its side. */
export const HEAD_LENGTH = Math.sqrt(3);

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

/** The glacier: one continuous strip along the trail, with a triangle for a head. */
export class Body {
  readonly mesh: THREE.Mesh;
  /** Blocks of ice: columns that make up its walls, and broken ones packed on top. */
  private blocks: THREE.InstancedMesh | undefined;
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
      const ice = new THREE.MeshStandardMaterial({ roughness: 0.55, flatShading: true, vertexColors: true, emissive: "#0a3a66", emissiveIntensity: 0.25 });
      this.blocks = new THREE.InstancedMesh(block(), bend(ice, { name: "blocks" }), BLOCKS);
      this.blocks.setColorAt(0, WHITE); // makes room for the colours
      this.mesh.add(this.blocks);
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

    const lit = this.skin !== "flash";
    const across = lit ? SLAB : ACROSS;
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
      across.forEach((x, k) => p.copy(centre).addScaledVector(side, x * half * (!lit && Math.abs(x) === 1 ? 1 + 0.3 * chance(Math.floor(((front - behind) / this.tileWidth) * 2.5) + k) : 1)).normalize().toArray(dirs, (ring * WIDE + k) * 3));
    });

    const ground = this.surface(dirs);
    if (lit) {
      // Ice lies level: sharp rock pokes through it rather than lifting it into spikes.
      rings.forEach((_, ring) => {
        const here = ground.subarray(ring * WIDE, (ring + 1) * WIDE);
        const most = here.reduce((sum, height) => sum + height, 0) / WIDE + 0.3 * this.tileWidth;
        here.forEach((height, k) => (here[k] = Math.min(height, most)));
      });
    }
    const wild = this.skin === "wild";
    const thick = lit ? this.tileWidth * (0.3 + 0.1 * widths) * (wild ? 1.7 : 1) : 0;
    const fill = new THREE.Color("#e6f8ff");
    const outline = new THREE.Color("#4f9fc4");
    const n = new THREE.Vector3();
    rings.forEach((behind, ring) => {
      const tall = thick * Math.min(halves[ring] / size + 0.1, 1);
      across.forEach((x, k) => {
        const i = ring * WIDE + k;
        // Flat on top and sheer at the sides, a little uneven, and that travels with the ice.
        const dome = Math.abs(x) === 1 ? 0 : 0.85 + 0.15 * chance(Math.floor(((front - behind) / this.tileWidth) * 1.6) * 31 + Math.floor(k / 2));
        p.fromArray(dirs, i * 3);
        n.copy(p).multiplyScalar(halves[ring] + tall * 0.3).addScaledVector(sides[ring], (x * tall) / Math.max(dome, 0.25)).normalize();
        n.toArray(this.normal.array, i * 3);
        p.multiplyScalar(1 + ground[i] + tall * dome + this.tileWidth * (lit ? -0.02 : 0.02 + 0.05 / (1 + behind / this.tileWidth))).toArray(this.position.array, i * 3);
        this.along.setXYZ(i, (front - behind) / this.tileWidth, (x * halves[ring]) / this.tileWidth, Math.abs(x));
        const { r, g, b } = k < 2 || k > WIDE - 3 ? outline : fill;
        this.color.setXYZ(i, r, g, b);
      });
    });
    this.placeBlocks(rings, dirs, sides, halves, ground, thick, size, front, view);
    this.geometry.setDrawRange(0, (rings.length - 1) * (WIDE - 1) * 6);
    for (const attribute of [this.position, this.normal, this.color, this.along]) attribute.needsUpdate = true;
  }

  /** Each block keeps its place in the ice. Further from view there are fewer, wider ones. */
  private placeBlocks(rings: number[], dirs: Float32Array, sides: THREE.Vector3[], halves: number[], ground: Float32Array, thick: number, size: number, front: number, view: THREE.Vector3) {
    if (!this.blocks) return;
    this.blocks.count = 0;
    const gap = this.tileWidth * 0.3 + size * 0.16;
    const between = gap * 0.8;
    const matrix = new THREE.Matrix4();
    const [foot, up, ahead, across] = Array.from({ length: 4 }, () => new THREE.Vector3());
    const scale = new THREE.Vector3();
    const tint = new THREE.Color();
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
      const slots = Math.max(Math.round((2 * half) / gap / Math.sqrt(sparse)), 1) + 1;
      if (this.blocks.count + slots > BLOCKS) break;
      for (let slot = 0; slot < slots; slot++) {
        const luck = (k: number) => chance((here % 9973) * 57 + slot * 13 + k);
        // The first and last stand in the walls, and reach down to the ground.
        const wall = slot === 0 || slot === slots - 1;
        const x = wall ? (slot ? 0.97 : -0.97) : ((slot + 0.6 * (luck(1) - 0.5)) / (slots - 1)) * 2 - 1;
        const k = Math.round((x + 1) * middle);
        const under = ground[ring * WIDE + k] * (1 - t) + ground[(ring + 1) * WIDE + k] * t;
        const high = thick * Math.min(half / size + 0.1, 1);
        const wide = gap * (0.95 + 0.5 * luck(5)) * Math.sqrt(sparse);
        const tall = wall ? high * (0.95 + 0.3 * luck(2)) : Math.min(gap * BLOCK_TALL * (0.5 + luck(2)), thick);
        foot.copy(up).addScaledVector(sides[ring], x * half).normalize();
        // Blocks on top have tipped a little, this way and that.
        const tip = wall ? 0.06 : 0.5;
        const lean = foot.clone().addScaledVector(ahead, (luck(3) - 0.5) * tip).addScaledVector(sides[ring], (luck(4) - 0.5) * tip).normalize();
        across.copy(ahead).applyAxisAngle(lean, luck(7) * Math.PI).cross(lean).normalize();
        const front = new THREE.Vector3().crossVectors(across, lean);
        matrix.makeBasis(across, lean, front).scale(scale.set(wide, tall, wide * (0.7 + 0.4 * luck(6))));
        matrix.setPosition(foot.multiplyScalar(1 + under + (wall ? 0 : high * 0.75)));
        this.blocks.setColorAt(this.blocks.count, tint.copy(WHITE).lerp(BLUE, luck(8) < (wall ? 0.3 : 0.12) ? 0.6 + 0.4 * luck(9) : 0.15 * luck(9)));
        this.blocks.setMatrixAt(this.blocks.count++, matrix);
      }
    }
    this.blocks.instanceMatrix.needsUpdate = true;
    this.blocks.instanceColor!.needsUpdate = true;
  }
}

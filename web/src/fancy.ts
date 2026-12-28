import * as THREE from "three";
import { bend, bendUniforms } from "./bend";
import { BOULDER, type Climate, FIRST_PATCH, PRIZES, type readPrizes } from "./look";
import { number } from "./params";
import { type Body, HEAD_LENGTH } from "./body";
import { landUniforms, skyMaterial, skyUniforms } from "./materials";

const UP = new THREE.Vector3(0, 1, 0);
const SUN = new THREE.Vector3(1, 0.35, 0.4).normalize();
const { lerp, smoothstep } = THREE.MathUtils;
const SHARDS = number("view", "SHARDS");
/** Lit shaders work in linear light. */
const color = (hex: string) => new THREE.Color(hex).convertSRGBToLinear();

/** The most rocks drawn at once. */
const MOST = 512;

/** What only the fancy skin has: a sky, sunlight, stars, and solid rocks. */
export class Fancy {
  readonly objects: THREE.Object3D[];
  private sun = new THREE.DirectionalLight("#ffffff", 3);
  private fill = new THREE.HemisphereLight("#ffffff", "#ffffff", 1.5);
  private stars: THREE.Points<THREE.BufferGeometry, THREE.PointsMaterial>;
  private rocks: THREE.InstancedMesh[];
  private shards: THREE.InstancedMesh;
  /** How far the glacier has come, and where it was, to turn over the rock it pushes. */
  private travelled = 0;
  private before = new THREE.Vector3();

  constructor(private tileWidth: number, private wild: boolean) {
    const sky = new THREE.Mesh(new THREE.SphereGeometry(10, 32, 16), skyMaterial());
    sky.renderOrder = -2;
    const spots = Array.from({ length: 2500 }, () => new THREE.Vector3().randomDirection().multiplyScalar(40));
    this.stars = new THREE.Points(
      new THREE.BufferGeometry().setFromPoints(spots),
      new THREE.PointsMaterial({ color: "#ffffff", size: 1.5, sizeAttenuation: false, transparent: true, depthWrite: false }),
    );
    this.stars.renderOrder = -1;

    // In hexagon widths.
    this.rocks = PRIZES.slice(0, FIRST_PATCH).map((prize) => {
      // A boulder a little wider than its hexagon, resting in the ground.
      const shape = new THREE.IcosahedronGeometry(BOULDER, 4).translate(0, 0.7 * BOULDER, 0);
      const material = new THREE.MeshStandardMaterial({ color: color(prize.color), roughness: 0.85 });
      return new THREE.InstancedMesh(shape, bend(material, { name: "rock" }), MOST);
    });
    const shard = new THREE.MeshStandardMaterial({ color: color("#4c4a4b"), roughness: 0.9, flatShading: true });
    this.shards = new THREE.InstancedMesh(new THREE.OctahedronGeometry(1), bend(shard, { name: "shards" }), SHARDS);
    this.shards.count = 0;
    this.objects = [sky, this.stars, this.shards, ...this.rocks, this.sun, this.sun.target, this.fill];
  }

  /** Lays the rocks on the ground. `surface` gives its drawn height under each direction. */
  placeRocks(prizes: ReturnType<typeof readPrizes>, surface: (dirs: Float32Array) => Float32Array) {
    const rocks = prizes.filter(({ kind }) => kind < FIRST_PATCH).slice(0, MOST);
    const heights = surface(new Float32Array(rocks.flatMap(({ pos }) => pos.toArray())));
    const matrix = new THREE.Matrix4();
    const turn = new THREE.Quaternion();
    const scale = new THREE.Vector3().setScalar(this.tileWidth);
    for (const mesh of this.rocks) mesh.count = 0;
    rocks.forEach(({ kind, pos }, i) => {
      const mesh = this.rocks[kind];
      turn.setFromUnitVectors(UP, pos);
      mesh.setMatrixAt(mesh.count++, matrix.compose(pos.clone().multiplyScalar(1 + heights[i]), turn, scale));
    });
    for (const mesh of this.rocks) mesh.instanceMatrix.needsUpdate = true;
  }

  /** Broken rock that a glacier shoves aside: heaped along its head, and left beside its body. */
  placeShards(body: Body, pos: THREE.Vector3, size: number, surface: (dirs: Float32Array) => Float32Array) {
    this.shards.count = this.wild ? SHARDS : 0;
    if (!this.shards.count) return;
    this.travelled += this.before.lengthSq() ? this.before.distanceTo(pos) / this.tileWidth : 0;
    this.before.copy(pos);
    const { axis } = body;
    const side = axis.clone().cross(pos);
    const head = size * HEAD_LENGTH;
    const random = (i: number, k: number) => Math.abs(Math.sin(i * 78.233 + k * 37.719) * 43758.5453) % 1;
    const pieces = Array.from({ length: SHARDS }, (_, i) => {
      // Each piece slides back along the edge as the glacier passes, and then begins again.
      const back = ((this.travelled * 0.35 + random(i, 1) * 3) % 3) / 3;
      const out = Math.min(back * 1.6, 1) * size + this.tileWidth * (0.02 + 0.22 * random(i, 2));
      const at = pos.clone().addScaledVector(axis, -back * 1.6 * head + 0.1 * this.tileWidth)
        .addScaledVector(side, i % 2 ? out : -out).normalize();
      return { at, wide: this.tileWidth * (0.04 + 0.11 * random(i, 3) ** 2) * Math.min(back * 12, (1 - back) * 4, 1), turned: random(i, 4) * 6 + back * 9 };
    });
    const heights = surface(new Float32Array(pieces.flatMap(({ at }) => at.toArray())));
    const matrix = new THREE.Matrix4();
    const turn = new THREE.Quaternion();
    pieces.forEach(({ at, wide, turned }, i) => {
      turn.setFromAxisAngle(side, turned);
      const scale = new THREE.Vector3(wide, wide * lerp(0.7, 1.9, random(i, 5)), wide * 0.8);
      this.shards.setMatrixAt(i, matrix.compose(at.multiplyScalar(1 + heights[i] + wide * 0.4), turn, scale));
    });
    this.shards.instanceMatrix.needsUpdate = true;
  }

  /** Sky, sunlight and haze over `at`. `space` goes to 1 as the view leaves the air. */
  light(climate: Climate, at: THREE.Vector3, camera: THREE.Vector3, far: number, space: number) {
    const { heat, sunExpansion } = climate;
    const dry = smoothstep(heat, 0.5, 0.8);
    const cold = smoothstep(0.3 - heat, 0, 0.2);
    const zenith = color("#2466b8").lerp(color("#8a7358"), dry * 0.5).lerp(color("#4a1409"), sunExpansion);
    const horizon = color("#a9cdea").lerp(color("#e0bd8c"), dry * 0.8)
      .lerp(color("#dce8f0"), cold * 0.6).lerp(color("#e8602c"), sunExpansion);
    const sunColor = color("#fff1dc").lerp(color("#ff6a3a"), sunExpansion);

    // The sun keeps its direction as we travel, but stays a little above the horizon.
    const level = SUN.clone().projectOnPlane(at).normalize();
    this.sun.target.position.copy(at);
    // Lower in the wild skin, so that light rakes across dunes and crags.
    this.sun.position.copy(at).multiplyScalar(this.wild ? 1.4 : 1.55).add(level);
    this.sun.color.copy(sunColor);
    this.sun.intensity = (2.6 + 1.6 * heat) * (this.wild ? 1.35 : 1);
    this.fill.position.copy(at);
    this.fill.color.copy(horizon).lerp(color("#ffffff"), this.wild ? 0.1 : 0.4);
    this.fill.intensity = this.wild ? 1.05 : 1.5;
    this.fill.groundColor.copy(horizon).multiplyScalar(0.35);

    const dark = color("#03050a");
    skyUniforms.up.value.copy(at);
    skyUniforms.sunAt.value.copy(level).addScaledVector(at, 0.24).normalize();
    skyUniforms.sunColor.value.copy(sunColor);
    skyUniforms.sunSize.value = 0.035 + 0.02 * heat + 0.4 * sunExpansion;
    skyUniforms.zenith.value.copy(zenith).lerp(dark, space);
    skyUniforms.horizon.value.copy(horizon).lerp(dark, space);
    this.stars.material.opacity = space;
    this.stars.position.copy(camera);

    bendUniforms.hazeColor.value.copy(horizon);
    bendUniforms.hazeDensity.value = ((this.wild ? 0.27 : 0.45) / far) * (1 - space);
    landUniforms.skyColor.value.copy(horizon).lerp(dark, space);
  }
}

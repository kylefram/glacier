import * as THREE from "three";
import { bend, bendUniforms } from "./bend";
import type { Board } from "./board";
import { type Climate, PICKUPS, seaLevel } from "./look";
import { landUniforms, RELIEF, skyMaterial, skyUniforms } from "./materials";

const UP = new THREE.Vector3(0, 1, 0);
const SUN = new THREE.Vector3(1, 0.35, 0.4).normalize();
const { smoothstep } = THREE.MathUtils;
/** Lit shaders work in linear light. */
const color = (hex: string) => new THREE.Color(hex).convertSRGBToLinear();

/** What only the fancy skin has: a sky, sunlight, stars, and solid drops with beams of light. */
export class Fancy {
  readonly objects: THREE.Object3D[];
  private sun = new THREE.DirectionalLight("#ffffff", 3);
  private fill = new THREE.HemisphereLight("#ffffff", "#ffffff", 1.5);
  private stars: THREE.Points<THREE.BufferGeometry, THREE.PointsMaterial>;
  private drops: THREE.InstancedMesh[];

  constructor(private board: Board, private tileWidth: number) {
    const sky = new THREE.Mesh(new THREE.SphereGeometry(10, 32, 16), skyMaterial());
    sky.renderOrder = -2;
    const spots = Array.from({ length: 2500 }, () => new THREE.Vector3().randomDirection().multiplyScalar(40));
    this.stars = new THREE.Points(
      new THREE.BufferGeometry().setFromPoints(spots),
      new THREE.PointsMaterial({ color: "#ffffff", size: 1.5, sizeAttenuation: false, transparent: true, depthWrite: false }),
    );
    this.stars.renderOrder = -1;

    // In hexagon widths.
    const shapes = [
      new THREE.IcosahedronGeometry(0.2, 1).translate(0, 0.24, 0),
      new THREE.DodecahedronGeometry(0.24).translate(0, 0.16, 0),
      new THREE.CylinderGeometry(0.22, 0.22, 3.2, 24, 1, true).translate(0, 1.6, 0),
      new THREE.CylinderGeometry(0.25, 0.25, 2.4, 24, 1, true).translate(0, 1.2, 0),
      new THREE.OctahedronGeometry(0.24).scale(0.8, 1.4, 0.8).translate(0, 0.32, 0),
    ];
    this.drops = shapes.map((shape, kind) => {
      const tint = color(PICKUPS[kind].color);
      const isLight = shape instanceof THREE.CylinderGeometry;
      if (isLight) {
        // Bright at the ground and clear at the top.
        const { position } = shape.attributes;
        const fade = Array.from({ length: position.count }, (_, i) => [1, 1, 1, position.getY(i) < 0.01 ? 1 : 0]);
        shape.setAttribute("color", new THREE.Float32BufferAttribute(fade.flat(), 4));
      }
      const material = isLight
        ? new THREE.MeshBasicMaterial({
            color: tint, vertexColors: true, transparent: true, opacity: 0.55, side: THREE.DoubleSide, depthWrite: false,
          })
        : new THREE.MeshStandardMaterial({ color: tint, emissive: tint, emissiveIntensity: 0.25, roughness: 0.5, flatShading: true });
      return new THREE.InstancedMesh(shape, bend(material, { name: "drop" }), board.pickups.length);
    });
    this.objects = [sky, this.stars, ...this.drops, this.sun, this.sun.target, this.fill];
  }

  /** Stands the drops on the ground. `surface` gives its drawn height under each direction. */
  placeDrops(surface: (dirs: Float32Array) => Float32Array) {
    const { pickups } = this.board;
    const heights = surface(new Float32Array(pickups.flatMap(({ pos }) => pos.toArray())));
    const matrix = new THREE.Matrix4();
    const turn = new THREE.Quaternion();
    const scale = new THREE.Vector3();
    for (const mesh of this.drops) mesh.count = 0;
    pickups.forEach(({ kind, size, pos }, i) => {
      const mesh = this.drops[kind];
      turn.setFromUnitVectors(UP, pos);
      scale.setScalar(this.tileWidth * Math.sqrt(size));
      mesh.setMatrixAt(mesh.count++, matrix.compose(pos.clone().multiplyScalar(1 + heights[i]), turn, scale));
    });
    for (const mesh of this.drops) mesh.instanceMatrix.needsUpdate = true;
  }

  /** Sky, sunlight and haze over `at`. `space` goes to 1 as the view leaves the air. */
  light(climate: Climate, at: THREE.Vector3, camera: THREE.Vector3, far: number, space: number) {
    const { heat, water, volcanism, sunExpansion } = climate;
    const dry = smoothstep(heat, 0.4, 0.55) * (1 - water);
    const cold = smoothstep(0.3 - heat, 0, 0.2);
    const zenith = color("#0d1420").lerp(color("#2466b8"), water).lerp(color("#8a7358"), dry * 0.6)
      .lerp(color("#3d2a28"), volcanism * 0.75).lerp(color("#4a1409"), sunExpansion);
    const horizon = color("#6b625c").lerp(color("#a9cdea"), water).lerp(color("#e0bd8c"), dry)
      .lerp(color("#dce8f0"), cold * water * 0.6).lerp(color("#a65f42"), volcanism * 0.75).lerp(color("#e8602c"), sunExpansion);
    const sunColor = color("#fff1dc").lerp(color("#ff6a3a"), sunExpansion);

    // The sun keeps its direction as we travel, but stays a little above the horizon.
    const level = SUN.clone().projectOnPlane(at).normalize();
    this.sun.target.position.copy(at);
    this.sun.position.copy(at).multiplyScalar(1.55).add(level);
    this.sun.color.copy(sunColor);
    this.sun.intensity = 2.6 + 1.6 * heat;
    this.fill.position.copy(at);
    this.fill.color.copy(horizon).lerp(color("#ffffff"), 0.4);
    this.fill.groundColor.copy(horizon).multiplyScalar(0.35);

    const dark = color("#03050a");
    skyUniforms.up.value.copy(at);
    skyUniforms.sunAt.value.copy(level).addScaledVector(at, 0.24).normalize();
    skyUniforms.sunColor.value.copy(sunColor);
    skyUniforms.sunSize.value = 0.035 + 0.02 * heat + 0.4 * sunExpansion;
    skyUniforms.zenith.value.copy(zenith).lerp(dark, space);
    skyUniforms.horizon.value.copy(horizon).lerp(dark, space);
    this.stars.material.opacity = Math.max(space, (1 - water) * 0.5);
    this.stars.position.copy(camera);

    bendUniforms.hazeColor.value.copy(horizon);
    bendUniforms.hazeDensity.value = ((0.45 + 0.25 * volcanism) / far) * (1 - space);
    Object.entries(climate).forEach(([name, value]) => (landUniforms[name as keyof Climate].value = value));
    landUniforms.sea.value = seaLevel(climate);
    landUniforms.skyColor.value.copy(horizon).lerp(dark, space);
  }
}

/** Drawn height of the ground, or of the sea where that is higher. */
export const drawnHeights = (heights: Float32Array, climate: Climate) => {
  const sea = seaLevel(climate);
  return heights.map((h) => Math.max(h, sea) * RELIEF);
};

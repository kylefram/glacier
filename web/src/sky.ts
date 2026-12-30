import * as THREE from "three";
import { bendUniforms } from "./bend";
import { type Climate, linear } from "./look";
import { landUniforms, skyMaterial, skyUniforms } from "./materials";

const SUN = new THREE.Vector3(1, 0.35, 0.4).normalize();
const { smoothstep } = THREE.MathUtils;
const color = (hex: string) => linear(new THREE.Color(hex));

/** The sky, sunlight and stars. */
export class Sky {
  readonly objects: THREE.Object3D[];
  private sun = new THREE.DirectionalLight("#ffffff", 3);
  /** The colour of this planet's sun. */
  sunlight = "#ffffff";
  private fill = new THREE.HemisphereLight("#ffffff", "#ffffff", 1.5);
  private stars: THREE.Points<THREE.BufferGeometry, THREE.PointsMaterial>;

  constructor() {
    const sky = new THREE.Mesh(new THREE.SphereGeometry(10, 32, 16), skyMaterial());
    sky.renderOrder = -2;
    const spots = Array.from({ length: 2500 }, () => new THREE.Vector3().randomDirection().multiplyScalar(40));
    this.stars = new THREE.Points(
      new THREE.BufferGeometry().setFromPoints(spots),
      new THREE.PointsMaterial({ color: "#ffffff", size: 1.5, sizeAttenuation: false, transparent: true, depthWrite: false }),
    );
    this.stars.renderOrder = -1;

    this.objects = [sky, this.stars, this.sun, this.sun.target, this.fill];
  }

  /** Sky, sunlight and haze over `at`. `space` goes to 1 as the view leaves the air. */
  light(climate: Climate, at: THREE.Vector3, camera: THREE.Vector3, far: number, space: number) {
    const { heat, swelling } = climate;
    const dry = smoothstep(heat, 0.5, 0.8);
    const cold = smoothstep(0.3 - heat, 0, 0.2);
    const zenith = color("#2466b8").lerp(color("#8a7358"), dry * 0.5).lerp(color("#4a1409"), swelling);
    const horizon = color("#a9cdea").lerp(color("#e0bd8c"), dry * 0.8)
      .lerp(color("#dce8f0"), cold * 0.6).lerp(color("#e8602c"), swelling);
    const sunColor = color("#fff1dc").lerp(color(this.sunlight), 0.4).lerp(color("#ff6a3a"), swelling);

    // The sun keeps its direction as we travel, but stays a little above the horizon.
    const level = SUN.clone().projectOnPlane(at).normalize();
    this.sun.target.position.copy(at);
    // Low, so that light rakes across the hills.
    this.sun.position.copy(at).multiplyScalar(1.45).add(level);
    this.sun.color.copy(sunColor);
    this.sun.intensity = 3 + 0.8 * heat;
    this.fill.position.copy(at);
    this.fill.color.copy(horizon).lerp(color("#ffffff"), 0.3);
    this.fill.intensity = 1.4;
    this.fill.groundColor.copy(horizon).multiplyScalar(0.35);

    const dark = color("#03050a");
    skyUniforms.up.value.copy(at);
    skyUniforms.sunAt.value.copy(level).addScaledVector(at, 0.24).normalize();
    skyUniforms.sunColor.value.copy(sunColor);
    skyUniforms.sunSize.value = 0.035 + 0.02 * heat + 0.4 * swelling;
    skyUniforms.zenith.value.copy(zenith).lerp(dark, space);
    skyUniforms.horizon.value.copy(horizon).lerp(dark, space);
    this.stars.material.opacity = space;
    this.stars.position.copy(camera);

    bendUniforms.hazeColor.value.copy(horizon);
    bendUniforms.hazeDensity.value = (0.25 / far) * (1 - space);
    landUniforms.skyColor.value.copy(horizon).lerp(dark, space);
  }
}

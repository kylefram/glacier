import * as THREE from "three";
import { bendUniforms } from "./bend";
import { type Climate, linear } from "./look";
import { landUniforms, skyMaterial, skyUniforms } from "./materials";

/** Milliseconds that the sun takes once around the sky. It never sets, as one has to see where to go. */
const DAY = 180_000;
const SUN = new THREE.Vector3(1, 0.35, 0.4).normalize();
const { smoothstep } = THREE.MathUtils;
const color = (hex: string) => linear(new THREE.Color(hex));

/** The sky, sunlight and stars. */
export class Sky {
  readonly objects: THREE.Object3D[];
  private sun = new THREE.DirectionalLight("#ffffff", 2.5);
  /** How much of the life of the sun is over. */
  age = 0;
  private fill = new THREE.HemisphereLight("#ffffff", "#ffffff", 1.05);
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
    const zenith = color("#173967").lerp(color("#76533e"), dry * 0.5).lerp(color("#421408"), swelling);
    const horizon = color("#7da9d2").lerp(color("#d49b68"), dry * 0.8)
      .lerp(color("#9dbbd8"), cold * 0.6).lerp(color("#e8602c"), swelling);
    // White when new and orange at the end, as sunColor() in worlds.ts has it. Its light changes less, to keep colours apart.
    const sunColor = color("#ffffff").lerp(color("#ff7a14"), this.age).lerp(color("#ff6a3a"), swelling);

    // The sun goes around us, low on one side and high on the other. Only a picture: the rules know nothing of it.
    const turned = ((Date.now() % DAY) / DAY) * 2 * Math.PI;
    const level = SUN.clone().projectOnPlane(at).normalize().applyAxisAngle(at, turned);
    const high = 0.5 - 0.38 * Math.cos(turned);
    this.sun.target.position.copy(at);
    // Never so high that hills lose their shade.
    this.sun.position.copy(at).multiplyScalar(1 + THREE.MathUtils.clamp(high, 0.3, 0.7)).add(level);
    this.sun.color.set("#fff1dc").lerp(sunColor, 0.4);
    this.sun.intensity = 2.5 + 0.65 * heat;
    this.fill.position.copy(at);
    this.fill.color.copy(horizon).lerp(color("#ffffff"), 0.3);
    this.fill.intensity = 1.05;
    this.fill.groundColor.copy(horizon).multiplyScalar(0.22);

    const dark = color("#03050a");
    skyUniforms.up.value.copy(at);
    skyUniforms.sunAt.value.copy(level).addScaledVector(at, high).normalize();
    // The sky draws it far brighter than white, which would wash the orange out.
    skyUniforms.sunColor.value.copy(sunColor).multiplyScalar(1 - 0.7 * this.age);
    skyUniforms.sunSize.value = 0.035 + 0.02 * heat + 0.4 * swelling;
    skyUniforms.zenith.value.copy(zenith).lerp(dark, space);
    skyUniforms.horizon.value.copy(horizon).lerp(dark, space);
    this.stars.material.opacity = space;
    this.stars.position.copy(camera);

    bendUniforms.hazeColor.value.copy(horizon);
    bendUniforms.hazeDensity.value = (0.16 / far) * (1 - space);
    landUniforms.skyColor.value.copy(horizon).lerp(dark, space);
  }
}

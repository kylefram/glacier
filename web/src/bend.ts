// Draws the planet as if it were far larger, so the land stretches away nearly flat to a distant
// horizon. Distances and bearings from the glacier stay true; only the curvature changes. The
// rules, and every position handed to the scene, still use the real unit sphere.
import * as THREE from "three";

export const bendUniforms = {
  /** The glacier's position: land here is drawn exactly where it is. */
  bendAt: { value: new THREE.Vector3(0, 1, 0) },
  /** Radius the planet appears to have. 1 draws the true globe. */
  bendRadius: { value: 1 },
  hazeColor: { value: new THREE.Color() },
  hazeDensity: { value: 0 },
};

const VERTEX = /* glsl */ `
uniform vec3 bendAt;
uniform float bendRadius;
varying float vFar;
vec3 bendPoint(vec3 at) {
  float r = length(at);
  vec3 d = at / r;
  float c = dot(d, bendAt);
  vec3 side = d - bendAt * c;
  float s = length(side);
  float phi = atan(s, c) / bendRadius;
  float drop = 2.0 * pow(sin(phi * 0.5), 2.0); // 1 - cos, without losing precision
  vec3 out_ = s > 1e-6 ? side / s : vec3(0.0);
  return bendAt * (1.0 + (r - 1.0) * (1.0 - drop) - bendRadius * drop) + out_ * (bendRadius + r - 1.0) * sin(phi);
}
vec3 bendNormal(vec3 n, vec3 d) {
  float c = dot(d, bendAt);
  vec3 side = d - bendAt * c;
  float s = length(side);
  if (s < 1e-6) return n;
  vec3 u = side / s;
  float phi = atan(s, c) / bendRadius;
  vec3 along = u * c - bendAt * s;
  float up = dot(n, d), tilt = dot(n, along);
  return n - d * up - along * tilt
    + (bendAt * cos(phi) + u * sin(phi)) * up + (u * cos(phi) - bendAt * sin(phi)) * tilt;
}
`;

const PROJECT = /* glsl */ `
vec4 bent = vec4(transformed, 1.0);
#ifdef USE_INSTANCING
  bent = instanceMatrix * bent;
#endif
bent = modelMatrix * bent;
bent.xyz = bendPoint(bent.xyz);
vec4 mvPosition = viewMatrix * bent;
vFar = length(mvPosition.xyz);
gl_Position = projectionMatrix * mvPosition;
`;

const HAZE = /* glsl */ `
float haze = 1.0 - exp(-pow(vFar * hazeDensity, 2.0));
#ifdef HAZE_FADES
  diffuseColor.a *= 1.0 - haze;
#else
  outgoingLight = mix(outgoingLight, hazeColor, haze);
#endif
#include <opaque_fragment>
`;

interface Extra {
  name: string;
  uniforms?: Record<string, THREE.IUniform>;
  /** Replacements for "#include <...>" lines, keyed by the name inside the brackets. */
  vertex?: Record<string, string>;
  fragment?: Record<string, string>;
}

/** Makes a material follow the bent world and fade into the haze. */
export function bend<M extends THREE.Material>(material: M, extra: Extra = { name: "" }): M {
  if (material.transparent) material.defines = { ...material.defines, HAZE_FADES: "" };
  material.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, bendUniforms, extra.uniforms);
    const swap = (source: string, parts: Record<string, string>) =>
      Object.entries(parts).reduce((s, [chunk, code]) => s.replace(`#include <${chunk}>`, code), source);
    // Extras first: they may add to the project_vertex chunk rather than replace it.
    shader.vertexShader = swap(swap(shader.vertexShader, extra.vertex ?? {}), {
      common: `#include <common>\n${VERTEX}`,
      project_vertex: PROJECT,
    });
    shader.fragmentShader = swap(swap(shader.fragmentShader, extra.fragment ?? {}), {
      common: "#include <common>\nuniform vec3 hazeColor;\nuniform float hazeDensity;\nvarying float vFar;",
      opaque_fragment: HAZE,
    });
  };
  material.customProgramCacheKey = () => `bend ${extra.name}`;
  return material;
}

/** Where a direction on the planet, at a height above its surface, is drawn. */
export function bendPoint(dir: THREE.Vector3, height: number): THREE.Vector3 {
  const at = bendUniforms.bendAt.value;
  const radius = bendUniforms.bendRadius.value;
  const phi = dir.angleTo(at) / radius;
  const side = dir.clone().projectOnPlane(at).normalize();
  return at.clone().multiplyScalar(1 - radius)
    .addScaledVector(at, (radius + height) * Math.cos(phi))
    .addScaledVector(side, (radius + height) * Math.sin(phi));
}

/** The planet direction under a ray, or undefined if it meets the sky. `height` gives the drawn
 *  height of the ground at a direction. */
export function pick(ray: THREE.Ray, height: (dir: THREE.Vector3) => number): THREE.Vector3 | undefined {
  const at = bendUniforms.bendAt.value;
  const radius = bendUniforms.bendRadius.value;
  const centre = at.clone().multiplyScalar(1 - radius);
  let found: THREE.Vector3 | undefined;
  // Hills shift what is under the pointer, so aim again at the height found there.
  for (let tries = 0, up = 0; tries < 4; tries++) {
    const from = ray.intersectSphere(new THREE.Sphere(centre, radius + up), new THREE.Vector3())?.sub(centre);
    if (!from) return found;
    const angle = from.angleTo(at) * radius;
    if (angle > Math.PI) return undefined; // past the far side of the planet
    const side = from.projectOnPlane(at).normalize();
    found = at.clone().multiplyScalar(Math.cos(angle)).addScaledVector(side, Math.sin(angle)).normalize();
    up = height(found);
  }
  return found;
}

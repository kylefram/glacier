import * as THREE from "three";
import { bend } from "./bend";
import { cover, COVERS, FROST, FROSTED, HIGH, LEVEL_HEIGHT, LEVELS, linear as light, LOW, PATH } from "./look";
import { number } from "./params";
export const RELIEF = number("view", "RELIEF");

const rgb = ({ r, g, b }: THREE.Color) => `vec3(${r.toFixed(4)}, ${g.toFixed(4)}, ${b.toFixed(4)})`;
const linear = (hex: string) => rgb(light(new THREE.Color(hex)));

const NOISE = /* glsl */ `
float hash(vec3 p) {
  p = fract(p * 0.3183099 + 0.1);
  p *= 17.0;
  return fract(p.x * p.y * p.z * (p.x + p.y + p.z));
}
float noise(vec3 x) {
  vec3 i = floor(x), f = fract(x);
  f = f * f * (3.0 - 2.0 * f);
  return mix(mix(mix(hash(i), hash(i + vec3(1, 0, 0)), f.x),
                 mix(hash(i + vec3(0, 1, 0)), hash(i + vec3(1, 1, 0)), f.x), f.y),
             mix(mix(hash(i + vec3(0, 0, 1)), hash(i + vec3(1, 0, 1)), f.x),
                 mix(hash(i + vec3(0, 1, 1)), hash(i + vec3(1, 1, 1)), f.x), f.y), f.z);
}
float layered(vec3 x) {
  return noise(x) * 0.5 + noise(x * 2.03) * 0.25 + noise(x * 4.1) * 0.15 + noise(x * 8.2) * 0.1;
}
`;

const ROUGH = /* glsl */ `
// Tilts a normal as if the surface were raised by \`height\`.
vec3 rough(vec3 n, float height) {
  vec3 dx = dFdx(-vViewPosition), dy = dFdy(-vViewPosition);
  vec3 rx = cross(dy, n), ry = cross(n, dx);
  float det = dot(dx, rx);
  return normalize(abs(det) * n - sign(det) * (dFdx(height) * rx + dFdy(height) * ry));
}
`;

/** Uniforms the scene keeps up to date for the land and glacier. */
export const landUniforms = {
  time: { value: 0 },
  skyColor: { value: new THREE.Color() },
  /** How far out the view is; fine detail fades as it grows. */
  viewScale: { value: 1 },
  tileWidth: { value: 1 },
  /** 1 on the map, which shows level lines instead of hexagons. */
  contours: { value: 0 },
  /** One pixel per hexagon, as in Board.data. */
  tiles: { value: null as THREE.DataTexture | null },
  // What it takes to find the hexagon at a direction. See Grid::around in tiles.rs.
  gridTiles: { value: null as THREE.DataTexture | null },
  gridWeights: { value: null as THREE.DataTexture | null },
  gridSteps: { value: 1 },
  pentagons: { value: [] as THREE.Vector3[] },
};

/** locate() is Grid::around from the Rust crate: the three hexagons around a direction. */
const LOCATE = /* glsl */ `
uniform highp sampler2D tiles, gridTiles, gridWeights;
uniform int gridSteps;
uniform vec3 pentagons[12];
uniform float tileWidth;
vec4 near[3];  // each hexagon's pixel in \`tiles\`
int ids[3];    // and its number
vec3 share;    // how close each one is; adds up to 1
void fetch(int slot, int point) {
  int tile = int(texelFetch(gridTiles, ivec2(point & 1023, point >> 10), 0).r);
  ids[slot] = tile;
  near[slot] = texelFetch(tiles, ivec2(tile & 1023, tile >> 10), 0);
}
void locate(vec3 dir) {
  int pentagon = 0;
  float most = -2.0;
  for (int i = 0; i < 12; i++) {
    float near_ = dot(pentagons[i], dir);
    if (near_ > most) { most = near_; pentagon = i; }
  }
  int face = 0;
  vec3 w = vec3(1.0, 0.0, 0.0);
  float least = -1e9;
  for (int f = pentagon * 5; f < pentagon * 5 + 5; f++) {
    vec3 v = texelFetch(gridWeights, ivec2(0, f), 0).xyz * dir.x
           + texelFetch(gridWeights, ivec2(1, f), 0).xyz * dir.y
           + texelFetch(gridWeights, ivec2(2, f), 0).xyz * dir.z;
    float low = min(v.x, min(v.y, v.z));
    if (low > least) { least = low; face = f; w = v; }
  }
  w = max(w, 0.0);
  w *= float(gridSteps) / (w.x + w.y + w.z);
  int i = min(int(w.x), gridSteps - 1);
  int j = min(int(w.y), gridSteps - 1 - i);
  float s = w.x - float(i), t = w.y - float(j);
  int base = face * (gridSteps + 1) * (gridSteps + 2) / 2;
  int row = base + i * (2 * gridSteps + 3 - i) / 2 + j;
  int above = base + (i + 1) * (2 * gridSteps + 2 - i) / 2 + j;
  fetch(1, above);
  fetch(2, row + 1);
  if (s + t <= 1.0 || i + j + 1 >= gridSteps) {
    fetch(0, row);
    share = vec3(max(1.0 - s - t, 0.0), s, t);
  } else {
    fetch(0, above + 1);
    share = vec3(s + t - 1.0, 1.0 - t, 1.0 - s);
  }
}
float blendedHeight() { return dot(share, vec3(near[0].a, near[1].a, near[2].a)); }
`;

const LAND_VERTEX = /* glsl */ `
uniform float viewScale;
varying vec3 vDir;
${LOCATE}
float spacing;
/** Turns a point of the disc into a direction: evenly spaced near the view, then ever wider. */
vec3 wrap(vec3 disc) {
  float scale = 0.3 * viewScale, grow = log(3.14159 / scale + 1.0);
  float angle = scale * (exp(disc.z * grow) - 1.0);
  spacing = (angle + scale) * 0.025;
  vec3 a = normalize(cross(bendAt, abs(bendAt.y) < 0.9 ? vec3(0, 1, 0) : vec3(1, 0, 0)));
  vec3 b = cross(bendAt, a);
  return normalize(bendAt * cos(angle) + (a * disc.x + b * disc.y) * sin(angle));
}
float heightAt(vec3 dir) { locate(normalize(dir)); return blendedHeight() * ${RELIEF}; }`;

const LAND_FRAGMENT = /* glsl */ `
varying vec3 vDir;
uniform vec3 lows[${COVERS.length}], highs[${COVERS.length}];
${LOCATE}
vec4 here;
vec3 coverColor(vec4 tile) {
  int kind = int(tile.r + 0.5);
  vec3 c = mix(lows[kind], highs[kind], min(mod(tile.g, ${FROSTED.toFixed(1)}) / ${LEVELS.toFixed(1)}, 1.0));
  return tile.g < ${FROSTED.toFixed(1)} ? c : mix(c, highs[${cover("snow")}], ${FROST.toFixed(2)});
}
uniform float contours;
/** How strongly a map's level line shows here: one between each two levels, every fifth heavier. */
float levelLine() {
  float level = blendedHeight() / ${LEVEL_HEIGHT} + 0.5;
  float across = max(fwidth(level), 1e-4);
  float line = 1.0 - smoothstep(0.6, 1.4, abs(level - round(level)) / across);
  float fifth = 1.0 - smoothstep(1.2, 2.2, abs(level - round(level / 5.0) * 5.0) / across);
  // Where lines would run together, only the heavy ones stay.
  return contours * max(line * 0.5 * (1.0 - smoothstep(0.2, 0.45, across)), fifth * 0.85 * (1.0 - smoothstep(0.8, 1.6, across)));
}
bool isCover(vec4 tile, int kind) { return int(tile.r + 0.5) == kind; }
/** Finds this pixel's hexagon. Returns 1 on the line around it; lines too small to see fade out. */
float findHexagon(vec3 dir) {
  locate(dir);
  float most = max(share.x, max(share.y, share.z));
  int own = most == share.x ? 0 : most == share.y ? 1 : 2;
  here = near[own];
  float next = -1.0;
  for (int k = 0; k < 3; k++) {
    if (k != own) next = max(next, share[k]);
  }
  float rim = 1.0 - (most - next);
  float pixel = length(fwidth(dir)) / tileWidth * 1.6;
  return smoothstep(0.92 - pixel, 0.92 + pixel, rim) * (1.0 - smoothstep(0.12, 0.35, pixel));
}`;

/** One clear colour for each hexagon, shaped by light alone. */
export function landMaterial(): THREE.Material {
  return bend(new THREE.MeshStandardMaterial({ roughness: 0.95 }), {
    name: "land",
    uniforms: { ...landUniforms, lows: { value: LOW.map(light) }, highs: { value: HIGH.map(light) } },
    vertex: {
      common: `#include <common>\nvarying vec3 vUp;\nvarying float vHollow;\n${LAND_VERTEX}`,
      beginnormal_vertex: "vec3 objectNormal = vec3(0.0, 1.0, 0.0);", // replaced below
      begin_vertex: /* glsl */ `
        vDir = wrap(position);
        // Slopes, from the height a little way off in two directions.
        vec3 east = normalize(cross(vDir, abs(vDir.y) < 0.9 ? vec3(0, 1, 0) : vec3(1, 0, 0)));
        vec3 north = cross(vDir, east);
        float off = max(0.6 * tileWidth, spacing);
        float e = heightAt(vDir + east * off), w = heightAt(vDir - east * off);
        float n = heightAt(vDir + north * off), s = heightAt(vDir - north * off);
        vec3 slope = normalize(vDir - (east * (e - w) + north * (n - s)) / (2.0 * off));
        float height = heightAt(vDir);
        vHollow = ((e + w + n + s) * 0.25 - height) / tileWidth;
        vec3 transformed = vDir * (1.0 + height);`,
      project_vertex: /* glsl */ `
        vNormal = normalize((viewMatrix * vec4(bendNormal(slope, vDir), 0.0)).xyz);
        vUp = normalize((viewMatrix * vec4(bendNormal(vDir, vDir), 0.0)).xyz);
        #include <project_vertex>`,
    },
    fragment: {
      common: `#include <common>
        uniform float time, viewScale;
        uniform vec3 skyColor;
        varying vec3 vUp;
        varying float vHollow;
        float wet, lava, close;
        ${LAND_FRAGMENT}
        ${NOISE}`,
      normal_pars_fragment: `#include <normal_pars_fragment>\n${ROUGH}`,
      color_fragment: /* glsl */ `
        vec3 dir = normalize(vDir);
        float line = findHexagon(dir);
        // In hexagon widths, so patterns keep their size whatever the size of the planet.
        vec3 p = dir / tileWidth;
        // Fine detail fades with distance, where it would only shimmer.
        close = (1.0 - smoothstep(0.7, 2.6, vFar / viewScale)) * (1.0 - smoothstep(0.15, 0.6, viewScale));
        vec3 c = coverColor(here);
        wet = isCover(here, ${cover("sea")}) || isCover(here, ${cover("deep sea")}) || isCover(here, ${cover("river")}) ? 1.0 : 0.0;
        lava = isCover(here, ${cover("magma")}) ? mix(0.7, smoothstep(0.34, 0.6, layered(p * 0.9 + time * 0.05)), close) : 0.0;
        int own = share.x >= max(share.y, share.z) ? ids[0] : share.y >= share.z ? ids[1] : ids[2];
        // Neighbours differ a little, so that wide plains do not look flat.
        c *= 1.0 + (1.0 - wet) * 0.1 * (hash(vec3(float(own % 971), 1.0, 2.0)) - 0.5);
        if (isCover(here, ${cover("forest")})) c *= mix(1.0, 0.6 + 0.8 * noise(p * 7.0), close);
        if (isCover(here, ${cover("farm")})) {
          vec3 rows = own % 2 == 0 ? vec3(18.0, 0.0, 9.0) : vec3(0.0, 9.0, -18.0);
          c *= mix(1.0, 0.9 + 0.16 * sin(dot(p, rows)), close);
        }
        float steep = 1.0 - clamp(dot(normalize(vNormal), vUp), 0.0, 1.0);
        c *= 1.0 - 0.45 * smoothstep(0.02, 0.35, steep) * (1.0 - wet);
        // Hollows lie in shade and crests catch the light, as they would under an open sky.
        c *= clamp(1.0 - 1.2 * vHollow, 0.6, 1.3);
        c *= (1.0 - (wet > 0.0 ? 0.06 : 0.16) * line * (1.0 - contours)) * (1.0 - levelLine());
        diffuseColor.rgb = mix(c, ${rgb(light(PATH))}, here.b * 0.8);`,
      roughnessmap_fragment: "#include <roughnessmap_fragment>\nroughnessFactor = mix(roughnessFactor, 0.45, wet);",
      normal_fragment_maps: /* glsl */ `
        float waves = (noise(p * 5.0 + time * 0.5) + noise(p * 8.0 - time * 0.7)) * 0.0035 * tileWidth * close;
        // Young rock has flat faces and hard edges.
        float young = isCover(here, ${cover("basalt")}) || isCover(here, ${cover("magma")}) ? 0.85 : 0.0;
        vec3 cut = normalize(mix(normal, normalize(cross(dFdx(vViewPosition), dFdy(vViewPosition))), young));
        normal = normalize(mix(cut, rough(vUp, waves), wet));`,
      emissivemap_fragment: `#include <emissivemap_fragment>
        totalEmissiveRadiance += ${linear("#ff4a10")} * (lava > 0.0 ? 0.3 + 1.3 * lava : 0.0) + ${rgb(light(PATH))} * here.b * 0.25;`,
      opaque_fragment: /* glsl */ `
        // Water mirrors more sky at a shallow angle.
        float mirror = pow(1.0 - clamp(dot(normal, normalize(vViewPosition)), 0.0, 1.0), 3.0);
        outgoingLight = mix(outgoingLight, skyColor, wet * mirror * 0.6);
        #include <opaque_fragment>`,
    },
  });
}

/** The glacier itself: cracked ice. */
export function bodyMaterial(): THREE.Material {
  return bend(new THREE.MeshStandardMaterial({ roughness: 0.25, flatShading: true }), {
    name: "body",
    uniforms: landUniforms,
    vertex: {
      common: "#include <common>\nattribute vec2 along;\nvarying vec2 vAlong;",
      begin_vertex: "#include <begin_vertex>\nvAlong = along;",
    },
    fragment: {
      common: "#include <common>\nuniform float tileWidth;\nuniform vec3 skyColor;\nvarying vec2 vAlong;\nfloat relief, deep;",
      normal_pars_fragment: `#include <normal_pars_fragment>\n${NOISE}${ROUGH}`,
      color_fragment: /* glsl */ `
        // vAlong is hexagons behind the tip and across, so the pattern travels with the body.
        // Crevasses run across the flow, curved by the faster middle.
        float bow = vAlong.x + vAlong.y * vAlong.y * 0.25;
        float cracks = abs(noise(vec3(bow * 3.2, vAlong.y * 0.9, 3.0)) - 0.5) * 2.0;
        float crack = 1.0 - smoothstep(0.0, 0.12, cracks);
        float grain = layered(vec3(vAlong * 9.0, 0.0));
        // Old, dense, blue ice, split into blocks.
        float block = abs(noise(vec3(bow * 1.5, vAlong.y * 2.2, 8.0)) - 0.5) * 2.0;
        crack = max(crack, 1.0 - smoothstep(0.0, 0.16, block));
        float old = noise(vec3(bow * 0.7, vAlong.y * 1.4, 21.0));
        vec3 iceColor = mix(${linear("#3f9fdc")}, ${linear("#d9f1fc")}, clamp(old * 0.7 + grain * 0.6 - 0.2, 0.0, 1.0));
        iceColor = mix(iceColor, ${linear("#04345f")}, crack * 0.85);
        deep = crack + 0.25 * (1.0 - old);
        diffuseColor.rgb = iceColor;
        relief = (grain * 0.007 - crack * 0.004) * tileWidth;`,
      roughnessmap_fragment: "#include <roughnessmap_fragment>\nroughnessFactor = 0.45;",
      normal_fragment_maps: "normal = rough(normal, relief);",
      emissivemap_fragment: `#include <emissivemap_fragment>
        totalEmissiveRadiance += vec3(0.0, 0.16, 0.34) * deep;`,
      opaque_fragment: /* glsl */ `
        float mirror = pow(1.0 - clamp(dot(normal, normalize(vViewPosition)), 0.0, 1.0), 3.0);
        outgoingLight = mix(outgoingLight, skyColor, mirror * 0.25);
        #include <opaque_fragment>`,
    },
  });
}

export const skyUniforms = {
  up: { value: new THREE.Vector3(0, 1, 0) },
  sunAt: { value: new THREE.Vector3(1, 0, 0) },
  sunColor: { value: new THREE.Color() },
  sunSize: { value: 0.04 },
  zenith: { value: new THREE.Color() },
  horizon: { value: new THREE.Color() },
};

export function skyMaterial(): THREE.Material {
  return new THREE.ShaderMaterial({
    side: THREE.BackSide,
    depthWrite: false,
    depthTest: false,
    uniforms: skyUniforms,
    vertexShader: /* glsl */ `
      varying vec3 vLook;
      void main() {
        vLook = position;
        gl_Position = projectionMatrix * vec4(mat3(viewMatrix) * position, 1.0);
      }`,
    fragmentShader: /* glsl */ `
      uniform vec3 up, sunAt, sunColor, zenith, horizon;
      uniform float sunSize;
      varying vec3 vLook;
      void main() {
        vec3 look = normalize(vLook);
        float height = max(dot(look, up), 0.0);
        vec3 c = mix(horizon, zenith, pow(height, 0.55));
        float off = acos(clamp(dot(look, sunAt), -1.0, 1.0));
        c += sunColor * (0.35 * exp(-off * 5.0) + 0.25 * exp(-max(off - sunSize, 0.0) * 22.0));
        c = mix(c, sunColor * 3.0, smoothstep(sunSize + 0.006, sunSize - 0.002, off));
        gl_FragColor = vec4(c, 1.0);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  });
}

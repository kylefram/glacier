import * as THREE from "three";
import { bend } from "./bend";
import { PALETTE, PATH } from "./look";

const PATH_LIGHT = PATH.clone().convertSRGBToLinear();

/** Heights are drawn this many times smaller, so hills do not hide the hexagons behind them. */
export const RELIEF = 0.4;

const rgb = ({ r, g, b }: THREE.Color) => `vec3(${r.toFixed(4)}, ${g.toFixed(4)}, ${b.toFixed(4)})`;
const three = (shades: THREE.Color[]) => shades.map(rgb).join(", ");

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
// Tilts a normal as if the surface were raised by \`height\`.
vec3 rough(vec3 n, float height) {
  vec3 dx = dFdx(-vViewPosition), dy = dFdy(-vViewPosition);
  vec3 rx = cross(dy, n), ry = cross(n, dx);
  float det = dot(dx, rx);
  return normalize(abs(det) * n - sign(det) * (dFdx(height) * rx + dFdy(height) * ry));
}
`;

/** Uniforms the scene keeps up to date for the land, sea and glacier. */
export const landUniforms = {
  heat: { value: 0 },
  water: { value: 0 },
  life: { value: 0 },
  volcanism: { value: 0 },
  sunExpansion: { value: 0 },
  sea: { value: 0 },
  frozen: { value: 0 },
  time: { value: 0 },
  skyColor: { value: new THREE.Color() },
  /** How far out the view is; fine detail fades as it grows. */
  viewScale: { value: 1 },
  /** One pixel per hexagon: flat colour, then highlight below 128 plus 128 for magma. */
  tiles: { value: null as THREE.DataTexture | null },
};

const TILE_VERTEX = /* glsl */ `
attribute float tile, rim;
uniform sampler2D tiles;
varying float vRim;
flat varying vec4 vTile;
void readTile() {
  int size = textureSize(tiles, 0).x;
  int i = int(tile + 0.5);
  vTile = texelFetch(tiles, ivec2(i % size, i / size), 0);
  vRim = rim;
}`;
const TILE_FRAGMENT = /* glsl */ `
varying float vRim;
flat varying vec4 vTile;
float isMagma() { return step(0.5, vTile.a); }
float highlight() { return (vTile.a - isMagma() * 128.0 / 255.0) * 255.0 / 127.0; }
// 1 on the line between hexagons; lines fade out when too small to see.
float onRim() {
  float pixel = fwidth(vRim);
  return smoothstep(0.94 - pixel, 0.94 + pixel, vRim) * (1.0 - smoothstep(0.15, 0.4, pixel));
}`;

/** The flash skin's land: one flat colour per hexagon. */
export function flashLandMaterial(): THREE.Material {
  return bend(new THREE.MeshBasicMaterial(), {
    name: "flash land",
    uniforms: landUniforms,
    vertex: {
      common: `#include <common>\n${TILE_VERTEX}`,
      begin_vertex: "readTile();\nvec3 transformed = normalize(position);",
    },
    fragment: {
      common: `#include <common>\n${TILE_FRAGMENT}`,
      color_fragment: `diffuseColor.rgb = mix(vTile.rgb, ${rgb(PATH)}, highlight()) * (1.0 - 0.22 * onRim());`,
    },
  });
}

/** Flat colours for the flash skin's other shapes. */
export const flashMaterial = () => bend(new THREE.MeshBasicMaterial({ vertexColors: true, side: THREE.DoubleSide }), { name: "flash" });


/** Land coloured per pixel from its height and the climate. look.ts has a simpler copy for the map. */
export function landMaterial(): THREE.Material {
  return bend(new THREE.MeshStandardMaterial({ roughness: 0.95 }), {
    name: "land",
    uniforms: landUniforms,
    vertex: {
      common: `#include <common>\nattribute float carved;\nuniform float sea;\nvarying vec3 vDir;\nvarying float vGround, vCarved;\nvarying vec3 vUp;\n${TILE_VERTEX}`,
      begin_vertex: /* glsl */ `
        readTile();
        vDir = normalize(position);
        vGround = length(position) - 1.0;
        vCarved = carved;
        vec3 transformed = vDir * (1.0 + max(vGround, sea) * ${RELIEF}); // seas lie flat`,
      project_vertex: /* glsl */ `
        vNormal = normalize((viewMatrix * vec4(bendNormal(normal, vDir), 0.0)).xyz);
        vUp = normalize((viewMatrix * vec4(bendNormal(vDir, vDir), 0.0)).xyz);
        #include <project_vertex>`,
    },
    fragment: {
      common: `#include <common>
        uniform float heat, water, life, volcanism, sunExpansion, sea, frozen, time, viewScale;
        uniform vec3 skyColor;
        varying vec3 vDir;
        varying float vGround, vCarved;
        varying vec3 vUp;
        float wet, fine, detail, lava;
        ${TILE_FRAGMENT}`,
      normal_pars_fragment: `#include <normal_pars_fragment>\n${NOISE}
        vec3 tint(vec3 low, vec3 mid, vec3 high, float t) {
          return t < 1.0 ? mix(low, mid, t) : mix(mid, high, t - 1.0);
        }`,
      color_fragment: /* glsl */ `
        // Fine detail fades with distance, where it would only shimmer.
        float far = vFar / viewScale;
        float close = (1.0 - smoothstep(0.7, 2.6, far)) * (1.0 - smoothstep(0.8, 3.0, viewScale));
        float broad = layered(vDir * 40.0) - 0.5;
        fine = (layered(vDir * 420.0) - 0.5) * close;
        detail = fine + (noise(vDir * 2600.0) - 0.5) * 0.35 * close * (1.0 - smoothstep(0.4, 1.2, far));
        float h = vGround + broad * 0.02 + fine * 0.008;
        float t = clamp((h + 0.045) / 0.09, 0.0, 1.0) * 2.0;
        vec3 c = tint(${three(PALETTE.rock)}, t);
        c = mix(c, tint(${three(PALETTE.sand)}, t), smoothstep(0.4, 0.55, heat) * (1.0 - water));
        c = mix(c, tint(${three(PALETTE.green)}, t), life * smoothstep(-0.35, 0.05, broad + life - 0.5));
        c = mix(c, ${rgb(PALETTE.basalt)}, volcanism * 0.6);
        c *= 0.86 + 0.5 * broad + 0.55 * detail;

        float shore = smoothstep(0.006, 0.0, vGround - sea) * water;
        c = mix(c, ${rgb(PALETTE.sand[1])}, shore * 0.35);
        float steep = 1.0 - clamp(dot(normalize(vNormal), vUp), 0.0, 1.0);
        c = mix(c, ${rgb(PALETTE.rock[1])} * (0.8 + detail), smoothstep(0.06, 0.25, steep) * 0.8);
        float snowLine = mix(0.0, 0.06, smoothstep(0.18, 0.38, heat));
        float snow = smoothstep(snowLine, snowLine + 0.012, h) * (1.0 - volcanism) * water;
        c = mix(c, ${rgb(PALETTE.snow)}, snow * (1.0 - 0.6 * smoothstep(0.15, 0.4, steep)));

        float channel = smoothstep(0.0006, 0.003, vCarved);
        c = mix(c, ${rgb(PALETTE.ice)} * (0.85 + 0.5 * detail), channel * frozen);

        float edge = max(fwidth(vGround), 0.00015);
        float inSea = smoothstep(-edge, edge, sea - vGround);
        float inRiver = channel * (1.0 - frozen) * (1.0 - inSea);
        wet = max(inSea, inRiver);
        float depth = max(clamp((sea - vGround) / 0.03, 0.0, 1.0), inRiver * 0.15);
        c = mix(c, mix(${rgb(PALETTE.sea)}, ${rgb(PALETTE.deepSea)}, depth), wet);
        // Shallow sea freezes over in cold spells.
        float seaIce = inSea * smoothstep(0.24, 0.14, heat + depth * 0.1 + broad * 0.1);
        seaIce = max(seaIce, inSea * channel * frozen); // grooves cut below the sea stay ice
        c = mix(c, ${rgb(PALETTE.ice)} * 0.92, seaIce);
        wet *= 1.0 - seaIce;

        // The rules decide which hexagons are magma, so its edge follows them exactly.
        float flow = layered(vDir * 150.0 + time * 0.02);
        lava = isMagma() * smoothstep(0.36, 0.56, flow);
        c = mix(c, ${rgb(PALETTE.basalt)} * 0.8, isMagma());
        wet *= 1.0 - isMagma();
        c = mix(c, ${rgb(PALETTE.ember)}, sunExpansion * 0.75);
        c = mix(c, c * 0.45, onRim() * 0.8);
        diffuseColor.rgb = mix(max(c, 0.0), ${rgb(PATH_LIGHT)}, highlight() * 0.8);`,
      roughnessmap_fragment: "#include <roughnessmap_fragment>\nroughnessFactor = mix(roughnessFactor, 0.16, wet);",
      normal_fragment_maps: /* glsl */ `
        vec3 land = rough(normal, fine * 0.001);
        float waves = (noise(vDir * 900.0 + time * 0.5) + noise(vDir * 1500.0 - time * 0.7)) * 0.0001 * close;
        normal = normalize(mix(land, rough(vUp, waves), wet));`,
      emissivemap_fragment: `#include <emissivemap_fragment>\ntotalEmissiveRadiance += ${rgb(PALETTE.lava)} * (0.25 * isMagma() + 1.6 * lava) + ${rgb(PATH_LIGHT)} * highlight() * 0.25;`,
      opaque_fragment: /* glsl */ `
        // Water mirrors more sky at a shallow angle.
        float mirror = pow(1.0 - clamp(dot(normal, normalize(vViewPosition)), 0.0, 1.0), 3.0);
        outgoingLight = mix(outgoingLight, skyColor, wet * mirror * 0.75);
        #include <opaque_fragment>`,
    },
  });
}

/** The river or glacier itself: flowing water that becomes cracked ice. */
export function bodyMaterial(): THREE.Material {
  return bend(new THREE.MeshStandardMaterial({ roughness: 0.25 }), {
    name: "body",
    uniforms: landUniforms,
    vertex: {
      common: "#include <common>\nattribute vec2 along;\nvarying vec2 vAlong;",
      begin_vertex: "#include <begin_vertex>\nvAlong = along;",
    },
    fragment: {
      common: "#include <common>\nuniform float frozen, time;\nuniform vec3 skyColor;\nvarying vec2 vAlong;\nfloat relief;",
      normal_pars_fragment: `#include <normal_pars_fragment>\n${NOISE}`,
      color_fragment: /* glsl */ `
        // vAlong is hexagons behind the tip and across, so the pattern travels with the body.
        float ripples = layered(vec3(vAlong * vec2(4.0, 9.0), time * 0.4) + vec3(time * 1.5, 0.0, 0.0));
        vec3 riverColor = mix(${rgb(PALETTE.sea)}, ${rgb(PALETTE.river)}, ripples);
        riverColor = mix(riverColor, vec3(0.85, 0.95, 1.0), smoothstep(0.66, 0.8, ripples) * 0.7);
        // Crevasses run across the flow, curved by the faster middle.
        float bow = vAlong.x + vAlong.y * vAlong.y * 0.25;
        float cracks = abs(noise(vec3(bow * 3.2, vAlong.y * 0.9, 3.0)) - 0.5) * 2.0;
        float crack = 1.0 - smoothstep(0.0, 0.12, cracks);
        float grain = layered(vec3(vAlong * 9.0, 0.0));
        vec3 iceColor = mix(vec3(0.62, 0.83, 0.93), vec3(0.93, 0.97, 1.0), grain);
        iceColor = mix(iceColor, vec3(0.04, 0.3, 0.5), crack * 0.7);
        diffuseColor.rgb = mix(riverColor, iceColor, frozen);
        relief = mix(ripples * 0.00025, grain * 0.0002 - crack * 0.0004, frozen);`,
      roughnessmap_fragment: "#include <roughnessmap_fragment>\nroughnessFactor = mix(0.12, 0.45, frozen);",
      normal_fragment_maps: "normal = rough(normal, relief);",
      opaque_fragment: /* glsl */ `
        float mirror = pow(1.0 - clamp(dot(normal, normalize(vViewPosition)), 0.0, 1.0), 3.0);
        outgoingLight = mix(outgoingLight, skyColor, mirror * mix(0.6, 0.25, frozen));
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

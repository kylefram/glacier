import * as THREE from "three";
import { bend } from "./bend";
import { cover, COVERS, DETAILED, FLASH, LEVEL_HEIGHT, LEVELS, PATH, WILD } from "./look";
import { number, text } from "./params";

const PATH_LIGHT = PATH.clone().convertSRGBToLinear();


export const RELIEF = number("view", "RELIEF");

const rgb = ({ r, g, b }: THREE.Color) => `vec3(${r.toFixed(4)}, ${g.toFixed(4)}, ${b.toFixed(4)})`;
const linear = (hex: string) => rgb(new THREE.Color(hex).convertSRGBToLinear());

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
  /** How plainly the wild skin shows paths: 0 while the player only watches. */
  guide: { value: 1 },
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
float ledge; // levels between this hexagon and the one across the nearest line
vec3 coverColor(vec4 tile) {
  int kind = int(tile.r + 0.5);
  return mix(lows[kind], highs[kind], tile.g / ${(LEVELS - 1).toFixed(1)});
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
    if (k != own && share[k] > next) { next = share[k]; ledge = abs(near[k].g - here.g); }
  }
  float rim = 1.0 - (most - next);
  float pixel = length(fwidth(dir)) / tileWidth * 1.6;
  return smoothstep(0.92 - pixel, 0.92 + pixel, rim) * (1.0 - smoothstep(0.12, 0.35, pixel));
}`;

/** The wild skin's dunes, crags and strata. `p` is in hexagon widths. */
const TERRAIN = /* glsl */ `
/** How far the land here is of each kind, from the three hexagons around it. */
float share_of(int a, int b) {
  float sum = 0.0;
  for (int k = 0; k < 3; k++) {
    int kind = int(near[k].r + 0.5);
    if (kind == a || kind == b) sum += share[k];
  }
  return sum;
}
float desert(vec3 dir) {
  float level = dot(share, vec3(near[0].g, near[1].g, near[2].g));
  return smoothstep(0.35, 0.9, share_of(${cover('rock')}, -1)) * (1.0 - smoothstep(6.0, 9.5, level)) * (1.0 - smoothstep(0.42, 0.66, abs(dir.y)));
}
/** Long crescents that lean away from the wind: a slow rise, then a steep slip face. */
float dune(vec3 p) {
  float bend_ = noise(p * 0.07) * 5.0 + noise(p * 0.21 + 7.0) * 1.3;
  float along = fract(dot(p, vec3(0.62, 0.35, 0.7)) / ${number('view','DUNE_LENGTH').toFixed(2)} + bend_);
  float crest = along < 0.78 ? smoothstep(0.0, 0.78, along) : 1.0 - smoothstep(0.78, 1.0, along);
  return crest * (0.35 + 0.65 * noise(p * 0.13 + 3.0));
}
/** Ridged and jagged: broken rock. */
float crag(vec3 p) {
  float a = 1.0 - abs(noise(p * 0.9) * 2.0 - 1.0), b = 1.0 - abs(noise(p * 2.1 + 5.0) * 2.0 - 1.0);
  return a * a * a * 0.65 + b * b * a * 0.35;
}
`;

const colors = ({ low, high }: typeof FLASH) => ({ lows: { value: low }, highs: { value: high } });

/** The flash skin's land: one flat colour per hexagon. */
export function flashLandMaterial(): THREE.Material {
  return bend(new THREE.MeshBasicMaterial(), {
    name: "flash land",
    uniforms: { ...landUniforms, ...colors(FLASH) },
    vertex: {
      common: `#include <common>\n${LAND_VERTEX}`,
      begin_vertex: "vDir = wrap(position);\nvec3 transformed = vDir;",
    },
    fragment: {
      common: `#include <common>\n${LAND_FRAGMENT}`,
      color_fragment: `float line = findHexagon(normalize(vDir));
        diffuseColor.rgb = mix(coverColor(here), ${rgb(PATH)}, here.b) * (1.0 - (0.14 + 0.3 * min(ledge, 2.0) * (1.0 - contours)) * line) * (1.0 - levelLine());`,
    },
  });
}

/** Flat colours for the flash skin's other shapes. */
export const flashMaterial = () => bend(new THREE.MeshBasicMaterial({ vertexColors: true, side: THREE.DoubleSide }), { name: "flash" });


const DETAILED_COLOR = /* glsl */ `
        c *= (1.0 - (0.2 + 0.28 * min(ledge, 2.0)) * line * (1.0 - 0.7 * contours)) * (1.0 - levelLine());
        diffuseColor.rgb = mix(max(c, 0.0), ${rgb(PATH_LIGHT)}, here.b * 0.8);`;

const [SAND_LOW, SAND_HIGH] = text("view", "SAND").split(" ").map(linear);
const [DUNE, CRAG] = ["DUNE_HEIGHT", "CRAG_HEIGHT"].map((name) => number("view", name).toFixed(3));

/** Height of one step of a canyon wall. */
const STEP = `(${LEVEL_HEIGHT} * ${number("view", "CANYON_STEP").toFixed(3)})`;

/** Smooths the land, then lays dunes on it and breaks it into crags where ice or fire has been. */
const WILD_HEIGHT = /* glsl */ `
        float broken = share_of(${cover("bedrock")}, ${cover("obsidian")}) + share_of(${cover("pumice")}, -1);
        float soft = share_of(${cover("rock")}, ${cover("grass")}) + share_of(${cover("snow")}, -1);
        height = mix(height, (e + w + n + s) * 0.2 + height * 0.2, clamp(soft, 0.0, 1.0));
        vec3 q = vDir / tileWidth;
        float detail = 1.0 - smoothstep(0.5, 1.5, spacing / tileWidth);
        // Canyon walls stand in steps: a cliff, then a shelf.
        float canyon = share_of(${cover("bedrock")}, -1) * detail;
        float beds = height / ${STEP} + noise(q * 0.5) * 0.7;
        height += canyon * ${STEP} * (smoothstep(0.55, 0.85, fract(beds)) - fract(beds));
        height += detail * tileWidth * (${DUNE} * dune(q) * desert(vDir) + ${CRAG} * crag(q) * (broken - 0.55 * canyon));`;

const WILD_COLOR = /* glsl */ `
        float grains = noise(p * 40.0) * close;
        float height = blendedHeight() / ${LEVEL_HEIGHT};
        // Beds of stone, laid level, show on every steep face.
        float bed = noise(vec3(height * 5.0 + noise(p * 0.6) * 1.5, 0.0, 1.0));
        float face = smoothstep(0.06, 0.3, steep) * (1.0 - wet);
        c = mix(c, mix(${linear("#4a3c33")}, ${linear("#a08a72")}, bed), face * 0.6 * share_of(${cover("rock")}, ${cover("grass")}));

        float sand = desert(dir);
        float sweep = 0.0, ripple = 0.0;
        if (sand > 0.0) {
        sweep = dune(p);
        ripple = sin(dot(p, vec3(0.62, 0.35, 0.7)) * 26.0 + noise(p * 2.0) * 7.0) * close;
        c = mix(c, mix(${SAND_LOW}, ${SAND_HIGH}, sweep * 0.8 + 0.2 * noise(p * 0.3)) * (0.96 + 0.05 * ripple + 0.06 * (grains - 0.5 * close)), sand);
        bump = mix(bump, sweep * 0.4 * close + ripple * 0.006, sand);
        }

        // Scoured bedrock: beds of red, ochre and cream stone, each a step of the canyon.
        scar = share_of(${cover("bedrock")}, -1);
        float glassy = share_of(${cover("obsidian")}, ${cover("peak")});
        float dull = share_of(${cover("pumice")}, -1);
        float black = glassy + dull;
        float blade = scar + black > 0.0 ? crag(p) : 0.0;
        if (scar > 0.0) {
        float layer = height * 2.2 + noise(p * 0.5) * 1.1 + noise(p * 2.3) * 0.25;
        float kind_ = hash(vec3(floor(layer), 3.0, 7.0));
        vec3 stone = mix(${linear("#7d2f1c")}, ${linear("#c9683c")}, smoothstep(0.0, 0.55, kind_));
        stone = mix(stone, ${linear("#ecca98")}, smoothstep(0.6, 0.95, kind_));
        stone *= 0.55 + 0.45 * smoothstep(0.0, 0.18, fract(layer)) + 0.3 * (blade - 0.4) + 0.25 * fine;
        c = mix(c, stone, scar);
        bump += scar * close * blade * 0.25;
        }

        // Hardened magma: black glass where it met water, and dull, pitted pumice elsewhere.
        if (black > 0.0) {
        float pumice = dull / black;
        float pits = noise(p * 16.0) * noise(p * 27.0);
        vec3 glass = ${linear("#08080b")} * (1.0 + 2.0 * blade);
        c = mix(c, mix(glass, ${linear("#5b5450")} * (0.5 + 1.2 * pits), pumice), black);
        bump += black * close * mix(abs(noise(p * 2.6) - 0.5) * 0.3, pits * 0.03, pumice);
        gloss = black * (1.0 - pumice);
        }

        // Snow glitters, and frozen water is deep blue with white cracks.
        float frozen_ = share_of(${cover("sea ice")}, ${cover("ice")});
        if (frozen_ > 0.0) {
        // Plates between long, thin, crooked cracks, dusted with drifted snow.
        vec3 bent_ = p * 0.55 + vec3(noise(p * 1.7), noise(p * 1.7 + 9.0), 0.0) * 0.5;
        float split = 1.0 - smoothstep(0.0, 0.018, abs(noise(bent_) - 0.5));
        split = max(split, 0.6 * (1.0 - smoothstep(0.0, 0.03, abs(noise(bent_ * 2.7 + 4.0) - 0.5))));
        float drift = smoothstep(0.5, 0.72, layered(p * 0.5 + 2.0));
        vec3 plate = mix(${linear("#1d6a96")}, ${linear("#6fb6d6")}, noise(p * 0.3));
        c = mix(c, mix(mix(plate, ${linear("#d8effa")}, split * 0.55), ${linear("#eef6fb")}, drift * 0.85), frozen_ * 0.9);
        gloss = max(gloss, frozen_ * 0.7 * (1.0 - drift));
        }
        float snowy = share_of(${cover("snow")}, -1) * close;
        if (snowy > 0.0) c += snowy * smoothstep(0.86, 0.95, noise(p * 30.0)) * 0.35;

        // Hollows lie in shade and crests catch the light, as they would under an open sky.
        c *= clamp(1.0 - 1.6 * vHollow, 0.45, 1.35);
        c *= 1.0 - levelLine();
        // Paths are drawn as a thin glowing outline, and fade while the player only watches.
        float own = max(share.x, max(share.y, share.z));
        float border = smoothstep(0.62, 0.5, own);
        diffuseColor.rgb = mix(max(c, 0.0), ${rgb(PATH_LIGHT)}, here.b * max(guide, contours) * (0.16 + 0.6 * border));`;

/** The lit skins' land, with covers that blend into each other where they meet. */
export function landMaterial(wild: boolean): THREE.Material {
  return bend(new THREE.MeshStandardMaterial({ roughness: 0.95 }), {
    name: wild ? "wild land" : "land",
    uniforms: { ...landUniforms, ...colors(wild ? WILD : DETAILED) },
    vertex: {
      common: `#include <common>\nvarying vec3 vUp;\nvarying float vHollow;\n${LAND_VERTEX}\n${wild ? NOISE + TERRAIN : ""}`,
      beginnormal_vertex: "vec3 objectNormal = vec3(0.0, 1.0, 0.0);", // replaced below
      begin_vertex: /* glsl */ `
        vDir = wrap(position);
        // Slopes, from the height a little way off in two directions.
        vec3 east = normalize(cross(vDir, abs(vDir.y) < 0.9 ? vec3(0, 1, 0) : vec3(1, 0, 0)));
        vec3 north = cross(vDir, east);
        float off = max(0.6 * tileWidth, spacing);
        float e = heightAt(vDir + east * off), w = heightAt(vDir - east * off);
        float n = heightAt(vDir + north * off), s = heightAt(vDir - north * off);
        float rise = e - w, climb = n - s;
        vec3 slope = normalize(vDir - (east * rise + north * climb) / (2.0 * off));
        float height = heightAt(vDir);
        vHollow = ((e + w + n + s) * 0.25 - height) / tileWidth;
        ${wild ? WILD_HEIGHT : ""}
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
        float wet, fine, lava, city, close, bump, gloss, scar;
        ${wild ? "uniform float guide;" : ""}
        ${LAND_FRAGMENT}
        ${NOISE}
        ${wild ? TERRAIN : ""}`,
      normal_pars_fragment: `#include <normal_pars_fragment>\n${ROUGH}
        vec3 square(vec3 p, float size) { return floor(p / size); }`,
      color_fragment: /* glsl */ `
        vec3 dir = normalize(vDir);
        float line = findHexagon(dir);
        // In hexagon widths, so patterns keep their size whatever the size of the planet.
        vec3 p = dir / tileWidth;
        // Fine detail fades with distance, where it would only shimmer.
        float away = vFar / viewScale;
        close = (1.0 - smoothstep(0.7, 2.6, away)) * (1.0 - smoothstep(0.15, 0.6, viewScale));
        fine = (layered(p * 2.3) - 0.5) * close;

        // Ragged edges between covers rather than hexagonal ones.
        vec3 mixed = share;
        for (int k = 0; k < 3; k++) mixed[k] += (noise(p * 3.1 + float(ids[k] % 61) * 5.0) - 0.5) * 0.45 * close * smoothstep(0.0, 0.2, share[k]);
        mixed = max(mixed - max(mixed.x, max(mixed.y, mixed.z)) + 0.22, 0.0);
        mixed /= mixed.x + mixed.y + mixed.z;
        vec3 c = vec3(0.0);
        wet = 0.0;
        for (int k = 0; k < 3; k++) {
          vec4 tile = near[k];
          int kind = int(tile.r + 0.5);
          vec3 shade = coverColor(tile);
          bool water = kind == ${cover("sea")} || kind == ${cover("deep sea")} || kind == ${cover("river")};
          if (water) wet += mixed[k];
          else shade *= 0.93 + 0.7 * fine + 0.14 * close * (noise(p * 14.0) - 0.5);
          if (kind == ${cover("forest")}) shade *= mix(1.0, 0.45 + 1.1 * noise(p * 9.0), close);
          if (kind == ${cover("farm")}) {
            // Every field has its own direction and crop.
            float field = hash(square(p, 0.7));
            vec3 rows = field < 0.5 ? vec3(18.0, 0.0, 9.0) : vec3(0.0, 9.0, -18.0);
            shade *= mix(1.0, (0.75 + 0.5 * field) * (0.85 + 0.25 * sin(dot(p, rows))), close);
          }
          if (kind == ${cover("town")}) shade *= mix(1.0, 0.55 + 0.9 * hash(square(p, 0.22)), close);
          if (kind == ${cover("district")}) shade *= mix(1.0, 0.4 + 1.1 * hash(square(p, 0.13)), close);
          if (kind == ${cover("highway")}) shade *= mix(1.0, 0.7 + 0.6 * step(0.6, fract(dot(p, vec3(3.0, 5.0, 4.0)))), close * 0.5);
          c += shade * mixed[k];
        }
        // The rules decide which hexagons are magma, so its edge follows them exactly.
        lava = isCover(here, ${cover("magma")}) ? mix(0.6, smoothstep(0.34, 0.56, layered(p * 0.9 + time * 0.03)), close) : 0.0;
        city = isCover(here, ${cover("district")}) ? mix(0.25, step(${wild ? "0.9" : "0.72"}, hash(square(p, 0.09))), close) : 0.0;
        float steep = 1.0 - clamp(dot(normalize(vNormal), vUp), 0.0, 1.0);
        c *= 1.0 - 0.5 * smoothstep(0.02, 0.35, steep) * (1.0 - wet);
        bump = fine * 0.035;
        gloss = 0.0;
        scar = 0.0;
        ${wild ? WILD_COLOR : DETAILED_COLOR}`,
      roughnessmap_fragment: "#include <roughnessmap_fragment>\nroughnessFactor = mix(mix(roughnessFactor, 0.12, gloss), 0.16, wet);",
      normal_fragment_maps: /* glsl */ `
        // Broken rock has flat faces and hard edges.
        vec3 cut = normalize(mix(normal, normalize(cross(dFdx(vViewPosition), dFdy(vViewPosition))), scar * close * 0.75));
        vec3 land = rough(cut, bump * tileWidth);
        float waves = (noise(p * 5.0 + time * 0.5) + noise(p * 8.0 - time * 0.7)) * 0.0035 * tileWidth * close;
        normal = normalize(mix(land, rough(vUp, waves), wet));`,
      emissivemap_fragment: `#include <emissivemap_fragment>
        totalEmissiveRadiance += ${linear("#ff4a10")} * (isCover(here, ${cover("magma")}) ? 0.25 + 1.6 * lava : 0.0)
          + ${linear("#ffd98a")} * city * 0.9 + ${rgb(PATH_LIGHT)} * here.b * ${wild ? "0.12 * guide" : "0.25"};`,
      opaque_fragment: /* glsl */ `
        // Water mirrors more sky at a shallow angle.
        float mirror = pow(1.0 - clamp(dot(normal, normalize(vViewPosition)), 0.0, 1.0), 3.0);
        outgoingLight = mix(outgoingLight, skyColor, wet * mirror * 0.75);
        #include <opaque_fragment>`,
    },
  });
}

/** Old, dense, blue ice, split into blocks, that carries broken rock along its edges. */
const WILD_ICE = /* glsl */ `
        float block = abs(noise(vec3(bow * 1.5, vAlong.y * 2.2, 8.0)) - 0.5) * 2.0;
        float cleft = 1.0 - smoothstep(0.0, 0.16, block);
        crack = max(crack, cleft);
        float old = noise(vec3(bow * 0.7, vAlong.y * 1.4, 21.0));
        iceColor = mix(${linear("#1f7fc4")}, ${linear("#a9e0f7")}, clamp(old * 0.7 + grain * 0.6 - 0.2, 0.0, 1.0));
        iceColor = mix(iceColor, ${linear("#04345f")}, crack * 0.85);
        // Rubble lies along the sides.
        float rubble = smoothstep(0.62, 0.86, vEdge + (noise(vec3(vAlong * 2.5, 2.0)) - 0.5) * 0.5);
        iceColor = mix(iceColor, ${linear("#3a3633")} * (0.4 + 1.3 * noise(vec3(vAlong * 5.0, 4.0))), rubble * 0.85);
        deep = crack * (1.0 - rubble) + 0.25 * (1.0 - old) * (1.0 - rubble);`;

/** The glacier itself: cracked ice. */
export function bodyMaterial(wild: boolean): THREE.Material {
  return bend(new THREE.MeshStandardMaterial({ roughness: 0.25, flatShading: wild }), {
    name: wild ? "wild body" : "body",
    uniforms: landUniforms,
    vertex: {
      common: "#include <common>\nattribute vec3 along;\nvarying vec2 vAlong;\nvarying float vEdge;",
      begin_vertex: "#include <begin_vertex>\nvAlong = along.xy;\nvEdge = along.z;",
    },
    fragment: {
      common: "#include <common>\nuniform float tileWidth;\nuniform vec3 skyColor;\nvarying vec2 vAlong;\nvarying float vEdge;\nfloat relief, deep;",
      normal_pars_fragment: `#include <normal_pars_fragment>\n${NOISE}${ROUGH}`,
      color_fragment: /* glsl */ `
        // vAlong is hexagons behind the tip and across, so the pattern travels with the body.
        // Crevasses run across the flow, curved by the faster middle.
        float bow = vAlong.x + vAlong.y * vAlong.y * 0.25;
        float cracks = abs(noise(vec3(bow * 3.2, vAlong.y * 0.9, 3.0)) - 0.5) * 2.0;
        float crack = 1.0 - smoothstep(0.0, 0.12, cracks);
        float grain = layered(vec3(vAlong * 9.0, 0.0));
        vec3 iceColor = mix(vec3(0.62, 0.83, 0.93), vec3(0.93, 0.97, 1.0), grain);
        iceColor = mix(iceColor, vec3(0.04, 0.3, 0.5), crack * 0.7);
        deep = 0.0;
        ${wild ? WILD_ICE : ""}
        diffuseColor.rgb = iceColor;
        relief = (grain * 0.007 - crack * ${wild ? "0.004" : "0.014"}) * tileWidth;`,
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

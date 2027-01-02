import * as THREE from "three";
import type { Game } from "../pkg/sim.js";
import { bendPoint, bendUniforms, pick } from "./bend";
import type { Board } from "./board";
import { IceField } from "./body";
import { drawn, Ground } from "./ground";
import { linear, readClimate, readMeteorites, readRivals, type Rival, signOf } from "./look";
import { landUniforms } from "./materials";
import { Standing } from "./models";
import { number, text } from "./params";
import { People } from "./people";
import { Sky } from "./sky";

const { smoothstep } = THREE.MathUtils;
const GLOBE_AT = number("view", "GLOBE_AT");
/** How far a size is toward seeing the globe, from 0 to 1. Squared, so that most of it comes late. */
const grownTo = (level: number) => THREE.MathUtils.clamp(level / GLOBE_AT, 0, 1) ** 2;
/** How far to the side each hexagon of a wing reaches, in hexagons. */
const ASIDE = 0.87;
/** Width of the hexagons that all distances here were tuned for, in planet radii. */
const TUNED_WIDTH = 0.029;
/** The planet looks this many tuned hexagons in radius from the glacier. */
const APPARENT_RADIUS = 20;
/** The furthest view of large glaciers and of the smallest ones, as multiples of the usual one. */
const FURTHEST = 6;
const OUT_SMALL = 3;
/** Share of the way to the furthest view that it drifts out for each size gained. */
const DRIFTS_OUT = 0.15;
const MAP_ZOOM = 10;
/** How far ahead of the head it looks, in tuned hexagons, and how quickly it turns after it, per second. */
const LOOKS_AHEAD = 7;
const TURNS = 1.6;
/** Pixels that the pointer moves before a click becomes a drag. */
const DRAG = 5;
/** Seconds that a meteor falls, and that a number floats. */
const STRIKE = 2.5;
const FLOAT = 2;
const RIVALS_DRAWN = 5;
/** The closest view, as a multiple of the usual one. */
const NEAREST = 0.6;
/** For the smallest glaciers, and for those that can see the globe. */
const [LOW, ANGLE] = ["LOW", "ANGLE"].map((name) => text("view", name).split(" ").map(Number));

/** The 3D view of one planet. Call dispose() before making another on the same renderer. */
export class PlanetScene {
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(70, 1, 0.01, 60);
  private ground: Ground;
  private ice: IceField;
  private inSight: Rival[] = [];
  private people: People;
  private stones: Standing;
  private portals: Standing;
  private boulders: Standing;
  private sky = new Sky();
  private tileWidth: number;
  /** 1 on a planet with hexagons TUNED_WIDTH wide. */
  private scale: number;
  /** Relative to the closest view, which backs away as the glacier widens. */
  private zoom = 1;
  /** How big the glacier was, and whether the view is drifting out because it has grown. */
  private level = Infinity;
  /** Whether it saw the whole globe a moment ago, thanks to a meteorite. */
  private saw = false;
  private drifting = false;
  private zoomNow = 1;
  private closest = 0;
  /** Half the distance between the tips of its wings, and its size, both following slowly. */
  private size = 0;
  private grown = 0;
  /** Drawn height of the ground in view. */
  private lift = 0;
  /** How much higher the camera stands to see over hills near it. */
  private rise = 0;
  /** Looking straight down to plan a path, rather than from behind the glacier. */
  private map = false;
  private mapNow = 0;
  private zoomBefore = 1;
  /** The point in view and which way is up the screen: always the way the glacier travels. */
  private focus: THREE.Vector3 | undefined;
  private forward = new THREE.Vector3();
  /** The glacier's heading, turning gently rather than at once. */
  private travel = new THREE.Vector3();
  /** The player has dragged the world away from the glacier. */
  adrift = false;
  private floats: { at: THREE.Vector3; text: string; color: string; age: number }[] = [];
  private strikes: { at: THREE.Vector3; radius: number; age: number }[] = [];
  private marks: CanvasRenderingContext2D;

  constructor(
    private renderer: THREE.WebGLRenderer,
    marks: HTMLCanvasElement,
    private game: Game,
    private board: Board,
    select: (tile: number) => void,
  ) {
    this.marks = marks.getContext("2d")!;
    this.tileWidth = game.tile_width;
    this.scale = this.tileWidth / TUNED_WIDTH;
    landUniforms.tileWidth.value = this.tileWidth;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.1;
    this.ground = new Ground(board);
    this.ice = new IceField(game, this.tileWidth, this.surface);
    this.people = new People(game, this.tileWidth, this.surface);
    this.stones = new Standing("stones", this.tileWidth);
    this.portals = new Standing("portal", this.tileWidth);
    this.boulders = new Standing("boulder", this.tileWidth);
    this.scene.add(this.ground.mesh, this.ice.mesh, ...this.people.meshes, this.stones.mesh, this.portals.mesh, this.boulders.mesh, ...this.sky.objects);
    // Bent shapes are not where Three.js thinks, so it must not skip any.
    this.scene.traverse((object) => (object.frustumCulled = false));

    const canvas = renderer.domElement;
    const under = (e: PointerEvent) => {
      const spot = new THREE.Vector2((e.offsetX / canvas.clientWidth) * 2 - 1, 1 - (e.offsetY / canvas.clientHeight) * 2);
      const ray = new THREE.Raycaster();
      ray.setFromCamera(spot, this.camera);
      return pick(ray.ray, (dir) => this.surface(new Float32Array(dir.toArray()))[0]);
    };
    const onHead = (dir: THREE.Vector3) => {
      const pos = new THREE.Vector3().fromArray(game.position());
      const middle = pos.clone().addScaledVector(new THREE.Vector3().fromArray(game.heading()), -this.size);
      return Math.min(dir.distanceTo(middle), dir.distanceTo(pos) * 2) < Math.max(this.size, this.tileWidth * 0.4);
    };
    let pressed: { x: number; y: number; moved: boolean } | undefined;
    canvas.onpointerdown = (e) => {
      canvas.setPointerCapture(e.pointerId);
      pressed = { x: e.offsetX, y: e.offsetY, moved: false };
    };
    canvas.onpointermove = (e) => {
      if (!pressed) {
        const dir = under(e);
        return board.hover(dir && !game.is_over && !onHead(dir) ? board.at(dir) : undefined);
      }
      const [dx, dy] = [e.offsetX - pressed.x, e.offsetY - pressed.y];
      if (!pressed.moved && Math.hypot(dx, dy) < DRAG) return;
      pressed = { x: e.offsetX, y: e.offsetY, moved: true };
      board.hover(undefined);
      this.drag(dx, dy);
    };
    canvas.onpointerup = (e) => {
      const click = pressed && !pressed.moved;
      pressed = undefined;
      const dir = click ? under(e) : undefined;
      if (!dir) return;
      if (onHead(dir)) this.recenter();
      else select(board.at(dir));
    };
    canvas.onpointercancel = () => (pressed = undefined);
    canvas.onpointerleave = () => board.hover(undefined);
    canvas.onwheel = (e) => {
      e.preventDefault();
      this.drifting = false; // until it grows again
      this.zoom = THREE.MathUtils.clamp(this.zoom * Math.exp(e.deltaY * 0.002), NEAREST, this.furthest());
    };
  }

  /** Drawn height of the surface under each direction. */
  private surface = (dirs: Float32Array): Float32Array => drawn(this.game.sample_surfaces(dirs));

  /** Pixels per unit of length, one unit away. */
  private focal() {
    return this.renderer.domElement.clientHeight / 2 / Math.tan((this.camera.fov / 2) * THREE.MathUtils.DEG2RAD);
  }

  /** The point in view. */
  get at(): THREE.Vector3 {
    return this.focus ?? new THREE.Vector3().fromArray(this.game.position());
  }

  /** A number or sign that rises from the ground and fades. */
  float(at: THREE.Vector3, text: string, color: string) {
    // One after another, or those of the same moment would cover each other.
    const age = Math.min(0, ...this.floats.map((other) => other.age - 0.35));
    this.floats.push({ at: at.clone(), text, color, age });
  }

  /** Marks where a meteor struck, `radius` hexagons across its half. */
  strike(at: THREE.Vector3, radius: number) {
    this.strikes.push({ at, radius: radius * this.tileWidth, age: 0 });
  }

  /** How far out the view goes: the wider the glacier, the more it sees, up to the whole globe. Some meteorites show that
   * for a while, and once it is gone nothing is hidden. */
  private furthest() {
    const grown = this.game.is_over || this.game.sight ? 1 : grownTo(this.game.level);
    const globe = FURTHEST / this.closest;
    return Math.min(OUT_SMALL, globe) ** (1 - grown) * globe ** grown;
  }

  /** Switches between the map and the view behind the glacier. */
  showMap(map: boolean) {
    this.map = map;
    if (map) this.zoomBefore = this.zoom;
    this.zoom = map ? Math.min(MAP_ZOOM, this.furthest()) : this.zoomBefore;
    if (!map) this.recenter();
  }

  /** Turns the world so the point under the pointer roughly follows it. */
  private drag(dx: number, dy: number) {
    if (!this.focus) return;
    this.adrift = true;
    const reach = this.camera.position.distanceTo(this.focus) / this.focal();
    const right = this.forward.clone().cross(this.focus);
    this.focus.addScaledVector(right, -dx * reach).addScaledVector(this.forward, dy * reach).normalize();
  }

  /** Goes back to following the glacier. */
  recenter() {
    this.adrift = false;
  }

  render(pos: THREE.Vector3, heading: THREE.Vector3, seconds: number) {
    // A glacier that shrinks sees less again.
    const sees = this.game.sight > 0;
    if (this.game.level > this.level || (sees && !this.saw)) this.drifting = true;
    [this.level, this.saw] = [this.game.level, sees];
    if (this.drifting && !this.map) this.zoom += (this.furthest() - this.zoom) * (1 - Math.exp(-DRIFTS_OUT * seconds));
    this.zoom = Math.min(this.zoom, this.furthest());
    this.zoomNow += (this.zoom - this.zoomNow) * (1 - Math.exp(-6 * seconds));
    if (!this.focus) {
      this.focus = pos.clone();
      this.travel.copy(heading);
    } else if (!this.adrift) {
      this.focus.lerp(pos, 1 - Math.exp(-6 * seconds)).normalize();
    }
    // Facing where the path leads, not each bend on the way there.
    const { path } = this.board;
    const ahead = path[Math.min(Math.round(LOOKS_AHEAD + this.game.level), path.length) - 1];
    const toward = path.length > 2 ? this.board.centre(ahead).sub(pos).projectOnPlane(pos).normalize() : heading;
    this.travel.projectOnPlane(pos).normalize();
    // Turning by an angle stays steady even when the path leads straight back.
    const angle = this.travel.angleTo(toward);
    const side = this.travel.clone().cross(toward).dot(pos) < 0 ? -1 : 1;
    this.travel.applyAxisAngle(pos, side * angle * (1 - Math.exp(-TURNS * seconds)));
    // Carried straight across the planet to the point in view.
    this.forward.copy(this.travel).applyQuaternion(new THREE.Quaternion().setFromUnitVectors(pos, this.focus))
      .projectOnPlane(this.focus).normalize();
    // Grow and shrink smoothly as the glacier gains or loses a hexagon.
    const settle = this.size ? 1 - Math.exp(-3 * seconds) : 1;
    // The rules count whole hexagons, but every meal shows.
    this.grown += (this.game.level + this.game.growth - this.grown) * settle;
    this.size = (this.grown + 0.5) * ASIDE * this.tileWidth;
    const across = (2 * this.size) / this.tileWidth;
    this.closest += ((this.scale / 3) * (1.05 + 0.35 * across) - this.closest) * settle;
    const { focus, forward } = this;
    const far = Math.min(this.zoomNow * this.closest, FURTHEST);
    // Past a certain height the land curls back into the true globe.
    const globe = smoothstep(far, 2.2, 4.6);
    bendUniforms.bendAt.value.copy(focus);
    bendUniforms.bendRadius.value = Math.exp(Math.log(APPARENT_RADIUS * this.scale) * (1 - globe));
    landUniforms.viewScale.value = far;
    landUniforms.time.value = (landUniforms.time.value + Math.min(seconds, 0.1)) % 1000;

    this.mapNow += (Number(this.map) - this.mapNow) * (1 - Math.exp(-6 * seconds));
    landUniforms.contours.value = this.mapNow;
    const climate = readClimate(this.game);
    const rocks = readMeteorites(this.game);
    this.boulders.place(new Float32Array(rocks.flatMap(({ pos }) => pos.toArray())), this.surface, (i) => 1.55 + 0.18 * rocks[i].radius, false, (i) => linear(new THREE.Color(rocks[i].color)));
    this.people.update(focus, 2.6 * far, seconds);
    this.stones.place(new Float32Array(this.board.peaks.flatMap((tile) => this.board.centre(tile).toArray())), this.surface);

    this.portals.place(new Float32Array([...this.game.portals()].flatMap((tile) => this.board.centre(tile).toArray())), this.surface, () => 4);

    this.ground.cut();
    this.ground.paint();
    this.ice.update(focus, 3 * far, performance.now() / 1000, seconds);

    const away = ({ pos }: Rival) => pos.distanceTo(focus);
    this.inSight = readRivals(this.game).sort((a, b) => away(a) - away(b)).slice(0, RIVALS_DRAWN);
    this.camera.near = 0.02 * far;
    this.camera.far = 60;
    const behind = 1 - this.mapNow;
    const ground = this.surface(new Float32Array(focus.toArray()))[0];
    this.lift += (ground - this.lift) * settle;
    // A small glacier is in the thick of it, low over the ice and with a wide view. A large one looks down on the land to
    // plan. From close by the view is always low, and the globe is seen from above.
    const grown = grownTo(this.grown);
    const [usual, spans] = [LOW, ANGLE].map(([small, large]) => small + (large - small) * grown);
    this.camera.fov = spans * behind + 70 * this.mapNow;
    const low = (usual + (1 - usual) * (1 - smoothstep(this.zoomNow, NEAREST, 1.2))) * behind * (1 - globe);
    const back = 0.3 * this.scale * (far / this.scale) ** 0.6 * behind * (1 + 0.5 * low);
    // The camera clears every hill between it and the glacier.
    const hills = this.surface(new Float32Array([0.35, 0.7, 1, 1.3].flatMap((share) =>
      focus.clone().addScaledVector(forward, -back * share * (1 - globe)).normalize().toArray())));
    this.rise += (Math.max(0, ...hills.map((hill) => hill - ground)) * behind - this.rise) * settle;
    this.camera.position.copy(focus)
      .multiplyScalar(1 + this.lift + this.rise + (0.62 - 0.28 * smoothstep(far, 0.5 * this.scale, 3 * this.scale) * behind) * (1 - 0.45 * low) * far)
      .addScaledVector(forward, -back);
    this.camera.up.copy(focus).multiplyScalar(behind).addScaledVector(forward, this.mapNow).normalize();
    // It aims ahead of the head, but never so far that the head slips off the screen.
    const eye = this.camera.position;
    const head = focus.clone().multiplyScalar(1 + this.lift);
    const aim = head.clone().addScaledVector(forward, (0.12 + 0.7 * low) * Math.min(far, 1) * behind).sub(eye).normalize();
    head.sub(eye).normalize();
    const most = 0.35 * this.camera.fov * THREE.MathUtils.DEG2RAD;
    aim.lerp(head, 1 - Math.min(1, most / (head.angleTo(aim) || 1)));
    this.camera.lookAt(aim.add(eye));
    this.sky.age = this.game.age;
    this.sky.light(climate, focus, this.camera.position, far, globe);
    bendUniforms.hazeDensity.value *= behind;

    const { clientWidth, clientHeight } = this.renderer.domElement;
    const drawn = this.renderer.getSize(new THREE.Vector2());
    if (drawn.x !== clientWidth || drawn.y !== clientHeight) this.renderer.setSize(clientWidth, clientHeight, false);
    this.camera.aspect = clientWidth / clientHeight;
    this.camera.updateProjectionMatrix();
    this.renderer.render(this.scene, this.camera);
    for (const strike of this.strikes) strike.age += seconds;
    this.strikes = this.strikes.filter(({ age }) => age < STRIKE);
    for (const float of this.floats) float.age += seconds;
    this.floats = this.floats.filter(({ age }) => age < FLOAT);
    this.drawMarks(pos);
  }

  /** Numbers and signs, drawn over the 3D view. */
  private drawMarks(pos: THREE.Vector3) {
    const { tileWidth } = this;
    const { canvas } = this.marks;
    const { clientWidth: width, clientHeight: height } = canvas;
    const ratio = this.renderer.getPixelRatio();
    if (canvas.width !== Math.floor(width * ratio) || canvas.height !== Math.floor(height * ratio)) {
      canvas.width = Math.floor(width * ratio);
      canvas.height = Math.floor(height * ratio);
    }
    const ctx = this.marks;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, height);
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";

    const focal = this.focal();
    const { bendAt, bendRadius, hazeDensity } = bendUniforms;
    const centre = bendAt.value.clone().multiplyScalar(1 - bendRadius.value);
    /** Screen position of a direction, pixels per unit of length there, and how clear the air is. */
    const place = (dir: THREE.Vector3, lift = 0) => {
      const at = bendPoint(dir, lift);
      const away = this.camera.position.clone().sub(at);
      const distance = away.length();
      const facing = away.dot(at.clone().sub(centre).normalize()) / distance;
      if (facing <= 0) return undefined; // over the horizon
      const { x, y, z } = at.project(this.camera);
      if (z > 1) return undefined;
      const clear = Math.exp(-((distance * hazeDensity.value) ** 2));
      return { x: ((x + 1) / 2) * width, y: ((1 - y) / 2) * height, scale: focal / distance, clear, facing };
    };

    const heights = this.surface(new Float32Array(this.board.path.flatMap((tile) => this.board.centre(tile).toArray())));
    const planned = this.board.path.length;
    const mark = (tile: number, n: number) => {
      const at = place(this.board.centre(tile), heights[n - 1]);
      if (!at || at.facing < 0.2) return;
      let pixels = Math.round(Math.min(at.scale * tileWidth * 0.46, 26));
      if (pixels < 8) {
        // Too small to number one by one.
        if ((n % 10 && n !== planned) || at.clear < 0.3) return;
        pixels = 12;
      }
      ctx.font = `bold ${pixels}px system-ui, sans-serif`;
      ctx.lineWidth = 3;
      ctx.strokeStyle = "#1d2433";
      if (pixels === 12) ctx.strokeText(String(n), at.x, at.y);
      ctx.fillStyle = "#ffffff";
      ctx.fillText(String(n), at.x, at.y);
    };

    // Without a path, a ring beats on the best place to click.
    if (planned < 2 && !this.game.is_over) {
      const goal = new THREE.Vector3().fromArray(this.game.heading()).setLength(5 * tileWidth).add(pos).normalize();
      const at = place(goal, this.surface(new Float32Array(goal.toArray()))[0]);
      if (at) {
        const beat = (performance.now() / 1200) % 1;
        const wide = Math.max(at.scale * tileWidth, 14) * (0.4 + 0.8 * beat);
        ctx.beginPath();
        ctx.ellipse(at.x, at.y, wide, wide * Math.max(at.facing, 0.3), 0, 0, 2 * Math.PI);
        ctx.globalAlpha = 1 - beat;
        ctx.lineWidth = 5;
        ctx.strokeStyle = text("view", "PATH");
        ctx.stroke();
        ctx.globalAlpha = 1;
      }
    }

    // Over each rock nearby what it gives.
    for (const { pos: spot, radius, color, sign } of readMeteorites(this.game)) {
      if (spot.distanceTo(this.at) > 60 * tileWidth) continue;
      const at = place(spot, this.surface(new Float32Array(spot.toArray()))[0]);
      if (!at || at.clear < 0.2) continue;
      const y = at.y - at.scale * tileWidth * (1 + 0.12 * radius) - 16;
      ctx.font = "bold 24px system-ui, sans-serif";
      ctx.lineWidth = 5;
      ctx.strokeStyle = "#1d2433";
      ctx.strokeText(sign, at.x, y);
      ctx.fillStyle = color;
      ctx.fillText(sign, at.x, y);
    }

    // Over each rival its size, in a red spike if it is stronger or a green dish if it is weaker.
    for (const rival of this.inSight) {
      const { pos: spot, level, threat } = rival;
      const at = place(spot, this.surface(new Float32Array(spot.toArray()))[0]);
      if (!at || at.clear < 0.1) continue;
      const y = at.y - 34 - at.scale * tileWidth;
      ctx.beginPath();
      for (const [dx, dy] of [[0, -22], [20, 13], [-20, 13]]) ctx.lineTo(at.x + dx, y + dy * threat);
      ctx.closePath();
      ctx.lineWidth = 4;
      ctx.lineJoin = "round";
      ctx.strokeStyle = "#1d2433";
      ctx.stroke();
      ctx.fillStyle = signOf(rival);
      ctx.fill();
      ctx.font = "bold 14px system-ui, sans-serif";
      ctx.fillStyle = "#1d2433";
      ctx.fillText(String(level), at.x, y + 4 * threat);
      const name = this.game.name_of(rival.index);
      ctx.strokeText(name, at.x, y - 34);
      ctx.fillStyle = "#ffffff";
      ctx.fillText(name, at.x, y - 34);
    }

    for (const { at: spot, text: sign, color, age } of this.floats) {
      const at = age > 0 && place(spot, this.surface(new Float32Array(spot.toArray()))[0]);
      if (!at) continue;
      const t = age / FLOAT;
      ctx.globalAlpha = 1 - t ** 3;
      ctx.font = "bold 28px system-ui, sans-serif";
      ctx.lineWidth = 5;
      ctx.strokeStyle = "#0a121d";
      ctx.strokeText(sign, at.x, at.y - 20 - 60 * t);
      ctx.fillStyle = color;
      ctx.fillText(sign, at.x, at.y - 20 - 60 * t);
    }

    ctx.globalAlpha = 1;
    // A streak down the sky, then a flash and a ring of dust.
    for (const { at: spot, radius, age } of this.strikes) {
      const at = place(spot, this.surface(new Float32Array(spot.toArray()))[0]);
      if (!at) continue;
      const t = age / STRIKE;
      if (t < 0.15) {
        const trail = ctx.createLinearGradient(at.x, at.y, at.x + 0.4 * height, at.y - height);
        trail.addColorStop(0, "#fff3d0");
        trail.addColorStop(1, "#ff8a3d00");
        ctx.beginPath();
        ctx.moveTo(at.x, at.y);
        ctx.lineTo(at.x + 0.4 * height, at.y - height);
        ctx.lineWidth = Math.max(at.scale * radius * 0.3, 3);
        ctx.strokeStyle = trail;
        ctx.stroke();
      }
      const wide = Math.max(at.scale * radius * 1.6, 12) * Math.sqrt(t);
      ctx.beginPath();
      ctx.ellipse(at.x, at.y, wide, wide * Math.max(at.facing, 0.15), 0, 0, 2 * Math.PI);
      ctx.fillStyle = `rgba(255, 214, 150, ${0.7 * (1 - t) ** 2})`;
      ctx.fill();
      ctx.lineWidth = 4;
      ctx.strokeStyle = `rgba(255, 244, 220, ${1 - t})`;
      ctx.stroke();
    }
    this.board.path.forEach((tile, i) => mark(tile, i + 1));
  }

  dispose() {
    this.ground.dispose();
    this.scene.traverse((o) => {
      if (o instanceof THREE.InstancedMesh) o.dispose();
      if (!(o instanceof THREE.Mesh || o instanceof THREE.Points)) return;
      o.geometry.dispose();
      o.material.dispose();
    });
  }
}

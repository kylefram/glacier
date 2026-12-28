import * as THREE from "three";
import type { Game } from "../pkg/sim.js";
import { bendPoint, bendUniforms, pick } from "./bend";
import type { Board } from "./board";
import { Body, RINGS } from "./body";
import { Fancy } from "./fancy";
import { drawn, flashPeaks, Ground } from "./ground";
import { BOULDER, FIRST_PATCH, PRIZES, readClimate, readPrizes, type Rival, type Skin, skyColor } from "./look";
import { landUniforms } from "./materials";
import { Buildings, Walls } from "./models";
import { number, text } from "./params";

const SPACE = new THREE.Color("#0b1026");
const { smoothstep } = THREE.MathUtils;
const FIGHTS_AT = number("game", "FIGHTS_AT");
const [TUNED_WIDTH, APPARENT_RADIUS, FURTHEST, MAP_ZOOM, DRAG, ARROWS, STRIKE, FLOAT, RIVALS_DRAWN] = [
  "TUNED_WIDTH", "APPARENT_RADIUS", "FURTHEST", "MAP_ZOOM", "DRAG", "ARROWS", "STRIKE", "FLOAT", "RIVALS_DRAWN",
].map((name) => number("view", name));


/** The 3D view of one planet. Call dispose() before making another on the same renderer. */
export class PlanetScene {
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(70, 1, 0.01, 60);
  private ground: Ground;
  private body: Body;
  /** Bodies for the nearest rivals. */
  private others: Body[];
  private buildings: Buildings;
  private walls: Walls;
  /** Seconds until walls are looked at again: settlements change slowly. */
  private wallsIn = 0;
  /** Everyone else on the planet, where they are now. Kept up to date from outside. */
  rivals: Rival[] = [];
  /** How plainly the controls show, 0 to 1. Only the wild skin ever hides them. */
  guide = 1;
  private fancy: Fancy | undefined;
  private tileWidth: number;
  /** 1 on a planet with hexagons TUNED_WIDTH wide. */
  private scale: number;
  /** Relative to the closest view, which backs away as the glacier widens. */
  private zoom = 1;
  private zoomNow = 1;
  private closest = 0;
  private size = 0;
  /** Drawn height of the ground in view. */
  private lift = 0;
  /** How much higher the camera stands to see over hills near it: looking ahead, and back. */
  private rises = [0, 0];
  /** What is behind the glacier, for the mirror. */
  private rear = document.createElement("canvas");
  /** Whether the rear-view mirror is up. */
  mirror = false;
  /** Looking straight down to plan a path, rather than from behind the glacier. */
  private map = false;
  private mapNow = 0;
  private zoomBefore = 1;
  /** The point in view and which way is up the screen: always the way the glacier travels. */
  private focus: THREE.Vector3 | undefined;
  private forward = new THREE.Vector3();
  /** The glacier's heading, turning gently rather than at once. */
  private travel = new THREE.Vector3();
  private strikes: { at: THREE.Vector3; radius: number; age: number }[] = [];
  /** The player has dragged the world away from the glacier. */
  adrift = false;
  private floats: { at: THREE.Vector3; text: string; color: string; age: number }[] = [];
  private marks: CanvasRenderingContext2D;

  constructor(
    private renderer: THREE.WebGLRenderer,
    marks: HTMLCanvasElement,
    private game: Game,
    private board: Board,
    select: (tile: number) => void,
    private skin: Skin,
  ) {
    const fancy = skin !== "flash";
    this.marks = marks.getContext("2d")!;
    this.tileWidth = game.tile_width;
    this.scale = this.tileWidth / TUNED_WIDTH;
    landUniforms.tileWidth.value = this.tileWidth;
    // The fancy skin is lit and works in linear light; flash colours go to the screen as written.
    renderer.toneMapping = fancy ? THREE.ACESFilmicToneMapping : THREE.NoToneMapping;
    renderer.toneMappingExposure = 1.05;
    renderer.outputColorSpace = fancy ? THREE.SRGBColorSpace : THREE.LinearSRGBColorSpace;
    this.ground = new Ground(board, skin);
    this.body = new Body(skin, this.tileWidth, this.surface);
    this.others = Array.from({ length: RIVALS_DRAWN }, () => new Body(skin, this.tileWidth, this.surface));
    this.buildings = new Buildings(this.tileWidth, FIRST_PATCH + 1, fancy);
    this.walls = new Walls(this.tileWidth, fancy);
    this.scene.add(this.walls.mesh, this.ground.mesh, this.body.mesh, ...this.others.map((body) => body.mesh), ...this.buildings.meshes);
    if (fancy) {
      this.fancy = new Fancy(this.tileWidth, skin === "wild");
      this.scene.add(...this.fancy.objects);
    } else {
      this.scene.add(flashPeaks(board, this.tileWidth));
    }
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
        return board.hover(dir && !onHead(dir) ? board.at(dir) : undefined);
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
      this.zoom = THREE.MathUtils.clamp(this.zoom * Math.exp(e.deltaY * 0.002), 0.6, FURTHEST / this.closest);
    };
  }

  /** Drawn height of the surface under each direction. The flash skin is flat. */
  private surface = (dirs: Float32Array): Float32Array =>
    this.fancy ? drawn(this.game.sample_surfaces(dirs)) : new Float32Array(dirs.length / 3);

  /** Pixels per unit of length, one unit away. */
  private focal() {
    return this.renderer.domElement.clientHeight / 2 / Math.tan((this.camera.fov / 2) * THREE.MathUtils.DEG2RAD);
  }

  /** The point in view. */
  get at(): THREE.Vector3 {
    return this.focus ?? new THREE.Vector3().fromArray(this.game.position());
  }

  /** Marks where an asteroid struck, `radius` hexagons across its half. */
  /** A number or sign that rises from the ground and fades. */
  float(at: THREE.Vector3, text: string, color: string) {
    // One after another, or those of the same moment would cover each other.
    const age = Math.min(0, ...this.floats.map((other) => other.age - 0.35));
    this.floats.push({ at: at.clone(), text, color, age });
  }

  strike(at: THREE.Vector3, radius: number) {
    this.strikes.push({ at, radius: radius * this.tileWidth, age: 0 });
  }

  /** Switches between the map and the view behind the glacier. */
  showMap(map: boolean) {
    this.map = map;
    if (map) this.zoomBefore = this.zoom;
    this.zoom = map ? Math.min(MAP_ZOOM, FURTHEST / this.closest) : this.zoomBefore;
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
    this.zoomNow += (this.zoom - this.zoomNow) * (1 - Math.exp(-6 * seconds));
    if (!this.focus) {
      this.focus = pos.clone();
      this.travel.copy(heading);
    } else if (!this.adrift) {
      this.focus.lerp(pos, 1 - Math.exp(-6 * seconds)).normalize();
    }
    this.travel.lerp(heading, 1 - Math.exp(-2.5 * seconds)).projectOnPlane(pos).normalize();
    // Carried straight across the planet to the point in view.
    this.forward.copy(this.travel).applyQuaternion(new THREE.Quaternion().setFromUnitVectors(pos, this.focus))
      .projectOnPlane(this.focus).normalize();
    // Grow and shrink smoothly as the glacier gains or loses a width.
    const settle = this.size ? 1 - Math.exp(-3 * seconds) : 1;
    const { widths } = this.game;
    const size = this.game.size;
    this.size += (size - this.size) * settle;
    this.closest += ((this.scale / 3) * (1 + 0.35 * widths) - this.closest) * settle;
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
    const prizes = readPrizes(this.game, focus, Math.min(2.6 * far, 0.7));
    this.fancy?.placeRocks(prizes, this.surface);
    this.buildings.place(prizes, this.surface);
    this.wallsIn -= seconds;
    if (this.wallsIn <= 0) {
      this.wallsIn = 0.4;
      this.walls.place(this.game.walls(focus.x, focus.y, focus.z, Math.min(2 * far, 0.25)), this.surface);
    }
    landUniforms.guide.value = this.guide;

    this.ground.paint();
    this.body.update(pos, heading, this.size, widths, this.game.trail(focus.x, focus.y, focus.z, RINGS), focus);
    this.fancy?.placeShards(this.body, pos, this.size, this.surface);
    // Long bodies can reach into view from far off, so what counts is their closest point.
    const point = new THREE.Vector3();
    const near = this.rivals.map((rival) => {
      const trail = this.game.rival_trail(rival.id, focus.x, focus.y, focus.z, RINGS);
      let gap = rival.pos.distanceTo(focus);
      for (let i = 0; i < trail.length; i += 4) gap = Math.min(gap, point.fromArray(trail, i).distanceTo(focus));
      return { rival, trail, gap };
    }).filter(({ gap }) => gap < 3 * far).sort((a, b) => a.gap - b.gap);
    this.others.forEach((body, i) => {
      body.mesh.visible = near[i] !== undefined;
      if (!near[i]) return;
      const { rival, trail } = near[i];
      const size = rival.size;
      body.update(rival.pos, rival.heading, size, rival.widths, trail, focus);
    });

    this.camera.near = 0.02 * far;
    this.camera.far = 60;
    const behind = 1 - this.mapNow;
    const ground = this.surface(new Float32Array(focus.toArray()))[0];
    this.lift += (ground - this.lift) * settle;
    /** Puts the camera behind the glacier, or over its head to look back along it. */
    const place = (ahead: THREE.Vector3, view: 0 | 1) => {
      const mirrored = view === 1;
      const back = (mirrored ? 0.02 : 0.3) * this.scale * (far / this.scale) ** 0.6 * behind;
      // The camera clears every hill between it and the glacier.
      const hills = this.surface(new Float32Array([0.35, 0.7, 1, 1.3].flatMap((share) =>
        focus.clone().addScaledVector(ahead, -back * share * (1 - globe)).normalize().toArray())));
      this.rises[view] += (Math.max(0, ...hills.map((hill) => hill - ground)) * behind - this.rises[view]) * settle;
      this.camera.position.copy(focus)
        .multiplyScalar(1 + this.lift + this.rises[view] + (mirrored ? 0.34 : 0.62 - 0.28 * smoothstep(far, 0.5 * this.scale, 3 * this.scale) * behind) * far)
        .addScaledVector(ahead, -back);
      this.camera.up.copy(focus).multiplyScalar(behind).addScaledVector(ahead, this.mapNow).normalize();
      this.camera.lookAt(focus.clone().multiplyScalar(1 + this.lift).addScaledVector(ahead, (mirrored ? 0.7 : 0.12) * Math.min(far, 1) * behind));
    };
    place(forward, 0);
    if (this.fancy) {
      this.fancy.light(climate, focus, this.camera.position, far, globe);
    } else {
      const sky = skyColor(climate).lerp(SPACE, globe);
      this.scene.background = sky;
      bendUniforms.hazeColor.value.copy(sky);
      bendUniforms.hazeDensity.value = (0.55 / far) * (1 - globe);
    }
    bendUniforms.hazeDensity.value *= behind;

    const { clientWidth, clientHeight } = this.renderer.domElement;
    const drawn = this.renderer.getSize(new THREE.Vector2());
    if (drawn.x !== clientWidth || drawn.y !== clientHeight) this.renderer.setSize(clientWidth, clientHeight, false);
    const glass = this.mirror && !this.map && globe === 0 ? this.glass() : undefined;
    if (glass) {
      // Drawn in a corner of the screen and copied, before the view ahead covers it.
      place(forward.clone().negate(), 1);
      this.camera.aspect = glass.width / glass.height;
      this.camera.updateProjectionMatrix();
      this.renderer.setViewport(0, 0, glass.width, glass.height);
      this.renderer.setScissor(0, 0, glass.width, glass.height);
      this.renderer.setScissorTest(true);
      this.renderer.render(this.scene, this.camera);
      this.renderer.setScissorTest(false);
      this.renderer.setViewport(0, 0, clientWidth, clientHeight);
      const ratio = this.renderer.getPixelRatio();
      const [wide, high] = [Math.floor(glass.width * ratio), Math.floor(glass.height * ratio)];
      if (this.rear.width !== wide || this.rear.height !== high) [this.rear.width, this.rear.height] = [wide, high];
      const canvas = this.renderer.domElement;
      this.rear.getContext("2d")!.drawImage(canvas, 0, canvas.height - high, wide, high, 0, 0, wide, high);
      place(forward, 0);
    }
    this.camera.aspect = clientWidth / clientHeight;
    this.camera.updateProjectionMatrix();
    this.renderer.render(this.scene, this.camera);
    for (const strike of this.strikes) strike.age += seconds;
    this.strikes = this.strikes.filter(({ age }) => age < STRIKE);
    for (const float of this.floats) float.age += seconds;
    this.floats = this.floats.filter(({ age }) => age < FLOAT);
    this.drawMarks(pos, prizes);
    if (glass) this.drawMirror(glass);
  }

  /** Where the mirror hangs, in pixels. */
  private glass() {
    const { clientWidth, clientHeight } = this.renderer.domElement;
    const width = Math.round(Math.min(clientWidth * 0.42, 620));
    return { x: (clientWidth - width) / 2, y: 16, width, height: Math.round(Math.min(width * 0.36, clientHeight * 0.3)) };
  }

  private drawMirror({ x, y, width, height }: { x: number; y: number; width: number; height: number }) {
    const ctx = this.marks;
    ctx.save();
    ctx.beginPath();
    ctx.roundRect(x, y, width, height, 24);
    ctx.lineWidth = 8;
    ctx.strokeStyle = "#0a121d";
    ctx.stroke();
    ctx.clip();
    // As in a real mirror, what is on the left stays on the left.
    ctx.translate(x + width, y);
    ctx.scale(-1, 1);
    ctx.drawImage(this.rear, 0, 0, width, height);
    ctx.restore();
  }

  /** Numbers, signals and the glacier's eyes, drawn over the 3D view. */
  private drawMarks(pos: THREE.Vector3, prizes: ReturnType<typeof readPrizes>) {
    const { size, tileWidth } = this;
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

    const guide = this.skin === "wild" ? this.guide : 1;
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

    const lift = this.surface(new Float32Array(pos.toArray()))[0];
    const head = place(pos, lift);
    const ring = 0.6 * tileWidth + 0.6 * size;
    const ground = this.surface(new Float32Array(prizes.flatMap((prize) => prize.pos.toArray())));
    prizes.forEach(({ kind, pos: spot }, i) => {
      // The lit skins have real boulders.
      const at = kind < FIRST_PATCH && !this.fancy && place(spot, ground[i]);
      if (!at || at.clear < 0.1 || at.scale * tileWidth < 6) return;
      ctx.globalAlpha = at.clear;
      const wide = at.scale * tileWidth * BOULDER;
      const shade = ctx.createRadialGradient(at.x - wide * 0.35, at.y - wide * 0.4, wide * 0.1, at.x, at.y, wide);
      shade.addColorStop(0, "#e8ddd2");
      shade.addColorStop(0.45, PRIZES[kind].color);
      shade.addColorStop(1, "#2c2530");
      ctx.beginPath();
      ctx.arc(at.x, at.y, wide, 0, 2 * Math.PI);
      ctx.fillStyle = shade;
      ctx.fill();
      ctx.lineWidth = 1.5;
      ctx.strokeStyle = "#1d2433";
      ctx.stroke();
      ctx.globalAlpha = 1;
    });
    ctx.globalAlpha = guide;

    // Red and pointing up over the stronger, green and pointing down over the weaker.
    for (const rival of this.rivals) {
      if (rival.pos.distanceTo(pos) > 0.6 || Math.max(rival.widths, this.game.widths) < FIGHTS_AT) continue;
      const at = place(rival.pos, this.surface(new Float32Array(rival.pos.toArray()))[0] + tileWidth * (0.9 + 0.3 * rival.widths));
      if (!at || at.clear < 0.15) continue;
      ctx.globalAlpha = Math.min(at.clear * 1.5, 1) * guide;
      const stronger = rival.mass > this.game.mass;
      const up = stronger ? -10 : 10;
      ctx.beginPath();
      ctx.moveTo(at.x, at.y + up);
      ctx.lineTo(at.x - 11, at.y - up * 0.8);
      ctx.lineTo(at.x + 11, at.y - up * 0.8);
      ctx.closePath();
      ctx.lineWidth = 4;
      ctx.strokeStyle = "#0a121d";
      ctx.stroke();
      ctx.fillStyle = stronger ? "#ff5a44" : "#7fe08f";
      ctx.fill();
    }
    ctx.globalAlpha = guide;

    // An arrow beside the head for the strongest things it senses; stronger signals are larger.
    const sensed = prizes.filter(({ signal }) => signal > 0).sort((a, b) => b.signal - a.signal).slice(0, ARROWS);
    for (const { kind, signal, pos: spot } of sensed) {
      const toward = head && ring * head.scale > 25 && place(pos.clone().addScaledVector(spot.clone().projectOnPlane(pos).normalize(), ring).normalize(), lift);
      if (!toward || !head) continue;
      const long = 5 + 9 * signal;
      ctx.save();
      ctx.translate(toward.x, toward.y);
      ctx.rotate(Math.atan2(toward.y - head.y, toward.x - head.x));
      ctx.beginPath();
      ctx.moveTo(long, 0);
      ctx.lineTo(-long * 0.6, long * 0.7);
      ctx.lineTo(-long * 0.6, -long * 0.7);
      ctx.closePath();
      ctx.fillStyle = PRIZES[kind].color;
      ctx.strokeStyle = "#1d2433";
      ctx.lineWidth = 1.5;
      ctx.fill();
      ctx.stroke();
      ctx.restore();
    }

    // Without a path, a ring beats on the best place to click.
    if (planned < 2 && !this.game.is_over) {
      const goal = sensed[0]?.pos ?? pos.clone().addScaledVector(this.body.axis, 5 * tileWidth).normalize();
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
      }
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
    // A flash and a ring of dust where an asteroid struck.
    for (const { at: spot, radius, age } of this.strikes) {
      const at = place(spot, this.surface(new Float32Array(spot.toArray()))[0]);
      if (!at) continue;
      const t = age / STRIKE;
      const wide = Math.max(at.scale * radius * 1.6, 12) * Math.sqrt(t);
      ctx.beginPath();
      ctx.ellipse(at.x, at.y, wide, wide * Math.max(at.facing, 0.15), 0, 0, 2 * Math.PI);
      ctx.fillStyle = `rgba(255, 214, 150, ${0.7 * (1 - t) ** 2})`;
      ctx.fill();
      ctx.lineWidth = 4;
      ctx.strokeStyle = `rgba(255, 244, 220, ${1 - t})`;
      ctx.stroke();
    }

    ctx.globalAlpha = guide;
    // Over the arrows, which can cover the first few.
    this.board.path.forEach((tile, i) => mark(tile, i + 1));
    ctx.globalAlpha = 1;

    if (this.fancy) return;
    // Eyes, so that heads are easy to find.
    this.drawEyes(ctx, place, pos, this.body.axis, size);
    this.others.forEach((body) => {
      if (body.mesh.visible && body.size) this.drawEyes(ctx, place, body.tip, body.axis, body.size);
    });
  }

  private drawEyes(
    ctx: CanvasRenderingContext2D,
    place: (dir: THREE.Vector3, lift?: number) => { x: number; y: number; scale: number } | undefined,
    pos: THREE.Vector3, axis: THREE.Vector3, size: number,
  ) {
    const right = axis.clone().cross(pos);
    for (const sideways of [-0.27, 0.27]) {
      const eye = (ahead: number) => place(pos.clone().addScaledVector(axis, size * ahead).addScaledVector(right, size * sideways).normalize(), 0.14 * this.tileWidth);
      for (const [ahead, share, color] of [[-1.15, 0.2, "#ffffff"], [-1.06, 0.11, "#1d2433"]] as const) {
        const at = eye(ahead);
        if (!at) continue;
        ctx.fillStyle = color;
        ctx.beginPath();
        ctx.arc(at.x, at.y, at.scale * size * share, 0, 2 * Math.PI);
        ctx.fill();
      }
    }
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

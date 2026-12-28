import * as THREE from "three";
import type { Game } from "../pkg/sim.js";
import { bendPoint, bendUniforms, pick } from "./bend";
import type { Board } from "./board";
import { Body, HEAD_LENGTH } from "./body";
import { drawnHeights, Fancy } from "./fancy";
import { flashPeaks, Ground } from "./ground";
import { type Climate, PICKUPS, readClimate, skyColor } from "./look";
import { landUniforms } from "./materials";

/** How much larger than life the planet looks from close by. */
const APPARENT_RADIUS = 20;
/** Furthest view, where the whole globe shows. */
const FURTHEST = 6;
/** Pointing this close to a pickable hexagon, in pixels, is close enough. */
const SNAP = 20;
const SPACE = new THREE.Color("#0b1026");
/** Pointer travel, in pixels, that turns a click into a drag. */
const DRAG = 5;
const { smoothstep } = THREE.MathUtils;

/** A drop's icon on a coloured disc, drawn once: emoji are slow to draw at ever-changing sizes. */
const BADGES = PICKUPS.map(({ color, icon }) => {
  const badge = document.createElement("canvas");
  badge.width = badge.height = 128;
  const ctx = badge.getContext("2d")!;
  ctx.fillStyle = color;
  ctx.strokeStyle = "#1d2433";
  ctx.lineWidth = 7;
  ctx.arc(64, 64, 59, 0, 2 * Math.PI);
  ctx.fill();
  ctx.stroke();
  ctx.font = "70px system-ui, sans-serif";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillStyle = "#000";
  ctx.fillText(icon, 64, 69);
  return badge;
});

/** The 3D view of one planet. Call dispose() before making another on the same renderer. */
export class PlanetScene {
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(70, 1, 0.01, 60);
  private ground: Ground;
  private body: Body;
  private fancy: Fancy | undefined;
  private climate: Climate;
  private tileWidth: number;
  /** Relative to the closest view, which backs away as the glacier widens. */
  private zoom = 1;
  private zoomNow = 1;
  private closest = 0;
  private size = 0;
  /** The point in view and which way is up the screen. */
  private focus: THREE.Vector3 | undefined;
  private forward = new THREE.Vector3();
  /** The player has dragged the world away from the glacier. */
  adrift = false;
  private marks: CanvasRenderingContext2D;

  constructor(
    private renderer: THREE.WebGLRenderer,
    marks: HTMLCanvasElement,
    private game: Game,
    private board: Board,
    select: (tile: number) => void,
    fancy: boolean,
  ) {
    this.marks = marks.getContext("2d")!;
    this.climate = readClimate(game);
    this.tileWidth = game.tile_width;
    // The fancy skin is lit and works in linear light; flash colours go to the screen as written.
    renderer.toneMapping = fancy ? THREE.ACESFilmicToneMapping : THREE.NoToneMapping;
    renderer.toneMappingExposure = 1.05;
    renderer.outputColorSpace = fancy ? THREE.SRGBColorSpace : THREE.LinearSRGBColorSpace;
    this.ground = new Ground(game, board, fancy);
    this.body = new Body(fancy, this.tileWidth, this.surface);
    this.scene.add(this.ground.mesh, this.body.mesh);
    if (fancy) {
      this.fancy = new Fancy(board, this.tileWidth);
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
      return pick(ray.ray);
    };
    const aim = (dir: THREE.Vector3) => {
      const distance = this.camera.position.distanceTo(bendPoint(dir, 0));
      return board.aim(dir, (SNAP * distance) / this.focal());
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
        return board.hover(dir && !onHead(dir) ? aim(dir) : undefined);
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
      else select(aim(dir));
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
    this.fancy ? drawnHeights(this.game.sample_heights(dirs), this.climate) : new Float32Array(dirs.length / 3);

  /** Pixels per unit of length, one unit away. */
  private focal() {
    return this.renderer.domElement.clientHeight / 2 / Math.tan((this.camera.fov / 2) * THREE.MathUtils.DEG2RAD);
  }

  /** Follows the game after it has moved on: worn ground, drops and climate. */
  refresh(everything = false) {
    this.climate = readClimate(this.game);
    this.fancy?.placeDrops(this.surface);
    if (everything) return this.ground.reshape();
    if (!this.fancy) return;
    const pos = new THREE.Vector3().fromArray(this.game.position());
    const near = Math.cos(this.game.size * (HEAD_LENGTH + 1) + 2 * this.tileWidth);
    this.ground.reshape(this.board.centres.flatMap((c, tile) => (c.dot(pos) > near ? [tile] : [])));
  }

  /** Turns the world so the point under the pointer roughly follows it. */
  private drag(dx: number, dy: number) {
    if (!this.focus) return;
    this.adrift = true;
    const reach = this.camera.position.distanceTo(this.focus) / this.focal();
    const right = this.forward.clone().cross(this.focus);
    this.focus.addScaledVector(right, -dx * reach).addScaledVector(this.forward, dy * reach).normalize();
    this.forward.projectOnPlane(this.focus).normalize();
  }

  /** Goes back to following the glacier. */
  recenter() {
    this.adrift = false;
  }

  render(pos: THREE.Vector3, heading: THREE.Vector3, seconds: number) {
    this.zoomNow += (this.zoom - this.zoomNow) * (1 - Math.exp(-6 * seconds));
    if (!this.focus) {
      this.focus = pos.clone();
      this.forward.copy(heading);
    } else if (!this.adrift) {
      const step = 1 - Math.exp(-6 * seconds);
      this.focus.lerp(pos, step).normalize();
      this.forward.lerp(heading, step).projectOnPlane(this.focus).normalize();
    }
    // Grow and shrink smoothly as the glacier gains or loses a width.
    const settle = this.size ? 1 - Math.exp(-3 * seconds) : 1;
    const { widths } = this.game;
    const size = Math.max(this.game.size, 0.32 * this.tileWidth); // a new droplet would be a speck
    this.size += (size - this.size) * settle;
    this.closest += ((this.tileWidth / 0.087) * (1 + 0.35 * widths) - this.closest) * settle;
    const { focus, forward } = this;
    const far = Math.min(this.zoomNow * this.closest, FURTHEST);
    // Past a certain height the land curls back into the true globe.
    const globe = smoothstep(far, 2.2, 4.6);
    bendUniforms.bendAt.value.copy(focus);
    bendUniforms.bendRadius.value = Math.exp(Math.log(APPARENT_RADIUS) * (1 - globe));
    landUniforms.viewScale.value = far;
    landUniforms.time.value = (landUniforms.time.value + Math.min(seconds, 0.1)) % 1000;
    landUniforms.frozen.value += (Number(widths > 0) - landUniforms.frozen.value) * settle;

    this.ground.paint();
    this.body.update(pos, heading, this.size, this.game.length, widths, this.game.trail());

    this.camera.near = 0.02 * far;
    this.camera.far = 60;
    this.camera.position.copy(focus).addScaledVector(focus, 0.34 * far).addScaledVector(forward, -0.3 * far ** 0.6);
    this.camera.up.copy(focus);
    this.camera.lookAt(focus.clone().addScaledVector(forward, 0.12 * Math.min(far, 1)));
    if (this.fancy) {
      this.fancy.light(this.climate, focus, this.camera.position, far, globe);
    } else {
      const sky = skyColor(this.climate).lerp(SPACE, globe);
      this.scene.background = sky;
      bendUniforms.hazeColor.value.copy(sky);
      bendUniforms.hazeDensity.value = (0.55 / far) * (1 - globe);
    }

    const { clientWidth, clientHeight } = this.renderer.domElement;
    const drawn = this.renderer.getSize(new THREE.Vector2());
    if (drawn.x !== clientWidth || drawn.y !== clientHeight) this.renderer.setSize(clientWidth, clientHeight, false);
    this.camera.aspect = clientWidth / clientHeight;
    this.camera.updateProjectionMatrix();
    this.renderer.render(this.scene, this.camera);
    this.drawMarks(pos, heading, far);
  }

  /** Numbers, drops and the glacier's eyes, drawn over the 3D view. */
  private drawMarks(pos: THREE.Vector3, heading: THREE.Vector3, far: number) {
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

    const heights = this.surface(new Float32Array([...this.board.path, ...this.board.preview].flatMap((tile) => this.board.centres[tile].toArray())));
    const number = (tile: number, n: number) => {
      const at = place(this.board.centres[tile], heights[n - 1]);
      const pixels = at ? Math.round(Math.min(at.scale * tileWidth * 0.46, 26)) : 0;
      if (!at || pixels < 7 || at.facing < 0.2) return;
      ctx.font = `bold ${pixels}px system-ui, sans-serif`;
      ctx.fillStyle = "#ffffff";
      ctx.fillText(String(n), at.x, at.y);
    };

    const lift = this.surface(new Float32Array(pos.toArray()))[0];
    const head = place(pos, lift);
    const inView = Math.cos(Math.min(3 * far, Math.PI));
    const ring = 0.6 * tileWidth + 0.6 * size;
    for (const { kind, size: big, signal, pos: drop } of this.board.pickups) {
      const at = !this.fancy && drop.dot(bendAt.value) > inView ? place(drop, 0.14 * tileWidth) : undefined;
      if (at && at.clear > 0.1) {
        const radius = at.scale * 0.24 * tileWidth * Math.sqrt(big);
        ctx.globalAlpha = at.clear;
        ctx.drawImage(BADGES[kind], at.x - radius, at.y - radius, radius * 2, radius * 2);
        ctx.globalAlpha = 1;
      }
      // An arrow beside the head for every drop it senses; stronger signals are larger.
      const toward = signal > 0 && head && ring * head.scale > 25 && place(pos.clone().addScaledVector(drop.clone().projectOnPlane(pos).normalize(), ring).normalize(), lift);
      if (toward) {
        const long = 5 + 9 * signal;
        ctx.save();
        ctx.translate(toward.x, toward.y);
        ctx.rotate(Math.atan2(toward.y - head.y, toward.x - head.x));
        ctx.beginPath();
        ctx.moveTo(long, 0);
        ctx.lineTo(-long * 0.6, long * 0.7);
        ctx.lineTo(-long * 0.6, -long * 0.7);
        ctx.closePath();
        ctx.fillStyle = PICKUPS[kind].color;
        ctx.strokeStyle = "#1d2433";
        ctx.lineWidth = 1.5;
        ctx.fill();
        ctx.stroke();
        ctx.restore();
      }
    }

    // Over the arrows, which crowd the first few.
    this.board.path.forEach((tile, i) => number(tile, i + 1));
    this.board.preview.forEach((tile, i) => number(tile, this.board.path.length + i + 1));

    if (this.fancy) return;
    // Eyes, so the head is easy to find.
    const right = heading.clone().cross(pos);
    for (const sideways of [-0.27, 0.27]) {
      const eye = (ahead: number) => place(pos.clone().addScaledVector(heading, size * ahead).addScaledVector(right, size * sideways).normalize(), 0.004);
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

import { Vector3 } from "three";
import { text } from "./params";
import type { Game } from "../pkg/sim.js";
import type { Board } from "./board";
import { FROST, FROSTED, HIGH, LEVELS, LOW, PATH, readMeteorites, readRivals, signOf } from "./look";

const MAP_SIZE = 300;
let mapDirections: Float32Array | undefined;
function directionsForMap() {
  if (mapDirections) return mapDirections;
  const dirs = mapDirections = new Float32Array(MAP_SIZE * MAP_SIZE * 3);
  for (let i = 0; i < MAP_SIZE * MAP_SIZE; i++) {
    const x = ((i % MAP_SIZE) + 0.5) / MAP_SIZE * 2 - 1;
    const y = 1 - ((Math.floor(i / MAP_SIZE) + 0.5) / MAP_SIZE) * 2;
    const far = Math.min(x * x + y * y, 1);
    const spread = 2 * Math.sqrt(1 - far);
    dirs[i * 3] = x * spread;
    dirs[i * 3 + 1] = y * spread;
    dirs[i * 3 + 2] = 1 - 2 * far;
  }
  return dirs;
}

/** The view the map is drawn for: the glacier in the middle, travelling up. */
interface Frame { at: Vector3; ahead: Vector3; right: Vector3 }

/** Where a direction is on the map, from -1 to 1 across and up. Areas stay true, and the far side
 *  of the planet lies around the rim. */
function toMap(d: Vector3, { at, ahead, right }: Frame): [number, number] {
  const [x, y, z] = [d.dot(right), d.dot(ahead), d.dot(at)];
  const scale = Math.sqrt((1 - Math.min(z, 1)) / 2) / (Math.hypot(x, y) || 1);
  return [x * scale, y * scale];
}

/** The whole planet at a glance, turned the way the glacier travels. */
export class PlanetMap {
  private ctx: CanvasRenderingContext2D;
  private land = document.createElement("canvas");
  /** The direction of each pixel for the glacier, and which hexagon that is. */
  private directions = directionsForMap();
  private tiles: Uint32Array = new Uint32Array();
  private frame: Frame = { at: new Vector3(), ahead: new Vector3(), right: new Vector3() };
  private painted = -1;

  constructor(private canvas: HTMLCanvasElement, private game: Game, private board: Board) {
    this.ctx = canvas.getContext("2d")!;
    this.land.width = this.land.height = MAP_SIZE;
  }

  /** Turns the map once the glacier has moved or turned enough to see. */
  private turn(at: Vector3, heading: Vector3) {
    if (this.frame.at.distanceTo(at) < 0.01 && this.frame.ahead.distanceTo(heading) < 0.05) return;
    const ahead = heading.clone().projectOnPlane(at).normalize();
    this.frame = { at: at.clone(), ahead, right: ahead.clone().cross(at) };
    this.tiles = this.game.tiles_around(this.directions, new Float32Array(at.toArray()), new Float32Array(ahead.toArray()));
    this.painted = -1;
  }

  private paint() {
    if (this.painted === this.board.version) return;
    this.painted = this.board.version;
    const image = new ImageData(this.land.width, this.land.height);
    const { data } = this.board;
    this.tiles.forEach((tile, i) => {
      const [kind, level] = [data[tile * 4], Math.min((data[tile * 4 + 1] % FROSTED) / LEVELS, 1)];
      const white = data[tile * 4 + 1] < FROSTED ? 0 : FROST;
      const [low, high] = [LOW[kind], HIGH[kind]];
      image.data[i * 4] = ((low.r + (high.r - low.r) * level) * (1 - white) + white) * 255;
      image.data[i * 4 + 1] = ((low.g + (high.g - low.g) * level) * (1 - white) + white) * 255;
      image.data[i * 4 + 2] = ((low.b + (high.b - low.b) * level) * (1 - white) + white) * 255;
      image.data[i * 4 + 3] = 255;
    });
    this.land.getContext("2d")!.putImageData(image, 0, 0);
  }

  /** `focus` is the point in view, which may not be the glacier. */
  draw(pos: Vector3, heading: Vector3, focus: Vector3) {
    this.turn(pos, heading);
    this.paint();
    const { ctx } = this;
    const { width } = this.canvas;
    const middle = width / 2;
    // Canvas pixels per pixel on screen.
    const px = width / (this.canvas.clientWidth || width);
    ctx.clearRect(0, 0, width, width);
    ctx.save();
    ctx.beginPath();
    ctx.arc(middle, middle, middle, 0, 2 * Math.PI);
    ctx.clip();
    ctx.drawImage(this.land, 0, 0);
    ctx.restore();
    const spot = (d: Vector3): [number, number] => {
      const [x, y] = toMap(d, this.frame);
      return [middle * (1 + x), middle * (1 - y)];
    };
    const dot = (d: Vector3, radius: number, color: string) => {
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.arc(...spot(d), radius * px, 0, 2 * Math.PI);
      ctx.fill();
    };
    for (const { pos: at, color } of readMeteorites(this.game)) {
      dot(at, 4, "#ffffff");
      dot(at, 3, color);
    }
    for (const tile of this.game.portals()) {
      dot(this.board.centre(tile), 7, "#ffffff");
      dot(this.board.centre(tile), 5, text("models", "PORTAL").split(" ")[0]);
    }
    for (const tile of this.board.path) dot(this.board.centre(tile), 1, `#${PATH.getHexString()}`);
    for (const rival of readRivals(this.game)) {
      dot(rival.pos, 5, "#1d2433");
      dot(rival.pos, 3.5, signOf(rival));
    }
    // The glacier, pointing the way it travels.
    ctx.beginPath();
    for (const [x, y] of [[0, -8], [5, 5], [-5, 5]]) ctx.lineTo(middle + x * px, middle + y * px);
    ctx.closePath();
    ctx.fillStyle = "#86d3f2";
    ctx.strokeStyle = "#1d2433";
    ctx.lineWidth = 2 * px;
    ctx.stroke();
    ctx.fill();
    if (focus.distanceTo(pos) < 0.03) return;
    ctx.strokeStyle = "#ffffff";
    ctx.beginPath();
    ctx.arc(...spot(focus), 7 * px, 0, 2 * Math.PI);
    ctx.stroke();
  }
}

import { Vector3 } from "three";
import type { Game } from "../pkg/sim.js";
import { type Board, MAGMA } from "./board";
import { PATH, PICKUPS } from "./look";

/** Pointing this close to a pickable hexagon, in pixels, is close enough. */
const SNAP = 20;

// Longitude runs left to right and latitude bottom to top, with north along +y.
function toDirection(x: number, y: number): [number, number, number] {
  const lon = (x - 0.5) * 2 * Math.PI;
  const lat = (0.5 - y) * Math.PI;
  return [Math.cos(lat) * Math.cos(lon), Math.sin(lat), -Math.cos(lat) * Math.sin(lon)];
}

function toMap(d: Vector3): [number, number] {
  return [Math.atan2(-d.z, d.x) / (2 * Math.PI) + 0.5, 0.5 - Math.asin(Math.max(-1, Math.min(1, d.y))) / Math.PI];
}

/** The 2D map. Click a hexagon to pick it, or drag to pick them one after another. */
export class PlanetMap {
  private ctx: CanvasRenderingContext2D;
  private land = document.createElement("canvas");
  /** Which hexagon covers each pixel, and whether the pixel is on its edge. */
  private tiles: Uint32Array;
  private edges: Uint8Array;
  private painted = -1;

  constructor(
    private canvas: HTMLCanvasElement,
    game: Game,
    private board: Board,
    select: (tile: number) => void,
    recenter: () => void,
  ) {
    this.ctx = canvas.getContext("2d")!;
    const { width, height } = canvas;
    this.land.width = width;
    this.land.height = height;
    const directions = new Float32Array(width * height * 3);
    for (let i = 0; i < width * height; i++) {
      directions.set(toDirection(((i % width) + 0.5) / width, (Math.floor(i / width) + 0.5) / height), i * 3);
    }
    this.tiles = game.tiles_at(directions);
    this.edges = Uint8Array.from(this.tiles, (tile, i) =>
      Number(tile !== this.tiles[i + 1] || tile !== (this.tiles[i + width] ?? tile)));

    const under = (e: PointerEvent): number => {
      const dir = new Vector3(...toDirection(e.offsetX / canvas.clientWidth, e.offsetY / canvas.clientHeight));
      return board.aim(dir, (SNAP / canvas.clientWidth) * 2 * Math.PI);
    };
    let pressed = false;
    canvas.onpointerdown = (e) => {
      canvas.setPointerCapture(e.pointerId);
      pressed = true;
      const tile = under(e);
      if (tile === game.tile) recenter();
      else select(tile);
    };
    canvas.onpointermove = (e) => {
      const tile = under(e);
      if (!pressed) board.hover(tile);
      else if (!board.path.includes(tile) && board.canAdd(tile)) select(tile);
    };
    canvas.onpointerup = canvas.onpointercancel = () => (pressed = false);
    canvas.onpointerleave = () => board.hover(undefined);
  }

  private paint() {
    if (this.painted === this.board.version) return;
    this.painted = this.board.version;
    const { width, height } = this.land;
    const image = new ImageData(width, height);
    const pixels = new Uint32Array(image.data.buffer);
    const { data, centres } = this.board;
    // Hexagons are only a few pixels wide here, so their edges are drawn lightly.
    const shades = [1, 0.9].map((shade) => centres.map((_, tile) => {
      const pink = (data[tile * 4 + 3] % MAGMA) / 127;
      const mix = (k: number, path: number) => (data[tile * 4 + k] * (1 - pink) + path * 255 * pink) * shade;
      return 0xff000000 + (mix(2, PATH.b) << 16) + (mix(1, PATH.g) << 8) + Math.floor(mix(0, PATH.r));
    }));
    for (let i = 0; i < pixels.length; i++) pixels[i] = shades[this.edges[i]][this.tiles[i]];
    this.land.getContext("2d")!.putImageData(image, 0, 0);
  }

  draw(pos: Vector3, heading: Vector3) {
    this.paint();
    const { ctx } = this;
    const { width, height } = this.canvas;
    ctx.drawImage(this.land, 0, 0);
    // Canvas pixels per pixel on screen, so marks keep their size when the map is enlarged.
    const px = width / (this.canvas.clientWidth || width);
    const dot = (d: Vector3, radius: number, color: string) => {
      const [x, y] = toMap(d);
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.arc(x * width, y * height, radius * px, 0, 2 * Math.PI);
      ctx.fill();
    };

    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.font = `${12 * px}px system-ui, sans-serif`;
    for (const tile of this.board.peaks) {
      const [x, y] = toMap(this.board.centres[tile]);
      ctx.fillText("⛰️", x * width, y * height);
    }
    for (const { kind, size, signal, pos: at } of this.board.pickups) {
      if (signal <= 0) continue; // only what the glacier can sense
      const radius = 3 * Math.sqrt(size);
      dot(at, radius + 1, "#1d2433");
      dot(at, radius, PICKUPS[kind].color);
    }
    // Hexagons are too small to number one by one.
    if (this.canvas.clientWidth > 700) {
      ctx.font = `bold ${11 * px}px system-ui, sans-serif`;
      ctx.lineWidth = 3 * px;
      ctx.strokeStyle = "#1d2433";
      ctx.fillStyle = "#ffffff";
      const planned = [...this.board.path, ...this.board.preview];
      planned.forEach((tile, i) => {
        if ((i + 1) % 10 && i + 1 !== planned.length) return;
        const [x, y] = toMap(this.board.centres[tile]);
        ctx.strokeText(String(i + 1), x * width, y * height);
        ctx.fillText(String(i + 1), x * width, y * height);
      });
    }
    dot(pos, 6, "#1d2433");
    dot(pos, 4.5, "#86d3f2");
    dot(pos.clone().addScaledVector(heading, 0.06).normalize(), 2.5, "#1d2433");
  }
}

// Everything that people and animals add to the land: herds, buildings, roads and the cars on them.
import * as THREE from "three";
import type { Game } from "../pkg/sim.js";
import { linear } from "./look";
import { MOST, Standing } from "./models";
import { text } from "./params";

/** Planet minutes from a road to its first cars, the hexagons between cars, and how many they go each second. */
const CARS_AFTER = 1.2;
const CAR_SPACE = 4;
const CAR_SPEED = 1.6;
/** Buildings by stage, of which the first is number 4. See Life in life.rs. */
const KINDS = ["town", "city", "metropolis", "future", "mega"] as const;
const TINTS = text("models", "CAR").split(" ").map((color) => linear(new THREE.Color(color)));
/** Seconds between looks at the planet: buildings and roads change slowly. */
const LOOK_EVERY = 0.4;

export class People {
  private buildings: Standing[];
  private herds: Standing;
  private roads: Standing;
  private cars: Standing;
  /** Where each herd is drawn, on its way to where it is. */
  private roaming = new Map<number, THREE.Vector3>();
  /** The roads that have cars, as points on the ground. */
  private busy: THREE.Vector3[][] = [];
  private next = 0;
  private time = 0;

  constructor(private game: Game, private tileWidth: number, private surface: (dirs: Float32Array) => Float32Array) {
    this.buildings = KINDS.map((kind) => new Standing(kind, tileWidth, kind === "mega" ? 5 * MOST : MOST));
    [this.herds, this.roads, this.cars] = (["animals", "road", "car"] as const).map((kind) => new Standing(kind, tileWidth));
  }

  get meshes() {
    return [...this.buildings, this.herds, this.roads, this.cars].map(({ mesh }) => mesh);
  }

  /** `reach` is how far around the point in view anything shows. */
  update({ x, y, z }: THREE.Vector3, reach: number, seconds: number) {
    this.time += seconds;
    this.next -= seconds;
    // Small things are lost to sight from far away.
    const near = reach < 0.9;
    if (this.next <= 0) {
      this.next = LOOK_EVERY;
      this.build(this.game.buildings(x, y, z, Math.min(reach, 0.8)));
      this.pave(near ? this.game.roads(x, y, z, Math.min(reach, 0.35)) : new Float32Array());
    }
    this.roam(near ? this.game.herds(x, y, z, Math.min(reach, 0.35)) : new Float32Array(), seconds);
    this.drive();
  }

  private build(list: Float32Array) {
    const places: number[][] = KINDS.map(() => []);
    const sizes: [number, number][][] = KINDS.map(() => []);
    for (let i = 0; i < list.length; i += 5) {
      const kind = list[i] - 4;
      places[kind].push(list[i + 1], list[i + 2], list[i + 3]);
      // The skyline rises toward the middle, and the more so the greater the city.
      const luck = Math.abs(Math.sin(list[i + 1] * 91234)) ** 2;
      sizes[kind].push([1.05, 0.6 + (0.5 + luck) * (0.3 + 0.55 * kind) * list[i + 4] ** 1.5]);
    }
    this.buildings.forEach((building, kind) => building.place(new Float32Array(places[kind]), this.surface, (i) => sizes[kind][i], true));
  }

  private pave(list: Float32Array) {
    const lines: [THREE.Vector3, THREE.Vector3][] = [];
    this.busy = [];
    for (let i = 0; i < list.length; ) {
      const [count, age] = [list[i], list[i + 1]];
      const dirs = list.slice(i + 2, i + 2 + 3 * count);
      const heights = this.surface(dirs);
      const points = Array.from(heights, (height, k) => new THREE.Vector3().fromArray(dirs, k * 3).multiplyScalar(1 + height));
      for (let k = 1; k < count; k++) lines.push([points[k - 1], points[k]]);
      if (age > CARS_AFTER) this.busy.push(points);
      i += 2 + 3 * count;
    }
    this.roads.along(lines, true);
  }

  private roam(list: Float32Array, seconds: number) {
    const seen = new Map<number, THREE.Vector3>();
    for (let i = 0; i < list.length; i += 4) {
      const to = new THREE.Vector3().fromArray(list, i + 1);
      const at = this.roaming.get(list[i]) ?? to.clone();
      seen.set(list[i], at.lerp(to, 1 - Math.exp(-2 * seconds)).normalize());
    }
    this.roaming = seen;
    this.herds.place(new Float32Array([...seen.values()].flatMap((at) => at.toArray())), this.surface, () => 2.2, true);
  }

  /** Cars go both ways, each keeping to its right. */
  private drive() {
    const lines: [THREE.Vector3, THREE.Vector3][] = [];
    for (const points of this.busy) {
      const long = points.length - 1;
      const cars = Math.ceil(long / CAR_SPACE);
      for (let car = 0; car < cars; car++) {
        const done = (this.time * CAR_SPEED * (0.8 + 0.4 * ((car * 0.618) % 1)) + car * CAR_SPACE) % long;
        const back = car % 2 === 1;
        const at = back ? long - done : done;
        const k = Math.min(Math.floor(at), long - 1);
        const [from, to] = back ? [points[k + 1], points[k]] : [points[k], points[k + 1]];
        const middle = points[k].clone().lerp(points[k + 1], at - k);
        const ahead = to.clone().sub(from).multiplyScalar(0.05);
        middle.addScaledVector(ahead.clone().cross(middle).normalize(), 0.04 * this.tileWidth);
        lines.push([middle.clone().sub(ahead), middle.add(ahead)]);
      }
    }
    this.cars.along(lines, false, (i) => TINTS[i % TINTS.length]);
  }
}

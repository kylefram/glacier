// Players and the server each compute the planet themselves, so every build must agree on every bit.
import { deepStrictEqual } from "node:assert";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { Game, initSync } from "./pkg/sim.js";

initSync({ module: readFileSync(new URL("./pkg/sim_bg.wasm", import.meta.url)) });
// The same as World::default() and seed 5 in sim/examples/fingerprint.rs.
const game = new Game(5, new Float32Array([1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 0, 20, 0.5]), 0, 0);
const browser = [1, 2, 3, 4].map(() => {
  for (let i = 0; i < 7500; i++) game.tick();
  return game.fingerprint().toString(16).padStart(8, "0");
});
const cargo = ["run", "-q", "--release", "--example", "fingerprint"];
const native = execFileSync("cargo", cargo, { cwd: new URL("../sim", import.meta.url), encoding: "utf8" });
deepStrictEqual(browser, native.trim().split("\n"));
console.log("Both builds agree:", ...browser);

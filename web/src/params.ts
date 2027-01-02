// Numbers and colours from params.csv, which the wasm module carries. Change them there.
import init, { params } from "../pkg/sim.js";

await init();
const rows = params().trim().split(/\r?\n/).slice(1).map((line) => {
  const [section, name, , value, ...meaning] = line.split(",");
  return { section, name, value, meaning: meaning.join(",").replace(/^"|"$/g, "") };
});

export const section = (section: string) => rows.filter((row) => row.section === section);

export function text(from: string, name: string): string {
  const row = section(from).find((row) => row.name === name);
  if (!row) throw new Error(`params.csv has no ${name} in ${from}`);
  return row.value;
}
export const number = (from: string, name: string) => Number(text(from, name));

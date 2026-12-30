// Playing on a server's planets. It sends who did what and how time passes, and the planet itself is computed here.
import { Game } from "../pkg/sim.js";

const query = new URLSearchParams(location.search);
/** ?server in the address plays on this computer's server, and ?server=wss://… on another. */
export const SERVER = query.has("server") ? query.get("server") || `ws://${location.hostname}:4004` : undefined;

/** Seconds that this copy may lie behind the server before it asks for the planet as it is now. */
export const TOO_LATE = 20;

/** Tells the server who this is. Anyone who knows it could play as them, so it never leaves this browser otherwise. */
function token(): Uint8Array {
  const key = "glacier2:me";
  try {
    const known = JSON.parse(localStorage.getItem(key) ?? "null");
    if (Array.isArray(known) && known.length === 16) return new Uint8Array(known);
  } catch {
    // Blocked or damaged: someone new.
  }
  const fresh = crypto.getRandomValues(new Uint8Array(16));
  try {
    localStorage.setItem(key, JSON.stringify([...fresh]));
  } catch {
    // Their glacier will not be theirs any more after a reload.
  }
  return fresh;
}
const me = SERVER ? token() : new Uint8Array(16);

export interface Line {
  send(order: number): void;
  close(): void;
}

/** Calls the server until it answers with a planet. `lost` tells when the connection breaks after that. */
export async function dial(world: string, wanted: () => boolean, lost: () => void): Promise<[Game, Line] | undefined> {
  while (wanted()) {
    const answer = await call(world, lost);
    if (answer) return answer;
    await new Promise((resolve) => setTimeout(resolve, 2000));
  }
}

function call(world: string, lost: () => void): Promise<[Game, Line] | undefined> {
  return new Promise((resolve) => {
    const socket = new WebSocket(SERVER!);
    socket.binaryType = "arraybuffer";
    let game: Game | undefined;
    let over = false;
    const line: Line = {
      send: (order) => socket.readyState === WebSocket.OPEN && socket.send(Game.pack(order) as BufferSource),
      close: () => ((over = true), socket.close()),
    };
    socket.onopen = () => socket.send(Game.hello(me, world)! as BufferSource);
    socket.onmessage = ({ data }) => {
      const bytes = new Uint8Array(data);
      if (over) return;
      if (game) return game.receive(bytes);
      game = Game.join(bytes);
      if (game) return resolve([game, line]);
      console.error("The server plays by other rules. Build it and the page from the same version.");
      line.close();
    };
    socket.onclose = () => {
      if (game && !over) lost();
      over = true;
      resolve(undefined);
    };
  });
}

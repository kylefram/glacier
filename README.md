# Glacier Simulator

A strategy game in which you are a glacier living through a planet's history. You begin as a bit of
permafrost near a pole and grow into an enormous glacier. You plot courses, outlive the heat, and in
time fight the others.

This is milestone 1: one player and 14 computer rivals, one planet at a time.

## Run

Needs [Rust](https://rustup.rs) with `rustup target add wasm32-unknown-unknown`, and Node. If `cargo`
is not found, open a new terminal or run `source ~/.cargo/env`.

```sh
cd web
npm install
npm run dev      # play at the address it prints
npm run wasm     # run in a second terminal after changing Rust code
npm run build    # production files in web/dist
cd ../sim && cargo test
```

`cargo run --example play` in `sim` plays whole games on 16 planets with a beginner, a casual and a skilled
player, and reports how long they last, what ends them, and how often they gain something. Use it to
judge changes to `params.csv`. It takes two or three minutes.

`?seed=5` in the address picks a galaxy and planet. The same seed always gives the same one.
Under `npm run dev`, the ⏩ button runs everything 3 times faster.

Progress is saved in the browser as the list of commands given, which are replayed on return.

## Layout

- `sim/`: every game rule, in Rust, with no graphics. `src/wasm.rs` is the only browser-facing file.
- `web/`: drawing, input and menus, in TypeScript with Three.js. No game rules here.

- `params.csv`: every number and colour that shapes the game, with what it means. This is the place to
  tune it. Run `npm run wasm` afterwards. `sim/build.rs` turns it into typed Rust constants, and stops
  with the line number if a value makes no sense. The display reads the same file.

## Design decisions

- Planets have no types. The state of the world is only how hot its sun is. The sun swings between hot
  and cold, differently each time, and finally expands. Planets
  start hot and dry.
- A planet starts as bare rock with 20 levels of altitude, mountain ranges, valleys and old craters.
  The land falls from the poles to the equator. Everything after that happens in turns, one each game
  second.
- It is colder toward the poles and higher up. Glaciers start near a pole. Snow spreads from the
  poles as the sun cools, and lingers where a glacier passed.
- All water comes from glaciers melting, faster the warmer it is. In a hot age there is none: what melts
  boils away and lakes dry up. The planet must cool below `WARM_AGE` for water to last. It runs
  downhill, often reaching the tropics long before the glacier. At a hollow it spreads from the lowest
  hexagon to the next into a lake, until it finds a way out over the lowest side.
- When an ice age ends, a deluge bursts from the sides of every glacier until the planet has warmed to
  `DELUGE_UNTIL`, half of it right behind the head. Where you stand then decides what is flooded. The water
  sinks away again (`SEEPAGE`) and leaves damp ground, where life spreads next.
- Meltwater leaves a glacier as rivers that sprout from its back, left and right in turn, and cut their way
  out of the ground it has chilled, so life grows up behind it.
- Rivers and lake shores wear the ground down slowly. Glaciers cut down to bedrock, deeper the faster
  they go. Only water softens it again, slowly, before anything can grow there.
- Damp rock turns to soil, and soil creeps on across the rock beside it, faster the warmer it is. Nothing
  makes the equator fill with life as such: it follows from enough glaciers sending meltwater there.
- Life begins only on damp soil beside water. From there settlements found others close by, so they grow
  in clusters. A city needs castles around it, and a citadel stands at the heart of many towns and
  cities, one to a region.
- Forests become, with time, farms around a castle, then a city among farmland, towns
  and highways, and at last a citadel with skybridges, on levelled ground inside a moat of magma.
- Volcanoes break out in the deepest lowlands, most of all while the planet is young, and for a short while
  in gullies that glaciers have cut `GULLY` levels deep. Magma creeps downhill a hexagon a turn and soon
  hardens, which raises the ground: into dull pumice by itself, and beside water into obsidian, at once and
  in sharper, higher ridges. The 12 pentagons are volcanoes for ever.
- A stone wall stands around the farmland of castles. Castles whose farmland touches share one wall around
  all of it. A citadel fills in its moat toward settlements within `JOIN` hexagons.
- Asteroids strike now and then. Small ones are common and huge ones rare. Each digs a crater and leaves
  one round boulder in it to absorb, stronger and sensed from further away the larger the crater.
- Glaciers can climb: slowly, less slowly when wider, and slower the steeper it is.
- Open sea slows a glacier to 30% and cuts its growth to a quarter. Frozen sea does neither.
- Magma never comes within 4 hexagons of a glacier by itself. Each new stretch the head enters melts one
  hexagon of width, and kills a glacier only one wide.
- A glacier is 1 or more wide, depending on its mass, with a
  triangular head. Wider ones sweep up what lies beside their path.
- One pace: about 3 seconds a hexagon. A planet lasts a little over an hour, with many ice ages and hot
  ages. Everything carries on while the game is closed.
- Early on the environment is the enemy: magma, and heat, which melts small glaciers away outside the
  poles and high ground. Later it is the other glaciers. Rivals hunt once they are 3 wide.
- No words on screen. What cannot be shown by the world itself is an icon, a number or a colour: the hexagon
  at the bottom left fills up toward the next width, a new age tints the edges of the screen, a red
  triangle marks a stronger rival and a green one a weaker, and a ring beats where to click first.
- Nothing pauses the game but the end of your glacier.
- Rivals follow the same rules as the player (`sim/src/traveller.rs`) and set off within 8 seconds.
- It should feel like a 4X game, with the third-person view keeping it personal.
- Planets are a pentakis dodecahedron divided into 491,510 hexagons and 12 pentagons. Glaciers leave
  each hexagon straight, slightly left or slightly right.
- Turn wait is how many hexagons must be crossed between turns; what it absorbs changes that by fractions.
- Clicking a hexagon leads the path on from its end, the quickest way there (`Glacier::route`), counting
  climbs, open sea and turns. It goes around magma unless the glacier can spare the width and the detour is long.
  Clicking on the path, or within `CUT_WITHIN` hexagons of it, cuts it back to there.
- The body stays where it was laid. Its tail draws back only as it melts, much faster in warm ages, or when a rival cuts it off, so
  a glacier can reach from the pole to the equator.
- A glacier can grow to any width. 2 wide takes 15 mass, and each hexagon more takes a bigger step than
  the last (`WIDER_AT` and `WIDER_CURVE`).
- Rock beside a glacier's cut breaks away in ledges, so its path becomes a canyon.
- A save is the list of the player's commands, which rebuilds the same planet exactly. The browser also
  keeps a snapshot of the whole game every minute, so only the time since needs playing again. Changing
  the rules makes snapshots unusable, and the planet is then rebuilt from its commands.
- Three skins. Wild is the default: blue ice, bare crags, dunes and black glass, with controls that fade
  away until touched. Detailed and Flash show every hexagon. In all of them the graphics card
  works out which hexagon each pixel is in, so the number of hexagons costs nothing to draw.
- The planet is drawn as if larger than it is (`web/src/bend.ts`), so the horizon looks nearly flat.
  The rules still use the real sphere. Zooming right out shows the true globe.
- The 12 pentagons are impassable peaks, and will become portals for space travel.
- The view and both maps always face the way the glacier travels. The small map shows the whole planet.
  Space shows a rear-view mirror. Clicking the small map opens the full-screen topographic map, with a line at every level of altitude.
- Every prize is a net gain, though some have a tradeoff. A forest pays out with its last hexagon, and a
  civilization, all of it, when its centre is taken. Life stops spreading where a glacier has touched it.
- Glaciers sense rocks and life nearby, cities from further away, so rivals race for the same ones.
  Only the three strongest signals get an arrow.
- When a glacier's head touches another glacier:
  - at the head, which is no more than 1.5 times the triangle at the front, the stronger absorbs the
    weaker, never a draw;
  - anywhere behind that cuts off the tail, but only for a glacier at least as wide. A slim one cannot
    bite through a wide one, and does better on the life that grows up around it. One cut takes at most
    `CUT_MOST` (35%) of the mass.
- Width slows a glacier (`HEFT`), so the small can outrun the large.
- New permafrost takes the place of rivals that are gone (`ARRIVALS`), about two minutes later.
- Cities and citadels are sensed from far off, to draw rivals together in a race for them.
- A glacier cuts its canyon under its body, not under its nose, or it would always be climbing out of it.
- While both glaciers are one hexagon wide they pass unharmed: at first the planet is enemy enough.
- Strength is size for now, so stealing tails wins later head-on meetings.
- More advanced civilizations are harder to absorb and give stronger powers.
- Everyone starts on a planet of the default size and speed. Absorbing the most advanced civilizations
  gives space travel, and with it a choice of planets: from small and fast ones, steered in real time, to
  huge ones played over days with more strategy. Size and pace then belong to each planet, where today
  they are the same for all (`params.csv` and `tiles.rs`).
- When a planet dies, glaciers with space travel escape and the rest restart as permafrost.

## Long-term vision

A new group of glaciers starts on a planet every minute or so. The survivors grow,
then fight to escape to another planet before volcanic eras or the dying sun destroy them.

## Next milestones

2. Shared planet: a Rust server running `sim`, several players, and rivals that pass for human.
3. Habitats, civilizations, powers such as splitting into several glaciers, glaciers
   absorbing each other, and volcanic eras that can destroy them.
4. Many planets: escaping a dying planet through the peaks, statistics for each server, and saved progress.

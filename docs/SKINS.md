# Making skins

For anyone, human or agent, who changes how the game looks. A skin changes the picture and nothing else: the
same clicks must give the same game.

There is **one look at a time**. No switch for skins exists, so a skin is a set of edits on its own branch. When
two should live side by side, the seam to build is a choice of `view`, `models` and `covers` rows in
`web/src/params.ts`, since nearly all colours are read through it.

## What a skin must keep

1. **It reads at a glance.** Nobody reads a word to play. Food is white, pale blue or green, danger is orange or red,
   and the pink path is unlike any ground. If you change one of these, change what it is told apart from too.
2. **No words on screen.** Icons, numbers and colours only. Every control keeps its `aria-label`.
3. **Glaciers are blocky,** like broken ice: not spiky, not smooth.
4. **Nothing on a glacier glides.** Ice is a block on a hexagon. It rises once, stays still and sinks when it thaws.
   Anything that is worked out anew in each frame will flicker.
5. **The same place always looks the same.** Take variety from the position or the number of the hexagon (`lookOf`,
   `scatter`, `hash`), never from `Math.random()`.
6. **60 frames a second** with a glacier of size 50.
7. **No rules.** Leave `sim/src` alone, and every row of `params.csv` outside the sections below.

## Where the look lives

Start at the top: most skins need only the first two rows.

| What | Where |
|---|---|
| Colours of the ground | `covers` in `params.csv`: two colours each, for the lowest and the highest ground |
| Colours of buildings, animals, roads, cars, rocks, portals | `models` in `params.csv` |
| Path, tints of rivals and of the ice left behind, signs over rivals | `PATH`, `RIVAL`, `DEAD`, `STRONGER`, `WEAKER` under `view` |
| Colour of each galaxy | the first value of the `galaxy` rows (the numbers after it are rules) |
| Colour of a sun as it ages | `sunColor()` in `web/src/worlds.ts`, and `sunColor` in `web/src/sky.ts` |
| How tall hills are drawn | `RELIEF` under `view` |
| Shapes of all that stands on the ground | `web/src/models.ts` |
| Shape, colour and thickness of ice | `block()`, `lookOf()`, `WHITE`, `BLUE`, `THICK` and `IceField` in `web/src/body.ts` |
| Patterns on the ground: hexagon lines, waves, lava, fields, map contours | `landMaterial()` in `web/src/materials.ts` |
| Sky, sunlight, haze, by heat and by age of the sun | `Sky.light()` in `web/src/sky.ts` |
| Exposure and tone | the constructor in `web/src/scene.ts` |
| Numbers on the path, signs, meteors | the 2D drawing in `web/src/scene.ts`, and `COLD`, `HARM`, `GAIN` in `web/src/main.ts` |
| Badge, thermometer, buttons, menu | `web/src/style.css` and `web/index.html` |
| Map, and the small planets in the menu | `web/src/map.ts`, and `globe()` in `web/src/worlds.ts` |

After any change to `params.csv` run `npm run wasm` in `web`: the browser gets the file through the wasm module.
Changes to TypeScript and CSS show at once.

### Rules for the rows

- `covers` must keep its names and its order, which is that of `Cover` in `sim/src/planet.rs`. Shaders find covers by
  these names.
- Lists of colours keep their length and order. `TOWN` is wall, roof, other wall. `MEGA` is tower, magma, block,
  light. `PORTAL` is ring, inside. `METEORITES` is speed, width, sight. `METROPOLIS` and `FUTURE` need at least four, as the
  fourth is used by name for masts and spires. `CITY` and `CAR` can have any number.
- Colours are six-digit hex. Put quotes around a value or a note that has a comma in it.

## Recipes

### A new palette

Edit `covers` first, then `models`, then `Sky.light()`. Check that these pairs stay apart, on the lowest and on the
highest ground: snow and deep snow, ice sheet and sea, desert and farm, basalt and rock, magma and the path, a glacier and
snow.

### A new building, animal or stone

Each kind is a function in `models.ts` that returns `[geometry, colour]` pairs. `merge()` turns them into one mesh with
hard edges, and `Standing` draws that everywhere in one go.

- One unit is the width of a hexagon. Up is y, and the ground is y = 0. A road or a car points along z.
- Stay within 0.5 of the middle, or buildings on neighbouring hexagons run into each other. `spots(n)` spreads n places
  over the hexagon. Mega-cities reach a little further on purpose, so that they join up.
- `People.build` stretches buildings upward, so leave out anything that looks wrong when stretched.
- `car` and `boulder` are white, because each one is tinted when it is placed.
- Up to 900 of each kind are drawn (`MOST_BUILDINGS`), and five times as many hexagons of mega-city. Keep a shape to a few
  hundred triangles.
- To replace a shape, keep its name in `SHAPES`. The names in `KINDS` in `people.ts` follow the stages of life in
  `life.rs`, so their order stays.

### New ice

`block()` is one piece of ice, a unit tall and about a unit wide. Each hexagon gets it twice: once upright to fill the
hexagon, and once smaller, tipped over on top. `lookOf()` picks the turn, tint and size of both from the hexagon's place, once.
`IceField.place()` is the only code that runs for every moving block, so do no more there than put the matrix
together. Up to 28,000 blocks are drawn (twice `ICE_DRAWN`) and a block has 36 triangles now. Stay below about 60.

### New ground

The ground is one mesh. The shader finds the hexagon under each pixel itself, and puts it in `here`: `here.r` is the cover,
`here.g` the level, plus 128 under frost, `here.b` the highlight of the path and `here.a` the height. In
`color_fragment`, ask `isCover(here, ${cover("forest")})` and change `c`.

- `p` is the position in hexagon widths. Build patterns from it, so that they fit a planet of any size.
- Fade fine detail with `close`. Without it, far ground shimmers.
- `wet` is 1 on open water, `lava` glows, and `steep` and `vHollow` tell slopes and dips.
- Values that change with time go through `landUniforms`.

### A new material

Wrap every material in the scene in `bend(material, { name })`, except the sky and stars. It bends the world to the
horizon and adds haze. Without it, things float off the ground a little way from the glacier. Give each a different `name`, as
materials with the same name share one shader. To change a shader, pass replacements for Three.js chunks (`#include <...>`) as
`landMaterial()` does. Meshes in the scene must not be culled: `scene.ts` turns that off for all that is there when it starts.

## Colour

`look.ts` turns off colour management, so a hex colour in the 2D drawing and in CSS shows exactly as written. Light works
in linear space, so colours for lit meshes and shaders go through `linear()`. (The ice in `body.ts` does not, and its
colours are picked by eye for that.) Tone mapping then brightens and softens everything, so judge colours in the game and not
from the hex value.

## Seeing it

`npm run dev` in `web`, then open the address it prints. `?world=HEARTH&seed=4` always gives the same planet. To
begin with a glacier of any size at any age, paste this in the console of the browser. It takes a few seconds, as it plays
all the ticks first (750 are one planet minute).

```js
const [world, seed, level, ticks] = ["HEARTH", 4, 30, 24000];
const prefix = Object.keys(localStorage).find((key) => /^glacier2-\d+:last$/.test(key)).split(":")[0];
localStorage.setItem(`${prefix}:${world}:${seed}`, JSON.stringify({ ticks, commands: [], level, seenAt: Date.now() + 1e5 }));
location.href = `/?world=${world}&seed=${seed}`;
```

The time set ahead stops the planet from also playing through the seconds it takes to load. Run this from a different planet than the one it opens, because a page saves its own planet as it closes. It also replaces
any game you have on that planet.

| Scene | `level`, `ticks`, seed on HEARTH |
|---|---|
| Ice age, small glacier | 0, 0, 6 |
| Ice age, wide glacier | 30, 3000, 6 |
| Hot, with towns, cities, metropolises and future cities at once | 30, 24000, 4 |
| Cold, with metropolises under snow | 30, 24000, 6 |
| Deep canyons with rivers in them, on DRIFT instead of HEARTH | 20, 9000, 4 |

Scenes shift whenever a rule changes. Mega-cities and open portals have no ready scene: they come after about 35 planet
minutes of real play.

## Before you hand it over

- [ ] `npx tsc` and `npm run build` in `web`, and `cargo test` in `sim`, all pass.
- [ ] `git diff --stat` shows no file in `sim/`.
- [ ] No errors or warnings in the console.
- [ ] Every scene above looked at from close by, from the usual height and from as far out as it goes, and on the
      large map (`m`).
- [ ] The path, both kinds of sign and all the pairs under "A new palette" can be told apart, also in shades of grey.
- [ ] The head and wings are brighter than the ice they leave behind, and that keeps its height and lies still.
- [ ] 60 frames a second with `level` 50.
- [ ] The menu and both end screens looked at.

The save prefix in `save.ts` stays as it is: replays depend on the rules, which a skin does not touch.

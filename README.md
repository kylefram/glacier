# Glacier Simulator

A strategy game in which you are a glacier living through a planet's history. You begin as a bit of
permafrost near a pole and grow into an enormous glacier. You plot courses, outlive the heat, and in
time fight the others.

This is the second version, built around one clear loop. You share the planet with 12 glaciers that the computer plays. The first,
exploratory version, with rivals and much more, is on the branch `glacier-game`.

| Planet | Your glacier | Water | Life |
|---|---|---|---|
| Cold | Full speed. Feeds on snow, and far better on deep snow and ice sheets | Seas freeze | Waits under the snow |
| Mild | Slower, melts a little | Rivers run from its sides and fill the lowlands | Spreads from water over all the land: grass, forest, farms, cities |
| Hot | Creeps, melts fastest, and lives on what it can still eat | Boils away and leaves desert | Dies back |

Food lies in the low, green middle of the planet and safety at its cold poles. Where you stop when it gets
warm decides where your rivers run, and so where food grows next.

## Run

Needs [Rust](https://rustup.rs) with `rustup target add wasm32-unknown-unknown`, and Node. If `cargo`
is not found, open a new terminal or run `source ~/.cargo/env`.

```sh
cd web
npm install
npm run dev      # play at the address it prints
npm run wasm     # run in a second terminal after changing Rust code
npm run build    # production files in web/dist
npm run check    # the browser and native builds must compute exactly the same planet
cd ../sim && cargo test
```

To play together, start a server and add `?server` to the address of the page:

```sh
cd server
cargo run --release      # listens on 127.0.0.1:4004 and keeps its planets in server/saves
cargo test
```

It takes another address and folder as arguments, and the page another server as `?server=ws://…`. It has no
encryption of its own, so put it behind a proxy that has before others use it.

`cargo run --release --example play` in `sim` plays whole games on 8 planets with a careless and a careful
player, and reports how they went. Use it to judge changes to `params.csv`.

The menu shows the worlds listed in `params.csv`: galaxies, whose planets share a sun, and for each planet how fast it
runs, how many rivals it has and how aggressive they are, how warm it is, how many volcanoes and meteors, and how low and high its ground
lies. The number in a sun is how many minutes
it lasts at normal speed. You choose from it on your first visit, after a glacier is gone, and at a portal.

`?world=EMBER&seed=5` in the address picks a planet. The same two always give the same one.
Under `npm run dev`, the ⏩ button runs everything 3 times faster. `PACE` in `params.csv` sets the
normal speed: planets run 5 times faster than real time, so one under a normal sun lasts about 40 minutes.

Progress is saved in the browser as the list of commands given, which are replayed on return.

## Layout

- `sim/`: every game rule, in Rust, with no graphics. `src/wasm.rs` is the only browser-facing file.
- `web/`: drawing, input and menus, in TypeScript with Three.js. No game rules here.
- `server/`: keeps shared planets going. It uses the rules in `sim` as they are.

- `params.csv`: every number and colour worth tuning, with what it means. Numbers that only one algorithm cares about
  are constants at the top of its file instead. Run `npm run wasm` afterwards. `sim/build.rs` turns it into typed Rust constants, and stops
  with the line number if a value makes no sense. The display reads the same file.
- `docs/SKINS.md`: how to change the look: where every colour and shape lives, what to keep, and how to check it.

## Design decisions

- Click a hexagon and the path leads there the most direct way, whatever lies between (`Glacier::route`).
  Clicking on the path, or close beside it, cuts it back to there. Drag to look around, and click the head to
  return to it. There is no limit on turning.
  The arrow keys steer too: ← and → turn at the next hexagon, ↑ goes straight on, and each takes over from a clicked path
  (`Game::steer`).
  The glacier glides through the middles of the edges it crosses, so a diagonal route is a straight line and not a
  zigzag, and the camera faces a point further along the path.
- The wider the glacier the further out the view goes, up to the whole globe at `GLOBE_AT`. Each width gained lets it drift
  out to that limit (`DRIFTS_OUT`). Zooming by hand stops that until the next one.
- A small glacier is seen from low behind it, for a fight, and a large one from high above, to plan its way (`LOW`, `ANGLE`).
- The clock of a planet never stops. When your glacier is gone the others go on, and you can look all around and watch
  before you set out again on the same planet, as it is by then. A planet you leave goes on too, until its sun dies.
  For now each player has their own copy of every planet, as there is no server yet.
- No words on screen. The hexagon at the bottom left shows the width, fills toward the next, and turns red
  while melting. The small clock beside the thermometer shows where the heat is going and empties until it gets there.
- The heat eases between turning points 2 to 4 planet minutes apart, about a third of them mild (`climate.rs`).
  Glaciers slow down from `FREEZES` to a creep at `BOILS`. One that
  keeps eating forest and farms can live through the heat. After about a planet hour the sun swells.
- A run ends when the glacier has melted away or been absorbed, or with its sun.
- Neighbouring hexagons start at most one level apart, and the land falls from the poles to a dozen basins
  near the equator.
- Magma is what changes the land. Now and then the deepest ground cracks along a line of up to 180
  hexagons. Magma wells up along it for some minutes, runs downhill as water does, and sets where that is no
  longer steep enough to carry it (`Planet::run_down`). So a whole jagged range rises at once, with spurs, and
  water must find new ways around it. It does not well up near glaciers, but runs into them.
- All water comes from snow that glaciers have taken, or that melted in a hollow, and none is ever lost. It goes round from glacier to
  river, sea and air, and falls near the poles as deep snow in the next cold spell. Crossing a frozen sea or
  deep snow takes its water back.
- Rivers spring from at least 10% behind the head. Each follows the stored way downhill from hexagon to hexagon.
- Seas in different basins have levels of their own, and become one where they meet.
- Life is one stage for each hexagon (`life.rs`). It begins near water. In good weather grass and
  forest then spread over dry land too, all over the planet, while farms and cities need water near. Cold only holds
  it up. Floods, magma and heat without water kill it.
- Rivers wear down their beds, and their banks crumble (`Planet::wear`). Glaciers cut valleys, deeper
  the wider they are (`Planet::grind`), which show once the ice is gone. Water finds new ways through them.
- Where anything has grown there is soil. It wears down gently up to `SOFT_REACH` hexagons from ice, rivers and seas
  (`Planet::wash`), less the farther off. Rock only wears under a glacier and right beside it, with sheer walls.
- A planet whose lowest and highest ground lie further apart than `LEVELS` is `rugged`: rivers, waves and glaciers wear it down faster by
  the same factor, and it is no colder at the top.
- A glacier climbs no steeper than `CLIMBS`. It cuts its way into cliffs and ridges, and leaves a gorge with sheer walls.
- Meteors pelt a new planet and become rare as it calms down (`METEORS`). Each digs a crater with a rim and leaves a rock worth eating, more so the larger the crater
  (`Planet::strike`). None strikes a glacier.
- Snow gathers in ground that was lowered: craters, ravines and glacial valleys. When it melts it becomes water
  there (`Planet::thaw_divots`), so craters turn into lakes and ravines into streams.
- A glacier can grow to any width, each hexagon taking more mass than the last. The body stays where it was
  laid, and its tail draws back only by melting. That takes a share of its length each turn, so ice far from the
  head goes fastest, and glaciers are long only in cold spells.
- A glacier that runs into its own body cuts off everything behind that point (`Glacier::cut`), and loses
  part of its mass. The dead tail lies there and thaws into water. Only rivals' paths go around it.
- The body is ice on hexagons (`Ice` in `planet.rs`). A hexagon freezes when the head covers it, as thick as the glacier is
  wide just then, and stays the same until it thaws or is cut off. The head is only the triangle of
  hexagons that freeze next (`Glacier::swept`): nothing on the glacier glides, but each block rises once (`IceField`). Heads and magma cut a body at
  the very hexagon they run into.
- The wider a glacier the less it gains from food (`FILLING`), so none can swallow a planet.
- Rivals follow the same rules as the player (`Game::glaciers`, of which the player is the first) and only differ in
  that `rival.rs` picks where they go. They flee heavier glaciers, and hunt lighter ones once they are `HUNTS_AT` wide.
- A head that runs into any body cuts off its tail (`Game::meet`), and the cutter gains part of the mass. Head to head,
  one that is `OVERPOWERS` times heavier absorbs the other and adds its whole width to its own, and a closer match costs the lighter one its tail.
- Magma that runs into a body cuts off the tail there too (`Game::sever`). The head only burns.
- Over each rival is its width: in a red spike if it is heavier than you, and in a green one pointing down if lighter.
- Magma does not destroy cities: where it reaches one it sets into another hexagon of it (`Life::harden`), and brings
  people. A city of the future becomes a mega-city, which pours magma around itself and so spreads without a fixed shape
  (`Life::sprawl`), closes bites and survives without its middle. Its hexagons feed a glacier little. Whoever eats the last
  one, once there were `PORTAL_FROM` of them, opens a portal on the nearest pentagon (`Planet::open_portal`). A glacier
  that comes up to an open portal can go through to another planet. It keeps more of its width within the galaxy than
  beyond it (`KEEPS`), and leaves the old planet for good.
- Seas freeze into ice sheets and thaw again. Rivers freeze too, and each frozen hexagon adds a little water when it
  thaws (`RIVER_ICE`), as polar snow does, so seas grow as a planet ages, to about half of it.
- Each rival has an aggression from 0 to 1 (`rival::choose`), near the average of its planet: how early, how far off and whom
  it hunts, how much it fears stronger ones, and how late it goes home from the heat.
- The rock in a meteor's crater is a prize that rivals race for (after `YOUNG`, when they also begin to hunt): a yellow one (⚡) makes a glacier faster for a while, a
  blue one (⬢) makes it wider at once. Larger craters give more.
- Life goes from grass to forest to farms. Herds roam the green land. Farms bring towns, which live off the farms around
  them and grow into cities, metropolises and cities of the future, joined by roads and then cars (`town.rs`).
- Rifts open often while the planet is young and now and then later, when an old range may also become a volcano again.
- The 12 pentagons cannot be entered. They have standing stones, and will become portals.
- A save is the list of hexagons picked, which rebuilds the same game exactly. The browser also keeps a
  snapshot every minute, so only the time since needs playing again. Raise the number in `save.ts` when a change to
  the rules would replay old saves differently.
- The server sends no positions, only who gave which order and how much time passed (`sim/src/net.rs`): about 40 bytes a
  second for each player. Every browser computes the whole planet itself. So the rules may only use maths that gives
  the same bits everywhere (`pack::exact`, not `f32::sin`), which `npm run check` tests. A browser whose planet differs
  anyway gets it again. The other side of this is that every browser knows everything, so a changed page could show it.
- People and rivals each have a slot (`Game::glaciers`). A person's glacier goes on while they are away. The server only
  lets people set out 1 wide, or as wide as a portal leaves them.
- The graphics card works out which hexagon each pixel is in, so the number of hexagons costs nothing to draw.
- The planet is drawn as if larger than it is (`web/src/bend.ts`), so the horizon looks nearly flat.

## Long-term vision

A new group of glaciers starts on a planet every minute or so. The survivors grow,
then fight to escape to another planet before volcanic eras or the dying sun destroy them.

## Next

1. A shared planet: a Rust server running `sim`, with several players, and rivals that pass for human.
2. Portals: escaping a dying planet for another, with a choice of size and pace.

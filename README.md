# Glacier Simulator

A strategy game in which you are a glacier living through a planet's history. You begin as a
droplet, race across the land as a river, and freeze into a slow, enormous glacier when the ice age
comes. From then on you plot courses and come back hours later.

This is milestone 1: one player, one planet at a time.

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

`?seed=5` in the address picks a galaxy and planet. The same seed always gives the same one.
Under `npm run dev`, the "Extra fast" box runs the river age 5 times faster and the glacier age 300 times.

Progress is saved in the browser as the list of commands given, which are replayed on return.

## Layout

- `sim/`: every game rule, in Rust, with no graphics. `src/wasm.rs` is the only browser-facing file.
- `web/`: drawing, input and menus, in TypeScript with Three.js. No game rules here.

To tune the feel, start with the constants at the top of `glacier.rs` and `pickup.rs`. The planet's
life story is in `climate.rs`, hexagon size is in `tiles.rs`, and the pace of each age is in `lib.rs`.

## Design decisions

- Planets have no types. Heat, water, life and volcanism run on continuous scales that follow the
  galaxy's age and its sun, which cycles between hot and cold and finally expands.
- A planet starts barren, gains water, then life. The first ice age turns rivers into glaciers. After
  that, ice, volcanic and flourishing ages follow each other at random (a Markov chain: the current age
  sets the odds of the next) until the sun expands.
- In volcanic ages high ground runs with magma. Each new stretch the head enters melts one hexagon of
  width, and kills a glacier that is only one wide.
- A river is less than a hexagon wide. A glacier is 1 to 5 wide, depending on its mass, with a
  triangular head. Wider ones sweep up drops beside their path.
- Two paces. The river age is quick: about a second per hexagon, a minute or two in all. The ice age
  freezes rivers into glaciers, which take minutes per hexagon and have about a day before the sun
  ends the planet. They keep moving while the game is closed.
- It should feel like a 4X game, with the third-person view keeping it personal.
- Planets are a pentakis dodecahedron divided into 17,270 hexagons and 12 pentagons. Glaciers leave
  each hexagon straight, slightly left or slightly right.
- Turn wait is how many hexagons must be crossed between turns; drops change it by fractions.
- Players pick their path hexagon by hexagon. Only straight lines are filled in; the game never
  invents a route. The path shows as numbered pink hexagons.
- Two skins share one hexagon mesh: the fancy one is the default, and the flash one is a checkbox.
- The planet is drawn as if 20 times larger (`web/src/bend.ts`), so the horizon looks nearly flat.
  The rules still use the real sphere. Zooming right out shows the true globe.
- The 12 pentagons are impassable peaks, and will become portals for space travel.
- Every drop is a net gain, though some have a tradeoff.
- Glaciers sense drops nearby, and big drops from further away, so rivals race for the same ones.
- When a glacier's head touches another glacier:
  - within the first 5% of its length is head-on, and the stronger glacier absorbs the weaker;
  - anywhere behind that cuts off the tail, which joins the attacker's own tail.
- Strength is size for now, so stealing tails wins later head-on meetings.
- More advanced civilizations are harder to absorb and give stronger powers.
- When a planet dies, glaciers with space travel escape and the rest restart as droplets.

## Long-term vision

A new group of droplets starts on a planet every minute or so. The survivors reach the glacier age,
then fight to escape to another planet before volcanic eras or the dying sun destroy them.

## Next milestones

2. Shared planet: a Rust server running `sim`, several players, and NPC glaciers that pass for human.
3. Glacier age: habitats, civilizations, powers such as splitting into several glaciers, glaciers
   absorbing each other, and volcanic eras that can destroy them.
4. Many planets: escaping a dying planet through the peaks, statistics for each server, and saved progress.

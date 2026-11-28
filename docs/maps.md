# Maps

The map pool lives in `maps/*.ibcmap`. `ibc-maptool` (`crates/maptool`) checks, measures, draws and edits
them. This file is the format reference, the design guidelines with their target numbers, the review
checklist and the gallery of the current pool.

## Format

A map is a text file: `key: value` header lines, a line `---`, then the tile grid.

```
name: example
team_size: 3
---
###########
#aaa.#....#
#....#.11.#
#....#.11.#
#.........#
#..o.#.ddd#
###########
```

| Tile | Meaning |
|---|---|
| `#` | Wall: blocks movement, sight and bullets |
| `.` | Floor |
| `o` | Low cover: blocks movement only (you can see and shoot over it) |
| `a` / `d` | Attacker / defender spawn tile (floor). A team of `team_size` uses the first `team_size` in row-major order |
| `1`..`9` | Plant-site tile (floor). Sites must be numbered from 1 without holes |

Header keys: `name` (use the file name) and `team_size` (3 to 5). Lines starting with `//` and unknown keys
are ignored by the engine, so a map can carry notes. Every row has the same width, the border is all `#`,
and the size limit is 128x128. One tile is 1024 world units; a unit is a circle of `unit_radius` (300).

Two facts of the engine that shape maps:

- A site can have **any shape** as long as it is one connected region: L-shaped, a corridor that bends,
  a ring round a pillar or round a patch of low cover. Bots see each site as its bounding box
  (`SiteInfo.min_tx` to `max_ty`, with its centre in `centre_x`, `centre_y`) and a **plant point**
  (`plant_x`, `plant_y`): the centre of the site tile nearest the box centre, ties to the first in
  row-major order. The reference bots walk to the plant point and plant there, so the box centre may be
  floor, cover or wall. On a filled rectangle with odd sides the two points are the same; along an even
  side the plant point is half a tile up or left of the box centre.
- With a radius under half a tile, a unit fits any 1-tile corridor, but two blocked tiles that touch only
  at a corner leave a zero-width gap: units cannot pass, while a sightline or bullet can graze through.
  Lint warns about these (`diagonal-pinch`); close them or open them properly.

## The tool

```
cargo run -p ibc-maptool --release -- lint maps/*.ibcmap
cargo run -p ibc-maptool --release -- analyze maps/agora.ibcmap            # Markdown on stdout
cargo run -p ibc-maptool --release -- analyze maps/agora.ibcmap --format json
cargo run -p ibc-maptool --release -- analyze maps/agora.ibcmap --json out/agora.json --bands my.toml
cargo run -p ibc-maptool --release -- render maps/agora.ibcmap -o agora.svg --overlay routes,chokes
cargo run -p ibc-maptool --release -- ascii maps/agora.ibcmap --overlay advantage
cargo run -p ibc-maptool --release -- transform maps/agora.ibcmap --op rot90 --name agora_r -o x.ibcmap
cargo run -p ibc-maptool --release -- mirror half.ibcmap --axis v -o full.ibcmap
cargo run -p ibc-maptool --release -- new --size 40x26 --team-size 5 --name fresh -o maps/fresh.ibcmap
cargo run -p ibc-maptool --release -- bands                                # default bands as TOML
```

`--rules <dir>` on `lint`, `analyze`, `render` and `ascii` reads `core.toml` etc. from a directory instead
of the built-in ruleset, so a rules change can be checked against the pool before it lands.

### lint

Structural checks; exits non-zero on any error (`--strict`: on warnings too).

| Code | Level | What it means |
|---|---|---|
| `no-grid`, `ragged-row`, `bad-tile`, `too-large`, `too-small` | error | The grid is not a rectangle of known tiles within 128x128 |
| `open-border` | error | A border tile is not `#` |
| `site-numbering` | error | A site digit is skipped (the engine would silently drop the later sites) |
| `engine-parse`, `few-spawns` | error | The engine rejects the map (for example fewer spawn tiles than `team_size`) |
| `narrow-gap` | error | Floor a unit of the ruleset's radius cannot stand on |
| `spawn-unreachable` | error | A spawn tile cannot be reached from the others |
| `pocket` | error | Floor nobody can reach |
| `site-unreachable`, `site-small` | error | A site is cut off, or has fewer than 4 tiles |
| `spawn-sightline` | error | An attacker and a defender spawn tile see each other at round start |
| `blast-escape` | error | From some plant tile no reachable tile lies outside `blast_radius` (12 tiles) of a charge anywhere on that tile: a lost retake would cost everyone near the site their gun |
| `diagonal-pinch` | warning | Two floor tiles touch only at a corner between blocked tiles |
| `site-split`, `spawn-on-site`, `no-name`, `name-mismatch`, `no-team-size`, `team-size` | warning | Probably not what you meant |

Reachability is decided with the engine's own `circle_blocked` test swept along the move, not assumed from
tile types, so it stays right if `unit_radius` changes.

### analyze

All travel is **any-angle Euclidean** for a unit-sized circle: a visibility graph over the obstacles grown
by `unit_radius` (corner arcs are replaced by a circumscribed three-point polyline, every edge is checked
with the swept `circle_blocked` test, then Dijkstra). It is never shorter than the true optimum and within
about 1% of it; it is not an 8-connected step count. Times are ticks at `run_speed`. Sight is the engine's
`segment_wall` between tile centres.

| Number | How it is measured |
|---|---|
| Attacker / defender time to site | Fastest used spawn tile to the site's plant point |
| Timing advantage | Attacker ticks minus defender ticks: how long defenders are on site before first contact |
| Spawn to spawn | Ticks until the teams meet if both run at the other spawn |
| Rotation | Plant point to plant point |
| Retake | From each other site and from the defender spawn: run to within `interact_reach` of a charge on the plant point, plus `defuse_ticks`, against `fuse_ticks` |
| Routes, chokepoints, widths | Minimum tile cut (max-flow) between the start of the attack and the site. Each cluster of cut tiles is one route; its size is that choke's width |
| Longest sightlines | Longest clear lines between standable tile centres, near-duplicates removed, with their end tiles |
| Hold positions | Off-site tiles near the site that a defender reaches before any attacker; for each, the share of site tiles it sees. Best and mean are reported |
| Cover density | Walls and low cover among the tiles around the site |
| Post-plant | Tiles that can watch a charge planted on the plant point, and the farthest of them |

Values outside their band are marked in the Markdown and listed under **Flags** (and in `flags` in the
JSON). The route cut ignores the first 40% of the attackers' way, so a narrow spawn exit is not reported as
the only route to a site.

### render, ascii

SVG (for docs and review) or text. Overlays: `routes` (fastest attacker and defender path to each site),
`chokes` (the cut tiles), `sightlines`, `time-a` / `time-d` (heatmap of time to reach each tile),
`advantage` (who reaches each tile first). The gallery below uses `routes,chokes`.

### transform, mirror, new

`transform --op` takes `flip-h`, `flip-v`, `transpose`, `rot90`, `rot180`, `rot270` (clockwise) and
`swap-sides`. `mirror --axis h|v|point` copies one half onto the other (site digits in the copy are shifted
so a mirrored site 1 becomes a new site; `--swap-sides` trades `a` and `d` in the copy). `new` writes a
bordered scaffold to start from; it is lint-clean from about 24 tiles wide (smaller ones fail
`blast-escape`). Several pool maps were drawn as a top half and mirrored.

## The editor

A map editor runs in the browser, on the replay viewer's build and renderer (`viewer/editor.html`):

```
ibc view --editor                      # lists, opens and saves maps in ./maps (created if missing)
ibc view --editor --maps my-maps --port 8080
```

It prints the editor's URL. Open a map from the folder menu, a file (Open, or drop it on the page) or a
link (`editor.html?map=<url>`), or start from New, which writes the same scaffold as `ibc-maptool new`.

- Paint with the brush (1x1 to 5x5), a rectangle or a flood fill, for every tile type: wall, floor, low
  cover, attacker and defender spawns, sites 1 to 9. Undo and redo cover every edit.
- Symmetry paints the mirror image as you go (left/right, top/bottom, or 180 degrees about the centre), with
  optional side swap (`a` and `d` trade places) and site pairing (1 and 2, 3 and 4 swap). The whole-map
  buttons are `ibc-maptool transform` and `mirror` and give the same grids.
- Size resizes keeping the top-left; the border moves with it and stays wall.
- Every edit is checked by the engine itself (`Map::parse` compiled to WebAssembly): the panel says
  whether `ibc run --map` would accept the map, what the engine reads (size, team size, spawn tiles, each
  site's box and plant point, the map hash), an open border, and sites the engine would silently drop. The
  spawn tiles a team uses are dotted and the plant points crossed on the map.
- **Lint** sends the map to the local server, which runs the `lint` checks above and lists the findings.
  **Save** writes `<folder>/<name>.ibcmap` (asking before it overwrites), setting `name:` to the file name.
  The server writes only inside the folder: names are letters, digits, `_` and `-`.
- **Export** downloads the `.ibcmap` and works without the server too (any static host of `viewer/dist`);
  there Lint and Save are hidden. Run `ibc-maptool lint` on the file yourself.

A saved or exported map is a normal map file: `ibc run bots/a bots/b --map maps/custom1.ibcmap`. Header
notes and unknown keys survive an edit, and a map that is opened and saved unchanged is byte-identical.

## Design guidelines and target bands

Defaults (`ibc-maptool bands`), tuned for the stock ruleset: run speed 0.68 tiles per tick, 120-tick
rounds, 40-tick fuse, 7-tick defuse, 24-tile vision, 8-tile footstep radius.

| Band | Range | Why |
|---|---|---|
| `attacker_ticks` | 22..50 | Long enough for defenders to react and for a walk-in to be a choice, short enough to leave most of the round for the fight |
| `defender_ticks` | 6..36 | Defenders should not spawn on a site, nor be unable to reach one |
| `advantage_ticks` | 5..18 | Defenders arrive first and can take a position, but are not so early that every angle is pre-aimed before attackers can contest. Above the band the first contact always happens on the attackers' side of the site |
| `spawn_to_spawn_ticks` | 14..26 | Half the spawn-to-spawn run. Above it a unit cannot cross the map and return within a round, and a defender push and an attack pass each other out of earshot |
| `rotation_ticks` | 10..30 | Rotating must cost something, and must still be possible inside the fuse |
| `retake_slack_ticks` | 26..51 | Fuse ticks left after a rotate-and-defuse from the nearest other site. The band was 0..25 under a 40-tick fuse and a 7-tick defuse; it moved by the same 26 ticks when the rules went to fuse 80 and defuse 21, so it still judges maps against each other but has not been re-argued for the new fuse. Negative means a plant on one site is unanswerable from the other |
| `routes` | 2..5 | One route is a siege; many means defenders cannot hold anything |
| `cut_width` | 3..14 | Total width of those routes in tiles |
| `longest_sightline_tiles` | 10..24 | Something to fight over at range, but nothing longer than `vision_range`: length beyond it is dead space that only bullets use |
| `best_hold_share_pct` | 50..100 | At least one position should watch most of a site |
| `mean_hold_share_pct` | 25..85 | If every nearby tile sees the whole site there are no angles: add cover on or beside the site |
| `cover_pct` | 8..40 | Too little is a shooting gallery, too much a maze |
| `postplant_visible_pct` | 3..35 | The planted charge must be watchable from somewhere other than on top of it, but not from half the map |

Guidelines that the numbers come from:

- **Put sites near the middle of the long axis, not next to the defender spawn.** Sites at about 60% of the
  way from the attackers give both teams a real run. The two original maps had the defenders 5 to 12
  ticks from their sites and an advantage of 23 to 35 ticks; both were redrawn for this (see
  "Side-balance fixes").
- **Keep the spawns within about 36 tiles of travel.** The first drafts of four maps were 40 to 44 tiles
  wide; the navigation test (cross the map and come back in one round) failed on them and attackers who
  walked won 70 to 85% of rounds, because defenders that pushed out never met them. Narrowing those maps
  to 32 to 36 tiles fixed both.
- **The shortest attack route should pass within earshot (8 tiles) of the defenders' way to the attacker
  spawn.** If the nearest site can be reached down a lane that a pushing defender never hears, the push is
  a coin flip the defenders cannot see. `spillway` and `warrens` each needed one door moved for this.
- **Break lines, not rooms.** Stagger doors so that no straight line runs through two of them; a pillar
  one tile off a site halves what a single position can see of it. Low cover (`o`) makes positions without
  shortening sightlines.
- **Watch both axes.** On maps taller than about 24 tiles, gaps that line up vertically make 25-tile
  sightlines as easily as lanes do.
- **No spawn-to-spawn sightline**, ever (lint error).
- **Room to run from the blast.** A detonation kills every unit within 12 tiles of the charge, through walls.
  From every plant tile some reachable tile must lie outside that circle (lint error `blast-escape`). Every
  map in the pool passes; at run speed clearing the radius from the charge takes about 18 ticks. The lint
  checks that a way out exists, not that it is short enough to take within the fuse.

Bands are configurable: copy the output of `ibc-maptool bands`, edit, pass `--bands`. A map may sit
outside a band on purpose; say so in its row of the gallery.

## Review checklist

1. `ibc-maptool lint maps/<name>.ibcmap` prints `ok` with no warnings.
2. `ibc-maptool analyze` shows no flags, or each flag is explained in the PR.
3. Look at the render with `--overlay routes,chokes`, then `advantage` and `sightlines`: every site has at
   least two approaches, the fastest attack route crosses or passes near the defenders' push, and the long
   lines are where you meant them.
4. `cargo run -p ibc-sim --release -- league --maps maps --seeds 2` ends with `LEAGUE OK` (a native smoke
   test); then `tools/bench.sh balance --maps maps/<name>.ibcmap --bots rusher,holder --no-mirrors --seeds 10`
   (fuel metered) and report the attacker round win rate with its interval and sample size. With the simple
   reference bots 25 to 75% is acceptable.
5. `cargo test -p ibc-sim --release` and `cargo test -p ibc-maptool --release` (the pool test fails if a
   map leaves a band).
6. Name and layout are original. The file name equals `name:`.
7. If you changed an existing map, say so at the top of the PR: fixture and golden replays name maps and
   must be regenerated.

## Gallery

Times are ticks, one value per site. Renders show the fastest attacker (orange) and defender (blue) route
to each site and the chokepoint tiles (magenta). League attackers: share of rounds the attacking side won, with its 95% interval, over the eight
reference bots against each other on both sides, 3 seeds, fuel metered (details under "League with the
reference bots"). A figure marked * is the map's own 20-seed measurement, native, interval clustered by seed
(see "Side-balance fixes"): three seeds are too few to place those two maps.

| Map | Size | Attackers to site | Defenders to site | Advantage | Rotation | Routes | Longest sightline (tiles) | Flags | League attackers |
|---|---|---|---|---|---|---|---|---|---|
| [`agora`](../maps/agora.ibcmap)<br>![agora](../maps/renders/agora.svg) | 5v5, 32x27, 2 sites | 31 / 31 | 25 / 25 | 6 / 6 | 28 | 3 / 3 | 24.1 | 0 | 57.5% [53.7, 61.2] |
| [`bazaar`](../maps/bazaar.ibcmap)<br>![bazaar](../maps/renders/bazaar.svg) | 5v5, 36x27, 2 sites | 34 / 35 | 19 / 19 | 15 / 16 | 26 | 5 / 5 | 17.3 | 0 | 63.1% [57.7, 68.6] |
| [`crossfire`](../maps/crossfire.ibcmap)<br>![crossfire](../maps/renders/crossfire.svg) | 5v5, 32x17, 2 sites | 29 / 32 | 13 / 14 | 16 / 18 | 18 | 3 / 3 | 23.1 | 0 | 52.4% [50.9, 53.9]* |
| [`culvert`](../maps/culvert.ibcmap)<br>![culvert](../maps/renders/culvert.svg) | 3v3, 30x21, 2 sites | 30 / 35 | 15 / 19 | 15 / 16 | 24 | 3 / 4 | 22.0 | 0 | 56.8% [50.9, 62.8] |
| [`delta`](../maps/delta.ibcmap)<br>![delta](../maps/renders/delta.svg) | 5v5, 37x33, 3 sites | 31 / 34 / 31 | 20 / 17 / 21 | 11 / 17 / 10 | 13 / 25 / 13 | 5 / 5 / 5 | 24.6 | 0 | 62.7% [57.5, 68.0] |
| [`fulcrum`](../maps/fulcrum.ibcmap)<br>![fulcrum](../maps/renders/fulcrum.svg) | 5v5, 37x31, 2 sites | 33 / 33 | 18 / 19 | 15 / 14 | 28 | 4 / 4 | 22.8 | 0 | 66.5% [61.5, 71.5] |
| [`longwatch`](../maps/longwatch.ibcmap)<br>![longwatch](../maps/renders/longwatch.svg) | 5v5, 36x29, 2 sites | 34 / 34 | 24 / 24 | 10 / 10 | 28 | 5 / 5 | 19.4 | 0 | 64.7% [60.9, 68.5] |
| [`postern`](../maps/postern.ibcmap)<br>![postern](../maps/renders/postern.svg) | 3v3, 28x19, 2 sites | 27 / 27 | 18 / 18 | 9 / 9 | 18 | 3 / 3 | 22.2 | 0 | 51.0% [45.6, 56.3] |
| [`quarry`](../maps/quarry.ibcmap)<br>![quarry](../maps/renders/quarry.svg) | 4v4, 34x23, 2 sites | 32 / 30 | 22 / 23 | 10 / 7 | 24 | 4 / 3 | 24.3 | 0 | 60.5% [55.7, 65.3] |
| [`spillway`](../maps/spillway.ibcmap)<br>![spillway](../maps/renders/spillway.svg) | 5v5, 25x40, 2 sites | 42 / 39 | 24 / 21 | 18 / 18 | 22 | 3 / 3 | 22.3 | 0 | 55.6% [51.5, 59.8] |
| [`steppe`](../maps/steppe.ibcmap)<br>![steppe](../maps/renders/steppe.svg) | 5v5, 44x34, 2 sites | 32 / 46 | 15 / 32 | 17 / 14 | 26 | 3 / 4 | 24.5 | 0 | 51.7% [47.2, 56.1] |
| [`trident`](../maps/trident.ibcmap)<br>![trident](../maps/renders/trident.svg) | 5v5, 33x27, 3 sites | 31 / 27 / 32 | 25 / 21 / 25 | 6 / 6 / 7 | 16 / 30 / 16 | 5 / 5 / 5 | 24.7 | 0 | 69.2% [64.8, 73.6] |
| [`tunnels`](../maps/tunnels.ibcmap)<br>![tunnels](../maps/renders/tunnels.svg) | 3v3, 24x13, 2 sites | 25 / 27 | 10 / 9 | 15 / 18 | 14 | 3 / 3 | 21.0 | 0 | 54.3% [49.9, 58.6]* |
| [`warrens`](../maps/warrens.ibcmap)<br>![warrens](../maps/renders/warrens.svg) | 5v5, 35x25, 2 sites | 39 / 39 | 21 / 21 | 18 / 18 | 28 | 3 / 3 | 22.2 | 0 | 44.4% [39.6, 49.2] |

| Map | Identity |
|---|---|
| `agora` | Open middle with flanks. A plaza with a central block and pillars; both sites are reached from the plaza or along an outer lane. The most open map |
| `longwatch` | Lane map. Two long outer lanes (17 to 20 tile fights) around a cramped middle of small rooms with one-tile doors; a pillar in each of the two middle rooms breaks the line down their aligned doors |
| `warrens` | Tight corridors. Rooms and one- and two-tile doors everywhere; three one-tile chokes per site; the only long lines are two cross-map alleys |
| `spillway` | Vertical split. Portrait map cut in two by a spine wall with a single crossing near the sites; attackers at the bottom, one site per side |
| `trident` | Three sites: one on the centre axis and one on each wing. Short hops between neighbours, a long rotation wing to wing |
| `delta` | Three sites, deep hub. Portrait, attackers south. The centre site is the deepest (advantage 17, against 6 on `trident`'s exposed centre) and sits in a walled keep whose two side doors are the only fast way between the wings: 13 ticks wing to keep, 25 wing to wing. Without the side doors it is 23 and 32, through the attackers' courtyard, so whoever holds the keep holds the rotation |
| `fulcrum` | Contested middle. Portrait, attackers south, sites west and east. Between the sites a ring room round a central pillar that both teams reach at about the same time (contact line across its middle). Rotation through it is 28 ticks; around it, through the defender spawn, 36, a retake today's fuse cannot cover (slack -1) |
| `steppe` | Large map, far site. 44x34, asymmetric. Site 1 is 15 ticks from the defender spawn; site 2 is 32 (the most in the pool) and 46 from the attackers, past an open field with low cover. A plant on site 2 leaves the defender spawn 2 ticks of slack today. The attack route to site 2 passes 12 tiles from the defenders' push, outside the 8-tile earshot guideline; accepted, since the far site is meant to be the quiet one (site 1, the nearer, passes at 0) |
| `bazaar` | Close quarters. Four perforated stall walls run the height of the map; each site is a walled court entered through five one-tile doors, with 34 low-cover crates across the map. Longest sightline 17.3 tiles, the shortest in the pool, so most fights are at SMG and shotgun range |
| `postern` | 3v3. Small and fast: three one-tile entrances per site, 18-tick rotation |
| `culvert` | 3v3, diagonal. Spawns in opposite corners, sites in the other two, so each site has a different timing |
| `quarry` | 4v4. A central pit full of low cover that you can shoot across but not run through, sites above and below it |
| `crossfire` | Lane map, wide and shallow: 32x17, the smallest 5v5 map, three lanes running its length and a wall line at x 19 with three doors (rows 4 to 5, 8, 11 to 12) that every attack goes through. The sites sit just behind that wall, top and bottom, the defenders spawn in a pocket between and behind them, and the attackers start in the north-west corner, so site 2 is the far one for them. The longest lines, 23 tiles, run down the outer lanes. One of the two original maps, redrawn inside the bands (see "Side-balance fixes") |
| `tunnels` | 3v3, the smallest map: 24x13. Every way to a site is a one-tile hole in the wall at x 17: north, south, and the middle lane, which runs 21 tiles straight from the attackers' side into the defender spawn pocket between two low-cover windows. 2x2 sites, a 14-tick rotation. The other original map, redrawn inside the bands (see "Side-balance fixes") |

The "without" rotations for `delta` and `fulcrum` were measured on a copy of the map with those doors walled.

### `bazaar`, `delta`, `fulcrum` and `steppe` under the new timings

The timings called "incoming" below are now the rules (`rules/core.toml`: plant 12, defuse 21, kit defuse 16, fuse
80, buy phase 6), and the retake band moved with them to 26..51. "Now" in this section is the old ruleset. The
12-tile blast is not in the engine yet.

These four were drawn inside today's bands and checked against the timings the rules are moving to: plant 12,
defuse 21 (16 with a kit), fuse 80, and a charge that kills every unit within 12 tiles of it, walls or not. Slack
is fuse minus run minus defuse: "now" is today's 40-tick fuse and 7-tick defuse, "incoming" is `analyze` on a copy
of `rules/` with the four new numbers. The incoming fuse adds 26 ticks to every slack, so under it every map in the
pool, old and new, sits above the 0..25 band, which was tuned for today's fuse. Blast escape is the any-angle run
from the site centre to the nearest standable tile more than 12 tiles away (the `ibc-maptool` path code, not an
`analyze` field): on every new site a near-straight run gets out, so a defender who gives up a defuse needs 18 to
19 ticks to clear the blast.

| Map | Site | Blast escape (tiles / ticks) | Slack from nearest other site, now / incoming | Slack from defender spawn, now / incoming |
|---|---|---|---|---|
| `bazaar` | 1 | 12.4 / 19 | 8 / 34 | 15 / 41 |
| `bazaar` | 2 | 12.4 / 19 | 8 / 34 | 15 / 41 |
| `delta` | 1 | 12.2 / 18 | 22 / 48 | 15 / 41 |
| `delta` | 2 | 12.2 / 18 | 22 / 48 | 18 / 44 |
| `delta` | 3 | 12.2 / 18 | 22 / 48 | 14 / 40 |
| `fulcrum` | 1 | 12.3 / 18 | 7 / 33 | 17 / 43 |
| `fulcrum` | 2 | 12.3 / 18 | 7 / 33 | 16 / 42 |
| `steppe` | 1 | 12.0 / 18 | 8 / 34 | 19 / 45 |
| `steppe` | 2 | 12.1 / 18 | 8 / 34 | 2 / 28 |

### League with the reference bots

Measured 2026-11-28 on ruleset `03b745e5b1c47d09` (the 9-tile pistol), fuel metered:

```
ibc-bench balance --bots rusher,holder,utility,sapper,retaker,lurker,saver,forcer --maps maps --seeds 3
```

2688 games (2516 distinct), 29388 rounds. Every pair of bots plays every map on both
slots. `n` is the number of games behind the interval. The bots are described in `bots/README.md`.

| Map | Attackers win rounds | n |
|---|---|---:|
| `agora` | 57.5% [53.7, 61.2] | 192 |
| `bazaar` | 63.1% [57.7, 68.6] | 192 |
| `crossfire` | 52.4% [50.9, 53.9]* | 1280* |
| `culvert` | 56.8% [50.9, 62.8] | 192 |
| `delta` | 62.7% [57.5, 68.0] | 192 |
| `fulcrum` | 66.5% [61.5, 71.5] | 192 |
| `longwatch` | 64.7% [60.9, 68.5] | 192 |
| `postern` | 51.0% [45.6, 56.3] | 192 |
| `quarry` | 60.5% [55.7, 65.3] | 192 |
| `spillway` | 55.6% [51.5, 59.8] | 192 |
| `steppe` | 51.7% [47.2, 56.1] | 192 |
| `trident` | 69.2% [64.8, 73.6] | 192 |
| `tunnels` | 54.3% [49.9, 58.6]* | 1280* |
| `warrens` | 44.4% [39.6, 49.2] | 192 |

\* `crossfire` and `tunnels`: 20 seeds, native, interval clustered by seed (see "Side-balance fixes"). The
3-seed run above reads `crossfire` 54.3% [49.8, 58.7] and `tunnels` 64.8% [61.3, 68.4]; on `tunnels` the first
three seeds are the attackers' best (10 seeds, metered: 54.7% [47.4, 62.0] clustered by seed).

Over the whole pool attackers win 59.0% [57.7, 60.3] of rounds. That edge is in the rules and the bots, not in
one map: it was 57.5% [56.2, 58.8] before the pistol's range went from 15 tiles to 9 (`docs/rules/combat.md`).

Read these with the bots in mind: they were written before the timings changed and have not been retuned.

- `crossfire` and `tunnels` are the two original maps, where defenders spawned next to the sites. Both have
  been redrawn inside the bands, and no map is exempt from them any more.
- `trident`, `fulcrum`, `longwatch` and `bazaar` are the high ones now (63 to 69%); `warrens` is the low one.
- Figures from earlier rulesets (this file's history has them) are not comparable with these: the weapons and
  the pistol's range changed in between.
- Since 2026-11-27 the bots walk to the plant point (`SiteInfo.plant_x`, `plant_y`) instead of the box centre.
  On every map but `tunnels` (2x2 sites, so the plant point is half a tile up and left of the box centre) the
  two are the same point.

### Site fill

`crossfire`'s sites were each a plus of five `1`/`2` tiles inside a 3x3 bounding box; the four corners were
ordinary floor, so a carrier standing there could not plant. Those corners are now site tiles. Every other map
in the pool already had a solid rectangle of site tiles filling its box. Bounding boxes were already computed
from the site tiles alone (engine and viewer). Timings are unchanged; plant point and box centre stay on the
middle tile. Measured before and after on ruleset `0304dfc448350cca`, the eight reference bots against each
other on both slots, 20 seeds, native: every reported metric was identical, attackers 68.8% [66.8, 70.8] of
rounds on both (1280 games, 1067 distinct). No balance movement. The sites have since moved (see
"Side-balance fixes"); they are still filled 3x3 squares.

### Side-balance fixes

Maps changed because the league put them on one side. `tunnels` (first pass) and `longwatch` were measured
before and after on ruleset `5795cbc069627a93`, the two redraws at the end on `03b745e5b1c47d09`, each with the eight reference bots against each other on both slots, mirrors included (64 pairings):

```
ibc-bench balance --bots rusher,holder,utility,sapper,retaker,lurker,saver,forcer --maps maps/<map>.ibcmap --seeds 20 --backend native
ibc-bench balance --bots <the same eight, as .wasm files> --maps maps/<map>.ibcmap --seeds 10 --backend wasm
```

Intervals are 95% and clustered by seed: the squad bots draw their plan and their attack site from the seed, so
the games of one seed are not independent and the per-game intervals `ibc-bench` prints are too narrow. Three
seeds are too few to place a map: after the change `tunnels` reads 56.5% [52.3, 60.7] at 3 seeds (per-game
interval) and 48.1% [44.1, 52.2] at 20. The paired difference is the mean over seeds of each seed's after minus
before. Squad only: sapper, retaker, lurker, saver and forcer against each other. Retake success: share of
planted rounds the defenders won. Held: share of all rounds the defenders won without a plant.

#### `tunnels`, first pass

Superseded by the redraw below; the two walls and the two outer windows are still on the map.

Each site is reached through one 1-tile choke, (17,3) or (17,9), off one hall (x 14 to 17, rows 3 to 9) beside
the defender spawn pocket (x 19 to 22, rows 4 to 8). Two things gave the attackers the map:

- A slit sightline from the attackers' side, around (5..8, 1..3), through the middle-lane gap (13,6) and the hall
  into the back corner of site 2, and its mirror into site 1: the two longest lines of the map (19.2 and 20.6
  tiles). Walls at (14,5) and (14,7) close both.
- Defenders in the spawn pocket could not see the hall the attack comes through. Low cover at (18,5), (18,6)
  and (18,7) turns the pocket's west wall into a window they can see and shoot through but not walk through.
  The longest line is now the middle lane into the pocket, (1,6) to (22,6), 21.0 tiles.

| `tunnels` | Before | After | Paired difference |
|---|---|---|---|
| Attackers win rounds, native, 20 seeds | 73.1% [70.9, 75.2] | 48.1% [44.1, 52.2] | -24.6 [-28.3, -20.9], lower on 20 of 20 seeds |
| Attackers win rounds, wasm, 10 seeds | 72.6% [70.2, 75.1] | 49.4% [43.1, 55.7] | -23.0 [-28.6, -17.4], lower on 10 of 10 seeds |
| Squad only, native | 81.8% [79.8, 83.8] | 44.4% [35.9, 52.9] | -36.9 [-44.7, -29.0] |
| Plant rate, native | 20.5% [16.7, 24.2] | 15.5% [11.5, 19.5] | -4.8 [-7.3, -2.3] |
| Retake success, native | 16.8% [14.5, 19.2] | 35.5% [26.5, 44.4] | +21.9 [+15.1, +28.6] |
| Held, native | 23.5% [21.5, 25.5] | 46.4% [42.3, 50.4] | +22.5 [+18.9, +26.1] |
| Ends by elimination / defuse, native | 96.5% / 3.4% | 94.5% / 5.5% | detonation and timeout under 0.1% in both |

Alone, the walls moved attackers -8.8 [-11.7, -5.9] and the windows -15.9 [-19.8, -12.0] (native, 20 seeds),
so the two parts add up. Of the windows the middle one matters most: (18,6) alone -6.9, (18,5) and (18,7)
together -1.5, all three -15.9. First contact moved from tick 12.5 to 19.6 and tie-broken matches from 19.6% to
6.5%. The site-holding bots (holder, lurker, retaker, sapper, saver) won 10 to 15% of their defending rounds
before and 40 to 55% after. rusher barely moved on either side; utility lost 9 points attacking and none
defending. Squad only fell further than the pool, to 44%, but its interval contains 50%.

#### `longwatch`

The doors of the two middle rooms (x 20 to 25, rows 8 to 12 and 16 to 20) line up vertically: (20..22,7),
(23..24,13), (23..24,15) and (20..22,21). A 12 to 19 tile line ran through them from the site room's north-west
corner (19..20, 2..3), the longest on the map ((19,1) to (25,20), 19.9 tiles), and its mirror from site 2.
Attackers who planted and sat in that corner shot retakers coming down the middle, which is also the rotation
route. A wall at (22,9) and one at (22,19), a pillar in each middle room, break it. The longest line is now
(21,1) to (25,20), 19.4 tiles, past the pillar's side; a charge on the centre is seen from 73 tiles instead of
93, and the mean hold position sees 73% of the site instead of 82%. Timings are unchanged.

| `longwatch` | Before | After | Paired difference |
|---|---|---|---|
| Attackers win rounds, native, 20 seeds | 56.9% [53.9, 60.0] | 51.5% [47.8, 55.1] | -5.3 [-7.9, -2.7], lower on 17 of 20 seeds |
| Attackers win rounds, wasm, 10 seeds | 57.1% [52.1, 62.1] | 50.9% [44.7, 57.0] | -6.1 [-10.4, -1.7], lower on 9 of 10 seeds |
| Squad only, native | 64.3% [59.1, 69.5] | 59.0% [52.9, 65.1] | -5.0 [-9.6, -0.3] |
| Plant rate, native | 71.1% [69.6, 72.6] | 71.5% [69.4, 73.6] | +0.4 [-1.1, +1.9] |
| Retake success, native | 27.7% [24.7, 30.6] | 33.8% [30.4, 37.3] | +6.1 [+3.4, +8.8] |
| Held, native | 23.4% [21.6, 25.2] | 24.4% [22.1, 26.7] | +0.9 [-0.6, +2.4] |
| Ends by elimination / defuse, native | 75.6% / 19.7% | 72.3% / 24.2% | defuse +4.4 [+2.8, +6.1] |
| Ends by detonation / timeout, native | 2.4% / 2.3% | 1.9% / 1.6% | |

The plant rate did not move; what changed is the retake, as intended. Fights got shorter: kills at 10 to 20
tiles fell from 24% to 8% of all kills and the mean kill distance from 7.8 to 6.5 tiles, so much of the map's
long-range fighting went down this line rather than the outer lanes. holder and rusher lost 15 to 16 points
attacking; defending, every bot but rusher and utility gained 6 to 11 points.

#### `crossfire` and `tunnels`, redrawn

The two original maps had the sites in the corners beside the defender spawn and were exempt from the bands
(six flags each). Both were redrawn on 2026-11-28 so that they pass every band, and the pool test now holds
them to the bands like the others. Measured on ruleset `03b745e5b1c47d09` (the 9-tile pistol), same commands
and bots as above; "before" is the old map on the same ruleset.

**`crossfire`.** On paper the old layout favoured the defenders (they reached a site 31 to 35 ticks before the
attackers); with the reference bots the attackers won 62%, and hardly a round was about the sites: one round
in five saw a plant. The replays show why. The fastest way to site 1 was the upper lane, 18 tiles of straight
corridor along rows 4 and 5. The defenders pushed out of their corner into it and met the attackers coming
down it in a column; on the previous ruleset attackers got the first kill in 65% of rounds and 41% of all
kills fell in that one lane (128 games, 2 seeds).

- **Sites** moved from the east corners to (21..23, 1..3) and (21..23, 13..15), one tile behind the wall at
  x 19, and the **defender spawn** from (28..30, 5..6) to (28..30, 7..9), between and behind them. Defenders
  run 13 and 14 ticks to a site instead of 5 and 12, attackers 29 and 32 instead of 40 and 43.
- **The outer lanes are broken twice.** The `###` blocks at (13..15, 4) and (13..15, 12) and the low cover at
  (13, 6) are replaced by 2x2 islands at (14..15, 5..6) and (14..15, 10..11), with a pillar at (11, 5) and
  (11, 11) before them. No straight corridor leads from the attackers' side to a site door, and the 26 to 30
  tile diagonals that crossed the map through the doors are closed.
- **The middle door** in the x 19 wall moved from row 9 to row 8, the low cover at (25, 8) became a wall and
  (9, 4) was walled: these close the remaining lines over 24 tiles.
- **Attacker spawn** moved one tile in from the corner, (1..3, 1..2) to (2..4, 2..3), which brings site 2's
  advantage from 20 ticks to 18.

Size, the three lanes, the three doors of the x 19 wall (widths 2, 1, 2), the 18-tick rotation and the
north-west attacker corner are as before.

| `crossfire` | Before | After | Paired difference |
|---|---|---|---|
| Attackers win rounds, native, 20 seeds | 61.9% [60.1, 63.8] | 52.4% [50.9, 53.9] | -9.5 [-11.6, -7.5], lower on 20 of 20 seeds |
| Attackers win rounds, wasm, 10 seeds | 62.5% [59.4, 65.5] | 52.7% [50.5, 54.9] | -9.8 [-12.4, -7.1], lower on 10 of 10 seeds |
| Squad only, native | 74.0% [70.4, 77.6] | 63.1% [59.4, 66.7] | -10.9 [-15.9, -5.9] |
| Plant rate, native | 19.9% [18.3, 21.5] | 47.0% [45.3, 48.7] | +27.1 [+25.2, +28.9] |
| Retake success, native | 16.9% [14.2, 19.5] | 31.3% [29.1, 33.4] | +14.4 [+11.2, +17.6] |
| Held, native | 34.8% [33.0, 36.5] | 32.8% [31.2, 34.5] | -1.9 [-3.9, +0.1] |
| Ends by elimination / defuse, native | 90.8% / 3.3% | 80.6% / 14.8% | defuse +11.5 [+10.0, +12.9] |
| Ends by detonation / timeout, native | 2.5% / 3.4% | 2.8% / 1.8% | |

The mean kill distance fell from 10.9 to 7.1 tiles and tie-broken matches from 7.7% to 3.0%. The squad bots
alone still favour the attackers (63%).

**`tunnels`.** After its first pass (above) the weapons ruleset left it on the defenders' side: attackers
41%, and 45% of rounds were held without a plant. Each site had one way in, a one-tile hole, with the
defenders spawning 4 tiles from both.

- **Sites** moved from the east corners to (17..18, 1..2) and (17..18, 10..11), 4 tiles west. Attackers run
  25 and 27 ticks instead of 29 and 32, defenders 10 and 9 instead of 6 and 6.
- **A third way in.** The middle window (18, 6) is floor now, so the middle lane leads into the spawn pocket
  and round to either site; the windows at (18, 5) and (18, 7) stay. The cut is 3 one-tile routes instead
  of 2.
- **The pocket is opener.** Its wall stubs lost a tile each, (19, 4) and (19, 8), and a piece of low cover at
  (20, 6) stands in the new doorway's line.
- **Defender spawn** is a column, (22, 5..7), instead of the first three tiles of a 2x2 block, so neither site
  is the nearer one by accident of tile order.

| `tunnels` | Before | After | Paired difference |
|---|---|---|---|
| Attackers win rounds, native, 20 seeds | 41.4% [36.5, 46.2] | 54.3% [49.9, 58.6] | +12.9 [+9.8, +15.9], higher on 20 of 20 seeds |
| Attackers win rounds, wasm, 10 seeds | 43.3% [34.8, 51.8] | 54.7% [47.4, 62.0] | +11.5 [+7.6, +15.3], higher on 10 of 10 seeds |
| Squad only, native | 45.3% [37.0, 53.6] | 50.6% [42.0, 59.2] | +5.3 [-0.8, +11.4] |
| Plant rate, native | 30.5% [26.2, 34.9] | 48.4% [46.1, 50.8] | +17.9 [+14.4, +21.4] |
| Retake success, native | 45.8% [38.8, 52.7] | 35.0% [30.6, 39.4] | -10.8 [-16.1, -5.4] |
| Held, native | 45.4% [40.5, 50.3] | 28.9% [26.0, 31.8] | -16.5 [-20.1, -12.9] |
| Ends by elimination / defuse, native | 80.9% / 13.2% | 82.9% / 16.9% | |
| Ends by detonation / timeout, native | 1.3% / 4.6% | 0.2% / 0.0% | timeout -4.6 [-5.4, -3.7] |

How far to trust these. A map mirrored top to bottom is the same map to a player, but the bots break ties
differently on it and a team uses the first `team_size` spawn tiles in row order, so a map and its mirror
read a few points apart: the new `crossfire` 52.4% and 55.5%, the new `tunnels` 52.5% and 54.4% (40 seeds),
the old `tunnels` 40.5% and 46.7%. Read every figure here as good to about three points, and `tunnels` only
at 20 seeds or more: its first three seeds alone read 65%.

Single tiles moved the result by more than that while the maps were being drawn. Worth knowing before the
next edit (native, 20 seeds, mean of the map and its mirror):

- `crossfire` with the sites and spawn moved but the lanes left straight: attackers 75%. The islands and
  pillars are what balance the map, not the timings.
- `crossfire` with a one-tile door at (19, 5) instead of the two-tile door (19, 4..5), on the previous
  ruleset: 75% against 51% without. Do not narrow the outer doors.
- `crossfire` with the sites one column west, against the x 19 wall, on the previous ruleset: 62 to 65% and
  a plant rate over 50%. A site needs the tile of floor between it and the door wall.
- `crossfire` without the two lane pillars: 52% on the previous ruleset, 58% with the 9-tile pistol.
- `tunnels` without the low cover at (20, 6): 54% (40 seeds). With the pocket's wall stubs left at two
  tiles: 47%.

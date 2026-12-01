# Zombie system plan

The horde is up to **one million** zombies at once (a hard cap,
`HordeConfig::max_alive`), drawn as simple green dots. Larger boss zombies use
their own system and store their health.

Like the map, the simulation is CPU code with no OpenGL access and a seeded
RNG, so the same map, seed and inputs always give the same horde, and it can be
unit tested. The GPU only draws.

```
HordeSim (Resources::horde)
├── horde: Horde                  one entry per zombie, each field in its own array
│   ├── pos:     Vec<Vec2>        XZ position (height comes from the terrain)
│   ├── track:   Vec<u32>         route being followed in spawn mode
│   ├── seg:     Vec<u32>         last polyline segment, so lookups walk forward
│   ├── s:       Vec<f32>         distance travelled along the route
│   ├── lateral: Vec<f32>         sideways offset, share of the valley floor
│   ├── speed:   Vec<f32>         per-zombie speed (world units per second)
│   └── mode:    Vec<Mode>        Spawn | Objective | Dead
├── objectives: Vec<ObjectiveState>   { pos, progress, captured }
├── tracks, emitters               one per route / spawn
├── field: FlowField               objective flow field (prefers roads)
├── grid: SpatialGrid              rebuilt every step
└── crowd: CrowdField              density push, from the grid's cell counts
```

## Modules

| File                          | Job                                                          |
|-------------------------------|--------------------------------------------------------------|
| `zombies/mod.rs`              | `HordeConfig`, `Horde` (arrays), compaction and reordering   |
| `zombies/sim.rs`              | `HordeSim`: emit, move, consume, compact, re-bucket          |
| `zombies/spawn.rs`            | `WaveConfig` and one `Emitter` per spawn point               |
| `zombies/follow.rs`           | `Mode`, `Track`, `Follower`, the shared `advance` function   |
| `zombies/field.rs`            | Objective flow field (multi-source Dijkstra on the grid)     |
| `zombies/grid.rs`             | Uniform spatial grid, rebuilt every step by counting sort    |
| `zombies/crowd.rs`            | Crowd pressure from the grid's counts                        |
| `zombies/bosses.rs`           | `BossKind`, stats by difficulty, the boss wave planner       |
| `zombies/assets/`             | Boss meshes (OBJ + MTL) and the script that generates them   |
| `components/boss.rs`          | `Boss`, `Health`, `PathFollower`, `Ranged`                   |
| `systems/horde.rs`            | Builds the sim per map, fixed-step update, Horde window (F2) |
| `systems/boss.rs`             | `spawn_boss`; moves bosses with the same `follow::advance`   |
| `systems/wave_manager.rs`     | Plays boss waves for a difficulty, Boss waves window (F3)    |
| `render/obj.rs`               | OBJ loader (one part per material) for `Primitive::Model`    |
| `systems/horde_renderer.rs`   | Streams positions to a VBO, draws `GL_POINTS`                |
| `shaders/horde.vert`, `.frag` | Terrain height from a texture, round dots, shared fog        |

`map/carve.rs` now exposes `valley_half_width`, so the horde spreads across
exactly the valley the map carved. New dependency: `rayon`.

## Data layout

* The horde is **not** stored as hecs entities. A million entities would pay
  per-entity overhead for spawning and despawning, and nothing needs to query
  a single horde zombie. `HordeSim` lives in `Resources::horde` and the horde
  stores each field in its own array.
* Removal is by **tombstone**: a killed or consumed zombie's mode becomes
  `Dead`, queries skip it, and the end of the step compacts every array in
  one pass (keeping order). This keeps the grid valid between steps, so many
  weapon hits per frame cost nothing extra.
* Horde zombies have **no health**: any weapon hit kills. Weapons differ only
  in area of effect, rate of fire and accuracy.
* Bosses **are** hecs entities: `Transform`, `Health`, `PathFollower`, `Boss`,
  plus a `MeshRenderer` cube for now. `PathFollower` wraps a `Follower`, the
  same state as one horde entry, and both move with `follow::advance`.

## Bosses and waves

Three kinds, each a hecs entity drawn with its own low-poly mesh
(`Primitive::Model`, one colour per material), turned to face where it
walks:

| Kind      | Health | Speed (× horde) | On arrival | Special                      | Cost |
|-----------|--------|-----------------|------------|------------------------------|------|
| Brute     | 1200   | 0.45            | +400       | Slow, soaks damage           | 3    |
| Runner    | 150    | 2.0             | +60        | Fast, dies quickly           | 1    |
| Artillery | 500    | 0.6             | +150       | Stops 18 units out, bombards | 4    |

Artillery has a `Ranged` component: once in objective mode and within range
of an uncaptured objective it stops and adds capture progress over time
(15 per second at difficulty 0).

**Difficulty** runs from 0 to 10 and sets everything:

* Health +15% and speed +3% per point; bombarding +10% per point.
* First wave after 60 s (difficulty 0) down to 30 s (10); then a wave every
  90 s down to 40 s.
* Each wave has a budget of `(2 + 2·difficulty) × (1 + 0.2·wave)` points,
  spent at random on the unlocked kinds (weights 5 runners : 3 brutes :
  2 artillery). Brutes unlock at wave 2 (wave 1 from difficulty 5);
  artillery at wave 5, 3 from difficulty 2, and 2 from difficulty 7
  (counting from 1).
* Spacing: runners come in packs of up to 4, half a second apart, packs
  6 s apart; brutes from 4 s in, 5 s apart, alternating two spawns;
  artillery after the brutes, on the same spawns, 8 s apart.
* At most `5 + 3·difficulty` bosses alive; due bosses wait for room.

Planning is a pure function of difficulty, wave and a seeded RNG
(`plan_wave`), and runs on the horde's simulated time, so pausing the
horde pauses waves. Changing the difficulty mid-battle affects the next
wave onward.

## Timestep

The horde runs on a **fixed timestep** (`step_hz`, default 30 Hz) with an
accumulator in `systems/horde.rs`, capped at 4 steps a frame so a slow frame
can't snowball. This keeps the simulation deterministic for a seed and makes
it testable. Rendering draws the latest step. Bosses move on the frame delta.

## Spawning

* Each spawn point gets an **emitter** that releases zombies at a rate, with a
  random phase and per-step jitter, instead of all at once. The rate starts
  at `WaveConfig::start_rate`, grows by `growth_per_minute`, and is capped at
  `max_rate`, so the population climbs toward `max_alive`.
* A new zombie picks up its spawn's route and draws:
  * `lateral` from a normal distribution (`lateral_spread`), clamped to
    `[-1, 1]`, as a share of the valley floor's half width (so the crowd
    widens with the valley toward the objective);
  * `speed` from a normal distribution around `base_speed`, clamped to
    `speed_range`;
  * a random head start within the step, so releases don't clump.
* Emitters pause while the horde is at `max_alive`.

## Pathing

1. **Spawn mode.** Position = the route's point at distance `s`, plus
   `lateral` along the route's normal. `s += speed * dt` each step. The
   cached segment means a lookup only walks a step or two. Routes from the
   same edge share trunks, so crowds merge without extra work.
2. **Spread.** The per-zombie `lateral` and `speed` string the horde out
   across and along the valley. There are no neighbour checks; separation is
   added later only if the crowd looks wrong.
3. **Switch.** When the distance left on the route drops below
   `objective_threshold`, the zombie switches to objective mode. Each
   zombie's threshold varies by up to `threshold_jitter` either way (derived
   from its random speed, so no extra state), so the horde doesn't switch
   along one line across the valley. If the route's objective has already
   been captured, the zombie follows the route all the way into the crater
   instead, so it leaves along the roads rather than over the valley wall.
4. **Objective mode.** Zombies follow the **objective flow field**: a
   multi-source Dijkstra on the heightfield grid, seeded from every
   uncaptured objective, where climbing costs `slope_cost` per unit of height
   and open ground costs `offroad_cost` times as much as the carved valleys,
   craters and ring road. Without the road cost the field sent zombies
   cross-country over ridges after a capture.
   Each sample stores a walking direction (the cost gradient, or the best
   neighbour on ridges), blended bilinearly. The field is rebuilt whenever an
   objective is captured. With every objective captured the field is empty
   and the horde stands still.
5. **Crowding.** A flow field funnels everyone onto the same shortest path,
   single file. `CrowdField` turns the grid's per-cell counts into an excess
   density (above `crowd_comfortable` zombies per square unit) and pushes
   objective-mode zombies down its gradient, scaled by `crowd_strength`. The
   walk direction is `field + push`, capped at walking speed. It reuses the
   grid's counts, so it costs no extra pass over the horde.

## Capture

* A zombie within `capture_fraction` of an uncaptured objective's crater
  radius is **consumed forever**: it is removed and adds one to that
  objective's capture progress. It is never re-emitted; the emitters keep
  producing new zombies, so the waves set the population.
* A boss that arrives adds its `capture_weight` instead.
* At `capture_needed` the objective is captured, stops consuming, and the
  flow field is rebuilt without it, so the horde moves on (often along the
  ring road).

## Weapons and hit tests

* `grid.rs` buckets zombie indices into a uniform grid (`grid_cell`, default
  2 units, also the crowd cell size) once per step with a counting sort: count per cell, prefix sum,
  scatter. Every `reorder_interval` steps the horde arrays are reordered into
  cell order, which keeps the movement pass cache-friendly; the grid is then
  marked reordered instead of rebuilt.
* `HordeSim::kill_in_circle(centre, radius)` visits only the cells the circle
  overlaps and tombstones every zombie inside. Accuracy will offset the impact
  point and rate of fire will limit how often a weapon can call it.
* Because the simulation is on the CPU, the grid has no effect on rendering.

## Rendering

* GL 3.3 core has no compute shaders or SSBOs, which is the main reason the
  simulation is not on the GPU.
* Each frame, the XZ positions are streamed into a VBO (orphaned, then
  filled, to avoid stalls) and drawn as `GL_POINTS`: 8 MB at a million.
* The vertex shader samples terrain height from the heightfield, uploaded per
  map as an `R32F` texture, so the CPU only handles 2D positions.
* `gl_PointSize` scales with distance to the camera, dots are round, and the
  fragment shader uses the same fog as the terrain.

## Debug UI

The **Horde** window (F2): alive count and step time, emitted / consumed /
killed, the current wave rate, pause / step / kill all / restart, capture
progress per objective, wave and movement sliders, and test tools: strike an
objective (kills inside a radius, damages bosses) and spawn a boss.

Still to come: overlays for the flow field and grid occupancy.

## Performance

Measured with `cargo test --release -- --ignored --nocapture million` on a
4-core cloud machine: a million zombies take about 12–16 ms a step, about
26–33 ms on the step that reorders the arrays (once a second). More cores scale the
movement and reordering passes.

## Tests

* A zombie on a route reaches its objective in about `route length / speed`.
* `lateral` and `speed` samples match their configured spread and clamps.
* Grid queries return exactly the same zombies as a brute-force search.
* Following the flow field from around the map edge always reaches an
  objective, and removing a source changes the field.
* Consumed zombies add to capture progress and leave the horde; every
  emitted zombie is either alive or consumed.
* Strikes kill exactly the zombies inside the circle.
* A route to a captured objective is followed to its end.
* Crowds push outward, and a comfortable density doesn't push at all.
* Boss waves: harder means more bosses sooner; plans stay within budget and
  unlocks; easy first waves are runners only; hard waves bring every kind;
  stats scale with difficulty.
* The boss meshes load, keep their materials, and stand on y = 0.
* `max_alive` is never exceeded.
* Same seed and inputs give the same horde after N steps.

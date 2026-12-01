//! The horde simulation: emit, move, consume, compact, re-bucket. One call
//! to [`HordeSim::step`] is one fixed timestep.

use std::time::Instant;

use glam::Vec2;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use rayon::prelude::*;

use super::crowd::CrowdField;
use super::field::FlowField;
use super::follow::{self, FollowParams, Follower, Mode, Target, Track};
use super::grid::SpatialGrid;
use super::spawn::Emitter;
use super::{Horde, HordeConfig, normal};
use crate::map::{Heightfield, Map, ValleyConfig, valley_half_width};

/// Capture state of one of the map's objectives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectiveState {
    pub pos: Vec2,
    /// Zombies (and boss weight) consumed so far.
    pub progress: u32,
    pub captured: bool,
}

/// Running totals, for the debug UI and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HordeStats {
    pub steps: u64,
    pub emitted: u64,
    pub consumed: u64,
    pub killed: u64,
    /// Wall time of the last step.
    pub step_ms: f32,
}

/// The horde and everything it needs to move: tracks, emitters, the
/// objective flow field and the spatial grid.
pub struct HordeSim {
    pub config: HordeConfig,
    pub horde: Horde,
    pub objectives: Vec<ObjectiveState>,
    pub stats: HordeStats,
    /// Seconds of simulated time.
    pub elapsed: f32,
    tracks: Vec<Track>,
    emitters: Vec<Emitter>,
    field: FlowField,
    grid: SpatialGrid,
    crowd: CrowdField,
    targets: Vec<Option<Target>>,
    heights: Heightfield,
    /// Per-sample walking cost for the flow field (roads cheap, open ground
    /// `offroad_cost`).
    walk_cost: Vec<f32>,
    valley: ValleyConfig,
    capture_radius: f32,
    /// Entries killed since the last step (still in the arrays as `Dead`).
    pending_dead: usize,
    rng: ChaCha8Rng,
}

impl HordeSim {
    pub fn new(map: &Map, config: HordeConfig) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(config.seed);
        let mut tracks = Vec::new();
        let mut emitters = Vec::new();
        for tree in &map.paths {
            for route in &tree.routes {
                let track = tracks.len() as u32;
                tracks.push(Track::new(route, tree.objective));
                emitters.push(Emitter::new(route.spawn, track, &mut rng));
            }
        }
        // Emitters in spawn order, so the same map always releases the same way.
        emitters.sort_by_key(|e| e.spawn);
        let objectives = map
            .objectives
            .iter()
            .map(|o| ObjectiveState {
                pos: o.pos,
                progress: 0,
                captured: false,
            })
            .collect();
        let walk_cost = road_cost(map, config.offroad_cost);
        let mut sim = Self {
            grid: SpatialGrid::new(map.config.size, config.grid_cell),
            crowd: CrowdField::default(),
            capture_radius: map.config.crater.objective_radius * config.capture_fraction,
            config,
            horde: Horde::default(),
            objectives,
            stats: HordeStats::default(),
            elapsed: 0.0,
            tracks,
            emitters,
            field: FlowField::default(),
            targets: Vec::new(),
            walk_cost,
            heights: map.heights.clone(),
            valley: map.config.valley,
            pending_dead: 0,
            rng,
        };
        sim.rebuild_field();
        sim
    }

    /// Recomputes the flow field and targets from the uncaptured objectives.
    fn rebuild_field(&mut self) {
        let r = self.capture_radius;
        self.targets = self
            .objectives
            .iter()
            .map(|o| {
                (!o.captured).then_some(Target {
                    pos: o.pos,
                    radius_sq: r * r,
                })
            })
            .collect();
        let sources: Vec<(Vec2, f32)> = self
            .objectives
            .iter()
            .filter(|o| !o.captured)
            .map(|o| (o.pos, r))
            .collect();
        self.field = if sources.is_empty() {
            FlowField::default()
        } else {
            FlowField::build(
                &self.heights,
                &sources,
                &self.walk_cost,
                self.config.slope_cost,
            )
        };
    }

    /// Living zombies (killed ones are removed at the next step).
    pub fn alive(&self) -> usize {
        self.horde.len() - self.pending_dead
    }

    #[allow(dead_code)] // for weapons and debug views
    pub fn field(&self) -> &FlowField {
        &self.field
    }

    #[allow(dead_code)] // for weapons and debug views
    pub fn grid(&self) -> &SpatialGrid {
        &self.grid
    }

    #[allow(dead_code)] // for weapons and debug views
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Number of spawn points with an emitter.
    pub fn spawn_count(&self) -> usize {
        self.emitters.len()
    }

    /// What [`follow::advance`] needs; also used for bosses.
    pub fn follow_params(&self) -> FollowParams<'_> {
        FollowParams {
            tracks: &self.tracks,
            field: &self.field,
            valley: &self.valley,
            targets: &self.targets,
            objective_threshold: self.config.objective_threshold,
            threshold_jitter: self.config.threshold_jitter,
            crowd: &self.crowd,
        }
    }

    /// A new walker at the start of spawn `emitter`'s route, with a random
    /// sideways offset and a speed of `speed_scale` times a random zombie
    /// speed.
    pub fn new_follower(&mut self, emitter: usize, speed_scale: f32) -> Follower {
        let track = self.emitters[emitter % self.emitters.len()].track;
        let f = make_follower(
            &mut self.rng,
            &self.config,
            &self.tracks,
            &self.valley,
            track,
            0.0,
        );
        Follower {
            speed: f.speed * speed_scale,
            ..f
        }
    }

    /// Adds capture progress to an objective, capturing it (and rebuilding
    /// the flow field) once enough has arrived.
    pub fn add_capture(&mut self, objective: usize, amount: u32) {
        let needed = self.config.capture_needed;
        let Some(o) = self.objectives.get_mut(objective) else {
            return;
        };
        if o.captured {
            return;
        }
        o.progress = o.progress.saturating_add(amount);
        if o.progress >= needed {
            o.captured = true;
            self.rebuild_field();
        }
    }

    /// Kills every zombie within `radius` of `centre`. Returns how many died.
    /// The grid stays valid: dead entries are skipped until the next step
    /// removes them.
    pub fn kill_in_circle(&mut self, centre: Vec2, radius: f32) -> usize {
        let mut killed = 0;
        let Self { grid, horde, .. } = self;
        grid.query_circle(&horde.pos, centre, radius, |i| {
            if horde.mode[i] != Mode::Dead {
                horde.mode[i] = Mode::Dead;
                killed += 1;
            }
        });
        self.pending_dead += killed;
        self.stats.killed += killed as u64;
        killed
    }

    pub fn kill_all(&mut self) {
        let alive = self.alive();
        self.stats.killed += alive as u64;
        self.horde.clear();
        self.pending_dead = 0;
        self.grid.rebuild(&self.horde.pos);
        self.crowd.rebuild(&self.grid, 1.0, 0.0);
    }

    /// Advances the horde by one fixed step of `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        let start = Instant::now();
        self.emit(dt);
        let consumed = self.move_all(dt);
        for (objective, &n) in consumed.iter().enumerate() {
            if n > 0 {
                self.stats.consumed += n as u64;
                self.add_capture(objective, n);
            }
        }
        if self.pending_dead > 0 || consumed.iter().any(|&n| n > 0) {
            self.horde.remove_dead();
            self.pending_dead = 0;
        }
        self.grid.rebuild(&self.horde.pos);
        let cfg = &self.config;
        self.crowd
            .rebuild(&self.grid, cfg.crowd_comfortable, cfg.crowd_strength);
        let interval = self.config.reorder_interval.max(1) as u64;
        if self.stats.steps % interval == interval - 1 {
            let order = self.grid.cell_order().to_vec();
            self.horde.permute(&order);
            self.grid.mark_reordered();
        }
        self.elapsed += dt;
        self.stats.steps += 1;
        self.stats.step_ms = start.elapsed().as_secs_f32() * 1000.0;
    }

    fn emit(&mut self, dt: f32) {
        let rate = self.config.waves.rate_at(self.elapsed);
        let jitter = self.config.waves.jitter;
        for k in 0..self.emitters.len() {
            let n = self.emitters[k].release(rate, jitter, dt, &mut self.rng);
            let room = self.config.max_alive.saturating_sub(self.alive());
            let track = self.emitters[k].track;
            for _ in 0..n.min(room) {
                // Spread releases across the step so they don't clump.
                let head_start = self.rng.random::<f32>() * dt;
                let f = make_follower(
                    &mut self.rng,
                    &self.config,
                    &self.tracks,
                    &self.valley,
                    track,
                    head_start,
                );
                self.horde.push(f);
                self.stats.emitted += 1;
            }
        }
    }

    /// Moves every zombie in parallel. Returns how many each objective
    /// consumed.
    fn move_all(&mut self, dt: f32) -> Vec<u32> {
        let n_obj = self.objectives.len();
        let params = FollowParams {
            tracks: &self.tracks,
            field: &self.field,
            valley: &self.valley,
            targets: &self.targets,
            objective_threshold: self.config.objective_threshold,
            threshold_jitter: self.config.threshold_jitter,
            crowd: &self.crowd,
        };
        let h = &mut self.horde;
        h.pos
            .par_iter_mut()
            .zip(h.seg.par_iter_mut())
            .zip(h.s.par_iter_mut())
            .zip(h.mode.par_iter_mut())
            .zip(h.track.par_iter())
            .zip(h.lateral.par_iter())
            .zip(h.speed.par_iter())
            .with_min_len(4096)
            .fold(
                || vec![0u32; n_obj],
                |mut acc, ((((((pos, seg), s), mode), &track), &lateral), &speed)| {
                    if *mode != Mode::Dead {
                        let mut f = Follower {
                            pos: *pos,
                            track,
                            seg: *seg,
                            s: *s,
                            lateral,
                            speed,
                            mode: *mode,
                        };
                        if let Some(o) = follow::advance(&params, &mut f, dt) {
                            acc[o] += 1;
                        }
                        *pos = f.pos;
                        *seg = f.seg;
                        *s = f.s;
                        *mode = f.mode;
                    }
                    acc
                },
            )
            .reduce(
                || vec![0u32; n_obj],
                |mut a, b| {
                    a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
                    a
                },
            )
    }
}

/// Walking cost per heightfield sample: 1 on the carved valleys, the ring
/// road and in craters, `offroad` elsewhere. Without it the flow field sends
/// zombies straight over ridges, and a valley whose objective has fallen
/// leads them sideways into its wall.
fn road_cost(map: &Map, offroad: f32) -> Vec<f32> {
    let valley = &map.config.valley;
    let routes = map.routes().flat_map(|r| {
        r.points
            .iter()
            .zip(&r.remaining)
            .map(|(&p, &rem)| (p, valley_half_width(valley, rem)))
    });
    let ring_half = 0.5 * map.config.ring.width;
    let ring = map
        .ring_road
        .iter()
        .filter(|_| map.config.ring.enabled)
        .map(move |&p| (p, ring_half));
    let crater = &map.config.crater;
    let objectives = map
        .objectives
        .iter()
        .map(|o| (o.pos, crater.objective_radius));
    let spawns = map.spawns.iter().map(|s| (s.pos, crater.spawn_radius));
    FlowField::road_cost(
        &map.heights,
        routes.chain(ring).chain(objectives).chain(spawns),
        offroad,
    )
}

fn make_follower(
    rng: &mut impl Rng,
    cfg: &HordeConfig,
    tracks: &[Track],
    valley: &ValleyConfig,
    track: u32,
    head_start: f32,
) -> Follower {
    let lateral = normal(rng, 0.0, cfg.lateral_spread).clamp(-1.0, 1.0);
    let (lo, hi) = cfg.speed_range;
    let speed = cfg.base_speed * normal(rng, 1.0, cfg.speed_spread).clamp(lo, hi.max(lo));
    let s = speed * head_start;
    let mut seg = 0;
    let pos = tracks[track as usize].position(&mut seg, s, lateral, valley);
    Follower {
        pos,
        track,
        seg,
        s,
        lateral,
        speed,
        mode: Mode::Spawn,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{MapConfig, generate};
    use crate::zombies::WaveConfig;

    fn map() -> Map {
        generate(&MapConfig {
            resolution: 0.6,
            ..Default::default()
        })
    }

    fn quiet() -> HordeConfig {
        HordeConfig {
            waves: WaveConfig {
                start_rate: 0.0,
                growth_per_minute: 0.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn a_zombie_arrives_in_about_route_length_over_speed() {
        let map = map();
        let mut sim = HordeSim::new(&map, quiet());
        let f = sim.new_follower(0, 1.0);
        let length = sim.tracks()[f.track as usize].length;
        sim.horde.push(f);
        let dt = 1.0 / 30.0;
        let mut t = 0.0;
        while sim.alive() > 0 {
            sim.step(dt);
            t += dt;
            assert!(t < 3.0 * length / f.speed, "never arrived");
        }
        let expected = length / f.speed;
        assert!(
            t > 0.7 * expected && t < 1.4 * expected,
            "{t} vs {expected}"
        );
        assert_eq!(sim.stats.consumed, 1);
        assert_eq!(sim.objectives.iter().map(|o| o.progress).sum::<u32>(), 1);
    }

    #[test]
    fn spread_matches_the_config() {
        let map = map();
        let mut sim = HordeSim::new(&map, quiet());
        let fs: Vec<Follower> = (0..20_000).map(|i| sim.new_follower(i, 1.0)).collect();
        let cfg = &sim.config;
        assert!(fs.iter().all(|f| (-1.0..=1.0).contains(&f.lateral)));
        let (lo, hi) = cfg.speed_range;
        assert!(fs.iter().all(|f| {
            f.speed >= cfg.base_speed * lo - 1e-4 && f.speed <= cfg.base_speed * hi + 1e-4
        }));
        let mean = fs.iter().map(|f| f.speed).sum::<f32>() / fs.len() as f32;
        assert!((mean / cfg.base_speed - 1.0).abs() < 0.01, "{mean}");
        let sd = (fs.iter().map(|f| f.lateral.powi(2)).sum::<f32>() / fs.len() as f32).sqrt();
        assert!((sd - cfg.lateral_spread).abs() < 0.03, "{sd}");
    }

    #[test]
    fn capture_consumes_zombies_and_retargets() {
        let map = map();
        let mut sim = HordeSim::new(
            &map,
            HordeConfig {
                capture_needed: 50,
                waves: WaveConfig {
                    start_rate: 30.0,
                    growth_per_minute: 0.0,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let dt = 1.0 / 30.0;
        for _ in 0..(30 * 240) {
            sim.step(dt);
            if sim.objectives.iter().any(|o| o.captured) {
                break;
            }
        }
        let captured: Vec<usize> = (0..sim.objectives.len())
            .filter(|&i| sim.objectives[i].captured)
            .collect();
        assert!(
            !captured.is_empty(),
            "nothing captured: {:?}",
            sim.objectives
        );
        assert!(sim.stats.consumed >= 50);
        assert_eq!(
            sim.stats.emitted,
            sim.stats.consumed + sim.alive() as u64,
            "every zombie is either alive or consumed"
        );
        // A captured objective no longer consumes and is no longer a source.
        let o = sim.objectives[captured[0]].pos;
        assert!(sim.field().distance(o) > 0.0 || sim.objectives.iter().all(|o| o.captured));
    }

    #[test]
    fn routes_to_a_captured_objective_are_followed_to_the_end() {
        let map = map();
        let mut sim = HordeSim::new(&map, quiet());
        let mut f = sim.new_follower(0, 1.0);
        let track = &sim.tracks()[f.track as usize];
        let (objective, length) = (track.objective, track.length);
        sim.add_capture(objective, u32::MAX);
        let params = sim.follow_params();
        while f.mode == Mode::Spawn {
            follow::advance(&params, &mut f, 1.0 / 30.0);
        }
        assert!(f.s >= length, "switched {} early", length - f.s);
    }

    #[test]
    fn strikes_kill_only_inside_the_circle() {
        let map = map();
        let mut sim = HordeSim::new(&map, HordeConfig::default());
        let dt = 1.0 / 30.0;
        for _ in 0..300 {
            sim.step(dt);
        }
        let before = sim.alive();
        let c = sim.horde.pos[before / 2];
        let inside = sim
            .horde
            .pos
            .iter()
            .filter(|p| p.distance(c) <= 5.0)
            .count();
        assert_eq!(sim.kill_in_circle(c, 5.0), inside);
        assert_eq!(sim.alive(), before - inside);
        // Killing the same spot again finds nothing.
        assert_eq!(sim.kill_in_circle(c, 5.0), 0);
        sim.step(dt);
        assert!(sim.horde.mode.iter().all(|&m| m != Mode::Dead));
    }

    #[test]
    fn same_seed_gives_the_same_horde() {
        let map = map();
        let run = || {
            let mut sim = HordeSim::new(&map, HordeConfig::default());
            for _ in 0..200 {
                sim.step(1.0 / 30.0);
            }
            sim.horde
        };
        let a = run();
        assert!(!a.is_empty());
        assert_eq!(a, run());
    }

    #[test]
    fn never_exceeds_max_alive() {
        let map = map();
        let mut sim = HordeSim::new(
            &map,
            HordeConfig {
                max_alive: 500,
                waves: WaveConfig {
                    start_rate: 2_000.0,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        for _ in 0..60 {
            sim.step(1.0 / 30.0);
            assert!(sim.alive() <= 500);
        }
        assert_eq!(sim.alive(), 500);
    }

    /// `cargo test --release -- --ignored --nocapture million` prints step
    /// times for a full horde.
    #[test]
    #[ignore]
    fn million() {
        let map = generate(&MapConfig::default());
        let mut sim = HordeSim::new(&map, quiet());
        for i in 0..1_000_000 {
            let mut f = sim.new_follower(i, 1.0);
            f.s = (i % 997) as f32 * 0.04;
            sim.horde.push(f);
        }
        let mut times = Vec::new();
        for _ in 0..60 {
            sim.step(1.0 / 30.0);
            times.push(sim.stats.step_ms);
        }
        times.sort_by(f32::total_cmp);
        println!(
            "{} alive, median step {:.2} ms, worst {:.2} ms",
            sim.alive(),
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}

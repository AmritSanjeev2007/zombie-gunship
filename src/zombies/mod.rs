//! The zombie horde: up to a million zombies walking from the spawns to the
//! objectives.
//!
//! Like the map, this is plain CPU code with no GL or ECS access and a seeded
//! RNG, so the same map, config and inputs always give the same horde. The
//! [`HordeSim`] lives in [`Resources::horde`](crate::engine::Resources::horde);
//! `systems/horde.rs` steps it and `systems/horde_renderer.rs` draws it. See
//! `plan.md` for the design.

pub mod bosses;
pub mod crowd;
pub mod field;
pub mod follow;
pub mod grid;
pub mod sim;
pub mod spawn;

use glam::Vec2;

pub use follow::{Follower, Mode};
pub use sim::HordeSim;
pub use spawn::WaveConfig;

/// Everything that decides how the horde behaves. Speeds and distances are
/// in world units.
#[derive(Clone, Debug, PartialEq)]
pub struct HordeConfig {
    /// Seeds the horde's RNG (independent of the map seed).
    pub seed: u64,
    /// Hard cap on living zombies. Emitters pause while it is reached.
    pub max_alive: usize,
    /// Simulation steps per second (fixed timestep).
    pub step_hz: f32,
    /// Mean walking speed.
    pub base_speed: f32,
    /// Standard deviation of each zombie's speed, as a share of `base_speed`.
    pub speed_spread: f32,
    /// Slowest and fastest zombie, as multiples of `base_speed`.
    pub speed_range: (f32, f32),
    /// Standard deviation of the sideways offset, as a share of the valley
    /// floor's half width. Offsets are clamped to the floor.
    pub lateral_spread: f32,
    /// Distance left on the route at which a zombie stops following it and
    /// follows the objective flow field instead.
    pub objective_threshold: f32,
    /// Each zombie's threshold varies by up to this share either way, so the
    /// horde doesn't switch modes along one line across the valley.
    pub threshold_jitter: f32,
    /// A zombie is consumed within this share of the objective crater's
    /// radius.
    pub capture_fraction: f32,
    /// Zombies consumed to capture an objective.
    pub capture_needed: u32,
    /// Extra cost per unit of climb in the objective flow field.
    pub slope_cost: f32,
    /// Walking cost off the carved roads, relative to on them (set when the
    /// horde is rebuilt).
    pub offroad_cost: f32,
    /// Zombies per square unit before crowding starts to push.
    pub crowd_comfortable: f32,
    /// How hard crowds push, relative to walking.
    pub crowd_strength: f32,
    /// Side of a spatial grid cell (set when the horde is rebuilt). Crowd
    /// density is measured on the same cells.
    pub grid_cell: f32,
    /// Reorder the horde into grid-cell order every this many steps.
    pub reorder_interval: u32,
    pub waves: WaveConfig,
}

impl Default for HordeConfig {
    fn default() -> Self {
        Self {
            seed: 1,
            max_alive: 1_000_000,
            step_hz: 30.0,
            base_speed: 2.5,
            speed_spread: 0.15,
            speed_range: (0.6, 1.5),
            lateral_spread: 0.4,
            objective_threshold: 25.0,
            threshold_jitter: 0.5,
            capture_fraction: 0.6,
            capture_needed: 10_000,
            slope_cost: 4.0,
            offroad_cost: 3.0,
            crowd_comfortable: 2.0,
            crowd_strength: 0.5,
            grid_cell: 2.0,
            reorder_interval: 30,
            waves: WaveConfig::default(),
        }
    }
}

/// Every living zombie, one entry per array (structure of arrays). Index `i`
/// in every array is the same zombie.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Horde {
    /// XZ position. Height comes from the terrain when drawing.
    pub pos: Vec<Vec2>,
    /// Index into the simulation's tracks (one per route).
    pub track: Vec<u32>,
    /// Polyline segment the zombie was last on, so lookups walk forward.
    pub seg: Vec<u32>,
    /// Distance travelled along the track.
    pub s: Vec<f32>,
    /// Sideways offset in `[-1, 1]`, as a share of the valley floor's half
    /// width.
    pub lateral: Vec<f32>,
    pub speed: Vec<f32>,
    pub mode: Vec<Mode>,
}

impl Horde {
    pub fn len(&self) -> usize {
        self.pos.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }

    pub fn push(&mut self, f: Follower) {
        self.pos.push(f.pos);
        self.track.push(f.track);
        self.seg.push(f.seg);
        self.s.push(f.s);
        self.lateral.push(f.lateral);
        self.speed.push(f.speed);
        self.mode.push(f.mode);
    }

    #[allow(dead_code)]
    pub fn get(&self, i: usize) -> Follower {
        Follower {
            pos: self.pos[i],
            track: self.track[i],
            seg: self.seg[i],
            s: self.s[i],
            lateral: self.lateral[i],
            speed: self.speed[i],
            mode: self.mode[i],
        }
    }

    pub fn clear(&mut self) {
        self.pos.clear();
        self.track.clear();
        self.seg.clear();
        self.s.clear();
        self.lateral.clear();
        self.speed.clear();
        self.mode.clear();
    }

    /// Removes every [`Mode::Dead`] zombie in one pass, keeping the order of
    /// the rest (so the grid ordering stays cache-friendly).
    pub fn remove_dead(&mut self) {
        let mut w = 0;
        for r in 0..self.len() {
            if self.mode[r] == Mode::Dead {
                continue;
            }
            if w != r {
                self.pos[w] = self.pos[r];
                self.track[w] = self.track[r];
                self.seg[w] = self.seg[r];
                self.s[w] = self.s[r];
                self.lateral[w] = self.lateral[r];
                self.speed[w] = self.speed[r];
                self.mode[w] = self.mode[r];
            }
            w += 1;
        }
        self.pos.truncate(w);
        self.track.truncate(w);
        self.seg.truncate(w);
        self.s.truncate(w);
        self.lateral.truncate(w);
        self.speed.truncate(w);
        self.mode.truncate(w);
    }

    /// Reorders every array so entry `k` becomes the old entry `order[k]`.
    pub fn permute(&mut self, order: &[u32]) {
        debug_assert_eq!(order.len(), self.len());
        fn gather<T: Copy + Send + Sync>(v: &mut Vec<T>, order: &[u32]) {
            use rayon::prelude::*;
            let mut out = Vec::with_capacity(v.len());
            order
                .par_iter()
                .with_min_len(4096)
                .map(|&i| v[i as usize])
                .collect_into_vec(&mut out);
            *v = out;
        }
        gather(&mut self.pos, order);
        gather(&mut self.track, order);
        gather(&mut self.seg, order);
        gather(&mut self.s, order);
        gather(&mut self.lateral, order);
        gather(&mut self.speed, order);
        gather(&mut self.mode, order);
    }
}

/// A normally distributed sample (Box–Muller), so no extra crate is needed.
pub fn normal(rng: &mut impl rand::Rng, mean: f32, sd: f32) -> f32 {
    let u1: f32 = rng.random_range(f32::EPSILON..1.0);
    let u2: f32 = rng.random();
    mean + sd * (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    fn follower(x: f32, mode: Mode) -> Follower {
        Follower {
            pos: Vec2::new(x, 0.0),
            track: 0,
            seg: 0,
            s: x,
            lateral: 0.0,
            speed: 1.0,
            mode,
        }
    }

    #[test]
    fn remove_dead_keeps_order() {
        let mut h = Horde::default();
        for (i, m) in [
            Mode::Spawn,
            Mode::Dead,
            Mode::Objective,
            Mode::Dead,
            Mode::Spawn,
        ]
        .into_iter()
        .enumerate()
        {
            h.push(follower(i as f32, m));
        }
        h.remove_dead();
        assert_eq!(h.s, vec![0.0, 2.0, 4.0]);
        assert_eq!(h.len(), 3);
        assert_eq!(h.mode.len(), 3);
    }

    #[test]
    fn permute_moves_every_field() {
        let mut h = Horde::default();
        for i in 0..4 {
            h.push(follower(i as f32, Mode::Spawn));
        }
        h.permute(&[3, 1, 0, 2]);
        assert_eq!(h.s, vec![3.0, 1.0, 0.0, 2.0]);
        assert_eq!(h.pos[0].x, 3.0);
    }

    #[test]
    fn normal_samples_have_the_right_mean_and_spread() {
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(7);
        let n = 50_000;
        let xs: Vec<f32> = (0..n).map(|_| normal(&mut rng, 2.0, 0.5)).collect();
        let mean = xs.iter().sum::<f32>() / n as f32;
        let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n as f32;
        assert!((mean - 2.0).abs() < 0.02, "{mean}");
        assert!((var.sqrt() - 0.5).abs() < 0.02, "{}", var.sqrt());
    }
}

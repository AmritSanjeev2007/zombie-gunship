//! Boss kinds and the boss wave schedule. Pure functions of the difficulty
//! (0 to 10), the wave number and a seeded RNG, so schedules are testable
//! and repeatable. `systems/wave_manager.rs` plays them out.

use rand::Rng;

/// Highest difficulty. Difficulty runs from 0 (gentle) to this (brutal).
pub const MAX_DIFFICULTY: f32 = 10.0;

/// The three boss types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BossKind {
    /// Slow and durable: soaks damage, adds a lot of capture progress.
    Brute,
    /// Fast and light: dies quickly, arrives early.
    Runner,
    /// Ranged: stops short of the objective and bombards it.
    Artillery,
}

/// Everything that differs between boss kinds, at difficulty 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BossStats {
    pub health: f32,
    /// Multiple of a horde zombie's speed.
    pub speed_scale: f32,
    /// Capture progress added on reaching an objective.
    pub capture_weight: u32,
    /// Ranged bosses stop this far from an uncaptured objective (0 for melee).
    pub range: f32,
    /// Capture progress per second while bombarding.
    pub bombard_rate: f32,
    /// Wave budget points this boss costs.
    pub cost: f32,
    /// Mesh file, relative to the working directory.
    pub mesh: &'static str,
}

impl BossKind {
    pub const ALL: [BossKind; 3] = [BossKind::Brute, BossKind::Runner, BossKind::Artillery];

    pub fn label(self) -> &'static str {
        match self {
            BossKind::Brute => "Brute",
            BossKind::Runner => "Runner",
            BossKind::Artillery => "Artillery",
        }
    }

    pub fn base_stats(self) -> BossStats {
        match self {
            BossKind::Brute => BossStats {
                health: 1_200.0,
                speed_scale: 0.45,
                capture_weight: 400,
                range: 0.0,
                bombard_rate: 0.0,
                cost: 3.0,
                mesh: "./src/zombies/assets/brute.obj",
            },
            BossKind::Runner => BossStats {
                health: 150.0,
                speed_scale: 2.0,
                capture_weight: 60,
                range: 0.0,
                bombard_rate: 0.0,
                cost: 1.0,
                mesh: "./src/zombies/assets/runner.obj",
            },
            BossKind::Artillery => BossStats {
                health: 500.0,
                speed_scale: 0.6,
                capture_weight: 150,
                range: 18.0,
                bombard_rate: 15.0,
                cost: 4.0,
                mesh: "./src/zombies/assets/artillery.obj",
            },
        }
    }

    /// Stats at a difficulty: health grows 15% per point, speed 3%, and
    /// artillery bombards 10% harder per point.
    pub fn stats(self, difficulty: f32) -> BossStats {
        let d = difficulty.clamp(0.0, MAX_DIFFICULTY);
        let base = self.base_stats();
        BossStats {
            health: base.health * (1.0 + 0.15 * d),
            speed_scale: base.speed_scale * (1.0 + 0.03 * d),
            bombard_rate: base.bombard_rate * (1.0 + 0.1 * d),
            ..base
        }
    }

    /// First wave (counting from 0) this kind can appear in.
    pub fn first_wave(self, difficulty: f32) -> u32 {
        let d = difficulty.clamp(0.0, MAX_DIFFICULTY);
        match self {
            BossKind::Runner => 0,
            BossKind::Brute => {
                if d >= 5.0 {
                    0
                } else {
                    1
                }
            }
            BossKind::Artillery => {
                if d >= 7.0 {
                    1
                } else if d >= 2.0 {
                    2
                } else {
                    4
                }
            }
        }
    }
}

/// One boss due to spawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduledBoss {
    /// Seconds after the start of its wave.
    pub at: f32,
    pub kind: BossKind,
    /// Index of the spawn point (wrapped to the spawns that exist).
    pub spawn: usize,
}

/// Seconds of battle before boss wave `wave` (from 0) starts. The first wave
/// comes after 60 s at difficulty 0 and 30 s at 10; then a wave every 90 s at
/// difficulty 0, down to every 40 s at 10.
#[allow(dead_code)] // used by tests and handy for UI
pub fn wave_start(difficulty: f32, wave: u32) -> f32 {
    first_wave_delay(difficulty) + wave_interval(difficulty) * wave as f32
}

/// Seconds before the first boss wave: 60 at difficulty 0, 30 at 10.
pub fn first_wave_delay(difficulty: f32) -> f32 {
    60.0 - 30.0 * difficulty.clamp(0.0, MAX_DIFFICULTY) / MAX_DIFFICULTY
}

/// Seconds between boss waves: 90 at difficulty 0, 40 at 10.
pub fn wave_interval(difficulty: f32) -> f32 {
    90.0 - 50.0 * difficulty.clamp(0.0, MAX_DIFFICULTY) / MAX_DIFFICULTY
}

/// Budget points for a wave: grows with difficulty and by 20% each wave.
pub fn wave_budget(difficulty: f32, wave: u32) -> f32 {
    let d = difficulty.clamp(0.0, MAX_DIFFICULTY);
    (2.0 + 2.0 * d) * (1.0 + 0.2 * wave as f32)
}

/// Most bosses alive at once before the manager holds back spawns.
pub fn max_alive(difficulty: f32) -> usize {
    (5.0 + 3.0 * difficulty.clamp(0.0, MAX_DIFFICULTY)).round() as usize
}

/// Plans boss wave `wave`: spends the budget on the kinds unlocked so far
/// (weights 5 runners : 3 brutes : 2 artillery), then spaces them out.
/// Runners arrive in quick packs, brutes a few seconds apart, and artillery
/// comes last, behind the brutes that screen it. Each group shares a spawn.
pub fn plan_wave(
    difficulty: f32,
    wave: u32,
    spawn_count: usize,
    rng: &mut impl Rng,
) -> Vec<ScheduledBoss> {
    let spawn_count = spawn_count.max(1);
    let weights = [
        (BossKind::Runner, 5.0),
        (BossKind::Brute, 3.0),
        (BossKind::Artillery, 2.0),
    ];
    let mut budget = wave_budget(difficulty, wave);
    let mut counts = [0usize; 3];
    loop {
        let open: Vec<(usize, f32)> = weights
            .iter()
            .enumerate()
            .filter(|(_, (k, _))| k.first_wave(difficulty) <= wave && k.base_stats().cost <= budget)
            .map(|(i, &(_, w))| (i, w))
            .collect();
        if open.is_empty() {
            break;
        }
        let total: f32 = open.iter().map(|(_, w)| w).sum();
        let mut pick = rng.random::<f32>() * total;
        let mut chosen = open[0].0;
        for (i, w) in open {
            chosen = i;
            if pick < w {
                break;
            }
            pick -= w;
        }
        counts[chosen] += 1;
        budget -= weights[chosen].0.base_stats().cost;
    }

    let mut out = Vec::new();
    let mut spawn = || rng.random_range(0..spawn_count);
    // Runners: packs of up to 4, half a second apart, packs 6 s apart.
    let runners = counts[0];
    for pack in 0..runners.div_ceil(4) {
        let s = spawn();
        for k in 0..(runners - pack * 4).min(4) {
            out.push(ScheduledBoss {
                at: pack as f32 * 6.0 + k as f32 * 0.5,
                kind: BossKind::Runner,
                spawn: s,
            });
        }
    }
    // Brutes: from 4 s, 5 s apart, alternating between two spawns.
    let brute_spawns = [spawn(), spawn()];
    for k in 0..counts[1] {
        out.push(ScheduledBoss {
            at: 4.0 + 5.0 * k as f32,
            kind: BossKind::Brute,
            spawn: brute_spawns[k % 2],
        });
    }
    // Artillery: behind the first brute on its spawn, 8 s apart.
    let after = if counts[1] > 0 { 10.0 } else { 6.0 };
    for k in 0..counts[2] {
        out.push(ScheduledBoss {
            at: after + 8.0 * k as f32,
            kind: BossKind::Artillery,
            spawn: brute_spawns[k % 2],
        });
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;

    fn count(plan: &[ScheduledBoss], kind: BossKind) -> usize {
        plan.iter().filter(|b| b.kind == kind).count()
    }

    #[test]
    fn harder_means_more_bosses_sooner() {
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        let easy: usize = (0..6).map(|w| plan_wave(0.0, w, 8, &mut rng).len()).sum();
        let hard: usize = (0..6).map(|w| plan_wave(10.0, w, 8, &mut rng).len()).sum();
        assert!(hard > 3 * easy, "{easy} vs {hard}");
        assert!(wave_start(10.0, 3) < wave_start(0.0, 3));
        assert!(wave_start(5.0, 1) > wave_start(5.0, 0));
    }

    #[test]
    fn plans_stay_within_budget_and_unlocks() {
        let mut rng = ChaCha8Rng::seed_from_u64(2);
        for d in [0.0, 2.5, 5.0, 7.5, 10.0] {
            for w in 0..8 {
                let plan = plan_wave(d, w, 8, &mut rng);
                let spent: f32 = plan.iter().map(|b| b.kind.base_stats().cost).sum();
                assert!(spent <= wave_budget(d, w) + 1e-4);
                for b in &plan {
                    assert!(b.kind.first_wave(d) <= w, "{:?} too early at {d}", b.kind);
                    assert!(b.spawn < 8);
                    assert!(b.at >= 0.0);
                }
                assert!(plan.windows(2).all(|p| p[0].at <= p[1].at));
            }
        }
    }

    #[test]
    fn early_easy_waves_are_runners_only() {
        let mut rng = ChaCha8Rng::seed_from_u64(3);
        let plan = plan_wave(0.0, 0, 8, &mut rng);
        assert!(!plan.is_empty());
        assert_eq!(count(&plan, BossKind::Runner), plan.len());
    }

    #[test]
    fn hard_waves_bring_every_kind() {
        let mut rng = ChaCha8Rng::seed_from_u64(4);
        let plan = plan_wave(10.0, 3, 8, &mut rng);
        for kind in BossKind::ALL {
            assert!(count(&plan, kind) > 0, "no {kind:?}");
        }
    }

    #[test]
    fn stats_scale_with_difficulty() {
        let easy = BossKind::Brute.stats(0.0);
        let hard = BossKind::Brute.stats(10.0);
        assert!(hard.health > 2.0 * easy.health);
        assert!(hard.speed_scale > easy.speed_scale);
        assert_eq!(BossKind::Runner.stats(99.0), BossKind::Runner.stats(10.0));
    }
}

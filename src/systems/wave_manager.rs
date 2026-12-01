use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use winit::keyboard::KeyCode;

use super::boss::spawn_boss;
use crate::components::{Boss, Health, Name};
use crate::engine::{System, UiContext, UpdateContext};
use crate::zombies::bosses::{self, BossKind, MAX_DIFFICULTY, ScheduledBoss};

/// Sends boss waves. How many bosses, which kinds, how far apart and how
/// tough all follow from `difficulty` (0 to 10); see `zombies/bosses.rs`.
/// Time is the horde's simulated time, so pausing the horde pauses waves.
/// Its "Boss waves" window toggles with F3.
pub struct WaveManagerSystem {
    pub difficulty: f32,
    pub enabled: bool,
    pub seed: u64,
    /// Next wave to plan (from 0).
    wave: u32,
    /// Horde time at which that wave starts.
    next_wave_at: f32,
    /// Planned bosses not yet spawned, with absolute horde times, soonest
    /// first.
    pending: Vec<(f32, ScheduledBoss)>,
    spawned: usize,
    rng: ChaCha8Rng,
    /// Horde time last frame, to notice restarts and new maps.
    last_elapsed: f32,
    revision: u64,
    open: bool,
    f3_was_down: bool,
}

impl Default for WaveManagerSystem {
    fn default() -> Self {
        let mut wm = Self {
            difficulty: 3.0,
            enabled: true,
            seed: 1,
            wave: 0,
            next_wave_at: 0.0,
            pending: Vec::new(),
            spawned: 0,
            rng: ChaCha8Rng::seed_from_u64(1),
            last_elapsed: 0.0,
            revision: u64::MAX,
            open: true,
            f3_was_down: false,
        };
        wm.reset();
        wm
    }
}

impl WaveManagerSystem {
    fn reset(&mut self) {
        self.wave = 0;
        self.next_wave_at = bosses::first_wave_delay(self.difficulty);
        self.pending.clear();
        self.spawned = 0;
        self.rng = ChaCha8Rng::seed_from_u64(self.seed);
        self.last_elapsed = 0.0;
    }

    /// Plans the next wave to start at `now`.
    fn start_wave(&mut self, now: f32, spawn_count: usize) {
        let plan = bosses::plan_wave(self.difficulty, self.wave, spawn_count, &mut self.rng);
        self.pending
            .extend(plan.into_iter().map(|b| (now + b.at, b)));
        self.pending.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.wave += 1;
        self.next_wave_at = now + bosses::wave_interval(self.difficulty);
    }
}

impl System for WaveManagerSystem {
    fn name(&self) -> &'static str {
        "Boss waves"
    }

    fn update(&mut self, ctx: &mut UpdateContext) {
        let (Some(sim), Some(map)) = (ctx.resources.horde.as_mut(), ctx.resources.map.as_ref())
        else {
            return;
        };
        let now = sim.elapsed;
        if ctx.resources.map_revision != self.revision || now < self.last_elapsed {
            self.revision = ctx.resources.map_revision;
            self.reset();
        }
        self.last_elapsed = now;
        if !self.enabled || sim.spawn_count() == 0 {
            return;
        }
        if now >= self.next_wave_at {
            self.start_wave(now, sim.spawn_count());
        }
        let alive = ctx.world.query::<&Boss>().iter().count();
        let room = bosses::max_alive(self.difficulty).saturating_sub(alive);
        // Bosses past their time wait while too many are alive.
        let due = self
            .pending
            .iter()
            .take_while(|(t, _)| *t <= now)
            .count()
            .min(room);
        for (_, b) in self.pending.drain(..due) {
            self.spawned += 1;
            spawn_boss(
                ctx.world,
                sim,
                map,
                b.kind,
                b.spawn,
                self.difficulty,
                self.spawned,
            );
        }
    }

    fn ui(&mut self, ctx: &mut UiContext) {
        let f3 = ctx.resources.input.key_down(KeyCode::F3);
        if f3 && !self.f3_was_down {
            self.open = !self.open;
        }
        self.f3_was_down = f3;

        let mut open = self.open;
        let (world, resources) = (&mut *ctx.world, &mut *ctx.resources);
        egui::Window::new("Boss waves")
            .open(&mut open)
            .default_pos([300.0, 12.0])
            .default_width(260.0)
            .resizable(false)
            .show(ctx.egui, |ui| {
                let Some(sim) = resources.horde.as_mut() else {
                    ui.label("Waiting for the horde…");
                    return;
                };
                ui.add(
                    egui::Slider::new(&mut self.difficulty, 0.0..=MAX_DIFFICULTY)
                        .step_by(0.1)
                        .text("difficulty"),
                );
                ui.checkbox(&mut self.enabled, "Send waves");
                let d = self.difficulty;
                ui.small(format!(
                    "Every {:.0} s, budget {:.0} points next wave, at most {} bosses alive",
                    bosses::wave_interval(d),
                    bosses::wave_budget(d, self.wave),
                    bosses::max_alive(d)
                ));
                ui.label(format!(
                    "Wave {} in {:.0} s, {} bosses queued",
                    self.wave + 1,
                    (self.next_wave_at - sim.elapsed).max(0.0),
                    self.pending.len()
                ));
                ui.horizontal(|ui| {
                    if ui.button("Send next wave now").clicked() {
                        self.next_wave_at = sim.elapsed;
                    }
                    if ui.button("Clear queue").clicked() {
                        self.pending.clear();
                    }
                });
                ui.horizontal(|ui| {
                    for kind in BossKind::ALL {
                        if ui.button(kind.label()).clicked() && sim.spawn_count() > 0 {
                            if let Some(map) = resources.map.as_ref() {
                                self.spawned += 1;
                                let spawn = self.spawned % sim.spawn_count();
                                spawn_boss(world, sim, map, kind, spawn, d, self.spawned);
                            }
                        }
                    }
                });
                ui.separator();
                let mut alive = [0usize; 3];
                for boss in world.query_mut::<&Boss>() {
                    let i = BossKind::ALL
                        .iter()
                        .position(|k| *k == boss.kind)
                        .unwrap_or(0);
                    alive[i] += 1;
                }
                ui.small(format!(
                    "Alive: {} brutes, {} runners, {} artillery",
                    alive[0], alive[1], alive[2]
                ));
                for (name, health) in world.query_mut::<(&Name, &Health)>() {
                    ui.add(
                        egui::ProgressBar::new(health.current / health.max.max(1.0)).text(format!(
                            "{} {:.0}",
                            name.0,
                            health.current.max(0.0)
                        )),
                    );
                }
                ui.small("F3 to hide.");
            });
        self.open = open;
    }
}

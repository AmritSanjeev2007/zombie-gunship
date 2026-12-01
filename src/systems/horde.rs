use winit::keyboard::KeyCode;

use crate::components::{Boss, Health, Name, Transform};
use crate::engine::{System, UiContext, UpdateContext};
use crate::zombies::{HordeConfig, HordeSim};

/// Owns the horde settings. Builds a [`HordeSim`] for every new map, steps
/// it on a fixed timestep, and shows the "Horde" window (toggle with F2).
pub struct HordeSystem {
    pub config: HordeConfig,
    revision: u64,
    accumulator: f32,
    paused: bool,
    step_once: bool,
    restart: bool,
    open: bool,
    f2_was_down: bool,
    strike_radius: f32,
}

impl Default for HordeSystem {
    fn default() -> Self {
        Self {
            config: HordeConfig::default(),
            revision: 0,
            accumulator: 0.0,
            paused: false,
            step_once: false,
            restart: false,
            open: true,
            f2_was_down: false,
            strike_radius: 6.0,
        }
    }
}

/// Most fixed steps per frame, so a slow frame can't snowball.
const MAX_STEPS_PER_FRAME: u32 = 4;

impl HordeSystem {
    fn despawn_bosses(world: &mut hecs::World) {
        let bosses: Vec<hecs::Entity> = world
            .query::<(hecs::Entity, &Boss)>()
            .iter()
            .map(|(e, _)| e)
            .collect();
        for e in bosses {
            let _ = world.despawn(e);
        }
    }
}

impl System for HordeSystem {
    fn name(&self) -> &'static str {
        "Horde"
    }

    fn update(&mut self, ctx: &mut UpdateContext) {
        let Some(map) = ctx.resources.map.as_ref() else {
            return;
        };
        if self.restart
            || self.revision != ctx.resources.map_revision
            || ctx.resources.horde.is_none()
        {
            self.restart = false;
            self.revision = ctx.resources.map_revision;
            self.accumulator = 0.0;
            ctx.resources.horde = Some(HordeSim::new(map, self.config.clone()));
            Self::despawn_bosses(ctx.world);
        }
        let sim = ctx.resources.horde.as_mut().unwrap();
        // Live-tunable settings; the seed and grid cell apply on restart.
        sim.config = self.config.clone();

        let dt = 1.0 / self.config.step_hz.max(1.0);
        if self.paused {
            self.accumulator = 0.0;
            if std::mem::take(&mut self.step_once) {
                sim.step(dt);
            }
            return;
        }
        self.accumulator += ctx.resources.time.delta;
        let mut steps = 0;
        while self.accumulator >= dt && steps < MAX_STEPS_PER_FRAME {
            sim.step(dt);
            self.accumulator -= dt;
            steps += 1;
        }
        if steps == MAX_STEPS_PER_FRAME {
            self.accumulator = 0.0;
        }
    }

    fn ui(&mut self, ctx: &mut UiContext) {
        let f2 = ctx.resources.input.key_down(KeyCode::F2);
        if f2 && !self.f2_was_down {
            self.open = !self.open;
        }
        self.f2_was_down = f2;

        let mut open = self.open;
        let cfg = &mut self.config;
        let (world, resources) = (&mut *ctx.world, &mut *ctx.resources);
        egui::Window::new("Horde")
            .open(&mut open)
            .default_pos([12.0, 360.0])
            .default_width(280.0)
            .resizable(false)
            .show(ctx.egui, |ui| {
                let Some(sim) = resources.horde.as_mut() else {
                    ui.label("Waiting for a map…");
                    return;
                };
                ui.label(format!(
                    "{} alive   (step {:.2} ms, {:.0} s)",
                    sim.alive(),
                    sim.stats.step_ms,
                    sim.elapsed
                ));
                ui.small(format!(
                    "emitted {}, consumed {}, killed {}",
                    sim.stats.emitted, sim.stats.consumed, sim.stats.killed
                ));
                ui.small(format!(
                    "{} per spawn per second from {} spawns",
                    cfg.waves.rate_at(sim.elapsed).round(),
                    sim.spawn_count()
                ));

                ui.horizontal(|ui| {
                    ui.toggle_value(&mut self.paused, "Pause");
                    if ui
                        .add_enabled(self.paused, egui::Button::new("Step"))
                        .clicked()
                    {
                        self.step_once = true;
                    }
                    if ui.button("Kill all").clicked() {
                        sim.kill_all();
                    }
                    if ui.button("Restart").clicked() {
                        self.restart = true;
                    }
                });

                egui::CollapsingHeader::new("Objectives")
                    .default_open(true)
                    .show(ui, |ui| {
                        let needed = cfg.capture_needed.max(1);
                        for (i, o) in sim.objectives.iter().enumerate() {
                            let text = if o.captured {
                                format!("Objective {} captured", i + 1)
                            } else {
                                format!("Objective {}: {} / {}", i + 1, o.progress, needed)
                            };
                            ui.add(
                                egui::ProgressBar::new(o.progress as f32 / needed as f32)
                                    .text(text),
                            );
                        }
                    });

                egui::CollapsingHeader::new("Waves").show(ui, |ui| {
                    let w = &mut cfg.waves;
                    ui.add(
                        egui::Slider::new(&mut w.start_rate, 0.0..=2_000.0)
                            .logarithmic(true)
                            .text("start rate /s"),
                    );
                    ui.add(
                        egui::Slider::new(&mut w.growth_per_minute, 0.0..=5_000.0)
                            .logarithmic(true)
                            .text("growth /min"),
                    );
                    ui.add(
                        egui::Slider::new(&mut w.max_rate, 1.0..=20_000.0)
                            .logarithmic(true)
                            .text("max rate /s"),
                    );
                    ui.add(egui::Slider::new(&mut w.jitter, 0.0..=1.0).text("jitter"));
                    ui.add(
                        egui::Slider::new(&mut cfg.max_alive, 1_000..=1_000_000)
                            .logarithmic(true)
                            .text("max alive"),
                    );
                });

                egui::CollapsingHeader::new("Movement").show(ui, |ui| {
                    ui.add(egui::Slider::new(&mut cfg.base_speed, 0.5..=15.0).text("speed"));
                    ui.add(
                        egui::Slider::new(&mut cfg.speed_spread, 0.0..=0.5).text("speed spread"),
                    );
                    ui.add(
                        egui::Slider::new(&mut cfg.lateral_spread, 0.0..=1.0)
                            .text("sideways spread"),
                    );
                    ui.add(
                        egui::Slider::new(&mut cfg.objective_threshold, 0.0..=80.0)
                            .text("objective mode at"),
                    );
                    ui.add(
                        egui::Slider::new(&mut cfg.crowd_strength, 0.0..=3.0).text("crowd push"),
                    );
                    ui.add(
                        egui::Slider::new(&mut cfg.crowd_comfortable, 0.25..=10.0)
                            .logarithmic(true)
                            .text("comfortable /unit²"),
                    );
                    ui.add(
                        egui::Slider::new(&mut cfg.capture_needed, 1..=100_000)
                            .logarithmic(true)
                            .text("capture needs"),
                    );
                });

                egui::CollapsingHeader::new("Test weapons").show(ui, |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.strike_radius, 0.5..=30.0)
                            .text("strike radius"),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for i in 0..sim.objectives.len() {
                            if ui.button(format!("Strike {}", i + 1)).clicked() {
                                let c = sim.objectives[i].pos;
                                sim.kill_in_circle(c, self.strike_radius);
                                for (t, h) in world.query_mut::<(&Transform, &mut Health)>() {
                                    let p = glam::Vec2::new(t.translation.x, t.translation.z);
                                    if p.distance(c) <= self.strike_radius {
                                        h.current -= 100.0;
                                    }
                                }
                            }
                        }
                    });
                    for (name, h) in world.query_mut::<(&Name, &Health)>() {
                        ui.small(format!("{}: {:.0} / {:.0}", name.0, h.current, h.max));
                    }
                });
                ui.small("F2 to hide.");
            });
        self.open = open;
    }
}

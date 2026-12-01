use glam::{Quat, Vec2, Vec3};

use crate::components::{
    Boss, Health, MeshRenderer, Name, PathFollower, Primitive, Ranged, Transform,
};
use crate::engine::{System, UpdateContext};
use crate::map::Map;
use crate::zombies::bosses::BossKind;
use crate::zombies::{HordeSim, Mode, follow};

/// Spawns a boss of `kind` at the start of spawn `spawn`'s route, with stats
/// for `difficulty`. Returns the new entity.
pub fn spawn_boss(
    world: &mut hecs::World,
    sim: &mut HordeSim,
    map: &Map,
    kind: BossKind,
    spawn: usize,
    difficulty: f32,
    number: usize,
) -> hecs::Entity {
    let stats = kind.stats(difficulty);
    let follower = sim.new_follower(spawn, stats.speed_scale);
    let entity = world.spawn((
        Name::new(format!("{} {number}", kind.label())),
        Boss {
            kind,
            capture_weight: stats.capture_weight,
        },
        Health::new(stats.health),
        PathFollower(follower),
        Transform::from_translation(map.surface(follower.pos)),
        MeshRenderer::new(Primitive::Model(stats.mesh), Vec3::ONE),
    ));
    if stats.range > 0.0 {
        let _ = world.insert_one(entity, Ranged::new(stats.range, stats.bombard_rate));
    }
    entity
}

/// Moves boss entities along the same routes and flow field as the horde,
/// turns them to face where they walk, removes dead ones, and adds a boss's
/// capture weight to the objective it reaches. Ranged bosses stop within
/// range of an uncaptured objective and bombard it instead.
#[derive(Default)]
pub struct BossSystem;

impl System for BossSystem {
    fn name(&self) -> &'static str {
        "Bosses"
    }

    fn update(&mut self, ctx: &mut UpdateContext) {
        let (Some(sim), Some(map)) = (ctx.resources.horde.as_mut(), ctx.resources.map.as_ref())
        else {
            return;
        };
        let dt = ctx.resources.time.delta;
        let mut gone = Vec::new();
        let mut captures = Vec::new();
        {
            let params = sim.follow_params();
            for (entity, boss, health, follower, transform, ranged) in ctx.world.query_mut::<(
                hecs::Entity,
                &Boss,
                &Health,
                &mut PathFollower,
                &mut Transform,
                Option<&mut Ranged>,
            )>() {
                if health.current <= 0.0 {
                    gone.push(entity);
                    continue;
                }
                let f = &mut follower.0;
                if let Some(r) = ranged {
                    // Only stop once heading for an objective, not on the way
                    // past one on a spawn route.
                    r.target = None;
                    if f.mode == Mode::Objective {
                        r.target = params
                            .targets
                            .iter()
                            .position(|t| t.is_some_and(|t| t.pos.distance(f.pos) <= r.range));
                    }
                    if let Some(objective) = r.target {
                        r.owed += r.rate * dt;
                        let whole = r.owed.floor();
                        r.owed -= whole;
                        if whole > 0.0 {
                            captures.push((objective, whole as u32));
                        }
                        let to = params.targets[objective].map_or(f.pos, |t| t.pos) - f.pos;
                        face(transform, to);
                        continue;
                    }
                }
                let before = f.pos;
                if let Some(objective) = follow::advance(&params, f, dt) {
                    captures.push((objective, boss.capture_weight));
                    gone.push(entity);
                    continue;
                }
                transform.translation = map.surface(f.pos);
                face(transform, f.pos - before);
            }
        }
        for (objective, amount) in captures {
            sim.add_capture(objective, amount);
        }
        for entity in gone {
            let _ = ctx.world.despawn(entity);
        }
    }
}

/// Turns a model (which faces +Z) toward an XZ direction, if it has one.
fn face(transform: &mut Transform, dir: Vec2) {
    if dir.length_squared() > 1e-8 {
        transform.rotation = Quat::from_rotation_y(dir.x.atan2(dir.y));
    }
}

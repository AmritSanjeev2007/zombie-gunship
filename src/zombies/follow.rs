//! Path following, shared by the horde and by bosses: walk a route in spawn
//! mode, then the objective flow field in objective mode.

use glam::Vec2;

use super::crowd::CrowdField;
use super::field::FlowField;
use crate::map::{Route, ValleyConfig, valley_half_width};

/// What a zombie is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// Following its spawn's route.
    #[default]
    Spawn,
    /// Following the flow field to the closest uncaptured objective.
    Objective,
    /// Killed or consumed; removed at the end of the step.
    Dead,
}

/// A route prepared for following.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Objective the route ends at.
    pub objective: usize,
    pub points: Vec<Vec2>,
    /// Distance from the start of the route at each point.
    pub along: Vec<f32>,
    pub length: f32,
}

impl Track {
    pub fn new(route: &Route, objective: usize) -> Self {
        let length = route.length();
        Self {
            objective,
            points: route.points.clone(),
            along: route.remaining.iter().map(|r| length - r).collect(),
            length,
        }
    }

    /// Point at distance `s` along the centre line, offset sideways by
    /// `lateral` (a share of the valley floor's half width). `seg` caches the
    /// segment, so a zombie moving forward only ever walks a step or two.
    pub fn position(&self, seg: &mut u32, s: f32, lateral: f32, valley: &ValleyConfig) -> Vec2 {
        if self.points.len() < 2 {
            return self.points.first().copied().unwrap_or(Vec2::ZERO);
        }
        let s = s.clamp(0.0, self.length);
        let last = self.points.len() - 2;
        let mut k = (*seg as usize).min(last);
        while k < last && self.along[k + 1] < s {
            k += 1;
        }
        while k > 0 && self.along[k] > s {
            k -= 1;
        }
        *seg = k as u32;
        let (a, b) = (self.points[k], self.points[k + 1]);
        let len = self.along[k + 1] - self.along[k];
        let t = if len > 0.0 {
            (s - self.along[k]) / len
        } else {
            0.0
        };
        let normal = (b - a).normalize_or_zero().perp();
        let half = valley_half_width(valley, self.length - s) * valley.floor_fraction;
        a.lerp(b, t) + normal * lateral * half
    }
}

/// One walker's state. The horde stores the same fields in separate arrays;
/// bosses keep one of these in their `PathFollower` component.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Follower {
    pub pos: Vec2,
    pub track: u32,
    pub seg: u32,
    pub s: f32,
    pub lateral: f32,
    pub speed: f32,
    pub mode: Mode,
}

/// An objective that can still consume zombies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub pos: Vec2,
    /// Squared consumption radius.
    pub radius_sq: f32,
}

/// Everything [`advance`] reads. Cheap to build; borrows the simulation.
pub struct FollowParams<'a> {
    pub tracks: &'a [Track],
    pub field: &'a FlowField,
    pub valley: &'a ValleyConfig,
    /// Uncaptured objectives, indexed like the map's objectives (`None` once
    /// captured).
    pub targets: &'a [Option<Target>],
    pub objective_threshold: f32,
    /// Share by which each zombie's threshold varies (see `HordeConfig`).
    pub threshold_jitter: f32,
    /// Pushes zombies in objective mode out of crowded spots.
    pub crowd: &'a CrowdField,
}

/// Distance left on the route at which `f` switches to objective mode. The
/// jitter comes from the zombie's (random) speed, so it needs no extra state.
fn switch_distance(p: &FollowParams, f: &Follower) -> f32 {
    let r = (f.speed * 7919.0).fract();
    p.objective_threshold * (1.0 + p.threshold_jitter * (2.0 * r - 1.0)).max(0.0)
}

/// Moves `f` for `dt` seconds. Returns the objective it was consumed by, in
/// which case `f.mode` is now [`Mode::Dead`].
pub fn advance(p: &FollowParams, f: &mut Follower, dt: f32) -> Option<usize> {
    let step = f.speed * dt;
    match f.mode {
        Mode::Dead => return None,
        Mode::Spawn => {
            let track = &p.tracks[f.track as usize];
            f.s += step;
            f.pos = track.position(&mut f.seg, f.s, f.lateral, p.valley);
            // A route whose objective has fallen is followed to its end, so the
            // horde leaves through the crater instead of over the valley wall.
            let captured = p.targets.get(track.objective).is_some_and(Option::is_none);
            let switch = if captured { 0.0 } else { switch_distance(p, f) };
            if track.length - f.s <= switch {
                f.mode = Mode::Objective;
            }
        }
        Mode::Objective => {
            let walk = p.field.direction(f.pos) + p.crowd.push(f.pos);
            f.pos += walk.clamp_length_max(1.0) * step;
        }
    }
    let hit = p
        .targets
        .iter()
        .position(|t| t.is_some_and(|t| t.pos.distance_squared(f.pos) <= t.radius_sq));
    if hit.is_some() {
        f.mode = Mode::Dead;
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight(len: f32) -> Route {
        let n = len as usize + 1;
        let points: Vec<Vec2> = (0..n).map(|i| Vec2::new(i as f32, 0.0)).collect();
        let remaining = (0..n).map(|i| len - i as f32).collect();
        Route {
            spawn: 0,
            points,
            remaining,
        }
    }

    #[test]
    fn position_walks_the_centre_line_and_offsets_sideways() {
        let track = Track::new(&straight(10.0), 0);
        let valley = ValleyConfig::default();
        let mut seg = 0;
        let p = track.position(&mut seg, 3.5, 0.0, &valley);
        assert!(p.distance(Vec2::new(3.5, 0.0)) < 1e-5);
        assert_eq!(seg, 3);
        let p = track.position(&mut seg, 3.5, 1.0, &valley);
        assert!(p.y > 0.5, "{p}");
        // Past the end clamps to the objective.
        let p = track.position(&mut seg, 99.0, 0.0, &valley);
        assert!(p.distance(Vec2::new(10.0, 0.0)) < 1e-5);
    }

    #[test]
    fn switches_mode_at_the_threshold() {
        let tracks = [Track::new(&straight(10.0), 0)];
        let field = FlowField::default();
        let valley = ValleyConfig::default();
        let p = FollowParams {
            tracks: &tracks,
            field: &field,
            valley: &valley,
            targets: &[],
            objective_threshold: 4.0,
            threshold_jitter: 0.0,
            crowd: &CrowdField::default(),
        };
        let mut f = Follower {
            speed: 1.0,
            ..Default::default()
        };
        for _ in 0..5 {
            advance(&p, &mut f, 1.0);
        }
        assert_eq!(f.mode, Mode::Spawn);
        advance(&p, &mut f, 1.0);
        assert_eq!(f.mode, Mode::Objective);
    }
}

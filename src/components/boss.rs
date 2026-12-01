use crate::zombies::Follower;
use crate::zombies::bosses::BossKind;

/// Marks a boss zombie: a large zombie simulated as its own entity, with
/// health, instead of as part of the horde.
#[derive(Clone, Copy, Debug)]
pub struct Boss {
    pub kind: BossKind,
    /// Capture progress this boss adds when it reaches an objective.
    pub capture_weight: u32,
}

/// Hit points. The entity is removed when `current` reaches zero.
#[derive(Clone, Copy, Debug)]
pub struct Health {
    pub current: f32,
    pub max: f32,
}

impl Health {
    pub fn new(max: f32) -> Self {
        Self { current: max, max }
    }
}

/// Walks a spawn route, then the objective flow field, using the same rules
/// as the horde (`zombies::follow`).
#[derive(Clone, Copy, Debug)]
pub struct PathFollower(pub Follower);

/// A boss that stops within `range` of an uncaptured objective and bombards
/// it, adding `rate` capture progress per second instead of walking in.
#[derive(Clone, Copy, Debug)]
pub struct Ranged {
    pub range: f32,
    pub rate: f32,
    /// Fractional progress carried between frames.
    pub owed: f32,
    /// Objective being bombarded, if any.
    pub target: Option<usize>,
}

impl Ranged {
    pub fn new(range: f32, rate: f32) -> Self {
        Self {
            range,
            rate,
            owed: 0.0,
            target: None,
        }
    }
}

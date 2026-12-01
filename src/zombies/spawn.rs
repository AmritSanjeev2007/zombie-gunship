//! Wave emitters: one per spawn point, releasing zombies at a rate instead of
//! all at once.

use rand::Rng;

/// How fast each spawn releases zombies over time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaveConfig {
    /// Zombies per second from each spawn when the battle starts.
    pub start_rate: f32,
    /// Added to the rate every minute.
    pub growth_per_minute: f32,
    /// The rate never exceeds this.
    pub max_rate: f32,
    /// Random variation of each step's release, as a share of the rate.
    pub jitter: f32,
}

impl Default for WaveConfig {
    fn default() -> Self {
        Self {
            start_rate: 20.0,
            growth_per_minute: 200.0,
            max_rate: 4_000.0,
            jitter: 0.3,
        }
    }
}

impl WaveConfig {
    /// Zombies per second from each spawn, `t` seconds into the battle.
    pub fn rate_at(&self, t: f32) -> f32 {
        (self.start_rate + self.growth_per_minute * t / 60.0).clamp(0.0, self.max_rate.max(0.0))
    }
}

/// Releases zombies from one spawn point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emitter {
    pub spawn: usize,
    /// Track (route) that zombies from this spawn follow.
    pub track: u32,
    /// Fractional zombies carried over between steps.
    owed: f32,
}

impl Emitter {
    pub fn new(spawn: usize, track: u32, rng: &mut impl Rng) -> Self {
        Self {
            spawn,
            track,
            // A random phase, so spawns don't release in lockstep.
            owed: rng.random(),
        }
    }

    /// How many zombies to release this step.
    pub fn release(&mut self, rate: f32, jitter: f32, dt: f32, rng: &mut impl Rng) -> usize {
        let wobble = 1.0 + jitter * rng.random_range(-1.0..=1.0);
        self.owed += rate * dt * wobble.max(0.0);
        let n = self.owed.floor();
        self.owed -= n;
        n as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn releases_the_configured_rate_on_average() {
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(1);
        let mut e = Emitter::new(0, 0, &mut rng);
        let total: usize = (0..300)
            .map(|_| e.release(50.0, 0.3, 1.0 / 30.0, &mut rng))
            .sum();
        // 10 s at 50 per second.
        assert!((total as i32 - 500).abs() < 25, "{total}");
    }

    #[test]
    fn rate_grows_and_caps() {
        let w = WaveConfig {
            start_rate: 10.0,
            growth_per_minute: 60.0,
            max_rate: 40.0,
            jitter: 0.0,
        };
        assert_eq!(w.rate_at(0.0), 10.0);
        assert_eq!(w.rate_at(30.0), 40.0);
        assert_eq!(w.rate_at(600.0), 40.0);
    }
}

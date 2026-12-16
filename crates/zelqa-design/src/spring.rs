// SPDX-License-Identifier: Apache-2.0
//! A critically-damped spring in integer arithmetic, stepped once per millisecond.
//!
//! Position is stored in Q16, where 65536 is a full bar (progress 1000). The
//! stiffness and damping come from the motion tokens; with the committed values
//! the motion is critically damped and settles in a few hundred milliseconds.

use crate::motion;

/// 1.0 in Q16.
const ONE: i64 = 1 << 16;

/// A 1 kHz spring that eases `progress` (0..=1000) toward a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spring {
    pos: i64,
    vel: i64,
    target: i64,
}

impl Spring {
    /// Starts at rest at `progress` thousandths (clamped to 0..=1000).
    pub const fn new(progress: u32) -> Self {
        let q = progress_to_q(progress);
        Spring {
            pos: q,
            vel: 0,
            target: q,
        }
    }

    /// Sets a new target without changing the current position or velocity.
    pub fn set_target(&mut self, progress: u32) {
        self.target = progress_to_q(progress);
    }

    /// Advances the simulation by one millisecond.
    pub fn step(&mut self) {
        let k = i64::from(motion::SPRING_STIFFNESS);
        let c = i64::from(motion::SPRING_DAMPING);
        let a = k * (self.target - self.pos) - c * self.vel;
        self.vel += a / 1000;
        self.pos += self.vel / 1000;
        // Truncating integer steps can stall a few Q16 units short of the
        // target; snap when another millisecond would not move the state.
        if self.vel.abs() < 1000 && (self.target - self.pos).abs() < 1000 {
            self.pos = self.target;
            self.vel = 0;
        }
    }

    /// Advances `n` milliseconds.
    pub fn step_by(&mut self, n: u32) {
        for _ in 0..n {
            if self.settled() {
                break;
            }
            self.step();
        }
    }

    /// Current progress in thousandths, rounded and clamped to 0..=1000.
    pub fn progress(&self) -> u32 {
        let p = (self.pos * 1000 + ONE / 2) / ONE;
        p.clamp(0, 1000) as u32
    }

    /// True when the spring is at rest on its target.
    pub fn settled(&self) -> bool {
        self.vel == 0 && self.pos == self.target
    }
}

const fn progress_to_q(progress: u32) -> i64 {
    let p = if progress > 1000 { 1000 } else { progress };
    p as i64 * ONE / 1000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn settles_on_the_target_without_overshooting() {
        let mut s = Spring::new(400);
        s.set_target(1000);
        let mut seen: Vec<u32> = Vec::new();
        for _ in 0..1000 {
            s.step();
            let p = s.progress();
            // Critically damped: never goes past the target (allow 1 for rounding).
            assert!(p <= 1001, "overshot to {p}");
            seen.push(p);
            if s.settled() {
                break;
            }
        }
        assert!(s.settled(), "did not settle in 1 s");
        assert_eq!(s.progress(), 1000);
        // It should have started moving within a few frames and finished well
        // under a second (the tokens are a ~200 ms critically-damped spring).
        assert!(seen.iter().any(|&p| p > 400));
        assert!(seen.len() < 800, "settled too slowly ({} ms)", seen.len());
        assert!(seen.len() > 40, "settled too quickly ({} ms)", seen.len());
    }

    #[test]
    fn already_there_is_settled() {
        let s = Spring::new(1000);
        assert!(s.settled());
        assert_eq!(s.progress(), 1000);
    }
}

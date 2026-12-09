// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// License: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/LICENSE
// Credit copied/adapted/translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_micros(16_667);
const RELEASE_WINDOW: Duration = Duration::from_millis(90);
const MIN_SPEED: f32 = 65.;
const MAX_SPEED: f32 = 6_000.;
const DECAY: f32 = 5.5;

pub(crate) struct DragSpeed {
    sampled: Instant,
    velocity: f32,
}

impl DragSpeed {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            sampled: now,
            velocity: 0.,
        }
    }

    pub(crate) fn sample(&mut self, delta: f32, now: Instant) {
        let seconds = now.saturating_duration_since(self.sampled).as_secs_f32();
        if seconds == 0. {
            return;
        }
        let sample = (delta / seconds).clamp(-MAX_SPEED, MAX_SPEED);
        let weight = -(-seconds / 0.035).exp_m1();
        self.velocity += (sample - self.velocity) * weight;
        self.sampled = now;
    }

    pub(crate) fn release(&self, now: Instant) -> Option<Momentum> {
        let age = now.saturating_duration_since(self.sampled);
        let velocity = self.velocity * (-age.as_secs_f32() * DECAY).exp();
        (age <= RELEASE_WINDOW && velocity.abs() >= MIN_SPEED).then_some(Momentum {
            velocity,
            ticked: now,
        })
    }
}

pub(crate) struct Momentum {
    velocity: f32,
    ticked: Instant,
}

impl Momentum {
    pub(crate) fn deadline(&self) -> Instant {
        self.ticked + FRAME
    }

    pub(crate) fn step(&mut self, now: Instant) -> Option<f32> {
        if now < self.deadline() {
            return None;
        }
        let seconds = now.saturating_duration_since(self.ticked).as_secs_f32();
        let loss = -(-seconds * DECAY).exp_m1();
        let delta = self.velocity * loss / DECAY;
        self.velocity *= 1. - loss;
        self.ticked = now;
        Some(delta)
    }

    pub(crate) fn finished(&self) -> bool {
        self.velocity.abs() < MIN_SPEED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_rejects_a_pause_and_preserves_the_latest_drag_direction() {
        let now = Instant::now();
        let mut speed = DragSpeed::new(now);
        let at = now + Duration::from_millis(35);
        speed.sample(120., at);
        assert!(speed.release(at + Duration::from_millis(100)).is_none());
        let end = at + Duration::from_millis(50);
        speed.sample(-160., end);
        let mut momentum = speed.release(end).unwrap();
        assert!(momentum.step(momentum.deadline()).unwrap() < 0.);
    }

    #[test]
    fn momentum_decays_by_elapsed_time_and_finishes() {
        let now = Instant::now();
        let mut speed = DragSpeed::new(now);
        let released = now + Duration::from_millis(30);
        speed.sample(120., released);
        let mut smooth = speed.release(released).unwrap();
        let mut delayed = speed.release(released).unwrap();
        let mut distance = 0.;
        assert_eq!(smooth.step(released), None);
        for _ in 0..12 {
            distance += smooth.step(smooth.deadline()).unwrap();
        }
        assert!((distance - delayed.step(smooth.ticked).unwrap()).abs() < 0.001);
        for _ in 0..120 {
            smooth.step(smooth.deadline());
        }
        assert!(smooth.finished());
    }
}

//! Drives a timed pointer path across native input frames without slowing the path when drawing stalls.

use eframe::egui;
use foveonic::diagnostics::{self as trace, Category};
use serde::Serialize;
use std::time::Duration;
use web_time::Instant;

#[derive(Serialize)]
struct Sample {
    seconds: f64,
    position: [f32; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    wheel_delta: Option<f32>,
}

enum Kind {
    Pointer {
        center: egui::Pos2,
        offset: egui::Vec2,
    },
    Wheel {
        anchor: egui::Pos2,
        amplitude: f32,
        last_phase: f32,
    },
}

pub(super) struct Motion {
    name: &'static str,
    kind: Kind,
    duration: Duration,
    started: Option<Instant>,
    ended: Option<Instant>,
    samples: Vec<Sample>,
}

impl Motion {
    pub(super) fn new(name: &'static str, center: egui::Pos2, offset: egui::Vec2) -> Self {
        Self::with_duration(name, center, offset, Duration::from_secs(3))
    }

    pub(super) fn with_duration(
        name: &'static str,
        center: egui::Pos2,
        offset: egui::Vec2,
        duration: Duration,
    ) -> Self {
        Self {
            name,
            kind: Kind::Pointer { center, offset },
            duration,
            started: None,
            ended: None,
            samples: Vec::new(),
        }
    }

    /// Oscillates scroll-wheel zoom smoothly around `anchor` and returns to the
    /// starting zoom by the end of `duration`, even if frames stall.
    pub(super) fn wheel(
        name: &'static str,
        anchor: egui::Pos2,
        amplitude: f32,
        duration: Duration,
    ) -> Self {
        Self {
            name,
            kind: Kind::Wheel {
                anchor,
                amplitude,
                last_phase: 0.,
            },
            duration,
            started: None,
            ended: None,
            samples: Vec::new(),
        }
    }

    pub(super) fn finished(&self) -> bool {
        self.ended.is_some()
    }

    pub(super) fn sample_count(&self) -> usize {
        self.samples.len()
    }

    pub(super) fn bounds(&self) -> Option<(Instant, Instant)> {
        self.started.zip(self.ended)
    }

    pub(super) fn inject(&mut self, input: &mut egui::RawInput, ctx: &egui::Context) {
        self.inject_at(input, ctx, Instant::now());
    }

    fn inject_at(&mut self, input: &mut egui::RawInput, ctx: &egui::Context, now: Instant) {
        if self.finished() {
            return;
        }
        let started = *self.started.get_or_insert(now);
        let elapsed = now.duration_since(started);
        let fraction = (elapsed.as_secs_f64() / self.duration.as_secs_f64()).min(1.);
        let wave = (fraction * std::f64::consts::TAU).sin() as f32;
        match &mut self.kind {
            Kind::Pointer { center, offset } => {
                let point = *center + *offset * wave;
                input.events.push(egui::Event::PointerMoved(point));
                self.samples.push(Sample {
                    seconds: elapsed.as_secs_f64(),
                    position: [point.x, point.y],
                    wheel_delta: None,
                });
            }
            Kind::Wheel {
                anchor,
                amplitude,
                last_phase,
            } => {
                let phase = wave * *amplitude;
                let delta = phase - *last_phase;
                *last_phase = phase;
                input.events.push(egui::Event::PointerMoved(*anchor));
                input.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., delta),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                });
                self.samples.push(Sample {
                    seconds: elapsed.as_secs_f64(),
                    position: [anchor.x, anchor.y],
                    wheel_delta: Some(delta),
                });
            }
        }
        if elapsed >= self.duration {
            self.ended = Some(now);
        }
        ctx.request_repaint();
    }

    pub(super) fn evidence(self) -> serde_json::Value {
        let started = self.started.expect("motion was injected");
        let ended = self.ended.expect("motion finished before observation");
        trace::elapsed_interval(
            Category::Scenario,
            "input.motion",
            started,
            ended,
            |fields| {
                fields
                    .str("motion", self.name)
                    .u64("samples", self.samples.len() as u64)
                    .str("measurement", "in-process input cadence");
            },
        );
        serde_json::json!({"motion":self.name,"duration_seconds":ended.duration_since(started).as_secs_f64(),
            "coverage":"egui-input","samples":self.samples})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_frames_skip_to_the_current_time_instead_of_replaying_old_positions() {
        let ctx = egui::Context::default();
        let mut motion = Motion::new("test", egui::pos2(20., 30.), egui::vec2(8., 0.));
        let start = Instant::now();
        for (seconds, expected) in [(0., 20.), (0.75, 28.), (2.25, 12.), (3.5, 20.)] {
            let mut input = egui::RawInput::default();
            motion.inject_at(&mut input, &ctx, start + Duration::from_secs_f64(seconds));
            assert_eq!(input.events.len(), 1);
            let egui::Event::PointerMoved(point) = input.events[0] else {
                panic!("missing motion")
            };
            assert!((point.x - expected).abs() < 0.0001);
            assert_eq!(point.y, 30.);
        }
        assert!(motion.finished());
        let mut input = egui::RawInput::default();
        motion.inject_at(&mut input, &ctx, start + Duration::from_secs(4));
        assert!(input.events.is_empty());
        assert_eq!(motion.evidence()["samples"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn wheel_motion_sums_back_to_zero_across_irregular_frames() {
        let ctx = egui::Context::default();
        let anchor = egui::pos2(100., 80.);
        let mut motion = Motion::wheel("zoom", anchor, 120., Duration::from_secs(2));
        let start = Instant::now();
        let mut cumulative = 0.0_f32;
        for seconds in [0.0, 0.25, 0.5, 1.1, 1.5, 2.2] {
            let mut input = egui::RawInput::default();
            motion.inject_at(&mut input, &ctx, start + Duration::from_secs_f64(seconds));
            let delta = input
                .events
                .iter()
                .find_map(|event| match event {
                    egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                })
                .expect("wheel event emitted");
            cumulative += delta;
        }
        assert!(motion.finished());
        assert!(
            cumulative.abs() < 1e-4,
            "cumulative wheel delta drifted: {cumulative}"
        );
    }
}

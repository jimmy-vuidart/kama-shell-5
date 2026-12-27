//! Per-output fullscreen diagnostics from render, queue and DRM page-flip events.

use std::time::{Duration, Instant};

use coquille_model::WindowId;
use tracing::{debug, info};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Composition {
    Desktop,
    Disabled,
    DisabledAfterError,
    Capture,
    NoPrimaryAssignment,
    FormatUnsupported,
    ScanoutFailed,
    PlaneRenderFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FramePath {
    Direct,
    Composited(Composition),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attempt {
    Unchanged(FramePath),
    RenderFailed,
    SubmitFailed(FramePath),
    Submitted(ScanoutFrame),
}

/// Carried by Smithay from queue_frame to frame_submitted. A late flip from
/// before a pause must not confirm the frame queued after resuming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ScanoutFrame {
    serial: u64,
    path: FramePath,
    queued_at: Instant,
}

#[derive(Default)]
pub(super) struct ScanoutStats {
    period: Option<Period>,
    serial: u64,
}

#[derive(Default)]
struct Counts {
    attempts: u64,
    eligible: u64,
    normal_composition: u64,
    refused: u64,
    plane_render_failed: u64,
    unchanged: u64,
    render_failed: u64,
    submit_failed: u64,
    submitted_direct: u64,
    submitted_composited: u64,
    presented_direct: u64,
    presented_composited: u64,
    abandoned: u64,
    scene_us: u64,
    render_us: u64,
    queue_to_flip_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Submission {
    Queued(FramePath),
    Failed(FramePath),
    RenderFailed,
}

struct Period {
    window: WindowId,
    counts: Counts,
    /// Smithay can keep one frame pending in KMS and one queued behind it.
    in_flight: [Option<ScanoutFrame>; 2],
    last_submission: Option<Submission>,
    last_candidate: Option<FramePath>,
    last_presented: Option<FramePath>,
    last_sample: Option<Instant>,
}

impl ScanoutStats {
    pub(super) fn set_window(&mut self, output: &str, window: Option<WindowId>) {
        if self.period.as_ref().map(|period| period.window) == window {
            return;
        }
        self.finish(output);
        if let Some(window) = window {
            let period = Period {
                window,
                counts: Counts::default(),
                in_flight: [None; 2],
                last_submission: None,
                last_candidate: None,
                last_presented: None,
                last_sample: None,
            };
            period.log(output, "begin");
            self.period = Some(period);
        }
    }

    pub(super) fn frame(&mut self, path: FramePath) -> Option<ScanoutFrame> {
        self.period.as_ref()?;
        self.serial += 1;
        Some(ScanoutFrame {
            serial: self.serial,
            path,
            queued_at: Instant::now(),
        })
    }

    pub(super) fn rendered(
        &mut self,
        output: &str,
        attempt: Attempt,
        eligible: bool,
        plane_error: bool,
        scene_us: u64,
        render_us: u64,
    ) {
        let Some(period) = &mut self.period else {
            return;
        };
        let counts = &mut period.counts;
        counts.attempts += 1;
        counts.eligible += u64::from(eligible);
        counts.plane_render_failed += u64::from(plane_error);
        counts.scene_us += scene_us;
        counts.render_us += render_us;
        let (path, submission) = match attempt {
            Attempt::Unchanged(path) => {
                counts.unchanged += 1;
                (Some(path), None)
            }
            Attempt::RenderFailed => {
                counts.render_failed += 1;
                (None, Some(Submission::RenderFailed))
            }
            Attempt::SubmitFailed(path) => {
                counts.submit_failed += 1;
                (Some(path), Some(Submission::Failed(path)))
            }
            Attempt::Submitted(frame) => {
                let [first, second] = &mut period.in_flight;
                if first.is_none() {
                    *first = Some(frame);
                } else {
                    counts.abandoned += u64::from(second.replace(frame).is_some());
                }
                match frame.path {
                    FramePath::Direct => counts.submitted_direct += 1,
                    FramePath::Composited(_) => counts.submitted_composited += 1,
                }
                (Some(frame.path), Some(Submission::Queued(frame.path)))
            }
        };
        if !plane_error && matches!(path, Some(FramePath::Composited(_))) {
            if eligible {
                counts.refused += 1;
            } else {
                counts.normal_composition += 1;
            }
        }
        if let Some(path) = path
            && period.last_candidate.replace(path) != Some(path)
        {
            debug!(
                output,
                window = period.window.0,
                ?path,
                "scanout render path changed"
            );
        }
        if let Some(submission) = submission
            && period.last_submission.replace(submission) != Some(submission)
        {
            debug!(
                output,
                window = period.window.0,
                ?submission,
                "scanout submission changed"
            );
        }
        if !matches!(attempt, Attempt::Submitted(_)) {
            period.sample(output, Instant::now());
        }
    }

    pub(super) fn presented(&mut self, output: &str, frame: ScanoutFrame) {
        let Some(period) = &mut self.period else {
            return;
        };
        let [first, second] = &mut period.in_flight;
        if *first == Some(frame) {
            *first = second.take();
        } else if *second == Some(frame) {
            *second = None;
        } else {
            return;
        }
        match frame.path {
            FramePath::Direct => period.counts.presented_direct += 1,
            FramePath::Composited(_) => period.counts.presented_composited += 1,
        }
        let now = Instant::now();
        period.counts.queue_to_flip_us += micros(now.duration_since(frame.queued_at));
        if period.last_presented.replace(frame.path) != Some(frame.path) {
            info!(output, window = period.window.0, path = ?frame.path, "scanout presentation changed");
        }
        period.sample(output, now);
    }

    pub(super) fn abandon(&mut self, output: &str) {
        if let Some(period) = &mut self.period {
            period.abandon();
            period.sample(output, Instant::now());
        }
    }

    pub(super) fn finish(&mut self, output: &str) {
        if let Some(mut period) = self.period.take() {
            period.abandon();
            period.log(output, "end");
        }
    }
}

impl Period {
    fn abandon(&mut self) {
        for frame in &mut self.in_flight {
            self.counts.abandoned += u64::from(frame.take().is_some());
        }
    }

    fn sample(&mut self, output: &str, now: Instant) {
        if self
            .last_sample
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            self.last_sample = Some(now);
            self.log(output, "sample");
        }
    }

    fn log(&self, output: &str, event: &str) {
        let counts = &self.counts;
        info!(
            output,
            window = self.window.0,
            event,
            attempts = counts.attempts,
            eligible = counts.eligible,
            normal_composition = counts.normal_composition,
            refused = counts.refused,
            plane_render_failed = counts.plane_render_failed,
            unchanged = counts.unchanged,
            render_failed = counts.render_failed,
            submit_failed = counts.submit_failed,
            submitted_direct = counts.submitted_direct,
            submitted_composited = counts.submitted_composited,
            presented_direct = counts.presented_direct,
            presented_composited = counts.presented_composited,
            abandoned = counts.abandoned,
            scene_us = counts.scene_us,
            render_us = counts.render_us,
            queue_to_flip_us = counts.queue_to_flip_us,
            "scanout counters v1"
        );
    }
}

pub(super) fn micros(elapsed: Duration) -> u64 {
    elapsed.as_micros() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = "DP-1";
    const DIRECT: FramePath = FramePath::Direct;
    const NORMAL: FramePath = FramePath::Composited(Composition::Disabled);
    const REFUSED: FramePath = FramePath::Composited(Composition::FormatUnsupported);

    fn start(stats: &mut ScanoutStats, window: u64) {
        stats.set_window(OUTPUT, Some(WindowId(window)));
    }

    fn submit(stats: &mut ScanoutStats, path: FramePath, eligible: bool) -> ScanoutFrame {
        let frame = stats.frame(path).unwrap();
        stats.rendered(OUTPUT, Attempt::Submitted(frame), eligible, false, 10, 20);
        frame
    }

    fn counts(stats: &ScanoutStats) -> &Counts {
        &stats.period.as_ref().unwrap().counts
    }

    #[test]
    fn a_successful_queue_counts_as_presented_only_after_its_own_flip() {
        let mut stats = ScanoutStats::default();
        assert!(stats.frame(DIRECT).is_none());
        start(&mut stats, 1);
        let frame = submit(&mut stats, DIRECT, true);
        assert_eq!(counts(&stats).submitted_direct, 1);
        assert_eq!(counts(&stats).presented_direct, 0);

        stats.presented(OUTPUT, frame);
        stats.presented(OUTPUT, frame);
        assert_eq!(counts(&stats).presented_direct, 1);
        assert_eq!(counts(&stats).scene_us, 10);
        assert_eq!(counts(&stats).render_us, 20);
    }

    #[test]
    fn confirmed_transitions_include_the_return_to_composition() {
        let mut stats = ScanoutStats::default();
        start(&mut stats, 1);
        for (path, eligible) in [(NORMAL, false), (DIRECT, true), (REFUSED, true)] {
            let frame = submit(&mut stats, path, eligible);
            stats.presented(OUTPUT, frame);
            assert_eq!(stats.period.as_ref().unwrap().last_presented, Some(path));
        }
        stats.rendered(OUTPUT, Attempt::Unchanged(DIRECT), true, false, 0, 0);
        assert_eq!(stats.period.as_ref().unwrap().last_presented, Some(REFUSED));
        let counts = counts(&stats);
        assert_eq!(counts.presented_composited, 2);
        assert_eq!(counts.presented_direct, 1);
        assert_eq!(counts.normal_composition, 1);
        assert_eq!(counts.refused, 1);
        assert_eq!(counts.unchanged, 1);
    }

    #[test]
    fn plane_errors_refusals_and_submission_errors_are_distinct() {
        let mut stats = ScanoutStats::default();
        start(&mut stats, 1);
        stats.rendered(OUTPUT, Attempt::SubmitFailed(DIRECT), true, false, 0, 0);
        stats.rendered(OUTPUT, Attempt::RenderFailed, true, true, 0, 0);
        let fallback = FramePath::Composited(Composition::PlaneRenderFailed);
        let frame = stats.frame(fallback).unwrap();
        stats.rendered(OUTPUT, Attempt::Submitted(frame), true, true, 0, 0);
        stats.presented(OUTPUT, frame);
        stats.rendered(OUTPUT, Attempt::Unchanged(REFUSED), true, false, 0, 0);
        let counts = counts(&stats);
        assert_eq!(counts.attempts, 4);
        assert_eq!(counts.eligible, 4);
        assert_eq!(counts.submit_failed, 1);
        assert_eq!(counts.plane_render_failed, 2);
        assert_eq!(counts.render_failed, 1);
        assert_eq!(counts.refused, 1);
        assert_eq!(counts.submitted_direct, 0);
        assert_eq!(counts.presented_composited, 1);
    }

    #[test]
    fn a_late_flip_cannot_confirm_the_next_periods_frame() {
        let mut stats = ScanoutStats::default();
        start(&mut stats, 1);
        let old = submit(&mut stats, DIRECT, true);
        stats.abandon(OUTPUT);
        assert_eq!(counts(&stats).abandoned, 1);
        start(&mut stats, 2);
        let current = submit(&mut stats, NORMAL, false);
        stats.presented(OUTPUT, old);
        assert_eq!(counts(&stats).abandoned, 0);
        assert_eq!(counts(&stats).presented_direct, 0);
        stats.presented(OUTPUT, current);
        assert_eq!(counts(&stats).presented_composited, 1);
        stats.finish(OUTPUT);
        assert!(stats.period.is_none());
    }

    #[test]
    fn both_the_pending_frame_and_the_frame_queued_behind_it_can_be_confirmed() {
        let mut stats = ScanoutStats::default();
        start(&mut stats, 1);
        let first = submit(&mut stats, DIRECT, true);
        let superseded = submit(&mut stats, REFUSED, true);
        let last = submit(&mut stats, NORMAL, false);
        stats.presented(OUTPUT, first);
        stats.presented(OUTPUT, superseded);
        stats.presented(OUTPUT, last);
        assert_eq!(counts(&stats).abandoned, 1);
        assert_eq!(counts(&stats).presented_direct, 1);
        assert_eq!(counts(&stats).presented_composited, 1);
    }
}

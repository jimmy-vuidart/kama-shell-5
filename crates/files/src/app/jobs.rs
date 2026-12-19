//! File operations listed at the bottom of the sidebar, as in Nautilus:
//! jobs running in parallel with their progress, then finished ones until
//! they are dismissed.

use std::time::{Duration, Instant};

use crate::backend::ops::{ProgressHandle, TransferProgress};

/// Finished jobs kept in the list; older ones are dropped first.
const MAX_FINISHED: usize = 8;

/// What a job does, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Copy,
    Move,
    Trash,
    Delete,
    Restore,
    Archive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    Running,
    /// Success message.
    Done(String),
    /// Error message.
    Failed(String),
    Cancelled,
}

#[derive(Debug)]
pub struct Job {
    pub id: u64,
    pub kind: JobKind,
    /// Running title, e.g. « Copie de 3 éléments vers Images ».
    pub title: String,
    /// Byte progress, for copies and moves only.
    pub progress: Option<ProgressHandle>,
    pub state: JobState,
    pub started: Instant,
}

impl Job {
    pub fn is_running(&self) -> bool {
        self.state == JobState::Running
    }

    /// Copy of the live progress, if the job reports one.
    pub fn snapshot(&self) -> Option<TransferProgress> {
        self.progress
            .as_ref()
            .and_then(|p| p.lock().ok().map(|p| p.clone()))
    }
}

/// Running jobs first (oldest on top), then finished ones (newest on top).
#[derive(Debug, Default)]
pub struct Jobs {
    list: Vec<Job>,
    next_id: u64,
}

impl Jobs {
    pub fn start(
        &mut self,
        kind: JobKind,
        title: impl Into<String>,
        progress: Option<ProgressHandle>,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        let pos = self.list.iter().filter(|j| j.is_running()).count();
        self.list.insert(
            pos,
            Job {
                id,
                kind,
                title: title.into(),
                progress,
                state: JobState::Running,
                started: Instant::now(),
            },
        );
        id
    }

    /// Marks job `id` finished and moves it to the top of the finished ones.
    pub fn finish(&mut self, id: u64, result: Result<String, String>) {
        let Some(idx) = self.list.iter().position(|j| j.id == id) else {
            return;
        };
        let mut job = self.list.remove(idx);
        let cancelled = job.snapshot().is_some_and(|p| p.cancelled);
        job.state = match result {
            Ok(msg) => JobState::Done(msg),
            Err(_) if cancelled => JobState::Cancelled,
            Err(err) => JobState::Failed(err),
        };
        let pos = self.running_count();
        self.list.insert(pos, job);
        let mut finished = 0;
        self.list.retain(|j| {
            if j.is_running() {
                return true;
            }
            finished += 1;
            finished <= MAX_FINISHED
        });
    }

    /// Asks a running copy or move to stop.
    pub fn cancel(&mut self, id: u64) {
        if let Some(p) = self
            .list
            .iter()
            .find(|j| j.id == id && j.is_running())
            .and_then(|j| j.progress.as_ref())
            && let Ok(mut p) = p.lock()
        {
            p.cancelled = true;
        }
    }

    pub fn dismiss(&mut self, id: u64) {
        self.list.retain(|j| j.id != id || j.is_running());
    }

    pub fn clear_finished(&mut self) {
        self.list.retain(Job::is_running);
    }

    pub fn running_count(&self) -> usize {
        self.list.iter().filter(|j| j.is_running()).count()
    }

    pub fn finished_count(&self) -> usize {
        self.list.len() - self.running_count()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Job> {
        self.list.iter()
    }
}

/// Estimated time left from the share done so far, once it is meaningful.
pub fn remaining(p: &TransferProgress, elapsed: Duration) -> Option<Duration> {
    let f = f64::from(p.fraction());
    if f < 0.01 || elapsed < Duration::from_secs(2) {
        return None;
    }
    Some(elapsed.mul_f64((1.0 - f) / f))
}

/// « 2 minutes restantes », in Nautilus' words.
pub fn format_remaining(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        let s = s.max(1);
        format!("{s} seconde{} restante{0}", if s > 1 { "s" } else { "" })
    } else if s < 3600 {
        let m = s.div_ceil(60);
        format!("{m} minute{} restante{0}", if m > 1 { "s" } else { "" })
    } else {
        let h = s / 3600;
        format!("{h} heure{} restante{0}", if h > 1 { "s" } else { "" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_jobs_stay_above_finished_ones() {
        let mut jobs = Jobs::default();
        let a = jobs.start(JobKind::Copy, "a", None);
        let b = jobs.start(JobKind::Trash, "b", None);
        jobs.finish(a, Ok("fini".into()));
        let c = jobs.start(JobKind::Move, "c", None);
        let order: Vec<u64> = jobs.iter().map(|j| j.id).collect();
        assert_eq!(order, vec![b, c, a]);
        assert_eq!(jobs.running_count(), 2);
        assert_eq!(jobs.finished_count(), 1);
    }

    #[test]
    fn cancelled_transfer_is_not_an_error() {
        let mut jobs = Jobs::default();
        let p = ProgressHandle::default();
        let id = jobs.start(JobKind::Copy, "x", Some(p.clone()));
        jobs.cancel(id);
        assert!(p.lock().unwrap().cancelled);
        jobs.finish(id, Err("annulé".into()));
        assert_eq!(jobs.iter().next().unwrap().state, JobState::Cancelled);
    }

    #[test]
    fn dismiss_and_clear_keep_running_jobs() {
        let mut jobs = Jobs::default();
        let a = jobs.start(JobKind::Copy, "a", None);
        let b = jobs.start(JobKind::Copy, "b", None);
        jobs.dismiss(a);
        jobs.finish(b, Err("oups".into()));
        jobs.clear_finished();
        assert_eq!(jobs.iter().map(|j| j.id).collect::<Vec<_>>(), vec![a]);
    }

    #[test]
    fn finished_jobs_are_capped() {
        let mut jobs = Jobs::default();
        for _ in 0..MAX_FINISHED + 3 {
            let id = jobs.start(JobKind::Trash, "t", None);
            jobs.finish(id, Ok(String::new()));
        }
        assert_eq!(jobs.finished_count(), MAX_FINISHED);
    }

    #[test]
    fn remaining_time() {
        let p = TransferProgress {
            total_bytes: 100,
            done_bytes: 25,
            ..Default::default()
        };
        assert_eq!(
            remaining(&p, Duration::from_secs(10)),
            Some(Duration::from_secs(30))
        );
        assert_eq!(remaining(&p, Duration::from_secs(1)), None);
        assert_eq!(
            format_remaining(Duration::from_secs(30)),
            "30 secondes restantes"
        );
        assert_eq!(
            format_remaining(Duration::from_secs(61)),
            "2 minutes restantes"
        );
    }
}

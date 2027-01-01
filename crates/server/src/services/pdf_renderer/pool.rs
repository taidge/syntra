//! One lock makes transfer and admission atomic. Each timestamp belongs to
//! the actual state transition, including release after workspace cleanup.
//! Logging is outside the lock and can arrive out of order.
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex},
    time::Instant,
};

const RUNNING: usize = 4;
const RETIRED: usize = 2;

pub(super) struct BrowserPool {
    used: Mutex<Usage>,
    changed: Condvar,
}

struct Usage {
    held: usize,
    queue: VecDeque<u64>,
    // Only the first two successful exits use cleanup permits. Other
    // successes automatically move up when an earlier one is reaped.
    cleanups: Vec<u64>,
    sequence: u64,
    epoch: Option<Instant>,
}

pub(super) struct BrowserSlot {
    pool: &'static BrowserPool,
    pub(super) id: u64,
}

struct Event {
    sequence: u64,
    ns: u64,
}

impl Usage {
    fn active(&self) -> usize {
        self.held - self.cleanups.len().min(RETIRED)
    }

    fn mark(&mut self) -> Event {
        let now = Instant::now();
        self.sequence += 1;
        Event {
            sequence: self.sequence,
            ns: now
                .duration_since(*self.epoch.get_or_insert(now))
                .as_nanos() as u64,
        }
    }
}

impl Event {
    fn log(&self, id: u64, action: &str) {
        tracing::debug!(
            sequence = self.sequence,
            ns = self.ns,
            slot_id = id,
            action,
            "PDF permit"
        );
    }
}

impl BrowserPool {
    pub(super) const fn new() -> Self {
        Self {
            used: Mutex::new(Usage {
                held: 0,
                queue: VecDeque::new(),
                cleanups: Vec::new(),
                sequence: 0,
                epoch: None,
            }),
            changed: Condvar::new(),
        }
    }

    pub(super) fn reserve(&'static self, deadline: Instant) -> Result<BrowserSlot, String> {
        let started = Instant::now();
        let mut used = self.used.lock().unwrap();
        // Queue even when a release has woken the head but it has not
        // reacquired the mutex yet. Each waiter keeps its own document deadline.
        let queued = (used.active() == RUNNING || !used.queue.is_empty()).then(|| used.mark());
        if let Some(request) = &queued {
            used.queue.push_back(request.sequence);
            let remaining = deadline.saturating_duration_since(Instant::now());
            used = self
                .changed
                .wait_timeout_while(used, remaining, |n| {
                    n.active() == RUNNING || n.queue.front() != Some(&request.sequence)
                })
                .unwrap()
                .0;
        }
        let mut admitted = Instant::now() < deadline && used.active() < RUNNING;
        if let Some(request) = &queued {
            let index = used
                .queue
                .iter()
                .position(|&id| id == request.sequence)
                .unwrap();
            used.queue.remove(index);
            admitted &= index == 0;
        }
        if admitted {
            used.held += 1;
        }
        let wake = used.active() < RUNNING && !used.queue.is_empty();
        let event = used.mark();
        drop(used);
        if wake {
            self.changed.notify_all();
        }
        let id = queued.as_ref().map_or(event.sequence, |e| e.sequence);
        if let Some(queue) = queued {
            queue.log(id, "queued");
        }
        if !admitted {
            event.log(id, "expired");
            let capacity_ms = started.elapsed().as_millis() as u64;
            tracing::warn!(capacity_ms, slot_id = id, "PDF browser capacity timeout");
            return Err("PDF rendering timed out waiting for browser capacity".into());
        }
        event.log(id, "admitted");
        Ok(BrowserSlot { pool: self, id })
    }

    // Avoid killing a writer with a valid receipt to join a queue behind
    // its own cleanup. This is only a retry hint: admission still uses reserve.
    pub(super) fn has_spare(&self) -> bool {
        let used = self.used.lock().unwrap();
        used.active() < RUNNING && used.queue.is_empty()
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.used.lock().unwrap().queue.len()
    }

    #[cfg(test)]
    pub(super) fn usage(&self) -> (usize, usize) {
        let used = self.used.lock().unwrap();
        (used.active(), used.cleanups.len().min(RETIRED))
    }
}

impl BrowserSlot {
    pub(super) fn after_status(self, success: bool) -> (Self, bool) {
        if !success {
            return (self, false);
        }
        let mut used = self.pool.used.lock().unwrap();
        let transferred = used.cleanups.len() < RETIRED;
        used.cleanups.push(self.id);
        let event = used.mark();
        drop(used);
        if transferred {
            self.pool.changed.notify_all();
        }
        event.log(self.id, if transferred { "retired" } else { "standby" });
        (self, transferred)
    }
}

impl Drop for BrowserSlot {
    fn drop(&mut self) {
        let mut used = self.pool.used.lock().unwrap();
        let before = used.active();
        used.held -= 1;
        let mut promoted = None;
        if let Some(i) = used.cleanups.iter().position(|&id| id == self.id) {
            if i < RETIRED {
                promoted = used.cleanups.get(RETIRED).copied();
            }
            used.cleanups.remove(i);
        }
        let wake = used.active() < before;
        let event = used.mark();
        let transfer = promoted.map(|id| (id, used.mark()));
        drop(used);
        if wake {
            self.pool.changed.notify_all();
        }
        event.log(self.id, "released");
        if let Some((id, promoted)) = transfer {
            promoted.log(id, "promoted");
        }
    }
}

//! Optional HTTP write intervals. Workers append bounded numeric data only.
//! Emit after the request handler returns, outside SQLite and writer locks.
use super::TransactionSnapshot;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const LIMIT: usize = 32;

struct Interval {
    kind: &'static str,
    stage: &'static str,
    start: Instant,
    elapsed_us: u64,
    worker_tid: Option<u32>,
    success: Option<bool>,
    transaction: Option<TransactionSnapshot>,
}

pub(crate) struct WriteTrace {
    origin: Instant,
    unix_us: u64,
    intervals: Mutex<Vec<Interval>>,
}

fn worker_tid() -> Option<u32> {
    #[cfg(windows)]
    return Some(crate::database::current_thread_id());
    #[cfg(not(windows))]
    None
}

impl WriteTrace {
    pub(super) fn enabled(origin: Instant) -> Option<Arc<Self>> {
        tracing::enabled!(tracing::Level::TRACE).then(|| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            Arc::new(Self {
                origin,
                unix_us: now.saturating_sub(origin.elapsed()).as_micros() as u64,
                intervals: Mutex::default(),
            })
        })
    }

    fn push(&self, interval: Interval) {
        let mut events = self.intervals.lock().unwrap();
        // One sentinel entry distinguishes a full trace from a truncated one.
        if events.len() <= LIMIT {
            events.push(interval);
        }
    }

    pub(super) fn queue(
        &self,
        stage: &'static str,
        start: Instant,
        elapsed_us: u64,
        acquired: bool,
    ) {
        self.push(Interval {
            kind: "writer_queue",
            stage,
            start,
            elapsed_us,
            success: Some(acquired),
            // An async wait may resume on a different thread.
            worker_tid: None,
            transaction: None,
        });
    }

    pub(super) fn transaction(&self, tx: TransactionSnapshot) {
        self.push(Interval {
            kind: "transaction",
            stage: tx.stage.label(),
            start: tx.began_at,
            elapsed_us: tx.elapsed_us(),
            worker_tid: worker_tid(),
            success: None,
            transaction: Some(tx),
        });
    }

    pub(crate) fn file_create(&self, start: Instant, end: Instant, success: bool) {
        self.push(Interval {
            kind: "file_create",
            stage: "local",
            start,
            elapsed_us: (end - start).as_micros() as u64,
            worker_tid: worker_tid(),
            success: Some(success),
            transaction: None,
        });
    }

    pub(super) fn emit(&self, request_id: uuid::Uuid, status: u16) {
        let intervals = std::mem::take(&mut *self.intervals.lock().unwrap());
        let truncated = intervals.len() > LIMIT;
        let count = intervals.len().min(LIMIT);
        for (index, event) in intervals.into_iter().take(LIMIT).enumerate() {
            let tx = event.transaction;
            tracing::trace!(
                %request_id, status, index, count, truncated,
                request_start_unix_us = self.unix_us,
                kind = event.kind, stage = event.stage,
                offset_us = (event.start - self.origin).as_micros() as u64,
                elapsed_us = event.elapsed_us, worker_tid = event.worker_tid,
                success = event.success,
                connection_sequence = tx.map(|t| t.connection_sequence),
                transaction_sequence = tx.map(|t| t.transaction_sequence),
                phase = tx.map(TransactionSnapshot::phase_label),
                phase_elapsed_us = tx.map(TransactionSnapshot::phase_elapsed_us),
                "HTTP write interval"
            );
        }
    }
}

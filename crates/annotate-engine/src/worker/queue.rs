//! Job queue of the render worker: highest rank first, first in first out within a rank.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// Blocking priority queue shared between callers and the worker thread.
pub(crate) struct Queue<J> {
    state: Mutex<State<J>>,
    ready: Condvar,
}

struct State<J> {
    heap: BinaryHeap<Entry<J>>,
    next_seq: u64,
    stopped: bool,
}

struct Entry<J> {
    rank: u8,
    seq: u64,
    job: J,
}

impl<J> Entry<J> {
    fn key(&self) -> (u8, std::cmp::Reverse<u64>) {
        (self.rank, std::cmp::Reverse(self.seq))
    }
}

impl<J> PartialEq for Entry<J> {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl<J> Eq for Entry<J> {}

impl<J> PartialOrd for Entry<J> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<J> Ord for Entry<J> {
    /// Higher rank first; within a rank the lower sequence number (older job) first.
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

impl<J> Queue<J> {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(State {
                heap: BinaryHeap::new(),
                next_seq: 0,
                stopped: false,
            }),
            ready: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<J>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a job. Returns it back if the queue is stopped.
    pub(crate) fn push(&self, rank: u8, job: J) -> Result<(), J> {
        let mut state = self.lock();
        if state.stopped {
            return Err(job);
        }
        let seq = state.next_seq;
        state.next_seq += 1;
        state.heap.push(Entry { rank, seq, job });
        drop(state);
        self.ready.notify_one();
        Ok(())
    }

    /// Waits for the next job. `None` once the queue is stopped.
    pub(crate) fn pop(&self) -> Option<J> {
        let mut state = self.lock();
        loop {
            if state.stopped {
                return None;
            }
            if let Some(entry) = state.heap.pop() {
                return Some(entry.job);
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.lock().stopped
    }

    /// Stops the queue and returns all waiting jobs. Later pushes fail.
    pub(crate) fn stop(&self) -> Vec<J> {
        let mut state = self.lock();
        state.stopped = true;
        let jobs = std::mem::take(&mut state.heap)
            .into_vec()
            .into_iter()
            .map(|entry| entry.job)
            .collect();
        drop(state);
        self.ready.notify_all();
        jobs
    }

    /// Removes and returns all waiting jobs that match `pred`.
    #[cfg(test)]
    pub(crate) fn remove_where(&self, pred: impl FnMut(&J) -> bool) -> Vec<J> {
        Self::remove_locked(&mut self.lock(), pred)
    }

    /// Removes all waiting jobs that match `pred` and adds `job`, under one lock, so no
    /// matching job can slip in between. Returns the removed jobs and, if the queue is
    /// stopped, `job` back.
    pub(crate) fn push_removing(
        &self,
        rank: u8,
        job: J,
        pred: impl FnMut(&J) -> bool,
    ) -> (Vec<J>, Result<(), J>) {
        let mut state = self.lock();
        let removed = Self::remove_locked(&mut state, pred);
        if state.stopped {
            return (removed, Err(job));
        }
        let seq = state.next_seq;
        state.next_seq += 1;
        state.heap.push(Entry { rank, seq, job });
        drop(state);
        self.ready.notify_one();
        (removed, Ok(()))
    }

    fn remove_locked(state: &mut State<J>, mut pred: impl FnMut(&J) -> bool) -> Vec<J> {
        let (removed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut state.heap)
            .into_vec()
            .into_iter()
            .partition(|entry| pred(&entry.job));
        state.heap = BinaryHeap::from(kept);
        removed.into_iter().map(|entry| entry.job).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Queue;

    #[test]
    fn higher_rank_first_then_fifo() {
        let queue = Queue::new();
        for (rank, name) in [(1, "b1"), (3, "v1"), (2, "t1"), (1, "b2"), (3, "v2")] {
            assert!(queue.push(rank, name).is_ok());
        }
        let order: Vec<_> = (0..5).filter_map(|_| queue.pop()).collect();
        assert_eq!(order, ["v1", "v2", "t1", "b1", "b2"]);
    }

    #[test]
    fn stop_drains_and_rejects() {
        let queue = Queue::new();
        assert!(queue.push(1, 1).is_ok());
        assert_eq!(queue.stop(), vec![1]);
        assert_eq!(queue.push(1, 2), Err(2));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn push_removing_is_one_step() {
        let queue = Queue::new();
        for n in 0..4 {
            assert!(queue.push(1, n).is_ok());
        }
        let (removed, pushed) = queue.push_removing(4, 10, |n| n % 2 == 1);
        assert_eq!(pushed, Ok(()));
        assert_eq!(removed.len(), 2);
        let rest: Vec<_> = (0..3).filter_map(|_| queue.pop()).collect();
        assert_eq!(rest, vec![10, 0, 2]);
        queue.stop();
        assert_eq!(queue.push_removing(4, 11, |_| true), (vec![], Err(11)));
    }

    #[test]
    fn remove_where_keeps_order() {
        let queue = Queue::new();
        for n in 0..6 {
            assert!(queue.push(1, n).is_ok());
        }
        let mut removed = queue.remove_where(|n| n % 2 == 0);
        removed.sort_unstable();
        assert_eq!(removed, vec![0, 2, 4]);
        let rest: Vec<_> = (0..3).filter_map(|_| queue.pop()).collect();
        assert_eq!(rest, vec![1, 3, 5]);
    }
}

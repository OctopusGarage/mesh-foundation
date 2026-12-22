//! Serialize work for one host-selected resource without holding a lock
//! across I/O. FIFO within each priority, alternating when both are waiting.
//! Hosts bound the number of gates and pending operations and apply deadlines.
//! Dropping a waiter cancels its position. The actual work owns the lease.
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Ordinary,
    Control,
}

#[derive(Default)]
pub struct Gate {
    state: Mutex<State>,
    changed: tokio::sync::Notify,
}

#[derive(Default)]
struct State {
    active: bool,
    next_ticket: u64,
    ordinary_due: bool,
    ordinary: std::collections::VecDeque<u64>,
    control: std::collections::VecDeque<u64>,
}

impl State {
    fn queue(&mut self, priority: Priority) -> &mut std::collections::VecDeque<u64> {
        match priority {
            Priority::Ordinary => &mut self.ordinary,
            Priority::Control => &mut self.control,
        }
    }
    fn next(&self) -> Option<(Priority, u64)> {
        if self.ordinary_due
            && let Some(ticket) = self.ordinary.front()
        {
            Some((Priority::Ordinary, *ticket))
        } else if let Some(ticket) = self.control.front() {
            Some((Priority::Control, *ticket))
        } else {
            self.ordinary
                .front()
                .map(|ticket| (Priority::Ordinary, *ticket))
        }
    }
}

pub struct Lease {
    gate: Arc<Gate>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.gate.state.lock().unwrap().active = false;
        self.gate.changed.notify_waiters();
    }
}

pub struct Waiter {
    gate: Arc<Gate>,
    priority: Priority,
    ticket: u64,
    queued: bool,
}
impl Drop for Waiter {
    fn drop(&mut self) {
        if self.queued {
            self.gate
                .state
                .lock()
                .unwrap()
                .queue(self.priority)
                .retain(|ticket| *ticket != self.ticket);
            self.gate.changed.notify_waiters();
        }
    }
}
impl Waiter {
    pub async fn wait(mut self) -> Lease {
        loop {
            // Register before inspecting state: release/cancellation between the
            // check and await must not lose the sole owner's handoff.
            let changed = self.gate.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let admitted = {
                let mut state = self.gate.state.lock().unwrap();
                if !state.active && state.next() == Some((self.priority, self.ticket)) {
                    state.queue(self.priority).pop_front();
                    state.active = true;
                    state.ordinary_due = self.priority == Priority::Control;
                    true
                } else {
                    false
                }
            };
            if admitted {
                self.queued = false;
                return Lease {
                    gate: self.gate.clone(),
                };
            }
            changed.await;
        }
    }
}

impl Gate {
    /// A snapshot for observation only. Only a lease admits work.
    pub fn is_active(&self) -> bool {
        self.state.lock().unwrap().active
    }

    /// Queue synchronously, before starting the host's wait deadline.
    /// Ticket exhaustion rejects new work without changing the queue.
    pub fn enqueue(self: Arc<Self>, priority: Priority) -> Option<Waiter> {
        let ticket = {
            let mut state = self.state.lock().unwrap();
            let ticket = state.next_ticket;
            state.next_ticket = ticket.checked_add(1)?;
            state.queue(priority).push_back(ticket);
            ticket
        };
        Some(Waiter {
            gate: self,
            priority,
            ticket,
            queued: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;

    #[tokio::test]
    async fn cancellation_and_alternation_preserve_the_next_owners_turn() {
        let gate = Arc::new(Gate::default());
        let queue = |priority| gate.clone().enqueue(priority).unwrap();
        let owner = queue(Priority::Ordinary).wait().await;
        let ordinary = queue(Priority::Ordinary);
        let cancelled = queue(Priority::Control);
        let control = queue(Priority::Control);
        let later = queue(Priority::Control);
        drop(owner);
        drop(cancelled);
        let first = control.wait().now_or_never().unwrap();
        let mut waiting = Box::pin(later.wait());
        assert!(waiting.as_mut().now_or_never().is_none());
        drop(first);
        assert!(waiting.as_mut().now_or_never().is_none());
        drop(ordinary);
        let next = waiting.now_or_never().unwrap();
        assert!(gate.is_active());
        drop(next);
        assert!(!gate.is_active());
        assert_eq!(Arc::strong_count(&gate), 1);
    }
}

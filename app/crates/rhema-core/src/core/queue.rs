//! The Queue: adding, and stepping from the active row (CTL §1).

use super::*;

impl Core {
    pub(super) fn queue_add(&mut self, p: Passage, origin: QueueOrigin) -> Outcome {
        if self.queue.iter().any(|q| q.passage.same_as(&p)) {
            return Outcome::NoOp("already in the queue");
        }
        let id = self.next_id;
        self.next_id += 1;
        self.queue.push(QueueItem { id, passage: p, origin, added_at: self.now });
        Outcome::Applied
    }

    /// Start point: active row, else the row matching Live, else before the first row (CTL §1).
    pub(super) fn queue_step(&mut self, forward: bool, op: bool, bible: &dyn VerseLookup) -> Outcome {
        if self.queue.is_empty() {
            return Outcome::NoOp("queue is empty");
        }
        let live = self.live_passage();
        let current = if std::mem::take(&mut self.queue_start) {
            None
        } else {
            self.queue_active
                .and_then(|id| self.queue.iter().position(|q| q.id == id))
                .or_else(|| live.and_then(|l| self.queue.iter().position(|q| q.passage.same_as(&l))))
        };
        let next = match (current, forward) {
            (None, true) => Some(0),
            (None, false) => None,
            (Some(i), true) => (i + 1 < self.queue.len()).then_some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        let Some(item) = next.and_then(|i| self.queue.get(i)).cloned() else {
            return Outcome::NoOp(if forward { "end of queue" } else { "start of queue" });
        };
        self.queue_active = Some(item.id);
        self.present(item.passage, op, bible)
    }
}

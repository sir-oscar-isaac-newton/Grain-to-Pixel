//! One full-size picture at a time (P-52): an exported frame and a render of the 1:1 view each need
//! most of the memory a scan takes, so they take turns, in the order they asked. `std`'s `Mutex`
//! does not promise that order: an export's loop would take it again for its next frame ahead of a
//! 1:1 request that has waited a whole frame, hence the tickets.
//!
//! The 1:1 view has one place in the queue. Only its newest request is wanted, so that one takes
//! over the place of the one that waits: behind it, it would wait for one more exported frame with
//! every change.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// The queue for the one turn.
#[derive(Default)]
pub(crate) struct FullSizeTurn {
    queue: Mutex<Queue>,
    passed: Condvar,
}

#[derive(Default)]
struct Queue {
    /// The next ticket to give out.
    next: u64,
    /// The ticket whose turn it is.
    serving: u64,
    /// The 1:1 view's place, while a request waits in it.
    view: Option<Place>,
    /// How many requests have been in that place, to tell them apart.
    claims: u64,
}

struct Place {
    ticket: u64,
    /// The sequence number of the request that waits there.
    seq: u64,
    /// Which claim it is; a request whose claim is no longer here was replaced.
    claim: u64,
}

/// The turn, held until it is dropped, also by a panic.
pub(crate) struct Turn<'a> {
    of: &'a FullSizeTurn,
}

impl FullSizeTurn {
    /// Waits until everybody who asked before has had the turn, and takes it. A thread that holds
    /// it must not ask again.
    pub(crate) fn take(&self) -> Turn<'_> {
        let mut queue = self.queue();
        let ticket = queue.ticket();
        while queue.serving != ticket {
            queue = self.wait(queue);
        }
        Turn { of: self }
    }

    /// [`Self::take`] for a request of the 1:1 view. `None`, at once, when a request with a higher
    /// `seq` waits already or comes while this one waits; the numbers rise from one request of the
    /// view to the next, whatever the frame.
    pub(crate) fn take_for_view(&self, seq: u64) -> Option<Turn<'_>> {
        let mut queue = self.queue();
        if queue.view.as_ref().is_some_and(|place| place.seq > seq) {
            return None;
        }
        let ticket = match queue.view.take() {
            Some(place) => place.ticket,
            None => queue.ticket(),
        };
        queue.claims += 1;
        let claim = queue.claims;
        queue.view = Some(Place { ticket, seq, claim });
        // The one that waited there answers now, not when its turn comes.
        self.passed.notify_all();
        loop {
            if queue.view.as_ref().is_none_or(|place| place.claim != claim) {
                return None;
            }
            if queue.serving == ticket {
                queue.view = None;
                return Some(Turn { of: self });
            }
            queue = self.wait(queue);
        }
    }

    fn wait<'a>(&self, queue: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.passed
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many places in the queue were given out so far (for tests): a caller is counted as soon
    /// as it waits, but not one that takes over the 1:1 view's place.
    #[cfg(test)]
    pub(crate) fn asked(&self) -> u64 {
        self.queue().next
    }

    /// True when nobody holds the turn or waits for it (for tests).
    #[cfg(test)]
    pub(crate) fn is_free(&self) -> bool {
        let queue = self.queue();
        queue.next == queue.serving
    }
}

impl Queue {
    /// A new ticket, behind everybody who has one.
    fn ticket(&mut self) -> u64 {
        let ticket = self.next;
        self.next += 1;
        ticket
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.of.queue().serving += 1;
        // Every waiter looks at its ticket; only the next one goes on.
        self.of.passed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    use super::*;
    use crate::services::testkit::wait_until;

    #[test]
    fn the_turn_goes_to_the_waiting_in_the_order_they_asked() {
        let turn = FullSizeTurn::default();
        let (served, order) = mpsc::channel();
        let first = turn.take();
        std::thread::scope(|scope| {
            for n in 0..8u64 {
                let (turn, served) = (&turn, served.clone());
                scope.spawn(move || {
                    let _held = turn.take();
                    served.send(n).unwrap();
                });
                // The next one is started only once this one is in the queue.
                wait_until(|| turn.asked() == n + 2);
            }
            drop(first);
        });
        drop(served);
        assert_eq!(order.iter().collect::<Vec<_>>(), (0..8).collect::<Vec<_>>());
        assert!(turn.is_free());
    }

    #[test]
    fn somebody_who_asks_again_waits_behind_those_already_waiting() {
        // What an export's loop does between two frames while a 1:1 request waits.
        let turn = FullSizeTurn::default();
        let other_ran = AtomicBool::new(false);
        let first = turn.take();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _held = turn.take();
                other_ran.store(true, Ordering::SeqCst);
            });
            wait_until(|| turn.asked() == 2);
            drop(first);
            let _again = turn.take();
            assert!(other_ran.load(Ordering::SeqCst));
        });
    }

    #[test]
    fn the_views_newest_request_takes_over_the_place_of_the_one_that_waits() {
        let turn = FullSizeTurn::default();
        let (served, order) = mpsc::channel();
        let first = turn.take();
        std::thread::scope(|scope| {
            let older = scope.spawn(|| turn.take_for_view(1).is_some());
            wait_until(|| turn.asked() == 2);
            // The export's next frame, behind the view.
            let export = served.clone();
            let queue = &turn;
            scope.spawn(move || {
                let _held = queue.take();
                export.send("frame").unwrap();
            });
            wait_until(|| turn.asked() == 3);
            let view = served.clone();
            let newer = scope.spawn(move || {
                let held = queue.take_for_view(2);
                view.send("view").unwrap();
                held.is_some()
            });
            // While the first still has the turn: the older one ends as soon as it is replaced.
            assert!(!older.join().unwrap());
            // One that comes late, with an older number, does not take the place back.
            assert!(turn.take_for_view(1).is_none());
            assert_eq!(turn.asked(), 3, "no place was added");
            drop(first);
            assert!(newer.join().unwrap());
        });
        drop(served);
        assert_eq!(order.iter().collect::<Vec<_>>(), ["view", "frame"]);
        assert!(turn.is_free());
        // The place was given back: the next visit's numbers start where they like.
        assert!(turn.take_for_view(1).is_some());
        assert!(turn.is_free());
    }

    #[test]
    fn a_panic_passes_the_turn_on() {
        let turn = FullSizeTurn::default();
        let panicked = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let _held = turn.take();
                    panic!("a render that panics");
                })
                .join()
                .is_err()
        });
        assert!(panicked);
        assert!(turn.is_free());
        drop(turn.take());
    }

    #[test]
    fn the_turn_is_never_held_twice_at_once() {
        let turn = FullSizeTurn::default();
        let busy = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..200 {
                        let _held = turn.take();
                        assert!(!busy.swap(true, Ordering::SeqCst), "two hold the turn");
                        std::thread::yield_now();
                        busy.store(false, Ordering::SeqCst);
                    }
                });
            }
        });
        assert!(turn.is_free());
    }
}

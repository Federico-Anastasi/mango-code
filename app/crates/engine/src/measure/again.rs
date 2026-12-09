//! The measure that starts by itself. With the sending of the measures on, the rows that became «to measure again» (a driver, a
//! card, an engine or a context changed) are measured again without a click, and their numbers go like any measure's. Without the
//! sending nothing starts: the rows wait and the user decides.
//!
//! It starts from an event, never from a timer that looks: the app began, the rows that are to be measured again changed, the sending
//! was turned on, or the manager's state changed (a request ended, a model loaded, the cards came back). After the last event the
//! engine must be quiet for a while (`QUIET`), then the decision is made once. A measure that started so gives the engine and the
//! cards to whoever asks for them (`Measurer::yielding`); its rows are tried once more, after a longer quiet, and then left to the
//! user.
//!
//! Each change is tried at most twice that way, and once if it fails or the user cancels it: then nothing starts again for it until the
//! conditions change again or the app starts again.

use super::{End, Inner, Measurer, Status};
use engine_cfg::measure::Again;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Weak;
use std::time::Duration;

/// How long the manager must have been unchanged before a measure starts by itself: long enough that nobody finds the model busy
/// right after an answer. Arbitrary.
pub(super) const QUIET: Duration = Duration::from_secs(60);
/// How many times longer the quiet is before the rows of a measure that gave way are tried once more. Arbitrary.
const AFTER_YIELDING: u32 = 10;

/// What the thread that decides remembers.
#[derive(Default)]
pub(super) struct Memory {
    /// The rows already tried, with the conditions they were tried to be taken under: the same row under the same conditions is not
    /// tried again, except once after giving way.
    attempted: Vec<Again>,
    /// The rows of the measure that started by itself and is under way.
    running: Vec<Again>,
    /// The rows whose measure already gave way once: tried once more, then not again.
    gave_way: Vec<Again>,
}

impl Memory {
    /// A measure that started by itself ended. If it gave way, its rows that had not given way before are to be tried once more.
    fn ended(&mut self, yielded: bool) {
        let running = std::mem::take(&mut self.running);
        if !yielded {
            return;
        }
        let again: Vec<Again> = running.into_iter().filter(|row| !self.gave_way.contains(row)).collect();
        self.attempted.retain(|a| !again.contains(a));
        self.gave_way.extend(again);
    }
}

/// The rows to measure again now: the ones that are to be measured again and that were not tried under these conditions already; none
/// unless the sending is on.
fn due(sending: bool, stale: &[Again], attempted: &[Again]) -> Vec<Again> {
    if !sending {
        return Vec::new();
    }
    stale.iter().filter(|row| !attempted.contains(row)).cloned().collect()
}

/// The thread that waits for the quiet and decides. It holds the measurer weakly: it ends when the measurer or the manager does.
pub(super) fn spawn(inner: Weak<Inner>, woken: Receiver<()>) {
    let Some(log) = inner.upgrade().map(|i| i.manager.clone()) else { return };
    let watch = move || {
        while woken.recv().is_ok() {
            loop {
                let Some(quiet) = inner.upgrade().map(|i| Measurer(i).quiet()) else { return };
                match woken.recv_timeout(quiet) {
                    Ok(()) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            let Some(inner) = inner.upgrade() else { return };
            Measurer(inner).start_if_due();
        }
    };
    if let Err(e) = std::thread::Builder::new().name("measure again".into()).spawn(watch) {
        log.log(serde_json::json!({ "event": "measure again", "error": format!("the thread did not start: {e}") }));
    }
}

impl Measurer {
    /// The sending of the measures was turned on, or anything else the decision depends on changed.
    pub fn consider_again(&self) {
        let _ = self.0.wake.send(());
    }

    /// How long the engine must be quiet before a measure starts by itself.
    pub fn set_quiet(&self, quiet: Duration) {
        self.0.quiet_ms.store(quiet.as_millis() as u64, Ordering::Relaxed);
    }

    /// The quiet before the next decision: the longer one only when every row due is one that gave way, so a new change waits the
    /// short one.
    fn quiet(&self) -> Duration {
        let quiet = Duration::from_millis(self.0.quiet_ms.load(Ordering::Relaxed));
        let memory = self.remembered();
        let rows = due(self.0.world.sending(), &self.summary().again, &memory.attempted);
        if !rows.is_empty() && rows.iter().all(|row| memory.gave_way.contains(row)) {
            quiet * AFTER_YIELDING
        } else {
            quiet
        }
    }

    fn remembered(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.0.remembered.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn start_if_due(&self) {
        // Nothing while a measure runs or the app closes: the memory belongs to the measure under way.
        if self.0.quitting.load(Ordering::SeqCst) || self.lock().status != Status::Idle {
            return;
        }
        let rows = due(self.0.world.sending(), &self.summary().again, &self.remembered().attempted);
        if rows.is_empty() {
            return;
        }
        // Remembered before it starts: a measure that ends at once must find them.
        {
            let mut memory = self.remembered();
            memory.attempted.extend(rows.iter().cloned());
            memory.running = rows.clone();
        }
        if let Err(refused) = self.start_again(&rows) {
            // Not now (the engine is in use, a model is loading): the next quiet tries again.
            let mut memory = self.remembered();
            memory.attempted.retain(|a| !rows.contains(a));
            if memory.running == rows {
                memory.running.clear();
            }
            self.0.manager.log(serde_json::json!({ "event": "measure again", "reason": refused.0 }));
        }
    }

    /// A measure ended: if it was the one that started by itself and gave way, its rows are tried once more later.
    pub(super) fn again_ended(&self, end: &End) {
        if !self.0.automatic.load(Ordering::SeqCst) {
            return;
        }
        self.remembered().ended(matches!(end, End::Yielded));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_cfg::measure::Conditions;
    use engine_cfg::Place;

    fn row(model: &str, context: u32) -> Again {
        Again {
            model: model.into(),
            place: Place { cards: vec!["Card 0".into()], threads: None },
            today: true,
            now: Conditions { cards: Vec::new(), engine: "engine".into(), context, args: Vec::new() },
        }
    }

    #[test]
    fn nothing_is_due_without_the_sending() {
        assert!(due(false, &[row("a", 4096)], &[]).is_empty());
    }

    #[test]
    fn nothing_is_due_without_rows_to_measure_again() {
        assert!(due(true, &[], &[]).is_empty());
    }

    #[test]
    fn the_rows_to_measure_again_are_due_with_the_sending_on() {
        assert_eq!(due(true, &[row("a", 4096), row("b", 4096)], &[]), vec![row("a", 4096), row("b", 4096)]);
    }

    #[test]
    fn a_row_tried_under_the_same_conditions_is_not_due_again_but_a_change_is() {
        let tried = [row("a", 4096)];
        assert!(due(true, &[row("a", 4096)], &tried).is_empty());
        assert_eq!(due(true, &[row("a", 8192)], &tried), vec![row("a", 8192)], "the conditions changed again");
        assert_eq!(due(true, &[row("a", 4096), row("b", 4096)], &tried), vec![row("b", 4096)], "only the row not tried");
    }

    #[test]
    fn a_row_that_gave_way_is_tried_once_more_and_then_left_to_the_user() {
        let stale = [row("a", 4096)];
        let mut memory = Memory { attempted: stale.to_vec(), running: stale.to_vec(), gave_way: Vec::new() };
        memory.ended(true);
        assert_eq!(due(true, &stale, &memory.attempted), stale.to_vec(), "after giving way the first time");
        memory.attempted.extend(stale.iter().cloned());
        memory.running = stale.to_vec();
        memory.ended(true);
        assert!(due(true, &stale, &memory.attempted).is_empty(), "after giving way the second time");
    }

    #[test]
    fn a_measure_that_ended_without_giving_way_is_not_tried_again() {
        let stale = [row("a", 4096)];
        let mut memory = Memory { attempted: stale.to_vec(), running: stale.to_vec(), gave_way: Vec::new() };
        memory.ended(false);
        assert!(due(true, &stale, &memory.attempted).is_empty());
        assert!(memory.running.is_empty());
    }
}

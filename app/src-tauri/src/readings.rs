//! The routes that read the computer (`/control/computer`, `/control/models`: hardware, disk, the verdict of every model) answer from
//! memory when they can. An answer is worked out in a thread, one at a time for each route, and a read waits for it only a little: on
//! a PC that is busy (a model loading on the cards, a saturated disk) the work can take longer than anyone should wait, and the last
//! answer is given meanwhile. The new one is announced when it comes (the catalog's revision), so whoever shows it reads again: nothing
//! waits for a time-out, and nothing is polled.

use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How long a read waits.
#[derive(Clone, Copy)]
pub struct Waits {
    /// For the answer that is being worked out again, when the last one can be given instead.
    pub renewal: Duration,
    /// For the first answer of a route, when there is none to give: the interface asks again after it.
    pub first: Duration,
    /// How long an answer is the latest one when the catalog did not change (what other programs hold on the cards does).
    pub fresh_for: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Waits { renewal: Duration::from_secs(2), first: Duration::from_secs(12), fresh_for: Duration::from_secs(2) }
    }
}

/// What a read ends with besides the answer.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    /// There is no answer yet and the work is taking long: it ends in the background and is announced.
    Slow,
    Failed(String),
}

#[derive(Default)]
struct Route {
    last: Option<(Value, u64, Instant)>,
    working: bool,
    error: Option<String>,
    /// A read was answered with an older answer, or none, while the new one was on its way: the new one is announced when it comes.
    told_old: bool,
}

#[derive(Default)]
struct Inner {
    routes: Mutex<BTreeMap<String, Route>>,
    done: Condvar,
    waits: Waits,
}

#[derive(Clone, Default)]
pub struct Readings(Arc<Inner>);

impl Readings {
    #[cfg(test)]
    fn with_waits(waits: Waits) -> Readings {
        Readings(Arc::new(Inner { waits, ..Inner::default() }))
    }

    /// The answer of `route` at `revision` of the catalog. `work` makes it (in a thread of its own), `revision_now` says what the
    /// catalog's revision is when the work starts, and `announce` tells whoever shows the answers that a new one came after a read gave
    /// an older one.
    pub fn read(
        &self,
        route: &str,
        revision: u64,
        work: impl Fn() -> Result<Value, String> + Send + 'static,
        revision_now: impl Fn() -> u64 + Send + 'static,
        announce: impl Fn() + Send + 'static,
    ) -> Result<Value, ReadError> {
        let inner = &self.0;
        let mut routes = inner.routes.lock().unwrap();
        let started = Instant::now();
        let mut work = Some((work, revision_now, announce));
        loop {
            let this = routes.entry(route.to_string()).or_default();
            if let Some((value, at_revision, at)) = &this.last {
                if *at_revision == revision && at.elapsed() < inner.waits.fresh_for {
                    return Ok(value.clone());
                }
            }
            if let Some(error) = this.error.take() {
                return Err(ReadError::Failed(error));
            }
            if !this.working {
                if let Some((work, revision_now, announce)) = work.take() {
                    this.working = true;
                    let (inner, route) = (inner.clone(), route.to_string());
                    std::thread::spawn(move || {
                        let at_revision = revision_now();
                        // A panic of the work is an error of this read: the route must not stay «working» for good.
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&work)).unwrap_or_else(|panic| {
                            let what = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
                            Err(format!("the read stopped: {}", what.unwrap_or_default()))
                        });
                        let mut routes = inner.routes.lock().unwrap();
                        let this = routes.entry(route).or_default();
                        this.working = false;
                        let changed = match result {
                            Ok(value) => {
                                let changed = this.last.as_ref().is_none_or(|(old, _, _)| *old != value);
                                this.last = Some((value, at_revision, Instant::now()));
                                changed
                            }
                            Err(e) => {
                                this.error = Some(e);
                                false
                            }
                        };
                        let tell = std::mem::take(&mut this.told_old) && changed;
                        inner.done.notify_all();
                        drop(routes);
                        if tell {
                            announce();
                        }
                    });
                }
            }
            let this = routes.entry(route.to_string()).or_default();
            let limit = if this.last.is_some() { inner.waits.renewal } else { inner.waits.first };
            let Some(left) = limit.checked_sub(started.elapsed()) else {
                this.told_old = true;
                return this.last.as_ref().map(|(value, _, _)| value.clone()).ok_or(ReadError::Slow);
            };
            routes = inner.done.wait_timeout(routes, left).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    const WAITS: Waits = Waits { renewal: Duration::from_millis(150), first: Duration::from_millis(400), fresh_for: Duration::from_secs(5) };

    fn slow(ms: u64, answer: u64) -> impl Fn() -> Result<Value, String> + Send + 'static {
        move || {
            std::thread::sleep(Duration::from_millis(ms));
            Ok(json!(answer))
        }
    }

    /// The work is done at the first read, which waits for it; a read while the answer is the latest one does no work.
    #[test]
    fn the_first_read_waits_for_the_work_and_the_next_one_does_not_repeat_it() {
        let readings = Readings::with_waits(WAITS);
        let runs = Arc::new(AtomicU64::new(0));
        let work = |runs: Arc<AtomicU64>| move || { runs.fetch_add(1, Ordering::SeqCst); Ok(json!(1)) };
        assert_eq!(readings.read("a", 1, work(runs.clone()), || 1, || {}), Ok(json!(1)));
        assert_eq!(readings.read("a", 1, work(runs.clone()), || 1, || {}), Ok(json!(1)));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    /// When the work takes longer than a read waits, the last answer is given, and the new one is announced once it comes.
    #[test]
    fn a_slow_renewal_gives_the_last_answer_and_announces_the_new_one() {
        let readings = Readings::with_waits(WAITS);
        assert_eq!(readings.read("a", 1, slow(0, 1), || 1, || {}), Ok(json!(1)));
        let announced = Arc::new(AtomicU64::new(0));
        let again = announced.clone();
        // the catalog changed: the answer is worked out again, slowly
        assert_eq!(readings.read("a", 2, slow(600, 2), || 2, move || { again.fetch_add(1, Ordering::SeqCst); }), Ok(json!(1)));
        assert_eq!(announced.load(Ordering::SeqCst), 0);
        std::thread::sleep(Duration::from_millis(900));
        assert_eq!(announced.load(Ordering::SeqCst), 1);
        assert_eq!(readings.read("a", 2, slow(0, 3), || 2, || {}), Ok(json!(2)));
    }

    /// A first answer that does not come in time says it is slow; it is announced when it comes, and the next read has it.
    #[test]
    fn a_first_answer_that_is_slow_says_so_and_is_announced() {
        let readings = Readings::with_waits(WAITS);
        let announced = Arc::new(AtomicU64::new(0));
        let again = announced.clone();
        assert_eq!(readings.read("a", 1, slow(900, 7), || 1, move || { again.fetch_add(1, Ordering::SeqCst); }), Err(ReadError::Slow));
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(announced.load(Ordering::SeqCst), 1);
        assert_eq!(readings.read("a", 1, slow(0, 8), || 1, || {}), Ok(json!(7)));
    }

    /// A new answer equal to the one given is not announced; a failure is told to the next read once.
    #[test]
    fn an_unchanged_answer_is_not_announced_and_a_failure_is_told_once() {
        let readings = Readings::with_waits(WAITS);
        assert_eq!(readings.read("a", 1, slow(0, 1), || 1, || {}), Ok(json!(1)));
        let announced = Arc::new(AtomicU64::new(0));
        let again = announced.clone();
        assert_eq!(readings.read("a", 2, slow(600, 1), || 2, move || { again.fetch_add(1, Ordering::SeqCst); }), Ok(json!(1)));
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(announced.load(Ordering::SeqCst), 0);

        let failing = Readings::with_waits(WAITS);
        assert_eq!(failing.read("a", 1, || Err("no".into()), || 1, || {}), Err(ReadError::Failed("no".into())));
        assert_eq!(failing.read("a", 1, slow(0, 4), || 1, || {}), Ok(json!(4)));
    }
}

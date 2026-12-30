//! How hard the program works: a cool and quiet laptop against a shorter wait.
//!
//! The results are the same at every speed. Only the rests between pieces of work differ, so a new choice takes
//! effect with the next piece and nothing has to be started again.

use crate::orphan;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Speed {
    Fast,
    #[default]
    Balanced,
    Cool,
}

const ALL: [(Speed, &str); 3] = [(Speed::Fast, "fast"), (Speed::Balanced, "balanced"), (Speed::Cool, "cool")];

/// How long to work before a rest. Much shorter than it takes a laptop to warm up, so its temperature stays even
/// and the fan does not speed up and slow down; much longer than it takes to stop and go on.
const WORK: Duration = Duration::from_millis(250);

/// A longer gap means that the program was waiting for something else and not working.
const LONGEST: Duration = Duration::from_secs(1);

/// The longest rest after an answer of the model. The clock may also have run while the computer slept.
const PAUSE: Duration = Duration::from_secs(120);

impl Speed {
    pub fn from_code(code: &str) -> Option<Self> {
        ALL.into_iter().find(|(_, c)| *c == code).map(|(speed, _)| speed)
    }

    pub fn code(self) -> &'static str {
        ALL.into_iter().find(|(speed, _)| *speed == self).map_or("", |(_, code)| code)
    }

    /// The rest that is due after this much work.
    fn rest(self, worked: Duration) -> Duration {
        let percent = match self {
            Self::Fast => 10,
            Self::Balanced => 33,
            Self::Cool => 120,
        };
        worked.min(PAUSE) * percent / 100
    }

    /// How long the model rests after an answer that took this long.
    pub fn pause(self, worked: Duration) -> Duration {
        self.rest(worked).min(PAUSE)
    }

    /// Threads of the model when it has to do without the graphics card. A change counts from its next start.
    pub fn model_threads(self) -> usize {
        threads(match self {
            Self::Fast => 8,
            Self::Balanced => 4,
            Self::Cool => 3,
        })
    }
}

/// One choice for the whole process, as heat belongs to the whole computer. Balanced until [`set`] is called.
static NOW: AtomicU8 = AtomicU8::new(Speed::Balanced as u8);

pub fn set(speed: Speed) {
    NOW.store(speed as u8, Ordering::Relaxed);
    orphan::calm_self(speed);
}

pub fn now() -> Speed {
    let n = NOW.load(Ordering::Relaxed);
    ALL.into_iter().map(|(speed, _)| speed).find(|s| *s as u8 == n).unwrap_or_default()
}

/// Threads for heavy work on the processor. The two threads of one core only heat it, so one thread per core at most.
pub fn threads(most: usize) -> usize {
    std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, most))
}

/// Spreads rests over a long piece of work.
pub struct Rest {
    since: Instant,
}

impl Default for Rest {
    fn default() -> Self {
        Self { since: Instant::now() }
    }
}

impl Rest {
    /// The rest that is due now, if any. After it, call [`Rest::over`].
    pub fn due(&self) -> Option<Duration> {
        let worked = self.since.elapsed().min(LONGEST);
        let rest = now().rest(worked);
        (worked >= WORK && !rest.is_zero()).then_some(rest)
    }

    pub fn over(&mut self) {
        self.since = Instant::now();
    }
}

/// For heavy work done in this process: call it before every small piece. Sleeps when a rest is due.
pub fn step() {
    thread_local! {
        static REST: RefCell<Rest> = RefCell::default();
    }
    REST.with_borrow_mut(|rest| {
        if let Some(time) = rest.due() {
            std::thread::sleep(time);
            rest.over();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_read_back_and_anything_else_is_refused() {
        for (speed, code) in ALL {
            assert_eq!((Speed::from_code(code), speed.code()), (Some(speed), code));
        }
        assert_eq!(Speed::from_code("Cool "), None);
        assert_eq!(Speed::default(), Speed::Balanced);
    }

    #[test]
    fn a_cooler_speed_rests_more_and_never_long() {
        let rest = |s: Speed| s.rest(WORK);
        assert!(!rest(Speed::Fast).is_zero(), "even the fastest one rests a little");
        assert!(rest(Speed::Fast) < rest(Speed::Balanced) && rest(Speed::Balanced) < rest(Speed::Cool));
        // Cancel is noticed between rests, so even the longest one is short.
        assert!(Speed::Cool.rest(LONGEST) < Duration::from_secs(2));
        // The computer slept in the middle of an answer.
        assert_eq!(Speed::Cool.pause(Duration::from_secs(36_000)), PAUSE);
        assert_eq!(Speed::Fast.pause(PAUSE), PAUSE / 10);
        assert!(Speed::Cool.model_threads() <= Speed::Balanced.model_threads());
        assert!(Speed::Balanced.model_threads() <= Speed::Fast.model_threads());
    }
}

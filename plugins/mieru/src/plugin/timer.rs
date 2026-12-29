//! Waiting, which the engine provides through WASI.

use std::pin::{Pin, pin};
use std::time::{Duration, Instant};

use futures_util::future::{Either, select};

mod bindings {
    wit_bindgen::generate!({
        // Only the one function this plugin needs from the interface.
        inline: "
            package karvon:mieru;

            package wasi:clocks@0.3.0 {
                interface types {
                    type duration = u64;
                }
                interface monotonic-clock {
                    use types.{duration};
                    wait-for: async func(how-long: duration);
                }
            }

            world timer {
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        ",
        world: "karvon:mieru/timer",
        generate_all,
    });
}

pub(super) async fn sleep(duration: Duration) {
    let nanoseconds = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
    bindings::wasi::clocks::monotonic_clock::wait_for(nanoseconds).await;
}

/// Returns `None` if `work` takes longer than `limit`, and stops it.
pub(super) async fn within<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    match select(pin!(work), pin!(sleep(limit))).await {
        Either::Left((result, _)) => Some(result),
        Either::Right(_) => None,
    }
}

type Timer = Pin<Box<dyn Future<Output = ()>>>;

/// A timer for a deadline that moves often. It may ring too early, but never too late.
#[derive(Default)]
pub(super) struct Alarm {
    ringing: Option<(Instant, Timer)>,
}

impl Alarm {
    /// Makes the alarm ring after `delay` at the latest, or not at all.
    pub(super) fn set(&mut self, delay: Option<Duration>) {
        let Some(delay) = delay else {
            self.ringing = None;
            return;
        };
        let at = Instant::now() + delay;
        // Starting a timer is a call into the engine, so an earlier one is kept.
        if self.ringing.as_ref().is_none_or(|(rings, _)| *rings > at) {
            self.ringing = Some((at, Box::pin(sleep(delay))));
        }
    }

    /// Waits for the alarm or for `event`, whichever comes first.
    pub(super) async fn or(&mut self, event: impl Future<Output = ()>) {
        let Some((_, timer)) = &mut self.ringing else {
            return event.await;
        };
        if let Either::Left(_) = select(timer, pin!(event)).await {
            self.ringing = None;
        }
    }
}

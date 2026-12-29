//! State that several tasks of one connection use.

use std::cell::{Cell, RefCell};
use std::future::poll_fn;
use std::task::{Poll, Waker};

/// A value whose changes other tasks can wait for. Plugins have only one thread.
#[derive(Debug)]
pub(super) struct Shared<T> {
    value: RefCell<T>,
    /// Counts the changes.
    version: Cell<u64>,
    waiting: RefCell<Vec<Waker>>,
}

impl<T> Shared<T> {
    pub(super) fn new(value: T) -> Self {
        Self {
            value: RefCell::new(value),
            version: Cell::new(0),
            waiting: RefCell::new(Vec::new()),
        }
    }

    /// Changes the value and lets all waiting tasks look at it again.
    pub(super) fn update<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
        let result = self.change_quietly(change);
        self.version.set(self.version.get().wrapping_add(1));
        for waker in self.waiting.take() {
            waker.wake();
        }
        result
    }

    /// Changes the value in a way that no other task waits for.
    pub(super) fn change_quietly<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
        change(&mut self.value.borrow_mut())
    }

    pub(super) fn look<R>(&self, look: impl FnOnce(&T) -> R) -> R {
        look(&self.value.borrow())
    }

    /// Waits for the next change after this call, even if it happens before the first poll.
    pub(super) fn changed(&self) -> impl Future<Output = ()> {
        let seen = self.version.get();
        self.until(move |_| (self.version.get() != seen).then_some(()))
    }

    /// Waits until `check` returns something. It may change the value, but others do not notice.
    pub(super) async fn until<R>(&self, mut check: impl FnMut(&mut T) -> Option<R>) -> R {
        poll_fn(|context| {
            if let Some(result) = check(&mut self.value.borrow_mut()) {
                return Poll::Ready(result);
            }
            let mut waiting = self.waiting.borrow_mut();
            if !waiting.iter().any(|w| w.will_wake(context.waker())) {
                waiting.push(context.waker().clone());
            }
            Poll::Pending
        })
        .await
    }
}

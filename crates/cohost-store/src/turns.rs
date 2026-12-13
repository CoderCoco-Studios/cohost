//! The order of the calls on one store handle (native-core CORE-BND-010). A call takes its turn where it is made and runs when every
//! turn taken before it has ended, so calls that overlap run one at a time in the order they were made, whichever thread each runs on.
//! A turn ends when it is dropped, run or not: a call that never ran (its job was thrown away) holds no later call back.

use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[derive(Default)]
struct State {
    /// The number the next turn gets.
    next: u64,
    /// The turn that may run now.
    serving: u64,
    /// The turns after `serving` that have ended already.
    ended: BTreeSet<u64>,
}

/// The line of one store handle's calls.
// @spec CORE-BND-010
#[derive(Default)]
pub struct Turns {
    state: Mutex<State>,
    moved: Condvar,
}

/// One call's place in the line. Dropping it ends the turn.
pub struct Turn {
    turns: Arc<Turns>,
    number: u64,
}

impl Turns {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The next place in the line. Take it on the thread that makes the call, at the moment the call is made.
    pub fn take(self: &Arc<Self>) -> Turn {
        let mut s = self.state();
        let number = s.next;
        s.next += 1;
        Turn {
            turns: self.clone(),
            number,
        }
    }
}

impl Turn {
    /// Waits until every turn taken before this one has ended.
    pub fn wait(&self) {
        let mut s = self.turns.state();
        while s.serving != self.number {
            s = self
                .turns
                .moved
                .wait(s)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut s = self.turns.state();
        s.ended.insert(self.number);
        while {
            let serving = s.serving;
            s.ended.remove(&serving)
        } {
            s.serving += 1;
        }
        self.turns.moved.notify_all();
    }
}

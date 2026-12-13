//! The order of the calls on one store handle (native-core CORE-BND-010).
use cohost_store::turns::Turns;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

// @spec CORE-BND-010
#[test]
fn calls_run_one_at_a_time_in_the_order_their_turns_were_taken_whichever_thread_runs_them() {
    let turns = Turns::new();
    let ran: Arc<Mutex<Vec<usize>>> = Arc::new(Mutex::new(Vec::new()));
    let running = Arc::new(Mutex::new(0_u32));
    // Every turn is taken here, in order, before any call runs; the threads start in the opposite order.
    let taken: Vec<_> = (0..16).map(|i| (i, turns.take())).collect();
    let mut threads = Vec::new();
    for (i, turn) in taken.into_iter().rev() {
        let (ran, running) = (ran.clone(), running.clone());
        threads.push(thread::spawn(move || {
            turn.wait();
            {
                let mut n = running.lock().unwrap();
                *n += 1;
                assert_eq!(*n, 1, "two calls ran at once");
            }
            thread::sleep(Duration::from_millis(2));
            ran.lock().unwrap().push(i);
            *running.lock().unwrap() -= 1;
        }));
        thread::sleep(Duration::from_millis(1));
    }
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(*ran.lock().unwrap(), (0..16).collect::<Vec<_>>());
}

// @spec CORE-BND-010
#[test]
fn a_later_call_waits_for_an_earlier_one_that_is_still_running() {
    let turns = Turns::new();
    let first = turns.take();
    let second = turns.take();
    let (tx, rx) = mpsc::channel();
    let t = thread::spawn(move || {
        second.wait();
        tx.send(()).unwrap();
    });
    first.wait();
    assert!(
        rx.recv_timeout(Duration::from_millis(100)).is_err(),
        "the second call ran while the first held its turn"
    );
    drop(first);
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    t.join().unwrap();
}

// @spec CORE-BND-010
#[test]
fn a_call_that_never_ran_holds_no_later_call_back() {
    let turns = Turns::new();
    let first = turns.take();
    let thrown_away = turns.take();
    let third = turns.take();
    // Ended before its turn came: the line passes over it when the first ends.
    drop(thrown_away);
    drop(first);
    third.wait();
    drop(third);
    turns.take().wait();
}

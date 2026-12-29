//! Integration tests for the asynchronous state machine.
//!
//! The whole file is compiled only when the `async` feature is enabled; with the
//! feature off it is empty and trivially "passes". The async runtime used to
//! drive the tests is `tokio` (a dev-dependency), but note that the library core
//! itself never depends on `tokio` — the machine only ever `.await`s.

#![cfg(feature = "async")]

use phantomata::asynchronous::{EventSource, MachineAsync, run};
use phantomata::{FSM, define_fsm_async};

#[derive(Debug)]
enum Event {
    Connect,
    Established,
    Data(u32),
    Disconnect,
}

struct Disconnected;
struct Connecting;
struct Connected;

#[derive(Default)]
struct Session {
    bytes: u32,
    connects: u32,
}

define_fsm_async!(Link = FSM<Event, Session>, {
    Disconnected => {
        Event::Connect => Connecting => async move |m, _| {
            // Simulate awaiting some I/O during the transition.
            tokio::task::yield_now().await;
            if let Some(s) = m.user_data.as_mut() { s.connects += 1; }
        },
    },
    Connecting => {
        Event::Established => Connected => async |_, _| {},
        Event::Disconnect => Disconnected => async |_, _| {},
    },
    Connected => {
        Event::Data(_) => Connected => async move |m, event| {
            tokio::task::yield_now().await;
            if let (Some(s), Event::Data(n)) = (m.user_data.as_mut(), event) {
                s.bytes += n;
            }
        },
        Event::Disconnect => Disconnected => async |_, _| {},
    },
});

#[tokio::test]
async fn async_transitions_advance_and_mutate_context() {
    let mut m = MachineAsync::from_state::<Disconnected>(Some(Session::default()));
    assert!(m.state_name().ends_with("Disconnected"));

    m.handle(Event::Connect).await;
    assert!(m.state_name().ends_with("Connecting"));
    assert_eq!(m.state(), Some(Link::Connecting));

    m.handle(Event::Established).await;
    assert!(m.state_name().ends_with("Connected"));

    m.handle(Event::Data(40)).await;
    m.handle(Event::Data(2)).await;
    assert_eq!(m.context().unwrap().bytes, 42);
    assert_eq!(m.context().unwrap().connects, 1);

    m.handle(Event::Disconnect).await;
    assert!(m.state_name().ends_with("Disconnected"));
}

#[tokio::test]
async fn unmatched_async_events_are_ignored() {
    let mut m = MachineAsync::from_state::<Disconnected>(Some(Session::default()));
    m.handle(Event::Data(5)).await; // no such transition while Disconnected
    m.handle(Event::Established).await;
    assert!(m.state_name().ends_with("Disconnected"));
    assert_eq!(m.context().unwrap().bytes, 0);
}

/// A simple [`EventSource`] that replays a queue of events once.
struct Queue(std::collections::VecDeque<Event>);

impl EventSource<Event> for Queue {
    async fn next(&mut self) -> Option<Event> {
        self.0.pop_front()
    }
}

#[tokio::test]
async fn run_drives_until_source_is_exhausted() {
    let queue = Queue(
        [
            Event::Connect,
            Event::Established,
            Event::Data(10),
            Event::Data(5),
        ]
        .into_iter()
        .collect(),
    );

    let machine = MachineAsync::from_state::<Disconnected>(Some(Session::default()));
    let machine = run(machine, queue).await;

    assert!(machine.state_name().ends_with("Connected"));
    assert_eq!(machine.context().unwrap().bytes, 15);
}

/// With the `send` feature (implied by the default `std`), the whole machine and
/// its driver are `Send`, so `run` can be `spawn`ed onto a multi-threaded
/// runtime. This test would fail to compile if the `Send` plumbing were wrong.
#[cfg(feature = "send")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn machine_is_send_and_spawnable() {
    let queue = Queue(
        [Event::Connect, Event::Established, Event::Data(7)]
            .into_iter()
            .collect(),
    );
    let machine = MachineAsync::from_state::<Disconnected>(Some(Session::default()));

    let handle = tokio::spawn(run(machine, queue));
    let machine = handle.await.unwrap();

    assert!(machine.state_name().ends_with("Connected"));
    assert_eq!(machine.context().unwrap().bytes, 7);
}

/// With the `tokio` feature, a `tokio::sync::mpsc::Receiver` is itself an
/// [`EventSource`], so it can be handed straight to `run`.
#[cfg(feature = "tokio")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tokio_channel_event_source() {
    let (tx, rx) = tokio::sync::mpsc::channel::<Event>(8);

    let machine = MachineAsync::from_state::<Disconnected>(Some(Session::default()));
    let driver = tokio::spawn(run(machine, rx));

    tx.send(Event::Connect).await.unwrap();
    tx.send(Event::Established).await.unwrap();
    tx.send(Event::Data(100)).await.unwrap();
    tx.send(Event::Data(23)).await.unwrap();
    drop(tx); // closing the channel makes `recv` return `None`, ending `run`.

    let machine = driver.await.unwrap();
    assert!(machine.state_name().ends_with("Connected"));
    assert_eq!(machine.context().unwrap().bytes, 123);
}

// ---------------------------------------------------------------------------
// Fallible async transitions: the async action returns a `Result` and the
// machine branches accordingly.
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum Probe {
    Check,
}

struct Start;
struct Good;
struct Bad;

define_fsm_async!(FSM<Probe, bool>, {
    Start => {
        Probe::Check => Good else Bad => async move |m, _| -> Result<(), ()> {
            tokio::task::yield_now().await;
            if m.user_data == Some(true) { Ok(()) } else { Err(()) }
        },
    },
    Good => {},
    Bad => {},
});

#[tokio::test]
async fn async_fallible_branches() {
    let mut ok = MachineAsync::from_state::<Start>(Some(true));
    ok.handle(Probe::Check).await;
    assert!(ok.state_name().ends_with("Good"));

    let mut bad = MachineAsync::from_state::<Start>(Some(false));
    bad.handle(Probe::Check).await;
    assert!(bad.state_name().ends_with("Bad"));
}

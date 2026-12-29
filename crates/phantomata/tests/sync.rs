//! Integration tests for the synchronous state machine.

use phantomata::fsm::{ErasedState, HandleEvent};
use phantomata::{FSM, Machine, define_fsm};

// A small "media player" machine used across several tests.
#[derive(Debug, PartialEq)]
enum Event {
    Play,
    Pause,
    Stop,
    /// Seek forward by the given number of seconds (payload carried in the event).
    Seek(u32),
}

struct Stopped;
struct Playing;
struct Paused;

#[derive(Default, Debug, PartialEq)]
struct Stats {
    plays: u32,
    position: u32,
}

define_fsm!(FSM<Event, Stats>, {
    Stopped => {
        Event::Play => Playing => |m, _| {
            if let Some(s) = m.user_data.as_mut() {
                s.plays += 1;
                s.position = 0;
            }
        },
    },
    Playing => {
        Event::Pause => Paused => |_, _| {},
        Event::Stop => Stopped => |m, _| {
            if let Some(s) = m.user_data.as_mut() { s.position = 0; }
        },
        // The event is delivered by value, so the transition can read its payload.
        Event::Seek(_) => Playing => |m, event| {
            if let (Some(s), Event::Seek(delta)) = (m.user_data.as_mut(), event) {
                s.position += delta;
            }
        },
    },
    Paused => {
        Event::Play => Playing => |_, _| {},
        Event::Stop => Stopped => |m, _| {
            if let Some(s) = m.user_data.as_mut() { s.position = 0; }
        },
    },
});

fn player() -> Machine<Event, Stats> {
    Machine::from_state::<Stopped>(Some(Stats::default()))
}

#[test]
fn happy_path_transitions() {
    let mut m = player();
    assert!(m.state_name().ends_with("Stopped"));

    m.handle(Event::Play);
    assert!(m.state_name().ends_with("Playing"));

    m.handle(Event::Pause);
    assert!(m.state_name().ends_with("Paused"));

    m.handle(Event::Play);
    assert!(m.state_name().ends_with("Playing"));

    m.handle(Event::Stop);
    assert!(m.state_name().ends_with("Stopped"));
}

#[test]
fn unmatched_events_are_ignored_and_preserve_state_and_context() {
    let mut m = player();

    // `Pause`/`Stop`/`Seek` are not defined for `Stopped`: nothing should change.
    m.handle(Event::Pause);
    m.handle(Event::Stop);
    m.handle(Event::Seek(10));

    assert!(m.state_name().ends_with("Stopped"));
    assert_eq!(m.context().unwrap().plays, 0);
    assert_eq!(m.context().unwrap().position, 0);
}

#[test]
fn actions_mutate_context() {
    let mut m = player();
    m.handle(Event::Play); // plays += 1
    m.handle(Event::Play); // ignored while Playing (no such transition)
    assert_eq!(m.context().unwrap().plays, 1);
}

#[test]
fn event_payload_is_consumed_by_action() {
    let mut m = player();
    m.handle(Event::Play);
    m.handle(Event::Seek(30));
    m.handle(Event::Seek(12));
    assert!(m.state_name().ends_with("Playing"));
    assert_eq!(m.context().unwrap().position, 42);
}

#[test]
fn stop_resets_position() {
    let mut m = player();
    m.handle(Event::Play);
    m.handle(Event::Seek(99));
    assert_eq!(m.context().unwrap().position, 99);
    m.handle(Event::Stop);
    assert_eq!(m.context().unwrap().position, 0);
}

#[test]
fn chaining_returns_self() {
    let mut m = player();
    m.handle(Event::Play)
        .handle(Event::Pause)
        .handle(Event::Play);
    assert!(m.state_name().ends_with("Playing"));
}

#[test]
fn context_mut_allows_external_edits() {
    let mut m = player();
    m.context_mut().unwrap().position = 7;
    assert_eq!(m.context().unwrap().position, 7);
}

#[test]
fn build_from_fsm_and_erase() {
    // Construct the erased state directly instead of via `Machine::from_state`.
    let erased = FSM::<Stopped, Event, Stats>::new(Some(Stats::default())).erase();
    let mut m = Machine::new(erased);
    m.handle(Event::Play);
    assert!(m.state_name().ends_with("Playing"));

    // And unwrap back out.
    let inner = m.into_inner();
    assert!(inner.state_name().ends_with("Playing"));
}

#[test]
fn drive_erased_state_directly_without_the_wrapper() {
    // The `Machine` wrapper is optional; you can call `handle_event` yourself.
    let mut state: Box<dyn ErasedState<Event, Stats>> =
        FSM::<Stopped, Event, Stats>::new(Some(Stats::default())).erase();

    for event in [Event::Play, Event::Seek(5), Event::Stop] {
        state = state.handle_event(event);
    }
    assert!(state.state_name().ends_with("Stopped"));
    assert_eq!(state.context().unwrap().plays, 1);
    assert_eq!(state.context().unwrap().position, 0);
}

// ---------------------------------------------------------------------------
// A hand-written `HandleEvent` implementation, to prove the macro is a
// convenience and not a requirement.
// ---------------------------------------------------------------------------

enum Signal {
    Flip,
}

struct On;
struct Off;

impl HandleEvent<Signal, ()> for FSM<On, Signal, ()> {
    fn handle_event(self: Box<Self>, event: Signal) -> Box<dyn ErasedState<Signal, ()>> {
        match event {
            Signal::Flip => self.transition::<Off>(),
        }
    }
}

impl HandleEvent<Signal, ()> for FSM<Off, Signal, ()> {
    fn handle_event(self: Box<Self>, event: Signal) -> Box<dyn ErasedState<Signal, ()>> {
        match event {
            Signal::Flip => self.transition::<On>(),
        }
    }
}

#[test]
fn hand_written_impl_works() {
    let mut m = Machine::<Signal, ()>::from_state::<Off>(None);
    m.handle(Signal::Flip);
    assert!(m.state_name().ends_with("On"));
    m.handle(Signal::Flip);
    assert!(m.state_name().ends_with("Off"));
}

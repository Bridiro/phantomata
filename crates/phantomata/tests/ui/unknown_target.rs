#![allow(unused)]

use phantomata::{define_fsm, FSM};

enum Event {
    Go,
}
struct A;

// `B` is never declared as a state block -> compile error.
define_fsm!(FSM<Event, ()>, {
    A => { Event::Go => B => |_, _| {} },
});

fn main() {}
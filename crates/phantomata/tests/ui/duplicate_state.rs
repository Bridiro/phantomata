#![allow(unused)]

use phantomata::{define_fsm, FSM};

enum Event {
    Go,
}
struct A;

// `A` is declared twice -> compile error.
define_fsm!(FSM<Event, ()>, {
    A => { Event::Go => A => |_, _| {} },
    A => { Event::Go => A => |_, _| {} },
});

fn main() {}
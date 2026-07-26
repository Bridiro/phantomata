#![allow(unused)]

use phantomata::{define_fsm, FSM};

enum Event {
    Go,
}
struct A;

// A diagram is requested but the machine has no name -> compile error.
define_fsm!(FSM<Event, ()>, {
    A => { Event::Go => A => |_, _| {} },
}, diagram = mermaid);

fn main() {}
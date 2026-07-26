//! Tests for the proc-macro front-end: fallible (result-branching) transitions
//! and diagram export.

use phantomata::{define_fsm, Machine, FSM};

// ---------------------------------------------------------------------------
// Fallible transitions: the action returns a `Result`, and the machine branches
// to the ok-state or the err-state.
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum Cmd {
    Connect,
}

struct Down;
struct Up;
struct Broken;

define_fsm!(FSM<Cmd, bool>, {
    Down => {
        // Context is "should the connection succeed?": Ok -> Up, Err -> Broken.
        Cmd::Connect => Up else Broken => |m, _| -> Result<(), ()> {
            if m.user_data == Some(true) { Ok(()) } else { Err(()) }
        },
    },
    Up => {},
    Broken => {},
});

#[test]
fn fallible_ok_branch() {
    let mut m = Machine::from_state::<Down>(Some(true));
    m.handle(Cmd::Connect);
    assert!(m.state_name().ends_with("Up"));
}

#[test]
fn fallible_err_branch() {
    let mut m = Machine::from_state::<Down>(Some(false));
    m.handle(Cmd::Connect);
    assert!(m.state_name().ends_with("Broken"));
}

// This machine only exists to exercise diagram generation, so its event is
// never actually constructed.
#[derive(Debug)]
#[allow(dead_code)]
enum Ev {
    Next,
}

struct Green;
struct Yellow;
struct Red;

define_fsm!(Traffic = FSM<Ev, ()>, {
    Green => { Ev::Next => Yellow => |_, _| {} },
    Yellow => { Ev::Next => Red => |_, _| {} },
    Red => { Ev::Next => Green => |_, _| {} },
}, diagram = [mermaid, dot], out = "target/fsm_diagram_test/traffic");

#[test]
fn diagram_marker_type_is_generated() {
    // The `Traffic` marker exists as a (zero-sized, uninhabited) type.
    fn assert_type<T>() {}
    assert_type::<Traffic>();
}

#[cfg(feature = "diagram")]
#[test]
fn diagram_files_are_written() {
    let base = concat!(env!("CARGO_MANIFEST_DIR"), "/target/fsm_diagram_test/traffic");

    let mermaid = std::fs::read_to_string(format!("{base}.mmd")).expect("mermaid file written");
    assert!(mermaid.contains("stateDiagram-v2"));
    assert!(mermaid.contains("Green --> Yellow : Next"));
    assert!(mermaid.contains("Yellow --> Red : Next"));
    assert!(mermaid.contains("Red --> Green : Next"));

    let dot = std::fs::read_to_string(format!("{base}.dot")).expect("dot file written");
    assert!(dot.contains("digraph fsm"));
    assert!(dot.contains("Green -> Yellow [label=\"Next\"];"));
}

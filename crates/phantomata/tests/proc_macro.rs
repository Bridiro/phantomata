//! Tests for the proc-macro front-end: fallible (result-branching) transitions
//! and diagram export.

use phantomata::{FSM, Machine, define_fsm};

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

#[derive(Debug)]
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
fn a_named_machine_tells_its_state() {
    let mut m = Machine::from_state::<Green>(None);
    for state in [
        Traffic::Green,
        Traffic::Yellow,
        Traffic::Red,
        Traffic::Green,
    ] {
        assert_eq!(m.state(), Some(state));
        m.handle(Ev::Next);
    }
}

mod other {
    pub struct Green;
}

define_fsm!(Other = FSM<Ev, ()>, {
    other::Green => {},
});

#[test]
fn the_enum_of_another_machine_does_not_match() {
    // Same name, event and context, but another type.
    let m: Machine<Ev, ()> = Machine::from_state::<Green>(None);
    assert_eq!(m.state::<Other>(), None);
    let m: Machine<Ev, ()> = Machine::from_state::<other::Green>(None);
    assert_eq!(m.state(), Some(Other::Green));
}

#[derive(Debug)]
#[allow(dead_code)]
enum Payload {
    Resume(Traffic),
}

struct Paused;
struct Running;

define_fsm!(Labels = FSM<Payload, ()>, {
    Paused => { Payload::Resume(Traffic::Red) => Running => |_, _| {} },
    Running => {},
}, diagram = mermaid, out = "target/fsm_diagram_test/labels");

#[cfg(feature = "diagram")]
#[test]
fn a_label_leaves_out_the_payload() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/target/fsm_diagram_test/labels.mmd"
    );
    let mermaid = std::fs::read_to_string(path).expect("mermaid file written");
    assert!(
        mermaid.contains("Paused --> Running : Resume\n"),
        "{mermaid}"
    );
}

#[cfg(feature = "diagram")]
#[test]
fn diagram_files_are_written() {
    let base = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/target/fsm_diagram_test/traffic"
    );

    let mermaid = std::fs::read_to_string(format!("{base}.mmd")).expect("mermaid file written");
    assert!(mermaid.contains("stateDiagram-v2"));
    assert!(mermaid.contains("Green --> Yellow : Next"));
    assert!(mermaid.contains("Yellow --> Red : Next"));
    assert!(mermaid.contains("Red --> Green : Next"));

    let dot = std::fs::read_to_string(format!("{base}.dot")).expect("dot file written");
    assert!(dot.contains("digraph fsm"));
    assert!(dot.contains("Green -> Yellow [label=\"Next\"];"));
}

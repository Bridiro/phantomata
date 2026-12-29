# phantomata

A flexible, **type-state** finite state machine for Rust that is **`no_std`/embedded
friendly** and **async-ready** — full flexibility and compile-time safety at the
same time.

## Why type-state?

Each state is a zero-sized marker type, and the machine's *current state lives in
the type*: `FSM<Locked, _, _>` and `FSM<Unlocked, _, _>` are different types. A
transition written for one state simply cannot run in another, so **illegal
transitions fail to compile** — and a `=> NextState` target that has no handler
is a compile error too, so typos are caught by the type checker.

Because the type changes on every step, the machine is stored *type-erased* as a
`Box<dyn ErasedState>`, which lets a single loop drive it. You describe the whole
transition table with the `define_fsm!` macro; the `Machine` wrapper gives you an
ergonomic `handle(event)` API on top.

## Quick start

```rust
use phantomata::{define_fsm, FSM, Machine};

enum Event { Coin, Push }

struct Locked;
struct Unlocked;

#[derive(Default)]
struct Counters { coins: u32, pushes: u32 }

define_fsm!(FSM<Event, Counters>, {
    Locked => {
        Event::Coin => Unlocked => |m, _| {
            if let Some(c) = m.user_data.as_mut() { c.coins += 1; }
        },
        Event::Push => Locked => |_, _| {},
    },
    Unlocked => {
        Event::Push => Locked => |m, _| {
            if let Some(c) = m.user_data.as_mut() { c.pushes += 1; }
        },
        Event::Coin => Unlocked => |_, _| {},
    },
});

let mut turnstile = Machine::from_state::<Locked>(Some(Counters::default()));
turnstile.handle(Event::Push); // ignored, still locked
turnstile.handle(Event::Coin); // -> Unlocked
turnstile.handle(Event::Push); // -> Locked

assert!(turnstile.state_name().ends_with("Locked"));
assert_eq!(turnstile.context().unwrap().coins, 1);
```

* A transition `ACTION` is a closure `|machine, event| { .. }`. It receives
  `&mut FSM<ThisState, E, U>` and the **event by value**, so it can mutate the
  context or consume the event's payload.
* `PATTERN`s are used only to select the arm — prefer non-binding forms
  (`Event::Coin`, `Event::Move(_)`); destructure inside the action instead.
* Any event that matches no pattern leaves the machine unchanged; no catch-all
  arm needed.

## Which state?

Give the machine a name and the macro also generates an enum with its states,
which `Machine::state` returns. It is a plain `Copy` value to `match` on, compare,
or send to other tasks:

```rust,ignore
define_fsm!(Turnstile = FSM<Event, Counters>, { /* Locked, Unlocked */ });

match turnstile.state() {
    Some(Turnstile::Locked) => show("insert a coin"),
    Some(Turnstile::Unlocked) => show("push"),
    None => {} // the enum of another machine
}
```

## Async

Enable the `async` feature and use `define_fsm_async!`. Actions become **async
closures**, so a transition can `.await` (read a sensor, hit the network, wait on
a timer). The driver is executor-agnostic — it only ever `.await`s.

```rust,ignore
use phantomata::{define_fsm_async, FSM};
use phantomata::asynchronous::{run, EventSource, MachineAsync};

define_fsm_async!(FSM<Event, Session>, {
    Disconnected => {
        Event::Connect => Connected => async move |m, _| {
            // ... await some I/O ...
            if let Some(s) = m.user_data.as_mut() { s.connects += 1; }
        },
    },
    Connected => {
        Event::Disconnect => Disconnected => async |_, _| {},
    },
});

// Drive it from any `EventSource` (a channel, a queue, an interrupt-backed FIFO…):
let machine = MachineAsync::from_state::<Disconnected>(Some(Session::default()));
let machine = run(machine, my_event_source).await;
```

With the `tokio` feature, a `tokio::sync::mpsc::Receiver` is itself an
`EventSource`, so you can write `run(machine, rx).await`.

## Fallible transitions

A transition whose action returns a `Result` can branch to a different state on
success and on failure — ideal for hardware/IO steps that can fail:

```rust,ignore
define_fsm!(FSM<Cmd, Config>, {
    Idle => {
        // Ok -> Connected, Err -> Faulted
        Cmd::Connect => Connected else Faulted => |m, _| -> Result<(), Error> {
            open_socket(m.user_data.as_ref().unwrap())
        },
    },
    Connected => { /* ... */ },
    Faulted   => { /* ... */ },
});
```

## Diagrams & validation

The DSL is backed by a procedural macro, so it can check your machine and draw it
at **compile time** (the macro crate is a host-only build dependency — it never
reaches your embedded binary).

Name the machine and ask for a diagram:

```rust,ignore
define_fsm!(Turnstile = FSM<Event, Counters>, {
    Locked   => { Event::Coin => Unlocked => |_, _| {} },
    Unlocked => { Event::Push => Locked   => |_, _| {} },
}, diagram = [mermaid, dot], out = "docs/turnstile");
```

* The rendered Mermaid/DOT is attached as a rustdoc doc-comment on the generated
  `pub enum Turnstile` (see [Which state?](#which-state)) — **no runtime
  footprint**.
* With the `diagram` feature enabled, `docs/turnstile.mmd` and `docs/turnstile.dot`
  are also written to disk (kept off by default so ordinary builds never touch the
  source tree). Mermaid renders natively on GitHub.

Validation runs on every build and reports, with precise spans: transition targets
that have no state block, duplicate state blocks, and duplicate patterns.

## Feature flags

| feature   | default | effect |
|-----------|:-------:|--------|
| `std`     | ✓       | Enables the standard library and (for convenience) `send`. |
| `send`    | via `std` | Requires `Send` on states/events/context; makes machines spawnable on multi-threaded executors (e.g. the default `tokio` runtime). Turn **off** for single-core embedded executors that use non-`Send` peripherals. |
| `async`   |         | Async transitions: `define_fsm_async!`, `MachineAsync`, `run`, `EventSource`. |
| `log`     |         | Emits a `log::trace!` line on every transition. |
| `tokio`   |         | An `EventSource` impl for `tokio::sync::mpsc::Receiver`. Implies `async`, `std`, `send`. |
| `diagram` |         | Write configured `out = "..."` diagram files to disk at compile time. (The rustdoc diagram is emitted regardless.) |

## Embedded / `no_std`

```toml
phantomata = { version = "0.1", default-features = false, features = ["async"] }
```

The crate is `#![no_std]` but **requires an allocator** — the type-erasure at its
heart (`Box<dyn ErasedState>`) needs a heap. Provide a global allocator (for
example [`embedded-alloc`](https://crates.io/crates/embedded-alloc)) in your
binary. It builds for bare-metal targets such as `thumbv6m-none-eabi`,
`thumbv7em-none-eabihf` and `riscv32imac-unknown-none-elf`. Leaving `send` off
(the default once `std` is off) lets non-`Send` peripherals live inside states,
which is what single-core executors such as [embassy](https://embassy.dev) want.

## License

Licensed under the MIT license.

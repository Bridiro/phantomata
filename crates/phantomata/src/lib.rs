//! A flexible, type-state finite state machine that is **`no_std`/embedded
//! friendly** and **async-ready**.
//!
//! # Design in one paragraph
//!
//! Each state is a zero-sized marker type. The machine's *current state lives in
//! the type* — [`FSM<Locked, _, _>`](FSM) and [`FSM<Unlocked, _, _>`](FSM) are
//! different types — so a transition written for one state cannot run in another,
//! and illegal transitions fail to compile. Because the type changes on every
//! step, the machine is stored *type-erased* as a
//! [`Box<dyn ErasedState>`](ErasedState), which lets a single loop drive it. You
//! describe the whole transition table with the [`define_fsm!`] macro; the
//! [`Machine`] wrapper hands you an ergonomic `handle(event)` API on top.
//!
//! # Feature flags
//!
//! | feature   | default | effect |
//! |-----------|:-------:|--------|
//! | `std`     | ✓       | Enables the standard library and (for convenience) `send`. |
//! | `send`    | via `std` | Requires `Send` on states/events/context; makes machines spawnable on multi-threaded executors. Turn it **off** for single-core embedded executors that use non-`Send` peripherals. |
//! | `async`   |         | Async transitions: `define_fsm_async!`, `MachineAsync`, `run`, `EventSource` (in the `asynchronous` module). |
//! | `log`     |         | Emits a `log::trace!` line on every transition. |
//! | `tokio`   |         | An `EventSource` impl for `tokio::sync::mpsc::Receiver`. Implies `async`, `std`, `send`. |
//! | `diagram` |         | Write configured `out = "..."` [`define_fsm!`] diagrams to disk at compile time. |
//!
//! ## Using it on a microcontroller
//!
//! Disable the defaults and (usually) enable `async`:
//!
//! ```toml
//! phantomata = { version = "0.1", default-features = false, features = ["async"] }
//! ```
//!
//! The crate is `#![no_std]` but **requires an allocator**: the type-erasure at
//! its heart (`Box<dyn ErasedState>`) needs a heap. Provide a global allocator
//! (e.g. [`embedded-alloc`](https://crates.io/crates/embedded-alloc)) in your
//! binary. Leaving `send` off (the default once `std` is off) lets non-`Send`
//! peripherals live inside states, which is what single-core executors such as
//! embassy want.
//!
//! # Example: a turnstile
//!
//! ```
//! use phantomata::{define_fsm, FSM, Machine};
//!
//! // Events the machine reacts to.
//! enum Event {
//!     /// A coin was inserted.
//!     Coin,
//!     /// Someone pushed the arm.
//!     Push,
//! }
//!
//! // State marker types (zero-sized).
//! struct Locked;
//! struct Unlocked;
//!
//! // Context carried across every transition.
//! #[derive(Default)]
//! struct Counters {
//!     coins: u32,
//!     pushes: u32,
//! }
//!
//! define_fsm!(FSM<Event, Counters>, {
//!     // While `Locked`:
//!     Locked => {
//!         // A coin unlocks the turnstile and is counted.
//!         Event::Coin => Unlocked => |m, _event| {
//!             if let Some(c) = m.user_data.as_mut() { c.coins += 1; }
//!         },
//!         // Pushing while locked does nothing (stay `Locked`).
//!         Event::Push => Locked => |_, _| {},
//!     },
//!     // While `Unlocked`:
//!     Unlocked => {
//!         // Pushing goes through and re-locks the turnstile.
//!         Event::Push => Locked => |m, _event| {
//!             if let Some(c) = m.user_data.as_mut() { c.pushes += 1; }
//!         },
//!         // An extra coin is simply absorbed.
//!         Event::Coin => Unlocked => |_, _| {},
//!     },
//! });
//!
//! let mut turnstile = Machine::from_state::<Locked>(Some(Counters::default()));
//!
//! turnstile.handle(Event::Push); // ignored, still locked
//! turnstile.handle(Event::Coin); // -> Unlocked
//! turnstile.handle(Event::Push); // -> Locked
//!
//! assert!(turnstile.state_name().ends_with("Locked"));
//! assert_eq!(turnstile.context().unwrap().coins, 1);
//! assert_eq!(turnstile.context().unwrap().pushes, 1);
//! ```

#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![allow(clippy::upper_case_acronyms)]

/// Internal re-export so the macros can name `Box` without the caller having to
/// `extern crate alloc` or import anything. Also brings `alloc` into scope for
/// this crate's own `#![no_std]` build.
#[doc(hidden)]
pub extern crate alloc;

pub mod fsm;

#[cfg(feature = "async")]
#[cfg_attr(docsrs, doc(cfg(feature = "async")))]
pub mod asynchronous;

pub use fsm::{ErasedState, HandleEvent, Machine, MaybeSend, StateEnum, FSM};

/// Declares the synchronous transition table for a state machine.
///
/// # Syntax
///
/// ```text
/// define_fsm!( [Name =] FSM<EventType, ContextType>, {
///     StateA => {
///         PATTERN => NextState              => ACTION,   // infallible
///         PATTERN => OkState else ErrState  => ACTION,   // fallible (see below)
///     },
///     StateB => { /* terminal states may have an empty block */ },
/// } [, diagram = mermaid | dot | [mermaid, dot] ] [, out = "docs/name"] );
/// ```
///
/// * `Name` is an optional machine name. With it the macro also generates
///   `pub enum Name`, with one variant per state, which [`Machine::state`]
///   returns. A diagram requires it; otherwise you can omit it and write
///   `FSM<Event, Context>` directly.
/// * `EventType` / `ContextType` are the `E` and `U` type parameters of
///   [`FSM`].
/// * `StateA`, `NextState`, … are the zero-sized state marker types. **Every**
///   state used as a target must have its own `=> { .. }` block (an empty block
///   for terminal states); a missing one is a compile error with a clear message.
/// * `PATTERN` is a `match` pattern used **only to select the arm**. Prefer
///   non-binding forms (`Event::Coin`, `Event::Move(_)`): the event is handed to
///   the action by value, so destructure it there.
/// * `ACTION` is a closure `|machine, event| { .. }` run *before* the transition
///   takes effect, receiving `&mut FSM<ThisState, E, U>` and the event **by
///   value**.
///
/// Any event matching no pattern leaves the machine unchanged — no catch-all
/// needed.
///
/// # Fallible transitions
///
/// Writing `=> OkState else ErrState =>` makes the action return a
/// [`Result`]: `Ok(_)` routes to `OkState`, `Err(_)` to `ErrState`. This is ideal
/// for hardware/IO transitions that can fail.
///
/// ```
/// use phantomata::{define_fsm, FSM, Machine};
///
/// enum Event { Validate }
/// struct Idle;
/// struct Active;
/// struct Faulted;
///
/// define_fsm!(FSM<Event, i32>, {
///     Idle => {
///         Event::Validate => Active else Faulted => |m, _| -> Result<(), ()> {
///             match m.user_data { Some(n) if n >= 0 => Ok(()), _ => Err(()) }
///         },
///     },
///     Active => {},
///     Faulted => {},
/// });
///
/// let mut ok = Machine::from_state::<Idle>(Some(1));
/// ok.handle(Event::Validate);
/// assert!(ok.state_name().ends_with("Active"));
///
/// let mut bad = Machine::from_state::<Idle>(Some(-1));
/// bad.handle(Event::Validate);
/// assert!(bad.state_name().ends_with("Faulted"));
/// ```
///
/// # Diagrams & validation
///
/// Adding `, diagram = mermaid` (or `dot`, or `[mermaid, dot]`) requires a `Name`
/// and attaches the rendered diagram as a rustdoc doc-comment on a generated
/// `pub enum Name {}` — with **zero runtime footprint**. Adding `, out =
/// "docs/name"` additionally writes `docs/name.mmd` / `docs/name.dot` to disk at
/// compile time, but only when the crate's `diagram` feature is enabled (so
/// ordinary builds never touch the source tree). The macro also validates the
/// table at compile time (unknown targets, duplicate states, duplicate patterns).
///
/// # Basic example
///
/// ```
/// use phantomata::{define_fsm, FSM, Machine};
///
/// enum Event { Start, Payload(u32), Stop }
/// struct Idle;
/// struct Running;
///
/// define_fsm!(FSM<Event, u32>, {
///     Idle => {
///         Event::Start => Running => |_, _| {},
///     },
///     Running => {
///         Event::Payload(_) => Running => |m, event| {
///             if let (Some(total), Event::Payload(n)) = (m.user_data.as_mut(), event) {
///                 *total += n;
///             }
///         },
///         Event::Stop => Idle => |_, _| {},
///     },
/// });
///
/// let mut m = Machine::from_state::<Idle>(Some(0));
/// m.handle(Event::Start);
/// m.handle(Event::Payload(20));
/// m.handle(Event::Payload(22));
/// assert_eq!(*m.context().unwrap(), 42);
/// m.handle(Event::Stop);
/// assert!(m.state_name().ends_with("Idle"));
/// ```
pub use phantomata_macros::define_fsm;

/// Declares the **asynchronous** transition table for a state machine.
///
/// Requires the `async` feature. The async twin of [`define_fsm!`]: every
/// `ACTION` is an **async closure** (`async move |machine, event| { .. }`) whose
/// future is awaited before the transition takes effect. Fallible transitions
/// (`=> Ok else Err =>`) work identically, with the action returning a `Result`.
///
/// See [`define_fsm!`] for the full syntax, diagram and validation behaviour, and
/// [`asynchronous`] for the driver
/// ([`run`](crate::asynchronous::run) /
/// [`EventSource`](crate::asynchronous::EventSource)).
///
/// # Example
///
/// ```
/// # #[cfg(feature = "async")] {
/// # async fn demo() {
/// use phantomata::{define_fsm_async, FSM};
/// use phantomata::asynchronous::MachineAsync;
///
/// enum Event { Open, Close }
/// struct Closed;
/// struct Open;
///
/// define_fsm_async!(FSM<Event, u32>, {
///     Closed => {
///         Event::Open => Open => async move |m, _| {
///             if let Some(c) = m.user_data.as_mut() { *c += 1; }
///         },
///     },
///     Open => {
///         Event::Close => Closed => async |_, _| {},
///     },
/// });
///
/// let mut door = MachineAsync::from_state::<Closed>(Some(0));
/// door.handle(Event::Open).await;
/// door.handle(Event::Close).await;
/// assert_eq!(*door.context().unwrap(), 1);
/// # }
/// # }
/// ```
#[cfg(feature = "async")]
#[cfg_attr(docsrs, doc(cfg(feature = "async")))]
pub use phantomata_macros::define_fsm_async;

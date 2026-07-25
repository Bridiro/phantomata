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
//! | `async`   |         | Async transitions: [`define_fsm_async!`], [`MachineAsync`](asynchronous::MachineAsync), [`run`](asynchronous::run), [`EventSource`](asynchronous::EventSource). |
//! | `log`     |         | Emits a `log::trace!` line on every transition. |
//! | `tokio`   |         | An [`EventSource`](asynchronous::EventSource) impl for `tokio::sync::mpsc::Receiver`. Implies `async`, `std`, `send`. |
//!
//! ## Using it on a microcontroller
//!
//! Disable the defaults and (usually) enable `async`:
//!
//! ```toml
//! fsm-rs = { version = "0.1", default-features = false, features = ["async"] }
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
//! use fsm_rs::{define_fsm, FSM, Machine};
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
pub mod asynchronous;

pub use fsm::{ErasedState, HandleEvent, Machine, MaybeSend, FSM};

// -----------------------------------------------------------------------------
// Macros.
// -----------------------------------------------------------------------------

/// Declares the synchronous transition table for a state machine.
///
/// # Syntax
///
/// ```text
/// define_fsm!(FSM<EventType, ContextType>, {
///     StateA => {
///         PATTERN => NextState => ACTION,
///         PATTERN => NextState => ACTION,
///     },
///     StateB => {
///         PATTERN => NextState => ACTION,
///     },
/// });
/// ```
///
/// * `EventType` / `ContextType` are the `E` and `U` type parameters of
///   [`FSM`](crate::FSM).
/// * `StateA`, `NextState`, … are the zero-sized state marker types.
/// * `PATTERN` is an ordinary `match` pattern used **only to select the arm**.
///   Prefer non-binding forms (`Event::Coin`, `Event::Move(_)`,
///   `Event::Key { .. }`): the event itself is handed to the action, so binding
///   in the pattern is both unnecessary and — because it would move data out of
///   the event before the action receives it — a compile error.
/// * `ACTION` is a closure `|machine, event| { .. }` run *before* the transition
///   takes effect. It receives `&mut FSM<ThisState, E, U>` and the event **by
///   value** (so it may inspect or move the event's payload), and its return
///   value is ignored.
///
/// Any event that matches no pattern in a state leaves the machine unchanged, so
/// you do not need to write a catch-all arm.
///
/// # Safety of transitions
///
/// A `=> NextState` target that has no transition table of its own fails to
/// compile, so misspelled or forgotten states are caught by the type checker.
///
/// # Example
///
/// ```
/// use fsm_rs::{define_fsm, FSM, Machine};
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
///         // The event is available by value, so we can read its payload.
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
#[macro_export]
macro_rules! define_fsm {
    (
        $struct:ident<$event:ty, $user:ty>, {
            $(
                $state:ty => {
                    $(
                        $pattern:pat => $next:ty => $action:expr
                    ),* $(,)?
                }
            ),* $(,)?
        }
    ) => {
        $(
            impl $crate::fsm::HandleEvent<$event, $user> for $struct<$state, $event, $user> {
                #[allow(unreachable_patterns)]
                fn handle_event(
                    mut self: $crate::alloc::boxed::Box<Self>,
                    event: $event,
                ) -> $crate::alloc::boxed::Box<dyn $crate::fsm::ErasedState<$event, $user>> {
                    match event {
                        $(
                            $pattern => {
                                $crate::fsm::__trace_transition(
                                    ::core::stringify!($state),
                                    ::core::stringify!($next),
                                );
                                $crate::fsm::__apply_action::<$state, $event, $user, _, _>(
                                    $action,
                                    &mut *self,
                                    event,
                                );
                                (*self).transition::<$next>()
                            }
                        )*
                        _ => {
                            $crate::fsm::__trace_ignored(::core::stringify!($state));
                            let __erased: $crate::alloc::boxed::Box<
                                dyn $crate::fsm::ErasedState<$event, $user>,
                            > = self;
                            __erased
                        }
                    }
                }
            }
        )*
    };
}

/// Declares the **asynchronous** transition table for a state machine.
///
/// Requires the `async` feature. This is the async twin of [`define_fsm!`]; the
/// only difference is that each `ACTION` is an **async closure**
/// (`async move |machine, event| { .. }`) whose future is awaited before the
/// transition takes effect.
///
/// See [`define_fsm!`] for the full description of the syntax and the
/// compile-time guarantees, and [`asynchronous`](crate::asynchronous) for the
/// driver ([`run`](crate::asynchronous::run) /
/// [`EventSource`](crate::asynchronous::EventSource)).
///
/// # Example
///
/// ```
/// # #[cfg(feature = "async")] {
/// # async fn demo() {
/// use fsm_rs::{define_fsm_async, FSM};
/// use fsm_rs::asynchronous::MachineAsync;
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
#[macro_export]
macro_rules! define_fsm_async {
    (
        $struct:ident<$event:ty, $user:ty>, {
            $(
                $state:ty => {
                    $(
                        $pattern:pat => $next:ty => $action:expr
                    ),* $(,)?
                }
            ),* $(,)?
        }
    ) => {
        $(
            impl $crate::asynchronous::HandleEventAsync<$event, $user>
                for $struct<$state, $event, $user>
            {
                fn handle_event(
                    mut self: $crate::alloc::boxed::Box<Self>,
                    event: $event,
                ) -> $crate::asynchronous::StateFuture<$event, $user> {
                    $crate::alloc::boxed::Box::pin(async move {
                        #[allow(unreachable_patterns)]
                        match event {
                            $(
                                $pattern => {
                                    $crate::fsm::__trace_transition(
                                        ::core::stringify!($state),
                                        ::core::stringify!($next),
                                    );
                                    $crate::asynchronous::__apply_action::<
                                        $state, $event, $user, _,
                                    >($action, &mut *self, event)
                                    .await;
                                    (*self).transition_async::<$next>()
                                }
                            )*
                            _ => {
                                $crate::fsm::__trace_ignored(::core::stringify!($state));
                                let __erased: $crate::alloc::boxed::Box<
                                    dyn $crate::asynchronous::ErasedStateAsync<$event, $user>,
                                > = self;
                                __erased
                            }
                        }
                    })
                }
            }
        )*
    };
}

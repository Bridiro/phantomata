//! Synchronous core of the state machine.
//!
//! This module defines the central [`FSM`] value, the [`HandleEvent`] trait that
//! per-state transition tables implement (usually through the
//! [`define_fsm!`](crate::define_fsm) macro), the type-erased [`ErasedState`]
//! trait object used to store "a machine in *some* state", and the ergonomic
//! [`Machine`] driver.
//!
//! See the [crate-level documentation](crate) for a worked example.

use core::any::{TypeId, type_name};
use core::marker::PhantomData;

use alloc::boxed::Box;

/// Marker trait used to make the `Send` requirement optional.
///
/// * With the `send` feature enabled (the default, because `std` enables it),
///   `MaybeSend` is a blanket alias for [`Send`]. Every state, event and context
///   must therefore be `Send`, and the resulting [`ErasedState`] trait objects
///   are `Send` too — exactly what a multi-threaded executor such as the default
///   `tokio` runtime needs in order to `spawn` a machine.
/// * With the `send` feature disabled (typical for single-core embedded
///   executors like embassy), `MaybeSend` is implemented for *every* type and
///   adds no constraint, so non-`Send` peripherals can live inside a state.
///
/// You normally never mention this trait yourself; it appears only in the
/// bounds of the generated code.
#[cfg(feature = "send")]
pub trait MaybeSend: Send {}
#[cfg(feature = "send")]
impl<T: Send + ?Sized> MaybeSend for T {}

/// Marker trait used to make the `Send` requirement optional.
///
/// See the [`send`-enabled definition](MaybeSend) for details. In this build the
/// `send` feature is disabled, so `MaybeSend` is implemented for every type and
/// imposes no bound.
#[cfg(not(feature = "send"))]
pub trait MaybeSend {}
#[cfg(not(feature = "send"))]
impl<T: ?Sized> MaybeSend for T {}

/// A finite state machine parameterised by its current state, event type and
/// context.
///
/// * `S` — a zero-sized *marker* type identifying the current state (e.g. a
///   `struct Locked;`). It only ever appears as a type parameter; no value of
///   `S` is stored.
/// * `E` — the event type the machine reacts to, usually an `enum`.
/// * `U` — the *context* (user data) carried unchanged across every transition.
///
/// The current state lives in the **type**, which is what makes the design a
/// *type-state* machine: a handler written for `FSM<Locked, _, _>` simply cannot
/// be called while the machine is `Unlocked`, so illegal transitions are
/// rejected at compile time.
///
/// Because the concrete type changes on every transition, a machine is usually
/// stored type-erased as a [`Box<dyn ErasedState<E, U>>`](ErasedState) — see
/// [`Machine`] for a convenient wrapper.
#[allow(clippy::upper_case_acronyms)]
pub struct FSM<S, E, U> {
    /// The context carried across transitions. It is wrapped in an [`Option`] so
    /// that it can be [`take`](Option::take)n out of a state without requiring
    /// `U: Default`; ordinary machines keep it `Some` for their whole lifetime.
    pub user_data: Option<U>,
    _state: PhantomData<S>,
    _event: PhantomData<E>,
}

impl<S, E, U> FSM<S, E, U> {
    /// Creates a machine in state `S` carrying `user_data`.
    ///
    /// This is a `const fn`, so an initial machine can be placed in a `static`
    /// on embedded targets.
    ///
    /// ```
    /// use phantomata::FSM;
    /// struct Idle;
    /// enum Event { Tick }
    /// let fsm = FSM::<Idle, Event, u32>::new(Some(0));
    /// assert_eq!(fsm.user_data, Some(0));
    /// ```
    pub const fn new(user_data: Option<U>) -> Self {
        FSM {
            user_data,
            _state: PhantomData,
            _event: PhantomData,
        }
    }

    /// Type-erases this machine into a [`Box<dyn ErasedState>`](ErasedState),
    /// ready to be stored or driven in a loop.
    ///
    /// The current state `S` must have a transition table (i.e. implement
    /// [`HandleEvent`]); otherwise this fails to compile.
    pub fn erase(self) -> Box<dyn ErasedState<E, U>>
    where
        FSM<S, E, U>: ErasedState<E, U> + 'static,
    {
        Box::new(self)
    }

    /// Consumes this machine and produces the same machine in state `T`,
    /// type-erased.
    ///
    /// The context is moved across unchanged. The target state `T` must have a
    /// transition table (implement [`HandleEvent`]); a typo in a `=> NextState`
    /// arm of [`define_fsm!`](crate::define_fsm) therefore surfaces as a compile
    /// error rather than a runtime surprise.
    ///
    /// This is the primitive the [`define_fsm!`](crate::define_fsm) macro uses to
    /// perform a transition; you rarely call it directly.
    pub fn transition<T>(self) -> Box<dyn ErasedState<E, U>>
    where
        FSM<T, E, U>: ErasedState<E, U> + 'static,
    {
        Box::new(FSM::<T, E, U> {
            user_data: self.user_data,
            _state: PhantomData,
            _event: PhantomData,
        })
    }
}

/// Per-state transition table.
///
/// One implementation exists for every `FSM<State, E, U>` that can react to an
/// event. You almost always generate these implementations with the
/// [`define_fsm!`](crate::define_fsm) macro instead of writing them by hand, but
/// the trait is public so advanced states can implement bespoke logic.
///
/// The method consumes the boxed machine and returns the (possibly new) machine
/// type-erased, so that a single loop can drive a machine whose concrete type
/// changes on every step.
pub trait HandleEvent<E, U> {
    /// Handles `event` while in this state and returns the resulting machine.
    fn handle_event(self: Box<Self>, event: E) -> Box<dyn ErasedState<E, U>>;
}

/// A type-erased state machine: "a machine that is in *some* state".
///
/// This is the object you keep around and feed events to. It is produced by
/// [`FSM::erase`] / [`FSM::transition`] and driven either directly or through
/// [`Machine`].
///
/// The [`MaybeSend`] supertrait means that, with the `send` feature enabled,
/// `Box<dyn ErasedState<E, U>>` is itself `Send`.
pub trait ErasedState<E, U>: MaybeSend {
    /// Handles `event` in the current state and returns the resulting machine.
    fn handle_event(self: Box<Self>, event: E) -> Box<dyn ErasedState<E, U>>;

    /// Returns the [type name](core::any::type_name) of the current state marker,
    /// e.g. `"my_crate::Locked"`. Handy for logging and assertions; the exact
    /// string is not guaranteed to be stable across compiler versions.
    fn state_name(&self) -> &'static str;

    /// Returns the [`TypeId`] of the current state marker. [`Machine::state`]
    /// turns it into something you can `match` on.
    fn state_id(&self) -> TypeId;

    /// Borrows the context carried by the machine, if present.
    fn context(&self) -> Option<&U>;

    /// Mutably borrows the context carried by the machine, if present.
    fn context_mut(&mut self) -> Option<&mut U>;
}

impl<S, E, U> ErasedState<E, U> for FSM<S, E, U>
where
    FSM<S, E, U>: HandleEvent<E, U>,
    S: MaybeSend + 'static,
    E: MaybeSend + 'static,
    U: MaybeSend + 'static,
{
    fn handle_event(self: Box<Self>, event: E) -> Box<dyn ErasedState<E, U>> {
        HandleEvent::handle_event(self, event)
    }

    fn state_name(&self) -> &'static str {
        type_name::<S>()
    }

    fn state_id(&self) -> TypeId {
        TypeId::of::<S>()
    }

    fn context(&self) -> Option<&U> {
        self.user_data.as_ref()
    }

    fn context_mut(&mut self) -> Option<&mut U> {
        self.user_data.as_mut()
    }
}

/// The states of one machine as a plain enum, for [`Machine::state`].
///
/// [`define_fsm!`](crate::define_fsm) generates the enum and implements this
/// trait when the machine has a name (`Name = FSM<..>`).
pub trait StateEnum: Sized {
    /// The variant of the state marker with this [`TypeId`], or `None` if it is
    /// not a state of this machine.
    fn from_type_id(id: TypeId) -> Option<Self>;
}

/// An owning wrapper around a type-erased [`ErasedState`] that lets you feed
/// events through a `&mut self` method instead of juggling the `Box` yourself.
///
/// ```
/// use phantomata::{define_fsm, FSM, Machine};
///
/// enum Event { Go, Stop }
/// struct Red;
/// struct Green;
///
/// define_fsm!(FSM<Event, ()>, {
///     Red   => { Event::Go   => Green => |_, _| {} },
///     Green => { Event::Stop => Red   => |_, _| {} },
/// });
///
/// let mut machine = Machine::from_state::<Red>(None);
/// machine.handle(Event::Go);
/// assert!(machine.state_name().ends_with("Green"));
/// ```
pub struct Machine<E, U> {
    // Always `Some` between calls; the `Option` only exists so `handle` can move
    // the box out of `&mut self`, run the transition, and store the result back.
    state: Option<Box<dyn ErasedState<E, U>>>,
}

impl<E, U> Machine<E, U> {
    /// Wraps an already type-erased machine.
    pub fn new(state: Box<dyn ErasedState<E, U>>) -> Self {
        Machine { state: Some(state) }
    }

    /// Builds a machine starting in state `S` with the given context.
    ///
    /// `S` must have a transition table (implement [`HandleEvent`]).
    pub fn from_state<S>(user_data: Option<U>) -> Self
    where
        FSM<S, E, U>: ErasedState<E, U> + 'static,
    {
        Machine::new(FSM::<S, E, U>::new(user_data).erase())
    }

    /// Feeds one event to the machine, advancing it in place. Returns `&mut self`
    /// so calls can be chained.
    pub fn handle(&mut self, event: E) -> &mut Self {
        let state = self.state.take().expect("machine state is always present");
        self.state = Some(state.handle_event(event));
        self
    }

    /// Returns the [type name](core::any::type_name) of the current state.
    pub fn state_name(&self) -> &'static str {
        self.state
            .as_ref()
            .map(|s| s.state_name())
            .unwrap_or("<none>")
    }

    /// Returns the current state as a variant of `N`, the enum that
    /// [`define_fsm!`](crate::define_fsm) generates for a named machine.
    ///
    /// `None` means that `N` belongs to another machine.
    ///
    /// ```
    /// use phantomata::{define_fsm, FSM, Machine};
    ///
    /// enum Event { Go, Stop }
    /// struct Red;
    /// struct Green;
    ///
    /// define_fsm!(Light = FSM<Event, ()>, {
    ///     Red   => { Event::Go   => Green => |_, _| {} },
    ///     Green => { Event::Stop => Red   => |_, _| {} },
    /// });
    ///
    /// let mut machine = Machine::from_state::<Red>(None);
    /// assert_eq!(machine.state(), Some(Light::Red));
    /// machine.handle(Event::Go);
    /// assert_eq!(machine.state(), Some(Light::Green));
    /// ```
    pub fn state<N: StateEnum>(&self) -> Option<N> {
        self.state
            .as_ref()
            .and_then(|s| N::from_type_id(s.state_id()))
    }

    /// Borrows the machine's context.
    pub fn context(&self) -> Option<&U> {
        self.state.as_ref().and_then(|s| s.context())
    }

    /// Mutably borrows the machine's context.
    pub fn context_mut(&mut self) -> Option<&mut U> {
        self.state.as_mut().and_then(|s| s.context_mut())
    }

    /// Unwraps the wrapper, returning the underlying type-erased machine.
    pub fn into_inner(self) -> Box<dyn ErasedState<E, U>> {
        self.state.expect("machine state is always present")
    }
}

// -----------------------------------------------------------------------------
// Logging hook used by the macros. Kept here so both the sync and async macros
// share one implementation and so it is a no-op (with no `Debug` bound) unless
// the `log` feature is enabled.
// -----------------------------------------------------------------------------

/// Internal: runs a transition action.
///
/// Exists so [`define_fsm!`](crate::define_fsm) can pass the state/event/context
/// types explicitly (via turbofish), which pins the closure's parameter types
/// and lets the user write `|m, event|` without any type annotations.
#[doc(hidden)]
#[inline(always)]
pub fn __apply_action<S, E, U, R, F>(action: F, machine: &mut FSM<S, E, U>, event: E) -> R
where
    F: FnOnce(&mut FSM<S, E, U>, E) -> R,
{
    action(machine, event)
}

/// Internal: called by the macros for every taken transition. No-op unless the
/// `log` feature is enabled.
#[doc(hidden)]
#[inline(always)]
pub fn __trace_transition(_from: &str, _to: &str) {
    #[cfg(feature = "log")]
    log::trace!("fsm: {} -> {}", _from, _to);
}

/// Internal: called by the macros when an event does not match any transition.
/// No-op unless the `log` feature is enabled.
#[doc(hidden)]
#[inline(always)]
pub fn __trace_ignored(_state: &str) {
    #[cfg(feature = "log")]
    log::trace!("fsm: {} (event ignored, no transition)", _state);
}

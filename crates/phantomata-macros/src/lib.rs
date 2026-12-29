//! Procedural macros backing the [`phantomata`](https://crates.io/crates/phantomata)
//! crate.
//!
//! You almost never depend on this crate directly — `phantomata` re-exports
//! [`define_fsm!`] and [`define_fsm_async!`], and its documentation is the place
//! to look for the DSL, examples and diagram/validation details.

use proc_macro::TokenStream;
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::quote;
use syn::parse_macro_input;

mod codegen;
mod parse;

use parse::FsmInput;

/// Declares the synchronous transition table for a state machine.
///
/// See the `phantomata` crate documentation for the full DSL, diagram export and
/// validation behaviour.
#[proc_macro]
pub fn define_fsm(input: TokenStream) -> TokenStream {
    expand(input, false)
}

/// Declares the asynchronous transition table for a state machine (requires the
/// `async` feature of `phantomata`).
///
/// See the `phantomata` crate documentation for details.
#[proc_macro]
pub fn define_fsm_async(input: TokenStream) -> TokenStream {
    expand(input, true)
}

fn expand(input: TokenStream, is_async: bool) -> TokenStream {
    let parsed = parse_macro_input!(input as FsmInput);
    match expand_inner(&parsed, is_async) {
        Ok(ts) => ts.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

fn expand_inner(input: &FsmInput, is_async: bool) -> syn::Result<TokenStream2> {
    codegen::validate(input)?;

    let cp = crate_path();
    let mut out = codegen::codegen(input, &cp, is_async);

    let mut doc = None;
    if let Some(diagram) = &input.diagram {
        if input.name.is_none() {
            return Err(syn::Error::new(
                diagram.span,
                "a diagram requires a machine name; write `define_fsm!(Name = FSM<..>, { .. }, diagram = ..)`",
            ));
        }

        // Mermaid is the default when a diagram is configured without a format.
        let want_mermaid = diagram.mermaid || !diagram.dot;
        let mermaid = want_mermaid.then(|| codegen::build_mermaid(input));
        let dot = diagram.dot.then(|| codegen::build_dot(input));

        doc = Some(codegen::diagram_doc(mermaid.as_deref(), dot.as_deref()));

        if let Some(path) = &diagram.out {
            codegen::write_files(path, mermaid.as_deref(), dot.as_deref())?;
        }
    }

    if let Some(name) = &input.name {
        out.extend(codegen::state_enum(input, &cp, name, doc.as_deref())?);
    }

    Ok(out)
}

/// Resolves how to name the `phantomata` runtime crate in generated code, honouring
/// a renamed dependency. Falls back to `::phantomata`, which also resolves inside
/// `phantomata`'s own integration tests and doctests.
fn crate_path() -> TokenStream2 {
    match proc_macro_crate::crate_name("phantomata") {
        Ok(proc_macro_crate::FoundCrate::Name(name)) => {
            let ident = Ident::new(&name, Span::call_site());
            quote!(::#ident)
        }
        _ => quote!(::phantomata),
    }
}

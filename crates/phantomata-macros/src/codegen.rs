//! Validation, code generation and diagram building.

use std::collections::HashMap;
use std::fmt::Write as _;

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::{Ident, LitStr, Type};

use crate::parse::{Arm, FsmInput, StateBlock};

/// Runs all compile-time checks, returning a combined error covering every
/// problem found (so the user sees them all at once).
pub fn validate(input: &FsmInput) -> syn::Result<()> {
    let mut errors: Vec<syn::Error> = Vec::new();

    // Declared states, keyed by their textual form.
    let mut declared: HashMap<String, ()> = HashMap::new();
    for sb in &input.states {
        let key = type_key(&sb.state);
        if declared.insert(key.clone(), ()).is_some() {
            errors.push(syn::Error::new_spanned(
                &sb.state,
                format!("duplicate state block `{key}`"),
            ));
        }
    }

    // Duplicate patterns within a single state block.
    for sb in &input.states {
        let mut seen: HashMap<String, ()> = HashMap::new();
        for arm in &sb.arms {
            let key = arm.pattern.to_token_stream().to_string();
            if seen.insert(key, ()).is_some() {
                errors.push(syn::Error::new_spanned(
                    &arm.pattern,
                    format!(
                        "duplicate transition pattern in state `{}`",
                        type_key(&sb.state)
                    ),
                ));
            }
        }
    }

    // Every transition target must have a state block of its own.
    for sb in &input.states {
        for arm in &sb.arms {
            for target in std::iter::once(&arm.ok_target).chain(arm.err_target.as_ref()) {
                let key = type_key(target);
                if !declared.contains_key(&key) {
                    errors.push(syn::Error::new_spanned(
                        target,
                        format!(
                            "transition target `{key}` has no `{key} => {{ .. }}` block in this machine"
                        ),
                    ));
                }
            }
        }
    }

    let mut iter = errors.into_iter();
    match iter.next() {
        None => Ok(()),
        Some(mut first) => {
            for e in iter {
                first.combine(e);
            }
            Err(first)
        }
    }
}

/// Generates the `HandleEvent` / `HandleEventAsync` impls for every state.
pub fn codegen(input: &FsmInput, cp: &TokenStream, is_async: bool) -> TokenStream {
    let mut out = TokenStream::new();
    for sb in &input.states {
        out.extend(state_impl(input, cp, sb, is_async));
    }
    out
}

fn state_impl(input: &FsmInput, cp: &TokenStream, sb: &StateBlock, is_async: bool) -> TokenStream {
    let struct_ident = &input.struct_ident;
    let event = &input.event_ty;
    let context = &input.context_ty;
    let state = &sb.state;

    let arms: Vec<TokenStream> = sb
        .arms
        .iter()
        .map(|arm| build_arm(cp, state, event, context, arm, is_async))
        .collect();

    if is_async {
        quote! {
            impl #cp::asynchronous::HandleEventAsync<#event, #context>
                for #struct_ident<#state, #event, #context>
            {
                fn handle_event(
                    mut self: #cp::alloc::boxed::Box<Self>,
                    event: #event,
                ) -> #cp::asynchronous::StateFuture<#event, #context> {
                    #cp::alloc::boxed::Box::pin(async move {
                        #[allow(unreachable_patterns)]
                        match event {
                            #(#arms)*
                            _ => {
                                #cp::fsm::__trace_ignored(::core::stringify!(#state));
                                let __erased: #cp::alloc::boxed::Box<
                                    dyn #cp::asynchronous::ErasedStateAsync<#event, #context>,
                                > = self;
                                __erased
                            }
                        }
                    })
                }
            }
        }
    } else {
        quote! {
            impl #cp::fsm::HandleEvent<#event, #context>
                for #struct_ident<#state, #event, #context>
            {
                #[allow(unreachable_patterns)]
                fn handle_event(
                    mut self: #cp::alloc::boxed::Box<Self>,
                    event: #event,
                ) -> #cp::alloc::boxed::Box<dyn #cp::fsm::ErasedState<#event, #context>> {
                    match event {
                        #(#arms)*
                        _ => {
                            #cp::fsm::__trace_ignored(::core::stringify!(#state));
                            let __erased: #cp::alloc::boxed::Box<
                                dyn #cp::fsm::ErasedState<#event, #context>,
                            > = self;
                            __erased
                        }
                    }
                }
            }
        }
    }
}

fn build_arm(
    cp: &TokenStream,
    state: &Type,
    event: &Type,
    context: &Type,
    arm: &Arm,
    is_async: bool,
) -> TokenStream {
    let pattern = &arm.pattern;
    let ok = &arm.ok_target;
    let action = &arm.action;

    let apply = if is_async {
        quote!(#cp::asynchronous::__apply_action)
    } else {
        quote!(#cp::fsm::__apply_action)
    };
    let transition = if is_async {
        quote!(transition_async)
    } else {
        quote!(transition)
    };
    let maybe_await = if is_async { quote!(.await) } else { quote!() };
    let trace = quote!(#cp::fsm::__trace_transition);

    match &arm.err_target {
        None => quote! {
            #pattern => {
                #trace(::core::stringify!(#state), ::core::stringify!(#ok));
                #apply::<#state, #event, #context, _, _>(#action, &mut *self, event)#maybe_await;
                (*self).#transition::<#ok>()
            }
        },
        Some(err) => quote! {
            #pattern => {
                match #apply::<#state, #event, #context, _, _>(#action, &mut *self, event)#maybe_await {
                    ::core::result::Result::Ok(_) => {
                        #trace(::core::stringify!(#state), ::core::stringify!(#ok));
                        (*self).#transition::<#ok>()
                    }
                    ::core::result::Result::Err(_) => {
                        #trace(::core::stringify!(#state), ::core::stringify!(#err));
                        (*self).#transition::<#err>()
                    }
                }
            }
        },
    }
}

/// An edge in the diagram, derived purely from the AST.
struct Edge {
    from: String,
    to: String,
    label: String,
    kind: EdgeKind,
}

enum EdgeKind {
    Plain,
    Ok,
    Err,
}

fn edges(input: &FsmInput) -> Vec<Edge> {
    let mut edges = Vec::new();
    for sb in &input.states {
        let from = node_id(&sb.state);
        for arm in &sb.arms {
            let label = pattern_label(arm);
            match &arm.err_target {
                None => edges.push(Edge {
                    from: from.clone(),
                    to: node_id(&arm.ok_target),
                    label,
                    kind: EdgeKind::Plain,
                }),
                Some(err) => {
                    edges.push(Edge {
                        from: from.clone(),
                        to: node_id(&arm.ok_target),
                        label: label.clone(),
                        kind: EdgeKind::Ok,
                    });
                    edges.push(Edge {
                        from: from.clone(),
                        to: node_id(err),
                        label,
                        kind: EdgeKind::Err,
                    });
                }
            }
        }
    }
    edges
}

/// Builds a Mermaid `stateDiagram-v2` description.
pub fn build_mermaid(input: &FsmInput) -> String {
    let mut s = String::from("stateDiagram-v2\n");
    for edge in edges(input) {
        let suffix = match edge.kind {
            EdgeKind::Plain => "",
            EdgeKind::Ok => " [ok]",
            EdgeKind::Err => " [err]",
        };
        let _ = writeln!(
            s,
            "    {} --> {} : {}{}",
            edge.from, edge.to, edge.label, suffix
        );
    }
    s
}

/// Builds a Graphviz DOT description.
pub fn build_dot(input: &FsmInput) -> String {
    let mut s = String::from("digraph fsm {\n    rankdir=LR;\n    node [shape=box];\n");
    for edge in edges(input) {
        let label = match edge.kind {
            EdgeKind::Plain => edge.label.clone(),
            EdgeKind::Ok => format!("{} [ok]", edge.label),
            EdgeKind::Err => format!("{} [err]", edge.label),
        };
        let _ = writeln!(s, "    {} -> {} [label=\"{}\"];", edge.from, edge.to, label);
    }
    s.push_str("}\n");
    s
}

/// The rustdoc section that carries the diagram.
pub fn diagram_doc(mermaid: Option<&str>, dot: Option<&str>) -> String {
    let mut doc = String::from("\n State transition diagram for this machine.\n\n");
    if let Some(m) = mermaid {
        doc.push_str("```mermaid\n");
        doc.push_str(m);
        doc.push_str("```\n\n");
    }
    if let Some(d) = dot {
        doc.push_str("```dot\n");
        doc.push_str(d);
        doc.push_str("```\n");
    }
    doc
}

/// Emits the enum of a named machine: one variant per state, named after the
/// last segment of the state's path.
pub fn state_enum(
    input: &FsmInput,
    cp: &TokenStream,
    name: &Ident,
    diagram: Option<&str>,
) -> syn::Result<TokenStream> {
    let mut variants: Vec<&Ident> = Vec::new();
    for sb in &input.states {
        let ident = match &sb.state {
            Type::Path(path) => path.path.segments.last().map(|s| &s.ident),
            _ => None,
        };
        let Some(ident) = ident else {
            return Err(syn::Error::new_spanned(
                &sb.state,
                "a state of a named machine must be a named type",
            ));
        };
        if variants.contains(&ident) {
            return Err(syn::Error::new_spanned(
                &sb.state,
                format!("two states of `{name}` are called `{ident}`"),
            ));
        }
        variants.push(ident);
    }
    let states = input.states.iter().map(|sb| &sb.state);
    let doc = format!(
        " The states of this machine, as `Machine::state` returns them.\n{}",
        diagram.unwrap_or_default()
    );
    Ok(quote! {
        #[doc = #doc]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[allow(non_camel_case_types, missing_docs, dead_code)]
        pub enum #name {
            #(#variants,)*
        }

        impl #cp::fsm::StateEnum for #name {
            fn from_type_id(id: ::core::any::TypeId) -> ::core::option::Option<Self> {
                #(
                    if id == ::core::any::TypeId::of::<#states>() {
                        return ::core::option::Option::Some(Self::#variants);
                    }
                )*
                ::core::option::Option::None
            }
        }
    })
}

/// Writes the diagram file(s) at compile time. A no-op unless the `diagram`
/// feature of this macro crate is enabled (driven by `phantomata`'s `diagram`
/// feature), so ordinary builds never touch the source tree.
pub fn write_files(out: &LitStr, mermaid: Option<&str>, dot: Option<&str>) -> syn::Result<()> {
    #[cfg(feature = "diagram")]
    {
        use std::path::PathBuf;

        let manifest = std::env::var("CARGO_MANIFEST_DIR").map_err(|_| {
            syn::Error::new(
                out.span(),
                "CARGO_MANIFEST_DIR is not set; cannot write diagram",
            )
        })?;
        let base = PathBuf::from(manifest).join(out.value());
        if let Some(parent) = base.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                syn::Error::new(
                    out.span(),
                    format!("failed to create `{}`: {e}", parent.display()),
                )
            })?;
        }
        let write = |ext: &str, contents: &str| -> syn::Result<()> {
            let path = PathBuf::from(format!("{}.{ext}", base.display()));
            std::fs::write(&path, contents).map_err(|e| {
                syn::Error::new(
                    out.span(),
                    format!("failed to write `{}`: {e}", path.display()),
                )
            })
        };
        if let Some(m) = mermaid {
            write("mmd", m)?;
        }
        if let Some(d) = dot {
            write("dot", d)?;
        }
    }
    #[cfg(not(feature = "diagram"))]
    {
        let _ = (out, mermaid, dot);
    }
    Ok(())
}

/// A stable textual key for a type (used to compare states/targets).
fn type_key(ty: &Type) -> String {
    ty.to_token_stream().to_string()
}

/// A diagram-safe node identifier derived from a state type.
fn node_id(ty: &Type) -> String {
    sanitize(&ty.to_token_stream().to_string())
}

/// Human-readable edge label from a transition pattern: the last segment of the
/// event's path, without its payload (`Event::Resume(Mode::Idle)` -> `Resume`).
fn pattern_label(arm: &Arm) -> String {
    let raw = arm.pattern.to_token_stream().to_string();
    let path = raw.split(['(', '{', '|']).next().unwrap_or(&raw);
    let label = path.rsplit("::").next().unwrap_or(path).trim();
    if label.is_empty() {
        sanitize(&raw)
    } else {
        label.to_string()
    }
}

/// Replaces anything that is not alphanumeric or `_` with `_`.
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

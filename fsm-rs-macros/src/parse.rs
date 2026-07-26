//! Parsing of the `define_fsm!` / `define_fsm_async!` DSL into an AST.

use proc_macro2::Span;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Expr, Ident, LitStr, Pat, Token, Type, braced, bracketed};

/// A whole `define_fsm!` invocation.
pub struct FsmInput {
    /// Optional machine name (`Name = FSM<..>`). Required only when a diagram is
    /// requested, since it names the generated doc marker.
    pub name: Option<Ident>,
    /// The wrapper type ident, e.g. `FSM`.
    pub struct_ident: Ident,
    /// The event type `E`.
    pub event_ty: Type,
    /// The context type `U`.
    pub context_ty: Type,
    /// One block per state.
    pub states: Vec<StateBlock>,
    /// Optional trailing diagram configuration.
    pub diagram: Option<DiagramConfig>,
}

/// `State => { arm, arm, ... }`.
pub struct StateBlock {
    pub state: Type,
    pub arms: Vec<Arm>,
}

/// A single transition arm: `PATTERN => Ok [else Err] => ACTION`.
pub struct Arm {
    pub pattern: Pat,
    pub ok_target: Type,
    /// Present for fallible transitions (`=> Ok else Err =>`); the action then
    /// returns a `Result`.
    pub err_target: Option<Type>,
    pub action: Expr,
}

/// Trailing `, diagram = .., out = ".."` options.
pub struct DiagramConfig {
    pub mermaid: bool,
    pub dot: bool,
    pub out: Option<LitStr>,
    /// Span of the config, for diagnostics (e.g. "diagram requires a name").
    pub span: Span,
}

impl Parse for FsmInput {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        // Optional `Name =` prefix. `FSM<..>` also starts with an ident, so we
        // only treat a leading ident as the name when it is followed by `=`.
        let name = if input.peek(Ident) && input.peek2(Token![=]) {
            let n: Ident = input.parse()?;
            input.parse::<Token![=]>()?;
            Some(n)
        } else {
            None
        };

        let struct_ident: Ident = input.parse()?;
        input.parse::<Token![<]>()?;
        let event_ty: Type = input.parse()?;
        input.parse::<Token![,]>()?;
        let context_ty: Type = input.parse()?;
        input.parse::<Token![>]>()?;
        input.parse::<Token![,]>()?;

        let content;
        braced!(content in input);
        let states = Punctuated::<StateBlock, Token![,]>::parse_terminated(&content)?
            .into_iter()
            .collect();

        let diagram = if input.is_empty() {
            None
        } else {
            Some(parse_diagram(input)?)
        };

        Ok(FsmInput {
            name,
            struct_ident,
            event_ty,
            context_ty,
            states,
            diagram,
        })
    }
}

impl Parse for StateBlock {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let state: Type = input.parse()?;
        input.parse::<Token![=>]>()?;
        let content;
        braced!(content in input);
        let arms = Punctuated::<Arm, Token![,]>::parse_terminated(&content)?
            .into_iter()
            .collect();
        Ok(StateBlock { state, arms })
    }
}

impl Parse for Arm {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let pattern = input.call(Pat::parse_multi_with_leading_vert)?;
        input.parse::<Token![=>]>()?;
        let ok_target: Type = input.parse()?;
        let err_target = if input.peek(Token![else]) {
            input.parse::<Token![else]>()?;
            Some(input.parse::<Type>()?)
        } else {
            None
        };
        input.parse::<Token![=>]>()?;
        let action: Expr = input.parse()?;
        Ok(Arm {
            pattern,
            ok_target,
            err_target,
            action,
        })
    }
}

fn parse_diagram(input: ParseStream) -> syn::Result<DiagramConfig> {
    let span = input.span();
    let mut mermaid = false;
    let mut dot = false;
    let mut out = None;

    while !input.is_empty() {
        input.parse::<Token![,]>()?;
        if input.is_empty() {
            break; // tolerate a trailing comma
        }
        let key: Ident = input.parse()?;
        input.parse::<Token![=]>()?;
        match key.to_string().as_str() {
            "diagram" => parse_formats(input, &mut mermaid, &mut dot)?,
            "out" => out = Some(input.parse::<LitStr>()?),
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!("unknown fsm option `{other}`; expected `diagram` or `out`"),
                ));
            }
        }
    }

    Ok(DiagramConfig {
        mermaid,
        dot,
        out,
        span,
    })
}

fn parse_formats(input: ParseStream, mermaid: &mut bool, dot: &mut bool) -> syn::Result<()> {
    if input.peek(syn::token::Bracket) {
        let content;
        bracketed!(content in input);
        for id in Punctuated::<Ident, Token![,]>::parse_terminated(&content)? {
            set_format(&id, mermaid, dot)?;
        }
    } else {
        let id: Ident = input.parse()?;
        set_format(&id, mermaid, dot)?;
    }
    Ok(())
}

fn set_format(id: &Ident, mermaid: &mut bool, dot: &mut bool) -> syn::Result<()> {
    match id.to_string().as_str() {
        "mermaid" => *mermaid = true,
        "dot" => *dot = true,
        other => {
            return Err(syn::Error::new(
                id.span(),
                format!("unknown diagram format `{other}`; expected `mermaid` or `dot`"),
            ));
        }
    }
    Ok(())
}

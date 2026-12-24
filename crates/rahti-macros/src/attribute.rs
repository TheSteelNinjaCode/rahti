//! The `#[component]` attribute.
//!
//! A component is an ordinary function that returns [`Html`]. What the
//! attribute makes of it depends on the markup it returns.
//!
//! A **server component** renders where its tag stands, per request:
//! `<UserCard name="Ada">` calls the function through a named-props
//! companion struct the attribute generates beside it.
//!
//! ```ignore
//! #[component]
//! pub fn UserCard(name: &str, children: Html) -> Html {
//!     html! {
//!         <article class="user-card">
//!             <h2>@{name}</h2>
//!             @{children}
//!         </article>
//!     }
//! }
//! ```
//!
//! A **client component** is one whose markup has a `<script>` or reads
//! `pp.props`. Its template is composed on the server and sent once as the definition a
//! page carries when it writes `<x-counter>`; the browser renders it. Its
//! parameters are its props, owned and serializable, and calling the
//! function renders its tag.
//!
//! ```ignore
//! #[component]
//! pub fn Counter(start: i64) -> Html {
//!     html! {
//!         <div>
//!             <button onclick={setCount(count + 1)}>{count}</button>
//!             <script>r##"const [count, setCount] = pp.state(pp.props.start);"##</script>
//!         </div>
//!     }
//! }
//! ```

use proc_macro2::{Delimiter, Group, Spacing, Span, TokenStream, TokenTree};
use quote::{quote, quote_spanned};

use crate::component;
use crate::parse::Error;

#[cfg(test)]
#[path = "tests/attribute.rs"]
mod tests;

pub fn expand(attr: TokenStream, item: TokenStream, file: &str) -> Result<TokenStream, Error> {
    if let Some(tt) = attr.into_iter().next() {
        return Err(Error {
            span: tt.span(),
            msg: "rahti: `#[component]` takes no arguments.\n  \
                  The component is named by its function: `Card` is `<Card>`, or `<x-card>` \
                  for a client component."
                .into(),
        });
    }

    let toks: Vec<TokenTree> = item.into_iter().collect();
    let name = function_name(&toks)?;
    check_pascal_case(&name, &toks)?;
    check_returns_html(&toks, &name)?;

    let body_index = toks
        .iter()
        .rposition(|tt| matches!(tt, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace))
        .ok_or_else(|| Error {
            span: span_of(&toks),
            msg: format!("rahti: `{name}` has no body for `#[component]` to read."),
        })?;

    let TokenTree::Group(body) = &toks[body_index] else {
        unreachable!("selected by delimiter above");
    };

    let key = component::definition_key(file, &name);
    let mut returned = Vec::new();
    let mut statements = TokenStream::new();
    let stamped = stamp_body(
        body.stream(),
        &key,
        &name,
        body.span(),
        &mut returned,
        &mut statements,
    )?;

    // A template with a `<script>`, or one that reads `pp.props`, is a client
    // component's: sent once as written and rendered in the browser.
    let client = returned.iter().any(|(_, markup)| {
        rahti_js::template::parse(markup.stream())
            .is_ok_and(|parsed| parsed.has_script || parsed.reads_props)
    });
    if client {
        return client_component(&toks[..body_index], &name, &key, &returned, &statements);
    }

    let fn_idx = toks[..body_index]
        .iter()
        .position(|tt| matches!(tt, TokenTree::Ident(id) if id == "fn"))
        .expect("checked by `function_name`");
    // A `Prop` or a `Callback` is filled in the browser, and a server
    // component runs nothing there to read it. The component is still
    // expanded, so its tags resolve and this is the one error reported.
    let mut refused = TokenStream::new();
    if let Some((param, ty)) = typed_parameters(&toks[..body_index], fn_idx, &name)?
        .into_iter()
        .find(|(_, ty)| rahti_js::binding_param(&ty.to_string()).is_some())
    {
        let err = Error {
            span: param.span(),
            msg: crate::authoring::binding_on_server_component(
                &name,
                &param.to_string(),
                &ty.to_string(),
            ),
        };
        refused = to_compile_error_item(&err, rahti_js::explain::default::COMPONENT);
    }

    let mut rebuilt = Group::new(Delimiter::Brace, stamped);
    rebuilt.set_span(body.span());

    let signature: TokenStream = toks[..body_index].iter().cloned().collect();
    // Only a direct, literal html! body has no Rust work to preserve.
    // A zero-argument helper can still read a session or perform a write.
    let direct = matches!(body.stream().into_iter().collect::<Vec<_>>().as_slice(),
        [TokenTree::Ident(id), TokenTree::Punct(mark), TokenTree::Group(_)]
        if id == "html" && mark.as_char() == '!');
    let fixed = direct
        && returned.len() == 1
        && rahti_js::template::parse(returned[0].1.stream()).is_ok_and(|parsed| {
            parsed
                .ops
                .iter()
                .all(|op| matches!(op, rahti_js::template::Op::Static(_)))
        });
    let companion = companion(&toks[..body_index], &name, fixed)?;
    let body = TokenTree::Group(rebuilt);
    let ident = proc_macro2::Ident::new(&name, toks[fn_idx + 1].span());
    let types: Vec<proc_macro2::Ident> = (0..parameters(&toks[..body_index], fn_idx, &name)?.len())
        .map(|i| quote::format_ident!("__RahtiP{i}"))
        .collect();

    // Components are PascalCase by convention, which is exactly what rustc
    // lints against. The convention is the point, so silence it here rather
    // than making every component file carry an `#[allow]`.
    Ok(quote! {
        #refused
        #[allow(non_snake_case)]
        #signature
        #body
        #companion
        #[doc(hidden)]
        impl<#(#types,)*> ::rahti::client::RendersOnServer for #ident<#(#types,)*> {}
        #[doc(hidden)]
        impl<#(#types,)*> ::rahti::client::Nests for #ident<#(#types,)*> {
            const CLIENT: Option<fn() -> &'static ::rahti::client::Definition> = None;
        }
    })
}

/// A client component: its definition, its named-props companion, and its
/// function, which renders its tag.
///
/// The template is the definition, sent once, so it is expanded beside the
/// function rather than in it, with the parameters' names in its header:
/// `@{user_name}` in it reads the prop `userName`. Every parameter but
/// `children` is a prop, and the function renders `<x-card user-name="…">`
/// from them, with each other `@{…}` of the markup worked out here and
/// handed as a prop of its own. The companion is the server component's, so
/// `<Card user_name="…">` is called, and checked, the same way.
fn client_component(
    signature: &[TokenTree],
    name: &str,
    key: &str,
    returned: &[(TokenStream, Group)],
    statements: &TokenStream,
) -> Result<TokenStream, Error> {
    let fn_idx = signature
        .iter()
        .position(|tt| matches!(tt, TokenTree::Ident(id) if id == "fn"))
        .expect("checked by `function_name`");
    let name_span = signature[fn_idx + 1].span();
    let [(path, markup)] = returned else {
        return Err(Error {
            span: returned
                .get(1)
                .map_or(name_span, |(_, markup)| markup.span()),
            msg: crate::authoring::client_templates(name),
        });
    };
    let tag = rahti_js::template::component_tag(name);
    if rahti_js::template::tag_component(&tag).as_deref() != Some(name) {
        return Err(Error {
            span: name_span,
            msg: crate::authoring::client_component_name(name),
        });
    }
    let ident = proc_macro2::Ident::new(name, name_span);
    let params = typed_parameters(signature, fn_idx, name)?;
    let names: Vec<String> = params
        .iter()
        .map(|(param, _)| param.to_string())
        .filter(|param| param != "children")
        .collect();
    // The callbacks: a handler calls one, and nothing shows one.
    let callbacks: Vec<String> = params
        .iter()
        .filter(|(_, ty)| {
            rahti_js::binding_param(&ty.to_string()).is_some_and(|param| param.callback)
        })
        .map(|(param, _)| param.to_string())
        .collect();

    // What the markup asks of the function. Markup that does not parse is
    // reported by its own `html!`.
    let mut values = rahti_js::template::ClientValues::default();
    let mut refused = TokenStream::new();
    if let Ok(mut parsed) = rahti_js::template::parse(markup.stream()) {
        // Reported beside the whole expansion, so the template is still
        // the client component's and this is the one error.
        let has_children = params.iter().any(|(param, _)| param == "children");
        if let Err(err) = check_reads(&parsed.client_code, name, &names, has_children) {
            refused = to_compile_error_item(&err, rahti_js::explain::default::COMPONENT);
        }
        if let Some(err) =
            rahti_js::template::callback_as_value(&parsed.ops, &parsed.client_code, &callbacks)
        {
            refused.extend(to_compile_error_item(
                &err,
                rahti_js::explain::default::COMPONENT,
            ));
        }
        // Its props are typed by its signature, never by its script.
        if let Some((script, at)) = parsed.client_code.iter().find_map(|code| {
            (code.kind == rahti_js::template::ClientKind::Script)
                .then(|| rahti_js::props_typedef_at(&code.source))
                .flatten()
                .map(|at| (code, at))
        }) {
            let place = crate::rpc_calls::Locator::new(script).line_at(at);
            let err = Error {
                span: script.span,
                msg: crate::authoring::props_typedef(name, &place),
            };
            refused.extend(to_compile_error_item(
                &err,
                rahti_js::explain::default::COMPONENT,
            ));
        }
        let mut code = Vec::new();
        values = rahti_js::template::into_client(&mut parsed.ops, &names, &mut code);
    }

    let mut checks = TokenStream::new();
    let mut props = Vec::new();
    let mut children = quote! { ::rahti::Html::empty() };
    for (param, ty) in &params {
        if param == "children" {
            children = quote! { children };
            continue;
        }
        let attribute = rahti_js::template::parameter_attribute(&param.to_string());
        // An `Option<Prop<T>>` a tag left out writes nothing, where an
        // `Option` of a value writes `null`.
        let optional = rahti_js::binding_param(&ty.to_string()).is_some_and(|b| b.optional);
        if optional {
            let inner = option_inner(ty);
            checks.extend(quote_spanned! {span_of_tokens(ty)=> __rahti_prop::<#inner>(); });
            props.push(quote! { (#attribute, ::rahti::client::optional_prop(&#param)) });
        } else {
            // The call is the check: a type that is no prop is reported once,
            // at the parameter's type.
            let at = span_of_tokens(ty);
            let mut value = param.clone();
            value.set_span(at);
            props.push(
                quote_spanned! {at=> (#attribute, ::rahti::client::ToProp::to_prop(&#value)) },
            );
        }
    }
    for (index, expr) in values.computed.iter().enumerate() {
        let attribute = rahti_js::template::computed_attribute(index);
        let at = expr
            .clone()
            .into_iter()
            .next()
            .map_or(name_span, |tt| tt.span());
        let owner = values
            .nested
            .iter()
            .find(|call| call.computed.contains(&index));
        let value = quote_spanned! {at=> ::rahti::client::ToProp::to_prop(&(#expr)) };
        let value = if let Some(call) = owner {
            let item = &call.name;
            quote! { if <#item as ::rahti::client::Nests>::CLIENT.is_some() { #value } else { None } }
        } else {
            value
        };
        props.push(quote! { (#attribute, #value) });
    }

    // Fixed calls are composed in the definition. A server leaf reading
    // this function's locals travels with the instance in a private slot.
    let mut placed = TokenStream::new();
    let mut fragments = Vec::new();
    for (index, call) in values.nested.iter().enumerate() {
        let callee = &call.name;
        let at = Span::call_site().located_at(callee.span());
        let mut fields = TokenStream::new();
        let mut passed = Vec::new();
        for (prop, value) in &call.props {
            passed.push(prop.to_string().trim_start_matches("r#").to_string());
            fields.extend(quote! { #prop: #value, });
        }
        // The browser fills each binding; here it is checked to fill a
        // `Prop` or a `Callback`, with code that never runs.
        for binding in &call.bindings {
            passed.push(binding.to_string().trim_start_matches("r#").to_string());
            fields.extend(quote! { #binding: ::rahti::client::FromBinding::__binding(""), });
        }
        if call.children {
            passed.push("children".to_string());
            fields.extend(quote! { children: ::rahti::Html::empty(), });
        }
        placed.extend(crate::required_check(callee, &passed));
        if call.instance && call.children && !call.client_only {
            placed.extend(quote_spanned! {at=>
                const _: () = { assert!(<#callee as ::rahti::client::Nests>::CLIENT.is_some(),
                    "rahti[RAHTI_SERVER_VALUE_IN_CLIENT]: a server component with instance props must be self-closing here. Put the reactive children in a separate wrapper."); };
            });
        }
        if call.client_only {
            placed.extend(quote_spanned! {at=> ::rahti::client::takes_client_code::<#callee>(); });
        } else if call.instance && !call.children {
            let slot = format!("rahti-part-{index}");
            fragments.push(quote_spanned! {at=>
                if <#callee as ::rahti::client::Nests>::CLIENT.is_none() {
                    #[allow(clippy::needless_update)]
                    let html = #callee::__rahti_call(#callee, #callee {
                        #fields ..::core::default::Default::default()
                    });
                    ::rahti::client::fragment(#slot, html)
                } else { ::rahti::Html::empty() }
            });
            continue;
        }
        placed.extend(quote_spanned! {at=>
            ::rahti::client::nests::<#callee>();
            #[allow(clippy::needless_update)]
            let _ = #callee::__rahti_call(
                #callee,
                #callee {
                    #fields
                    ..::core::default::Default::default()
                },
            );
        });
    }
    if !fragments.is_empty() {
        children = quote! { ::rahti::Html::concat([#children, #(#fragments),*]) };
    }
    let placed = if placed.is_empty() {
        TokenStream::new()
    } else {
        quote! { let _ = || { #placed }; }
    };

    let mut header = quote! { @component #key };
    let list: TokenStream = names
        .iter()
        .map(|param| {
            TokenTree::Ident(proc_macro2::Ident::new(
                param.trim_start_matches("r#"),
                name_span,
            ))
        })
        .collect();
    header.extend([TokenTree::Group(Group::new(Delimiter::Bracket, list))]);
    header.extend(markup.stream());
    let mut definition = Group::new(Delimiter::Brace, header);
    definition.set_span(markup.span());

    let types: Vec<proc_macro2::Ident> = (0..params.len())
        .map(|i| quote::format_ident!("__RahtiP{i}"))
        .collect();
    let instance_calls = values
        .nested
        .iter()
        .filter(|call| call.instance && !call.client_only && !call.children)
        .map(|call| &call.name);
    let nests = if values.computed.is_empty() {
        quote! {
            #[doc(hidden)]
            impl<#(#types,)*> ::rahti::client::Nests for #ident<#(#types,)*> {
                const CLIENT: Option<fn() -> &'static ::rahti::client::Definition> = {
                    #(assert!(<#instance_calls as ::rahti::client::Nests>::CLIENT.is_some(),
                        "rahti[RAHTI_SERVER_VALUE_IN_CLIENT]: this component renders a server child per instance. Place it in a page, layout or server component.");)*
                    Some(<Self as ::rahti::client::ClientComponent>::definition)
                };
            }
        }
    } else {
        TokenStream::new()
    };
    // A browser tag with no instance values can be placed once. Its
    // definition (including any server composition) is resolved separately.
    let fixed = statements.is_empty()
        && values.computed.is_empty()
        && values.nested.iter().all(|call| !call.instance);
    let companion = companion(signature, name, fixed)?;
    let signature: TokenStream = signature.iter().cloned().collect();
    Ok(quote! {
        #refused
        #[allow(non_snake_case)]
        #signature {
            const fn __rahti_prop<T: ::rahti::client::ToProp + ?Sized>() {}
            #checks
            #statements
            #placed
            ::rahti::client::render_tag(
                #tag,
                ::rahti::client::definition_of::<#ident>,
                &[#(#props),*],
                #children,
            )
        }
        #companion
        #[doc(hidden)]
        impl<#(#types,)*> ::rahti::client::ClientComponent for #ident<#(#types,)*> {
            fn definition() -> &'static ::rahti::client::Definition {
                #path! #definition
            }
        }
        #[doc(hidden)]
        impl<#(#types,)*> ::rahti::client::TakesClientCode for #ident<#(#types,)*> {}
        #nests
    })
}

fn span_of_tokens(ty: &TokenStream) -> Span {
    ty.clone()
        .into_iter()
        .next()
        .map_or_else(Span::call_site, |tt| tt.span())
}

/// `T` of `Option<T>`: the tokens between its first `<` and its last `>`.
fn option_inner(ty: &TokenStream) -> TokenStream {
    let toks: Vec<TokenTree> = ty.clone().into_iter().collect();
    let is = |tt: &TokenTree, c: char| matches!(tt, TokenTree::Punct(p) if p.as_char() == c);
    let open = toks.iter().position(|tt| is(tt, '<'));
    let close = toks.iter().rposition(|tt| is(tt, '>'));
    match (open, close) {
        (Some(open), Some(close)) if open < close => {
            toks[open + 1..close].iter().cloned().collect()
        }
        _ => ty.clone(),
    }
}

/// Refuse the first `pp.props.name` the component's code reads that none
/// of its parameters declares. `params` is each parameter but `children`.
/// `pp.props` used whole is the script check's to type.
fn check_reads(
    code: &[rahti_js::template::ClientSource],
    name: &str,
    params: &[String],
    has_children: bool,
) -> Result<(), Error> {
    use rahti_js::template::ClientKind;
    let declared: Vec<String> = params
        .iter()
        .map(|param| rahti_js::template::prop_name(&rahti_js::template::parameter_attribute(param)))
        .collect();
    for source in code {
        let kind = match source.kind {
            ClientKind::Expression => rahti_js::Code::Expression,
            ClientKind::Handler => rahti_js::Code::Handler,
            ClientKind::Script => rahti_js::Code::Script,
        };
        let reads = rahti_js::prop_reads(kind, &source.source);
        let Some((prop, at)) = reads
            .names
            .iter()
            .find(|(prop, _)| !declared.contains(prop))
        else {
            continue;
        };
        // In a binding, the name's own token; a script is one literal.
        let span = source
            .tokens
            .as_ref()
            .and_then(|tokens| token_named(tokens.clone(), prop))
            .unwrap_or(source.span);
        let place = crate::rpc_calls::Locator::new(source).line_at(at.start);
        let msg = if prop == "children" {
            crate::authoring::children_as_prop(&format!("`{name}`"), has_children, &place)
        } else {
            crate::authoring::prop_undeclared(name, prop, params, &place)
        };
        return Err(Error { span, msg });
    }
    Ok(())
}

/// The span of the first identifier `name` in `tokens`, groups included.
fn token_named(tokens: TokenStream, name: &str) -> Option<Span> {
    tokens.into_iter().find_map(|tt| match tt {
        TokenTree::Ident(id) if id == name => Some(id.span()),
        TokenTree::Group(group) => token_named(group.stream(), name),
        _ => None,
    })
}

/// The named-props companion behind a component tag.
///
/// `html!` compiles `<Card title="Profile">…</Card>` into
///
/// ```ignore
/// Card::__rahti_call(Card, Card { title: "Profile", children: … })
/// ```
///
/// and this is the `Card` the literal builds: a braced struct sharing the
/// function's name — type namespace beside the function's value namespace,
/// so the one `use` that imports the component imports both, and an aliased
/// import (`use …::Card as Installed`) carries the pair along.
///
/// The struct is what turns written-order props into named ones: a struct
/// literal accepts its fields in any order, and its ordinary errors are the
/// diagnostics for an unknown or doubled prop. Only `__rahti_call`
/// knows the declaration order, and it is generated here, where that order
/// is visible; the call site never needs it. The struct is generic over
/// every field, so no parameter type — lifetimes included — is ever spelled
/// out; handing the fields to the function is what pins them.
///
/// It also carries a `Default`, which is what lets a tag leave a prop out.
/// `html!` closes every props literal with `..Default::default()`, so the
/// fields the author wrote are theirs and the rest come from here — a
/// component's defaults, reached the way React reaches them. The impl is
/// written out rather than derived so the bound is visible: every prop type
/// has to be `Default`, since the struct cannot know which fields a given
/// call site will omit. `&str`, `bool`, numbers, `String`, `Option<T>` and
/// `Html` all are; a prop that genuinely has no sensible default belongs in
/// an `Option`.
fn companion(signature: &[TokenTree], name: &str, fixed: bool) -> Result<TokenStream, Error> {
    let fn_idx = signature
        .iter()
        .position(|tt| matches!(tt, TokenTree::Ident(id) if id == "fn"))
        .expect("checked by `function_name`");
    let name_span = signature[fn_idx + 1].span();
    let ident = proc_macro2::Ident::new(name, name_span);

    let vis = visibility(&signature[..fn_idx]);
    let typed = typed_parameters(signature, fn_idx, name)?;
    let fixed = fixed && typed.is_empty();
    let params: Vec<proc_macro2::Ident> = typed.iter().map(|(param, _)| param.clone()).collect();
    let types: Vec<proc_macro2::Ident> = (0..params.len())
        .map(|i| quote::format_ident!("__RahtiP{i}"))
        .collect();
    // Each prop a tag has to pass, with the refusal one that leaves it out
    // gets: a `Prop` or a `Callback` outside an `Option`.
    let required: Vec<TokenStream> = typed
        .iter()
        .filter(|(_, ty)| {
            rahti_js::binding_param(&ty.to_string()).is_some_and(|binding| !binding.optional)
        })
        .map(|(param, ty)| {
            let param = param.to_string();
            let refusal = crate::authoring::prop_required(name, &param, &ty.to_string());
            let param = param.trim_start_matches("r#");
            quote! { (#param, #refusal) }
        })
        .collect();

    // Every prop a tag may leave out takes its type's default: checked here,
    // at each parameter's type, rather than at a tag that may never omit it.
    // A borrowed or `impl` parameter has none and is the call form's, and a
    // generic one is named only inside the function: each is reported at a
    // tag that leaves it out, never here.
    let generic =
        matches!(signature.get(fn_idx + 2), Some(TokenTree::Punct(p)) if p.as_char() == '<');
    let defaults = typed
        .iter()
        .filter(|_| !generic)
        .filter(|(_, ty)| !has_uncheckable_default(ty))
        .map(|(_, ty)| {
            let at = ty
                .clone()
                .into_iter()
                .next()
                .map_or(name_span, |first| first.span());
            quote_spanned! {at=>
                ::rahti::client::a_tag_may_leave_out_this_prop_so_its_type_has_a_default::<#ty>();
            }
        });

    Ok(quote! {
        #[doc(hidden)]
        const _: () = { #(#defaults)* };
        #[doc(hidden)]
        #[allow(non_snake_case, non_camel_case_types, dead_code)]
        #vis struct #ident<#(#types = (),)*> {
            #(pub #params: #types,)*
        }
        #[doc(hidden)]
        #[allow(non_snake_case, dead_code)]
        impl<#(#types: ::core::default::Default,)*> ::core::default::Default
            for #ident<#(#types,)*>
        {
            #[inline]
            fn default() -> Self {
                Self {
                    #(#params: ::core::default::Default::default(),)*
                }
            }
        }
        #[doc(hidden)]
        #[allow(non_snake_case, dead_code)]
        impl<#(#types,)*> #ident<#(#types,)*> {
            #[inline]
            #vis fn __rahti_call(
                __rahti_component: impl ::core::ops::FnOnce(#(#types),*) -> ::rahti::Html,
                __rahti_props: Self,
            ) -> ::rahti::Html {
                __rahti_component(#(__rahti_props.#params),*)
            }
        }
        #[doc(hidden)]
        impl<#(#types,)*> ::rahti::client::Required for #ident<#(#types,)*> {
            const FIXED: bool = #fixed;
            const PROPS: &'static [(&'static str, &'static str)] = &[#(#required),*];
        }
    })
}

/// The function's visibility: the `pub` or `pub(…)` sitting right before
/// `fn`, and nothing when there is none. The companion items mirror it, so a
/// library component's shim crosses the crate boundary with the function.
fn visibility(before_fn: &[TokenTree]) -> TokenStream {
    let Some(i) = before_fn
        .iter()
        .position(|tt| matches!(tt, TokenTree::Ident(id) if id == "pub"))
    else {
        return TokenStream::new();
    };
    let mut out = vec![before_fn[i].clone()];
    if let Some(TokenTree::Group(g)) = before_fn.get(i + 1) {
        // `pub(crate)`, `pub(super)` — the restriction travels along.
        if g.delimiter() == Delimiter::Parenthesis {
            out.push(before_fn[i + 1].clone());
        }
    }
    out.into_iter().collect()
}

/// The parameter names, in declaration order — the one thing the call-site
/// macro cannot know for itself.
fn parameters(
    signature: &[TokenTree],
    fn_idx: usize,
    name: &str,
) -> Result<Vec<proc_macro2::Ident>, Error> {
    Ok(typed_parameters(signature, fn_idx, name)?
        .into_iter()
        .map(|(param, _)| param)
        .collect())
}

/// The parameters in declaration order, each with its type.
fn typed_parameters(
    signature: &[TokenTree],
    fn_idx: usize,
    name: &str,
) -> Result<Vec<(proc_macro2::Ident, TokenStream)>, Error> {
    // The parameter list is the first parenthesised group after the name
    // that sits outside the generic angle brackets. Angles arrive as bare
    // puncts, so they are counted by hand; the `>` of an `->` arrow inside a
    // bound (`impl Fn() -> Html`) closes nothing.
    let mut angle = 0i32;
    let mut group = None;
    for i in fn_idx + 2..signature.len() {
        match &signature[i] {
            TokenTree::Punct(p) if p.as_char() == '<' => angle += 1,
            TokenTree::Punct(p) if p.as_char() == '>' => {
                let arrow = matches!(&signature[i - 1], TokenTree::Punct(prev)
                    if prev.as_char() == '-' && prev.spacing() == Spacing::Joint);
                if !arrow {
                    angle -= 1;
                }
            }
            TokenTree::Group(g) if g.delimiter() == Delimiter::Parenthesis && angle == 0 => {
                group = Some(g);
                break;
            }
            _ => {}
        }
    }
    let group = group.ok_or_else(|| Error {
        span: signature[fn_idx].span(),
        msg: format!("rahti: `{name}` has no parameter list."),
    })?;

    let toks: Vec<TokenTree> = group.stream().into_iter().collect();
    let mut pieces: Vec<Vec<TokenTree>> = Vec::new();
    let mut piece: Vec<TokenTree> = Vec::new();
    let mut angle = 0i32;
    for (i, tt) in toks.iter().enumerate() {
        match tt {
            TokenTree::Punct(p) if p.as_char() == '<' => angle += 1,
            TokenTree::Punct(p) if p.as_char() == '>' => {
                let arrow = i > 0
                    && matches!(&toks[i - 1], TokenTree::Punct(prev)
                        if prev.as_char() == '-' && prev.spacing() == Spacing::Joint);
                if !arrow {
                    angle -= 1;
                }
            }
            TokenTree::Punct(p) if p.as_char() == ',' && angle == 0 => {
                pieces.push(std::mem::take(&mut piece));
                continue;
            }
            _ => {}
        }
        piece.push(tt.clone());
    }
    if !piece.is_empty() {
        pieces.push(piece);
    }

    let mut params = Vec::new();
    for piece in pieces {
        if piece
            .iter()
            .any(|tt| matches!(tt, TokenTree::Ident(id) if id == "self"))
        {
            return Err(Error {
                span: piece[0].span(),
                msg: format!(
                    "rahti: `{name}` takes `self`, and a component is a free function.\n  \
                     Props are plain arguments."
                ),
            });
        }
        // The pattern sits before the first `:`; its last identifier is the
        // name, which steps over a `mut`.
        let colon = piece
            .iter()
            .position(|tt| matches!(tt, TokenTree::Punct(p) if p.as_char() == ':'));
        let pattern = &piece[..colon.unwrap_or(piece.len())];
        let ident = pattern.iter().rev().find_map(|tt| match tt {
            TokenTree::Ident(id) if *id != "mut" => Some(id.clone()),
            _ => None,
        });
        let ty: TokenStream = colon
            .map(|colon| piece[colon + 1..].iter().cloned().collect())
            .unwrap_or_default();
        match ident {
            Some(id) => params.push((id, ty)),
            None => {
                return Err(Error {
                    span: piece[0].span(),
                    msg: format!(
                        "rahti: `{name}` has a parameter with no name for a prop to \
                         reach.\n  A component takes its props as plain named arguments."
                    ),
                });
            }
        }
    }
    Ok(params)
}

/// Whether `ty` contains borrowed lifetimes (`&`, `'_`) or `impl Trait`, which
/// cannot be checked inside a standalone `const _: () = { ...::<#ty>() };`.
fn has_uncheckable_default(ty: &TokenStream) -> bool {
    let mut iter = ty.clone().into_iter().peekable();
    while let Some(tt) = iter.next() {
        match tt {
            TokenTree::Punct(p) if p.as_char() == '&' => return true,
            TokenTree::Punct(p) if p.as_char() == '\'' => {
                if matches!(iter.peek(), Some(TokenTree::Ident(_))) {
                    return true;
                }
            }
            TokenTree::Ident(id) if id == "impl" => return true,
            TokenTree::Group(g) if has_uncheckable_default(&g.stream()) => return true,
            _ => {}
        }
    }
    false
}

/// Write `@component "key"` in front of the markup the function returns,
/// and collect that markup.
///
/// Only the tail expression is the component's, the value the function
/// hands back. An `html!` bound to a `let` on the way there is markup this
/// component assembles, not the component itself.
///
/// Branches all count: `if cond { html! { … } } else { html! { … } }`
/// returns one or the other, so both are the component's.
fn stamp_body(
    body: TokenStream,
    key: &str,
    name: &str,
    span: Span,
    returned: &mut Vec<(TokenStream, Group)>,
    statements: &mut TokenStream,
) -> Result<TokenStream, Error> {
    let toks: Vec<TokenTree> = body.into_iter().collect();
    let tail = toks
        .iter()
        .rposition(|tt| matches!(tt, TokenTree::Punct(p) if p.as_char() == ';'))
        .map_or(0, |i| i + 1);

    let stamped = stamp(
        toks[tail..].iter().cloned().collect(),
        key,
        Rule::Every,
        returned,
    );
    if !returned.is_empty() {
        let mut out: TokenStream = toks[..tail].iter().cloned().collect();
        *statements = out.clone();
        out.extend(stamped);
        return Ok(out);
    }

    // No markup in the tail: the function ends in `return html! { … };`, or
    // it does not build markup at all.
    let all: TokenStream = toks.iter().cloned().collect();
    let stamped = stamp(all, key, Rule::AfterReturn, returned);
    if !returned.is_empty() {
        // Capture any statements preceding the top-level `return html! { … };`
        // so client components keep their local bindings for computed `@{…}` props.
        if let Some(ret_pos) = toks.iter().enumerate().position(|(i, tt)| {
            matches!(tt, TokenTree::Ident(id) if id == "return") && is_html_call(&toks, i + 1)
        }) {
            *statements = toks[..ret_pos].iter().cloned().collect();
        }
        return Ok(stamped);
    }

    Err(Error {
        span,
        msg: format!(
            "rahti: `{name}` is a `#[component]`, so it has to end with the markup it \
             renders.\n  Finish it with an `html!` block — the way a React component ends \
             in its `return`.\n  Building the markup into a `let` first hides it from the \
             attribute, which then has nothing to read."
        ),
    })
}

/// Which `html!` invocations are the function's own markup.
#[derive(Clone, Copy)]
enum Rule {
    /// Every one in this run of tokens.
    Every,
    /// Only those written directly after `return`.
    AfterReturn,
}

/// Whether the tokens at `i` are `html ! { … }`.
fn is_html_call(toks: &[TokenTree], i: usize) -> bool {
    matches!(&toks[i], TokenTree::Ident(ident) if ident == "html")
        && matches!(toks.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!')
        && matches!(toks.get(i + 2), Some(TokenTree::Group(_)))
}

/// Rewrite `html! { … }` into `html! { @component "key" … }`, every one
/// under [`Rule::Every`] and those after `return` under [`Rule::AfterReturn`].
fn stamp(
    stream: TokenStream,
    key: &str,
    rule: Rule,
    found: &mut Vec<(TokenStream, Group)>,
) -> TokenStream {
    let toks: Vec<TokenTree> = stream.into_iter().collect();
    let mut out = TokenStream::new();
    let mut i = 0;
    let mut returning = false;

    while i < toks.len() {
        let take = is_html_call(&toks, i)
            && match rule {
                Rule::Every => true,
                Rule::AfterReturn => returning,
            };
        if take {
            let TokenTree::Group(markup) = &toks[i + 2] else {
                unreachable!("checked by is_html_call");
            };
            found.push((macro_path(&toks, i), markup.clone()));
            out.extend(toks[i..i + 2].iter().cloned());
            out.extend([TokenTree::Group(directive(markup, key))]);
            // An `html!` interpolated inside the markup renders where its
            // value is placed, and is not the component's own.
            i += 3;
            returning = false;
            continue;
        }
        match &toks[i] {
            TokenTree::Group(g) => {
                let inner = stamp(g.stream(), key, rule, found);
                let mut rebuilt = Group::new(g.delimiter(), inner);
                rebuilt.set_span(g.span());
                out.extend([TokenTree::Group(rebuilt)]);
            }
            tt => out.extend([tt.clone()]),
        }
        returning = matches!(&toks[i], TokenTree::Ident(ident) if ident == "return");
        i += 1;
    }
    out
}

/// The path the author wrote the `html!` at `i` by, `html` or
/// `crate::rahti::html`, so a client component's definition expands through
/// the same import the file uses.
fn macro_path(toks: &[TokenTree], i: usize) -> TokenStream {
    let mut start = i;
    while start >= 2
        && matches!(&toks[start - 1], TokenTree::Punct(p) if p.as_char() == ':')
        && matches!(&toks[start - 2], TokenTree::Punct(p) if p.as_char() == ':')
    {
        start -= 2;
        match start.checked_sub(1).map(|at| &toks[at]) {
            Some(TokenTree::Ident(ident)) if ident != "return" => start -= 1,
            _ => break,
        }
    }
    toks[start..=i].iter().cloned().collect()
}

/// A copy of the markup group with `@component "key"` written in front.
fn directive(markup: &Group, key: &str) -> Group {
    let mut stream = quote! { @component #key };
    stream.extend(markup.stream());
    let mut group = Group::new(markup.delimiter(), stream);
    group.set_span(markup.span());
    group
}

/// The name of the function the attribute was written on.
fn function_name(toks: &[TokenTree]) -> Result<String, Error> {
    let keyword = toks
        .iter()
        .position(|tt| matches!(tt, TokenTree::Ident(id) if id == "fn"))
        .ok_or_else(|| Error {
            span: span_of(toks),
            msg: "rahti: `#[component]` goes on a function.\n  \
                  A component is a `fn` that takes its props and returns `Html`."
                .into(),
        })?;

    match toks.get(keyword + 1) {
        Some(TokenTree::Ident(name)) => Ok(name.to_string()),
        _ => Err(Error {
            span: toks[keyword].span(),
            msg: "rahti: expected a name after `fn`.".into(),
        }),
    }
}

/// Components are PascalCase, as in React — and as everywhere else that
/// writes them, so that a call reads as markup rather than as a helper.
fn check_pascal_case(name: &str, toks: &[TokenTree]) -> Result<(), Error> {
    if name.starts_with(|c: char| c.is_uppercase()) {
        return Ok(());
    }
    let span = toks
        .iter()
        .find(|tt| matches!(tt, TokenTree::Ident(id) if id == name))
        .map_or_else(|| span_of(toks), |tt| tt.span());

    Err(Error {
        span,
        msg: format!(
            "rahti: a component is named in PascalCase, and `{name}` is not.\n  \
             Rename it to `{}` — the capital is what separates a component from an \
             ordinary function at the call site.",
            pascal_case(name)
        ),
    })
}

/// A component that returns anything else has no markup to render, and the
/// error rustc would give for it points into expanded code.
fn check_returns_html(toks: &[TokenTree], name: &str) -> Result<(), Error> {
    let arrow = toks.windows(2).any(|pair| {
        matches!(&pair[0], TokenTree::Punct(p) if p.as_char() == '-')
            && matches!(&pair[1], TokenTree::Punct(p) if p.as_char() == '>')
    });
    if arrow {
        return Ok(());
    }
    Err(Error {
        span: span_of(toks),
        msg: format!(
            "rahti: `{name}` returns nothing, so it cannot be a component.\n  \
             Give it `-> Html` and end it with the markup it renders."
        ),
    })
}

fn pascal_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut capitalize = true;
    for c in name.chars() {
        if c == '_' {
            capitalize = true;
            continue;
        }
        if capitalize {
            out.extend(c.to_uppercase());
            capitalize = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn span_of(toks: &[TokenTree]) -> Span {
    toks.first().map_or_else(Span::call_site, |tt| tt.span())
}

/// Report a failure as an item, since that is where the attribute sits.
///
/// `Error::to_compile_error` wraps the call in a block, which only parses in
/// expression position — where `html!` lives, and where this does not.
///
/// `default` is the code of the attribute that refused, for a message that
/// names none of its own.
pub fn to_compile_error_item(err: &Error, default: &str) -> TokenStream {
    let msg = rahti_js::explain::coded(&err.msg, default);
    quote::quote_spanned! { err.span => ::core::compile_error!(#msg); }
}

//! The `html!` macro and the `#[component]` attribute.
//!
//! `html!` compiles HTML written inline in Rust into a single `String` build.
//! Static markup is folded into one `push_str` per run, so a page with no
//! interpolation costs exactly one allocation and one copy.
//!
//! `#[component]` marks a function as a component, called as `<Card>`: a
//! server component, rendered where its tag stands, or a client component,
//! which `html!` writes as `<x-card>` and the browser renders from its
//! definition.
//!
//! Generated code refers to `::rahti::{Html, Render}` — an absolute path, so
//! it resolves in any crate that depends on `rahti`, not only in the app.
//! That is what lets components ship as an ordinary library.

mod attribute;
mod authoring;
mod component;
mod job;
mod names;
mod parse;
mod props;
mod rpc;
mod rpc_calls;
mod rpc_shapes;
mod socket;
mod state_types;

#[cfg(test)]
#[path = "tests/emit.rs"]
mod lib_tests;

#[cfg(test)]
#[path = "tests/agent_mistakes.rs"]
mod agent_mistakes;

use parse::{Kind, Op, Parsed, TagAttr};
use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use rahti_js::template;

/// Build an `Html` value from a template written as Rust tokens.
///
/// ```ignore
/// html! {
///     <main class="prose">
///         <h1>@{title}</h1>
///         <p>"Seen "{views}" times — it's that simple."</p>
///         @{children}
///     </main>
/// }
/// ```
///
/// Markup is tokens, so Rust tooling reads all of it; only a `<script>` or
/// `<style>` body is a string — one raw literal, `<script>r##"…"##</script>` —
/// so JavaScript and CSS arrive as written. A template written as one string
/// is refused with the form to write.
///
/// - text — a quoted string, written to the page as it is, and a quoted
///   attribute value of an element the same. Character references such as
///   `&amp;` are left alone; a bare `&` is escaped. A brace
///   reference — `&#123;`, `&lbrace;` and the rest — is written `&#123;`, which
///   the runtime reads as a brace of text rather than the start of one of its
///   expressions.
/// - `{expr}` — the client runtime's, in text or as an attribute value
///   (`hidden={!open}`); a handler is one too (`onclick={save()}`). Its source
///   is copied into the template as written and compiled into the client
///   registry, where the runtime finds it by that source. A dollar sign
///   directly before a text binding — `"$"{price}`, or a value ending in one —
///   is written as a binding of its own, `{"$"}{price}`, because the runtime
///   keeps `${` as literal text.
/// - `@{expr}` — Rust, rendered here. Any value implementing
///   `::rahti::Render`. Escaped in both text and attribute position, braces
///   included; an `Html` value passes through raw. `@{children}` places the
///   `children: Html` argument: what sits between a server component's
///   tags, or the page a `layout.rs` wraps.
/// - `<Card title="…">…</Card>`: a tag starting with a capital letter calls
///   the component of that name in scope. For a server component, props are
///   its parameters, written as literals or `@{expr}`; the children between
///   the tags become its `children` argument, and a self-closing tag passes
///   none.
/// - `<Card label="…" on_pick={…}>…</Card>` for a client component is
///   written to the page as `<x-card>`, whose definition the page that
///   renders the tag carries. A literal is a string prop, `{…}` a client
///   one, and `@{expr}` a server value serialized for the prop and checked
///   against the component's parameter of that name. The children are
///   written here and read this template's scope; the component places them
///   with `@{children}`.
/// - `<>…</>`: a fragment, several sibling roots for a server component.
/// - `<script>` and `<style>` hold text, not markup: each body is one raw
///   string, always `r##"…"##`, emitted as written. `@{expr}` inside a
///   `<script>` is the one exception: the value reaches the script as
///   `__pp_server[i]`, carried in its `pp-data`.
///
/// What the template is decides what it expands to. A route file's template
/// (a page, layout, error or 404) and server markup render per request into
/// an `Html` that carries the client definitions its tags name. A client
/// component's template, which `#[component]` hands here, holds no server
/// value and is one `static` definition.
#[proc_macro]
pub fn html(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let file = proc_macro::Span::call_site().file();
    match parse::parse_all(input.into())
        .and_then(|parsed| expand(parsed, &file).map_err(|error| vec![error]))
    {
        Ok(expanded) => expanded.into(),
        Err(errors) => {
            let errors = errors.iter().map(|error| error.to_compile_error());
            quote::quote! { { #(#errors);* } }.into()
        }
    }
}

/// The shape of every struct of the application a generated module can
/// name, as types the compiler follows a read through.
///
/// `rahti-build` writes one call to this at the end of the generated
/// `src/routes.rs`. It expands to a module implementing `rahti::shape::Shape`
/// for each struct the build listed, which is what lets `html!` have a field
/// read off a server value checked against that value's own Rust type.
#[proc_macro]
pub fn shapes(_input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    match rpc_shapes::Shapes::crate_wide() {
        Some(shapes) if shapes.has_structs() => state_types::crate_shapes(&shapes).into(),
        _ => proc_macro::TokenStream::new(),
    }
}

/// Turn a function into a component.
///
/// ```ignore
/// #[component]
/// pub fn UserCard(name: &str, children: Html) -> Html {
///     html! {
///         <article class="user-card">
///             <h2>@{name}</h2>
///             @{children}
///         </article>
///     }
/// }
/// ```
///
/// The function takes its props as ordinary arguments and returns the single
/// parent element `html!` already requires. In markup it is called as a tag —
/// `<UserCard name="Ada"><Badge text="Rust" /></UserCard>` — where the props
/// are named attributes and whatever sits between the tags becomes the
/// `children: Html` argument, placed with `@{children}`. It is still an ordinary
/// function, which is the form expression contexts use:
/// `@{Html::concat(users.iter().map(|u| UserCard(u, Html::empty())))}`.
///
/// A component whose markup has a `<script>` or reads `pp.props` is a client
/// component instead: its template is sent once, as its definition, and its
/// tag is `<x-user-card>`. Its parameters are its props, owned and
/// serializable, and calling the function renders that tag.
#[proc_macro_attribute]
pub fn component(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    let file = proc_macro::Span::call_site().file();
    let original: TokenStream = item.clone().into();

    match attribute::expand(attr.into(), item.into(), &file) {
        Ok(expanded) => expanded.into(),
        Err(err) => {
            // Emit the function alongside the error: whatever else refers to
            // it still resolves, so the one real problem is the one reported.
            let mut out =
                attribute::to_compile_error_item(&err, rahti_js::explain::default::COMPONENT);
            out.extend(original);
            out.into()
        }
    }
}

/// Let the browser call this function.
///
/// ```ignore
/// #[rpc]
/// pub async fn greet(name: String) -> Greeting {
///     Greeting { message: format!("Hello, {name}") }
/// }
/// ```
///
/// From a page's `<script>`, that function is one call away:
///
/// ```js
/// const greeting = await pp.rpc("greet", { name: "Ada" });
/// ```
///
/// The client POSTs to the URL the page is already on, so an `#[rpc]` belongs
/// beside the markup that calls it: in the `page.rs` whose URL it is, or in
/// the `src/components/` file that owns the button. `rahti-build` finds it in
/// either place and gives that URL a POST handler that dispatches by name.
///
/// A component has no URL of its own — it renders wherever it is called — so
/// its rpcs go in one dispatcher every page falls through to. That makes the
/// names app-wide: two components cannot share one, and neither can a
/// component and a page.
///
/// Arguments are read out of the payload by the parameter's own name, so they
/// have to be owned types serde can build: `String`, not `&str`. Returning
/// `rahti::Result<T>` is the fallible form — an `Err` reaches the browser as
/// its status and its message, which is what `pp.rpc` throws.
///
/// Two parameter and return types change which wire the call uses, because
/// the client changes wires too:
///
/// - `avatar: RpcFile`, `Option<RpcFile>` or `Vec<RpcFile>` is an upload. A
///   `File` anywhere in the payload makes `pp.rpc` post `FormData` instead of
///   JSON, and the values beside the file come across as text and are read
///   back into their parameters.
/// - `-> TypedRpcStream<T>` sends the answer in pieces, as `text/event-stream`, which
///   the client reads through the `onStream` option rather than by awaiting
///   one value.
///
/// The function itself is left alone. It is still an ordinary function, and
/// the page that declares it can call it while rendering.
#[proc_macro_attribute]
pub fn rpc(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    let original: TokenStream = item.clone().into();

    match rpc::expand(attr.into(), item.into()) {
        Ok(expanded) => expanded.into(),
        Err(err) => {
            // The function still compiles, so the error reported is the one
            // that matters rather than every call site as well.
            let mut out = attribute::to_compile_error_item(&err, rahti_js::explain::default::RPC);
            out.extend(original);
            out.into()
        }
    }
}

/// Let the browser hold a conversation with this function, over a WebSocket.
///
/// ```ignore
/// use rahti::ws::Socket;
///
/// #[socket]
/// pub async fn chat(room: String, mut socket: Socket) -> rahti::Result<()> {
///     while let Some(message) = socket.recv::<String>().await? {
///         socket.send(&message).await;
///     }
///     Ok(())
/// }
/// ```
///
/// From a page's `<script>`:
///
/// ```js
/// const sock = pp.socket("chat", { room: "lobby" }, { onMessage: m => … });
/// sock.send("hello");
/// ```
///
/// Every parameter before the `Socket` arrives in the connection's first
/// frame, read by the parameter's own name — the same payload rules as
/// `#[rpc]`, owned types included. The `Socket` has to be last, the function
/// has to be `async`, and it returns nothing or `rahti::Result<()>`: a socket
/// answers through its frames, not through a return value. `#[socket(auth)]`
/// refuses the handshake with a 401 unless the browser carries a session.
///
/// Socket names are application-wide wherever the function is written — a
/// page, a component, a library — because every connection arrives on one
/// endpoint and is dispatched by name alone.
///
/// Requires the `ws` feature of `rahti`:
/// `rahti = { version = "…", features = ["ws"] }` — which is what
/// `cargo rahti new --ws` writes.
#[proc_macro_attribute]
pub fn socket(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    let original: TokenStream = item.clone().into();

    match socket::expand(attr.into(), item.into()) {
        Ok(expanded) => expanded.into(),
        Err(err) => {
            // The function still compiles, so the error reported is the one
            // that matters rather than every call site as well.
            let mut out =
                attribute::to_compile_error_item(&err, rahti_js::explain::default::SOCKET);
            out.extend(original);
            out.into()
        }
    }
}

/// Run this function after the response, by name, with retries.
///
/// ```ignore
/// use rahti::{job, jobs::JobError};
///
/// #[job(attempts = 5, timeout_secs = 20)]
/// pub async fn send_receipt(order_id: i64) -> Result<(), JobError> {
///     Ok(())
/// }
/// ```
///
/// The function stays an ordinary function. Its name also gains
/// `send_receipt::enqueue(order.id).await?`, `enqueue_unique`, `request` for a
/// transactional insert, `payload` for a schedule, and `NAME` — so a misspelled
/// job and a mistyped argument are compile errors on the caller.
///
/// A job is `async`, lives in `src/jobs.rs` or under `src/jobs/`, takes owned
/// parameters that serialize, and returns nothing, `Result<(), JobError>`, or
/// `rahti::Result<()>`. `attempts`, `timeout_secs`, `backoff_ms` and
/// `max_backoff_ms` override the queue's policy; `name = "…"` pins the stored
/// name so the function can be renamed. `rahti::jobs::Jobs::install` starts
/// the workers.
#[proc_macro_attribute]
pub fn job(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    let file = proc_macro::Span::call_site().file();
    let original: TokenStream = item.clone().into();

    match job::expand(attr.into(), item.into(), &file) {
        Ok(expanded) => expanded.into(),
        Err(err) => {
            // The function still compiles, so the error reported is the one
            // that matters rather than every call site as well.
            let mut out = attribute::to_compile_error_item(&err, rahti_js::explain::default::JOB);
            out.extend(original);
            out.into()
        }
    }
}

/// What `html!` makes of a parsed template, by what the template is.
fn expand(mut parsed: Parsed, file: &str) -> Result<TokenStream, parse::Error> {
    let kind = template::kind(file, &parsed);
    template::check(&parsed, kind, file)?;
    if template::is_loading_file(file) && kind == Kind::Route {
        template::mark_server_only(&mut parsed.ops);
    }
    let mut nested = Vec::new();
    if kind == Kind::Client {
        let params = std::mem::take(&mut parsed.params);
        nested = template::into_client(&mut parsed.ops, &params, &mut parsed.client_code).nested;
    }
    let sources = std::mem::take(&mut parsed.client_code);

    let read = [sources.as_slice(), parsed.nested_code.as_slice()].concat();
    if kind == Kind::Route {
        check_route_props(&read)?;
    }

    // A name the code reads and nothing supplies. A route file's template
    // is checked when it holds the file's script: a template a helper in the
    // same file builds reads that script's names, which it cannot see.
    if kind == Kind::Client || (kind == Kind::Route && parsed.has_script) {
        names::check(&read)?;
    }
    check_hooks(&read)?;

    // A script's function is named after its component, or its route file,
    // so a stack frame in the client registry says which one threw.
    let block = match kind {
        Kind::Client => parsed
            .forced_component
            .as_deref()
            .map(|key| key.rsplit('#').next().unwrap_or(key).to_string()),
        Kind::Route => component::identifier(file),
        Kind::Server => None,
    };
    // What a runtime message names the code's component by: a client
    // component's `file#Function`, a route file's path.
    let owner = match kind {
        Kind::Client => parsed.forced_component.clone().unwrap_or_default(),
        Kind::Route => component::route_file(file),
        Kind::Server => String::new(),
    };
    let mut registrations = register(&sources, block.as_deref(), &owner)?;
    if let Some(path) = rpc_shapes::current_file() {
        register_calls(&mut registrations, &parsed.ops, &path, &owner);
    }
    locate_script_values(&mut parsed.ops);
    let probes = state_types::check(&sources)?;
    ask_about_seeds(&mut parsed.ops, &probes);
    // A prop given a call that can never give it a function.
    props::check_calls(&sources)?;
    state_types::report(&sources);

    STATICS.take();
    if kind == Kind::Client {
        let key = parsed.forced_component.clone().unwrap_or_default();
        let definition = definition(parsed.ops, &key, &nested)?;
        return Ok(quote! {{ #registrations #definition }});
    }
    let mut ops = parsed.ops;
    template::share_repeated(&mut ops);
    let fixed = fixed_placement(&ops);
    let mut block =
        if let Some(condition) = segment_condition(&ops, parsed.forced_component.is_some()) {
            emit_segments(ops, condition)
        } else {
            emit(ops)
        };
    // A route file's template is an entry of the route, named by its file.
    if kind == Kind::Route {
        block = quote! { (#block).__route(#owner) };
    }
    if let Some(condition) = fixed {
        block = prepare(block, condition);
    }
    let record = template_record();
    Ok(quote! {{ #record #registrations #block }})
}

/// Refuses a read of `pp.props` in a route file's template, which no tag
/// gives any.
fn check_route_props(sources: &[parse::ClientSource]) -> Result<(), parse::Error> {
    let Some((index, prop, at)) = rahti_js::route_props(sources) else {
        return Ok(());
    };
    let locator = rpc_calls::Locator::new(&sources[index]);
    Err(parse::Error {
        span: locator.span(&at),
        msg: authoring::props_in_route(prop.as_deref(), &locator.line_at(at.start)),
    })
}

/// Refuses the first `pp.name` the code reads that a script's `pp` does not
/// hold.
fn check_hooks(sources: &[parse::ClientSource]) -> Result<(), parse::Error> {
    for source in sources {
        let code = match source.kind {
            parse::ClientKind::Script => rahti_js::Code::Script,
            parse::ClientKind::Handler => rahti_js::Code::Handler,
            parse::ClientKind::Expression => rahti_js::Code::Expression,
        };
        if let Some((name, span)) = rahti_js::hooks::unknown_hooks(code, &source.source)
            .into_iter()
            .next()
        {
            let locator = rpc_calls::Locator::new(source);
            return Err(parse::Error {
                span: locator.span(&span),
                msg: rahti_js::hooks::refusal(&name, &locator.line_at(span.start)),
            });
        }
    }
    Ok(())
}

/// Keep the static fast path when every nested tag is a browser component.
/// Rust resolves imported names, aliases and the rendering kind of each tag.
fn definition(
    ops: Vec<Op>,
    key: &str,
    nested: &[template::NestedCall],
) -> Result<TokenStream, parse::Error> {
    let mut builder = DefinitionBuilder {
        template: String::new(),
        imports: Vec::new(),
        calls: nested,
    };
    let composed = builder.write(ops)?;
    let template = builder.template;
    if nested.is_empty() {
        return Ok(quote! {
            static __RAHTI_DEFINITION: ::rahti::client::Definition = ::rahti::client::Definition {
                key: #key, template: #template, imports: &[], compose: None,
            };
            ::rahti::inventory::submit! { ::rahti::client::RegisteredDefinition(&__RAHTI_DEFINITION) }
            &__RAHTI_DEFINITION
        });
    }
    let items = builder.imports.iter().map(|(_, item)| item);
    let imports = builder.imports.iter().map(|(tag, item)| {
        quote! { (#tag, ::rahti::client::nested_definition::<#item> as fn() -> &'static ::rahti::client::Definition) }
    });
    Ok(quote! {
        const __RAHTI_MIXED: bool = false #(|| <#items as ::rahti::client::Nests>::CLIENT.is_none())*;
        static __RAHTI_DEFINITION: ::rahti::client::Definition = ::rahti::client::Definition {
            key: #key,
            template: #template,
            imports: if __RAHTI_MIXED { &[] } else { &[#(#imports),*] },
            compose: if __RAHTI_MIXED { Some(|| #composed) } else { None },
        };
        ::rahti::inventory::submit! { ::rahti::client::RegisteredDefinition(&__RAHTI_DEFINITION) }
        &__RAHTI_DEFINITION
    })
}

struct DefinitionBuilder<'a> {
    template: String,
    imports: Vec<(String, proc_macro2::Ident)>,
    calls: &'a [template::NestedCall],
}

impl DefinitionBuilder<'_> {
    fn write(&mut self, ops: Vec<Op>) -> Result<TokenStream, parse::Error> {
        let mut parts = Vec::new();
        for op in ops {
            match op {
                Op::Static(markup) => {
                    self.template.push_str(&markup);
                    parts.push(quote! { ::rahti::Html::from_raw(#markup.into()) });
                }
                Op::ClientTag(tag) => {
                    let mut open = String::new();
                    for piece in template::client_tag_pieces(&tag) {
                        open.push_str(&piece.map_err(|prop| parse::Error {
                            span: prop_span(prop),
                            msg: authoring::server_value_in_client(parse::ServerUse::Script),
                        })?);
                    }
                    self.template.push_str(&open);
                    let call = tag.nested.map(|index| (index, &self.calls[index]));
                    let close = format!("</{}>", tag.name);
                    let name = tag.name;
                    if let Some((_, call)) = call
                        && !self.imports.iter().any(|(known, _)| *known == name)
                    {
                        self.imports.push((name.clone(), call.name.clone()));
                    }
                    let children = self.write(tag.children.unwrap_or_default())?;
                    self.template.push_str(&close);
                    let Some((index, call)) = call else {
                        parts.push(quote! { ::rahti::Html::concat([::rahti::Html::from_raw(#open.into()), #children, ::rahti::Html::from_raw(#close.into())]) });
                        continue;
                    };
                    let item = &call.name;
                    let server = if call.instance {
                        let slot = format!(r#"<slot name="rahti-part-{index}"></slot>"#);
                        quote! { ::rahti::Html::from_raw(#slot.into()) }
                    } else if call.client_only {
                        quote! { unreachable!() }
                    } else {
                        let fields = call
                            .props
                            .iter()
                            .map(|(prop, value)| quote! { #prop: #value, });
                        let child = call
                            .children
                            .then(|| quote! { children: __rahti_nested_children, });
                        quote! {{
                            #[allow(clippy::needless_update)]
                            let html = #item::__rahti_call(#item, #item { #(#fields)* #child ..::core::default::Default::default() });
                            html
                        }}
                    };
                    parts.push(quote! {{
                        let __rahti_nested_children = #children;
                        if let Some(definition) = <#item as ::rahti::client::Nests>::CLIENT {
                            let mut uses = ::rahti::client::Uses::new();
                            uses.tag(#name, definition);
                            ::rahti::Html::concat([::rahti::Html::__using(#open.into(), uses), __rahti_nested_children, ::rahti::Html::from_raw(#close.into())])
                        } else { #server }
                    }});
                }
                Op::ScriptData(values) if values.is_empty() => {}
                _ => {
                    return Err(parse::Error {
                        span: proc_macro2::Span::call_site(),
                        msg: authoring::server_value_in_client(parse::ServerUse::Script),
                    });
                }
            }
        }
        Ok(if parts.is_empty() {
            quote! { ::rahti::Html::empty() }
        } else {
            quote! { ::rahti::Html::concat([#(#parts),*]) }
        })
    }
}

/// Where a tag's prop is written.
fn prop_span(prop: &parse::ClientProp) -> proc_macro2::Span {
    match prop {
        parse::ClientProp::Literal { span, .. }
        | parse::ClientProp::Binding { span, .. }
        | parse::ClientProp::Server { span, .. }
        | parse::ClientProp::Spread { span, .. } => *span,
    }
}

/// The Rust item a client tag names, spanned to the tag, so a tag no item
/// in scope answers is reported where it is written. `None` for
/// `x-dynamic`, which renders whichever component its `is` names.
fn tag_item(tag: &parse::ClientTag) -> Option<proc_macro2::Ident> {
    let name = template::tag_component(&tag.name)?;
    Some(proc_macro2::Ident::new(&name, tag.span))
}

/// The absence of arguments at the call site alone is insufficient:
/// omitted props can run arbitrary Default implementations.
fn fixed_placement(ops: &[Op]) -> Option<TokenStream> {
    let mut names = Vec::new();
    for op in ops {
        match op {
            Op::Static(_) => {}
            Op::Component(call)
                if call.props.is_empty() && call.client.is_empty() && call.children.is_none() =>
            {
                names.push(&call.name)
            }
            _ => return None,
        }
    }
    Some(quote! { true #(&& <#names as ::rahti::client::Required>::FIXED)* })
}

fn prepare(block: TokenStream, condition: TokenStream) -> TokenStream {
    quote! {{
        let __rahti_render = || #block;
        if !cfg!(debug_assertions) && #condition {
            static STORAGE: ::std::sync::OnceLock<::rahti::client::PreparedMarkup> = ::std::sync::OnceLock::new();
            ::rahti::Html::__prepare(&STORAGE, __rahti_render)
        } else {
            __rahti_render()
        }
    }}
}

// Keep the plan inline for up to four values. Short literal runs are
// cheaper to write directly. A tag can only enter the shared initializer
// after its generated companion proves that it performs no request work.
fn segment_condition(ops: &[Op], component: bool) -> Option<TokenStream> {
    if matches!(ops, [Op::Component(_)]) {
        return None;
    }
    let mut nested = false;
    let mut values = 0;
    let mut bytes = 0;
    let mut names = Vec::new();
    for op in ops {
        match op {
            Op::Static(s) => bytes += s.len(),
            Op::Text(_) | Op::Attr { .. } => values += 1,
            Op::Component(call)
                if call.props.is_empty() && call.client.is_empty() && call.children.is_none() =>
            {
                names.push(&call.name);
            }
            Op::Children if !component => return None,
            Op::Children | Op::Component(_) => {
                nested = true;
                values += 1;
            }
            _ => return None,
        }
    }
    if !(1..=4).contains(&values)
        || (!nested && names.is_empty() && bytes < 192 && !(component && values == 1))
    {
        return None;
    }
    Some(quote! { true #(&& <#names as ::rahti::client::Required>::FIXED)* })
}

// Emit the normal operations once, retaining the cuts between complete
// dynamic writes. Only static operations can appear in the initializer.
// Keep the same hot-template indices and the same Rust expression sites.
fn emit_segments(ops: Vec<Op>, condition: TokenStream) -> TokenStream {
    let mut emitter = Emitter::default();
    let mut runs = Vec::new();
    let mut values = Vec::new();
    let mut attributes = false;
    let mut nested = false;
    for op in ops {
        let child = matches!(&op, Op::Children)
            || matches!(&op, Op::Component(c)
            if !c.props.is_empty() || !c.client.is_empty() || c.children.is_some());
        if child || matches!(op, Op::Text(_) | Op::Attr { .. }) {
            attributes |= matches!(op, Op::Attr { .. });
            emitter.flush();
            runs.push(std::mem::take(&mut emitter.body));
            if child {
                nested = true;
                let index = values.len();
                let call = match op {
                    Op::Component(call) => component_call(call),
                    Op::Children => quote! { children },
                    _ => unreachable!(),
                };
                values.push(quote! {
                    __rahti_nested.write(#index, &#call, &mut __rahti, &mut __rahti_uses);
                });
            } else {
                emitter.op(op);
                values.push(std::mem::take(&mut emitter.body));
            }
        } else {
            emitter.op(op);
        }
    }
    emitter.flush();
    runs.push(emitter.body);
    let hint = emitter.statics + emitter.values * 24;
    let mut writes = TokenStream::new();
    for (index, run) in runs.iter().enumerate() {
        writes.extend(quote! {
            if let Some(plan) = __rahti_plan {
                plan.append(#index, &mut __rahti, &mut __rahti_uses, &mut __rahti_joined);
            } else {
                #run
            }
        });
        if let Some(value) = values.get(index) {
            writes.extend(quote! {
                #value
                __rahti_ends[#index] = __rahti.len();
            });
        }
    }
    let (start, finish) = if nested {
        (
            quote! { let mut __rahti_nested = ::rahti::client::Nested::default(); },
            quote! { __rahti_nested.finish(__rahti, __rahti_uses, __rahti_plan, __rahti_ends) },
        )
    } else {
        (
            quote! {},
            quote! { ::rahti::Html::__segmented(__rahti, __rahti_uses, __rahti_plan, __rahti_ends) },
        )
    };
    quote! {{
        #start
        let __rahti_plan = if !cfg!(debug_assertions) && #condition {
            static __RAHTI_SEGMENT_PLAN: ::std::sync::OnceLock<::rahti::client::SegmentPlan> = ::std::sync::OnceLock::new();
            Some(__RAHTI_SEGMENT_PLAN.get_or_init(|| ::rahti::client::SegmentPlan::new([
                #({
                    let mut __rahti = ::std::string::String::new();
                    let mut __rahti_uses = ::rahti::client::Uses::new();
                    #runs
                    ::rahti::Html::__using(__rahti, __rahti_uses)
                }),*
            ], #attributes)))
        } else {
            None
        };
        let mut __rahti = ::std::string::String::with_capacity(
            __rahti_plan.map_or(#hint, |plan| plan.capacity())
        );
        let mut __rahti_uses = ::rahti::client::Uses::new();
        let mut __rahti_joined = false;
        let mut __rahti_ends = [0usize; 4];
        #writes
        #finish
    }}
}

/// The code a server or route template renders with.
fn emit(ops: Vec<Op>) -> TokenStream {
    let mut emitter = Emitter::default();
    // A template that is one component tag and nothing else is that
    // component's markup: it is handed on as the component returned it,
    // with no buffer of the template's own to copy it into.
    if let [Op::Component(_)] = ops.as_slice() {
        let Some(Op::Component(call)) = ops.into_iter().next() else {
            unreachable!("matched above");
        };
        return component_call(call);
    }
    emitter.ops(ops);
    emitter.finish()
}

/// One template's code, as it is built.
#[derive(Default)]
struct Emitter {
    body: TokenStream,
    pending: String,
    statics: usize,
    values: usize,
    /// Whether the template places a value or writes a client tag, and so
    /// has uses to carry.
    uses: bool,
}

impl Emitter {
    fn ops(&mut self, ops: Vec<Op>) {
        for op in ops {
            self.op(op);
        }
    }

    fn flush(&mut self) {
        self.statics += flush(&mut self.pending, &mut self.body);
    }

    fn op(&mut self, op: Op) {
        if let Op::Static(markup) = &op {
            self.pending.push_str(markup);
            return;
        }
        self.flush();
        self.values += 1;
        match op {
            Op::Static(_) => unreachable!("handled above"),
            Op::Text(expr) => {
                let value = Borrowed::new(&expr);
                let render = value.callee(quote! { ::rahti::Render:: }, "render_into");
                let used = value.callee(quote! { ::rahti::client:: }, "used");
                self.uses = true;
                self.body.extend(quote_spanned! {value.first=>
                    #render(#used(#value, &mut __rahti_uses), &mut __rahti);
                });
            }
            // `name=@{expr}`: the whole attribute, because the value is what
            // says whether there is one. `href=@{None}` writes nothing, and a
            // `false` on an attribute HTML reads by presence writes nothing
            // either; see `rahti::attribute` and `BOOLEAN_ATTRS` in
            // `rahti-js`.
            Op::Attr {
                name,
                expr,
                boolean,
            } => {
                let value = Borrowed::new(&expr);
                let attribute = value.callee(quote! { ::rahti:: }, "attribute");
                self.body.extend(quote_spanned! {value.first=>
                    #attribute(#name, #value, #boolean, &mut __rahti);
                });
            }
            // The attributes of a tag carrying `@{..spread}`, assembled so a
            // later one replaces an earlier one rather than being written
            // beside it.
            Op::OpenTag(attrs) => {
                let mut writes = TokenStream::new();
                for attr in attrs {
                    writes.extend(match attr {
                        TagAttr::Literal {
                            name,
                            value,
                            quoted,
                        } => {
                            // A native handler keeps its inert `pp-on…`
                            // name, as it does written in static markup.
                            let name = if parse::is_native_event_name(&name) {
                                format!("pp-{name}")
                            } else {
                                name
                            };
                            // A bare boolean attribute has no value to carry,
                            // and `name=""` is how HTML spells the same thing.
                            let value = value.unwrap_or_default();
                            if quoted {
                                let value = parse::escape_quoted_attr(&value);
                                quote! { __rahti_attrs.set_quoted(#name, #value); }
                            } else {
                                quote! { __rahti_attrs.set_source(#name, #value); }
                            }
                        }
                        TagAttr::Value {
                            name,
                            expr,
                            boolean,
                        } => {
                            let value = Borrowed::new(&expr);
                            let write = value.callee(quote! { ::rahti::AttrList:: }, "value");
                            quote_spanned! {value.first=>
                                #write(&mut __rahti_attrs, #name, #value, #boolean);
                            }
                        }
                        TagAttr::Spread(expr) => {
                            let value = Borrowed::new(&expr);
                            let spread = value.callee(quote! { ::rahti::AttrList:: }, "spread");
                            quote_spanned! {value.first=>
                                #spread(&mut __rahti_attrs, #value);
                            }
                        }
                    });
                }
                self.body.extend(quote! {
                    {
                        let mut __rahti_attrs = ::rahti::AttrList::new();
                        #writes
                        __rahti_attrs.write_into(&mut __rahti);
                    }
                });
            }
            // A script's server values, as its `pp-data` attribute. The
            // script side has its own trait rather than reusing `Render`: JS
            // source has no HTML escaping, and a string that renders bare in
            // markup needs quoting in a script. See `rahti::RenderJs`.
            Op::ScriptData(values) => {
                let values = values.iter().map(|expr| {
                    let value = Borrowed::new(expr);
                    quote_spanned! {value.first=> #value as &dyn ::rahti::RenderJs }
                });
                self.body.extend(quote! {
                    ::rahti::client::write_script_data(&[#(#values),*], &mut __rahti);
                });
            }
            // `@{…}` inside a data `<script>` body.
            Op::ScriptText(expr) => {
                let value = Borrowed::new(&expr);
                let render = value.callee(quote! { ::rahti::RenderJs:: }, "render_js_into");
                self.body
                    .extend(quote_spanned! {value.first=> #render(#value, &mut __rahti); });
            }
            // `children` is a plain binding, so `@{children}` where there is
            // none fails with rustc's ordinary "cannot find value" error. A
            // layout is called with `<slot />`, where its page goes.
            Op::Children => {
                self.uses = true;
                self.body.extend(quote! {
                    ::rahti::Render::render_into(
                        ::rahti::client::used(&children, &mut __rahti_uses),
                        &mut __rahti,
                    );
                });
            }
            Op::DollarGuard => self.body.extend(quote! {
                ::rahti::guard_binding_dollar(&mut __rahti);
            }),
            Op::Component(call) => {
                self.uses = true;
                let fixed =
                    call.props.is_empty() && call.client.is_empty() && call.children.is_none();
                let name = call.name.clone();
                let mut call = component_call(call);
                if fixed {
                    call = prepare(call, quote! { <#name as ::rahti::client::Required>::FIXED });
                }
                self.body.extend(quote! {
                    ::rahti::Render::render_into(
                        ::rahti::client::used(&#call, &mut __rahti_uses),
                        &mut __rahti,
                    );
                });
            }
            Op::ClientTag(tag) => self.client_tag(tag),
        }
    }

    /// `<x-card …>…</x-card>`: its static pieces, each `@{…}` prop
    /// serialized and checked against the component's props struct, its
    /// children written here and read in this template's scope, and the
    /// component's definition noted for the route's imports.
    fn client_tag(&mut self, tag: parse::ClientTag) {
        self.uses = true;
        let item = tag_item(&tag);
        if let Some(item) = &item {
            let name = &tag.name;
            self.body.extend(quote! {
                __rahti_uses.tag(#name, #item::__rahti_definition);
            });
        }
        for piece in template::client_tag_pieces(&tag) {
            match piece {
                Ok(markup) => self.pending.push_str(&markup),
                Err(parse::ClientProp::Server { name, expr, span }) => {
                    self.flush();
                    let value = Borrowed::new(expr);
                    let attribute = format!(" {name}");
                    let prop = match &item {
                        // A field the struct does not have, or a value of
                        // another type, is reported at the prop.
                        Some(item) => {
                            let field = template::raw_if_keyword(proc_macro2::Ident::new(
                                &name.replace('-', "_"),
                                *span,
                            ));
                            let props = proc_macro2::Ident::new("__rahti_props", *span);
                            quote_spanned! {*span=>
                                ::rahti::client::prop_value(|#props: &#item| &#props.#field, #value)
                            }
                        }
                        None => quote_spanned! {*span=> ::rahti::client::prop(#value) },
                    };
                    self.body.extend(quote! {
                        ::rahti::client::write_prop(#attribute, #prop, &mut __rahti);
                    });
                }
                Err(_) => unreachable!("only a server prop is left to the caller"),
            }
        }
        if let Some(children) = tag.children {
            self.ops(children);
        }
        self.pending.push_str(&format!("</{}>", tag.name));
    }

    fn finish(mut self) -> TokenStream {
        self.flush();
        // Every byte of static markup is known here, and each value written
        // between them is given the room a number or a short string takes: a
        // list row then fills the buffer it was given, where room for the
        // markup alone had it grow and be copied once per row. A value that
        // is a whole page of children outgrows any guess and grows the
        // buffer once.
        const VALUE_ROOM: usize = 24;
        let hint = self.statics + self.values * VALUE_ROOM;
        let body = self.body;
        if self.uses {
            quote! {{
                let mut __rahti = ::std::string::String::with_capacity(#hint);
                let mut __rahti_uses = ::rahti::client::Uses::new();
                #body
                ::rahti::Html::__using(__rahti, __rahti_uses)
            }}
        } else {
            quote! {{
                let mut __rahti = ::std::string::String::with_capacity(#hint);
                #body
                ::rahti::Html::from_raw(__rahti)
            }}
        }
    }
}

/// `<Card …>`: a call through the named-props companion `#[component]`
/// generates beside the function. A struct literal sharing the function's
/// name takes the props in written order, and its `__rahti_call`, which
/// knows the declaration order, hands them to the function. The function is
/// its first argument, so the compiler knows each parameter's type before it
/// reads a prop: a value of another type is reported at that value, and
/// `@{&title}` with `title: String` is passed as the `&str` the parameter
/// takes, as a call would pass it. The tag's children become the `children`
/// field, built by this same emitter; a self-closing tag passes none.
///
/// The literal ends in `..Default::default()`, which is what makes a prop
/// optional: `<Button variant="outline">` fills the one it names and takes
/// the component's defaults for the rest. The cost is that a forgotten prop
/// is not a "missing field" error: it renders the default. A prop whose type
/// has no `Default` reports as an unsatisfied trait bound at the tag's name.
fn component_call(call: parse::ComponentCall) -> TokenStream {
    let name = call.name;
    let mut fields = TokenStream::new();
    // Each prop the tag writes, by its Rust name, for the check that it
    // passes every one its component requires.
    let mut passed: Vec<String> = Vec::new();
    for (prop, value) in call.props {
        passed.push(prop.to_string().trim_start_matches("r#").to_string());
        fields.extend(quote! { #prop: #value, });
    }
    // A `{…}` prop is a parameter like any other, its value the writer's
    // code: a `Prop` or a `Callback` the binding fills. `key` and `pp-ref`
    // are the tag's own, written on the tag the component renders.
    let takes_code = !call.client.is_empty();
    let mut attributes = Vec::new();
    for prop in call.client {
        match &prop {
            parse::ClientProp::Binding { name, source, span } if prop.is_prop() => {
                let field = template::raw_if_keyword(proc_macro2::Ident::new(
                    &name.replace('-', "_"),
                    *span,
                ));
                passed.push(name.replace('-', "_"));
                fields.extend(quote_spanned! {*span=>
                    #field: ::rahti::client::FromBinding::__binding(#source),
                });
            }
            _ => attributes.push(prop),
        }
    }
    if let Some(children) = call.children {
        let block = if let Some(condition) = segment_condition(&children, true) {
            emit_segments(children, condition)
        } else {
            emit(children)
        };
        let field = proc_macro2::Ident::new("children", name.span());
        passed.push("children".to_string());
        fields.extend(quote! { #field: #block, });
    }
    // A tag that names every prop leaves the update with nothing to fill,
    // which clippy reports as `needless_update` at each such call site. The
    // call site cannot tell, so the expression carries the allowance.
    let at = proc_macro2::Span::call_site().located_at(name.span());
    let rendered = quote_spanned! {at=>
        #name::__rahti_call(
            #name,
            #name {
                #fields
                ..::core::default::Default::default()
            },
        )
    };
    let mut check = required_check(&name, &passed);
    if takes_code {
        check.extend(quote_spanned! {at=> ::rahti::client::takes_client_code::<#name>(); });
    }
    match &call.server_only {
        Some(template::ServerOnly::Container(container)) => {
            let check_fn =
                proc_macro2::Ident::new(&format!("renders_in_{}", container.replace('-', "_")), at);
            check.extend(quote_spanned! {at=> ::rahti::client::#check_fn::<#name>(); });
        }
        Some(template::ServerOnly::Loading) => {
            check.extend(quote_spanned! {at=> ::rahti::client::renders_while_loading::<#name>(); });
        }
        None => {}
    }
    let rendered = if attributes.is_empty() {
        rendered
    } else {
        let text = template::client_attributes(&attributes);
        quote_spanned! {at=> ::rahti::client::with_attributes(#rendered, #text) }
    };
    quote_spanned! {at=>
        {
            #check
            #[allow(clippy::needless_update)]
            let __rahti_value = #rendered;
            __rahti_value
        }
    }
}
/// The check that a tag of `name` passes each prop its component requires: a
/// constant, so a tag that leaves one out is refused by rustc, at the tag,
/// with the refusal `#[component]` wrote for that prop. `passed` is each prop
/// the tag writes, by its Rust name.
pub(crate) fn required_check(name: &proc_macro2::Ident, passed: &[String]) -> TokenStream {
    let at = proc_macro2::Span::call_site().located_at(name.span());
    quote_spanned! {at=>
        const _: () = ::rahti::client::require(
            <#name as ::rahti::client::Required>::PROPS,
            &[#(#passed),*],
        );
    }
}

/// `&(expr)` for a server value, located so that the code checking the value
/// is reported at the value.
///
/// Code `quote!` writes is located at the whole `html!` call, so a value of
/// the wrong type had every line of its template underlined. rustc reports
/// an expression from the start of its first token to the end of its last:
/// the `&` is located at the value's first token and the parentheses at its
/// last, and that is the expression as the author wrote it. A function the
/// value is handed to is located the same way ([`Borrowed::callee`]), so
/// rustc has one place to report and no second label for "this call". The
/// names keep the macro's own hygiene; only the location moves.
struct Borrowed {
    first: proc_macro2::Span,
    last: proc_macro2::Span,
    tokens: TokenStream,
}

impl Borrowed {
    fn new(expr: &TokenStream) -> Self {
        let here = |span: proc_macro2::Span| proc_macro2::Span::call_site().located_at(span);
        let mut tokens = expr.clone().into_iter();
        let first = tokens
            .next()
            .map_or_else(proc_macro2::Span::call_site, |token| here(token.span()));
        let last = tokens.last().map_or(first, |token| here(token.span()));
        let mut reference = proc_macro2::Punct::new('&', proc_macro2::Spacing::Alone);
        reference.set_span(first);
        let mut value = proc_macro2::Group::new(proc_macro2::Delimiter::Parenthesis, expr.clone());
        value.set_span(last);
        Self {
            first,
            last,
            tokens: quote! { #reference #value },
        }
    }

    /// `path name`, a function's path, located across the value: its
    /// leading tokens at the value's first token and its name at the last.
    fn callee(&self, path: TokenStream, name: &str) -> TokenStream {
        let path = path.into_iter().map(|mut token| {
            token.set_span(self.first);
            token
        });
        let name = proc_macro2::Ident::new(name, self.last);
        quote! { #(#path)* #name }
    }
}

impl quote::ToTokens for Borrowed {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        self.tokens.to_tokens(tokens);
    }
}

/// The ops a component tag or a client tag holds between its tags.
fn children_of(op: &mut Op) -> Option<&mut Vec<Op>> {
    match op {
        Op::Component(call) => call.children.as_mut(),
        Op::ClientTag(tag) => tag.children.as_mut(),
        _ => None,
    }
}

/// Every script's `@{…}` values, reported at the first line of the script
/// they are written in rather than across the whole multi-line string:
/// `rahti-js` locates them at that string, which a stable macro cannot point
/// inside.
fn locate_script_values(ops: &mut [Op]) {
    for op in ops {
        if let Op::ScriptData(values) = op {
            for value in values {
                *value = at_start(std::mem::take(value));
            }
        } else if let Some(children) = children_of(op) {
            locate_script_values(children);
        }
    }
}

fn at_start(value: TokenStream) -> TokenStream {
    if !proc_macro::is_available() {
        return value;
    }
    value
        .into_iter()
        .map(|mut token| {
            let start: proc_macro2::Span = token.span().unwrap().start().into();
            if let proc_macro2::TokenTree::Group(group) = &token {
                let mut inner =
                    proc_macro2::Group::new(group.delimiter(), at_start(group.stream()));
                inner.set_span(group.span().located_at(start));
                token = proc_macro2::TokenTree::Group(inner);
            } else {
                token.set_span(token.span().located_at(start));
            }
            token
        })
        .collect()
}

/// Writes each question about a server value around that value, where it is
/// evaluated: `expr` becomes `match expr { seed => { question; seed } }`, so
/// the value is still produced once and the compiler sees its type.
fn ask_about_seeds(ops: &mut [Op], probes: &[state_types::SeedProbe]) {
    if probes.is_empty() {
        return;
    }
    let seed = state_types::seed_ident();
    for at in 0..ops.len() {
        let (before, rest) = ops.split_at_mut(at);
        // A script's values follow the tag that carries its key.
        let Op::ScriptData(values) = &mut rest[0] else {
            if let Some(children) = children_of(&mut rest[0]) {
                ask_about_seeds(children, probes);
            }
            continue;
        };
        let Some(Op::Static(tag)) = before.last() else {
            continue;
        };
        for (index, value) in values.iter_mut().enumerate() {
            let questions: Vec<&TokenStream> = probes
                .iter()
                .filter(|probe| {
                    probe.index == index
                        && tag.ends_with(&format!(" {}=\"{}\"", parse::SCRIPT_ATTR, probe.script))
                })
                .map(|probe| &probe.tokens)
                .collect();
            if questions.is_empty() {
                continue;
            }
            let expr = std::mem::take(value);
            *value = quote! {
                match ::core::convert::identity(#expr) {
                    #seed => {
                        #(#questions)*
                        #seed
                    }
                }
            };
        }
    }
}
/// Move accumulated static markup into one `push_str`. Returns its length.
fn flush(pending: &mut String, body: &mut TokenStream) -> usize {
    if pending.is_empty() {
        return 0;
    }
    let chunk = std::mem::take(pending);
    let len = chunk.len();
    // A build with debug assertions writes the piece through the template's
    // record, where a development server can replace its text; a release
    // build writes the literal and carries no record.
    let index = STATICS.with_borrow_mut(|statics| {
        statics.push(chunk.clone());
        statics.len() - 1
    });
    body.extend(quote! {
        #[cfg(debug_assertions)]
        ::rahti::hot::fixed(&mut __rahti, &__RAHTI_TEMPLATE, #index);
        #[cfg(not(debug_assertions))]
        __rahti.push_str(#chunk);
    });
    len
}

thread_local! {
    /// The static markup of the template being expanded, one piece per
    /// [`flush`], in the order the pieces are written.
    static STATICS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The record of a template in a build with debug assertions: where its
/// `html!` is written and every piece of its static markup, which is what a
/// development server replaces when the markup is edited.
fn template_record() -> TokenStream {
    let statics = STATICS.take();
    let (file, line, column) = match rpc_shapes::current_file() {
        Some(file) => {
            let at = proc_macro::Span::call_site();
            (
                file,
                u32::try_from(at.line()).unwrap_or(0),
                u32::try_from(at.column()).unwrap_or(0),
            )
        }
        None => (String::new(), 0, 0),
    };
    quote! {
        #[cfg(debug_assertions)]
        static __RAHTI_TEMPLATE: ::rahti::hot::Template = ::rahti::hot::Template {
            file: #file,
            line: #line,
            column: #column,
            statics: &[#(#statics),*],
        };
        #[cfg(debug_assertions)]
        ::rahti::inventory::submit! { ::rahti::hot::Registered(&__RAHTI_TEMPLATE) }
    }
}

fn render_site(
    file: &str,
    owner: &str,
    span: proc_macro2::Span,
    name: &str,
    tag: bool,
) -> TokenStream {
    let start = span.start();
    let line = start.line;
    let column = start.column + 1;
    let fields = if tag {
        quote! { tag: Some(#name), expression: None }
    } else {
        quote! { tag: None, expression: Some(#name) }
    };
    quote! {
        #[cfg(debug_assertions)]
        ::rahti::inventory::submit! {
            ::rahti::client::RenderSite {
                owner: #owner, file: #file, line: #line, column: #column, #fields
            }
        }
    }
}

fn register_calls(out: &mut TokenStream, ops: &[Op], file: &str, owner: &str) {
    for op in ops {
        let (tag, span, children) = match op {
            Op::Component(call) => (
                template::component_tag(&call.name.to_string()),
                call.name.span(),
                &call.children,
            ),
            Op::ClientTag(tag) => (tag.name.clone(), tag.span, &tag.children),
            _ => continue,
        };
        out.extend(render_site(file, owner, span, &tag, true));
        if let Some(children) = children {
            register_calls(out, children, file, owner);
        }
    }
}

/// Record where a piece of client code was written, for a build with debug
/// assertions only: a development diagnostic names this `file.rs:line` when
/// the code fails on a page, and a release build compiles none of it in.
fn origin(source: &parse::ClientSource, file: &str, line: usize, owner: &str) -> TokenStream {
    let kind = match source.kind {
        parse::ClientKind::Expression => quote! { Expression },
        parse::ClientKind::Handler => quote! { Handler },
        parse::ClientKind::Script => quote! { Script },
    };
    let key = &source.key;
    let line = u32::try_from(line).unwrap_or(0);
    let component = owner;
    let attribute = source.attribute.as_deref().unwrap_or("");
    quote! {
        #[cfg(debug_assertions)]
        ::rahti::inventory::submit! {
            ::rahti::client::ClientOrigin {
                kind: ::rahti::client::ClientKind::#kind,
                key: #key,
                file: #file,
                line: #line,
                component: #component,
                attribute: #attribute,
            }
        }
    }
}

/// Compile every piece of client code a template carries and register it
/// with the page's client registry, which `rahti` serves as
/// `/_rahti/client.js`. The browser runtime runs nothing else, so a binding
/// that is not JavaScript fails here, on the token that wrote it, instead of
/// on the page, and so does a `pp.rpc` call that does not match its
/// `#[rpc]` (see `rpc_calls`). A script that reads nothing of `pp` but its
/// props is registered as one, so the runtime hands it only `props`.
fn register(
    sources: &[parse::ClientSource],
    block: Option<&str>,
    owner: &str,
) -> Result<TokenStream, parse::Error> {
    let mut seen = std::collections::HashSet::new();
    let mut out = TokenStream::new();
    let mut rpc_calls = 0;
    let file = rpc_shapes::current_file();
    for source in sources {
        if let Some(file) = &file {
            out.extend(origin(source, file, source.span.start().line, owner));
            if source.kind == parse::ClientKind::Expression {
                out.extend(render_site(file, owner, source.span, &source.key, false));
            }
        }
        if !seen.insert((source.kind, source.key.clone())) {
            continue;
        }
        let (kind, compiled) = match source.kind {
            parse::ClientKind::Expression => {
                (quote! { Expression }, rahti_js::expression(&source.source))
            }
            parse::ClientKind::Handler => (quote! { Handler }, rahti_js::handler(&source.source)),
            parse::ClientKind::Script => {
                (
                    quote! { Script },
                    rahti_js::component_script(&source.source).map(|script| match block {
                        Some(name) if component::is_valid_js_identifier(name) => script
                            .js
                            .replacen("function (", &format!("function {name}("), 1),
                        _ => script.js,
                    }),
                )
            }
        };
        let js = compiled.map_err(|error| {
            let place = error
                .at
                .map(|at| rpc_calls::Locator::new(source).line_at(at))
                .unwrap_or_default();
            parse::Error {
                span: source.span,
                msg: authoring::not_compiled(source.kind, &error, &place),
            }
        })?;
        // Checked once the code is known to compile, so a syntax error is
        // reported as one rather than as a missing call.
        out.extend(rpc_calls::checks(source, &mut rpc_calls)?);
        let key = &source.key;
        let props_only = source.kind == parse::ClientKind::Script
            && rahti_js::observes_only_props(&source.source);
        out.extend(quote! {
            ::rahti::inventory::submit! {
                ::rahti::client::ClientCode {
                    kind: ::rahti::client::ClientKind::#kind,
                    key: #key,
                    js: #js,
                    props_only: #props_only,
                }
            }
        });
    }
    Ok(out)
}

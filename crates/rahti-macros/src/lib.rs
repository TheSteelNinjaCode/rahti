//! The `html!` macro and the `#[component]` attribute.
//!
//! `html!` compiles HTML written inline in Rust into a single `String` build.
//! Static markup is folded into one `push_str` per run, so a page with no
//! interpolation costs exactly one allocation and one copy.
//!
//! `#[component]` marks a function as a component and names the markup it
//! returns, which is what lets a page be assembled out of pieces instead of
//! written as one block.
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

use parse::{COMPONENT_ATTR, EVENT_OWNER_ATTR, OWNER_ATTR, Op, Parsed, SlotKind, TagAttr};
use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};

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
/// - text — a quoted string, written to the page as it is. Character
///   references such as `&amp;` are left alone; a bare `&` is escaped. A brace
///   reference — `&#123;`, `&lbrace;` and the rest — is sent doubled, as
///   `&amp;#123;`, so the parser leaves it standing and the client runtime
///   reads a reference rather than the start of one of its expressions.
/// - `{expr}` — the client runtime's, in text or as an attribute value
///   (`hidden={!open}`); a handler is one too (`onclick={save()}`). The macro
///   does not read it: its source is copied through and escaped as text, so
///   the runtime finds the expression the author wrote when it reads the
///   element back off the page. A dollar sign directly before a text binding
///   — `"$"{price}`, or a value ending in one — is written as a binding of its
///   own, `{"$"}{price}`, because the runtime keeps `${` as literal text.
/// - `@{expr}` — Rust, rendered here. Any value implementing
///   `::rahti::Render`. Escaped in both text and attribute position; an
///   `Html` value passes through raw. `@{children}` places the `children:
///   Html` argument — what sits between a component's tags, or the page a
///   `layout.rs` wraps.
/// - `<Card title="…">…</Card>` — a tag starting with a capital letter calls
///   the `#[component]` function of that name. Props are its parameters,
///   written as literals or `@{expr}`; the children between the tags become
///   its `children` argument, and a self-closing tag passes none.
/// - `<>…</>` — a fragment: several sibling roots for one block, written
///   between a comment pair, `<!--pp:name-->…<!--/pp-->`, whose open marker
///   carries the block's name when the block has client code, and is
///   `<!--pp:-->` when it has none. No wrapper element is served, so the
///   siblings are direct children of their parent. Allowed as a block's root
///   and as the root of a component tag's children; inside an element,
///   siblings need no wrapper.
/// - `<script>` and `<style>` hold text, not markup: each body is one raw
///   string, always `r##"…"##`, emitted as written — no escaping, and no `{…}`, which in
///   JavaScript is a block and in CSS is a rule. `@{expr}` inside `<script>`
///   is the one exception:
///   the Rust expression is rendered as JavaScript source through
///   `::rahti::RenderJs`, so a page can seed `pp.state(…)` with values known
///   at render rather than fetching them again. `<style>` keeps the raw rule.
///
/// The split follows which side owns the value. A page's own data is known
/// when it renders and is `@{…}`; anything the client runtime holds — state
/// declared in a `<script>`, a value it computes — stays `{…}` and is still
/// there in the HTML for the runtime to bind.
///
/// In a convention file under `app/`, the single parent element of a block
/// with client code is stamped with `pp-component="…"` naming the file it
/// came from; a block with none is named only when markup it places has some. A block whose single
/// parent is `<html>` — a root layout — is named differently: the attribute
/// would make the document itself a component, so a `<template>` carrying it
/// is injected around `@{children}` instead. Writing a `pp-component` anywhere in
/// the block turns both off and leaves the marker where the author put it.
#[proc_macro]
pub fn html(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let file = proc_macro::Span::call_site().file();
    let input: TokenStream = input.into();

    match parse::parse(input) {
        Ok(mut parsed) => {
            let sources = std::mem::take(&mut parsed.client_code);
            // A component script's function is named after its block, so a
            // stack frame in the client registry says which component threw.
            let block = parsed
                .forced_component
                .clone()
                .or_else(|| parsed.within_component.clone())
                .or_else(|| component::identifier(&file));
            // Children with a `<script>` of their own are named after the
            // file's block, or the `#[component]`'s outside a convention
            // file, as `stamp_component_children` names them.
            let child_base = component::identifier(&file).or_else(|| block.clone());
            let child_ids: Vec<String> = match &child_base {
                Some(base) => parsed
                    .block_lines
                    .iter()
                    .map(|&line| rahti_js::template::child_block_id(base, line))
                    .collect(),
                None => Vec::new(),
            };
            let registrations = match register(&sources, block.as_deref(), &child_ids) {
                Ok(registrations) => registrations,
                Err(error) => return error.into(),
            };
            // A name the block's code reads and nothing supplies. The
            // templates written inline in this one's markup read this
            // block's scope too.
            let read = [sources.as_slice(), parsed.nested_code.as_slice()].concat();
            if let Err(error) = names::check(&read) {
                return error.to_compile_error().into();
            }
            let finish = Finish::of(&parsed, &read, block.as_deref(), &file);
            locate_script_values(&mut parsed.ops);
            match state_types::check(&sources) {
                Ok(probes) => ask_about_seeds(&mut parsed.ops, &probes),
                Err(error) => return error.to_compile_error().into(),
            }
            // A prop a component is passed and never reads, and a prop a
            // component reads and can never be given.
            if let Some(shapes) = rpc_shapes::Shapes::current()
                && let Err(error) = props::check_passed(&parsed.ops, &shapes)
            {
                return error.to_compile_error().into();
            }
            let root = parsed
                .forced_component
                .is_some()
                .then_some(parsed.root_attributes.as_deref())
                .flatten();
            if let Err(error) = props::check_read(&sources, root, |source, span| {
                let locator = rpc_calls::Locator::new(source);
                (locator.span(span), locator.line_at(span.start))
            }) {
                return error.to_compile_error().into();
            }
            // A prop given a call that can never give it a function.
            if let Err(error) = props::check_calls(&sources) {
                return error.to_compile_error().into();
            }
            state_types::report(&sources);
            // A block with client code is compiled by the runtime from the
            // DOM, wherever it lands; see `rahti::raise_braces`. A document is
            // not: its children are raised where they are placed.
            let raise = parsed.has_client_code && !parsed.renders_document;
            let (ops, late) = stamp(parsed, &file);
            STATICS.take();
            let block = emit(ops, late.as_ref(), finish);
            let block = if raise {
                quote! { ::rahti::raise_braces(#block) }
            } else {
                block
            };
            let record = template_record(late.as_ref());
            quote! {{ #record #registrations #block }}.into()
        }
        Err(err) => err.to_compile_error().into(),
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
/// The element that comes back is stamped `pp-component="user_card_3b91f0ae"`
/// — the function name, plus a hash of where it is defined — which is how the
/// client runtime tells one block of markup from another. Writing
/// `pp-component` yourself in the markup overrides it.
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
/// - `-> RpcStream` sends the answer in pieces, as `text/event-stream`, which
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

/// A component's name, written into its root's open tag only if the block
/// turns out to write markup it was handed. See [`late_name`].
struct LateName {
    /// Where the attribute goes in the rendered block.
    offset: usize,
    /// The attribute, with its leading space.
    attribute: String,
}

/// The name of a `#[component]` whose block needs none unless a value it
/// writes is markup.
///
/// A name makes the root a boundary of the client runtime: the scope a
/// `{…}` binding, a handler, a script or forwarded props are read in. A
/// block with none of those, whose values are text, is markup like any
/// other, and naming it costs the page an attribute for every instance and
/// the browser a component to mount for each. Only a value that is itself
/// markup — `@{children}`, the `Html` a helper built — can hold a binding
/// that reads this component's scope, and that is known when the block
/// renders, so the name is written then.
///
/// `None` when the block is named as written: it has client code, or a
/// spread, which may carry a caller's bindings onto the root.
fn late_name(
    parsed: &Parsed,
    (index, offset, kind): (usize, usize, SlotKind),
    id: &str,
) -> Option<LateName> {
    if parsed.has_client_code || parsed.root_owns_events || kind != SlotKind::Element {
        return None;
    }
    if carries_client_code(&parsed.ops) {
        return None;
    }
    // The root's open tag leads the block, so its place in the output is
    // known here.
    let mut before = 0;
    for op in &parsed.ops[..index] {
        let Op::Static(markup) = op else { return None };
        before += markup.len();
    }
    Some(LateName {
        offset: before + offset,
        attribute: format!(" {COMPONENT_ATTR}=\"{id}\""),
    })
}

/// Whether a block writes something only the client runtime gives meaning
/// to, beyond what [`Parsed::has_client_code`] counts: a spread, whose
/// attributes may be a caller's bindings, or a component tag handed a
/// `{…}` prop.
fn carries_client_code(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Static(_) | Op::Text(_) | Op::Attr { .. } | Op::Children => false,
        Op::Component(call) => {
            !call.bindings.is_empty()
                || call
                    .children
                    .as_ref()
                    .is_some_and(|child| carries_client_code(&child.ops))
        }
        _ => true,
    })
}

/// Write `pp-component="…"` into the root element's open tag — or, for a
/// document, around its `@{children}`. The name comes back apart when it is
/// decided as the block renders.
fn stamp(mut parsed: Parsed, file: &str) -> (Vec<Op>, Option<LateName>) {
    let file_id = component::identifier(file);
    // The scope children between component tags read is the block they were
    // written in — the page named after the file, or the `#[component]`
    // function whose name was handed down, to its root or to a template
    // written within it. That is the id an owner wrap
    // carries, and the name a `#[component]`'s scripted or fragment-rooted
    // child blocks take; static child blocks are named by the file alone.
    let owner_id = parsed
        .forced_component
        .clone()
        .or_else(|| parsed.within_component.clone())
        .or_else(|| file_id.clone());

    // Children written between component tags are their own blocks. Naming
    // them is independent of how this block itself is named, so it happens
    // before any early return.
    stamp_component_children(
        &mut parsed.ops,
        file_id.as_deref(),
        owner_id.as_deref(),
        &parsed.block_lines,
    );

    // A document's children always land in a deferred `<template pp-component>`
    // — the one injected below or one the layout wrote itself — so they
    // are raised one encoding layer however the block is named.
    // That holds wherever `@{children}` is written: directly, or between a
    // component's tags (`<Toasts>@{children}</Toasts>`), where the component
    // places them.
    if parsed.renders_document {
        defer_children(&mut parsed.ops);
    }

    if parsed.declares_component {
        return (parsed.ops, None);
    }
    // A name handed down by `#[component]` wins: it knows which function the
    // block was written in, which is more than the file path can say.
    let Some(id) = parsed
        .forced_component
        .take()
        .or_else(|| component::identifier(file))
    else {
        return (parsed.ops, None);
    };

    if parsed.renders_document {
        return (wrap_children(parsed.ops, parsed.children_at, &id), None);
    }

    let Some(slot) = parsed.component_slot else {
        return (parsed.ops, None);
    };
    if !names_fragment(slot, parsed.has_client_code) || root_is_template(&parsed.ops, slot) {
        return (parsed.ops, None);
    }
    // A page's block is markup like a component's: named only when it, or a
    // value it places, is client code.
    if let Some(late) = late_name(&parsed, slot, &id) {
        return (parsed.ops, Some(late));
    }
    write_name(&mut parsed.ops, slot, &id, parsed.root_owns_events);
    (parsed.ops, None)
}

/// Whether a block's name is written into its slot.
///
/// An element root is always named. A fragment root is named only when it
/// carries client code: a fragment with none is grouping only and ships as
/// `<!--pp:-->…<!--/pp-->`. That is what lets static siblings land where no
/// wrapper element can live — `<option>`s in a `<select>`, `<col>`s in a
/// `<colgroup>` — because the runtime refuses a *named* fragment there (it
/// cannot mount a component without a wrapper) and logs a `[PP-ERROR]`,
/// while an unnamed one renders its siblings as written.
fn names_fragment((_, _, kind): (usize, usize, SlotKind), has_client_code: bool) -> bool {
    kind == SlotKind::Element || has_client_code
}

/// Whether a block's root element is a `<template>` — a `pp-for` loop built
/// in Rust and placed with `@{…}`. It is never named: the client runtime reads
/// `<template pp-component>` as a deferred boundary and would unwrap the loop
/// out of its template. Unnamed, the loop is part of whichever block places
/// it, exactly as if it were written there inline.
fn root_is_template(ops: &[Op], (index, offset, kind): (usize, usize, SlotKind)) -> bool {
    kind == SlotKind::Element
        && offset == "<template".len()
        && matches!(ops.get(index), Some(Op::Static(markup)) if markup.starts_with("<template"))
}

/// Write a block's name where its slot says: as a `pp-component` attribute
/// in a root element's open tag, or as the text of a fragment's open marker.
///
/// A root that handles its own events (`owns_events`, see
/// [`Parsed::root_owns_events`]) is named as their owner too, so the client
/// runtime runs `<form onsubmit={save(event)}>` in this block's scope rather
/// than the caller's, where root attributes are otherwise evaluated.
fn write_name(
    ops: &mut [Op],
    (index, offset, kind): (usize, usize, SlotKind),
    id: &str,
    owns_events: bool,
) {
    if let Some(Op::Static(markup)) = ops.get_mut(index) {
        match kind {
            SlotKind::Element => {
                let owner = if owns_events {
                    format!(" {EVENT_OWNER_ATTR}=\"{id}\"")
                } else {
                    String::new()
                };
                markup.insert_str(offset, &format!(" {COMPONENT_ATTR}=\"{id}\"{owner}"));
            }
            SlotKind::Fragment => {
                markup.insert_str(offset, id);
            }
        }
    }
}

/// Put the block's name on a boundary around `@{children}`.
///
/// The single parent element of a root layout is `<html>`, and stamping the
/// document element would tell the client runtime that the whole document is
/// a component to re-render — `<head>` and all. So a document is named where
/// the reactive part of it actually starts: the children it wraps. Which
/// element carries the name is decided when the page renders, by
/// `rahti::render_document_children`: a layout-invisible element around
/// children with no client code, a deferred `<template>` around any other.
/// Neither takes part in the page's own layout.
///
/// A document with no `@{children}` renders no children, so there is nothing to own
/// and nothing is injected.
///
/// `@{children}` written between a component's tags is wrapped the same way:
/// the boundary then lands wherever that component places its children.
fn wrap_children(mut ops: Vec<Op>, children_at: Option<usize>, id: &str) -> Vec<Op> {
    match children_at {
        Some(at) => ops[at] = Op::DocumentChildren(id.to_string()),
        None => {
            name_first_deferred(&mut ops, id);
        }
    }
    ops
}

/// Raise every `@{children}` of a document one encoding layer, those written
/// between component tags included. See [`stamp`].
fn defer_children(ops: &mut [Op]) {
    for op in ops {
        match op {
            Op::Children => *op = Op::DeferredChildren,
            Op::Component(call) => {
                if let Some(child) = &mut call.children {
                    defer_children(&mut child.ops);
                }
            }
            _ => {}
        }
    }
}

/// Put the document's boundary on the first `@{children}` written between
/// component tags, when none is written directly. Whether one was found.
fn name_first_deferred(ops: &mut [Op], id: &str) -> bool {
    for op in ops {
        match op {
            Op::DeferredChildren => {
                *op = Op::DocumentChildren(id.to_string());
                return true;
            }
            Op::Component(call) => {
                if let Some(child) = &mut call.children
                    && name_first_deferred(&mut child.ops, id)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Name the child blocks of every component tag, recursively — and hand the
/// ones that read this block's state to their owner.
///
/// Three shapes, decided per child block:
///
/// - **Owner-scoped children** — the block carries a client `{…}` binding
///   (in text or on an element's attribute) and no `<script>` of its own.
///   Those expressions read the state of the block that wrote them, the way
///   React children close over the component that rendered them — so the
///   whole child block ships as `<template pp-owner="…">…</template>` inside
///   the component's boundary. The client runtime extracts the template,
///   renders it in the owner's scope, and re-renders it whenever the owner's
///   state changes. No `pp-component` is stamped: the content is the
///   owner's, not a block of its own.
/// - **Self-contained children** — the block carries its own `<script>`. It
///   is a reactive block of its own wherever it lands, so a single root gets
///   `pp-component`, exactly where a separate `html! { … }` child block
///   would have carried it.
/// - **Static children** — no bindings at all. Served inline, visible
///   without JavaScript; in a convention file a single root is named after
///   the file.
///
/// A fragment-rooted child block is named like any block even when it carries
/// bindings: its comment markers are what the runtime raises into a
/// boundary, and that shape has a name slot rather than an element to wrap.
/// One with no client code at all stays unnamed (see [`names_fragment`]).
/// An author-written `pp-component` inside the children turns every
/// injection off, the same override every block has.
fn stamp_component_children(
    ops: &mut [Op],
    file_id: Option<&str>,
    owner_id: Option<&str>,
    block_lines: &[usize],
) {
    for op in ops {
        let Op::Component(call) = op else { continue };
        let Some(child) = &mut call.children else {
            continue;
        };
        let is_fragment = matches!(child.component_slot, Some((_, _, SlotKind::Fragment)));
        let own_id = (!child.declares_component)
            .then(|| child_block_name(child, file_id, owner_id, is_fragment, block_lines))
            .flatten();
        // Children written inside a scripted child block read that block's
        // state, so the block's own name is their owner.
        let inner_owner = match &own_id {
            Some(id) if child.has_script => Some(id.as_str()),
            _ => owner_id,
        };
        stamp_component_children(&mut child.ops, file_id, inner_owner, block_lines);
        if child.declares_component {
            continue;
        }

        if child.has_bindings
            && !child.has_script
            && !is_fragment
            && let Some(owner) = owner_id
        {
            child.ops.insert(
                0,
                Op::Static(format!("<template {OWNER_ATTR}=\"{owner}\">")),
            );
            child.ops.push(Op::Static("</template>".into()));
            child.owned = true;
            continue;
        }

        let (Some(id), Some(slot)) = (own_id, child.component_slot) else {
            continue;
        };
        write_name(&mut child.ops, slot, &id, child.root_owns_events);
    }
}

/// The name a child block between component tags is written with, or `None`
/// when it is written unnamed.
///
/// A convention file names every child block after itself. A `#[component]`
/// has no file name, so a child that is a block of its own there — it
/// carries a `<script>`, or its fragment markers are what the runtime raises
/// into a boundary — takes the function's name; static children need none
/// and stay as written. Children with a `<script>` of their own take an id
/// of their own: see `child_block_id`.
fn child_block_name(
    child: &rahti_js::template::ChildBlock,
    file_id: Option<&str>,
    owner_id: Option<&str>,
    is_fragment: bool,
    block_lines: &[usize],
) -> Option<String> {
    // Children with no client code are markup, not a block, in a convention
    // file as in a component's.
    let id = match file_id {
        Some(id) if child.has_client_code || child.has_script => id,
        None if child.has_script || is_fragment => owner_id?,
        _ => return None,
    };
    let slot = child.component_slot?;
    if !names_fragment(slot, child.has_client_code) {
        return None;
    }
    Some(match block_lines.get(child.block.wrapping_sub(1)) {
        Some(&line) => rahti_js::template::child_block_id(id, line),
        None => id.to_string(),
    })
}

/// What becomes of the bindings a template's values carry from script-less
/// templates, and of the ones it reads itself; see `rahti::unscoped`.
enum Finish {
    /// The template's block has a scope, and these are the names a value
    /// rendered in it can read: it answers for what it places.
    Settle(TokenStream),
    /// The block has no scope of its own. What it places goes on with its
    /// markup, with the names its own bindings read, each with its line.
    Carry(Vec<(String, u32)>, String),
    /// The block has a scope whose names are not certain: nothing is asked.
    Leave,
}

impl Finish {
    /// `read` is the template's code and that of the templates written
    /// inline in it; `block` the name its block is given, when it has one.
    fn of(parsed: &Parsed, read: &[parse::ClientSource], block: Option<&str>, file: &str) -> Self {
        let file = rpc_shapes::current_file().unwrap_or_else(|| file.replace('\\', "/"));
        if parsed.own_scope {
            let Some(names) = names::placing_scope(read, &parsed.loops, true) else {
                return Finish::Leave;
            };
            let block = match block {
                Some(block) => quote! { ::core::option::Option::Some(#block) },
                None => quote! { ::core::option::Option::None },
            };
            let line = u32::try_from(proc_macro2::Span::call_site().start().line).unwrap_or(0);
            return Finish::Settle(quote! {
                &::rahti::unscoped::Placer {
                    block: #block,
                    file: #file,
                    line: #line,
                    names: &[#(#names),*],
                }
            });
        }
        // A `#[component]`'s markup renders in its caller's block by design,
        // and a template written inline is read by the one it is written in.
        let mut bindings = Vec::new();
        if !(parsed.inline || parsed.forced_component.is_some() || parsed.declares_component) {
            for unknown in names::unscoped(read) {
                let span = rpc_calls::Locator::new(&read[unknown.source]).span(&unknown.span);
                let found = (unknown.name, u32::try_from(span.start().line).unwrap_or(0));
                if !bindings.contains(&found) {
                    bindings.push(found);
                }
            }
        }
        Finish::Carry(bindings, file)
    }

    /// Whether a value written into the template's own block is rendered in
    /// a scope the template writes.
    fn own_scope(&self) -> bool {
        !matches!(self, Finish::Carry(..))
    }
}

/// The names fragment-rooted children read from the component that places
/// them, each as the `rahti::unscoped::Binding` their markup carries there.
fn handed_bindings(reads: &[parse::ClientSource]) -> Vec<TokenStream> {
    let Some(file) = rpc_shapes::current_file() else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    let mut bindings = Vec::new();
    for unknown in names::handed(reads) {
        let span = rpc_calls::Locator::new(&reads[unknown.source]).span(&unknown.span);
        let line = u32::try_from(span.start().line).unwrap_or(0);
        if seen.contains(&(unknown.name.clone(), line)) {
            continue;
        }
        seen.push((unknown.name.clone(), line));
        let name = unknown.name;
        bindings.push(quote! {
            ::rahti::unscoped::Binding { name: #name, file: #file, line: #line, children: true }
        });
    }
    bindings
}

/// The values a template writes, by the block whose markup they go into:
/// which `rahti::unscoped::Seen` notes what each carries.
struct Placements {
    /// The template's own block has a scope of its own.
    own_scope: bool,
    /// How many values the template's own block writes.
    top: usize,
    /// How many child blocks have been given a `Seen` of their own.
    children: usize,
}

/// The `Seen` of the template's own block.
fn top_seen() -> proc_macro2::Ident {
    quote::format_ident!("__rahti_seen")
}

/// The code a block renders with. `late` is a name written only if the
/// block writes markup it was handed; see [`late_name`].
fn emit(ops: Vec<Op>, late: Option<&LateName>, finish: Finish) -> TokenStream {
    let mut tracked = 0;
    let mut placements = Placements {
        own_scope: finish.own_scope(),
        top: 0,
        children: 0,
    };
    let seen = top_seen();
    let mut placed = 0;
    let block = emit_block(
        ops,
        late.is_some().then_some(&mut tracked),
        &mut placements,
        (&seen, &mut placed),
    );
    placements.top += placed;
    // No value at all: nothing can be markup, and the name is never written.
    let block = match late.filter(|_| tracked > 0) {
        None => block,
        Some(late) => {
            let (offset, attribute) = (late.offset, &late.attribute);
            quote! {{
                let mut __rahti_markup = false;
                let mut __rahti_block = #block.into_string();
                if __rahti_markup {
                    __rahti_block.insert_str(#offset, #attribute);
                    // Named, the block is compiled by the runtime from the
                    // DOM; see `rahti::raise_braces`.
                    ::rahti::raise_braces(::rahti::Html::from_raw(__rahti_block))
                } else {
                    ::rahti::Html::from_raw(__rahti_block)
                }
            }}
        }
    };

    let declared = placements.top > 0;
    let mut after = TokenStream::new();
    match finish {
        Finish::Settle(placer) if declared => after.extend(quote! {
            ::rahti::unscoped::settle(#seen, #placer);
        }),
        Finish::Settle(_) | Finish::Leave => {}
        Finish::Carry(bindings, file) => {
            if declared {
                after.extend(quote! {
                    let __rahti_html = ::rahti::unscoped::carry(__rahti_html, #seen);
                });
            }
            if !bindings.is_empty() {
                let bindings = bindings.iter().map(|(name, line)| {
                    quote! { ::rahti::unscoped::Binding { name: #name, file: #file, line: #line, children: false } }
                });
                after.extend(quote! {
                    let __rahti_html = ::rahti::unscoped::bind(__rahti_html, &[#(#bindings),*]);
                });
            }
        }
    }
    if !declared && after.is_empty() {
        return block;
    }
    let declare = declared.then(|| {
        quote! { let mut #seen = ::rahti::unscoped::Seen::new(); }
    });
    quote! {{
        #declare
        let __rahti_html = #block;
        #after
        __rahti_html
    }}
}

/// One block's code. `tracked` counts the values the block asks whether
/// they are markup, into the `__rahti_markup` its caller declares; `None`
/// asks nothing. `seen` names the `rahti::unscoped::Seen` the block's
/// values are noted in, and counts them.
fn emit_block(
    ops: Vec<Op>,
    mut tracked: Option<&mut usize>,
    placements: &mut Placements,
    (seen, placed): (&proc_macro2::Ident, &mut usize),
) -> TokenStream {
    let mut body = TokenStream::new();
    let mut pending = String::new();
    let mut statics = 0usize;
    let mut values = 0usize;
    // A block that is one component tag and nothing else is that
    // component's markup: it is handed on as the component returned it,
    // with no buffer of the block's own to copy it into.
    let sole = matches!(ops.as_slice(), [Op::Component(_)]);
    let mut sole_value = None;

    for op in ops {
        if let Op::Static(s) = &op {
            pending.push_str(s);
            continue;
        }
        statics += flush(&mut pending, &mut body);
        values += 1;
        match op {
            Op::Static(_) => unreachable!("handled above"),
            Op::Text(expr) => {
                let value = Borrowed::new(&expr);
                let at = value.first;
                let render = value.callee(quote! { ::rahti::Render:: }, "render_into");
                let see = value.callee(quote! { ::rahti::unscoped:: }, "see");
                *placed += 1;
                body.extend(match tracked.as_deref_mut() {
                    Some(tracked) => {
                        *tracked += 1;
                        let mark = value.callee(quote! { ::rahti:: }, "mark");
                        quote_spanned! {at=>
                            #render(
                                #mark(#see(#value, &mut #seen), &mut __rahti_markup),
                                &mut __rahti,
                            );
                        }
                    }
                    None => quote_spanned! {at=>
                        #render(#see(#value, &mut #seen), &mut __rahti);
                    },
                });
            }
            // `name=@{expr}` — the whole attribute, because the value is what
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
                let at = value.first;
                let attribute = value.callee(quote! { ::rahti:: }, "attribute");
                body.extend(match tracked.as_deref_mut() {
                    Some(tracked) => {
                        *tracked += 1;
                        let mark = value.callee(quote! { ::rahti:: }, "mark");
                        quote_spanned! {at=>
                            #attribute(
                                #name,
                                #mark(#value, &mut __rahti_markup),
                                #boolean,
                                &mut __rahti,
                            );
                        }
                    }
                    None => quote_spanned! {at=>
                        #attribute(#name, #value, #boolean, &mut __rahti);
                    },
                });
            }
            // The attributes of a tag carrying `@{..spread}`, assembled so a
            // later one replaces an earlier one rather than being written
            // beside it.
            Op::OpenTag(attrs) => {
                let mut writes = TokenStream::new();
                for attr in attrs {
                    writes.extend(match attr {
                        TagAttr::Literal { name, value } => {
                            // A bare boolean attribute has no value to carry,
                            // and `name=""` is how HTML spells the same thing.
                            let value = value.unwrap_or_default();
                            quote! { __rahti_attrs.set_source(#name, #value); }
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
                        TagAttr::OwnsEvents => quote! { __rahti_attrs.own_events(); },
                        TagAttr::OwnScope => quote! { __rahti_attrs.own_scope(); },
                        TagAttr::Carried => quote! { __rahti_attrs.reads_props(); },
                        TagAttr::RootProps => quote! { __rahti_attrs.props_root(); },
                    });
                }
                body.extend(quote! {
                    {
                        let mut __rahti_attrs = ::rahti::AttrList::new();
                        #writes
                        __rahti_attrs.write_into(&mut __rahti);
                    }
                });
            }
            // The caller's bindings, on the root, as the props the block is
            // handed, for the elements below it that spread them: one small
            // list, written after the tag's own attributes and only by a
            // block that has such a spread.
            Op::CarryProps(spreads) => {
                let mut writes = TokenStream::new();
                for expr in spreads {
                    let value = Borrowed::new(&expr);
                    let carry = value.callee(quote! { ::rahti::AttrList:: }, "carry");
                    writes.extend(quote_spanned! {value.first=>
                        #carry(&mut __rahti_attrs, #value);
                    });
                }
                body.extend(quote! {
                    {
                        let mut __rahti_attrs = ::rahti::AttrList::new();
                        #writes
                        __rahti_attrs.write_into(&mut __rahti);
                    }
                });
            }
            // `@{…}` inside a `<script>`. The script side has its own trait
            // rather than reusing `Render`: JS source has no HTML escaping,
            // and a string that renders bare in markup needs quoting in a
            // script. See `rahti::RenderJs`.
            // A component script's server values, as its `pp-data` attribute.
            Op::ScriptData(values) => {
                let values = values.iter().map(|expr| {
                    let value = Borrowed::new(expr);
                    quote_spanned! {value.first=> #value as &dyn ::rahti::RenderJs }
                });
                body.extend(quote! {
                    ::rahti::client::write_script_data(&[#(#values),*], &mut __rahti);
                });
            }
            Op::ScriptText(expr) => {
                let value = Borrowed::new(&expr);
                let render = value.callee(quote! { ::rahti::RenderJs:: }, "render_js_into");
                body.extend(quote_spanned! {value.first=> #render(#value, &mut __rahti); });
            }
            // `children` is a plain binding, so `@{children}` where there is
            // none fails with rustc's ordinary "cannot find value" error.
            Op::Children => {
                if let Some(tracked) = tracked.as_deref_mut() {
                    *tracked += 1;
                    body.extend(quote! {
                        __rahti_markup |= ::rahti::Render::is_markup(&children);
                    });
                }
                *placed += 1;
                body.extend(quote! {
                    ::rahti::Render::render_into(
                        ::rahti::unscoped::see(&children, &mut #seen),
                        &mut __rahti,
                    );
                });
            }
            Op::DeferredChildren => body.extend(quote! {
                ::rahti::render_deferred_children(&children, &mut __rahti);
            }),
            Op::DocumentChildren(id) => body.extend(quote! {
                ::rahti::render_document_children(&children, #id, &mut __rahti);
            }),
            Op::DollarGuard => body.extend(quote! {
                ::rahti::guard_binding_dollar(&mut __rahti);
            }),
            // `<Card …>` — a call through the named-props companion that
            // `#[component]` generates beside the function: a struct literal
            // sharing the function's name takes the props in written order,
            // and its `__rahti_call` — which knows the declaration order —
            // hands them to the function. The function is its first
            // argument, so the compiler knows each parameter's type before
            // it reads a prop: a value of another type is reported at that
            // value, and `@{&title}` with `title: String` is passed as the
            // `&str` the parameter takes, as a call would pass it. The tag's
            // children become the
            // `children` field, built by this same emitter; a self-closing
            // tag passes no such field at all.
            //
            // The literal ends in `..Default::default()`, which is what
            // makes a prop optional: `<Button variant="outline">` fills the
            // one it names and takes the component's defaults for the rest,
            // the way a React component reads `{ variant = "default" }` out
            // of its props. The call site cannot do this for itself — it
            // deliberately does not know the parameter list, which is the
            // whole reason the companion exists — so the struct's own
            // `Default` supplies the omitted fields.
            //
            // The cost is that a forgotten prop is not a "missing field"
            // error: it compiles, and renders the default. The diagnostic
            // that remains is for a prop whose type has no `Default`, which
            // reports as an unsatisfied trait bound at the tag's name, where
            // every token of the call is located.
            Op::Component(call) => {
                let name = call.name;
                let mut fields = TokenStream::new();
                for (prop, value) in call.props {
                    fields.extend(quote! { #prop: #value, });
                }
                // Every `{…}` prop, as source, in one field. A component
                // takes them with `bindings: rahti::Bindings` and writes
                // them onto whatever element it renders, which is what puts
                // `<Button onclick={save()}>` on the button itself.
                //
                // Only emitted when the tag wrote one, so a component that
                // does not declare `bindings` is unaffected until somebody
                // hands it a client expression — and then says so, as an
                // unknown field at the tag.
                if !call.bindings.is_empty() {
                    let entries = call.bindings.iter().map(|(name, expr)| {
                        quote! { (#name, #expr), }
                    });
                    // `Bindings` keeps the source's braces live when it is
                    // spread, which only literal source may claim; every
                    // other spread value is data and has its braces escaped.
                    // Beside each binding, what it is as a prop: what a root
                    // carries and what an element is given, when the
                    // component spreads it below a scripted root.
                    let carries: Vec<Option<parse::Carried>> = call
                        .bindings
                        .iter()
                        .map(|(name, expr)| parse::carried(name, expr))
                        .collect();
                    let carrying = if carries.iter().any(Option::is_some) {
                        let props = carries.iter().map(|carried| {
                            let (attribute, source, element) = match carried {
                                Some(carried) => (
                                    carried.attribute.as_str(),
                                    carried.source.as_str(),
                                    carried.element.as_deref().unwrap_or_default(),
                                ),
                                None => ("", "", ""),
                            };
                            quote! { (#attribute, #source, #element), }
                        });
                        quote! { .__carrying(&[#(#props)*]) }
                    } else {
                        TokenStream::new()
                    };
                    fields.extend(quote! {
                        bindings: ::rahti::Bindings::__from_html(&[#(#entries)*])#carrying,
                    });
                }
                if let Some(child) = call.children {
                    // Children with client code are compiled by the runtime
                    // from the DOM, in whichever block places them.
                    let raise_child = child.has_client_code;
                    let block = if child.owned && placements.own_scope {
                        // Shipped to this template's block, whose scope
                        // what the children place is rendered in.
                        let mut written = 0;
                        let block = emit_block(
                            child.ops,
                            tracked.as_deref_mut(),
                            placements,
                            (&top_seen(), &mut written),
                        );
                        placements.top += written;
                        block
                    } else {
                        // The component's to place, unless the children
                        // are a scope of their own or are shipped to a
                        // block this template does not write.
                        let handed = !child.owned && !child.has_script;
                        // What fragment-rooted children read themselves is
                        // the placing component's to answer for.
                        let reads = if handed {
                            handed_bindings(&child.reads)
                        } else {
                            Vec::new()
                        };
                        placements.children += 1;
                        let own = quote::format_ident!("__rahti_seen_{}", placements.children);
                        let mut written = 0;
                        let block = emit_block(
                            child.ops,
                            tracked.as_deref_mut(),
                            placements,
                            (&own, &mut written),
                        );
                        let block = match (written > 0, handed) {
                            (false, _) => block,
                            (true, true) => quote! {{
                                let mut #own = ::rahti::unscoped::Seen::new();
                                let __rahti_children = #block;
                                ::rahti::unscoped::carry(__rahti_children, #own)
                            }},
                            (true, false) => quote! {{
                                let mut #own = ::rahti::unscoped::Seen::new();
                                #block
                            }},
                        };
                        if reads.is_empty() {
                            block
                        } else {
                            quote! {
                                ::rahti::unscoped::bind(#block, &[#(#reads),*])
                            }
                        }
                    };
                    let block = if raise_child {
                        quote! { ::rahti::raise_braces(#block) }
                    } else {
                        block
                    };
                    fields.extend(quote! { children: #block, });
                }
                // A tag that names every prop leaves the update with nothing
                // to fill, which clippy reports as `needless_update` at each
                // such call site. The call site cannot tell — see above — so
                // the statement carries the allowance.
                let at = proc_macro2::Span::call_site().located_at(name.span());
                *placed += 1;
                if sole {
                    sole_value = Some(quote_spanned! {at=>{
                        #[allow(clippy::needless_update)]
                        let __rahti_value = #name::__rahti_call(
                            #name,
                            #name {
                                #fields
                                ..::core::default::Default::default()
                            },
                        );
                        ::rahti::unscoped::see(&__rahti_value, &mut #seen);
                        __rahti_value
                    }});
                    continue;
                }
                body.extend(quote_spanned! {at=>
                    #[allow(clippy::needless_update)]
                    ::rahti::Render::render_into(
                        ::rahti::unscoped::see(
                            &#name::__rahti_call(
                                #name,
                                #name {
                                    #fields
                                    ..::core::default::Default::default()
                                },
                            ),
                            &mut #seen,
                        ),
                        &mut __rahti,
                    );
                });
            }
        }
    }
    statics += flush(&mut pending, &mut body);
    if let Some(value) = sole_value {
        return value;
    }

    // Every byte of static markup is known here, and each value written
    // between them is given the room a number or a short string takes: a
    // list row then fills the buffer it was given, where room for the markup
    // alone had it grow and be copied once per row. A value that is a whole
    // page of children outgrows any guess and grows the buffer once.
    const VALUE_ROOM: usize = 24;
    let hint = statics + values * VALUE_ROOM;
    quote! {{
        let mut __rahti = ::std::string::String::with_capacity(#hint);
        #body
        ::rahti::Html::from_raw(__rahti)
    }}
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

/// Writes each question about a server value around that value, where it is
/// evaluated: `expr` becomes `match expr { seed => { question; seed } }`, so
/// the value is still produced once and the compiler sees its type.
/// Every script's `@{…}` values, reported at the first line of the script
/// they are written in rather than across the whole multi-line string:
/// `rahti-js` locates them at that string, which a stable macro cannot point
/// inside.
fn locate_script_values(ops: &mut [parse::Op]) {
    for op in ops {
        match op {
            parse::Op::Component(call) => {
                if let Some(children) = &mut call.children {
                    locate_script_values(&mut children.ops);
                }
            }
            parse::Op::ScriptData(values) => {
                for value in values {
                    *value = at_start(std::mem::take(value));
                }
            }
            _ => {}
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

fn ask_about_seeds(ops: &mut [parse::Op], probes: &[state_types::SeedProbe]) {
    if probes.is_empty() {
        return;
    }
    let seed = state_types::seed_ident();
    for at in 0..ops.len() {
        let (before, rest) = ops.split_at_mut(at);
        match &mut rest[0] {
            parse::Op::Component(call) => {
                if let Some(children) = &mut call.children {
                    ask_about_seeds(&mut children.ops, probes);
                }
            }
            // A script's values follow the tag that carries its key.
            parse::Op::ScriptData(values) => {
                let Some(parse::Op::Static(tag)) = before.last() else {
                    continue;
                };
                for (index, value) in values.iter_mut().enumerate() {
                    let questions: Vec<&TokenStream> = probes
                        .iter()
                        .filter(|probe| {
                            probe.index == index
                                && tag.ends_with(&format!(
                                    " {}=\"{}\"",
                                    parse::SCRIPT_ATTR,
                                    probe.script
                                ))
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
            _ => {}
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
fn template_record(late: Option<&LateName>) -> TokenStream {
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
    let late = late.map_or(0, |late| u32::try_from(late.offset).unwrap_or(u32::MAX));
    quote! {
        #[cfg(debug_assertions)]
        static __RAHTI_TEMPLATE: ::rahti::hot::Template = ::rahti::hot::Template {
            file: #file,
            line: #line,
            column: #column,
            late: #late,
            statics: &[#(#statics),*],
        };
        #[cfg(debug_assertions)]
        ::rahti::inventory::submit! { ::rahti::hot::Registered(&__RAHTI_TEMPLATE) }
    }
}

/// Register what a `{…}` prop on a component's tag is when that component
/// spreads it below a scripted root: the function a handler is handed over
/// as, and the read of the prop the element is given (see
/// [`parse::carried`]). The tag cannot know where the component spreads it,
/// so both are registered wherever such a prop is written. Code that does
/// not compile is left to the binding's own registration, which reports it
/// on the token that wrote it.
fn register_carried(
    source: &parse::ClientSource,
    seen: &mut std::collections::HashSet<(parse::ClientKind, String)>,
) -> TokenStream {
    let mut out = TokenStream::new();
    let (Some(_), Some(attribute)) = (&source.component, &source.attribute) else {
        return out;
    };
    let Some(carried) = parse::carried(attribute, &source.source) else {
        return out;
    };
    let handler = source.kind == parse::ClientKind::Handler;
    let mut submit = |kind: parse::ClientKind, key: String, js: Result<String, rahti_js::Error>| {
        let Ok(js) = js else { return };
        if !seen.insert((kind, key.clone())) {
            return;
        }
        let kind = match kind {
            parse::ClientKind::Handler => quote! { Handler },
            _ => quote! { Expression },
        };
        out.extend(quote! {
            ::rahti::inventory::submit! {
                ::rahti::client::ClientCode {
                    kind: ::rahti::client::ClientKind::#kind,
                    key: #key,
                    js: #js,
                }
            }
        });
    };
    if handler {
        submit(
            parse::ClientKind::Expression,
            carried.source,
            rahti_js::handler_prop(&source.source),
        );
    }
    if let Some(element) = carried.element {
        let (kind, js) = if handler {
            (parse::ClientKind::Handler, rahti_js::handler(&element))
        } else {
            (
                parse::ClientKind::Expression,
                rahti_js::expression(&element),
            )
        };
        submit(kind, element, js);
    }
    out
}

/// Record where a piece of client code was written, for a build with debug
/// assertions only: a development diagnostic names this `file.rs:line` when
/// the code fails on a page, and a release build compiles none of it in.
fn origin(
    source: &parse::ClientSource,
    file: &str,
    line: usize,
    block: Option<&str>,
) -> TokenStream {
    let kind = match source.kind {
        parse::ClientKind::Expression => quote! { Expression },
        parse::ClientKind::Handler => quote! { Handler },
        parse::ClientKind::Script => quote! { Script },
    };
    let key = &source.key;
    let line = u32::try_from(line).unwrap_or(0);
    let component = block.unwrap_or("");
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

/// Compile every piece of client code a block carries and register it with
/// the page's client registry, which `rahti` serves as `/_rahti/client.js`.
/// The browser runtime runs nothing else, so a binding that is not JavaScript
/// fails here, on the token that wrote it, instead of on the page — and so
/// does a `pp.rpc` call that does not match its `#[rpc]` (see `rpc_calls`).
fn register(
    sources: &[parse::ClientSource],
    block: Option<&str>,
    child_ids: &[String],
) -> Result<TokenStream, TokenStream> {
    let mut seen = std::collections::HashSet::new();
    let mut out = TokenStream::new();
    let mut rpc_calls = 0;
    let file = rpc_shapes::current_file();
    for source in sources {
        // The block the code was written in: a scripted child block's own
        // id, or the template's.
        let block = match source.block.checked_sub(1).and_then(|at| child_ids.get(at)) {
            Some(id) if source.own_scope => Some(id.as_str()),
            _ => block,
        };
        out.extend(register_carried(source, &mut seen));
        if let Some(file) = &file {
            out.extend(origin(source, file, source.span.start().line, block));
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
            parse::Error {
                span: source.span,
                msg: authoring::not_compiled(source.kind, &error),
            }
            .to_compile_error()
        })?;
        // Checked once the code is known to compile, so a syntax error is
        // reported as one rather than as a missing call.
        out.extend(
            rpc_calls::checks(source, &mut rpc_calls).map_err(|error| error.to_compile_error())?,
        );
        let key = &source.key;
        out.extend(quote! {
            ::rahti::inventory::submit! {
                ::rahti::client::ClientCode {
                    kind: ::rahti::client::ClientKind::#kind,
                    key: #key,
                    js: #js,
                }
            }
        });
    }
    Ok(out)
}

# PulsePoint v2 Browser Runtime

## Role in Rahti

PulsePoint is Rahti's browser-side reactive runtime. Rahti routes each
request on the server, runs the route's Rust, and serves a document whose
`<head>` is written as it stands and whose body carries browser-safe
server-rendered HTML (`<!--pp-ssr-->…<!--/pp-ssr-->`, omitted on SPA
navigation fetches) beside the route's description:
`<script type="application/json" pp-app>`, holding the route templates,
their imports and any inline definitions. A versioned production response
can name a `registry` matching the client module. PulsePoint resolves the
reachable imports before comparing layouts. A navigation with a missing
definition or different registry version requests a full document.

The browser paints the initial HTML immediately. During mount PulsePoint
uses the matching elements in that range, restores binding and event
metadata from the compiled templates and creates fresh component hosts.
It builds missing or incompatible nodes locally. Scripts, custom elements
and parser-sensitive markup follow the runtime's normal construction path.
Client-only `{…}` bindings, `<template pp-for>` lists, SPA navigation, and
RPC calls run once JavaScript mounts.

### Visibility-based hydration

Use `data-rahti-hydrate="visible"` on a native wrapper around a client
component whose script can wait. For example, given an eligible
`DetailsCounter` with a projected button, write

```rust
html! {
    <section data-rahti-hydrate="visible">
        <DetailsCounter />
    </section>
}
```

On initial load PulsePoint displays the projected HTML and observes
the first projected element of each eligible leaf under the wrapper.
It mounts that instance when the element intersects the viewport or
on early interaction such as pointer down, focus, key down or a click.
The observer and capture listeners are removed on activation or removal.
Other content, SPA mounts without a projection, and browsers without
`IntersectionObserver` use the ordinary mount path.

Effects, refs, subscriptions and browser-only bindings in the deferred
component wait too. Keep UI that must start immediately outside the
wrapper. This delays execution, not the download of the client module.

### Runtime asset

The runtime is a prebuilt asset. There is no JavaScript build step: an
application ships

```text
public/js/pp-reactive-v2.min.js
```

and mounts it from `public/js/main.js`. `cargo rahti new` writes the same
bundle into every project it creates, and `cargo rahti upgrade` replaces it
when the framework ships a new build.

That bundle is the whole runtime. Never hand-edit the minified file.

PulsePoint never turns page text into code. Every `{…}` binding, inline
handler, `pp-for` collection and component `<script>` an `html!` template
writes is compiled when the application is built and served as the client
registry, `/_rahti/client.js`, which `main.js` imports before it mounts the
page. The runtime runs only what that registry holds. A `{…}` it finds in a
template that no `html!` compiled is not compiled either; it is looked up. A
bare name resolves against the scope, then the window, and renders that
value; the exact source of a binding some template compiled runs that
binding; a binding that is JSON (`{3}`, `{[1, 2]}`) is that value; and
anything else stays text, logging `[PP-ERROR] Template Expression Failed`.
So a `{…}` that reaches the page any other way cannot run new code, but it
can read state and window globals and trigger compiled bindings. A value
written with `@{…}` never arrives as one: its braces are escaped (see
"Escaping and Trusted Markup" in `rendering-and-components.md`), and only
`Html::from_raw` markup keeps them live.

Handlers authored as `onclick={save()}` are written as compiler-owned
`pp-on*` attributes. PulsePoint reads their registered code, installs event
listeners, and removes the metadata, so a native inline handler attribute
never reaches the browser parser. Write the native authoring form; never
write `pp-on*` yourself or supply it through a spread.

That is why the page's Content-Security-Policy needs no `'unsafe-eval'` (see
`security-middleware.md`), and why client code belongs in `html!` and
nowhere else.

A `<script>` written in a template is its file's own (see "One Script,
Inside Its Block" in `rendering-and-components.md`), or a data block whose
`type` the browser never runs, `<script type="application/json">`. Code the
browser loads, a module or a `src`, is imported by `public/js/app.js`; the
root layout's `<head>` is served as written and loads the entry module there
(`RAHTI_SCRIPT_ATTRIBUTES`).

Companion guides:

- `pulsepoint-hooks.md`: every `pp.*` hook with an example, context, refs,
  dialogs and popovers, error boundaries.
- `pulsepoint-performance.md`: render ownership, slow inputs and lists, keyed
  rows, identity, splitting a large page, diagnosing re-renders.
- `pulsepoint-web-apis.md`: WebGPU, workers, WebAssembly, media and device
  APIs, third-party libraries, DOM ownership for games and widgets.
- `pulsepoint-navigation.md`: SPA navigation, scroll, loading files,
  `pp.redirect`, history entries a page owns (Back closing a drawer).

PulsePoint's **script API** mirrors React hooks. Its **markup is plain HTML**
with `{…}` bindings, read by a template compiler that has no JSX support
of any kind. Conflating the two is the most common way generated PulsePoint
code fails.

## The Model

PulsePoint follows React's component model, and every rule in this document
is one of the seven below applied. When a page misbehaves, find the one its
markup breaks before changing anything else.

1. **The browser compiles nothing.** Client code exists only where `html!`
   compiled it. A `{…}` that reaches the page any other way is never
   compiled: in a value its braces are escaped and it is text, and in
   `Html::from_raw` markup it is looked up, not run.
2. **An expression belongs to the file that wrote it.** A `{…}` reads the
   names its own file's `<script>` declares, and, in a client component,
   that component's `pp.props`. It never reads the names of a component it
   is passed to or rendered inside. This holds for a binding, a handler, a
   prop on a component tag, and children between a component's tags.
3. **A component runs on the server or in the browser.** A component with
   no `<script>` and no `pp.props` read is a server component: Rust renders
   it into its writer's markup. One with either is a client component: sent
   to the browser once, and rendered there as its own element.
4. **A client component's tag carries props and nothing else.** Its Rust
   arguments and the `{…}` values the writer evaluates are its props, read
   as `pp.props.name`. Nothing on a tag becomes an attribute of an element
   by itself: it reaches the DOM where the component writes it. A component
   tells its writer something through a callback prop it calls.
5. **Children belong to their writer.** Markup between a component's tags
   reads the scope of the file that wrote it, wherever the component places
   it and however many components hand it on.
6. **State is the only thing that changes the page.** A value the markup
   shows is `pp.state`, or derived from state during the render. The runtime
   owns every element it rendered; code never edits them. An element a
   library fills is an empty `pp-ref` host. A component is the same instance
   while it keeps its place and its `key`; a new `key` is a new component
   with fresh state.
7. **One file, one scope, one script.** A route file or a client component
   has one root, its `<script>` inside that root. Several instances of one
   component are separate scopes.

Where each is taught: 1 in "Role in Rahti" above; 2 in "Which Scope
Evaluates an Expression" in `rendering-and-components.md`; 3 and 4 in
"Server and Client Components" there and below, and "`pp.props`" below; 5 in
"Children" there; 6 in "Bindings" below and `pulsepoint-web-apis.md`; 7 in
"One Script, Inside Its Block" there. A message the runtime logs is looked
up in "Reading a Runtime Message" near the end of this document.

## Hard Invariants

`cargo rahti fmt` formats markup around bindings without rewriting client
expressions or script bodies. Keep short bindings in markup and write longer
logic as named functions in the script. Formatting does not rewrite directives,
introduce JSX, or change the ownership of a binding.

Apply these before writing any block, even without reading further:

1. One authored root per route file and client component, with its
   `<script>` inside that root (see `rendering-and-components.md` for roots
   and fragments).
2. Bind first-party events with native `on*` attributes in the markup. Never
   wire your own UI with ids, `querySelector`, `addEventListener` or
   `innerHTML`.
3. A form submit reads its fields with
   `Object.fromEntries(new FormData(event.currentTarget))` and sends them with
   `pp.rpc`; refs are for imperative access only.
4. Values the markup shows live in `pp.state`; template-facing bindings are
   declared at the top level of the script.
5. Talk to the server through `pp.rpc` (`#[rpc]`), `pp.socket` (`#[socket]`)
   and rpc streaming, never a hand-written `fetch`, `EventSource` or
   `WebSocket` to your own application.
6. `pp-for` goes only on a `<template>`, with a plain `key` on the repeated
   element. Context is `pp.createContext`, a `<Theme.Provider>` tag and
   `pp.context(Theme)`.
7. A `{…}` binding produces text, never elements. Conditionals are
   `hidden={…}`; lists are `<template pp-for>`.
8. The lists below are closed. If an API is not in them, it does not exist:
   do not invent hooks, directives or globals.
9. Verify behavior in a browser: a browser test with `rahti::browser`
   (`testing.md`) and an empty `browser.errors()`, or a manual check of the
   page and `.rahti/dev.log`. A passing `cargo test` proves the server.

## PulsePoint Is Not JSX

The React comparison covers exactly two things: the **hook API inside
`<script>`**, and **splitting a page into components** with props. It does
not extend to markup. PulsePoint markup is HTML; a `{…}` binding is
evaluated to a value and written as text.

| JSX habit | What happens | Write instead |
| --- | --- | --- |
| `{open && <div>…</div>}` | the element is always in the page, beside stray text | `<div hidden={!open}>…</div>` |
| `{cond ? <A /> : <B />}` | both branches render | two elements with opposite `hidden={…}` |
| `{items.map(i => <li>{i.name}</li>)}` | one `<li>`, plus stray text | `<template pp-for="item in items"><li key={item.id}>{item.name}</li></template>` |
| `className=`, `htmlFor=` | attributes nothing reads | `class=`, `for=` |
| `onClick={…}` | not a DOM event attribute | `onclick={…}` |
| `defaultValue=`, `defaultChecked=` | not HTML | `value="…"`, `checked`: HTML's own default |
| `style={{color: 'red'}}` | an object is not CSS text | `style={"color: " + color}`, a string |
| `dangerouslySetInnerHTML` | does not exist | `@{Html::from_raw(…)}` on the server, for trusted markup only |

On an HTML element `html!` refuses every row of this table at compile time,
with the form to write instead (`RAHTI_JSX_ATTRIBUTE` and its neighbours),
and so does every directive that does not exist (`pp-if`, `pp-show`,
`pp-else`, `pp-model`, `pp-bind`, `pp-class`, `pp-text`, `pp-html`,
`pp-on`, `pp-key`; `RAHTI_UNKNOWN_DIRECTIVE`) and `pp-for` on anything but
a `<template>` (`RAHTI_FOR_OFF_TEMPLATE`), and it is quoted, never `pp-for={…}`
(`RAHTI_FOR_BRACED`), in one of its two forms (`RAHTI_FOR_FORM`). An attribute binding is a braced expression,
`class={expr}`, and so is a handler, `onclick={save()}`; a quoted handler is
refused with the braced form to write.

A component tag is checked the same way: `<Card className="x">`,
`<Label htmlFor="email">` and `<Card onclick={save()}>` are refused with the
name to write, and so are markup in a binding, a style object, a quoted
handler, and a directive that does not exist. A camelCase callback such as
`onRowPick={…}` is refused with its Rust form, `on_row_pick={…}`.

The one-line test: *would this markup be valid HTML if every `{…}` were
deleted?* If not, it is JSX, and it will not work.

## Template Literals

A JavaScript template literal, `` `Hello ${name}` ``, is written in the
`<script>` body and nowhere else. The script is a raw string, so it reaches
the browser exactly as written. A `{…}` binding is Rust tokens, and Rust has
no backtick token, so a backtick in a binding or handler stops the build
before `html!` reads the template.

| Where the string is built | Backticks | Write |
| --- | --- | --- |
| `<script>` body | yes — prefer them to `+` chains | ``const label = `Item ${index + 1}`;`` |
| text between tags | no | `<h1>"Hello "{name}</h1>` — quoted text beside a binding |
| an attribute binding | no | `title={"Hello " + name}` |
| a handler | no | `onclick={open("/users/" + user.id)}` |
| anything longer, in markup | no | `{greeting()}`, with `greeting` a script function that returns a template literal |

```rust
html! {
    <section>
        <h1>"Hello "{name}</h1>
        <p title={"Signed in as " + name}>{summary()}</p>
        <script>r##"
            const [name, setName] = pp.state("Jefferson");
            const [unread, setUnread] = pp.state(3);
            function summary() {
                return `${name} has ${unread} unread ${unread === 1 ? "message" : "messages"}`;
            }
        "##</script>
    </section>
}
```

`summary()` re-evaluates whenever a state it reads changes, like any other
binding. The JSX form ``<h1>{`Hello ${name}`}</h1>`` fails with rustc's own
error, not one of `html!`'s:

```text
error: unknown start of token: `
help: Unicode character '`' (Grave Accent) looks like ''' (Single Quote), but it is not
```

Do not take that help: a multi-character `'…'` string does not lex either.
Use one of the rows above. Inside a binding a string is double-quoted, and
a binding, handler or script that does not parse as JavaScript is refused
(`RAHTI_NOT_JAVASCRIPT`): longer logic is a named function in the script.

## Markup the Renderer Cannot Write

The runtime renders a block as one plan, and a block holding markup it has
no plan for is not rendered at all: the page keeps what the server sent and
the browser console says why. When the conflicting markup is visible in
one template, `html!` reports these shapes as `RAHTI_UNRENDERABLE`.

| Written | Write instead |
| --- | --- |
| `<frame src="…">` | `<iframe src="…">` |
| `<textarea value={draft}>{label}</textarea>` or `<textarea>"Note "{draft}</textarea>` | use one binding, such as `<textarea value={draft}></textarea>` or `<textarea>{"Note " + draft}</textarea>` |
| `<template pp-for="row in rows" class="r">` | `pp-for` alone on the `<template>`; the attribute on the element it repeats, `<li key={row.id} class="r">` |
| `<template><p>{label}</p></template>`, a binding in a `<template>` with no `pp-for` | the markup without the `<template>`, a `pp-for` to repeat it, or `&#123;` for a literal brace; a `<template>` with no binding is kept as written |
| text beside the elements of a provider at the top of a loop row, `<Theme.Provider value={row}>"Hi"<li>…</li></Theme.Provider>` | the text in an element, `<span>"Hi"</span>` |

A literal attribute value holding `__pp_` is refused as
`RAHTI_RUNTIME_ATTRIBUTE`, as such a name is. What a value turns out to be
is the type-check's: a binding between tags that holds an object is an
error there, see "Typed Scripts".

## Server Values and Client Code

`@{…}` is Rust and `{…}` is JavaScript, wherever either is written: in
markup, in an attribute, on a component tag and in a `<script>`, where
`const rows = @{rows};` writes any `Serialize` value as JSON. `@{…}` inside
a `{…}` binding is refused (`RAHTI_SERVER_VALUE_IN_BINDING`): hand the value
to the script and write its name in the binding. In a `<script>` an `@{…}`
holds one closed Rust expression (`RAHTI_SCRIPT_VALUE`), and a literal `@{`
is written `@@{`. A data `<script>`, one whose `type` is not JavaScript,
holds text or one `@{data}` and takes no `{…}` binding (`RAHTI_DATA_SCRIPT`).

A server value never goes inside client code. HTML escaping is not
JavaScript escaping: the browser decodes `&#39;` back to `'` before the
runtime runs a handler or evaluates a `{…}` binding, so a value placed there
can end the string it sits in and execute. Hand the value over as data and
write its name in the client code:

```rust
html! {
    <section>
        <button onclick={pick(id)}>"Pick"</button>
        <script>r##"
            const id = @{user.id};
            /** @param {number} id */
            function pick(id) { /* … */ }
        "##</script>
    </section>
}
```

`html!` refuses each other form at compile time, with the form above as the
fix:

| Written | Refused because |
| --- | --- |
| `onclick=@{handler}` on an element | a server value would run as a handler |
| `title="Hi @{name}"` | `@{…}` in a quoted value is text, never interpolated |
| `"Hi {name}"`, `class="row {state}"` | a `{…}` inside quotes is text, not a binding: write `"Hi "{name}` and `class={"row " + state}`, and a literal brace as `&#123;` and `&#125;` (`RAHTI_BRACE_IN_TEXT`) |
| `onclick="save()"` | a handler is client code, written as a binding: `onclick={save()}` |
| `{greet(@{name})}`, `title={label + @{suffix}}` | a `{…}` binding is browser source, copied through as written |

A spread that writes a native handler (`onclick`) from a string value is
refused at render (a debug assertion; dropped in release). A value's braces
are escaped wherever it lands, so `title=@{comment}` and `<p>@{comment}</p>`
are always text.

A page and a layout have no props: no tag places them, so `pp.props` read in
a route file is refused (`RAHTI_PROPS_IN_ROUTE_FILE`). Their values are the
function's own, `@{title}` in the markup and `const title = @{title};` in the
script for client code to read.

### Integers a Browser Rounds

JavaScript has one kind of number, exact up to ±9,007,199,254,740,991. A
larger integer reaches a script, a prop, an rpc's answer or a socket's frame
with its last digits changed: `const id = @{order.id};` reads
`9007199254740992` for `9007199254740993`, and that id sent back names
another row. Send such an integer as text, and take text where it comes back:

```rust
use axum::http::StatusCode;

#[derive(serde::Serialize)]
pub struct OrderRow {
    pub id: String, // order.id.to_string()
    pub total_cents: i64,
}

#[rpc]
pub async fn cancel(id: String) -> rahti::Result<()> {
    let id: i64 = id
        .parse()
        .map_err(|_| rahti::Error::new(StatusCode::NOT_FOUND, "Order not found"))?;
    crate::orders::cancel(id).await
}
```

A script reads it as `@{order.id.to_string()}`. The markup of a page, a layout
and a server component writes `@{order.id}` digit for digit; in a client
component it is a prop, so declare the parameter a `String`.

A development server reads what it sends, and `cargo rahti status` names each
place as `note[rounded-integer]`, with the Rust type, the field and the number.
It sees a value only when one that large is sent: test with an id of that size
where ids can reach it. A `route.rs` writes its own response and is not read.

## Complete Directive and API Surface

**These lists are closed.** If something is not listed, it does not exist;
do not infer it from React, Vue, Alpine or another runtime.

### Template syntax

| Syntax | Where | Purpose |
| --- | --- | --- |
| `{expression}` | text, and attribute values | reactive text or attribute value |
| `on…={…}` (any native event: `onclick`, `oninput`, `onsubmit`, …) | any element | event handler |
| `pp-for="item in items"` / `"(item, index) in items"` | **`<template>` only** (`RAHTI_FOR_OFF_TEMPLATE`) | keyed list |
| `key={expression}` | the repeated element inside `pp-for`; a client component's tag | row identity; a new key mounts a fresh component |
| `pp-ref={ref}` | elements; a client component's tag, for its root element | element handle (`pp.ref`) or callback ref |
| `value={expression}`, `checked={expression}` | `<input>`, `<textarea>`, `<select>`; checkbox, radio | the control's live value; see "Form Controls" |
| `style={cssText}` | any element | dynamic inline style, as a CSS **string** |
| `{...object}` | any element or client component tag, where an attribute name goes; once per tag | spread a JavaScript object into attributes, or into a client component's props |
| `<Theme.Provider value={…}>` | markup | context provider; see "Context" |
| `<x-dynamic is={tag}>` | markup | the client component a client value names |

The list is closed: a directive PulsePoint does not have, such as `pp-if`,
`pp-show` or `pp-model`, is refused (`RAHTI_UNKNOWN_DIRECTIVE`).

A link, a scrolling pane and a loading file need no attribute of
PulsePoint's: a link kept out of client navigation says so as HTML does,
with `rel="external"`, a `target` or `download`; a pane keeps its scroll by
its `id`; a `loading.rs` is shown as written. See `pulsepoint-navigation.md`.

A dynamic style is the `style` attribute itself, bound to CSS text. One
attribute has one value, so declarations that never change are part of the
string: `style={"font-weight: 700; width: " + width + "px"}`. An object is
refused (`RAHTI_STYLE_OBJECT`).

A spread is written as JavaScript writes it, where an attribute name goes:

```rust
<span class="chip" {...extra}>"Rust"</span>
// in the script: const extra = { title: label, "aria-pressed": on, inert: locked };
```

The object after the dots is any expression of the scope: `{...extra}`,
`{...pp.props.rest}`, `{...chipAttributes(item)}`. A key whose value is
`null` or `undefined` writes no attribute; an HTML boolean (`disabled`,
`inert`, `hidden`, …) is written bare when `true` and dropped when `false`;
an `aria-*` or `data-*` boolean is written as `"true"` or `"false"`. A spread
writes attributes only: a key that starts with `on` is dropped, so a handler
is always written as `on…={…}` on the element. An element takes one spread
(merge two objects in the script), and so does a client component's tag,
where the object's keys fill its props. This is the client spread; a set of attributes
computed in Rust is `@{..attrs}` (see "Spreading Attributes" in
`rendering-and-components.md`). In a client component, `{...pp.props.rest}`
spreads the object its tag is given.

### Hooks

A script's `pp` holds thirteen hooks: `pp.state`, `pp.memo`, `pp.effect`,
`pp.layoutEffect`, `pp.ref`, `pp.imperativeHandle`, `pp.context`,
`pp.errorBoundary`, `pp.pathname`, `pp.searchParams`, `pp.params`, `pp.id`, and the `pp.props` bag. Each one, with an
example, and what to write for a hook React has and PulsePoint does not, is
in `pulsepoint-hooks.md`. A hook outside the list is refused at compile time
(`RAHTI_UNKNOWN_HOOK`).

### Utilities

A script's `pp` also holds `pp.createContext`, `pp.redirect`, `pp.rpc` and
`pp.socket`. The global `pp` a module under `public/js/` sees holds those
and `pp.mount`, `pp.enablePerf`, `pp.disablePerf`, `pp.getPerfStats` and
`pp.resetPerfStats`. `pp.registerClient` is called by the generated
`/_rahti/client.js`; an application never calls it.

Tailwind projects also expose the scaffold's browser helper `twMerge(classes)`.
It is a global function, not a `pp.*` API. Call it explicitly in a compiled
class binding or component script when utilities conflict; static class
attributes are not automatically merged. The plain CSS scaffold does not
supply it: when `css.engine` is `plain` or `none`, `html!` refuses a bare
`twMerge` as a name nothing gives (`RAHTI_UNKNOWN_NAME`), and a merge helper
the application publishes itself is read as `window.twMerge`. Read "Tailwind
class merging: agent contract" in `configuration-and-tooling.md` before
adding class composition helpers or changing CSS engines. This frontend
behavior needs no Rust merger dependency.

### Runtime-managed — never author

A template writes two `pp-` attributes, `pp-for` on a `<template>` and
`pp-ref`. Every other `pp-` name, and every name that holds `__pp_`, is the
runtime's or the compiler's (`RAHTI_RUNTIME_ATTRIBUTE`): `pp-script` and
`pp-data` on a compiled script, `pp-on*` for a compiled handler
(`RAHTI_OWNED_ATTRIBUTE`), `pp-app` on the description, and the `x-` tags
`html!` writes for client components. A `pp-on*` attribute written by hand
is a compile error, and a spread that writes one is refused at render (a
debug assertion; dropped in release).

### Coming from React

The thirteen hooks do the work of React's whole list. A stable callback is a
plain function, reducer-style updates and pending or optimistic values are
`pp.state`, an outside store is `pp.effect` with `pp.state`, and a modal or
a menu is a native `<dialog>` or `popover`: "Hooks" in `pulsepoint-hooks.md`
has the table, React hook by React hook. A ref reaches a component through
a prop, and a loading region is a `loading.rs`. A browser API is called
directly, `navigator.gpu`, `new Worker(…)`, `localStorage`
(`pulsepoint-web-apis.md`).

## Authoring Model

PulsePoint scripts are plain JavaScript inside the reactive root:

```rust
html! {
    <section>
        <p>{count}</p>
        <button onclick={setCount(value => value + 1)}>"Increment"</button>
        <script>r##"
            const [count, setCount] = pp.state(0);
        "##</script>
    </section>
}
```

The root and script are one component scope. Hooks must run in a stable order
during every render, as in React. Do not call hooks conditionally or after the
component is disposed. A script runs from top to bottom on every render and
cannot wait, so `await` at its top level is refused
(`RAHTI_TOP_LEVEL_AWAIT`): put the call in an async function and call it from
an effect.

## Server and Client Components

The runtime renders a route from its description. Each route file, the root
layout, every nested layout and the page, is one template Rahti wrote for
this request, mounted whole, so a route file's template is one element
(`RAHTI_ONE_ROOT`) and its script is that file's scope. Matching shared layouts stay mounted
across SPA navigation, including their state. See `pulsepoint-navigation.md`.

A client component is the other kind of scope. Its definition, a template
that is the same for every instance, is sent once and the runtime defines a
custom element for it, `<x-dialog-content>` for `DialogContent`. Each tag is
one instance with its own state:

- **One template.** Rust runs once per tag only to write the tag's props; it
  never chooses the markup. A function that returns one `html!` or another
  by a Rust condition is refused (`RAHTI_CLIENT_TEMPLATES`): the browser
  chooses, with `hidden={…}` or a `<template pp-for>`.

  ```rust
  if open { html! { <div>…</div> } } else { html! { <p>…</p> } }   // refused
  html! { <div><p hidden={!open}>…</p></div> }                     // one template
  ```

- **One element is its root.** The element is what its tag renders; its
  `<script>` goes inside it.
- **Its props are what its tag carries.** See "`pp.props`" below and
  "Server and Client Components" in `rendering-and-components.md`.
- **Its own `<style>`** is adopted once and scoped to its tag with
  `@scope (x-name)`.

A server component is no scope at all. It renders on the server into the
template of the file that places it, and the runtime sees only the markup it
wrote, as if the writer had written it there.

A client component re-renders when its own state changes, and when a render
above it gives it something new: a prop whose value changed by identity, or,
for a component that holds children written between its tags, a change in
the scope of the file that wrote them. A child whose props are the same
values is skipped. A function or object the parent builds during its render
is a new value every time, so a child given one re-renders with every parent
render; see `pulsepoint-performance.md`. When a component re-renders, its
script runs again and every `pp.effect` written without a dependency list
runs again with it. An effect that drives the component imperatively
(listeners, observers, an opening scroll or focus position) therefore takes
`[]`; see "Controller Effects" in `pulsepoint-hooks.md`.

Several instances of one component on a page are separate scopes: two
copies of the same counter count independently.

## Names a Block Can Read

A block's client code reads names, and `html!` knows where each one can come
from. A name that comes from nowhere is a compile error,
`RAHTI_UNKNOWN_NAME`, on the name:

```rust
html! {
    <section>
        <p hidden={domians.length > 0}>"No domains yet."</p>   // no `domians`
        <button onclick={laod()}>"Reload"</button>             // no `laod`
        <script>r##"
            const [domains, setDomains] = pp.state([]);
            async function load() {
                setDomians(await pp.rpc("list_domains", {}));  // no `setDomians`
            }
        "##</script>
    </section>
}
```

```text
error: rahti[RAHTI_UNKNOWN_NAME]: this binding reads `domians`, a name nothing gives it.
       Did you mean `domains`?
       …
       run: cargo rahti explain RAHTI_UNKNOWN_NAME
```

Every refusal names its code this way and ends with that command, which
prints the rule, a wrong form beside the right one, and the section of these
documents that teaches it.

A refusal in a binding or a handler is underlined at the token. A
`<script>` body is one Rust string, which a compiler error cannot point
inside, so rustc's arrow is at the script's first line and the message
names the exact place, `(at file:line:column)`, counted from one as an
editor counts:

```text
error: rahti[RAHTI_UNKNOWN_NAME]: this script reads `setDomians` (at src/app/domains/page.rs:9:17),
       a name nothing gives it. Did you mean `setDomains`?
  --> src/app/domains/page.rs:6:17
```

Open the file at that line and column; the arrow says only which script.

What each kind of code can read:

| Code | Names it can read |
| --- | --- |
| A `<script>` | what it declares, `pp`, and the window |
| A `{…}` binding, a `pp-for` collection | what the file's script declares at its top level, the rows and indexes of the `pp-for`s it is written in, `pp`, and the window |
| A handler | the same, and its event, `event` |

The file is the route file or client component whose template the code
lands in: the markup it writes itself, the markup of the server components
it places, `Html` it builds in a `let` or a function, and the children it
writes between a component's tags. In a client component `pp.props` is read
too.

The window is the language's and the browser's own names (`document`,
`fetch`, `setTimeout`, `localStorage`) and any name that starts with a
capital letter: `Math`, `JSON`, `IntersectionObserver`, and a class a vendored
library publishes, such as `Chart`. A lower-case name another script put on
the window is read through it, `window.gtag(…)`, and `typeof name` asks
whether a name exists without reading it.

Some of the window's members are named like an application's own state:
`open`, `close`, `closed`, `stop`, `focus`, `blur`, `print`, `scroll`, `top`,
`parent`, `self`, `origin`, `frames` and `opener`. These are not read bare.
`hidden={!open}` means the file's `open`, and with no `open` declared it is
`RAHTI_UNKNOWN_NAME` rather than a silent read of `window.open`. Write the
window's own as `window.open(url)`, `window.print()`, `window.close()`.

A value from another file is not a name here. Pass it as a prop and read
`pp.props.name` (see "`pp.props`").

Write client code where its scope is written:

- markup that is part of a file goes in that file's template;
- markup Rust decides about (rendered or not, or once per item of a Rust
  list) goes inside a server value in that file's template, where it is
  still part of the file:

  ```rust
  html! {
      <ul>
          @{if admin { html! { <li><button onclick={bump()}>"Bump"</button></li> } } else { Html::empty() }}
          @{Html::concat(items.iter().map(|item| html! {
              <li hidden={tick > 3}>@{item}</li>
          }))}
          <script>r##"
              const [tick, setTick] = pp.state(0);
              function bump() { setTick(tick + 1); }
          "##</script>
      </ul>
  }
  ```

- content of a component that reads the writer's state goes between the
  component's tags, `<Frame><p>"tick "{tick}</p></Frame>`;
- markup that needs a value of the writer's and is used in several places is
  a client component given the value as a prop, `<Shape tick={tick} />`,
  which reads `pp.props.tick`.

A template built on its own, in a `let` or a helper function, is checked
where `html!` can see the script it will read: in the file that holds that
script. A server component's markup reads the script of whichever file
places it, so its names are not checked against any one script; keep client
code out of a server component and write it in the file, or make the
component a client one.

A second `<script>` in the same file is a compile error,
`RAHTI_SECOND_SCRIPT`, and a `<script>` among a component's children or a
loop's rows is `RAHTI_SCRIPT_PLACE`.

A script is always checked. What is read *off* a name (`pp.sate(…)`,
`domain.nmae`) is not a name; see "State Reads" in `rpc-and-uploads.md` for
the fields that are checked.

## Shared Client Helpers

A function more than one page needs and that renders nothing — a money or
date formatter, a slice of a list — is written once, in a module under
`public/js/`, and published on the window. Every block reads it from there.
A block's script cannot `import`, and a function pasted into a second
script is reported by `cargo rahti check` as `RAHTI_DUPLICATE_CLIENT_CODE`.

Three files, each written once:

```javascript
// public/js/format.js
// @ts-check
export const format = {
    /** @param {number} value */
    money(value) {
        return new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(value);
    },
    /**
     * @template T
     * @param {T[]} rows
     * @param {number} page counted from 1
     */
    pageOf(rows, page, size = 10) {
        return rows.slice((page - 1) * size, page * size);
    },
};

window.format = format;
```

```javascript
// public/js/app.js, which main.js imports before the mount
import "./format.js";
```

```typescript
// public/js/globals.d.ts
declare var format: typeof import("./format.js").format;
```

Then, in any template:

```rust
html! {
    <section>
        <template pp-for="row in window.format.pageOf(rows, page)">
            <p key={row.id}>{window.format.money(row.total)}</p>
        </template>
        <script>r##"
            const [page, setPage] = pp.state(1);
            const rows = @{rows};
        "##</script>
    </section>
}
```

- **One object per subject.** `window.format`, `window.paging`: a lower-case
  name of the application's own, read through `window.` (a bare lower-case
  name is `RAHTI_UNKNOWN_NAME`; see "Names a Block Can Read").
- **`// @ts-check` and JSDoc** on the module make `cargo rahti check` type
  it, and the one line in `globals.d.ts` gives every call in every template
  that type: `window.format.mony(…)` and a wrong argument are errors at the
  binding. Without the declaration the name is known and its members are
  open.
- **Import it from `public/js/app.js`**, by relative path, so it is loaded
  and published before `pp.mount()`. `app.js` is the application's file for
  its own imports; `main.js` imports it and stays as the scaffold wrote it,
  so `cargo rahti upgrade` keeps the entry current. Restart the server after
  adding an import: the preload list is read at startup.
- **Pure functions only.** A helper takes what it needs as arguments and
  returns a value. It calls no hook: `pp.state`, `pp.effect` and the rest
  belong to a block's own script. Something with state or markup is a
  `#[component]`; see "Wrapping a Native Input" in
  `rendering-and-components.md`.
- **Call the helper where its value is used**, in the binding or the
  handler: `onclick={setRows(window.format.pageOf(rows, page + 1))}`. Do not
  wrap it in a script function of the same shape on every page,
  `const next = () => { setRows(window.format.pageOf(rows, page + 1)); }`:
  that wrapper written in two scripts is itself reported as
  `RAHTI_DUPLICATE_CLIENT_CODE`. When two pages need the same wrapper around
  the same state, they hold the same control, and it is a `#[component]`;
  see "Write It Once" in `rendering-and-components.md` for exactly what the
  check compares.
- **Server-rendered text needs no helper.** A value formatted once, on the
  server, is formatted in Rust and written with `@{…}`.

## First-Party UI Is PulsePoint From the Start

PulsePoint is the event, state and reactivity model for a block's own UI, not
an enhancement added afterwards:

- put the button, form, input, menu, filter or list in the `html!` of the
  block that owns it;
- bind its events with `on…={…}`, keep its values in `pp.state`, render
  conditions with `hidden={…}` and lists with `pp-for`;
- reach for `pp.ref` + `pp-ref` only for real imperative access: focus,
  measurement, media, canvas, third-party widgets, clearing a file input;
- do lifecycle work in `pp.effect`, and call the server with `pp.rpc`.

Never build a parallel JavaScript layer for it: no ids added so a script can
find an element, no `data-*` attributes as private state or as click targets
for a scanning script, no `addEventListener` for ordinary clicks and inputs,
no `innerHTML` repaints of lists, no hand-rolled store or event bus for state
one component owns. Direct DOM APIs are the narrow escape hatch for
integrations, and even then they live behind `pp.ref` + `pp.effect` in the
owning component.

In this example `items` is a typed server value, `let items: Vec<Item> = …;`
above the template, which is what types `item` in the `filter` callback.

```rust
html! {
    <section>
        <input value={query} oninput={setQuery(event.currentTarget.value)} />
        <button onclick={setQuery("")} disabled={query.length === 0}>"Clear"</button>
        <ul>
            <template pp-for="item in shown">
                <li key={item.id}>{item.label}</li>
            </template>
        </ul>
        <script>r##"
            const [query, setQuery] = pp.state('');
            const items = @{items};
            const shown = items.filter((item) => item.label.toLowerCase().includes(query.toLowerCase()));
        "##</script>
    </section>
}
```

## Bindings

### Value Rendering

A `{expression}` does not print its value with `String(...)`. PulsePoint
serializes a bound value the way React serializes a JSX child, and the rules
below are the runtime's behavior, not an accident. Read them before binding a
value whose type is not a plain string or number — most surprises reported as
"my binding is blank" are one of these rules working as designed.

**Text position.** A `{expression}` between tags renders as:

| Value | Rendered text | Note |
| --- | --- | --- |
| `"text"`, `42`, `12n` | the value, HTML-escaped | |
| `true` / `false` | nothing | *both* booleans, not only `false` |
| `null` / `undefined` | nothing | |
| `""` | nothing | it is the empty string, not a blank |
| `0` | `0` | falsy but printed |
| `NaN` | `NaN` | |
| an array | each item rendered by these same rules, concatenated with no separator | `[1, null, 2]` → `12` |
| an object, function, or symbol | a type error in `cargo rahti check`; in the browser nothing, plus a `[PP-ERROR]` console line that fails `cargo rahti status` | React throws here; PulsePoint omits the value and reports it |

The boolean row is the one that costs time. A value seeded from Rust as
`false`, or an `Option::None` seeded as `null`, arrives in the browser
correctly and then renders as an empty span:

```rust
<p>"Admin: "<span>{admin}</span></p>   // admin === false → renders nothing
```

Spell the display out in the expression instead of binding the raw value:

```rust
<p>"Admin: "<span>{admin ? "yes" : "no"}</span></p>
<p>"Role: "<span>{role ? role : "none"}</span></p>
```

The same rule is why the React `&&` idiom leaks a zero. `{items.length && "…"}`
renders `0` when the list is empty, because `0` prints and only booleans and
nullish values vanish. Use a ternary, or `{items.length > 0 && "…"}`.

There is no escape hatch to raw HTML from a `{…}` binding. Text bindings are
always escaped, and an attribute value is escaped such that it cannot close its
quote or introduce an event handler. No object renders as markup, whatever
its keys: an object is omitted with the warning above. Trusted markup is the
server's job — `Html::from_raw` in Rust.

**Attribute position.** `name={expression}` follows the same family of rules,
split by the kind of attribute:

| Attribute kind | Value | Result |
| --- | --- | --- |
| HTML boolean (the list below) | `true` | attribute present |
| | `false`, `null`, `undefined` | attribute absent |
| | falsy primitive (`""`, `0`, `NaN`) | attribute absent |
| | truthy primitive | present, carrying that value |
| anything else (`class`, `title`, `aria-*`, `data-*`) | `true` / `false` | the literal strings `"true"` / `"false"` |
| | `null` / `undefined` | attribute absent |
| | `0`, `NaN` | `"0"`, `"NaN"` |

The HTML boolean attributes are `allowfullscreen`, `async`, `autofocus`,
`autoplay`, `checked`, `controls`, `default`, `defer`, `disabled`,
`download`, `formnovalidate`, `hidden`, `inert`, `ismap`, `itemscope`,
`loop`, `multiple`, `muted`, `nomodule`, `novalidate`, `open`, `playsinline`,
`readonly`, `required`, `reversed`, `selected`, `shadowrootclonable`,
`shadowrootdelegatesfocus` and `shadowrootserializable` — the same list an
`@{…}` server value is held to. `draggable`, `contenteditable`, `spellcheck`
and `translate` are not on it: they read a word, so `draggable={canDrag}`
renders `draggable="true"` or `draggable="false"`, which is what the browser
expects.

A boolean on a non-boolean attribute is serialized rather than dropped, because
`aria-pressed` and `data-` flags are string-valued in the DOM and an author
writing `aria-expanded={open}` means `"true"`/`"false"`, not presence. Here a
template differs from React.

A nullish value removes the attribute, at the first render and whenever the
value becomes nullish later: `title={null}` writes no `title`, and
`href={url ?? null}` makes a link with no `href`. An empty string is a value:
`src=""` re-requests the current document and `href=""` links to it. So a URL
that may be empty text is written `src={avatar || null}`.

An `<img>` whose `src` is not an image the browser can load reports a load
error, `hidden` or not; the development client records it as `Failed to load
img`, and `cargo rahti status` and `check` count it as an error and fail:

```rust
<img src={avatar} />                       // avatar is "": a load error
<img src={avatar ? avatar : ""} />         // the same
<img src={avatar ? avatar : "data:,"} />   // an empty file is not an image
<img hidden={!avatar} src={avatar} />      // hidden, and still loaded
```

The last one loads nothing while `avatar` is `null`, and fails when it is
`""`. Write one of three forms. Until there is a URL, leave `src` out, show an
image the application ships in `public/`, or render no `<img>` at all:

```rust
// No `src`, so nothing is requested.
<img hidden={!avatar} src={avatar || null} alt="" />

// A real file, or a 1×1 transparent GIF when nothing should show.
<img hidden={!avatar} src={avatar ? avatar : "/img/avatar-blank.svg"} alt="" />
<img hidden={!avatar} src={avatar ? avatar : blank} alt="" />

// No element until the URL exists: a list of none or one.
<template pp-for="url in avatar ? [avatar] : []">
    <img key={url} src={url} alt="" />
</template>

<script>r##"
    const [avatar, setAvatar] = pp.state(/** @type {string | null} */ (null));
    const blank = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
"##</script>
```

The default Content Security Policy admits a `data:` image.

A URL attribute the browser parses or fetches as soon as it is set — `src`,
`srcset`, `sizes`, `imagesrcset`, `imagesizes`, `poster` — is written with a
binding like any other, and the browser only ever sees its evaluated value.
Until the owning block renders, the runtime keeps the unevaluated `{…}` text
off the real attribute, so no request goes out for the expression and no
`srcset` parse warning reaches the console. That holds wherever the element
first appears: in a page, in children written between a component's tags, and
in the rows a `pp-for` inserts, including rows that are client components.
The holding attribute is runtime-managed and gone once the block renders; never
write it or select on it.

```rust
<template pp-for="photo in photos">
    <img key={photo.id} src={photo.url} alt={photo.alt} />
</template>
```

**`pp-for` collections.** A non-iterable collection renders no rows and logs a
`[PP-ERROR]`; `null` and `undefined` render no rows silently. Binding a value
that is an object rather than an array is therefore a blank list and a
reported error.

### Events

Rahti authoring commonly uses:

```rust
onclick={save()}
oninput={setName(event.currentTarget.value)}
```

A handler reads its event as `event`, and the element it is written on as
`event.currentTarget`. `event` is always the event: a script binding or a
`pp-for` row of that name is not what a handler reads. Any other name a
handler reads is the file's scope's, and one nothing declares is refused
(`RAHTI_UNKNOWN_NAME`).

The event names two elements, and which to read depends on the element the
handler is written on:

- on an `<input>`, a `<select>` or a `<textarea>`, `event.target` and
  `event.currentTarget` are the same element, so `event.target.value` and
  `event.currentTarget.value` read the same value: write either;
- on an element with children, such as a `<button>` holding an icon or a
  `<form>`, `event.currentTarget` is the element the handler is written on
  and `event.target` is whichever descendant the event started on. Read the
  handler's own element as `event.currentTarget`:
  `new FormData(event.currentTarget)` in an `onsubmit`.

The browser clears `event.currentTarget` once the handler returns, so it is
`null` after an `await`: read it into a `const` first.

A handler is an expression or a statement body, `onclick={if (open) {
close(); }}`. An expression that evaluates to a function is called with the
event, so `onclick={save}` runs `save(event)`, and `cargo rahti check`
refuses a function there whose parameter is not the event: `save(id)`,
taking a number, is called `onclick={save(id)}`. A quoted handler is text and
never runs (`RAHTI_QUOTED_HANDLER`).

Use native lowercase HTML event names, not JSX names such as `onClick`.
Long native names such as `onlostpointercapture` work the same way: their
binding runs when the event fires, never while rendering the element. A
custom event's name may hold digits and hyphens: `onitem-change={…}` runs
for an `item-change` event dispatched on the element or bubbling to it.

A handler runs only while its element is in the document. An event that
reaches an element after its component unmounted (the `close` a `<dialog>`
fires when a navigation tears it down, say) runs nothing, because the scope
it would read is gone.

A handler runs in the scope of the file that wrote it, wherever its element
renders. One written on a client component's root element is that
component's, like any other it writes:

```rust
#[component]
pub fn SubmitForm() -> Html {
    html! {
        <form onsubmit={handleSubmit(event)}>
            "…"
            <script>r##"
                function handleSubmit(e) { e.preventDefault(); }
            "##</script>
        </form>
    }
}
```

A handler in children written between component tags runs in the scope of
the file that **wrote** it, not the component it renders inside, so the
function it calls must be declared in that file's script.
`[PP-ERROR] Handler failed: fn() … TypeError: fn is not a function` from a
handler that clearly fired means the function lives in the wrong script;
moving the element into a wrapper component does not change its owner.

A component's tag is not an element the writer owns, so a native handler on
it handles nothing and is refused (`RAHTI_HANDLER_ON_COMPONENT`). The
component decides which of its elements reacts to what, and tells its
writer through a callback; see "Callback props". An `on…=@{…}` is a compile
error on every element (`RAHTI_SERVER_HANDLER`).

### Callback props

A client component tells its writer something through a callback: a
parameter of type `rahti::client::Callback<T>`, `T` being what the component
calls it with. The writer hands it a function at the tag, by the
parameter's name; the component calls it as `pp.props.onName(…)`:

```rust
use crate::rahti::client::Callback;
use crate::rahti::{Html, component, html};

#[component]
pub fn Picker(on_pick: Callback<u32>) -> Html {
    html! {
        <div class="picker">
            <button type="button" onclick={pp.props.onPick(1)}>"One"</button>
            <button type="button" onclick={pp.props.onPick(2)}>"Two"</button>
        </div>
    }
}
```

```rust
<Picker on_pick={(value) => setPicked(value)} />
<Picker on_pick={setPicked} />
```

- `Callback` is called with nothing (`pp.props.onClose()`),
  `Callback<String>` with one value, `Callback<(u32, String)>` with two.
  The script check types `pp.props.onPick` from `T`, so a call with a wrong
  value or a missing one is reported at its line. It types the writer's
  function from `T` too: in `on_pick={(value) => …}`, `value` is a
  `number`, and a setter or function that takes something else is reported
  at the tag.
- The writer's function runs in the writer's scope, with the writer's
  names; the component never sees them.
- A `Callback<T>` is one every tag passes: a tag that leaves it out stops
  the build there (`RAHTI_PROP_MISSING`). One a tag may leave out is
  `Option<Callback<T>>`, typed as possibly missing and called with `?.`,
  `pp.props.onClose?.()`, which calls nothing when the tag passed none.
- A camelCase name on the tag, `onPick={…}`, is JSX and refused with
  `on_pick={…}` (`RAHTI_JSX_ATTRIBUTE`).

#### A callback prop is a function

A `{…}` prop is evaluated as the tag renders, and the component is given
its value. A callback has to be given a function: a name, or an arrow that
calls one later. A call runs once, at render, and passes on what it returns:

```rust
<Dialog on_close={setConfirming} />                  // the setter itself
<Dialog on_close={() => setConfirming(false)} />     // a function that calls it
<Dialog on_close={setConfirming(false)} />
// RAHTI_PROP_CALLED: `setConfirming` is a state setter: the call changes
// state while the page renders, and gives nothing.
```

`html!` refuses the calls that can never give a function: a setter of the
file's own `pp.state`, in any prop, and, in a callback, a function the
file's script declares with a body that returns no value. A call that may
return a function, `on_close={closer(id)}`, is left alone.

Inside the component a callback is called, never shown: `{pp.props.onPick}`
in text, or as an attribute no event names, is refused
(`RAHTI_CALLBACK_AS_VALUE`). A handler calls it with what the writer is
told, `onclick={pp.props.onPick(id)}`. Given bare, `onclick={pp.props.onClose}`,
it is called with the event, so only a callback that takes nothing, or the
event, is given bare; `cargo rahti check` refuses any other at the handler.

### Form Controls

A form submit reads its own fields: `FormData` from the submitted form, sent
with `pp.rpc`. The input `name`s are the payload, the rpc's parameter names
receive them, and validation happens in Rust:

```rust
html! {
    <form onsubmit={save(event)} novalidate>
        <input name="name" value=@{user.name} autocomplete="name" />
        <p hidden={!errors.name}>{errors.name}</p>
        <input name="email" type="email" value=@{user.email} autocomplete="email" />
        <p hidden={!errors.email}>{errors.email}</p>
        <button disabled={saving}>{saving ? "Saving…" : "Save"}</button>
        <script>r##"
            const [saving, setSaving] = pp.state(false);
            const [errors, setErrors] = pp.state({});

            async function save(event) {
                event.preventDefault();
                if (saving) return;
                const data = Object.fromEntries(new FormData(event.currentTarget));
                setSaving(true);
                try {
                    await pp.rpc('save_profile', data);
                    setErrors({});
                } catch (failure) {
                    setErrors(failure.errors); // 422 field messages from Validator
                } finally {
                    setSaving(false);
                }
            }
        "##</script>
    </form>
}
```

```rust
#[rpc(auth)]
pub async fn save_profile(name: String, email: String) -> Result<()> {
    let mut validator = Validator::new();
    validator.required("name", &name).required("email", &email).email("email", &email);
    validator.finish()?;
    // the signed-in member comes from the session, never from the payload
    Ok(())
}
```

- `FormData` values are strings: declare `String` parameters and parse or
  validate in Rust. A field the rpc does not declare is not read.
- `event.currentTarget` is the form that owns the handler, wherever the
  submit came from.
- A rejected `pp.rpc` is a `PulsePoint.RuntimeRpcError`; `failure.errors` is the field map a
  `Validator` produced (HTTP 422). Expected 4xx refusals are not logged as
  console errors: handle them and show them.
- Do not read a form through a ref per input, or attach a submit listener in
  an effect.

**A control's value is HTML's, or a binding's.** A literal, `value="text"`
or a bare `checked`, is HTML's default: the field starts with it and is then
the user's. A server value, `value=@{user.name}`, is a literal written per
request. A binding, `value={name}` or `checked={done}`, is the control's live
value: the runtime writes the property on every render, so the field shows
the state, and an `oninput` (or `onchange`) handler sets the state from what
the user typed. A `value` bound to `undefined` or `null` is an empty field.
Give the state a defined initial value.

With no such handler on the field or around it, what the user types stays only
until the next render, whatever causes it: a list that arrives late, a button
that goes busy. `cargo rahti check` names each such field as
`note[RAHTI_UNHANDLED_FIELD]`. To edit a chosen row, hold the text in its own
state and set it where the row is chosen:

```rust
<input name="title" value={title} oninput={setTitle(event.currentTarget.value)} />
<button type="button" onclick={choose(row)}>"Edit"</button>
```

```js
/** @param {Row} row */
function choose(row) {
    setSelected(row);
    setTitle(row.title);
}
```

A bound control is controlled. After an edit no handler took (a character
the handler refused, a checkbox it left as it was) the control shows the
binding's value again, whichever element's handler heard the event, the
control's own or its form's. That holds for a field's text, a checkbox's or
radio group's `checked`, and a `<select>`'s choice. After the form's reset
(`form.reset()`, a reset button) each bound control shows its state again,
and the others return to HTML's defaults: set the state too when the reset
should empty a bound field. When a handler rewrites what is typed (upper
case, digits only, a separator), the caret stays where the typing left it.

A `<select>`'s choice is bound on the `<select>`, `value={choice}`. `selected`
on an `<option>` is HTML's default selection, which the select's value
replaces as soon as it is set, so `selected={…}` is refused
(`RAHTI_BOUND_SELECTED`):

```rust
<select value={choice} onchange={setChoice(event.currentTarget.value)}>
    <option value="a">"A"</option>
    <option value="b">"B"</option>
</select>
```

A `<select>` with no `value` shows its first option, as in HTML, also when
`pp-for` writes the options.

A `<select multiple>` is bound the same way, to an array of the chosen
values, and its handler reads `selectedOptions`:

```rust
<select multiple value={tags} onchange={setTags(Array.from(event.currentTarget.selectedOptions, (option) => option.value))}>
    <option value="rust">"Rust"</option>
    <option value="html">"HTML"</option>
    <option value="css">"CSS"</option>
</select>
```

A controlled `type="number"` input compares its text with the bound value by
number, as React does: while the state is `1`, the user's own `1.0` or `01`
stays as typed instead of being rewritten mid-keystroke. Parse the text in
the handler (`setAmount(target.valueAsNumber)` or `Number(target.value)`)
and keep the state numeric.

A discrete event (`submit`, `click`, `keydown`) commits any pending render
before its handler runs, so a handler always reads the state every earlier
edit produced: typing then pressing Enter, or an autofill followed by a
submit in the same frame, never submits stale state.

### Conditional Rendering

There is no conditional directive, and a binding renders text, never
elements: `{open && <p>"…"</p>}` and a `.map()` that returns markup are
refused (`RAHTI_MARKUP_IN_BINDING`). In order of preference:

1. **`hidden={…}`** — the default. The element stays in the DOM with its
   state; only visibility changes. Guard expressions inside it
   (`{target?.name}`), because a hidden subtree still renders.
   `hidden` is `display: none` from the browser's own stylesheet, and any
   `display` rule on the element overrides it; Tailwind's preflight makes it
   `display: none !important`, so it wins over `flex` or `grid` there.
2. **A ternary in a binding** — for text, classes and attributes:
   `{saving ? "Saving…" : "Save"}`, `class={"badge " + (admin ? "badge-admin" : "badge-user")}`.
3. **`pp-for` over a zero-or-one list** — when the node must truly leave the
   DOM (an expensive child, a duplicate field name, media that must stop):

```rust
<template pp-for="item in selected ? [selected] : []">
    <section key={item.id}>"…"</section>
</template>
```

An empty state is a `hidden` placeholder beside the list, not a branch:

```rust
<tbody>
    <tr hidden={rows.length !== 0}><td colspan="5">"No rows."</td></tr>
    <template pp-for="row in rows">
        <tr key={row.id}>"…"</tr>
    </template>
</tbody>
```

### Lists

For browser-owned reactive collections, use a template:

```rust
<ul>
    <template pp-for="(item, index) in items">
        <li key={item.id}>{index}": "{item.label}</li>
    </template>
</ul>
```

A loop has two forms: `row in rows`, and `(row, index) in rows` for the
position too. A row is one name, and the list is any expression. Another
sentence, such as `row of rows` or a destructured row, is refused at build
(`RAHTI_FOR_FORM`); read a row's fields inside the loop, `{row.id}`.

The collection must be iterable. Stable keys preserve row identity and local
state. Keys are unique within one `pp-for`: two loops under one parent, or a
loop beside keyed elements, may use the same keys. Where a loop shares its
parent, the runtime writes a comment before and after its rows, so code
that walks that parent's `childNodes` sees them; `children` and selectors
do not. For server-owned lists rendered once in Rust, use `Html::concat`
instead.

A component rendered inside a `pp-for` keeps its own loops. When a row
component with a `<script>` writes its own `<template pp-for>`, that loop is
compiled in the component's scope, not the surrounding row's, at any depth of
nesting:

```rust
#[component]
pub fn Code() -> Html {
    html! {
        <p>
            <template pp-for="(letter, index) in letters">
                <span key={index}>{letter}</span>
            </template>
            <script>r##"const letters = ["K", "7", "Q"];"##</script>
        </p>
    }
}

// In a page:
<template pp-for="row in rows">
    <article key={row.id}><Code /></article>
</template>
```

`letters` resolves in `Code` for every row the page's loop renders, even
though the page never defines it.

- Collections may be arrays or any synchronous iterable: `Set`, `Map`, typed
  arrays, strings, generators. A non-iterable value logs a `[PP-ERROR]` and renders no
  rows.
- Handlers inside a loop capture their own row, so later collection changes
  do not retarget an existing row's handler.
- Keys must be unique among siblings; duplicates warn and weaken diffing.
  Keyed rows that render identically are reused without being re-parsed —
  see "Keyed Rows Are Reconciled Per Row" in `pulsepoint-performance.md`.
- A component in a row is given that row's current values on every render
  of the loop's owner, even when its row is reused: a changed object prop
  (`item={photo}`) re-renders that child, and a callback prop
  (`on_remove={…}`) reaches the child as one stable function that calls the
  callback of the latest render, so the child never holds a stale closure.
- A `pp-ref={…}` in children handed to a component binds the writing
  file's ref, in a row as anywhere else.
- A client component cannot stand in a `<select>`, `<optgroup>` or
  `<colgroup>`: the browser's parser moves a custom element out of them
  (`RAHTI_MOVED_TAG`). Write the `<option>`s or `<col>`s themselves, repeated
  with a `<template pp-for>`, or place a server component there.

### Updating a List from an RPC

A list a page shows and an rpc changes is updated one of two ways. Use the
first unless the second's condition holds; never mix them for one list.

**1. Upsert the row the rpc returns.** The rpc returns the row as the
server saved it, id included. The script puts it in the list by id: a row
with that id is replaced, and a new one is added. The list is keyed by the
same id.

```rust
#[derive(serde::Serialize)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub done: bool,
}

pub async fn page() -> Html {
    let tasks: Vec<Task> = load_tasks().await;

    html! {
        <section>
            <form onsubmit={add(event)}>
                <input name="title" required />
                <button>"Add"</button>
            </form>
            <ul>
                <template pp-for="task in tasks">
                    <li key={task.id}>
                        <input
                            type="checkbox"
                            checked={task.done}
                            onchange={toggle(task.id, event.currentTarget.checked)}
                        />
                        {task.title}
                        <button onclick={remove(task.id)}>"Delete"</button>
                    </li>
                </template>
            </ul>
            <script>r##"
                const [tasks, setTasks] = pp.state(@{tasks});

                /** @param {Rahti.Response<"save_task">} saved */
                function upsert(saved) {
                    setTasks((rows) =>
                        rows.some((row) => row.id === saved.id)
                            ? rows.map((row) => (row.id === saved.id ? saved : row))
                            : [...rows, saved],
                    );
                }

                async function add(event) {
                    event.preventDefault();
                    const form = event.currentTarget;
                    upsert(await pp.rpc("save_task", Object.fromEntries(new FormData(form))));
                    form.reset();
                }

                /** @param {number} id @param {boolean} done */
                async function toggle(id, done) {
                    upsert(await pp.rpc("set_done", { id, done }));
                }

                /** @param {number} id */
                async function remove(id) {
                    await pp.rpc("delete_task", { id });
                    setTasks((rows) => rows.filter((row) => row.id !== id));
                }
            "##</script>
        </section>
    }
}

#[rpc]
pub async fn save_task(title: String) -> rahti::Result<Task> { /* insert, return the row */ }

#[rpc]
pub async fn set_done(id: i64, done: bool) -> rahti::Result<Task> { /* update, return the row */ }

#[rpc]
pub async fn delete_task(id: i64) -> rahti::Result<()> { /* delete */ }
```

The rules that make it safe:

- Every rpc that creates or changes a row **returns that row**, as the same
  Rust struct the list was rendered from, so one `upsert` serves create and
  update and the types agree.
- Update with the **function form** of the setter, `setTasks((rows) => …)`.
  After an `await`, the `tasks` the function closed over is the list as it
  was when the call started; a second call that finished in between would be
  overwritten by `setTasks([...tasks, saved])`.
- Build a **new array** (`map`, `filter`, a spread). `tasks.push(saved)`
  changes the array the state already holds, and nothing re-renders.
- The row's `key` is the id the server assigned. Never key by index, and
  never add a row under an id the browser made up.
- Change the list only after the rpc resolves. A rejected call leaves the
  list as it was; show `failure.message`.

**2. Re-read the list from the server.** When the server decides what the
list is — its order, its filter or page, rows other people change, or a
write that touches several rows — ask for the list again after the write
and replace the state with the answer:

```javascript
async function reload() {
    const rows = await pp.rpc("list_tasks", { filter }, { abortPrevious: true });
    if (rows?.cancelled) return;
    setTasks(rows);
}

async function archiveDone() {
    await pp.rpc("archive_done", {});
    await reload();
}
```

```rust
#[rpc]
pub async fn list_tasks(filter: String) -> rahti::Result<Vec<Task>> { /* the query the page ran */ }
```

`list_tasks` runs the query the page ran, so the two cannot disagree;
`abortPrevious` makes the newest request the one that lands. Rows keep
their identity across the replacement because they are keyed by id.

A first load and a write can cross. A count asked for when the page opens may
answer after the user added something, and it is then the older of the two: an
effect that loads takes its answer only when nothing changed while it waited.

```javascript
const changes = pp.ref(0); // every write adds one

pp.effect(() => {
    const before = changes.current;
    pp.rpc("cart_count", {}).then((count) => {
        if (changes.current === before) setCount(count);
    });
}, []);
```

Do not reload the page, navigate to the same URL, or patch the DOM to show
a change: the state is the list, and the markup follows it.

### Resetting a Component with `key`

A bound `key` on a component tag is the component's identity, as in React.
While the key stays the same, the component keeps its state across every
re-render of its owner; when the key changes, the old component is disposed
— effects cleaned up, state dropped — and a fresh one mounts in its place:

```rust
// In a page whose script has `const [draftId, setDraftId] = pp.state(1);`
<Draft key={draftId} />
<button onclick={setDraftId(draftId + 1)}>"New draft"</button>
```

Use it to reset a form or an editor when the record it edits changes,
instead of an effect that clears each field. `key` is the tag's own, never a
prop, and goes only on a client component's tag.

## Hooks

The whole list is in "Complete Directive and API Surface" above, and every
hook with an example is in `pulsepoint-hooks.md`. Hooks run at the top level
of the script, in the same order on every render, as in React; never call one
conditionally or after the component is disposed.

### `pp.props`

`pp.props` holds a client component's props: what its tag was given, with
snake_case names in camelCase. It reads the same in the script, in markup,
and in inline handlers, like `props.x` in JSX. Only a component has props; a
route file reads its values with `@{…}`, and children are placed with
`@{children}`, never read here (`RAHTI_CHILDREN_AS_PROP`):

- **a Rust parameter**, sent on the tag: `user_name: &str` is
  `pp.props.userName`, with the type the parameter has. In markup
  `@{user_name}` reads the same value;
- **a `{…}` prop** the writer evaluated in its own scope:
  `value={email}` is `pp.props.value`, with its real JavaScript type;
- **a callback**, `on_pick: Callback<u32>`, is `pp.props.onPick`, a
  function; an `Option<Callback<u32>>` the tag left out is `undefined`.

```rust
#[component]
pub fn Greeting(user_name: &str) -> Html {
    html! {
        <div class="greeting">
            <b>@{user_name}</b>
            <p>{name}</p>
            <button type="button" onclick={setName(pp.props.userName)}>"Reset"</button>
            <script>r##"const [name, setName] = pp.state(pp.props.userName);"##</script>
        </div>
    }
}
```

`key` and `pp-ref` on the tag are not props. Handlers read the props current
when the event fires. Derive values from `pp.props` on every render;
`pp.state(pp.props.x)` seeds independent state, as `useState(props.x)` does.
Children written between component tags read the scope of the file that
wrote them, never the placing component's `pp.props`.

#### Prop names are checked

A component's parameters are its props, and nothing else is one: each side
of a tag is held to the signature.

**A tag** passes props as fields of the component's props struct, so a
misspelled, doubled or undeclared one is rustc's "no field named" or
"specified more than once" at the prop, `{…}` props included:

```rust
html! {
    <MigrationDialog open={shown} curent={id} />
    // error[E0560]: struct `MigrationDialog<…>` has no field named `curent`
}
```

A `Prop` or `Callback` parameter, not in an `Option`, is one every tag
passes; a tag that leaves it out stops the build at the tag
(`RAHTI_PROP_MISSING`), in any file. A value the server knows may be left
out and is then its type's `Default`.

**The component** reads only what it declares: a `pp.props.name` in its
markup or script that no parameter declares is refused at the read
(`RAHTI_PROP_UNDECLARED`):

```rust
#[component]
fn MigrationDialog(open: Prop<bool>, current: Option<Prop<u32>>) -> Html {
    html! {
        <dialog open={pp.props.open}>{pp.props.curent}</dialog>
        // RAHTI_PROP_UNDECLARED: `MigrationDialog` reads `pp.props.curent`,
        // and no parameter of `MigrationDialog` declares `curent`.
    }
}
```

A prop is written on the tag in snake case, `online_now={…}`, and read as
`pp.props.onlineNow`; a hyphenated name is refused at the tag
(`RAHTI_COMPONENT_ATTRIBUTE`). A destructure names what it reads, `const {
open, current } = pp.props`. A comment or a string that says `pp.props.x`
reads nothing. A read the build cannot name, `const all = pp.props` or
`pp.props[key]`, is held by the script check instead: `pp.props` has the
parameters' type and no other key (see "Typed props").

#### Context

A context passes a value to every component below a provider without a prop
at each level. A route file or a client component creates it once, publishes
it on the window so every file that reads it names the same object, and
provides it with a `<Name.Provider>` tag; a component below reads it with
`pp.context`:

```rust
html! {
    <main>
        <ThemeContext.Provider value={theme}>
            <ThemeBadge />
        </ThemeContext.Provider>
        <button onclick={setTheme(theme === "light" ? "dark" : "light")}>"Toggle"</button>
        <script>r##"
            const ThemeContext = (globalThis.ThemeContext ??= pp.createContext("light"));
            const [theme, setTheme] = pp.state("light");
        "##</script>
    </main>
}
```

```rust
#[component]
pub fn ThemeBadge() -> Html {
    html! {
        <span class="badge">
            {theme}
            <script>r##"const theme = pp.context(globalThis.ThemeContext);"##</script>
        </span>
    }
}
```

The provider tag keeps its case, `<ThemeContext.Provider>`, and takes one
prop, `value`. It is the only tag with a `.` in its name
(`RAHTI_DOTTED_TAG`). A reader with no provider above it reads the default
`pp.createContext` was given, and re-renders when the provided value
changes. See "Context" in `pulsepoint-hooks.md`.

## Runtime Utilities

- `pp.mount()` mounts the document; `public/js/main.js` calls it.
- `pp.redirect(url)` performs PulsePoint-aware navigation;
  `pp.redirect(url, { replace: true })` puts the next page in the place of
  the history entry the reader is on. See `pulsepoint-navigation.md`.
- `pp.rpc(name, data?, options?)` calls Rahti. `name` is a string
  literal naming an `#[rpc]` in the same file, checked at compile time with
  the keys of an object-literal `data`; see "Compile-Time Call Checking" in
  `rpc-and-uploads.md`.
- `pp.socket(name, args?, options?)` opens a WebSocket to a `#[socket]`
  function and returns `{ send, close, readyState }`. It keeps quiet
  connections alive and reconnects after unexpected closes; see
  `websockets.md` for recovery and callback rules.
  The server half exists only when the app enables rahti's `ws` feature.
- `pp.enablePerf()` / `pp.disablePerf()` toggle runtime performance sampling.
  Mounting happens before a console call can run, so to sample the first
  render set `localStorage["pp-perf"] = "1"` and reload.
- `pp.getPerfStats()` returns per-component render-phase aggregates.
- `pp.resetPerfStats()` clears the aggregates.

## Typed Scripts

Every `<script>` in a template is type-checked by `cargo rahti restart` and
`cargo rahti status` (see `diagnostics.md`). The script is checked as the
function the runtime runs it as, with nothing added to it, and an error is
reported on the Rust file, line and column. Every error is listed in one
run. The check is strict: a value's type is inferred wherever it can be, and
a function's parameters, which nothing can infer, are declared. Write no
other annotation: everything else is inferred.

The Rust build generates the RPC contracts. If `cargo rahti status` checks
scripts before the first build, narrow an RPC result before passing it to
typed state.

```rust
html! {
    <section>
        <script>r##"
            /** @typedef {{ id: number, name: string }} Domain */
            const [domains, setDomains] = pp.state(/** @type {Domain[]} */ ([]));
            const [query, setQuery] = pp.state("");

            /** @param {Domain} domain */
            async function rename(domain) {
                const renamed = await pp.rpc("rename", { id: domain.id, name: query });
                setDomains(domains.map((row) => (row.id === renamed.id ? renamed : row)));
                return renamed.nmae;         // error: `Domain` has no `nmae`
            }
        "##</script>
    </section>
}
```

What is checked:

- **`pp.rpc`** against the `#[rpc]`s of the file the template is in: the
  name, each key and value of an object payload, and the result — which has
  the response's type wherever typed code takes it: through `map`, a spread,
  a helper whose JSDoc carries the type through (`@template T`,
  `@param {() => Promise<T>} request`), or a state that has a type. A state
  that starts empty has none, so a result stored in `pp.state([])` or
  `pp.state(null)` is open from there on; cast the start, as below. See
  "Typed Contracts" in `rpc-and-uploads.md`.
- **`pp.socket`** against the application's `#[socket]`s: the name and its
  arguments, and the frames: `send` takes what the Rust handler reads with
  `recv::<T>()`, and `receive` hands the callback what it writes with
  `send(&…)` or declares through `typed_sender::<T>()`. A handler that reads with `text()` or `recv()` without a
  type, hands its socket to an unresolved helper, or sends a value the build cannot type, leaves
  that direction open, and `cargo rahti check` names the line as
  `note[socket-frames-open]`. See "The Rust Signature" in `websockets.md`.
- **State.** `pp.state("")` is text and `pp.state(0)` a number, and neither
  is given the other. An empty start — `pp.state(null)`, `pp.state([])`,
  `pp.state({})`, `pp.ref(null)` — says nothing about what will be held, so
  it is open: its fields, and the rows of a `pp-for` over it, are not
  checked. `pp.ref({ timer: 0 })` is its value's type and is never null.
- **`pp`'s own members**: `pp.sate(0)` is an error.
- **The page's globals** and the DOM: `window.rahtiNative`, `twMerge` in a
  Tailwind project, and every name the project's own scripts publish. A
  template's script or a `public/js` module that writes
  `window.toast = …` or `globalThis.store ??= …` makes `toast` and `store`
  known in every block. Read a lower-case one as `window.toast`: `html!`
  refuses the bare name (`RAHTI_UNKNOWN_NAME`, see "Names a Block Can
  Read"), and only a capitalised name is read bare. A name nothing publishes
  is an error. A published name has no type — its members are open — until a
  `.d.ts` file under `public/js/` declares one:

  ```typescript
  // public/js/globals.d.ts
  declare var store: { get(): number; set(value: number): void };
  ```

  `window.store.get()` is then checked. A global the project does not
  publish itself — one a vendor script or a native shell sets — is declared
  the same way.
- **The block's markup**, in the script's scope: a `{binding}`, a handler
  and a `pp-for` collection, each inside the loops it is written in.

  ```rust
  <p hidden={domains.lenght > 0}>"No domains yet."</p>     // `lenght`
  <input oninput={setQuery(event.currentTarget.valeu)} />   // `valeu`
  <template pp-for="domain in domains">
      <li key={domain.id}>{domain.nmae}</li>                // `nmae`
  </template>
  ```

  A binding between tags is shown as text, so it is held to `Rahti.Text`: a
  string, a number, a boolean, `null`, `undefined`, or a list of them. An
  object, a function or a symbol there is an error, `{user}` where
  `{user.name}` is meant; see "Value Rendering".

  A handler's `event` is the event its attribute names, and
  `event.currentTarget` and `this` are the element it is written on:
  `oninput` on an `<input>` has a `value`, on a `<div>` it does not.
  `event.target` is that element too on an `<input>`, a `<select>` and a
  `<textarea>`; on any other element it is whichever descendant the event
  started on, so it is open. On a component tag the element is the
  component's to write, so it is open.

  An error in a binding is reported at the binding's opening brace, and one
  in a `pp-for` at its opening quote.

A JSDoc comment names a type where inference has nothing to go on. **A
parameter of a function the script declares takes a `@param`**, unless it is
the handler's event (below): one without is an error, because everything
passed through it would be unchecked. Close an empty start with a cast on
its initial value:

```javascript
/** @typedef {{ id: number, name: string }} Domain */
const [picked, setPicked] = pp.state(/** @type {Domain | null} */ (null));

/** @param {Domain} domain */
function label(domain) {
    return domain.name.toUpperCase();
}
```

An rpc's response and payload have names of their own,
`Rahti.Response<"name">` and `Rahti.Payload<"name">`, for any `#[rpc]` of
the application. Use them for a state or a parameter that holds a response:

```javascript
const [domains, setDomains] = pp.state(
    /** @type {Rahti.Response<"list_domains">} */ ([]),
);

/** @param {Rahti.Response<"list_domains">[number]} domain */
function label(domain) {
    return domain.name;
}
```

A socket's frame is `Rahti.Frame<"name">`, by the name of the `#[socket]`:

```javascript
/** @param {Rahti.Frame<"chat_room">} post */
function received(post) {
    setPosts((posts) => [...posts, post]);
}
```

Never write `any` for either: nothing the function does with it is checked.

**The handler's event needs no `@param`.** A function that a handler hands
its event to — `onsubmit={save(event)}`, `oninput={track(event)}` — has that
parameter typed by the element and attribute the handler is written on:
`onsubmit` on a `<form>` is a `SubmitEvent` whose `currentTarget` is the
`HTMLFormElement`, and `oninput` on an `<input>` has a `currentTarget` with
a `value`. Write the function with no annotation and no cast:

```rust
<form onsubmit={save(event)}>
    <input name="title" required />
</form>
<script>r##"
    async function save(event) {
        event.preventDefault();
        const form = event.currentTarget;            // HTMLFormElement
        await pp.rpc("save", Object.fromEntries(new FormData(form)));
        form.reset();
    }
"##</script>
```

The parameter is typed when the function is declared at the script's top
level (`function save(event)`, `const save = (event) => …`), the handler
passes the bare `event` in that position, and the
parameter has no type of its own. A function two handlers call takes either
event. A function's other parameters still take a `@param`:

```javascript
/** @param {number} id */
function move(event, id) {}        // `event` is typed by its handler
```

To type the event yourself — a function no handler calls directly — name
it: `Rahti.On<"form", "submit">` is the event that attribute names with
`currentTarget` the element, and `Rahti.ElementOf<"form">` is the element's
type on its own. A plain `SubmitEvent` does not work there: its
`currentTarget` is `EventTarget | null`, which `new FormData(…)` refuses.

**A type another file exports is imported in the comment**, by its path from
the Rust file the script is written in, or from the project's root as
`../../public/…` at any depth:

```javascript
// In src/app/board/page.rs, for public/js/board-engine.js:
/** @type {import("../../../public/js/board-engine.js").Board | null} */
```

**What `pp.rpc` throws needs no cast.** The value a `catch` names, when its
`try` block calls `pp.rpc`, is a `PulsePoint.RuntimeRpcError`: `message`,
`status`, `errors` (the field messages of a 422), `requestId` and `body` are
checked.

```javascript
try {
    await pp.rpc("save", { title });
} catch (failure) {
    setError(failure.message);
    setFieldErrors(failure.errors);         // checked: `failure.erors` is an error
}
```

A `catch` around a `try` that makes no `pp.rpc` call is open, and so is one
whose author typed it: `catch (/** @type {any} */ error)`.

`@typedef`, `@type`, `@param`, `@returns`, `@template`, `@callback`,
`@satisfies` and `@overload` are read. `@enum` is not: write a union,
`@typedef {"open" | "closed"} Status`.

Limits, so that a clean check is not read as more than it is:

- a server value, `@{…}`, is typed only when the function says plainly what
  it is (see "Typed server values" below); any other is `any`, and its
  fields are checked by `html!` alone (see "Server Value Reads" in
  `rpc-and-uploads.md`);
- markup is read only where its scope is certain: in a route file or a
  client component with its `<script>`, the children it writes between
  component tags included. A template with no script, written inside a
  server value of a file's markup, reads that file's scope, and `html!`
  alone checks it; a server component's markup reads whichever file places
  it, and is not read (see "Names a Block Can Read"). A binding that
  contains `//`, a URL written out, is not read either;
- only templates under `src/` are read, and not those in a directory named
  `tests`;
- a state that starts empty is open, and so is everything stored in it: the
  check passes `domain.nmae` in a `pp-for` over `pp.state([])`;
- a call made with `{ abortPrevious: true }` or `{ signal }` may resolve to
  `{ cancelled: true }` instead of the response, so the result is the response or `PulsePoint.RpcCancelled`; return on
  `result?.cancelled` before reading a field, which works for every response
  shape;
- a `{binding}`'s value is not checked against its attribute: `hidden={name}`
  is accepted whatever `name` is;
- a value caught by `catch (error)` is typed as what `pp.rpc` rejects with
  whenever its `try` block calls `pp.rpc`, whatever else in the block may
  throw; a `catch` around anything else is open, and its fields are not
  checked;
- a payload with no known keys, `Object.fromEntries(new FormData(form))`, is
  the server's to check.

### Typed props

A client component's `pp.props` is typed from its parameters, and from
nothing else. Each tag of the component, in any file, is checked against the
same type:

| Parameter | `pp.props` type |
| --- | --- |
| `label: &str`, `start: i32`, `tags: &[String]` | `string`, `number`, `string[]` |
| `note: Option<&str>` | `note?: string \| null` |
| a `Serialize` struct | its JSON shape |
| `value: Prop<String>` | `value: string` |
| `online_now: Option<Prop<bool>>` | `onlineNow?: boolean` |
| `on_update: Callback<String>` | `onUpdate: (value: string) => void` |
| `on_close: Option<Callback>` | `onClose?: () => void` |

```rust
use crate::rahti::client::{Callback, Prop};

#[component]
pub fn Picker(
    label: &str,
    value: Prop<String>,
    online_now: Option<Prop<bool>>,
    on_update: Callback<String>,
) -> Html {
    html! {
        <div class="picker">
            <button onclick={pp.props.onUpdate(pp.props.value)}>@{label}": "{pp.props.value}</button>
            <span hidden={!pp.props.onlineNow}>"online"</span>
            <script>r##"
                const all = pp.props;
                const shown = all.valeu;          // error: `Props` has no `valeu`
            "##</script>
        </div>
    }
}
```

```rust
<Picker label="Pick" value={chosen} on_update={setChosen} online_now={busy} />   // checked
<Picker label="Pick" value={count} on_update={setChosen} />   // error: a number is not `value`'s string
<Picker label="Pick" on_update={setChosen} />   // RAHTI_PROP_MISSING: `value` is not passed
```

- A prop is read under the name `pp.props` gives it: `online_now` is
  `onlineNow`.
- A `Prop<T>`'s `T` is what the writer's value is: `Prop<i64>` for
  `count={line.count}`, `Prop<bool>` for `active={line.active}` (`false` is
  falsy), `Prop<Option<String>>` for a `note={line.note}` that may be
  `null`, `Prop<Row>` for a `Serialize` struct `Row`, whose shape the script
  check is given.
- The type is closed: a name no parameter declares is an error wherever the
  script reads it, through `pp.props` whole too.
- A script declares no type named `Props` (`RAHTI_PROPS_TYPEDEF`): the
  signature is the one declaration. A type of the script's own goes under
  another name.
- A callback's `T` types the call inside the component, and the function a
  tag hands it: in `on_update={(value) => …}`, `value` is a `string`. A
  function a component is handed is a `Callback<T>`, never a `Prop`.
- A component with no `<script>` is typed and checked the same way.

`cargo rahti status --json` counts the typed components and the checked
props under `scripts.componentProps`: `declared` and `checked`.

### Typed server values

`@{name}` and `@{&name}` have a type when
the function the template is written in binds `name` exactly once, above the
template, in one of these ways:

```rust
pub async fn page(owner: String, Path(id): Path<i32>) -> rahti::Result<Html> {   // a parameter, an extractor
    let label: &str = "Projects";                                        // a declared type
    let rows = projects::list(&owner).await?;                            // a function of this crate
    let Some(first) = projects::find(id).await? else {                   // what its `Option` holds
        return Ok(Html::empty());
    };
    let filter = Filter { open: true, owner: None };                     // a struct written out
    let page_size = 20;                                                  // a literal
    let (cards, total): (Vec<Card>, u64) = tokio::try_join!(a(), b())?;  // a declared tuple
    let admin = rahti::authorization::allows("projects.manage");         // a function of Rahti
    Ok(html! {
        <section>
            <script>r##"
                const rows = @{rows};      // Project[]
                const filter = @{filter};  // Filter
                const first = rows[0]?.nmae;  // error: `Project` has no `nmae`
            "##</script>
        </section>
    })
}
```

A function's return type is read through the `.await` and the `?`s written
after the call: `Result<Vec<Project>>` awaited and tried is `Project[]`, and
an `Option<Project>` is `Project | null`, so reading a field off it without a
check is an error. The struct types a value names are declared in the checked
file under their own names, so a JSDoc comment in the script may use them:
`/** @param {Project} project */`.

Every other value is `any`: one from a method call (`session.projects()`), an
iterator chain, a generic function, a field (`@{account.email}`), an
expression (`@{rows.len()}`), a pattern that declares no type, or a name that
is also bound inside a block, a closure or a pattern — a closure parameter or
an `if let` of the same name makes it uncertain which one a template reads.
Nothing is guessed.

A script inside a closure the template calls, inside a `@{…}`, or in a
`macro_rules!` has no values typed, and no type on a `let` changes that. Move
the script into the `html!` of a function written outside it, such as a
component the page calls, and pass it what it reads.

An extractor parameter names its value's type: `Path(id): Path<i32>` is
`id: i32`, and `Path((team, id)): Path<(String, i32)>` types both names. Any
other parameter pattern, `Form { slug, .. }: Form`, types the pattern and not
the name, so `@{slug}` is open until a `let` names it:
`let slug: String = slug;`.

`let Some(name) = … else { … };` and `let Ok(name) = … else { … };` bind what
the `Option` or `Result` holds, over a plain call or a name typed above.

A name the function's own body binds again is read as Rust reads it: the
last `let` above the template. `Path(id): Path<String>` followed by
`let id: i64 = parse(&id)?;` is `number`, and so are
`let Some(row) = row else { … };` and `let slug: String = slug;`. The form of
that last `let` decides: `let id = id.parse::<i64>()?;` is a method call and
open until it declares its type.

The Rahti functions a page binds a value from are known by their signatures:
`rahti::authorization::allows` and `allows_resource`,
`rahti::auth::is_authenticated`, `rahti::asset`, `rahti::app_url`, and
`rahti::i18n::t`, `t_with`, `localized_path` and `scoped_path`, written in
full or brought in with `use crate::rahti::…`. A function of another crate is open;
give its `let` a type.

To have a value typed, give its `let` a type:
`let rows: Vec<Project> = session.projects().await?;`. `cargo rahti status`
says how many values were typed and how many were open, and lists each open
one at its `@{…}` as `file:line:column`, with the line its name is bound on
and which of the forms above that binding is not:

```text
Scripts: type-check clean
  31 template script(s); server values: 7 typed, 1 open (unchecked):
    src/app/news/page.rs:40:30 @{rows} is open: `rows` is bound on line 12 from a method call, which states no type: write `let rows: Type = …;`
```

Go to the line the reason names, give that `let` a type, and run
`cargo rahti restart`; the value leaves the list. `cargo rahti check` reports
each one as `note[server-value-open]`, which fails nothing. In `--json` they
are `scripts.serverValues`: the counts `typed` and `open`, and `openValues`,
one object per open value with `file`, `line`, `column`, `expression`,
`name` and `boundLine` (`null` when the value is not one name bound once),
and `reason`. An open value is never mistaken for a checked one.

A line that is wrong on purpose takes `// @ts-expect-error` and a reason on
the line above it; it becomes an error itself once the line is right. A
script whose first line is `// @ts-nocheck` is not checked at all, and
neither is its block's markup; never add it to get a clean report.

Strictness is set in the project's `jsconfig.json`:

- `"strict": true` — a parameter with no type is an error, and a value that
  may be `null` or `undefined` is checked before it is used;
- `"noUncheckedIndexedAccess": true` — `rows[0]` may be missing, so
  `rows[0].name` is an error and `rows[0]?.name` is not;
- `"useUnknownInCatchVariables": false` — a caught value is open, as above;
- `"lib": ["es2024", …]` — a script uses JavaScript up to ES2024, `findLast`,
  `toSorted` and `Object.groupBy` included. A newer name is `TS2550`.

A callback's parameter needs no `@param` when what it is called on has a
type: in `rows.map((row) => row.id)` `row` is a row. It is an error when
`rows` is open — a server value the function does not plainly type, a state
that starts `null` or `{}`. A state that starts `[]` is a list of open rows:
its callbacks are accepted and nothing read off a row is checked. Type the
value and its callbacks follow: one `let rows: Vec<Row> = …` in Rust, or one
cast on `pp.state(…)`.

## Typed Modules

`public/js/pp.d.ts` declares the runtime for the application's own modules,
and `jsconfig.json` at the project root makes `public/js/` a checkable
JavaScript project: `/js/…` imports resolve to the served files and
`pp.d.ts` is in scope. Nothing is compiled. A module opts in with
`// @ts-check` on its first line; editors check it as you type, and
`cargo rahti restart` and `cargo rahti status` check it with `tsc` and fail on
a type error (see `diagnostics.md`). `pp.d.ts` is generated
from the same build as the runtime bundle and is replaced with it by
`cargo rahti upgrade`; never hand-edit it.

```javascript
// @ts-check
/** @param {PulsePoint.RuntimeSocketHandle} socket */
export function hello(socket) {
    socket.send({ type: "hello" });
}
```

In a module the global `pp` is the page-level runtime — `pp.rpc`,
`pp.socket`, `pp.redirect` — and the `PulsePoint` namespace names its types
for JSDoc. Hooks (`pp.state`, `pp.effect`, …) belong to a component's own
`<script>`, so the declarations do not offer them to a module. A module that
imports a library without type information (a vendored three.js build) needs
that library's own declarations before it can be checked.

`jsconfig.json` also includes every `.d.ts` file under `public/js/`, where an
application declares the globals its own modules publish, and the generated
`.rahti/contracts.d.ts`, which declares each `#[rpc]` and `#[socket]` for
`PulsePoint.ComponentRuntime<Props, Rpcs, Sockets>` — the `pp` a component's
script receives, hooks included. See "Typed Contracts" in
`rpc-and-uploads.md`.

## Reading a Runtime Message

Start with `cargo rahti status` and the first reported source location.
`[PP-ERROR]` fails the browser check. `[PP-WARN]` is counted even when
the check passes. For a binding, open the writer's script and compare the
name with "Names a Block Can Read". For an effect or cleanup, see
"Diagnostics a Hook Logs" in `pulsepoint-hooks.md`. Reload the shown page,
repeat the triggering action and check the latest browser evidence.

A client component can forward its children through a second client
component, including inside a form. For example, a wrapper can write
`<Panel open={pp.props.open}><form>@{children}</form></Panel>`.
The caller still owns the bindings in the forwarded children. When the
runtime cannot render them, the component that places them may be the
one named first. Read `Parent` for its enclosing component, `Called from`
for the next component up and `Writer` for the owner of the rejected
content when known. Check `at` and `calledFrom` in the development log.

The runtime reports what it could not do as a console line that starts
`[PP-ERROR]` or `[PP-WARN]`, naming the component by its tag and its
definition key, `<x-card> (src/components/card.rs#Card)`, or a route file by
its file, and saying the fix. In development each one is also a line of
`.rahti/dev.log`, beside the file it names. A `[PP-ERROR]` means the page
shows something other than what was written, and fails `cargo rahti status`
and `check` for its route. A `[PP-WARN]` means the page is right and
something about it is worth changing, and fails nothing. `html!` refuses
most causes at compile time, so a message that does appear usually means one
of the causes below. Fix the cause in the template; never catch, silence or
work around the message.

| Message begins | Cause | Fix |
| --- | --- | --- |
| `[PP-ERROR] Template Expression Failed: "…"` | the binding threw while rendering, most often a field read off `null` or `undefined` before data arrived | start the state with the shape the markup reads, or write `{user?.name}`; a throw inside a `pp.errorBoundary` reaches that boundary instead |
| `[PP-ERROR] Handler failed: <the handler> in <x-…>` | the handler threw; the error follows. `TypeError: … is not a function` means the function is declared in another file's script | declare the function in the file that wrote the element; see "Events" |
| `[PP-ERROR] Unregistered client code`, `Unregistered client handler`, `The script of <x-…> (…) is not in the client registry` | the page carries client code that the registry it loaded does not hold: the server is older than the source, or markup was built outside `html!` | `cargo rahti restart`, then a full page load; write client code in `html!` only |
| `[PP-ERROR] Component <x-…> (…) has more than one <script> of its own` | two component scripts landed in one component | one `<script>` inside each root; see "One Script, Inside Its Block" in `rendering-and-components.md` |
| `[PP-ERROR] Component <x-…> (…) was not rendered: its markup holds …` | the template holds something the runtime refuses, which the message names; `html!` refuses the shapes it can see, see "Markup the Renderer Cannot Write" | write the form the message says |
| `[PP-ERROR] Component <x-…> (…) was not mounted: <select> takes no element but its own` | a client component inside a `<select>`, `<optgroup>` or `<colgroup>`, whose parser moves custom elements out | write the options or columns themselves; see "Lists" |
| `[PP-ERROR] Render of <x-…> failed`, `… failed for <x-…>: the error below was thrown by its callback` | the script, an effect or a cleanup threw | read the error that follows the message; see "Error Boundaries" in `pulsepoint-hooks.md` |
| `[PP-ERROR] Socket "…" failed and has no onError` | the server refused or ended the socket, or it never connected, and the script takes no failures; the error follows | pass `onError` and say it on the page; see "The Client" in `websockets.md` |
| `[PP-ERROR] The "pulsepoint" Trusted Types policy could not be created` | the Content-Security-Policy was replaced without `trusted-types pulsepoint` | restore the directive; see `security-middleware.md` |
| `[PP-WARN] Prop "…" on … is written {{…}}` | an object literal written straight inside a binding's braces | wrap it in parentheses, `options={({ dense: true })}`, or build the object in the script |
| `[PP-ERROR] Failed to evaluate prop expression "{…}"` | a `{…}` prop on a component tag threw in the writer's scope | fix the expression where the tag is written |
| `[PP-WARN] Duplicate key values detected: …` | two rows of one `pp-for` have the same `key` | key each row by an id that is unique in the list |
| `[PP-ERROR] pp-for collection is not an array or iterable:` | the collection is an object or a number | bind an array or another iterable; `null` and `undefined` render no rows |
| `[PP-ERROR] Invalid template child of type "…" was omitted` | a binding in text evaluated to an object, a function or a symbol | render a string or a number: `{user.name}`, not `{user}` |
| `[PP-ERROR] Could not resolve pp-ref="…"` | the name in `pp-ref={…}` is not a ref of the file that wrote it, so the ref stays `null` | declare `const name = pp.ref(null)` in that file's script |
| `[PP-ERROR] Failed attribute interpolation for {…}` | a `{…}` inside an attribute value threw | fix the expression where the attribute is written |
| `[PP-ERROR] Cannot set <el>.<property>: the element refused it` | a binding wrote a value the element's property does not take | bind a value of the property's type |
| `[PP-ERROR] Hook order changed` | a hook called conditionally: the component's state is mixed up from that render on | see "Diagnostics a Hook Logs" in `pulsepoint-hooks.md` |
| `[PP-WARN] … hook for … was called outside an active render`, `… returned a Promise` | a hook called late, or an `async` effect | see "Diagnostics a Hook Logs" in `pulsepoint-hooks.md` |
| `[PP-ERROR] Component <x-…> was not mounted in …: at most 200 components stand inside one another` | a component writes its own tag with no condition that ends it, or a tree is that deep | end the recursion, or draw the tree as one list of indented rows; see "Splitting a Large Page" in `pulsepoint-performance.md` |
| `[PP-ERROR] Maximum update depth exceeded`, `Synchronous rerender limit exceeded` | state set on every render, or an effect that sets state it depends on; the runtime dropped a render | see "Effects" in `pulsepoint-hooks.md` |
| `[PP-WARN] Runaway renders for <x-…>` | a component rendering more than 300 times in a second; nothing is dropped | see "Effects" in `pulsepoint-hooks.md` |
| `[PP-WARN] This browser has no CSS @scope` | the browser cannot scope a component's `<style>`, so it styles the whole page | prefix the style's selectors with the component's tag, or style components from the page's CSS; see `stability.md` |

A page that shows no message and still does nothing is usually not being
painted, or is served by a server older than the source: run
`cargo rahti status` and read "A Hidden Page Runs No Animation Frames" in
`diagnostics.md`.

## Development Diagnostics

In development mode Rahti injects its classic diagnostic script before
deferred module scripts execute. That ordering lets it wrap `console.warn` and
`console.error` and install global error listeners before PulsePoint mounts.

Captured events are mirrored to the server terminal and written as JSON Lines
to `.rahti/dev.log`. See `diagnostics.md` for the schema, limits, privacy
boundary, and AI debugging workflow.

A script runs as a function in `/_rahti/client.js`, so an error thrown inside
it has a stack frame at `/_rahti/client.js:<line>:<col>`. In development
Rahti maps that line back to the template it was compiled from, and
`.rahti/dev.log` records the `file.rs:line` of the script, or of the binding
or handler, beside the error. A runtime message that names a component names
its definition key, whose file is the one to open.

## The Whole API

"Complete Directive and API Surface" above is all of it: write those forms,
HTML, and the browser's own APIs.

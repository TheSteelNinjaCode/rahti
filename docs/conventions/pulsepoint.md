# PulsePoint v2 Browser Runtime

## Role in Rahti

PulsePoint is Rahti's browser-side reactive runtime. Rahti emits HTML containing
component boundaries, bindings, and component-local scripts. PulsePoint mounts
those boundaries, evaluates their scripts, tracks hook state, applies bindings,
and handles SPA navigation and RPC calls.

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
page. The runtime runs only what that registry holds. A `{…}` it finds in
markup no template compiled is not compiled either; it is looked up. A bare
name resolves against the block's scope, then the window, and renders that
value; the exact source of a binding some template compiled runs that
binding; and anything else stays text — a name neither the scope nor the
window has logs `[PP-ERROR] Template Expression Failed`. So a `{…}` that
reaches the page any other way cannot run new code, but it can read state and
window globals and trigger compiled bindings. A value written
with `@{…}` never arrives as one: its braces are escaped (see "Escaping and
Trusted Markup" in `rendering-and-components.md`), and only `Html::from_raw`
markup keeps them live.
Handlers authored as `onclick={save()}` are emitted in inert compiler-owned
`pp-on*` attributes. PulsePoint reads their registered code, installs event
listeners, and removes the metadata. Native inline handler attributes never
reach the browser parser, including on re-renders and loop rows. Write the
native authoring form; never write `pp-on*` yourself or supply it through data
attribute spreads.

That is why the page's Content-Security-Policy needs no `'unsafe-eval'` (see
`security-middleware.md`), and why client code belongs in `html!` and
nowhere else.

Companion guides:

- `pulsepoint-hooks.md` — every `pp.*` hook with an example, context, refs,
  portals, error boundaries, stable callbacks (`pp.event`).
- `pulsepoint-performance.md` — render ownership, slow inputs and lists, keyed
  rows, identity, splitting a large page, diagnosing re-renders.
- `pulsepoint-web-apis.md` — WebGPU, workers, WebAssembly, media and device
  APIs, third-party libraries, DOM ownership for games and widgets.
- `pulsepoint-navigation.md` — SPA navigation, scroll, loading regions,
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
2. **An expression belongs to the block that wrote it.** A `{…}` reads the
   names its own block's `<script>` declares and that block's `pp.props`. It
   never reads the names of a component it is passed to or rendered inside.
   This holds for a binding, a handler, a prop on a component tag, and
   children between a component's tags.
3. **A component tag carries props and nothing else.** A `{…}` on a tag is
   evaluated in the writer's scope and handed to the component. Nothing
   written on a tag becomes an attribute of an element by itself: it reaches
   the DOM where the component puts it, by spreading its `bindings` on an
   element or by reading `pp.props.name` in its own markup. A prop no element
   and no script of the component reads is refused (`RAHTI_PROP_NOT_READ`).
   A handler is a prop like any other: `onclick={save()}` on a tag is the
   function `pp.props.onclick`, which the element the component spreads its
   `bindings` on calls, and which the component's own handler may call. A
   native handler belongs to the element it is written on; a handler on a
   tag belongs to the component.
   A literal or `@{…}` on a tag is different in kind: it is an argument of
   the Rust function, used while the server renders, and a client prop only
   where the component writes it on its root.
4. **A component's root is where it meets its caller.** The attributes of a
   root are evaluated in the caller's scope, which is how a caller's
   `bindings` spread there stay the caller's. A value the component computes
   itself is bound on an element inside the root; a handler and a `pp-ref`
   written on the root are the component's own.
5. **Children belong to their writer.** Markup between a component's tags
   reads the scope of the block that wrote it, wherever the component places
   it and however many components hand it on.
6. **State is the only thing that changes the page.** A value the markup
   shows is `pp.state`, or derived from state during the render. The runtime
   owns every element it rendered; code never edits them. An element a
   library fills is an empty `pp-ref` host. A component is the same instance
   while it keeps its place and its `key`; a new `key` is a new component
   with fresh state.
7. **One block, one scope, one script.** A block is one authored root, its
   `<script>` inside that root. Several instances of one component are
   separate scopes.

Where each is taught: 1 in "Role in Rahti" above; 2 and 4 in "Which Scope
Evaluates an Expression" in `rendering-and-components.md`; 3 in "Client
Props: `bindings: Bindings`" there and "`pp.props`" below; 5 in "Reactive
Boundary Rule" there; 6 in "Bindings" below and `pulsepoint-web-apis.md`; 7
in "Component Boundaries" below. A message the runtime logs is looked up in
"Reading a Runtime Message" near the end of this document.

## Hard Invariants

`cargo rahti fmt` formats markup around bindings without rewriting client
expressions or script bodies. Keep short bindings in markup and write longer
logic as named functions in the script. Formatting does not rewrite directives,
introduce JSX, or change the ownership of a binding.

Apply these before writing any block, even without reading further:

1. One authored root per block, with its `<script>` inside that root (see
   `rendering-and-components.md` for roots and fragments).
2. Bind first-party events with native `on*` attributes in the markup. Never
   wire your own UI with ids, `querySelector`, `addEventListener` or
   `innerHTML`.
3. A form submit reads its fields with
   `Object.fromEntries(new FormData(event.currentTarget))` and sends them with
   `pp.rpc`; refs are for imperative access only.
4. Values the markup shows live in `pp.state`; template-facing bindings are
   declared at the top level of the script.
5. Talk to the server through `pp.rpc` (`#[rpc]`), `pp.socket` (`#[socket]`)
   and rpc streaming — never a hand-written `fetch`, `EventSource` or
   `WebSocket` to your own application.
6. `pp-for` goes only on a `<template>`, with a plain `key` on the repeated
   element. Context is `pp.createContext`, a lowercase `<token.provider>` tag
   and `pp.context(token)`.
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
not extend to markup. PulsePoint markup is HTML that the browser parses
first; a `{…}` binding is evaluated to a value and written as text.

| JSX habit | What happens | Write instead |
| --- | --- | --- |
| `{open && <div>…</div>}` | the element is always in the page, beside stray text | `<div hidden={!open}>…</div>` |
| `{cond ? <A /> : <B />}` | both branches render | two elements with opposite `hidden={…}` |
| `{items.map(i => <li>{i.name}</li>)}` | one `<li>`, plus stray text | `<template pp-for="item in items"><li key={item.id}>{item.name}</li></template>` |
| `className=`, `htmlFor=` | attributes nothing reads | `class=`, `for=` |
| `onClick={…}` | not a DOM event attribute | `onclick={…}` |
| `defaultValue=`, `defaultChecked=` | ignored | `defaultvalue=`, `defaultchecked=` |
| `style={{color: 'red'}}` | an object is not CSS text | `style={"color: " + color}` — a string |
| `<Card {...rest} />` | a component has no element of its own to spread onto | one named prop, `<Card rest={rest} />`; `Card` writes `<div {...pp.props.rest}>` |
| `dangerouslySetInnerHTML` | does not exist | `@{Html::from_raw(…)}` on the server, for trusted markup only |

On an HTML element `html!` refuses every row of this table at compile time,
with the form to write instead, and so does every directive that does not
exist (`pp-if`,
`pp-show`, `pp-else`, `pp-model`, `pp-bind`, `pp-class`, `pp-style`,
`pp-spread`, `pp-text`, `pp-html`, `pp-on`, `pp-key`, `pp-context`) and
`pp-for` on anything but a `<template>`. An attribute binding is a braced expression, `class={expr}`,
and so is a handler, `onclick={save()}`; a quoted handler is refused with the
braced form to write.

A component tag is checked the same way: `<Card className="x">`,
`<Label htmlFor="email">` and `<Card onClick={save()}>` are refused with the
name to write, and so are markup in a binding, a style object, a quoted
handler, and a directive that does not exist. A camelCase callback such as
`onRowPick={…}` is refused with its kebab-case form, `on-row-pick={…}`.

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
Use one of the rows above. Inside a binding a string is double-quoted.

## Server Values and Client Code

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
            const id = @{Json(&user.id)};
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
| `"Hi {name}"`, `class="row {state}"` | a `{…}` inside quotes is text, not a binding: write `"Hi "{name}` and `class={"row " + state}` |
| `onclick="save()"` | a handler is client code, written as a binding: `onclick={save()}` |
| `{greet(@{name})}`, `title={label + @{suffix}}` | a `{…}` binding is browser source, copied through as written |

A spread that writes a native handler (`onclick`) from a string value is
refused at render (a debug assertion; dropped in release); a caller's handler
travels as `bindings: Bindings`. A value's braces are escaped wherever it
lands, so `title=@{comment}` and `<p>@{comment}</p>` are always text.

## Complete Directive and API Surface

**These lists are closed.** If something is not listed, it does not exist —
do not infer it from React, Vue, Alpine or another runtime.

### Template syntax

| Syntax | Where | Purpose |
| --- | --- | --- |
| `{expression}` | text, and attribute values | reactive text or attribute value |
| `on…={…}` (any native event: `onclick`, `oninput`, `onsubmit`, …) | any element | event handler |
| `pp-for="item in items"` / `"(item, index) in items"` | **`<template>` only** | keyed list |
| `key={expression}` | the repeated element inside `pp-for`; a component tag | row identity; a new key mounts a fresh component |
| `pp-ref={ref}` | elements | element handle (`pp.ref`) or callback ref |
| `defaultvalue={expression}` | `<input>`, `<textarea>`, `<select>` | seed an **uncontrolled** field once |
| `defaultchecked={expression}` | checkbox, radio | seed an **uncontrolled** control once |
| `style={cssText}` | any element | dynamic inline style, as a CSS **string** |
| `{...object}` | any element, where an attribute name goes; once per element | spread a JavaScript object into attributes |
| `<token.provider value={…}>` (lowercase) | markup | context provider |
| `pp-spa="false"` | `<a>` | a normal browser navigation for that link |
| `pp-reset-scroll="true"` | a scroll container or `<body>` | reset its scroll on navigation |
| `pp-scroll-key="name"` | a scroll container | stable scroll-restoration identity |
| `pp-loading-content="true"` | a layout's content pane | the region a loading region replaces |
| `pp-loading-transition` | inside a `loading.rs` | fade timing, as JSON |

A dynamic style is the `style` attribute itself, bound to CSS text. One
attribute has one value, so declarations that never change are part of the
string: `style={"font-weight: 700; width: " + width + "px"}`. There is no
`pp-style`.

A spread is written as JavaScript writes it, where an attribute name goes:

```rust
<span class="chip" {...extra}>"Rust"</span>
// in the script: const extra = { title: label, "aria-pressed": on, inert: locked };
```

The object after the dots is any expression of the block's scope —
`{...extra}`, `{...pp.props.rest}`, `{...chipAttributes(item)}`. A key whose
value is `null` or `undefined` writes no attribute; an HTML boolean
(`disabled`, `inert`, `hidden`, …) is written bare when `true` and dropped
when `false`; an `aria-*` or `data-*` boolean is written as `"true"` or
`"false"`. A spread writes attributes only: a key that starts with `on` is
dropped, so a handler is always written as `on…={…}` on the element. An
element takes one spread — merge two objects in the script — and a component
tag takes none: pass the object as one named prop. `html!` serves the spread
as an attribute of the runtime's, which is never written by hand. This is
the client spread; a set of attributes computed in Rust is `@{..attrs}` (see
"Spreading Attributes" in `rendering-and-components.md`).

### Hooks

`pp.state`, `pp.effect`, `pp.layoutEffect`, `pp.ref`, `pp.memo`,
`pp.callback`, `pp.event`, `pp.reducer`, `pp.context`, `pp.portal`, `pp.id`,
`pp.errorBoundary`, `pp.syncExternalStore`, `pp.imperativeHandle`,
`pp.transition`, `pp.deferredValue`, `pp.optimistic`, and the `pp.props`
bag. Each one, with an example, is in `pulsepoint-hooks.md`.

### Utilities

`pp.createContext`, `pp.mount`, `pp.redirect`, `pp.rpc`, `pp.socket`,
`pp.enablePerf`, `pp.disablePerf`, `pp.getPerfStats`, `pp.resetPerfStats`.
`pp.registerClient` is called by the generated `/_rahti/client.js`; an
application never calls it.

Tailwind projects also expose the scaffold's browser helper `twMerge(classes)`.
It is a global function, not a `pp.*` API. Call it explicitly in a compiled
class binding or component script when utilities conflict; static class
attributes are not automatically merged. The plain CSS scaffold does not
supply it: when `css.engine` is `plain` or `none`, `html!` refuses a bare
`twMerge` as a name nothing gives (`RAHTI_UNKNOWN_NAME`), and a merge helper
the application publishes itself is read as `window.twMerge`. Read "Tailwind class merging: agent contract" in
`configuration-and-tooling.md` before adding class composition helpers or
changing CSS engines. This frontend behavior needs no Rust merger dependency.

### Runtime-managed — never author

`pp-owner`, `pp-event-owner`, `pp-props-owner`, `pp-ref-owner`,
`pp-ref-forward`, `pp-script`, `pp-data`, `pp-loop-scope`, `pp-on*`,
`pp-inert-*`, `pp-literal-*`, `pp-prop-*`, `pp-spread`, `pp-let`, `pp-lazy`,
`pp-app`, `pp-portal`, `pp-loading-url`, `pp-static`, `<pp-context-provider>`,
`<pp-fragment>`, every `data-pp-*` attribute, `pp-keep*`, and every name
that starts `__pp_`. A `pp-*` name that is not in the template syntax table above is
the runtime's. `html!` and the runtime write them — including the
boundary around a root layout's `@{children}` and the
`<!--pp:…-->`/`<!--/pp-->` pair around a `<>…</>` fragment, and the
`<!--pp-loop:N-->`/`<!--/pp-loop-->` pair around the rows of a loop that
shares its parent with other children. A `pp-on*`
attribute (`pp-onclick`) is a compile error, and a spread that writes one is
refused at render (a debug assertion; dropped in release).

`pp-component` is stamped by `html!` as well. The one authored case is a
deliberate boundary: a literal `pp-component="name"` on a tag places the
block's boundary on that element and turns the stamp off for the block. See
"Layouts" in `routing.md` and "Components" in `rendering-and-components.md`;
write it nowhere else.

### React APIs with no equivalent

`forwardRef`, component-wrapper `memo`, `lazy`, `Suspense`,
`useInsertionEffect`, `useDebugValue`, `useActionState`, `useFormStatus`, and
a free-standing `startTransition`. Nor does PulsePoint wrap browser APIs:
there is no `pp.gpu`, `pp.worker`, `pp.audio` or `pp.storage` — call the
browser directly (`pulsepoint-web-apis.md`).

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
component is disposed.

## Component Boundaries

PulsePoint reads the served document back and mounts one scope per boundary.
A boundary arrives in one of three serialized shapes, all written by `html!`
and never by hand:

- **An element** carrying `pp-component="…"` — the ordinary case: a page's
  root, a `#[component]`'s root, a single-rooted child fragment. The
  element anchors the scope: its script, its bindings, its re-renders. A
  `#[component]` with no client code and no markup handed to it has no
  scope to anchor and is plain markup inside its parent's boundary; see
  "Components" in `rendering-and-components.md`. A
  root layout's boundary around a page with no client code is one too, a
  layout-invisible `<pp-fragment>`.
- **A template** — `<template pp-component="…">` around a root layout's
  `@{children}` when the page carries client code, and around
  server-deferred content generally. The runtime materializes it into live
  DOM before mounting.
- **A comment pair** — `<!--pp:…-->` … `<!--/pp-->` around a run of
  siblings: a `<>…</>` fragment. At mount the runtime raises the pair into
  a live wrapper element that carries the name: a layout-invisible
  `<pp-fragment>`, whose siblings sit in the parent's flex, grid, or flow as
  direct items, and inside `<svg>` a `<g>`, which SVG draws through. The
  wrapper stays in place in a `<table>`, `<tbody>`, `<thead>`, `<tfoot>` or
  `<tr>` through every re-render, so a fragment of cells or rows is a
  component with its own state like any other. A close marker pairs with
  the nearest unclosed open among its siblings, so fragments nest. A
  fragment with no client code ships unnamed, `<!--pp:-->`, and is grouping
  only: the runtime drops its markers and adds no wrapper, so its siblings
  render as written, in the enclosing scope — static rows are their
  `<tbody>`'s own.
  - Under `<select>`, `<optgroup>` or `<colgroup>` no wrapper can live: the
    control would lose the options or columns it holds. A *named* fragment
    there is not mounted; the runtime logs `[PP-ERROR] Fragment component
    "…" was not mounted`, drops its `<script>`, and the enclosing component
    keeps running. Options from a component are a static fragment, which
    ships unnamed; state that drives them belongs to the component that
    renders the `<select>`.
  - The browser's parser puts rows written straight into a `<table>` under
    a `<tbody>` it adds, which splits the markers of a fragment of rows; the
    runtime refuses that named fragment the same way. Write the `<tbody>`.

The runtime renders a boundary that has no `<script>` in its parent's
scope. That is what lets a script-less component take expressions from the
page that renders it. A `#[component]` whose own
markup below the root writes a client `{…}` binding and has no script is
rendered in its own scope instead: `html!` adds an empty `<script></script>`
before the root closes, so `<p>{pp.props.label}</p>` reads that component's
props. A script-less block with a spread below its root keeps the parent's
scope, because the spread may carry the caller's `bindings`. In a block that
has a script, an element below the root reads the block's own scope, so a
caller's binding spread there with `@{..bindings}` is not written as its
source. It is a prop: the root carries the caller's expression as
`pp-prop-*`, the caller's scope evaluates it, and the element is given
`pp.props.name`; see "Which Scope Evaluates an Expression" and "Passing
everything to the input" in `rendering-and-components.md`. `html!` writes
the `pp-prop-*` attributes, never the author, and the runtime takes them off
the root when the page mounts. On a component in a `pp-for` row a prop whose
value is a string, a number or a boolean may stay on the row under its
`pp-prop-*` name; that name is inert, and the prop is never the attribute it
is named after.

A boundary re-renders when its own state changes, and when a render above it
gives it something new: a prop whose value changed by identity, or — for a
component that holds children written between its tags — a change in the
scope of the block that wrote them. A child whose props are the same values
is skipped. A function or object the parent builds during its render is a new
value every time, so a child given one re-renders with every parent render;
see `pulsepoint-performance.md`. When a boundary does re-render, its scope
runs again and every `pp.effect` written without a dependency list runs again
with it. An effect that drives the boundary imperatively — listeners, observers, an opening
scroll or focus position — therefore takes `[]`; see "Controller Effects" in
`pulsepoint-hooks.md`.

Two things are deliberately *not* boundaries. A block whose root is a
component tag (composition) contributes no markup of its own, so it adds no
scope — the inner component's boundary is what mounts. And several instances
of one component on a page are separate scopes even though they share a
name: the runtime derives a unique identity per instance, which is why two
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

What each kind of code can read:

| Code | Names it can read |
| --- | --- |
| A `<script>` | what it declares, `pp`, and the window |
| A `{…}` binding, a `pp-for` collection | what the block's script declares at its top level, the rows and indexes of the `pp-for`s it is written in, `pp`, and the window |
| A handler | the same, and its event: `event`, `e`, `$event`, `target`, `currentTarget`, `el` |

The window is the language's and the browser's own names — `document`,
`fetch`, `setTimeout`, `localStorage` — and any name that starts with a
capital letter: `Math`, `JSON`, `IntersectionObserver`, and a class a vendored
library publishes, such as `Chart`. A lower-case name another script put on
the window is read through it, `window.gtag(…)`, and `typeof name` asks
whether a name exists without reading it.

Some of the window's members are named like an application's own state:
`open`, `close`, `closed`, `stop`, `focus`, `blur`, `print`, `scroll`, `top`,
`parent`, `self`, `origin`, `frames` and `opener`. These are not read bare.
`hidden={!open}` means the block's `open`, and with no `open` declared it is
`RAHTI_UNKNOWN_NAME` rather than a silent read of `window.open`. Write the
window's own as `window.open(url)`, `window.print()`, `window.close()`.

A value from the block around this one is not a name here. Pass it as a prop
and read `pp.props.name` (see "`pp.props`").

Bindings and handlers are checked against the scope of the block they are
written in:

- a block with a `<script>` reads what that script declares;
- a template written inside a server value of a block's own markup,
  `@{if admin { html! { … } } else { Html::empty() }}`, is part of that
  block: its bindings and handlers are checked against that block's script,
  with the rows of the `pp-for`s the value is written in. A template there
  that carries a `<script>` is a block of its own;
- children written between component tags that carry a `<script>` of their
  own are a block of their own, checked against that script, while the block
  around them is checked against its own;
- a script-less `#[component]` that binds below its root has a scope that
  declares nothing, and so does a block whose `<script></script>` is empty:
  only `pp.props.…`, loop rows and window names can be read there, and any
  other name is refused.

A template with no `<script>` renders in the scope of whichever block places
it, and `html!` reads one template at a time. A template built on its own —
bound to a `let`, returned by a function, or the markup of a page or layout
that has no script — compiles, because the block that renders it is known
only when the page is rendered. Placed by the block that wrote it, or handed
to a component with no scope of its own, it reads the writer's state. Handed
to a component that has a scope, between its tags or as a prop, it reads
that component's scope, where the writer's name does not exist:

```rust
let shaped = html! { <p>"tick "{tick}</p> };
html! {
    <main>
        @{shaped}                              // the page's `tick`
        <Frame>@{shaped}</Frame>               // `Frame`'s: a ReferenceError
        <script>r##"const [tick, setTick] = pp.state(0);"##</script>
    </main>
}
```

In development Rahti follows such a template to the block that renders it.
While a page is rendered, a name that a template built on its own reads,
rendered in a block whose `<script>` does not declare it, is reported as
`RAHTI_UNSCOPED_BINDING`: an error of that route in `.rahti/dev.log`, with
the `file.rs:line` of the binding, the block that rendered it, and the forms
to write. No browser has to load the page. `cargo rahti status` and
`cargo rahti check` fail on it, MCP `recent_diagnostics` and
`browser_status` list it, and a test reads it with
`rahti::testing::render_errors()`. Each place is reported once per route.
The page is still served; the binding throws in the browser. A release
build, and a server with development mode off, look for nothing.

Children rooted in `<>…</>` are reported the same way. They read the scope
of the component that places them, so a name of the writer's in them,
`<Frame><><i>{tick}</i></></Frame>`, is a `ReferenceError` in a `Frame` that
has a `<script>`; root the children in an element and they read the writer:

```rust
<Frame><><i>{tick}</i></></Frame>        // `Frame`'s scope: reported
<Frame><i>{tick}</i></Frame>             // the writer's `tick`
```

A template built in a `let` or a helper inside a `#[component]` belongs to
that component: element-rooted children it writes between another
component's tags read the component's own state, as they would written in
its returned markup.

```rust
#[component]
fn Holder() -> Html {
    let nested = html! { <Plain><i>{held}</i></Plain> };   // `Holder`'s `held`
    html! {
        <div>
            @{nested}
            <script>r##"const [held] = pp.state("held");"##</script>
        </div>
    }
}
```

What is reported, for a template built on its own:

- handed to a component with a `<script>`: between its tags, as a prop, by
  calling the component as a function, or as one item of an `Html::concat`;
- handed to a script-less component that is itself written between the tags
  of a component with a `<script>`, `<Frame><Card>@{shaped}</Card></Frame>`:
  the children of `Frame` hold no binding of their own, so they are `Frame`'s
  to render;
- handed to a script-less component that binds below its root, whose scope
  declares nothing;
- placed by any block whose `<script>` does not declare the name, the block
  that wrote it included.

What is not:

- placed by a block that declares the name, directly or through script-less
  components, `<Card>@{shaped}</Card>`;
- placed beside children that hold a binding, in a page or a `#[component]`:
  `<Frame><em>{tick}</em>@{shaped}</Frame>` ships to the block that wrote it;
- a name the rendering block does declare, or a row of its `pp-for`s: markup
  built for a component reads that component;
- a template that is never placed;
- `pp.props.…`, a handler's event, and window names, which every scope has.

A value is followed while it is an `Html`. It is not followed through a
string (`Html::from_raw(piece.into_string())`), from a page into its layout,
into children that carry a `<script>` of their own, or into a block whose
`pp-for` is written another way than the two forms whose rows are known.

Write client code where its scope is written:

- markup that is part of a block goes in that block's template;
- markup Rust decides about — rendered or not, or once per item of a Rust
  list — goes inside a server value in that block's template, where it is
  still part of the block:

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
  a `#[component]` given the value as a prop, `<Shape tick={tick} />`, which
  reads `pp.props.tick`.

A server value written between a component's tags, or as a prop, is handed
to that component, so a template inside it is not part of the writing block:
it is a template built on its own. What does not name a block's state is
written anywhere: `pp.props.…`, the rows of a `pp-for` in the same template,
a handler's event, and window names.

These are not checked when the template is compiled, because their names
belong to a block that is not written in the template:

- a template with no `<script>` built on its own, which is followed to the
  block that renders it when the page is rendered, as above;
- a script-less component with a spread below its root, which keeps the
  caller's scope because the spread may carry the caller's `bindings`;
- fragment-rooted (`<>…</>`) children written between component tags, which
  read the component that finally places them with `@{children}`;
- code inside a `pp-for` whose directive is not `item in items` or
  `(item, index) in items` with plain identifiers. Keep those two loop forms.

A second `<script>` in the same block is a compile error,
`RAHTI_SECOND_SCRIPT`, and a `<script>` beside the element it belongs to
between component tags is `RAHTI_LOOSE_CHILD_SCRIPT`.

A script is always checked. What is read *off* a name — `pp.sate(…)`,
`domain.nmae` — is not a name; see "State Reads" in `rpc-and-uploads.md` for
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
            const rows = @{Json(&rows)};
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
        <input value={query} oninput={setQuery(target.value)} />
        <button onclick={setQuery("")} disabled={query.length === 0}>"Clear"</button>
        <ul>
            <template pp-for="item in shown">
                <li key={item.id}>{item.label}</li>
            </template>
        </ul>
        <script>r##"
            const [query, setQuery] = pp.state('');
            const items = @{Json(&items)};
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
| an object, function, or symbol | nothing, plus a `[PP-ERROR]` console line that fails `cargo rahti status` | React throws here; PulsePoint omits the value and reports it |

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
| | `null` / `undefined` | attribute present with an empty value |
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

Two of those rows differ from React and are worth reading twice.

A boolean on a non-boolean attribute is serialized rather than dropped, because
`aria-pressed` and `data-` flags are string-valued in the DOM and an author
writing `aria-expanded={open}` means `"true"`/`"false"`, not presence.

A nullish value on a non-boolean attribute leaves the attribute present and
empty — `title={null}` emits `title=""`, where React would omit the attribute.
It is harmless on `class` or `title` and is not harmless on a URL attribute:
`src=""` re-requests the current document and `href=""` links to it. Guard the
expression when the attribute is a URL:

```rust
<img src={avatar ? avatar : placeholder} />
```

The same binding on a component boundary *does* remove the attribute when the
value is nullish, so a nullish `src` behaves differently on a plain `<img>`
than on a component that forwards it. Do not rely on either; write the guard.

The placeholder has to be an image the browser can load. An `<img>` whose
`src` is not one reports a load error, `hidden` or not; the development client
records it as `Failed to load img`, and `cargo rahti status` and `check` count
it as an error and fail. None of these is a placeholder:

```rust
<img src={avatar || null} />               // src="": a load error
<img src={avatar ? avatar : ""} />         // the same
<img src={avatar ? avatar : "data:,"} />   // an empty file is not an image
<img hidden={!avatar} src={avatar} />      // hidden, and still loaded
```

Write one of two forms. Until there is a URL, either show an image the
application ships in `public/`, or render no `<img>` at all:

```rust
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
in the rows a `pp-for` inserts, including rows that are scripted components.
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
oninput={setName(target.value)}
```

Within an event expression PulsePoint exposes:

- `event`, `e`, and `$event`;
- `target`;
- `currentTarget`;
- `el`, the same element as `currentTarget`.

A name the block's scope defines wins over these: a script binding or a
`pp-for` row called `e`, `target` or `el` is what the handler reads. `event`
is always the event.

A handler is an expression or a statement body, `onclick={if (open) {
close(); }}`. An expression that evaluates to a function is called with the
event, so `onclick={save}` runs `save(event)`.

Use native lowercase HTML event names, not JSX names such as `onClick`.
Long native names such as `onlostpointercapture` work the same way: their
binding runs when the event fires, never while rendering the element.

A handler runs only while its element is in the document. An event that
reaches an element after its component unmounted — the `close` a `<dialog>`
fires when a navigation tears it down, say — runs nothing, because the scope
it would read is gone.

A handler on a block's root element runs in that block's scope, as in React:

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

The runtime evaluates a root's attributes in the caller's scope, because that
is where forwarded values come from, so `html!` names the block as the owner
of the handlers written literally on its root: the tag ships with
`pp-event-owner` beside `pp-component`. Each instance resolves to itself, even
when several instances of one component share a `pp-component` name.

A handler a caller writes on the component's tag is a prop of the component,
as in React: `<SubmitForm onsubmit={track()} />` hands the component the
function `pp.props.onsubmit`, closed over the caller's names. Where the
component spreads `bindings`, that element is given a call of it,
`pp.props.onsubmit?.(event)`, and on a root that call is the component's own
handler like the ones written beside it. A handler the component writes on
the same element is last-wins with the caller's, as every spread is, and
calls the caller's when both should run:

```rust
<form @{..bindings} onsubmit={handleSubmit(event)}>
// in the script:
// function handleSubmit(event) {
//     event.preventDefault();
//     pp.props.onsubmit?.(event);
// }
```

A handler written as a function, `onclick={save}`, is called with the event
whichever way it travels. An `on…=@{…}` is a compile error on every element.
Two blocks keep a narrower rule. A component with no script and no binding
of its own has no scope: it renders in its caller's, so the handler it
spreads is the caller's own, written on that element. Children that carry
their own `<script>` have no props, so a root of theirs that writes a
handler refuses one a spread brings (a debug assertion; dropped in release).

Handlers and `pp-ref` are the only client expressions a component writes on
its own root: `<div pp-ref={view}>` binds the component's own `view` to its
root element, and a `pp-ref` the caller forwards through `bindings` binds the
caller's. Every other root attribute is evaluated in the caller's scope, so a
`{…}` the component writes there can never read the component's own state or
`pp.props`. `html!` refuses it at compile time in a `#[component]`, whatever
the binding starts with (`class={"badge " + kind}` included):

```rust
<section hidden={!open}>              // compile error in a component
<section><div hidden={!open}>"…"</div>  // bind an element inside the root
```

A value the caller passes as a `{…}` prop and the component writes on its
root through `bindings` is the caller's expression, evaluated where it was
written. Server `@{…}` values, `pp-*` attributes, and JSON data on the root
compile as usual. Page and layout roots are not checked.

A handler in children written between component tags runs in the scope of
the block that **wrote** it, not the component it renders inside, so the
function it calls must be declared in that block's script.
`[PP-ERROR] Handler failed: fn() TypeError: fn is not a function` from a handler
that clearly fired means the function lives in the wrong script — moving the element into a wrapper component does not
change its owner, and neither does `pp.portal`.

### Forms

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
- A rejected `pp.rpc` is an `RpcError`; `failure.errors` is the field map a
  `Validator` produced (HTTP 422). Expected 4xx refusals are not logged as
  console errors — handle them and show them.
- Do not read a form through a ref per input, or attach a submit listener in
  an effect.

**A control is controlled or uncontrolled for its whole life.**
`value={state}` / `checked={state}` with an `oninput` handler is controlled;
`defaultvalue={…}` / `defaultchecked={…}` is uncontrolled, applied once and
then left to the user. A `value` bound to `undefined` or `null` is a
controlled empty field. Giving one element both during its life — a `value`
or `checked` binding and a `defaultvalue` or `defaultchecked` — logs
`[PP-WARN] input#email changed from uncontrolled to controlled. Choose either
a controlled value binding or an uncontrolled defaultValue for the lifetime
of the element.` The element is named by its tag and id, or by its tag and
name (`input[name="email"]`) when it has no id. Give the
state a defined initial value; never write both forms.

A controlled `type="number"` input compares its text with the bound value by
number, as React does: while the state is `1`, the user's own `1.0` or `01`
stays as typed instead of being rewritten mid-keystroke. Parse the text
in the handler (`setAmount(target.valueAsNumber)` or `Number(target.value)`)
and keep the state numeric.

On a large block PulsePoint may defer the render an `input` event causes to
the next frame. A discrete event — `submit`, `click`, `keydown` — commits any
pending render before its handler runs, so a handler always reads the state
every earlier edit produced: typing then pressing Enter, or an autofill
followed by a submit in the same frame, never submits stale state. Events that
carry their control's own new value (`input`, `change`, `blur`, `focusout`,
and a checkbox or radio `click`) are not preceded by that commit.

### Conditional Rendering

There is no conditional directive. In order of preference:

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
  arrays, strings, generators. A non-iterable value warns and renders no rows.
- Handlers inside a loop capture their own row, so later collection changes
  do not retarget an existing row's handler.
- Keys must be unique among siblings; duplicates warn and weaken diffing.
  Keyed rows that render identically are reused without being re-parsed —
  see "Keyed Rows Are Reconciled Per Row" in `pulsepoint-performance.md`.
- A component in a row is given that row's current values on every render
  of the loop's owner, even when its row is reused: a changed object prop
  (`item={photo}`) re-renders that child, and a callback prop
  (`on-remove={…}`) reaches the child as one stable function that calls the
  callback of the latest render, so the child never holds a stale closure.
- A `pp-ref={…}` in children handed to a component binds the writing
  block's ref, in a row as anywhere else.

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
                const [tasks, setTasks] = pp.state(@{Json(&tasks)});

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
instead of an effect that clears each field. The key travels with the tag's
other `{…}` bindings, so the component forwards `bindings` onto its root.

## Hooks

The whole list is in "Complete Directive and API Surface" above, and every
hook with an example is in `pulsepoint-hooks.md`. Hooks run at the top level
of the script, in the same order on every render, as in React; never call one
conditionally or after the component is disposed.

### `pp.props`

`pp.props` holds the props of the block that wrote the expression, read from
that block's root attributes, with kebab-case names in camelCase:

- a server value the component writes on its root —
  `<form user-name=@{user_name}>` gives `pp.props.userName`, as a string,
  the empty string included. An attribute with no value is `true` only when
  it is one HTML reads by presence (`disabled`, `open`, `hidden`, …); any
  other valueless attribute, `<div featured>`, is the empty string;
- a client expression the caller passed as a `{…}` prop, which the component
  writes on its root through `bindings` — evaluated in the caller's scope,
  with its real type.

A Rust argument is in `pp.props` only when the component writes it on its
root. Every root attribute but a handler is a prop, whatever its name:
`class` is `pp.props.class` and `for` is `pp.props.for`.

`pp.props` reads the same in the script, in markup, and in inline handlers,
like `props.x` in JSX:

```rust
#[component]
pub fn Greeting(user_name: &str) -> Html {
    html! {
        <div user-name=@{user_name}>
            <b>{pp.props.userName}</b>
            <p>{name}</p>
            <button type="button" onclick={setName(pp.props.userName)}>"Reset"</button>
            <script>r##"const [name, setName] = pp.state(pp.props.userName ?? "");"##</script>
        </div>
    }
}
```

#### Prop names are checked

Nothing ties the name a caller passes to the name a component reads at
runtime: a misspelled one is an attribute nobody reads on one side and
`undefined` on the other. `html!` refuses the two cases it can be certain of.

**A prop the component never reads**, at the tag:

```rust
html! {
    <MigrationDialog open={shown} curent={id} />
    // RAHTI_PROP_NOT_READ: `MigrationDialog` never reads `pp.props.curent`.
    // It reads `current`, `open`.
}
```

A `{…}` prop is refused when the component never reads `pp.props.<name>`:
in its own templates, or in a helper function of its file that is not itself
a component. Each `#[component]` of a file is checked by its own reads, so
two components side by side do not lend each other props. A destructure
names its props, `const { open, current } = pp.props` reads `open` and
`current`, and a comment or a string that says `pp.props.x` or `bindings`
reads nothing. Write the prop in kebab-case: `online-now={…}` is read as
`pp.props.onlineNow`. A `{…}` binding under an unhyphenated lowercase name
that starts with `on` (`onclick={…}`, `online={…}`) is a native event handler
on a component tag as on an element, never a client prop: write a callback
prop as `on-pick={…}` (`onPick={…}` is refused with that form) and a client
value prop under a name that does not start with `on`. A server value is
different: `online=@{user.online}` fills the Rust parameter `online` like any
other prop. These are never refused:

- a name the root element uses for itself: an HTML attribute (`class`,
  `hidden`, `disabled`, `value`, …), a handler (`onclick`), and anything
  starting `data-`, `aria-` or `pp-`. To set an attribute of your own on a
  component's root, name it `data-…` and pass it as a `{…}` binding: a
  hyphenated name with a quoted or `@{…}` value on a component tag is a
  compile error, as is `@{..attrs}` there — a component takes server
  attributes through its own `attrs: Attrs` parameter. Attribute names include `name`,
  `label`, `type`, `open`, `size` and `title`, so a prop of your own with
  such a name is never checked: give it another name;
- a prop of a component that reads no prop itself: a wrapper, whose props
  are for its root;
- a prop of a component that may read one where the build cannot see it:
  one that uses `pp.props` whole (`const all = pp.props`,
  `const { open, ...rest } = pp.props`, `pp.props[key]`), forwards its
  `bindings` to another component, or hands them to a function;
- a prop of a component from another crate, or one brought in by a glob
  import.

Read a component's props in the file that declares it. A helper in another
file that reads `pp.props.current` is not seen, and a caller passing
`current` to that component is then refused.

**A prop the component can never be given**, in the component:

```rust
#[component]
pub fn Greeting(user_name: &str) -> Html {
    html! {
        <div user-name=@{user_name}>
            <b>{pp.props.userNmae}</b>
            // RAHTI_PROP_NEVER_GIVEN: its root element gives it `userName`.
        </div>
    }
}
```

**A prop the component requires and the tag leaves out** is
`RAHTI_PROP_MISSING`, when the component declares `Props` (see "Typed
props"). A required client prop written as a Rust prop, `title="…"` or
`title=@{…}`, fills a Rust parameter rather than `pp.props.title`, and the
refusal says so at that prop: write it `title={"…"}`.

A component whose root element takes no spread has exactly the props that
root is written with. Once the root carries `@{..bindings}` or `@{..attrs}`,
a caller can pass any prop, and nothing read there is refused. A component
that uses `pp.props` whole, and one whose root is another component or a
fragment, is not checked either.

Handlers read the props current when the event fires. Children written
between component tags read the props of the block that wrote them. Derive
values from `pp.props` on every render; `pp.state(pp.props.x)` seeds
independent state, as `useState(props.x)` does.

#### A callback prop is a function

A `{…}` prop is evaluated as the tag renders, and the component is given
its value. A callback prop (`on-…`) has to be given a function: a name, or
an arrow that calls one later. A call runs once, at render, and passes on
what it returns:

```rust
<Dialog on-close={setConfirming} />                  // the setter itself
<Dialog on-close={() => setConfirming(false)} />     // a function that calls it
<Dialog on-close={setConfirming(false)} />
// RAHTI_PROP_CALLED: `setConfirming` is a state setter: the call changes
// state while the page renders, and gives nothing.
```

`html!` refuses the calls that can never give a function: a setter of the
block's own `pp.state`, in any prop, and, in a callback prop, a function the
block's script declares with a body that returns no value. A call that may
return a function, `on-close={closer(id)}`, is left alone. A native handler
on the tag, `onclick={setOpen(false)}`, is not a value: it is the body of
the handler, as on an element.

## Runtime Utilities

- `pp.mount()` mounts the document; `public/js/main.js` calls it.
- `pp.redirect(url)` performs PulsePoint-aware navigation.
- `pp.rpc(name, data?, optionsOrAbort?)` calls Rahti. `name` is a string
  literal naming an `#[rpc]` in the same file, checked at compile time with
  the keys of an object-literal `data`; see "Compile-Time Call Checking" in
  `rpc-and-uploads.md`.
- `pp.socket(name, args?, handlers?)` opens a WebSocket to a `#[socket]`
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
typed state. The starter page checks that the greeting is a string.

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
  `send(&…)`. A handler that reads with `text()` or `recv()` without a
  type, hands its socket on, or sends a value the build cannot type, leaves
  that direction open.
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

  A handler's `event` is the event its attribute names, and
  `event.currentTarget` and `this` are the element it is written on:
  `oninput` on an `<input>` has a `value`, on a `<div>` it does not.
  `event.target` is that element too on an `<input>`, a `<select>` and a
  `<textarea>`; on any other element it is whichever descendant the event
  started on, so it is open. On a component tag the element is the
  component's to write, so it is open.

  `target`, `currentTarget`, `el`, `e` and `$event` are the event's in a
  handler **unless the block's script declares that name**, which then wins
  — in the browser and in this check alike. A script with
  `const [target, setTarget] = pp.state("a")` makes `oninput={save(target.value)}`
  read the state, not the field; write `event.target.value`. An error in a binding is reported at the binding's opening
  brace, and one in a `pp-for` at its opening quote.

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

**The handler's event needs no `@param`.** A function that a handler hands
its event to — `onsubmit={save(event)}`, `oninput={track(e)}` — has that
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
passes the bare event (`event`, `e` or `$event`) in that position, and the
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
- markup is read only where its scope is certain: in each block with
  exactly one `<script>` of its own, children between component tags that
  carry one included, however many a template holds. A template with no script, written inside a
  server value of a block's markup, reads that block's scope, and `html!`
  alone checks it; one built on its own renders in the scope of the block
  that places it, and its names are followed there when the page is rendered
  (see "Names a Block Can Read"); fragment-rooted (`<>…</>`)
  children read the component that places them. A binding that
  contains `//` — a URL written out — is not read either;
- only templates under `src/` are read, and not those in a directory named
  `tests`;
- a state that starts empty is open, and so is everything stored in it: the
  check passes `domain.nmae` in a `pp-for` over `pp.state([])`;
- `pp.rpc(name, payload, true)`, `{ abortPrevious: true }` and
  `{ signal }` may resolve to `{ cancelled: true }` instead of the response,
  so the result is the response or `PulsePoint.RpcCancelled`; return on
  `result?.cancelled` before reading a field, which works for every response
  shape;
- a `{binding}`'s value is not checked against its attribute: `hidden={name}`
  is accepted whatever `name` is;
- `pp.props` is open — any name, any type — in a component that does not
  declare its props (see "Typed props" below);
- a value caught by `catch (error)` is typed as what `pp.rpc` rejects with
  whenever its `try` block calls `pp.rpc`, whatever else in the block may
  throw; a `catch` around anything else is open, and its fields are not
  checked;
- a payload with no known keys, `Object.fromEntries(new FormData(form))`, is
  the server's to check.

### Typed props

A component declares what it takes with a JSDoc `@typedef` named `Props` in
its script. `pp.props` is then that type inside the component, and every
`{…}` prop a tag of the component is given, in any file, is checked against
it:

```rust
#[component]
pub fn Picker(bindings: Bindings) -> Html {
    html! {
        <div @{..bindings}>
            <button onclick={pp.props.update(pp.props.value)}>{pp.props.value}</button>
            <span hidden={!pp.props.onlineNow}>"online"</span>
            <script>r##"
                /** @typedef {{ value: string, update: (id: string) => void, onlineNow?: boolean }} Props */
                const label = pp.props.valeu;          // error: `Props` has no `valeu`
            "##</script>
        </div>
    }
}
```

```rust
<Picker value={chosen} update={setChosen} online-now={busy} />   // checked
<Picker value={count} update={setChosen} />   // error: a number is not `value`'s string
<Picker value={chosen} />     // RAHTI_PROP_MISSING: `Props` requires `update`
```

- A prop is read under the name `pp.props` gives it: `online-now` is
  `onlineNow`.
- A `{…}` prop keeps its JavaScript type, in a `pp-for` row as anywhere
  else: `count={line.count}` is a number, `active={line.active}` a boolean
  (`false` is falsy), `note={line.note}` may be `null`, and `pp.props.key`
  has the type of the row's key.
- Declaring a prop in `Props` does not replace reading it: `html!` still
  refuses a `{…}` prop the component's file never reads as `pp.props.name`
  (`RAHTI_PROP_NOT_READ`).
- A tag has to pass every prop `Props` declares without `?`. `html!` refuses
  one that leaves a required prop out (`RAHTI_PROP_MISSING`), at
  `cargo check`, in any file. Mark with `?` each prop a caller may omit, and
  read it as possibly missing. A prop the component writes on its own root
  (`<div kind=@{kind}>`) is not the caller's to pass. The refusal applies
  where it is certain: a file with one `#[component]`, whose `Props` is one
  object type written out, and whose root takes no spread but `bindings`.
- A `{…}` prop whose name `Props` does not declare is not checked: it is an
  attribute the component passes on to its root, such as `key` or `hidden`.
- A handler on the tag (`onclick={…}`) is the root element's, not a prop.
- `Props` does not type a function written inline as a prop. A binding is
  first checked on its own, where the parameters of
  `on-sort={(key, additive) => setSorts(key, additive)}` have no type, and
  the check reports `TS7006: Parameter 'key' implicitly has an 'any' type`
  at the binding. Declare the function in the script, with a `@param` for
  each parameter, and pass its name; or pass a setter as it is:

  ```rust
  <SortHead on-sort={sortBy} on-clear={clearSorts} on-select={setSelected} />
  <script>r##"
      const [sorts, setSorts] = pp.state(/** @type {string[]} */ ([]));
      const [selected, setSelected] = pp.state(/** @type {number[]} */ ([]));
      /**
       * @param {string} key
       * @param {boolean} additive
       */
      const sortBy = (key, additive) => setSorts(additive ? [...sorts, key] : [key]);
      const clearSorts = () => setSorts([]);
  "##</script>
  ```

  The named function is then checked against the prop's type in `Props`. An
  arrow with no parameters, `on-clear={() => setSorts([])}`, has nothing to
  type and may stay inline.
- A prop written as text or as a server value (`kind="file"`, `kind=@{kind}`)
  is a Rust argument, typed by the component's signature.
- The script's other `@typedef`s may be used in `Props`.

A component with no `Props` is open: `pp.props` takes any name, and its tags
are not checked. `cargo rahti status --json` counts both under
`scripts.componentProps`: `declared` components and `checked` props.

### Typed server values

`@{name}`, `@{&name}`, `@{Json(name)}` and `@{Json(&name)}` have a type when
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
                const rows = @{Json(&rows)};          // Project[]
                const filter = @{Json(&filter)};      // Filter
                const first = rows[0]?.nmae;          // error: `Project` has no `nmae`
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
full or brought in with `use rahti::…`. A function of another crate is open;
give its `let` a type.

To have a value typed, give its `let` a type:
`let rows: Vec<Project> = session.projects().await?;`. `cargo rahti status`
says how many values were typed and how many were open, and lists each open
one at its `@{…}` as `file:line:column`, with the line its name is bound on
and which of the forms above that binding is not:

```text
Scripts: type-check clean
  31 template script(s); server values: 7 typed, 1 open (unchecked):
    src/app/news/page.rs:40:30 @{Json(&rows)} is open: `rows` is bound on line 12 from a method call, which states no type: write `let rows: Type = …;`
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
- `"useUnknownInCatchVariables": false` — a caught value is open, as above.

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

The runtime reports what it could not do as a console line that starts
`[PP-ERROR]` or `[PP-WARN]`; in development each one is also a line of
`.rahti/dev.log`, beside the file of the component it names. A `[PP-ERROR]`
means the page shows something other than what was written, and fails
`cargo rahti status` and `check` for its route. A `[PP-WARN]` means the page
is right and something about it is worth changing, and fails nothing. `html!` refuses
most causes at compile time, so a message that does appear usually means one
of the causes below. Fix the cause in the template; never catch, silence or
work around the message.

| Message begins | Cause | Fix |
| --- | --- | --- |
| `[PP-ERROR] Template Expression Failed: "…"` | the binding threw while rendering, most often a field read off `null` or `undefined` before data arrived | start the state with the shape the markup reads, or write `{user?.name}`; a throw inside a `pp.errorBoundary` reaches that boundary instead |
| `[PP-ERROR] Handler failed: <the handler>` | the handler threw; its source follows the colon. `TypeError: … is not a function` means the function is declared in another block's script | declare the function in the block that wrote the element; see "Events" |
| `[PP-ERROR] Unregistered client code`, `Unregistered client handler`, `Unregistered component script`, `Component script unavailable` | the page carries client code that the registry it loaded does not hold: the server is older than the source, or markup was built outside `html!` | `cargo rahti restart`, then a full page load; write client code in `html!` only |
| `[PP-ERROR] Component "…" has more than one <script> of its own` | two component scripts landed in one boundary | one `<script>` inside each block's root; see "One Script, Inside Its Block" in `rendering-and-components.md` |
| `[PP-ERROR] Fragment component "…" was not mounted` | a `<>…</>` block with client code under `<select>`, `<optgroup>` or `<colgroup>`, or rows written into a `<table>` with no `<tbody>` | give the block one root element, or write the `<tbody>`; see "Component Boundaries" |
| `[PP-ERROR] Render Cycle Failed`, `effect failed for component "…"`, `Error boundary …` | the script, an effect or a cleanup threw | read the error that follows the message; see "Error Boundaries" in `pulsepoint-hooks.md` |
| `[PP-ERROR] The "pulsepoint" Trusted Types policy could not be created` | the Content-Security-Policy was replaced without `trusted-types pulsepoint` | restore the directive; see `security-middleware.md` |
| `[PP-WARN] Prop "…" on component "…" is written {{…}}` | an object literal written straight inside a binding's braces | wrap it in parentheses, `options={({ dense: true })}`, or build the object in the script |
| `[PP-ERROR] Failed to evaluate prop expression "{…}" for component "…"` | a `{…}` prop on a component tag threw in the writer's scope | fix the expression where the tag is written |
| `[PP-WARN] Duplicate key values detected: …` | two rows of one `pp-for` have the same `key` | key each row by an id that is unique in the list |
| `[PP-ERROR] pp-for collection is not an array or iterable:` | the collection is an object, a number or a string | bind an array; `null` and `undefined` render no rows |
| `[PP-ERROR] Invalid pp-for directive skipped`, `pp-for currently expects identifier loop variables` | the directive is not `item in items` or `(item, index) in items` | write one of the two forms; destructure inside the row |
| `[PP-ERROR] Invalid template child of type "…" was omitted` | a binding in text evaluated to an object, a function or a symbol | render a string or a number: `{user.name}`, not `{user}` |
| `[PP-ERROR] Could not resolve pp-ref="…"` | the name in `pp-ref={…}` is not a ref of the block that wrote it, so the ref stays `null` | declare `const name = pp.ref(null)` in that block's script |
| `[PP-ERROR] Failed attribute interpolation for {…}` | a `{…}` inside an attribute value threw | fix the expression where the attribute is written |
| `[PP-WARN] … changed from uncontrolled to controlled` (or the reverse) | a field got `value={…}` on one render and not on another | choose `value={…}` with `oninput`, or `defaultvalue={…}`; see "Forms" |
| `[PP-ERROR] Hook order changed` | a hook called conditionally: the block's state is mixed up from that render on | see "Diagnostics a Hook Logs" in `pulsepoint-hooks.md` |
| `[PP-WARN] … hook … was called outside an active render`, `… returned a Promise` | a hook called late, or an `async` effect | see "Diagnostics a Hook Logs" in `pulsepoint-hooks.md` |
| `[PP-ERROR] Maximum update depth exceeded`, `Synchronous rerender limit exceeded` | state set on every render, or an effect that sets state it depends on; the runtime dropped a render | see "Effects" in `pulsepoint-hooks.md` |
| `[PP-WARN] Runaway renders for component "…"` | a block rendering more than 300 times in a second; nothing is dropped | see "Effects" in `pulsepoint-hooks.md` |
| `[PP-WARN] Loop row patching was abandoned`, `Loop row reuse was abandoned`, `Nested boundary content reuse was abandoned` | a list fell back to a full render; the page is correct, and slower | see `pulsepoint-performance.md` |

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

A component's script runs as a function in `/_rahti/client.js` named after
the component's boundary, so an error thrown inside it has a stack frame of
the form `at <boundary-id> (…/_rahti/client.js:<line>:<col>)`. The boundary
id is the component's `pp-component` name, which `.rahti/manifest.json` maps
back to its source file, and `.rahti/dev.log` records that file beside the
error. Children with a `<script>` of their own, written between a
component's tags, are named after the block that wrote them with `_c` and
the line of that tag (`page_1a2b3c4d_c42`): their errors name them, and a
loop row they sit in still hands them its variables.

## APIs Not Present

See "React APIs with no equivalent" above. Do not invent React compatibility,
and do not invent wrappers around browser APIs.

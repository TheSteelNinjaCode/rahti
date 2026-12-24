# PulsePoint Hooks

The `pp.*` API inside a `<script>`. It follows React's hooks one to one; the
markup around it never does — see `pulsepoint.md` for the template contract.
Examples are `html! { … }` templates, whose `<script>r##"…"##</script>` body
is plain JavaScript (see "Templates" in `rendering-and-components.md`). A
page's script may read server values as `@{…}`; a client component's script
reads its props as `pp.props.name`.

## The Whole List

Hooks, called at the top level of a script in a stable order on every
render:

| Hook | Returns | Use |
| --- | --- | --- |
| `pp.state(initial)` | `[value, setValue]` | A value the markup shows. A function passed as `initial` is called once and its result is the first value, so a function is never stored as state directly. The setter takes a value or `(previous) => next`; an equal value (`Object.is`) does not re-render |
| `pp.memo(factory, deps)` | value | A derived value recomputed only when `deps` change; also the way to keep one object or function across renders |
| `pp.effect(callback, deps?)` | — | Work after the render is on the page; may return a synchronous cleanup |
| `pp.layoutEffect(callback, deps?)` | — | Synchronous work after the DOM is updated and refs are bound, before `pp.effect` and before paint — measurement |
| `pp.ref(initial?)` | `{ current }` | A value that persists without re-rendering; an element handle through `pp-ref` |
| `pp.imperativeHandle(ref, create, deps?)` | — | Methods a component offers on a ref its caller passes, and on its own element |
| `pp.context(token)` | value | The nearest provided value of a context |
| `pp.errorBoundary()` | `[error, reset]` | Catch render and effect failures below and in this component |
| `pp.searchParams()` | read-only query | Use `get("q") ?? ""` for a single value and `getAll("tag")` for repeated keys. |
| `pp.params()` | read-only route parameters | Read decoded values for the current route. See [navigation](pulsepoint-navigation.md) for inferred types. |
| `pp.pathname()` | string | Current URL path without query or fragment. Updates in a shared layout when the route changes. |
| `pp.id()` | string | A stable, DOM-safe unique id for `id`/`for`/`aria-*` |
| `pp.props` | object | The component's props, read where they are used |

Utilities, on the same `pp`: `pp.createContext`, `pp.redirect`, `pp.rpc`,
`pp.socket`. The page's global `pp` (`window.pp`, in a module under
`public/js/` or the browser console) also holds `pp.mount`, which
`public/js/main.js` calls, and the profiling helpers `pp.enablePerf`,
`pp.disablePerf`, `pp.getPerfStats` and `pp.resetPerfStats` (see "Diagnose
the Owner Before Blaming the Runtime" in `pulsepoint-performance.md`); a
script does not call them.

Rules that hold for every hook:

- Effects return a synchronous cleanup or nothing. A promise returned from an
  effect is ignored with a warning; start async work inside the effect and
  guard it with a `cancelled` flag.
- `pp.props` is the newest props wherever it is read, also in a callback
  that runs later. The one exception is a cleanup that runs because a
  dependency changed: it reads the props its effect ran with, so
  `return () => leave(pp.props.room)` leaves the room that
  `join(pp.props.room)` joined.
- Pass an explicit dependency array to `pp.effect`, `pp.layoutEffect` and
  `pp.memo`. Without one, an effect runs after every render. Dependencies
  compare by identity, so an object or function rebuilt each render belongs
  in `pp.memo` before it is a dependency.
- A script runs from top to bottom on every render and cannot wait:
  `await` at its top level is a compile error. Put the call in an async
  function and start it from an effect, `pp.effect(() => { load(); }, []);`.
- Top-level declarations reach the markup — every destructuring form
  included: `const [error, reset] = pp.errorBoundary()` binds like
  `pp.state` does. Declarations inside functions and blocks do not.
- A function the script declares is a plain function. It is made again on
  every render and reads that render's state, which is what a handler wants.
- A `pp-ref` callback may return a synchronous cleanup, run when the ref is
  replaced or detached; a callback without one is called with `null` on
  detach.

## Hooks

A script's `pp` holds the thirteen hooks and four utilities above. A web API is
used directly — `fetch`, `setTimeout`, `document`. They do the work of
React's other hooks too, and `html!` answers any other `pp.name` with what
to write (`RAHTI_UNKNOWN_HOOK`):

| React | PulsePoint |
| --- | --- |
| `useCallback(fn, deps)` | a plain function. A callback prop is already one stable function; where identity is the point (a callback ref), `pp.memo(() => fn, deps)` |
| `useEffectEvent(fn)` | a plain function, subscribed in `pp.effect` with the values it reads as dependencies, and unsubscribed in the cleanup (see "Following an Outside Source") |
| `useReducer(reducer, initial)` | `pp.state` with a function: `setCart((cart) => next(cart, action))` (see "Updating From the Previous Value") |
| `useTransition()` | `pp.state` for the pending flag, set around the work (see "Pending and Optimistic Values") |
| `useOptimistic(value)` | `pp.state` holding the guess, set back when the request fails |
| `useDeferredValue(value)` | the value itself; an expensive consumer is a `pp.memo` keyed on it |
| `useSyncExternalStore(subscribe, get)` | `pp.state` for the snapshot, subscribed in `pp.effect` (see "Following an Outside Source") |
| `createPortal(children, node)` | a native `<dialog>` opened with `showModal()`, or a `popover`: the browser's top layer shows it with no node moved (see "Modals and Menus") |

## Effects

Attach in the body, detach in the returned cleanup. The cleanup also runs on
unmount, including the unmount a navigation causes.

```rust
html! {
    <section>
        <p>"Elapsed: "{seconds}"s"</p>
        <button onclick={setRunning(!running)}>{running ? "Pause" : "Resume"}</button>
        <script>r##"
            const [seconds, setSeconds] = pp.state(0);
            const [running, setRunning] = pp.state(true);
            pp.effect(() => {
                if (!running) return;
                const id = setInterval(() => setSeconds((s) => s + 1), 1000);
                return () => clearInterval(id);
            }, [running]);
        "##</script>
    </section>
}
```

- When a render or a navigation removes a subtree, every `pp.layoutEffect`
  cleanup in that subtree runs before any `pp.effect` cleanup in it, as in
  React. A cleanup that throws during that teardown is logged with
  `[PP-ERROR]` and the remaining cleanups still run.
- An effect that sets state on every run re-renders forever: effects and
  state flushes are both microtasks, so the page would freeze. After 50
  renders in a row driven only by state set inside `pp.effect`, PulsePoint
  drops the next render and logs `[PP-ERROR] Maximum update depth exceeded
  for <x-…> (…)`, which reaches `.rahti/dev.log`. The cause is a missing
  dependency array or a dependency rebuilt each render. Each event, timer or
  mount starts a new count, so an effect that updates another component once
  per click or message never adds up to it.
- That counter follows a chain only while it stays *synchronously inside* a
  passive effect. It does cross a component boundary: a child effect that
  calls a parent's callback, which sets the parent's state, is counted,
  because the write happens with the effect still on the stack. One hop
  through a microtask, a timer, a frame, an observer or a browser-dispatched
  event does not — the next write lands with no effect running, the chain
  reads as a fresh start, and the count never reaches two. The shape to know
  is a component that announces itself: an effect dispatches a
  `CustomEvent`, a page listens and writes state, the page re-renders and
  hands the component a changed prop, the effect runs again. Re-announcing
  from a `requestAnimationFrame` or a `ResizeObserver` — which is what a
  controller does when it has to measure first — puts the hop on the path,
  and this counter goes quiet.
- `[PP-WARN] Runaway renders for <x-…> (…)` is the one that does not care
  what drove the render. It reports a component rendering more than 300
  times in a second, once per runaway rather than once per render, and both
  ends of a loop report. Nothing is dropped and no state is lost: it is a
  diagnostic, not a budget, because a page that is genuinely busy has to
  keep rendering. 300 is far above anything real — a component repainting
  every animation frame renders 60 times a second, and a mount or a list
  update is a burst, not a sustained rate — so treat it as proof of a loop
  and look for the effect without a dependency list.

## Measuring Before Paint

`pp.layoutEffect` runs after the DOM is updated and refs are bound, before
any `pp.effect` and before the browser paints. Use it to measure and correct
a layout so the first frame is already right — a tooltip that flips when it
would leave the viewport:

```rust
#[component]
pub fn Tip(text: &str) -> Html {
    html! {
        <div class="tip" pp-ref={tip} data-side={side}>
            @{text}
            <script>r##"
                const tip = pp.ref(/** @type {HTMLElement | null} */ (null));
                const [side, setSide] = pp.state("below");
                pp.layoutEffect(() => {
                    const box = tip.current?.getBoundingClientRect();
                    if (box && box.bottom > window.innerHeight) setSide("above");
                }, [pp.props.text]);
            "##</script>
        </div>
    }
}
```

Setting state in a layout effect renders again before paint, so the reader
never sees the flipped-from position. Keep it to measurement: work that can
wait a frame — fetching, subscribing, logging — belongs in `pp.effect`.

## Diagnostics a Hook Logs

Each of these reaches `.rahti/dev.log`. The line names the component as its
tag and its definition, `<x-card> (src/components/card.rs#Card)` — a page
or a layout by its route file — and the fix is in that file's script. A `[PP-ERROR]` fails `cargo rahti status`
for the route: the runtime dropped a render or mixed up the component's
state.

| Line | Cause |
| --- | --- |
| `[PP-ERROR] Hook order changed for <x-…> (…)` | a hook inside an `if`, a loop, or after an early `return`; call every hook on every render, in the same order |
| `[PP-WARN] … hook for <x-…> (…) was called outside an active render` | a hook called from a handler, a timer, or an effect; call it in the script body |
| `[PP-WARN] … hook for <x-…> (…) was called after the component was disposed` | a hook called from code that outlived its component |
| `[PP-WARN] … dependencies for <x-…> (…) must be an array or omitted` | a dependency argument that is not an array |
| `[PP-WARN] … returned a Promise` | an `async` effect function; an effect returns a cleanup or nothing, so run the `async` work inside it |
| `[PP-WARN] pp.context(...) should be called while <x-…> (…) is rendering` | a context read inside a handler; read it in the script body and close over the value |
| `[PP-ERROR] Synchronous rerender limit exceeded for <x-…> (…)` | state set during the script body or in a `pp.layoutEffect` on every pass |
| `[PP-ERROR] pp.…: use …` | a script called `pp` by a React hook's name; write what the message says, see "Hooks" above |

Setting state in the script body or in a `pp.layoutEffect` re-renders
synchronously, before the browser paints. After 25 such passes in a row the
runtime stops and logs the `Synchronous rerender limit` line; make the write
conditional.

## Controller Effects

An effect that drives a subtree imperatively — attaching listeners, starting
an `IntersectionObserver`, `MutationObserver` or `ResizeObserver`, measuring
a layout, applying an opening scroll or focus position — is a *controller*,
and a controller takes `[]`.

Without a dependency list the rule above still holds, but its consequence is
different in kind. A subscription that reruns costs a teardown and a setup. A
controller that reruns undoes the work the user has done since it mounted:
the cleanup detaches, and the setup reapplies the position the element had
when it first appeared. A reader who had scrolled is put back where they
started, and that happens on every render of the component — its own state
changes, and every caller render that hands it a changed prop or changed
children.

```rust
#[component]
pub fn Transcript(children: Html) -> Html {
    html! {
        <div data-slot="viewport" pp-ref={viewRef}>
            @{children}
            <script>r##"
                const viewRef = pp.ref(/** @type {HTMLElement & { opened?: boolean } | null} */ (null));
                pp.effect(() => {
                    const view = viewRef.current;
                    if (!view) return;
                    const onScroll = () => { /* … */ };
                    view.addEventListener("scroll", onScroll, { passive: true });
                    const sizer = new ResizeObserver(() => { /* … */ });
                    sizer.observe(view);
                    // Once per element, not once per run of the effect.
                    if (!view.opened) {
                        view.opened = true;
                        view.scrollTop = view.scrollHeight;
                    }
                    return () => {
                        view.removeEventListener("scroll", onScroll);
                        sizer.disconnect();
                    };
                }, []);
            "##</script>
        </div>
    }
}
```

The `pp-ref` sits on the component's root, which is where a controller
usually wants it.

Two rules, and the second is not redundant:

- **`[]` on the effect.** It mounts once and its cleanup runs on unmount.
- **One-time setup is idempotent against the element, not against the
  effect.** An element made again — a row that leaves and comes back, a
  route mounted again by a navigation — is a genuinely new subtree and does
  mount again; a flag on the DOM node tells that from a rerun. The flag is a
  property on the element, so nothing of it shows in the markup.

A controller that announces itself — `root.dispatchEvent(new CustomEvent(…))`
from the setup pass, so a page can hold its state — needs both. With neither,
the announcement is a loop and the counter above will not catch it. Writing
attributes and dispatching only when the value has actually changed keeps the
announcement cheap even when something else drives a rerender. A component
that tells only its caller does it through a callback prop,
`pp.props.onChange(value)`.

## Derived Values

A plain top-level `const` recomputed each render is right for cheap
derivations. `pp.memo` is for heavy ones, and for values whose identity
matters as a dependency, a prop or a context value:

```javascript
const visible = pp.memo(
    () => items.filter((item) => item.label.toLowerCase().includes(query.toLowerCase())),
    [items, query],
);
```

## Updating From the Previous Value

The setter takes a function of the current value. Several fields that change
together are one `pp.state` holding an object, and the rules for changing it
are a plain function the setter calls:

```javascript
const [cart, setCart] = pp.state({ count: 0, total: 0 });

/**
 * @param {{ count: number, total: number }} cart
 * @param {{ type: "add", price: number } | { type: "clear" }} action
 */
function cartAfter(cart, action) {
    if (action.type === "add") return { count: cart.count + 1, total: cart.total + action.price };
    return { count: 0, total: 0 };
}

/** @param {number} price */
function add(price) {
    setCart((cart) => cartAfter(cart, { type: "add", price }));
}
```

Two writes in one handler both see the value before them:
`setCount((n) => n + 1)` twice adds two.

## Pending and Optimistic Values

A pending flag is a `pp.state` set before the work and cleared after it. An
optimistic value is the guess written into state at once, replaced by the
server's answer, and set back when the request fails:

```rust
html! {
    <section>
        <button disabled={liking} onclick={like()}>"Like ("{likes}")"</button>
        <script>r##"
            const [likes, setLikes] = pp.state(@{likes});
            const [liking, setLiking] = pp.state(false);

            async function like() {
                const before = likes;
                setLikes(before + 1);          // the guess, shown at once
                setLiking(true);
                try {
                    const result = await pp.rpc("like_post", { post: @{post_id} });
                    setLikes(result.likes);    // the server's count
                } catch (failure) {
                    setLikes(before);          // refused: take the guess back
                } finally {
                    setLiking(false);
                }
            }
        "##</script>
    </section>
}
```

PulsePoint renders synchronously, so a value never needs to lag behind
itself: hand the value to its consumer, and keep an expensive consumer in a
`pp.memo` keyed on it, or debounce the work it starts (see
`pulsepoint-performance.md`).

## Following an Outside Source

A source the component does not own — a media query, a store module, a
library, a socket — is followed by an effect: it subscribes with a plain
function, writes what it reads into `pp.state`, and unsubscribes in the
cleanup. Read once on subscribing as well, so a change between the render
and the subscription is not missed:

```javascript
const [narrow, setNarrow] = pp.state(() => matchMedia("(max-width: 640px)").matches);
pp.effect(() => {
    const query = matchMedia("(max-width: 640px)");
    const update = () => setNarrow(query.matches);
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
}, []);
```

A setter given an equal value does not re-render, so a snapshot that is
unchanged costs nothing — as long as it is the value the source keeps.
Select a slice the store holds, never a freshly built array or object, or
every notification re-renders.

A function handed to a library, a timer or a frame loop reads the state of
the render that made it. Give its effect the values it reads as
dependencies: when one changes, the cleanup takes the old function away and
the effect hands the library the new one:

```javascript
const [paused, setPaused] = pp.state(false);
const engine = pp.ref(null);
pp.effect(() => {
    if (paused) return;
    let id = requestAnimationFrame(function frame(time) {
        engine.current?.step(time);
        id = requestAnimationFrame(frame);
    });
    return () => cancelAnimationFrame(id);
}, [paused]);
```

When subscribing again is expensive — a socket, a room, a library that
rebuilds itself — keep what the long-lived function reads in a ref, written
before paint, and subscribe once:

```javascript
const [filter, setFilter] = pp.state("");
const [rows, setRows] = pp.state([]);
const latestFilter = pp.ref(filter);
pp.layoutEffect(() => { latestFilter.current = filter; }, [filter]);
pp.effect(() => {
    const socket = pp.socket("feed", {}, {
        onMessage: (row) => {
            if (row.label.includes(latestFilter.current)) setRows((rows) => [...rows, row]);
        },
    });
    return () => socket.close();
}, []);
```

Sharing one store between components is in "Splitting a Large Page" in
`pulsepoint-performance.md`.

## Modals and Menus

A modal is a native `<dialog>`, opened with `showModal()` on a `pp-ref`. A
menu, a listbox or a tooltip is an element with the `popover` attribute. The
browser draws both in its top layer, above every clipping ancestor and every
`z-index`, and gives them focus handling, Escape and a backdrop. Nothing is
moved in the DOM, so props, context and handlers keep working as written.

```rust
use crate::rahti::client::{Callback, Prop};
use crate::rahti::{Html, component, html};

#[component]
pub fn Modal(title: &str, open: Prop<bool>, on_close: Callback, children: Html) -> Html {
    html! {
        <dialog pp-ref={dialog} onclose={pp.props.onClose()}>
            <h2>@{title}</h2>
            @{children}
            <button type="button" onclick={dialog.current?.close()}>"Close"</button>
            <script>r##"
                const dialog = pp.ref(/** @type {HTMLDialogElement | null} */ (null));
                pp.effect(() => {
                    const element = dialog.current;
                    if (!element) return;
                    if (pp.props.open && !element.open) element.showModal();
                    if (!pp.props.open && element.open) element.close();
                }, [pp.props.open]);
            "##</script>
        </dialog>
    }
}
```

```rust
html! {
    <main>
        <button type="button" onclick={setConfirming(true)}>"Delete"</button>
        <Modal title="Delete this report?" open={confirming} on_close={() => setConfirming(false)}>
            <p>"It cannot be restored."</p>
        </Modal>
        <button type="button" popovertarget={menuId}>"More"</button>
        <ul id={menuId} popover>
            <li>"Rename"</li>
            <li>"Duplicate"</li>
        </ul>
        <script>r##"
            const [confirming, setConfirming] = pp.state(false);
            const menuId = pp.id();
        "##</script>
    </main>
}
```

- `open` is what is true over time, so it is a prop the component follows;
  the dialog's own `close` event (Escape, the Close button) tells the caller
  through `on_close`, which sets the state back.
- Everything outside an open modal dialog is inert, `document.body`
  included. A list a control inside the dialog shows is written inside the
  dialog, or is a `popover`, which the top layer stacks above it.
- A popover opens from a `popovertarget` button with no script, or from a
  handler with `menu.current?.showPopover()` on a `pp-ref`.

## Stable Ids

`pp.id()` is derived from the component and the hook slot: stable across
renders, unique across instances. Use it for every `id`/`for` pair and
`aria-*` reference; never derive ids from an index or a counter.

```rust
html! {
    <div>
        <label for={emailId}>"Email"</label>
        <input id={emailId} type="email" aria-describedby={hintId} />
        <p id={hintId}>"We never share this."</p>
        <script>r##"
            const emailId = pp.id();
            const hintId = pp.id();
        "##</script>
    </div>
}
```

## Imperative Handles

A prop is for what is true over time — open, selected, value. A method is
for a one-time command — focus, play, scroll — or for plain JavaScript to
call. A component offers methods with `pp.imperativeHandle`, on a ref its
caller passes as a prop:

```rust
use crate::rahti::client::Prop;
use crate::rahti::serde_json::Value;

/// `handle` is the caller's ref, which no Rust type describes: `Value`.
#[component]
pub fn SearchBox(label: &str, handle: Option<Prop<Value>>) -> Html {
    html! {
        <label class="search">
            @{label}
            <input type="search" pp-ref={input} />
            <script>r##"
                const input = pp.ref(/** @type {HTMLInputElement | null} */ (null));
                pp.imperativeHandle(pp.props.handle, () => ({
                    focusInput: () => input.current?.focus(),
                }), []);
            "##</script>
        </label>
    }
}
```

```rust
html! {
    <main>
        <SearchBox label="Search" handle={search} />
        <button type="button" onclick={search.current?.focusInput()}>"Find"</button>
        <script>r##"
            const search = pp.ref(null);
        "##</script>
    </main>
}
```

- The handle is published in the layout-effect phase and cleared on
  unmount, so call it from handlers and effects, not during render.
- Each method is callable on the component's element too, for code that
  holds the element rather than the ref:
  `document.querySelector("x-search-box").focusInput()`. A name the element
  already has — `focus`, `click`, `props`, any `HTMLElement` member — stays
  on the ref only and is reported once with `[PP-ERROR] Component <x-…> (…)
  cannot put "…" on its element`; give the method another name.
- A caller's `pp-ref` on the component's tag binds the component's root
  element, not the handle.

## Error Boundaries

`pp.errorBoundary()` makes a component the recovery point for render and
effect failures:

```rust
html! {
    <section>
        <div hidden={!error}>
            <p>"Something went wrong: "{error?.message}</p>
            <button onclick={reset()}>"Try again"</button>
        </div>
        <div hidden={!!error}>
            <ReportChart />
        </div>
        <script>r##"
            const [error, reset] = pp.errorBoundary();
        "##</script>
    </section>
}
```

- Put what may fail in a child component, as `<ReportChart />` is above. A
  binding that fails in the boundary's own markup is still there when the
  fallback shows, `hidden` or not: it is read and fails again on every later
  render, each failure logs a `[PP-ERROR]`, and `cargo rahti status` fails on
  it.
- A throw in a descendant's render or effects bubbles up the component
  ancestry to the nearest boundary. Uncaught, a render failure logs
  `[PP-ERROR] Render of <x-…> (…) failed`, and an effect or cleanup failure
  logs `[PP-ERROR] effect failed for <x-…> (…)` (or `layout effect`,
  `effect cleanup`).
- A boundary that absorbs five errors without `reset()` stops catching and
  logs `[PP-ERROR] Error boundary for <x-…> (…) absorbed 5 errors`; call
  `reset()` to re-arm it.
- A boundary also catches throws from its own render and effects, since its
  fallback markup lives in the same component.
- A throw from a `{…}` binding counts as a render failure of the component
  whose markup it is in: `{row.owner.name}` with `owner` null reaches the
  nearest boundary instead of only logging. Uncaught, it logs `[PP-ERROR]
  Template Expression Failed` and renders the binding empty.
- The boundary holds the error until `reset()`.
- `error` is what was thrown. A thrown `null`, `undefined`, `0` or `""` is
  held as an `Error` that says so, with the value as its `cause`, so
  `error ? … : …` always tells a failure.
- A throw from a boundary's own render while it shows its fallback (it holds
  an error) is a broken fallback, not a new error to show: it goes to the next
  boundary up, as in React. Keep fallback markup simple and guarded
  (`{error?.message}`).
- Event-handler errors are not routed to boundaries: use `try`/`catch` in the
  handler, as in React.

## Context

A token, a provider tag in markup, and `pp.context(token)` in descendants.
The provider tag is the token's name with `.Provider`, written with its
case, `<Theme.Provider value={theme}>`, and the token is a name the writer's
script declares:

```rust
html! {
    <section>
        <Theme.Provider value={theme}>
            <ThemeBadge />
        </Theme.Provider>
        <button onclick={setTheme(theme === "dark" ? "light" : "dark")}>"Toggle"</button>
        <script>r##"
            // On globalThis so the consumer's script reads the same token.
            const Theme = (globalThis.Theme ??= pp.createContext("light"));
            const [theme, setTheme] = pp.state("dark");
        "##</script>
    </section>
}
```

```rust
#[component]
pub fn ThemeBadge() -> Html {
    html! {
        <span class="theme-badge">
            {theme}
            <script>r##"
                const theme = pp.context(globalThis.Theme);
            "##</script>
        </span>
    }
}
```

- Resolution walks the component ancestry to the nearest provider of the
  token.
- Consumers re-render when the provided value changes identity, and only
  then. Provide a memoized object, not one built each render (see
  `pulsepoint-performance.md`).
- A component does not consume the value it provides in the same render.
- Provider and consumer must share the token object. When they live in
  different scripts, publish the token on `globalThis` as above, or put it
  in a store module both read.
- A provider may be a loop's row, `<template pp-for="row in rows">` with a
  `<Theme.Provider value={row.theme}>` inside; each row provides its own
  value.
- When a provider stops providing or is destroyed, consumers fall back to the
  next ancestor provider, then to the token's default.
- Any other dotted tag is refused (`RAHTI_DOTTED_TAG`).

## Refs

- Refs are for imperative access: focus, measurement, media, canvas,
  third-party widgets, a dialog, resetting a file input. They are not the way
  to read form fields on submit — that is `FormData` (see "Form Controls" in
  `pulsepoint.md`).
- `pp-ref={name}` binds an element to the ref or callback `name` in scope.
  A callback ref must keep its identity between renders: keep it in
  `pp.memo`, `const setRef = pp.memo(() => (el) => { … }, []);`, and bind
  `pp-ref={setRef}`. A ref whose function is new each render — an inline
  `pp-ref={(el) => …}`, or a plain function the script declares — is called
  with `null` and then the element on every render, so one that sets state
  renders forever; the only report is `[PP-WARN] Runaway renders`, and
  nothing stops it.
- Refs attach before layout effects and passive effects run, and detach with
  `null` (or the callback's returned cleanup) when the element unmounts.
- Ref bindings survive re-renders, including re-renders that change nothing.
- A `pp-ref={name}` in children handed to a component —
  `<Panel><input pp-ref={nameInput} /></Panel>` — binds the ref of the
  script that wrote it, not one of `Panel`'s. A `pp-ref` on a client
  component's tag — `<Drawer pp-ref={panel} />` — binds the root element
  the component renders.
- `pp-ref` and `pp-for` are the only `pp-` attributes a template writes;
  everything else the runtime keeps on an element is its own.

```rust
html! {
    <div>
        <input pp-ref={nameInput} />
        <button onclick={nameInput.current?.focus()}>"Focus"</button>
        <script>r##"
            const nameInput = pp.ref(null);
        "##</script>
    </div>
}
```

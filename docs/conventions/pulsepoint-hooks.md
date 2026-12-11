# PulsePoint Hooks

The `pp.*` API inside a component `<script>`. It mirrors React hooks; the
markup around it never does — see `pulsepoint.md` for the template contract.
Examples are `html! { … }` templates, whose `<script>r##"…"##</script>` body
is plain JavaScript (see "Templates" in `rendering-and-components.md`).

## The Whole List

Hooks, called at the top level of a component script in a stable order on
every render:

| Hook | Returns | Use |
| --- | --- | --- |
| `pp.state(initial)` | `[value, setValue]` | A value the markup shows. A function passed as `initial` is called once and its result is the first value, so a function is never stored as state directly. The setter takes a value or `(previous) => next`; equal values (`Object.is`) do not re-render |
| `pp.effect(callback, deps?)` | — | Work after commit; may return a synchronous cleanup |
| `pp.layoutEffect(callback, deps?)` | — | Synchronous work after DOM mutation, ref binding and portals, before `pp.effect` — measurement |
| `pp.ref(initial?)` | `{ current }` | A value that persists without re-rendering; an element handle through `pp-ref` |
| `pp.memo(factory, deps)` | value | A derived value recomputed only when `deps` change |
| `pp.callback(fn, deps)` | function | A function whose identity changes only when `deps` change |
| `pp.event(fn)` | function | A function whose identity never changes and that always runs the latest render's `fn` |
| `pp.reducer(reducer, initial, init?)` | `[state, dispatch]` | Multi-field update logic |
| `pp.context(token)` | value | The nearest provided value of a context |
| `pp.portal(ref, target?)` | `{ sourceParent }` | Render a ref'd element under another parent (default `document.body`) |
| `pp.id()` | string | A stable, DOM-safe unique id for `id`/`for`/`aria-*` |
| `pp.syncExternalStore(subscribe, getSnapshot)` | snapshot | Read a mutable source PulsePoint does not own |
| `pp.imperativeHandle(ref, create, deps?)` | — | Publish a child-defined API on a parent's ref |
| `pp.transition()` | `[isPending, start]` | A pending flag around synchronous or promise-returning work |
| `pp.deferredValue(value, initial?)` | value | A copy of `value` that catches up one commit later |
| `pp.optimistic(passthrough, reducer?)` | `[value, add]` | Show a guess until the confirmed value changes |
| `pp.errorBoundary()` | `[error, reset]` | Catch render and effect failures below and in this component |
| `pp.props` | object | The component's props |

Utilities, on the same `pp` and on the global one: `pp.createContext`,
`pp.mount`, `pp.redirect`, `pp.rpc`, `pp.socket`, `pp.enablePerf`,
`pp.disablePerf`, `pp.getPerfStats`, `pp.resetPerfStats`.

Rules that hold for every hook:

- Effects return a synchronous cleanup or nothing. A promise returned from an
  effect is ignored with a warning; start async work inside the effect and
  guard it with a `cancelled` flag.
- Pass an explicit dependency array to `pp.effect`, `pp.layoutEffect`,
  `pp.memo` and `pp.callback`. Without one, an effect runs after every
  render. Dependencies compare by identity, so an object or function rebuilt
  each render belongs in `pp.memo`/`pp.callback` before it is a dependency.
- A script runs from top to bottom on every render and cannot wait:
  `await` at its top level is a compile error. Put the call in an async
  function and start it from an effect, `pp.effect(() => { load(); }, []);`.
- Top-level declarations reach the markup — every destructuring form
  included: `const [isPending, start] = pp.transition()` and
  `const [error, reset] = pp.errorBoundary()` bind like `pp.state` does.
  Declarations inside functions and blocks do not.
- A `pp-ref` callback may return a synchronous cleanup, run when the ref is
  replaced or detached; a callback without one is called with `null` on
  detach.

## Stable Callbacks That Read Current State

Use `pp.event` whenever a game loop, library, timer, observer or socket keeps
a callback registered across renders. A plain function captured by a `[]`
effect reads the state of the render that created it, and so does
`pp.callback(fn, [])`. `pp.event(fn)` keeps one identity and calls the latest
`fn`, passing its arguments, return value and `this` through.

```rust
html! {
    <section>
        <button onclick={setPaused(!paused)}>{paused ? "Resume" : "Pause"}</button>
        <script>r##"
            const [paused, setPaused] = pp.state(false);
            const engine = pp.ref(null);
            const tick = pp.event((time) => {
                if (!paused) engine.current?.step(time);
            });
            pp.effect(() => {
                let id = requestAnimationFrame(function frame(time) {
                    tick(time);
                    id = requestAnimationFrame(frame);
                });
                return () => cancelAnimationFrame(id);
            }, [tick]);
        "##</script>
    </section>
}
```

- Call `pp.event` at the top level, like every hook; invoke the returned
  function from the integration.
- Use `pp.callback(fn, deps)` when changing dependencies should change the
  identity. Keep dependencies that recreate a resource (a room id, a document
  id) in the setup effect: `pp.event` does not re-run an effect.
- An async callback still needs a cancellation or request-generation check
  after each `await`: the latest `fn` is chosen when the call starts.

## Effects

Attach in the body, detach in the returned cleanup. The cleanup also runs on
unmount, including the unmount an SPA navigation causes.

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
  for component "…"`, which reaches `.rahti/dev.log`. The cause is a missing
  dependency array or a dependency rebuilt each render.
- That counter follows a chain only while it stays *synchronously inside* a
  passive effect. It does cross a component boundary: a child effect that
  calls a parent's setter directly is counted, because the write happens with
  the effect still on the stack. One hop through a microtask, a timer, a
  frame, an observer or a browser-dispatched event does not — the next write
  lands with no effect running, the chain reads as a fresh start, and the
  count never reaches two. The shape to know is a component that announces
  itself: an effect dispatches a `CustomEvent`, a page listens and writes
  state, the page re-renders, the morph re-renders this boundary, the effect
  runs again. Re-announcing from a `requestAnimationFrame` or a
  `ResizeObserver` — which is what a controller does when it has to measure
  first — puts the hop on the path, and this counter goes quiet.
- `[PP-WARN] Runaway renders for component "…"` is the one that does not
  care what drove the render. It reports a boundary rendering more than 300
  times in a second, once per runaway rather than once per render, and both
  ends of a loop report. Nothing is dropped and no state is lost: it is a
  diagnostic, not a budget, because a page that is genuinely busy has to keep
  rendering. 300 is far above anything real — a component repainting every
  animation frame renders 60 times a second, and a mount or a list update is
  a burst, not a sustained rate — so treat it as proof of a loop and look for
  the effect without a dependency list.

## Measuring Before Paint

`pp.layoutEffect` runs after the DOM is updated and refs are bound, before
any `pp.effect` and before the browser paints. Use it to measure and correct
a layout so the first frame is already right — a tooltip that flips when it
would leave the viewport:

```rust
html! {
    <div class="tip" pp-ref={tip} data-side={side}>
        {text}
        <script>r##"
            /** @typedef {{ text: string }} Props */
            const text = pp.props.text;
            const tip = pp.ref(/** @type {HTMLElement | null} */ (null));
            const [side, setSide] = pp.state("below");
            pp.layoutEffect(() => {
                const box = tip.current?.getBoundingClientRect();
                if (box && box.bottom > window.innerHeight) setSide("above");
            }, [text]);
        "##</script>
    </div>
}
```

Setting state in a layout effect renders again before paint, so the reader
never sees the flipped-from position. Keep it to measurement: work that can
wait a frame — fetching, subscribing, logging — belongs in `pp.effect`.

## Callbacks With a Stable Identity

`pp.callback(fn, deps)` returns the same function until a dependency changes.
Use it where identity is the point: a callback ref, a subscription a store
compares, or a function passed as a dependency of another hook:

```rust
html! {
    <section>
        <input value={filter} oninput={setFilter(event.target.value)} />
        <script>r##"
            const [filter, setFilter] = pp.state("");
            const matches = pp.callback(
                /** @param {string} label */
                (label) => label.toLowerCase().includes(filter.toLowerCase()),
                [filter],
            );
            pp.effect(() => {
                window.dispatchEvent(new CustomEvent("filter-changed", { detail: matches }));
            }, [matches]);
        "##</script>
    </section>
}
```

The effect runs when `filter` changes, not on every render. A function that a
long-lived listener calls and that must read current state is `pp.event`
instead (see "Stable Callbacks That Read Current State" above).

## Diagnostics a Hook Logs

Each of these reaches `.rahti/dev.log`. The line names the component, and
the fix is in that block's script. A `[PP-ERROR]` fails `cargo rahti status`
for the route: the runtime dropped a render or mixed up the block's state.

| Line | Cause |
| --- | --- |
| `[PP-ERROR] Hook order changed for component "…"` | a hook inside an `if`, a loop, or after an early `return`; call every hook on every render, in the same order |
| `[PP-WARN] … hook for component "…" was called outside an active render` | a hook called from a handler, a timer, or an effect; call it in the script body |
| `[PP-WARN] … hook for component "…" was called after the component was disposed` | a hook called from code that outlived its component |
| `[PP-WARN] … dependencies for component "…" must be an array or omitted` | a dependency argument that is not an array |
| `[PP-WARN] … returned a Promise` | an `async` effect function; an effect returns a cleanup or nothing, so run the `async` work inside it |
| `[PP-WARN] pp.context(...) should be called while component "…" is rendering` | a context read inside a handler; read it in the script body and close over the value |
| `[PP-ERROR] Synchronous rerender limit exceeded for component "…"` | state set during the script body or in a `pp.layoutEffect` on every pass |

Setting state in the script body or in a `pp.layoutEffect` re-renders
synchronously, before the browser paints. After 25 such passes in a row the
runtime stops and logs the last line above; make the write conditional.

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
changes, and every ancestor render that hands it a changed prop or changed
children.

```rust
html! {
    <div data-slot="viewport" pp-ref={viewRef}>
        <script>r##"
            const viewRef = pp.ref(null);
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
```

The `pp-ref` sits on the component's root, which is where a controller
usually wants it: a component's own `pp-ref` on its root binds the
component's ref.

Two rules, and the second is not redundant:

- **`[]` on the effect.** It mounts once and its cleanup runs on unmount.
- **One-time setup is idempotent against the element, not against the
  effect.** A morph that replaces the element is a genuinely new subtree and
  does mount again; a flag on the DOM node distinguishes that from a rerun.
  An attribute would be visible in the served markup and reconciled away, so
  the flag is a property on the element.

A controller that announces itself — `root.dispatchEvent(new CustomEvent(…))`
from the setup pass, so a page can hold its state — needs both. With neither,
the announcement is a loop and the counter above will not catch it. Writing
attributes and dispatching only when the value has actually changed keeps the
announcement cheap even when something else drives a rerender.

## Derived Values and Reducers

A plain top-level `const` recomputed each render is right for cheap
derivations. `pp.memo` is for heavy ones, and for values whose identity
matters as a dependency or a context value:

```javascript
const visible = pp.memo(
    () => items.filter((item) => item.label.toLowerCase().includes(query.toLowerCase())),
    [items, query]
);
```

`pp.reducer` keeps multi-field updates in one place:

```javascript
const [cart, dispatch] = pp.reducer((state, action) => {
    if (action.type === 'add') return { count: state.count + 1, total: state.total + action.price };
    if (action.type === 'clear') return { count: 0, total: 0 };
    return state;
}, { count: 0, total: 0 });
```

## Portals

`pp.portal(ref, target?)` moves a ref'd element to `document.body`, or to
`target`, for overlays that must escape a clipping ancestor. Portaled content
keeps its logical component ancestry: context, props and events keep working,
and a handler inside it runs in the component that portalled it wherever the
target is, inside another component's markup included.

```rust
html! {
    <div>
        <button onclick={setOpen(true)}>"Open"</button>
        <div pp-ref={dialog} hidden={!open} class="modal">
            <button onclick={setOpen(false)}>"Close"</button>
        </div>
        <script>r##"
            const [open, setOpen] = pp.state(false);
            const dialog = pp.ref(null);
            pp.portal(dialog);
        "##</script>
    </div>
}
```

A modal `<dialog>` opened with `showModal()` is already in the browser's top
layer, above every clipping ancestor, so it needs no portal. Everything
outside it is inert while it is open, `document.body` included: a list
portalled to the body from inside the dialog is drawn under it and takes no
clicks. Inside a modal dialog, leave such a list where it is written, or
portal it into an element of the dialog's that the component holds a ref to.
The target is read when the script runs, before this render's refs are set,
so it is a ref's `current` from an earlier render or an element the page
already has, never one found from the element being moved.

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

## External Stores

`pp.syncExternalStore` reads a source the component does not own — a media
query, a store module, a library's state — during render, and closes the gap
between render and subscription. `subscribe` must keep its identity: wrap an
inline one in `pp.callback(…, [])`, or pass a function the store already
holds. `getSnapshot` must return the same value for the same state; select a
slice the store keeps, never a freshly built array or object. On mount
PulsePoint calls it twice and logs `[PP-WARN] pp.syncExternalStore
getSnapshot for component "…" returned a different value on two calls` when
the results differ by `Object.is`, because such a snapshot re-renders on every
store notification.

```javascript
const subscribe = pp.callback((onChange) => {
    const query = window.matchMedia('(max-width: 640px)');
    query.addEventListener('change', onChange);
    return () => query.removeEventListener('change', onChange);
}, []);
const isNarrow = pp.syncExternalStore(subscribe, () => window.matchMedia('(max-width: 640px)').matches);
```

Sharing one store between components is in "Splitting a Large Page" in
`pulsepoint-performance.md`.

## Imperative Handles

A child publishes an API on a ref the parent owns, instead of exposing its
DOM. The handle is published in the layout-effect phase and cleared on
unmount, so call it from handlers and effects, not during render.

```javascript
// The child's script; `controlRef` is the parent's ref, passed as a prop.
const [open, setOpen] = pp.state(false);
pp.imperativeHandle(pp.props.controlRef, () => ({
    open: () => setOpen(true),
    close: () => setOpen(false),
}), []);
```

`pp-ref` on an element binds that element; `pp.imperativeHandle` is for a
child-defined API. Never author `pp-ref-forward`.

## Pending, Deferred and Optimistic Values

`pp.transition()` gives a correct pending flag around synchronous and
promise-returning work — the common use is disabling a submit button while
`pp.rpc` resolves. It does not time-slice: PulsePoint renders synchronously.
Overlapping scopes stay pending until the last one settles.

```javascript
const [isSaving, startSaving] = pp.transition();
function save() {
    startSaving(() => pp.rpc('save_profile', { name }));
}
```

`pp.deferredValue(value)` lags one commit, so a responsive input can feed an
expensive consumer that catches up one commit later. That commit follows in
the same task, before the browser paints: the value lags, rendering does not
become asynchronous.

```rust
html! {
    <section>
        <input value={query} oninput={setQuery(event.target.value)} />
        <p hidden={query === shown}>"Updating…"</p>
        <template pp-for="row in matches">
            <article key={row.id}>{row.label}</article>
        </template>
        <script>r##"
            const rows = @{Json(&rows)};
            const [query, setQuery] = pp.state("");
            const shown = pp.deferredValue(query);
            const matches = pp.memo(
                () => rows.filter((row) => row.label.includes(shown)),
                [shown],
            );
        "##</script>
    </section>
}
```

The input renders the keystroke; the filter reads `shown`, which catches up
on the following commit. It helps only when the consumer is expensive and
memoized on the deferred value — otherwise both commits do the same work.

`pp.optimistic(confirmed, reducer?)` shows a guess on top of `confirmed`. A
guess is dropped when `confirmed` changes — the server answered, so its value
never double-counts — and, when the guess was added inside a `pp.transition`
scope, when that transition settles. Add guesses inside a transition: a
refused `pp.rpc` then rolls the guess back instead of showing it forever.

```rust
html! {
    <section>
        <button disabled={liking} onclick={like()}>"Like ("{likes}")"</button>
        <script>r##"
            const [confirmedLikes, setConfirmedLikes] = pp.state(@{likes});
            const [likes, addLike] = pp.optimistic(confirmedLikes, (state, delta) => state + delta);
            const [liking, startLiking] = pp.transition();
            function like() {
                startLiking(async () => {
                    addLike(1);
                    try {
                        const result = await pp.rpc('like_post', { post: @{post_id} });
                        setConfirmedLikes(result.likes);
                    } catch (failure) {
                        // Refused: the guess is dropped when the transition settles.
                    }
                });
            }
        "##</script>
    </section>
}
```

- A guess added before the scope's first `await` belongs to that transition.
  A guess added after an `await` cannot be traced to one, so it lasts until
  every transition in flight at that moment has settled.
- A guess added with no transition in flight lasts until `confirmed`
  changes; if the request fails and nothing changes `confirmed`, it stays.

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

- A throw in a descendant's render or effects bubbles up the logical
  component ancestry to the nearest boundary. Uncaught, a render failure
  logs `[PP-ERROR] Render Cycle Failed`, and an effect or cleanup failure
  logs `[PP-ERROR] effect failed for component "…"` (or `layout effect`,
  `effect cleanup`, `layout cleanup`).
- A boundary that absorbs five errors without `reset()` stops catching and
  logs `[PP-ERROR] Error boundary for component "…" absorbed 5 errors`;
  call `reset()` to re-arm it.
- A boundary also catches throws from its own render and effects, since its
  fallback markup lives in the same component.
- A throw from a `{…}` binding counts as a render failure of the component
  whose markup it is in: `{row.owner.name}` with `owner` null reaches the
  nearest boundary instead of only logging. Uncaught, it logs and renders the
  binding empty.
- Effect bodies and effect cleanups take the same path as render failures.
- The boundary holds the error until `reset()`. It absorbs at most five errors
  without a `reset()`, then logs and stops catching.
- A throw from a boundary's own render while it shows its fallback (it holds
  an error) is a broken fallback, not a new error to show: it goes to the next
  boundary up, as in React. Keep fallback markup simple and guarded
  (`{error?.message}`).
- Event-handler errors are not routed to boundaries: use `try`/`catch` in the
  handler, as in React.

## Context

A token, a provider tag in markup, and `pp.context(token)` in descendants.
The provider tag is the token's name in lowercase with `.provider` —
`<themecontext.provider>` for `ThemeContext` — because markup is HTML:

```rust
html! {
    <section>
        <themecontext.provider value={theme}>
            <ThemeBadge />
        </themecontext.provider>
        <script>r##"
            // On globalThis so the consumer's script reads the same token.
            const ThemeContext = (globalThis.ThemeContext ??= pp.createContext("light"));
            const [theme, setTheme] = pp.state("dark");
        "##</script>
    </section>
}

// In `ThemeBadge`'s own script:
// const theme = pp.context(globalThis.ThemeContext);
```

- Resolution walks the logical component ancestry, not the live DOM, so
  portaled descendants still find their provider.
- Consumers re-render when the provided value changes identity, and only
  then. Provide a memoized object, not one built each render (see
  `pulsepoint-performance.md`).
- A component does not consume the value it provides in the same render.
- Provider and consumer must share the token object. When they live in
  different component scripts, publish the token on `globalThis` as above,
  put it in a store module both read, or pass it down.
- When a provider stops providing or is destroyed, consumers fall back to the
  next ancestor provider, then to the token's default.
- There is no `pp-context` attribute and no `pp.provideContext`.

## Refs

- Refs are for imperative access: focus, measurement, media, canvas,
  third-party widgets, resetting a file input. They are not the way to read
  form fields on submit — that is `FormData` (see "Forms" in `pulsepoint.md`).
- `pp-ref={name}` binds an element to the ref or callback `name` in scope.
  A callback ref must keep its identity between renders: declare it once,
  `const setRef = pp.callback((el) => { … }, []);`, and bind
  `pp-ref={setRef}`. A ref whose function is new each render — an inline
  `pp-ref={(el) => …}`, or a plain function the script declares — is called
  with `null` and then the element on every render, so one that sets state
  renders forever; the only report is `[PP-WARN] Runaway renders`, and
  nothing stops it.
- Refs attach before layout effects and passive effects run, and detach with
  `null` (or the callback's returned cleanup) when the element unmounts.
- Ref bindings survive re-renders, including re-renders that change nothing.
- A `pp-ref={name}` in children handed to a component —
  `<Panel><input pp-ref={nameInput} /></Panel>` — binds the ref of the block
  that wrote it, not one of `Panel`'s. That holds for a ref written on a
  component tag in those children too —
  `<Drawer><DrawerContent pp-ref={panel}>…</DrawerContent></Drawer>` binds
  `panel` to the element `DrawerContent` forwards it onto.
- The runtime writes `data-pp-ref` internally; never author it.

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

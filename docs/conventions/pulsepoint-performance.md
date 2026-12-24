# PulsePoint Performance

Read this when an input, search, filter, list, provider or panel is slow, or a
component re-renders more than it should. PulsePoint renders synchronously
when a component asks for an update, so state ownership and component
boundaries are part of the performance contract: the runtime makes an update
cheap, but it cannot decide that a state change was unnecessary.

## State Means "Render Required"

Use `pp.state(...)` when changing the value must change something rendered:

- text, attributes, lists or visibility in the markup;
- a value handed to a child component or provided through context;
- a memo, effect or other dependency that must follow the value;
- authoritative data an rpc returned.

Use `pp.ref(...)` when a value must persist but changing it must not render:

- debounce and timeout handles;
- request generations and stale-response tokens;
- cursors that are not displayed;
- previous values and handles to browser objects or libraries;
- search text used only to build a later rpc payload.

A ref change is invisible to the markup by design; never swap state for a ref
where the screen should update. A function handed to a library, frame loop or
subscription is a plain function subscribed in `pp.effect` with the values it
reads as dependencies (see "Following an Outside Source" in
`pulsepoint-hooks.md`); per-frame values live in refs, and state changes at
display frequency — an FPS label once a second, not a position every frame.

## Debounce the Work, Not a Broad Render

A debounce decides how often work starts, not how much each start costs. A
debounced setter on a large component still renders all of it:

```javascript
const [query, setQuery] = pp.state('');
const timer = pp.ref(0);
/** @param {string} value */
function onSearch(value) {
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setQuery(value), 300); // renders the whole owner
}
pp.effect(() => { loadRows(query); }, [query]);
```

When the query text exists only for an rpc, keep it and the timer in refs,
debounce the request itself, and put only the accepted result in state:

```rust
html! {
    <section>
        <input type="search" oninput={scheduleSearch(event.currentTarget.value)} />
        <template pp-for="row in rows">
            <article key={row.id}>{row.label}</article>
        </template>
        <script>r##"
            const [rows, setRows] = pp.state([]);
            const query = pp.ref('');
            const timer = pp.ref(0);
            const generation = pp.ref(0);

            /** @param {string} value */
            function scheduleSearch(value) {
                query.current = value;
                const mine = ++generation.current;
                clearTimeout(timer.current);
                timer.current = setTimeout(() => search(mine), 300);
            }

            /** @param {number} mine */
            async function search(mine) {
                const found = await pp.rpc('search_products', { query: query.current }, { abortPrevious: true });
                // Replaced by a newer search: the call resolves `{ cancelled: true }`.
                if (found?.cancelled || mine !== generation.current) return;
                setRows(found);
            }

            pp.effect(() => () => clearTimeout(timer.current), []);
        "##</script>
    </section>
}
```

The input stays native and immediate, the bookkeeping never renders, and the
generation check stops an older answer from overwriting a newer one.

## Keep High-Frequency State Close to Its Control

A state change re-renders the component that owns the state. Put a
keystroke-frequency value in the smallest component that renders from it:

- split a search box or toolbar from the large grid it filters;
- split frequently edited form state from unrelated dialogs and panels;
- keep shared state in a parent only when several children render from it;
- do not wrap components in a parent that still owns all the fast state.

No hook makes a render wait or lag behind its value: PulsePoint renders the
update it is asked for, synchronously. Ownership is the fix; an expensive
derivation goes in `pp.memo` keyed on its inputs.

## Splitting a Large Page

A page that keeps everything in one script — a game HUD, a dashboard —
re-renders all of its markup whenever any of it changes. Split it the way the
state splits (for splitting by purpose and where each piece lives, see "Split
a Growing Page" in `rendering-and-components.md`):

- **Presentational pieces** with no state of their own are server
  components, or markup between component tags; a `{…}` binding there reads
  the page's scope (see "Children" in `rendering-and-components.md`).
- **A piece with fast state of its own** is a client component: its state
  changes re-render it and nothing around it.
- **State several components share** lives in a small store module, loaded
  before the runtime mounts. Each component keeps the slice it shows in
  `pp.state` and subscribes in `pp.effect`. A setter given an equal value
  does not render, so a store change re-renders the components whose slice
  changed, and no others:

```javascript
// public/js/office/store.js — loaded in the root layout's <head> before /js/main.js:
// <script type="module" src=@{rahti::asset("/js/office/store.js")}></script>
let state = { workers: [], hint: '' };
const listeners = new Set();
globalThis.officeStore = {
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    get: () => state,
    set(patch) { state = { ...state, ...patch }; listeners.forEach((l) => l()); },
};
```

```javascript
// In the roster component's script:
const store = globalThis.officeStore;
const [workers, setWorkers] = pp.state(() => store.get().workers);
pp.effect(() => {
    const update = () => setWorkers(store.get().workers);
    update();
    return store.subscribe(update);
}, []);
```

  The slice must be the value the store keeps — never build a new array or
  object from it in `update`, or every store change re-renders the
  component.
- **A value a whole subtree reads** (a theme, the signed-in member) goes in a
  context: `pp.createContext` and `pp.context`.

Server data keeps flowing in through rpcs and sockets; the store is the
page's working state, not a cache of authority.

At most 200 client components stand inside one another. The next one is not
mounted and logs `[PP-ERROR] Component <x-…> was not mounted`, because a
browser's own layout fails not far past that. Give a tree of unknown depth
(comments, folders) a depth limit, or draw it as one list of indented rows.

## A Parent Render Re-Renders Only What Changed

When a component renders, each client component it places is handed its
props again, and renders again only when one of them changed:

- Props are compared one by one, by identity (`===`). A string, number or
  boolean compares by value — `count={items.length}`,
  `active={selected === row.id}` need nothing.
- A callback prop (`on_pick={(id) => choose(id)}`) is one stable function:
  it calls the newest function its writer handed, so an arrow written on the
  tag does not re-render the child, and the child's call reads the writer's
  current state.
- An object, an array, or a function prop that is not a callback is a new
  value every time an expression builds it, and re-renders the child each
  render. Derive it with `pp.memo(() => …, [deps])`, or pass the value the
  writer's state already holds.
- A child that places children its writer wrote renders again when those
  children would render differently, and not otherwise.
- A child whose props did not change is left as it is, and so is everything
  below it.

So a state change re-renders the component that owns the state and the
children whose props it changed, and a re-render writes only the bindings
whose values changed.

## Components That Read Only Their Props

A client component whose script reads nothing of `pp` but `pp.props` — or
that has no script and reads `pp.props` in its markup — is proved so from
its source when `html!` compiles it, and the runtime mounts it with no hooks
system: no hook slots, no effect queue, no state bookkeeping, per instance.
A row
component that only shows what it is given is the common case:

```rust
use crate::rahti::client::Callback;
use crate::rahti::{Html, component, html};

#[component]
pub fn PriceRow(name: &str, price: f64, on_pick: Callback<String>) -> Html {
    html! {
        <li class="price-row">
            <span>@{name}</span>
            <span>{pp.props.price.toFixed(2)}</span>
            <button type="button" onclick={pp.props.onPick(pp.props.name)}>"Pick"</button>
        </li>
    }
}
```

A script that reads `this`, `arguments`, `eval` or any other `pp.…` gets the
full runtime. Keep display-only components free of hooks, and give state
to the component that decides something.

## When Input Edits Commit

- In a component of 100 or more elements, the render a text `oninput`
  causes commits on the next animation frame, so keystrokes within one frame
  produce one render. The focused input keeps its native value and caret
  meanwhile.
- Handlers always read committed state: a blur, and every handler other than
  the control's own value events (`input`, `change`, `blur`, a checkbox or
  radio `click`), commits pending edits before it runs, so a `submit`,
  `click` or `keydown` right after typing sees the typed value. That holds
  inside one task too — a script or test that dispatches `input` and then
  `submit` with no `await` between: renders still waiting run before the
  discrete handler does.
- On `date`, `datetime-local`, `time`, `month` and `week` inputs, an
  `oninput` handler runs on `change` and `blur`, so a half-typed date is
  never written back.
- A hidden tab runs no animation frames; a short timer runs the waiting
  render instead. A test driving a hidden browser can read state one frame
  behind; `rahti::browser` runs a visible headless page.

## Avoid Invisible and Duplicate Commits

Every setter that changes a value requests a render.

- Do not set a loading flag for a background refresh when no indicator
  changes.
- Set related state in the same synchronous turn; scheduled updates coalesce.
- Never mirror one value in two state hooks.
- Keep cursors in refs when moving them only starts work; put returned rows
  and visible metadata in state.
- `pp.memo` is for genuinely expensive derivations and for identities that
  matter. It does not make an unnecessary render free.
- Socket messages and rpc stream events render once per animation frame,
  however many arrive in it: every `onMessage` and `onStream` call runs, and
  the state they set is drawn together. A handler that needs every event
  accumulates into a `pp.ref` and publishes the buffer to state.

## Progressive loading

Fetching a batch at a time can reduce the initial payload. Appending each
batch still grows the list whose bindings run on the next render. For long
sessions, measure after several batches. If updates slow down, consider
replacing the current page or rendering just the visible rows with a small
buffer. See `application-design.md` for pagination and infinite scroll.

## Keyed Rows Are Reconciled Per Row

A `<template pp-for>` keeps each row's nodes by its `key`. A render of the
list evaluates every row's bindings, compares each value with the one the row
last showed (`Object.is`), and writes only the values that changed. Nothing
is rebuilt as markup or parsed. Then:

- a row whose key is new is made, and a row whose key is gone is removed;
- rows that changed places are moved, and the longest run of rows still in
  order stays where it is, so a swap moves two rows, not every row between
  them;
- a move keeps the row in the document where the browser has
  `Element.moveBefore`: focus, selection, running animations, a playing video
  and a component's state and effects go with it;
- a component in a row is handed its props and renders again only when one
  changed (see "A Parent Render Re-Renders Only What Changed" above);
- a row may hold components, children, refs, context providers and loops of
  its own; each row renders its inner loops for itself.

So: key every row with an id its item has, never the index. A row with no
key is matched by position, so state, focus and a component's instance stay
with the position when the list is reordered. Two rows with the same key log
`[PP-WARN] Duplicate key values detected` and are told apart by position.
Two lists in one component may share key values; each list's rows are
matched to their own loop.

Rows belong to their loop: change the state the list comes from rather than
removing or reordering its rows from other code. A row another script took
out is put back by the next render.

## Long Lists Render a Window

Because every render evaluates every row's bindings, a list's cost grows
with its length whatever changed. A few thousand simple rows stay well inside
a frame; past that, a filter keystroke or a sort costs more than a frame.
Render the rows the reader can see:

```rust
html! {
    <div class="grid" style="height: 600px; overflow-y: auto" onscroll={setTop(event.currentTarget.scrollTop)}>
        <div style={"height: " + rows.length * ROW + "px; position: relative"}>
            <template pp-for="row in visible">
                <div key={row.id} class="row" style={"position: absolute; top: " + row.at * ROW + "px"}>
                    {row.label}
                </div>
            </template>
        </div>
        <script>r##"
            const ROW = 32;
            const rows = @{rows};
            const [top, setTop] = pp.state(0);
            const visible = pp.memo(() => {
                const first = Math.max(0, Math.floor(top / ROW) - 10);
                return rows.slice(first, first + 40).map((row, i) => ({ ...row, at: first + i }));
            }, [top]);
        "##</script>
    </div>
}
```

The scroll handler sets one number; the rows rendered stay about forty
whatever the list's length, and filtering or sorting the full array is plain
JavaScript over data rather than markup. Keep the filtered and sorted array
in `pp.memo` keyed on its inputs, and window over that.

When many rows change at a high rate — a live table updated from a socket —
the cost is one render of the list per change. Give each row its own
component holding its slice in `pp.state`, subscribed to the store in
`pp.effect` (see "Splitting a Large Page" above): a tick then re-renders only
the rows whose values changed.

## Identity Decides Who Re-Renders

Props crossing a component boundary, provided context values, and effect
dependencies all compare **by identity**. An expression that builds an
array, object or function builds a new one every render:

- derive arrays and objects with `pp.memo(() => …, [deps])`;
- a callback prop needs nothing: it is one stable function that calls the
  newest one;
- a function that is not a callback prop but crosses a boundary or is a
  dependency is kept with `pp.memo(() => fn, [deps])`;
- primitives compare by value and need nothing;
- inside one component's own markup an inline object or arrow function is
  harmless — identity only matters where something compares it.

A provider's consumers re-render whenever the provided value's identity
changes, so provide a memoized value, and split unrelated values into
separate contexts when they change at different rates:

```javascript
const [theme, setTheme] = pp.state('light');
const Theme = (globalThis.Theme ??= pp.createContext({ theme: 'light', setTheme: () => {} }));
const themeValue = pp.memo(() => ({ theme, setTheme }), [theme]);
```

```rust
html! { <Theme.Provider value={themeValue}>"…"</Theme.Provider> }
```

## Diagnose the Owner Before Blaming the Runtime

| Evidence | Classification | First action |
| --- | --- | --- |
| A setter fires but the value is not rendered | Authoring | Move the value to a ref, or call the action directly |
| Typing stalls when a debounce fires | Ownership | Debounce the rpc, not a setter on a broad owner |
| Loading and result setters cause two large commits | Authoring | Drop the invisible loading commit, or isolate the indicator |
| A fast control owns a large list, provider or dialog | Boundary | Move the state into a smaller component |
| A child re-renders though its props look unchanged | Authoring | An object, array or non-callback function prop is a new identity each render — memoize it |
| Every context consumer re-renders with the provider | Authoring | The provided value is rebuilt each render — memoize it |
| Reordering a list rebuilds its rows or loses their state | Authoring | Key the rows by an id the item has, not the index |
| An unchanged component re-renders on every parent render | Possibly runtime | Capture `pp.getPerfStats()` and report it with the shape |

Measure only while profiling, around one reproduced interaction, from the
browser console, where the page's `pp` holds the profiling helpers:

```javascript
pp.enablePerf();
pp.resetPerfStats();
// reproduce the interaction, then:
console.log(pp.getPerfStats());
pp.disablePerf();
```

Compare the same interaction, data and DOM size before and after a change.
Never "fix" performance with `querySelector`, hand-added listeners,
`innerHTML` or parallel DOM state; those bypass ownership instead of
correcting it.

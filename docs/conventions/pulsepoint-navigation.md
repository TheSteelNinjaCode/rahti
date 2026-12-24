# PulsePoint Navigation

SPA navigation, scroll restoration, loading regions and `pp.redirect`.
Rahti stays the URL and response authority: the runtime fetches the next
document from the server, reads the route description in its body, and
mounts that route in place of the one on screen. Never add a second client
router.

## Links

- `pp.mount()` — which `public/js/main.js` calls — turns on navigation
  interception for every eligible same-origin link. There is nothing to opt
  into.
- A link keeps out of client navigation the way HTML already says it
  belongs to the browser: `rel="external"`, a `target` other than `_self`,
  or `download`. Links to another origin and modifier-key clicks are never
  intercepted either.

  ```rust
  html! {
      <nav>
          <a href="/reports">"Reports"</a>
          <a href="/legacy/export" rel="external">"Export (full load)"</a>
          <a href="/files/report.pdf" download>"Download"</a>
      </nav>
  }
  ```

- A link to the same path and query with a `#hash` pushes a history entry
  and scrolls the element with that id into view; nothing is fetched. The
  hash is read as an id, percent-decoded, and never as a selector: `#2024`
  and `#v1.2` find the elements with those ids. With no such id, an
  `<a name>` of that name is the target.
- A click a handler already cancelled with `event.preventDefault()` is not
  followed. The handler owns it: it can close a panel first and navigate
  with `pp.redirect(url)` when it is ready.
- A navigation fetches the next document and reads its description. The
  head is brought into step with it (see "The Document Across a
  Navigation"), the body is replaced, and the next route is mounted. A
  redirect the server answers with is followed inside the same navigation;
  a page under a different root layout is loaded with a normal browser
  navigation instead (see "Crossing Root Layouts").
- A layout the next route shares stays mounted: its state, effects, refs
  and DOM — a typed input, a scrolled pane — are kept, its effects do not
  run again, and only what it holds at `@{children}` is replaced. A layout
  is shared when the next route has it at the same place, rendered to the
  same markup, with the same components below it. The page always
  remounts, query or parameters alike: its effect cleanups run and it
  mounts fresh. A layout whose markup differs between the two pages — a
  server value that changes per request, an "active link" class written
  with `@{…}` — remounts, and so does every layout below it. A layout
  stays when a nested layout appears or goes away under it (`/` to
  `/dashboard` with its own layout, and back). A
  value that must outlive any navigation lives in the URL, on the server,
  or in a store module (see "Splitting a Large Page" in
  `pulsepoint-performance.md`).
- The runtime dispatches `pp:navigation:start`, `pp:navigation:complete` and
  `pp:navigation:error` on `document`, each with the target in
  `event.detail.url`. Application code rarely needs them.
- A response outside 2xx that is an HTML document — the application's 404
  page, an `error.rs` boundary's page — is shown in place like any other
  page: the URL is the one the reader asked for, and Back returns from it.
- A navigation that fails — a response outside 2xx that is not HTML, a
  network error, or no response within 15 seconds — dispatches
  `pp:navigation:error`, with the failure in `event.detail.error`, and then
  loads the target with a normal browser navigation.

## Reusing route templates

A versioned production document can include a plan identifier and lengths
for a fixed or mixed template. PulsePoint keeps up to eight sets of fixed
pieces in memory. It advertises up to four identifiers in `X-PP-Plans`
on navigation. A match lets the server send only the current escaped
values for that template, alongside its imports and the route description.
The browser reconstructs the template before comparing layouts or mounting.
The rest of the response still carries the document shell, metadata and
any entries that need full templates.

The identifier covers the asset version and fixed pieces. Unknown or
malformed hints get full templates. A missing browser plan or inconsistent
value count triggers a full page load. Authorization and dynamic page
logic remain server responsibilities. Routes with explicit page caching
keep self-contained descriptions. No application code sets this header.

## `pp.redirect(url)`

After mount, `pp.redirect(url)` navigates through the SPA path for a
same-origin URL and with a normal browser navigation for any other. An rpc
does not redirect: it returns data, and the script calls `pp.redirect(url)`
with what it returned.

```javascript
async function save() {
    const order = await pp.rpc("save_order", { items });
    if (order) pp.redirect("/orders/" + order.id);
}
```

`pp.redirect(url, { replace: true })` writes the next page over the history
entry the reader is on instead of adding one, so Back passes the page that
sent them on. Use it for a page that only forwards as it mounts, such as
one that checks something and moves on:

```javascript
pp.effect(() => {
    if (!draft) pp.redirect("/orders", { replace: true });
}, []);
```

A sign-in page is another: once signed in, Back should not lead to the form.

Without the option a redirect adds an entry, as a link does.

## History Entries a Page Owns

Back and Forward to an entry whose path and query are those of the document
on screen fetch nothing. The page stays mounted, its state stays, scroll is
restored from the entry, and the page's own `popstate` listeners see the
change. Only an entry of a different path or query loads a document.

That is what lets part of a page close on Back: a drawer, a sheet, a menu,
a lightbox. On Android, Back is the system button and the swipe gesture as
well as the browser's arrow, and a reader expects it to close what is open
rather than leave the page. Such a part owns one entry while it is open:

- When it opens, it pushes an entry on the same URL, keeping the existing
  state: `history.pushState({ ...history.state, myPanel: true }, "")`.
- A `popstate` that leaves that entry closes it.
- Closed any other way, it calls `history.back()` if its entry is still the
  current one, so the history the reader walks back through never holds a
  closed panel.
- A link inside it cancels the click, closes the panel, goes back off the
  entry, and follows the link with `pp.redirect(url)` once the `popstate`
  has arrived. Following it straight away leaves the entry under the next
  page, and Back from there returns to it.
- An entry left behind when the page unmounts is harmless; do not go back
  from an effect cleanup, which would undo the navigation that unmounted it.

The listener is a plain function subscribed in a `pp.effect` whose
dependencies are the values it reads, so it always sees the current `open`:

```javascript
const [open, setOpen] = pp.state(false);
const ENTRY = "filtersPanel";
const onEntry = () => !!(history.state && history.state[ENTRY]);
function show() {
    if (!onEntry()) history.pushState({ ...(history.state || {}), [ENTRY]: true }, "");
    setOpen(true);
}
function hide() {
    setOpen(false);
    if (onEntry()) history.back();
}
pp.effect(() => {
    const popped = () => {
        if (open && !onEntry()) setOpen(false);
    };
    window.addEventListener("popstate", popped);
    return () => window.removeEventListener("popstate", popped);
}, [open]);
```

## Active links in shared layouts

Read `const path = pp.pathname();` at the top of a layout or component
script. A link can bind `aria-current={path === "/docs" ? "page" : null}`.
The hook follows successful app navigations, including Back and Forward.
It returns the browser pathname without the query or fragment. Changing
only the query leaves the value unchanged. Direct calls to
`history.pushState` or `history.replaceState` do not notify the router.

## Query strings and dynamic segments

Call the hooks at the top level of the component script. They take no
arguments. A shared layout updates when a snapshot it reads changes.
A new query alone leaves the route parameters unchanged.

For `src/app/teams/[team]/[[...parts]]/page.rs` at
`/teams/red/a/b?tag=one&tag=two` the script can read both sources.

```rust
html! {
    <main>
        <h1>{team}</h1>
        <p>{folder}</p>
        <p>{tags.join(", ")}</p>
        <script>r##"
            const { team, parts } = pp.params();
            const folder = parts?.join("/") ?? "Home";
            const query = pp.searchParams();
            const tags = query.getAll("tag");
        "##</script>
    </main>
}
```

- `team` is the decoded string `"red"`. Required catch-alls such as
  `[...parts]` yield a nonempty read-only string array. An optional
  catch-all has no property at its base URL. A static page gets an empty object.
  An encoded slash stays inside its segment. Do not decode a second time.
- Page scripts know their route keys. A layout knows its enclosing segments.
  For other keys in a layout or reusable component, narrow the value with
  `typeof value === "string"` or check for an array. Run `cargo rahti check`
  for wrong names, arguments, mutations and unguarded optional values.
- `query.get("tag")` returns the first value. Missing keys give `null`,
  empty values give `""`, and `getAll` preserves repeated values in order.
  The query view supports iteration, `size`, `has`, `forEach` and `toString`.
  To edit a query, use `new URLSearchParams(query.toString())`, edit the copy,
  and navigate with a link or `pp.redirect`. Raw history writes do not notify hooks.
- Use Rust `Path` and `Query` extractors for server-side input. Validate
  values and enforce authorization on the server.

## Scroll

The runtime restores scroll itself; the browser's own restoration is off
while it navigates. It knows a scrolling pane by its `id`: give every pane
whose position matters a stable `id`, the same on every page that renders
it. A pane without one is never restored: it starts at the top when its
page is rendered again, and one in a layout that stays keeps the position it
has.

- Every history entry saves the window's scroll position and that of each
  pane with an `id` the reader scrolled.
- A link, a `pp.redirect` or any other push starts the window at the top.
  A pane keeps its position while the layout file that writes it stays in
  the route: a sidebar in a section layout keeps its place across the pages
  of that section, and so does a pane written by a layout both routes share
  from the root down. A pane written by the page, or by a layout the next
  route does not have, starts at the top by default.
- A page that rebuilds a sidebar can keep its scroll on push. Write
  `<nav id="dashboard-menu" data-preserve-scroll="true">` on both pages.
  The id must match and both panes must opt in. This preserves both axes
  without persisting state in storage. A full document load starts fresh.
- Back and Forward put the window and every saved pane back where the entry
  left them.
- A link to a `#hash`, and a navigation whose URL carries one, scroll the
  element with that id into view.
- Saved scroll positions live in the history entry's state object. Always
  spread `history.state` when writing state with `pushState` or
  `replaceState`; a fresh object drops them.

```rust
pub fn layout(children: Html) -> Html {
    html! {
        <div class="docs">
            <nav id="docs-sidebar" class="overflow-y-auto">"…"</nav>
            <main>@{children}</main>
        </div>
    }
}
```

Here `#docs-sidebar` keeps its scroll position on every navigation between
the pages this layout wraps, and starts at the top when the reader arrives
from a route this layout is not part of.

## The Document Across a Navigation

A navigation keeps the window, `<html>` and everything a module script put
on the window. The runtime brings the rest into step with the next
document:

- `<title>`;
- every `<meta>` except the charset, and every `<link>` that loads nothing
  — canonical, alternate, icon: each the next page has that this one lacks
  is added, each the next page lacks is removed, and one both have stays;
- `lang` and `dir` on `<html>`;
- `<body>`'s attributes, `style` excepted.

Stylesheets, preloads and scripts in `<head>` stay as they are: what has
run or applied cannot be taken back. A stylesheet or module that only some
pages need goes in the root layout, or is loaded with `import()` from an
effect.

## Loading Regions

While a navigation is in flight the runtime shows the markup of the
application's `loading.rs` that covers the path being opened — the deepest
folder whose path it falls under. It stands where the page is: the layouts
around it stay on screen, and every component on the page is unmounted when
it appears. The response replaces it when it arrives; a response that
arrives first means it is never shown. Where the browser has view
transitions, the swap to the loading markup is one.

A loading region is shown as written: HTML and styles, with nothing to run.
Nothing is marked in a layout for it. Where a `loading.rs` goes, what it may
contain and which file covers which path are in "Loading Regions" in
`routing.md`.

An application with no `loading.rs` lists none. A navigation then leaves the
current page on screen, unchanged, until the response arrives. The same
holds when no loading region covers the path being opened.

A navigation that starts while another is on its way takes its place. The
earlier request is aborted, and its answer, should it still come, adds no
history entry and mounts no page. That holds for a second link, a
`pp.redirect`, and Back or Forward alike.

A wait inside a page — an rpc, a submit, a filter, an upload — is the owning
component's state, a pending flag in `pp.state`, never a loading region.

## Crossing Root Layouts

An application with more than one root layout has documents with different
`<head>` contents — different stylesheets, different scripts — and mounting
one shell's route under the other's head would leave the page running the
wrong one.

The runtime compares the first route file of the next page's description —
its root layout — with the root layout of the route on screen. When they
differ, it abandons the SPA path and loads the target with a normal browser
navigation, its own head and scripts with it. Equal root layouts navigate in
place as usual. Nothing is written by hand for this; see "Root Layouts" in
`routing.md` for how a second root layout is declared.

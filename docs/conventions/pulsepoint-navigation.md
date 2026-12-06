# PulsePoint Navigation

SPA navigation, scroll restoration, loading regions and `pp.redirect`.
Rahti stays the URL and response authority: PulsePoint fetches the next
document from the server and replaces the page's body with it. Never add a
second client router.

## Links

- `pp.mount()` — which `public/js/main.js` calls — turns on navigation
  interception for every eligible same-origin link. There is nothing to opt
  into.
- `<a pp-spa="false">` makes that one link a normal browser navigation.
- External links, downloads, `target="_blank"` and modifier-key clicks are
  never intercepted.
- A click a handler already cancelled with `event.preventDefault()` is not
  followed. The handler owns it: it can close a panel first and navigate
  with `pp.redirect(url)` when it is ready.
- A navigation fetches the next document, replaces the whole `<body>` with
  the new one, and updates the title and the history entry. The window and
  everything a module script put on it stay. A redirect the server answers
  with is followed inside the same navigation; a response from a different
  root layout is loaded with a normal browser navigation instead.
- Every component on the page is unmounted — effect cleanups run — and the
  new document's components mount fresh. Component state does not carry
  across a navigation, including the state of a component in a layout both
  pages share. A value that must outlive a navigation lives in the URL, on
  the server, or in a store module (see "Splitting a Large Page" in
  `pulsepoint-performance.md`).
- The runtime dispatches `pp:navigation:start`, `pp:navigation:complete` and
  `pp:navigation:error` on `document`, each with the target in
  `event.detail.url`. `public/js/main.js` listens for
  `pp:navigation:complete` to carry the page's managed `<head>` metadata
  across; application code rarely needs these events.
- A response outside 2xx that is an HTML document — the application's 404
  page, an `error.rs` boundary's page — is shown in place like any other
  page: the URL is the one the reader asked for, and Back returns from it.
- A navigation that fails — a response outside 2xx that is not HTML, a
  network error, or no response within 15 seconds — dispatches
  `pp:navigation:error`, with the failure in `event.detail.error`, and then
  loads the target with a normal browser navigation.

## `pp.redirect(url)`

After mount, `pp.redirect(url)` navigates through the SPA path for a
same-origin URL and with a normal browser navigation for any other. An rpc
does not redirect: it returns data, and the script calls `pp.redirect(url)`
with what it returned.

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

The listener is a long-lived one, so
it is installed in a `pp.effect` and reads state through `pp.event`:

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
const popped = pp.event(() => {
    if (open && !onEntry()) setOpen(false);
});
pp.effect(() => {
    window.addEventListener("popstate", popped);
    return () => window.removeEventListener("popstate", popped);
}, []);
```

## Scroll

- Every history entry saves its scroll positions; Back and Forward restore
  the saved state rather than the live one.
- A push navigation resets the window to the top.
- A scrollable container that is not marked keeps its position across child
  navigations, so a shared sidebar or navigation rail stays put.
- `pp-reset-scroll="true"` on a container resets it on every navigation,
  Back and Forward included — put it on a section layout's main content
  pane. While a document holds such a container, Back and Forward do not
  restore the window's own scroll position either: the window returns to the
  top.
- `pp-scroll-key="name"` gives a container a stable restoration identity when
  it has no stable `id` or its classes change between routes.
- `<body pp-reset-scroll="true">` resets the window and every scrollable
  element on navigation.
- Saved scroll positions live in the history entry's state object. Always
  spread `history.state` when writing state with `pushState` or
  `replaceState`; a fresh object drops them.
- Back or Forward to an entry the page pushed itself also resets every
  `pp-reset-scroll="true"` container, so keep a panel that owns a history
  entry out of such a pane.

A navigation replaces `<body>`, `<title>` and the managed metadata. Nothing
else in `<head>` changes and no `<script>` tag in the incoming body runs, so
a stylesheet or module that only some pages need goes in the root layout or
is loaded with `import()` from an effect. `<body>`'s attributes are replaced
with the new document's, `style` excepted.

## Loading Regions

While a navigation is in flight the runtime replaces the first element in the
document marked `pp-loading-content="true"` — or the whole `<body>` when
nothing is marked — with the markup of the nearest loading region, then
restores it from the response. Everything outside that element stays on
screen as it is, state included, until the response replaces the body. Marking a section layout's content pane rather
than a root layout's `@{children}` keeps the chrome around it on screen for the wait.
The regions come from the application's `loading.rs` files; Rahti renders
them once and writes them into every document inside a hidden container, so
nothing is authored by hand beyond `pp-loading-content` and the optional
`pp-loading-transition` timing.

The region is chosen from the path in the address bar when the navigation
starts. For a link or `pp.redirect` that is the page being left; for Back and
Forward the browser has already moved the address, so it is the entry being
returned to. The request starts at once, and the marked element starts
fading out with it, over `fadeOut` (250 ms by default). The loading markup
replaces it only if the response has not arrived by then, so a fast response
never shows the region.
Ownership, the literal-path walk, the
build-time refusal of a region under a dynamic segment, and the transition
JSON are all in "Loading Regions" in `routing.md`.

An application with no `loading.rs` writes no container. A navigation then
leaves the current page on screen, unchanged, until the response arrives and
replaces the body. The same holds when no loading region covers the path
the region is chosen from.

A wait inside a page — an rpc, a submit, a filter, an upload — is the owning
component's state (`pp.state`, or `pp.transition()`), never a loading region.

## Crossing Root Layouts

A body swap only makes sense while the document stays the same. When an
application has more than one root layout, the two shells have different
`<head>` contents — different stylesheets, different scripts, possibly a
different runtime setup — and swapping one body into the other would leave
the page running the wrong shell.

PulsePoint therefore compares the `X-PP-Root-Layout` header of the navigation
response with the `<meta name="pp-root-layout">` of the current document. When
both are present and they differ, it abandons the SPA path and sets
`window.location.href` to the target, which is an ordinary full load. Equal
values navigate in place as usual.

Rahti sends both halves for every page a root layout wraps, including the root
404, so nothing has to be written by hand. See "Root Layouts" in `routing.md`
for how the identity is derived and how a second root layout is declared.

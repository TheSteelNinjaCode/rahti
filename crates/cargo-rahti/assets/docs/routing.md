# Routing Conventions

## Filesystem Router

The configured `app.dir` is `src/app`. Directory segments become URL segments.
Only known convention filenames participate.

`cargo rahti generate page /notes [--rpc save_note]` writes a `page.rs` at a
route with a test of it, and with `--rpc` an `#[rpc]` the page's form calls;
see `configuration-and-tooling.md`.

| File | Required export | Behavior |
| --- | --- | --- |
| `page.rs` | `pub async fn page(...)` | Server-rendered page |
| `layout.rs` | `pub fn layout(children: Html) -> Html` | Wraps descendant pages |
| `error.rs` | `pub fn error(error: ErrorInfo) -> Html` | Nearest descendant failure boundary |
| `loading.rs` | `pub fn loading() -> Html` | Markup shown while a navigation is in flight |
| root `not-found.rs` | `pub async fn not_found() -> Html` | Static/public fallback 404 body |
| `route.rs` | one or more HTTP method functions | Unwrapped endpoint |

### When a Required Function Does Not Fit

The generated `src/routes.rs` calls these functions, and the build checks
each against the file that declares it, so the error names that file and
never asks for an edit to the generated router.

A function that is missing, private, or `async` where the router does not
await it (or the reverse) stops the build before the compiler runs:

```text
rahti[RAHTI_PAGE_FORM]: src/app/notes/page.rs declares `fn page() -> Html`, which the generated router cannot call: it is private, and the generated router is another module.
  Write it as `pub async fn page() -> Html`.
```

A `page` or a `route.rs` method whose parameters or return type the router
cannot serve is a compile error on the line of `src/routes.rs` that names
the file:

```text
error[E0277]: this `page` function cannot serve its route
   |
   |     ::rahti::convention::page("src/app/notes/[id]/page.rs", p_notes_id::page),
   |                                                             ^^^^^^^^^^^^^^^^ the `page` of the file named on this line
```

Fix the function in that file:

- a page returns `Html`, `Page<Html>`, or a `rahti::Result` of either; a
  `route.rs` method returns a response such as a `String`, `Json<T>`,
  `(StatusCode, Json<T>)`, or a `rahti::Result` of one;
- each parameter is an extractor: `Path(id): Path<i32>` for a `[id]`
  segment, `Query(filter): Query<Filter>`, and in a `route.rs`
  `Json(input): Json<Input>` last. A plain `id: i32` is not one;
- everything held across an `.await` is `Send`: no `Rc`, `RefCell` borrow or
  lock guard.

A layout, an error boundary and a loading region are plain function
pointers, so a wrong parameter there is the compiler's `mismatched types`
with the signature of the table above as what was expected.

A page, layout, or the root `not-found.rs` may also export
`pub fn metadata() -> Metadata`. Metadata follows the same layout chain and
is documented in `metadata-and-seo.md`.

A dynamic page may also export `pub async fn static_paths()` to name the
concrete URLs rendered by `cargo rahti build --static`. Static pages are
included automatically. The provider and exporter contract are documented in
`static-generation.md`.

When localization is configured, a root dynamic segment named `[locale]` or
`[lang]` has framework meaning: only configured locales match, and its value
selects the request's Fluent catalog. Other dynamic names remain ordinary path
parameters. See `localization.md`.

A public, deterministic page may export `pub fn cache() -> PageCache` to
cache its complete HTML response. This is opt-in, anonymous-only, and separate
from static generation. TTL, tags, bypass rules, and path/tag revalidation are
documented in `caching.md`.

A page may return `Html`, any compatible Axum response, or `rahti::Result`
when fallible. Its parameters may use normal Axum extractors:

```rust
pub async fn page(Path(id): Path<String>) -> Result {
    // ...
}
```

`route.rs` method names recognized by the build are `get`, `post`, `put`,
`patch`, `delete`, `head`, and `options`. API handlers do not inherit layouts
or page error boundaries.

The build finds those functions by text and routes only the `pub` ones: write
each handler as `pub async fn get(`. A private function with one of the seven
names is a helper and is not routed. A `route.rs` with no `pub` handler is a
build error, and the error says so when the file has only a private one.

A route segment must choose one public role. Defining both `page.rs` and
`route.rs` in the same directory is a build error: keep `page.rs` for UI or
`route.rs` for an API, or move one into a different segment.

Two files that resolve to the same URL are a build error as well: `page.rs`
beside `(marketing)/page.rs`, or an optional catch-all beside a page at its
parent path.

An API-only segment can use normal Axum extractors and responses:

```rust
use axum::{Json, http::StatusCode};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub struct Message {
    id: u64,
    text: String,
}

#[derive(Deserialize)]
pub struct CreateMessage {
    text: String,
}

pub async fn get() -> Json<Vec<Message>> {
    Json(vec![Message {
        id: 1,
        text: "Hello from route.rs".to_string(),
    }])
}

pub async fn post(Json(input): Json<CreateMessage>) -> (StatusCode, Json<Message>) {
    (
        StatusCode::CREATED,
        Json(Message {
            id: 2,
            text: input.text,
        }),
    )
}
```

Placed at `src/app/api/notes/route.rs`, these functions answer
`GET /api/notes` and `POST /api/notes`.

With the server running, call them with:

```text
curl http://127.0.0.1:3000/api/notes
curl -X POST http://127.0.0.1:3000/api/notes \
  -H "content-type: application/json" \
  -d "{\"text\":\"Hello Rahti\"}"
```

## Segment Syntax

| Directory | URL behavior |
| --- | --- |
| `users` | literal `/users` |
| `[id]` | dynamic `/{id}` |
| `[...slug]` | required catch-all `/{*slug}` |
| `[[...slug]]` | optional catch-all: base URL and `/{*slug}` |
| `(marketing)` | route group; adds no URL segment |
| `_lib` | private; ignored recursively by the router |

Examples:

```text
src/app/page.rs                         -> /
src/app/orders/[id]/page.rs             -> /orders/{id}
src/app/files/[...path]/page.rs         -> /files/{*path}
src/app/guide/[[...slug]]/page.rs       -> /guide and /guide/{*slug}
src/app/(marketing)/pricing/page.rs     -> /pricing
```

Optional catch-all pages are registered for two shapes. A handler that must
serve both cannot require an extractor that is absent on the base URL. Take
the parameter as `Option<Path<String>>`, which is `None` on the base URL:

```rust
pub async fn page(slug: Option<Path<String>>) -> Html {
    let slug = slug.map(|Path(slug)| slug).unwrap_or_default();
    html! { <p>@{slug}</p> }
}
```

## Query Strings

A query string is not part of routing. Segments select the handler; `?a=1&b=2`
reaches it as request data, and no directory name or route registration
corresponds to it. A page reads it with the `Query` extractor, exactly as it
reads a dynamic segment with `Path`. A page may take several extractors —
each one reads the same request:

```rust
use axum::extract::{Query, RawQuery};
use serde::Deserialize;

use crate::rahti::{Html, html};

#[derive(Deserialize)]
pub struct Params {
    id: Option<u64>,
    name: Option<String>,
}

pub async fn page(
    Query(params): Query<Params>,
    Query(pairs): Query<Vec<(String, String)>>,
    RawQuery(raw): RawQuery,
) -> Html {
    // `params` is the typed view, `pairs` every pair, `raw` the unparsed text.
    html! { <p>@{format!("{:?}", params.id)}</p> }
}
```

Choose the target type by what the page needs:

| Target | Reads |
| --- | --- |
| a `Deserialize` struct | named parameters, typed |
| `Vec<(String, String)>` | every pair in URL order, repeats preserved |
| `HashMap<String, String>` | every name once — a repeated name keeps the last |
| `RawQuery` | the unparsed string, or `None` when there is no `?` |

`Query` deserialization failure is an extractor rejection, not a page error.
It returns a bare `400` with a plain-text body **before** the page body runs,
so no layout wraps it and the nearest `error.rs` never sees it. Two cases
produce one:

- a field the query string does not supply at all, unless the field is
  `Option`;
- a value that does not parse into the field's type — `Option` does not help
  here. `Option<u64>` tolerates a *missing* `id`; it still rejects `?id=abc`.

So `Option` states that a parameter is optional, and nothing more. When a bad
value deserves a rendered page instead of a bare 400, take the parameter as a
`String`, parse it in the body, and return `rahti::Result` so `?` reaches the
error boundary:

```rust
use axum::extract::Query;
use axum::http::StatusCode;
use serde::Deserialize;

use crate::rahti::{Error, Result, html};

#[derive(Deserialize)]
pub struct Params {
    id: String,
}

pub async fn page(Query(params): Query<Params>) -> Result {
    let id: u64 = params.id.parse().map_err(|_| {
        Error::new(StatusCode::BAD_REQUEST, format!("`{}` is not an id", params.id))
    })?;

    Ok(html! { <p>@{id}</p> })
}
```

The same applies to a `route.rs` endpoint, which takes `Query` the same way.

## Layouts

Layouts inherit by directory ancestry, including route groups. The descendant
page renders first, then its result climbs from the deepest layout to the root.
`@{children}` places the `children: Html`.

Only responses marked as Rahti page bodies are wrapped. JSON, redirects,
static assets, API routes, and RPC responses remain untouched. A response is
a page body when it is built from `rahti::Html` — returned directly, inside
`rahti::Result`, through `Page::new`, or in a `(StatusCode, Html)` tuple. A
page that returns a `String` or `axum::response::Html` is served as it is,
with no layout, metadata or error boundary.

`layout`, `error` and `loading` are synchronous functions that take exactly
the argument their file convention names: no `async` and no extractors. Read
request state inside them through `rahti::auth::session()` or
`rahti::i18n::locale()`.

A page body larger than 8 MiB is not wrapped: the response is a 500 that
says the body is too large for its layout.

The root layout owns the complete HTML document, stylesheet, runtime entry,
and the hydration cloak. Place the page with `@{children}`:

```rust
<body>
    @{children}
</body>
```

Rahti supplies the reactive boundary itself. A block whose single parent
element is `<html>` is a document, and `html!` does not stamp `pp-component`
on the document element — that would make PulsePoint treat the whole document,
`<head>` included, as a component to re-render. It writes the marker around
`@{children}` instead, in one of two forms decided as each page renders.

A page with client code — a `<script>`, a `{…}` binding or handler, a
`pp-for` loop, or children another block owns — is served inside a deferred
template, so the browser never meets a
`{…}` in a URL, an SVG attribute or a table before PulsePoint renders it:

```html
<body><template pp-component="layout_74cbcab0"><!-- the page --></template></body>
```

A page with none of these is served as it is, inside the same layout-invisible
element PulsePoint makes of that template, and reads without JavaScript —
for a crawler, a reader that runs no script, and the first paint:

```html
<body><pp-fragment style="display:contents" pp-component="layout_74cbcab0" pp-static><!-- the page --></pp-fragment></body>
```

`pp-static` tells PulsePoint the page holds no client code: it keeps the
markup as served and never compiles it.

The hydration cloak on `<body>` is lifted for a browser that runs no script by
a `<noscript>` style Rahti adds to every document's `<head>`. Braces inside a
`<style>` body are CSS and leave a page static. A brace a page shows as text —
a value's, or one written `"&#123;"` — leaves it static too, so text a user
wrote never decides whether a public page reads without JavaScript.

The name is the one derived from the layout's path, the same name the manifest
reports and the `X-PP-Root-Layout` header sends. Nothing is written by hand and
nothing has to be kept in step.

The injection anchors on `@{children}` and on nothing else. A root layout
that renders its children any other way — through a helper, or
`@{Html::concat([children])}` — would serve the same markup with no boundary
in it: the page renders, and client navigation breaks with nothing looking
wrong. So the build refuses a root layout whose `html!` contains no
`@{children}`: `app/layout.rs`, a layout declaring `ROOT_LAYOUT`, and the
outermost layout above any page when there is no `app/layout.rs`.

A layout that needs the boundary somewhere else — around its own reactive
chrome rather than only the page — writes a `pp-component` itself. That is the
ordinary override: an author-written marker anywhere in the block turns the
injection off, and the build then reports the written name.

## Root Layouts

The outermost layout applying to a page is its *root layout*: the one that
renders `<!DOCTYPE html>`, `<html>`, `<head>`, and `<body>`. With only
`src/app/layout.rs` present, every page shares it.

An application may have more than one. Two shapes are supported:

1. No `src/app/layout.rs`, and a `layout.rs` in each top-level route group.
   The outermost layout of each group is that group's root. This is the
   Next.js arrangement.
2. `src/app/layout.rs` present, and a deeper `layout.rs` that declares itself
   a document root:

   ```rust
   pub const ROOT_LAYOUT: bool = true;

   pub fn layout(children: Html) -> Html {
       html! {
           <!DOCTYPE html>
           <html lang="en">
               <body>@{children}</body>
           </html>
       }
   }
   ```

   The declaration ends layout inheritance at that file: no layout above it
   is applied to the pages below it. Without it, `app/layout.rs` would wrap a
   second `<html>` around the first.

The marker must be written on a line of its own, exactly as above; the build
text-scans for it. A layout that declares it must render a complete document.

`@{children}` may be written between a component's tags, for a provider
that wraps every page:

```rust,ignore
<body><Toasts>@{children}</Toasts></body>
```

The boundary is then wherever that component places its children, and the
page's values are escaped for it exactly as they are when `@{children}` is
written directly.

Each root layout has an identity — the `pp-component` name the build derives
from its path, or the one written by hand in its markup. Besides the boundary
around `@{children}`, Rahti sends it two ways on every page that layout wraps:

- the `X-PP-Root-Layout` response header;
- `<meta name="pp-root-layout" content="...">`, injected into the `<head>`.

This is what makes cross-shell navigation a full browser load rather than a
body swap; see `pulsepoint-navigation.md`. A root layout that writes the meta tag itself
keeps its own value, and is then responsible for keeping it in step with the
header.

The manifest reports `"root": true` for every layout that owns a document.

Constraints:

- Once an application has more than one root layout, every page needs one. A
  page outside them all is a build error: it would have no document of its
  own, and navigating to it would swap its markup into whichever shell was on
  screen. An application with a single root layout is not held to this — a
  page deliberately left outside it is a fragment.
- The root `not-found.rs` is rendered with the layouts at the app root. If
  there is no `src/app/layout.rs`, it renders unwrapped, and exporting
  `metadata()` from it is a build error; keep one when a 404 needs a document.

## Error Boundaries

A page returning `Err(Error)` or panicking is converted into a response the
nearest ancestor `error.rs` can render. The boundary receives:

- `error.code()` - numeric status;
- `error.reason()` - canonical status text;
- `error.message()` - client-safe detail;
- `error.request_id()` - optional production correlation reference.

The error UI replaces the failed subtree. Layouts below the selected boundary
are skipped; layouts above it still wrap the rendered error, and a `layout.rs`
in the same directory as the `error.rs` counts as above it. The root layout
always wraps it, even when that layout sits below the boundary. RPC failures do
not pass through page error boundaries; they remain JSON errors for
`pp.rpc(...)`.

A page response with a 5xx status that did not come from `Error` is rendered
by the boundary too, with the status text as its message. A 4xx response
built without `Error` passes through unchanged.

Use:

```rust
return Err(Error::new(StatusCode::BAD_REQUEST, "explanation"));
```

or let a standard error cross `?`; standard errors convert to an internal
Rahti error. Internal diagnostics and panic messages are visible in development
and server telemetry but redacted from production clients. An error with no
page boundary becomes an `application/problem+json` response. Constructor
selection, RPC behavior, cache policy, and production redaction are documented
in `error-handling.md`.

## Loading Regions

A page is rendered on the server and arrives complete, so there is nothing to
suspend on. The wait a `loading.rs` covers is the *navigation*: the moment
between a link being clicked and the response coming back. It is therefore a
browser concern, and the server's whole job is to put the markup somewhere the
runtime can reach.

`loading()` takes no arguments and no request. Rahti renders every one of them
once at startup and writes the results into every document it serves, inside a
hidden container the runtime knows the id of. Nothing is rendered per request,
and a page never waits on a loading region.

Two pieces are needed:

```rust
// src/app/dashboard/layout.rs — the region a loading file replaces. The
// marker wraps only the content pane, so the header stays on screen while
// the swap is in flight.
pub fn layout(children: Html) -> Html {
    html! {
        <div>
            <header>"Dashboard"</header>
            <main>
                <div pp-loading-content="true">
                    @{children}
                </div>
            </main>
        </div>
    }
}
```

```rust
// src/app/dashboard/loading.rs — what shows there while the fetch is out.
use crate::rahti::{Html, html};

pub fn loading() -> Html {
    html! {
        <div class="spinner">"Loading…"</div>
    }
}
```

The runtime swaps the **first** `pp-loading-content="true"` element in the
document, so write the marker in the deepest layout that wraps exactly what
the swap should replace. In a root layout it replaces the whole page; in a
section layout it replaces only that layout's content pane, which is how a
dashboard keeps its chrome during the wait. That firstness is also a trap: a
root layout that writes the marker around its whole `@{children}` is earlier in
document order and takes the swap away from every layout below it, so leave
the root layout unmarked when any section scopes its own. Without any marker
the runtime falls back to swapping the whole `<body>`.

### Which Region Shows

The browser chooses. At the start of a navigation it takes the path in the
address bar and walks it up one segment at a time, taking the first region it
finds — so `/reports/monthly` tries `/reports/monthly`, then `/reports`, then
`/`.

For a link or `pp.redirect`, the path in the address bar at that moment is the
page being **left**, not the one being loaded: history is updated after the
response arrives. Back and Forward are the exception — the browser moves the
address before the navigation starts, so the region is chosen from the entry
being returned to. A link from
`/` to `/reports` therefore shows `src/app/loading.rs`, and a link from
`/reports` to anywhere shows `src/app/reports/loading.rs`. In practice this
means a region belongs to the section a reader is navigating *within*, and a
root `src/app/loading.rs` is what covers arrivals from elsewhere.

A region covers every URL below it, including URLs that do not exist yet and
dynamic segments below a static ancestor. There is no chain and no nesting:
exactly one region is used, and layouts have no say in which.

Because the walk is over literal path segments, a `loading.rs` under a dynamic
segment is a build error — `/customers/{id}` is a string no browser is ever
on, so the file would ship and never once match. Put it on a static ancestor,
which covers the dynamic children anyway. Route groups are fine: they
contribute no URL segment, so `(marketing)/loading.rs` covers `/`. Two
`loading.rs` files that cover the same path — that one beside
`src/app/loading.rs` — are a build error.

### Transition Timing

The request for the next page starts when the navigation does. Beside it, the
runtime fades the content region out over `fadeOut`, swaps the loading markup
in, and fades it back over `fadeIn`. Both default to 250ms. When the response
arrives the transition stops wherever it is and the page is swapped at full
opacity, so a response faster than `fadeOut` never shows the loading markup.
To change the times, put `pp-loading-transition` on an element inside the
loading markup, holding JSON with `fadeIn` and `fadeOut` — a number of
milliseconds, or a string with a `ms`, `s` or `m` suffix.

JSON is braces, and braces in an authored attribute are a PulsePoint
expression, so send it as a server value:

```rust
const TRANSITION: &str = r#"{"fadeIn":"120ms","fadeOut":"120ms"}"#;

pub fn loading() -> Html {
    html! {
        <div pp-loading-transition=@{TRANSITION}>"Loading…"</div>
    }
}
```

An app with no `loading.rs` writes no container. A navigation then leaves the
current page on screen, unchanged, until the response arrives and replaces the
body. The same holds when no loading region covers the path the region is
chosen from.

## Not Found and Static Fallback

Explicit routes are matched first. Unclaimed paths fall through to the
configured public directory. If no public file exists, the root
`not-found.rs` is rendered with HTTP 404 and wrapped by the root layout.
Only the root `not-found.rs` is routed; a nested one is ignored.

## Generated Router

`rahti-build` groups pages sharing the same layout/error chain into Axum
subrouters. It adds page RPC POST routes, component RPC fallback, upload body
limits, static fallback, CSRF, dev routes, revalidation, and the configured
application request pipeline.

`/health` and `/ready` are framework-owned production probes. They are merged
outside application route groups and the application request pipeline; an
application convention file resolving to either exact URL is a build error.
With MCP enabled, `/mcp` and `/.well-known/mcp.json` are reserved the same
way, and with A2A enabled so are `/a2a` and `/.well-known/agent-card.json`.

It also installs the auth guard around every group, the RPC router and the
root `not-found.rs`, outside the application request pipeline — but not over
the static fallback, so `public/` is served without a session. When
localization is configured, the locale layer is the outermost layer of each group and sits outside the auth
guard. Which routes that guard protects is not a property of the
file tree: it is the policy `initialize_application` installs in
`src/lib.rs`. See
`authentication.md`.

Never modify `src/routes.rs`. Change the convention files or build generator
and rebuild.

Application middleware runs only around matched pages, APIs, and RPCs, after
the auth/session guard and before page or RPC execution. Static files, the 404
fallback, and framework-owned endpoints do not enter it. Its precise order,
short-circuit behavior, and configuration contract are documented in
`request-pipeline.md`.

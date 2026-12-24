# Routing Conventions

## Filesystem Router

The configured `app.dir` is `src/app`. Directory segments become URL segments.
Only known convention filenames participate.

`cargo rahti generate page /notes [--rpc save_note]` writes a `page.rs` at a
route with a test of it, and with `--rpc` an `#[rpc]` the page's form calls;
see `configuration-and-tooling.md`.

| File | Required export | Behavior |
| --- | --- | --- |
| `page.rs` | `pub async fn page(...)` | The page, its template written per request |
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
await it (or the reverse) stops the build before the compiler runs, with
`RAHTI_PAGE_FORM` for a `page` and `RAHTI_CONVENTION_FUNCTION` for `layout`,
`error`, `loading` (called) or `not_found` (awaited):

```text
rahti[RAHTI_PAGE_FORM]: src/app/notes/page.rs declares `fn page() -> Html`, which the generated router cannot call: it is private, and the generated router is another module.
  Write it as `pub async fn page() -> Html`.
```

A `page` or a `route.rs` method whose parameters or return type the router
cannot serve is a compile error on the line of `src/routes.rs` that names
the file, with the note `cargo rahti explain RAHTI_PAGE_FORM` or, for a
`route.rs` method (`get`, `post`, `put`, `patch`, `delete`),
`RAHTI_ROUTE_FORM`:

```text
error[E0277]: this `page` function cannot serve its route
   |
   |     ::rahti::convention::page("src/app/notes/[id]/page.rs", p_notes_id::page),
   |                                                             ^^^^^^^^^^^^^^^^ the `page` of the file named on this line
```

Fix the function in that file:

- a page returns `Html`, `Page<Html>`, `Redirect`, a `Response`, or a
  `rahti::Result` of one; a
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

A page that renders in one case and redirects in another, or that sets a
header, returns `axum::response::Response`:

```rust
use axum::response::{IntoResponse, Redirect, Response};

pub async fn page(Path(slug): Path<String>) -> Result<Response> {
    let post = posts::find(&slug).await?;
    if post.slug != slug {
        return Ok(Redirect::permanent(&format!("/posts/{}", post.slug)).into_response());
    }

    let content = html! { <h1>@{post.title}</h1> };
    let link = format!("</feeds/{}>; rel=\"alternate\"", post.id);
    Ok(([(header::LINK, link)], content).into_response())
}
```

What is built from `Html` keeps its layouts, metadata and error boundary; see
"Layouts".

`route.rs` method names recognized by the build are `get`, `post`, `put`,
`patch`, `delete`, `head`, and `options`. API handlers do not inherit layouts
or page error boundaries. A method the file does not export is answered 405,
with the ones it does in `Allow`.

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
a page body when it is built from `rahti::Html`: returned directly, inside
`rahti::Result`, through `Page::new`, in a tuple such as `(StatusCode, Html)`
or `([(name, value)], Html)`, or turned into a `Response` with
`.into_response()`. A page that returns a `String` or `axum::response::Html`
is served as it is, with no layout, metadata or error boundary; write data in
a `route.rs`.

`layout`, `error` and `loading` are synchronous functions that take exactly
the argument their file convention names: no `async` and no extractors. Read
request state inside them through `rahti::auth::session()` or
`rahti::i18n::locale()`.

A page body larger than 8 MiB is not wrapped: the response is a 500 that
says the body is too large for its layout.

Every layout places its page with `@{children}`, once. A layout is not
given its page as markup: Rust renders it with the place its page goes, and
the template below it — the next layout or the page — travels beside it as
the next file of the route. Each file is mounted inside a tag of its own,
which has a box: see "A Component's Tag Has a Box" in
`rendering-and-components.md` before laying a page out as a flex or grid item.
The runtime mounts the route in the browser,
each file's template where the one above it wrote `@{children}`:

```rust
// src/app/dashboard/layout.rs
pub fn layout(children: Html) -> Html {
    html! {
        <div class="dashboard">
            <header>"Dashboard"</header>
            <main>@{children}</main>
        </div>
    }
}
```

Each route file — every layout, the page, an `error.rs` page — runs per
request on the server, so it reads anything Rust can, and its `@{…}`
values are worked out for that request. In the browser a layout the next
page shares, rendered to the same markup, stays mounted with its state,
and the page remounts (see `pulsepoint-navigation.md`). A layout that marks
the current link reads `location` in its script rather than writing it
with `@{…}`, so its markup is the same on every page.

The root layout owns the complete HTML document: `<!DOCTYPE html>`,
`<html>`, its `<head>` with the stylesheet and the runtime entry, and
`<body>`. Place the page with `@{children}`:

```rust
<body>
    @{children}
</body>
```

The build refuses a root layout whose `html!` has no `@{children}`, with its
file and line (`RAHTI_ROOT_LAYOUT_CHILDREN`) —
`app/layout.rs`, a layout declaring `ROOT_LAYOUT`, and the outermost layout
above any page when there is no `app/layout.rs` — because a page rendered
any other way, through a helper or `@{Html::concat([children])}`, has no
place to mount and shows nothing below the layout.

## Root Layouts

The outermost layout applying to a page is its *root layout*: the one that
renders `<!DOCTYPE html>`, `<html>`, `<head>`, and `<body>`. With only
`src/app/layout.rs` present, every page shares it.

Its document is served in two parts:

- `<head>` is served as the root layout wrote it, with the resolved
  metadata tags (see `metadata-and-seo.md`) and the module preloads Rahti
  adds. The open and close of `<body>`, its attributes included, are served
  as written too.
- `<body>` holds two things, both written by Rahti from the route's
  templates, root layout first and the page last:
  - the route's browser-safe server-rendered HTML, between `<!--pp-ssr-->`
    and `<!--/pp-ssr-->`. A fetch made by client navigation carries none;
  - the route's description, one `<script type="application/json" pp-app>`:
    each route file's template, the definitions of the client components
    they place, and the application's loading markup.

  What the root layout wrote inside `<body>` is the first template of both.

```html
<!DOCTYPE html>
<html lang="en">
    <head>
        <meta charset="UTF-8" />
        <title>Reports | Acme</title>
        <link href="…" rel="stylesheet" />
        <script type="module" src="…"></script>
    </head>
    <body class="app"><!--pp-ssr--><main>…</main><!--/pp-ssr--><script type="application/json" pp-app>{"components":{…},"route":[{"component":"src/app/layout.rs"},{"component":"src/app/reports/page.rs"}]}</script></body>
</html>
```

The browser paints the server-rendered HTML at once. The runtime that
`public/js/main.js` mounts reads the description, takes over the elements
that match it and builds the rest; bindings, lists, handlers and rpcs run
from then on. The page's stylesheet holds
`:not(:defined) { visibility: hidden; }`, so a client component is shown
once the runtime has defined it and never unrendered.

An application may have more than one root layout. Two shapes are
supported:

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

The page is then mounted wherever that component places its children.

Two root layouts are two documents. The runtime tells them apart by the
first route file of the next page's description: a navigation into a page
whose root layout differs from the one on screen is a full browser load,
which brings that document's own `<head>` with it; see "Crossing Root
Layouts" in `pulsepoint-navigation.md`. Nothing is written by hand for it.

The manifest reports `"root": true` for every layout that owns a document.

Constraints:

- Once an application has more than one root layout, every page needs one. A
  page outside them all is a build error: it would have no document of its
  own. An application with a single root layout is not held to this — a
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

An error page is a route file like the page it replaces: the route the
description lists is the layouts above the boundary, then `error.rs`. In
development a 5xx error page is the exception. It is served as a plain
body — each layout's template with the next placed at its `@{children}`,
and no description — so it stays on screen even when the runtime is what
failed. Its client code does not run.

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

A `loading.rs` is what the reader sees while a navigation's next page is on
its way: the moment between a link being clicked and the response coming
back. That wait belongs to the browser, so the server's whole job is to hand
the runtime the markup.

`pub fn loading() -> Html` takes no arguments and no request. Rahti renders every one of them once, when the router is
built, and lists each in every route's description with the folder path it
sits at. Nothing is rendered per request, and a page never waits on a
loading region.

```rust
// src/app/dashboard/loading.rs
use crate::rahti::{Html, html};

pub fn loading() -> Html {
    html! {
        <div class="spinner">"Loading…"</div>
    }
}
```

A loading region is static markup, shown as written: HTML and styles, with
nothing to run. A `{…}` binding, a handler, a `<script>` or a client
component's tag in it is refused (`RAHTI_LOADING_CODE`); a server component
may be placed in it. Nothing is marked in a layout for it either.

The runtime shows it inside the route, where the page is: the layouts around
the page stay on screen, and the region takes the page's place until the
response replaces it. A response that arrives first means it is never
shown. A dashboard layout therefore keeps its header and sidebar on screen
for the wait without writing anything for it.

### Which Region Shows

The deepest folder whose path covers the path being opened wins. A link to
`/reports/monthly` shows `src/app/reports/loading.rs` when there is one, and
`src/app/loading.rs` otherwise. The path is the one being opened: for a
link, a `pp.redirect` and Back or Forward alike, the target decides, never
the page being left.

A region covers every URL below it, including dynamic segments below its
folder: `src/app/customers/loading.rs` covers `/customers/42`. A region may
sit under a dynamic segment too: `src/app/customers/[id]/loading.rs` covers
`/customers/42` and everything below it, `[id]` taking any one segment, and
wins over `src/app/customers/loading.rs` there because it is deeper. Of two
regions as deep, the one with more static segments wins:
`customers/new/loading.rs` over `customers/[id]/loading.rs` for
`/customers/new`. A catch-all, `[...id]`, covers one segment or more, and
an optional one, `[[...slug]]`, its parent path as well. Exactly one region
is shown, and layouts have no say in which.

Route groups contribute no URL segment, so `(marketing)/loading.rs` covers
`/`. Two `loading.rs` files that cover the same path — that one beside
`src/app/loading.rs`, or `docs/[[...slug]]/loading.rs` beside
`docs/loading.rs` — are a build error.

An app with no `loading.rs` lists none. A navigation then leaves the
current page on screen, unchanged, until the response arrives. The same
holds when no loading region covers the path being opened.

## Not Found and Static Fallback

Explicit routes are matched first. Unclaimed paths fall through to the
configured public directory. If no public file exists, the root
`not-found.rs` is rendered with HTTP 404 and wrapped by the root layout.
Only the root `not-found.rs` is routed; a nested one is ignored. A client whose
`Accept` asks for JSON receives that 404 as `application/problem+json`; see
"Errors for an API client" in `error-handling.md`.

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

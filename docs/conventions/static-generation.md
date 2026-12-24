# Static Site Generation

## Build Command

Run the static exporter from the application root:

```text
cargo rahti build --static
cargo rahti build --static --out site
```

The default output directory is `dist/`. The command compiles CSS through the
normal build, disables development-script injection, starts the application's
normal initialization without binding a listener, requests every page from
the generated Axum router, copies the configured public directory into the
output, and writes the client registry — every binding, handler and component
script, compiled ahead of time — to `dist/_rahti/client.js`, where each page's
`main.js` imports it. This is the real application answering at build time,
not a separate template renderer.

Each page is written as the document the server serves: the root layout's
`<head>` with its metadata, browser-safe server-rendered HTML in `<body>`,
and the route's description, which the runtime mounts in the browser. An
exported page therefore carries its content in the file, paints the
server-rendered HTML of its layouts and page without JavaScript, and shows
each client component once scripts load; see "Crawlers and Social
Previews" in `metadata-and-seo.md`.

The generated router includes every non-dynamic `page.rs`. API `route.rs`
handlers are not exported. A successful page is written as:

```text
/                  -> dist/index.html
/about             -> dist/about/index.html
/customers/42      -> dist/customers/42/index.html
public/css/app.css -> dist/css/app.css
```

Page routes take precedence over an asset that maps to the same output path,
the same precedence they have in the live router.

An exported page links its assets by plain path: `rahti::asset` returns its
argument unchanged while the export renders, because a static host serves
`dist/css/app.css` and answers no versioned prefix.

## Dynamic Paths

A dynamic page opts paths into the build by exporting this exact async
function beside `page()`:

```rust
use axum::extract::Path;

use crate::rahti::{Html, html};

pub async fn static_paths() -> Vec<String> {
    vec!["/products/first".into(), "/products/second".into()]
}

pub async fn page(Path(slug): Path<String>) -> Html {
    html! { <h1>@{slug}</h1> }
}
```

Write it as `pub async fn static_paths()`. A module-level `static_paths`
function in another form, such as one that is not `async` or not `pub`, is a
build error that names this spelling.

`static_paths()` returns concrete URL paths, not parameter values or path
fragments. Each path must start with `/`, contain no query string or fragment,
and match one of that page's generated route patterns. A catch-all path must
contain at least one segment. The return item can be `String`, `&str`, or any
type convertible into `String`.

The function is async so it may read application data after normal startup.
That also means the static build needs every service the function and page
need: environment variables, database access, migrations the application
chooses to run, and external services. A dynamic page with no
`static_paths()` is reported and skipped rather than guessed. An optional
catch-all, `[[...slug]]`, also has a URL with no parameter, and that one is
written without a declaration. A `static_paths()` it does export lists every
path, that one included.

Do not declare `static_paths()` on a non-dynamic page, layout, API route, or
other convention file. The build rejects that shape because only a dynamic
page needs concrete URLs.

With localization configured, a page whose only dynamic segment is a root
`[locale]` or `[lang]` is expanded once per configured locale automatically.
Exporting `static_paths()` from such a page is a build error.
A page with locale plus another dynamic segment still declares complete URLs,
including the locale, in `static_paths()`. See `localization.md`.

## What Is Exportable

The exporter writes a page's HTML when the router returns `200 OK` with a
`text/html` content type. It reports and skips, each with the reason:

- a private route, which the session guard redirects to the sign-in page: a
  static export has no session, so the page was never rendered;
- a redirect it does not write (see "Redirects" below);
- non-success responses and extractor rejections;
- non-HTML responses;
- responses larger than 32 MiB or not valid UTF-8;
- undeclared or invalid dynamic paths;
- a path with a `.` or `..` segment, or a segment containing `\`, `:`, `*`,
  `"`, `<`, `>`, `|`, or a NUL byte;
- two routes that would write the same HTML file.

The report counts the pages it wrote and lists the first twenty; every
redirect and every skipped route is listed.

Read the `skipped` lines of the report after every export: a skipped route
has no file in the output, and the build still exits `0`.

```text
  skipped 2 route(s):
    /account — is a private route: without a session it redirects (HTTP 303) to /signin?next=/account, and a static export has no session
    /go — redirects (HTTP 307) to https://example.com/, which is not a path on this site
```

## Redirects

A file host sends no `Location` header, so the export writes a redirect as a
document. A page that answers with a redirect is written when its `Location`
is a path on this site (`/en`, with or without a query string or fragment)
whose page this export also writes — as HTML, or as another redirect:

```text
/ -> 307 /en       dist/index.html      (redirect document to /en)
/en -> 200         dist/en/index.html
```

```html
<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>Redirecting to /en</title>
<meta http-equiv="refresh" content="0; url=/en">
<link rel="canonical" href="/en">
</head>
<body>
<p><a href="/en">/en</a></p>
</body>
</html>
```

The document carries no script, none of the application's layout, and the
target exactly as the application wrote it, escaped. The report lists each
one under `wrote N redirect page(s)` with its status and target.

Every other redirect is skipped and named in the report with its status and
target: one to another origin (`https://…`, `//host/…`), one to a relative
path, one to a page this export does not write, and a private route's
redirect to the sign-in page.

A redirect is exported as the one the export's own request received. That
request carries a `Host` header and nothing else — no `Accept-Language`, no
cookie — so a page that negotiates a locale from request headers is exported
as the redirect to its default locale, for every visitor. A browser's
language is not read by a static site; link the other locales from the page.

The document redirects with a `200` status. The status of the original
redirect (301, 307, 308) is not carried, so a redirect that must be a real
3xx for a crawler or an API client is configured on the static host.

## What a Static Export Cannot Carry

An export is files. What the application says outside a page's HTML, or
decides per request, is not in them. Write the form on the right instead:

| Not exported | Write instead |
| --- | --- |
| Response headers a handler or middleware sets: `Link` (hreflang, preload), `Cache-Control`, `Content-Language`, `Set-Cookie` | Put it in the document: the language alternates and the canonical URL through the page's `Metadata` (see `metadata-and-seo.md`). A header that must be a header is configured on the static host. |
| A query-string variant, `/news?page=2`: one path writes one file, and `static_paths()` refuses a path with a query | A path segment: a `page/[n]/page.rs` route whose `static_paths()` lists `/news/page/2`, `/news/page/3`, … and whose links name those paths. |
| A redirect from a URL no route's `static_paths()` lists, such as an old or non-canonical slug answered with a 308 | List the old path in `static_paths()` so the export requests it and writes its redirect document, or configure the redirect on the static host. |
| A redirect to another origin, or one that depends on a header or cookie | Configure it on the static host, or link the target from a page. |
| Anything decided per request: a session, a cookie, `Accept-Language`, a rate limit, request-time data | It needs the running Rahti server. |

A paginated list exported by path:

```rust
// src/app/news/page/[n]/page.rs
use axum::extract::Path;

use crate::rahti::{Html, html};

pub async fn static_paths() -> Vec<String> {
    let pages = 12; // read the real count from the application's data
    (2..=pages).map(|n| format!("/news/page/{n}")).collect()
}

pub async fn page(Path(n): Path<u32>) -> Html {
    html! { <h1>"News, page " @{n}</h1> }
}
```

A page containing PulsePoint RPC or WebSocket calls is still exported, but
the report warns that those interactions require a running Rahti server. The
exported documents and browser reactivity can be hosted as static files; backend
RPCs, WebSockets, sessions, runtime APIs, and request-time data cannot become
static merely because the initial document was exported.

A static host serves its own headers. Send the policy a Rahti server sends —
`script-src 'self'` with `require-trusted-types-for 'script'; trusted-types
pulsepoint` (see `security-middleware.md`) — so the exported pages keep the
same protection.

Metadata is resolved through the same layout and page chain as a live request,
so static output includes the request-specific title, description, canonical,
robots, Open Graph, and Twitter tags supported by `metadata-and-seo.md`.

## Output Ownership and Safety

The scaffold's `.gitignore` ignores `dist/`. The exporter places
`.rahti-static-output` inside its output directory. On a later build it clears
only a non-empty directory carrying that marker; it refuses to erase an
existing directory it does not own. It also refuses the project root, a
filesystem root, any output nested inside the public directory, any public
directory nested inside the output, and symlinked public assets. Never
remove the marker by hand: without it the next build refuses the directory.

The command needs the static-export handoff in `src/main.rs` and stops before
running the application when the text `static_output()` is absent from that
file. The handoff sits after `initialize_application()` succeeds and before
the listener binds:

```rust
if let Some(output) = rahti::static_output() {
    match rahti::export_static(
        app.router,
        routes::static_routes().await,
        rahti::public_dir(routes::PUBLIC_DIR),
        output,
    )
    .await
    {
        Ok(report) => {
            report.print();
            rahti::jobs::finish_shutdown().await;
            return;
        }
        Err(error) => {
            eprintln!("rahti: static export failed: {error}");
            std::process::exit(1);
        }
    }
}
```

`report.print()` writes the summary to standard output: every redirect, every
skipped route with its reason, and the first twenty paths of each list of
written pages with how many more there are. `report.describe()` returns that
same text as a `String`, for a test or a log.

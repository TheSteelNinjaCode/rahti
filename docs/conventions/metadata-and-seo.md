# Metadata and SEO

## Ownership

Rahti resolves document metadata on the server. A root layout supplies site
defaults, nested layouts refine a section, and the page supplies the most
specific values. The finished values are escaped and written into the root
document's `<head>`.

Do not write a managed title, description, canonical link, language alternate,
robots directive, Open Graph field, or Twitter field by hand in the root layout. Keep structural
head entries there — charset, viewport, stylesheets, icons, and scripts — and
put route-dependent values in `metadata()`.

## Static Metadata

A layout or page opts in by exporting this exact function:

```rust
use crate::rahti::Metadata;

pub fn metadata() -> Metadata {
    Metadata::new()
        .title("Account")
        .description("Manage your account")
}
```

Write it as `pub fn metadata() -> Metadata`. A module-level `metadata`
function in another form — `pub async fn metadata`, `pub(crate) fn metadata`,
or a private one returning `Metadata` — is a build error that names this
spelling. A signature rustfmt breaks across lines is read the same.

The generated router merges the detected exports in this order:

```text
root layout -> nested layouts -> page
```

A child replaces a scalar field it supplies and inherits every scalar it
omits. Open Graph, Twitter, and extra named fields merge by key, and language
alternates by language tag.
`parent.merge(child)` is that step on two values, for code that builds
metadata from several sources itself:

```rust
let mut metadata = Metadata::new().description("Products");
metadata.merge(Metadata::new().title("Lamps"));
```

A typical root layout owns the defaults:

```rust
use crate::rahti::{Html, Metadata, html};

pub fn metadata() -> Metadata {
    Metadata::new()
        .default_title("Acme")
        .title_template("{title} | Acme")
        .description("Tools for Acme customers")
        .open_graph("site_name", "Acme")
        .twitter("card", "summary")
}

pub fn layout(children: Html) -> Html {
    html! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="UTF-8" />
                <meta name="viewport"
                      content="width=device-width, initial-scale=1.0" />
                <link href=@{rahti::asset("/css/styles.css")} rel="stylesheet" />
                <script type="module" src=@{rahti::asset("/js/main.js")}></script>
            </head>
            <body>@{children}</body>
        </html>
    }
}
```

A page below it can override only its title:

```rust
pub fn metadata() -> Metadata {
    Metadata::new().title("Billing")
}
```

The resolved title is `Billing | Acme`; the root description and social
defaults remain.

## Titles

Set an ordinary page title with `Metadata::new().title("Account")` in
`pub fn metadata() -> Metadata`. For a title that depends on a request,
see "Dynamic Metadata". Check the served `<title>` and the title after
client navigation.

`title_template` uses `{title}` as its placeholder. The nearest inherited
template applies to the final ordinary title:

```rust
Metadata::new().title_template("{title} | Acme")
```

Use an absolute title to bypass every inherited template:

```rust
Metadata::new().absolute_title("Acme system status")
```

A template without `{title}` is ignored. It never erases a valid page title.

## Dynamic Metadata

When metadata depends on an extractor, database record, or session, return a
`Page` containing the rendered content and request-specific metadata:

```rust
use axum::extract::Path;
use crate::rahti::{Html, Metadata, Page, html};

pub async fn page(Path(slug): Path<String>) -> Page<Html> {
    let post_title = load_title(&slug).await;

    Page::new(
        html! { <article><h1>@{&post_title}</h1></article> },
        Metadata::new()
            .title(&post_title)
            .description(format!("Read {post_title}")),
    )
}
```

Dynamic metadata has the highest priority: it overrides the static
`metadata()` in the same page, which overrides its layouts. It is attached
to the response rather than stored globally, so concurrent requests cannot
see one another's titles.

## SEO Fields

The supported builders are:

| Builder | Output |
| --- | --- |
| `.title(value)` | templated `<title>` |
| `.default_title(value)` | fallback `<title>` when descendants omit one; not passed through `title_template` |
| `.absolute_title(value)` | untemplated `<title>` |
| `.title_template(value)` | inherited title rule |
| `.description(value)` | `meta name="description"` |
| `.keywords(values)` | comma-separated keywords |
| `.canonical(url)` | `link rel="canonical"` |
| `.alternate(hreflang, url)` | `link rel="alternate" hreflang="…"`, the page in another language |
| `.alternates(pairs)` | several of them, as `rahti::i18n::alternates` returns them |
| `.robots(Robots::new()...)` | index/follow directives |
| `.open_graph(name, value)` | `meta property="og:name"` |
| `.twitter(name, value)` | `meta name="twitter:name"` |
| `.meta(name, value)` | another named meta field |

Do not include the namespace prefix in the two social builders:

```rust
use crate::rahti::{Metadata, Robots};

Metadata::new()
    .canonical("https://example.com/products/widget")
    .robots(Robots::new().index(true).follow(true))
    .open_graph("type", "product")
    .open_graph("title", "Widget")
    .open_graph("image", "https://example.com/og/widget.png")
    .twitter("card", "summary_large_image")
    .twitter("image", "https://example.com/og/widget.png")
    .meta("author", "Acme")
```

Metadata values are untrusted text. Rahti escapes element and attribute
content before it reaches the document. Passing a value to metadata never
makes it raw HTML.

Canonical and social-image URLs are not automatically made absolute. Supply
absolute public URLs when a crawler outside the application must fetch them.

## Language Alternates

A page that exists in several languages names each version, itself included,
so a search engine offers a reader theirs. In a localized application
`rahti::i18n::alternates` writes the list from the configured locales, with
`x-default` for the default one:

```rust
use crate::rahti::Metadata;

pub fn metadata() -> Metadata {
    Metadata::new()
        .title("About")
        .alternates(rahti::i18n::alternates("/about"))
}
```

With the locales `en` and `fr`, that writes:

```html
<link rel="alternate" hreflang="en" href="https://example.com/en/about" />
<link rel="alternate" hreflang="fr" href="https://example.com/fr/about" />
<link rel="alternate" hreflang="x-default" href="https://example.com/en/about" />
```

Write the path without its locale, or with any of them; the result is the same.
The URLs are absolute when `APP_URL` gives the origin and paths otherwise, and
a search engine requires absolute ones. Declare them on the page: a layout's
would name one path for every page below it. For pages whose slug differs by
language, or that exist in some languages only, name each one with
`.alternate("fr", url)` instead.

## Client Navigation

The `<head>` is served as the root layout wrote it, with the resolved
metadata tags already in it. On a navigation between pages that share a
root layout, the runtime brings the head into step with the next document
itself: it sets `<title>`, and adds or removes each `<meta>` (all but the
charset) and each `<link>` that loads nothing — canonical, alternate, icon
— so the head holds the next page's set. Stylesheets, preloads and scripts
stay as they are. Nothing in `public/js/main.js` or the application takes
part; keep `main.js` as the scaffold wrote it and import your own modules
from `public/js/app.js`.

Crossing into a different root layout performs a full load. Each root
layout resolves only the metadata inside its own document tree.

## Crawlers and Social Previews

Initial document responses include browser-safe server-rendered HTML in
`<body>` (wrapped in `<!--pp-ssr-->…<!--/pp-ssr-->`) beside the route's
`<script type="application/json" pp-app>` description. A crawler or reader
that runs no script sees the page's server-rendered text, headings, links,
and `@{…}` values directly; client-only `{…}` bindings and `<template pp-for>`
lists render when JavaScript mounts.

Every managed head tag — title, description, canonical link, language
alternates, robots, Open Graph and Twitter fields — is also in the served
`<head>`, so a reader of the head that runs no script, such as a social preview fetcher, gets the complete
set. Put what such a reader needs in `metadata()` or `Page::new` rather than
in the page's markup.

## Boundaries

- Metadata applies to `page.rs`, layouts inherited by pages, and the root
  `not-found.rs`. A `route.rs` is an API endpoint and has no document head;
  exporting `metadata()` from a `route.rs`, `error.rs`, or `loading.rs` is a
  build error.
- The root `not-found.rs` gets its document head from `src/app/layout.rs`.
  Exporting `metadata()` from it without that layout is a build error.
- A page that fails into an error boundary contributes no metadata of its
  own. The layouts wrapping the boundary supply theirs.
- Components do not own route metadata. The page rendering a component owns
  the URL and its SEO contract.
- Metadata does not replace charset, viewport, stylesheet, icon, preload, or
  script tags authored by the root layout.
- Metadata is request state, not session state. It is never persisted in an
  authentication cookie.

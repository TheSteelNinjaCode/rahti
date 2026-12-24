# Localization

Rahti localizes the application content its route files and components work
out on the server with build-validated Fluent catalogs. Localization is
optional: a project with no `i18n` object has no catalog scan, generated
localization layer, or request locale.

## Configuration

Declare supported Unicode locale identifiers and the default in
`rahti.config.json`:

```json
{
  "i18n": {
    "locales": ["en", "es", "es-NI"],
    "default": "en",
    "fallbacks": {
      "es": ["en"],
      "es-NI": ["es", "en"]
    },
    "dir": "lang"
  }
}
```

`locales` and `default` are both required; an `i18n` object without either is
a build error. `locales` must be non-empty and unique after canonicalization. `default`
and every fallback must appear in it. A fallback chain cannot repeat a locale
or contain its own source. `dir` defaults to `lang`.

Each locale owns a directory of `.ftl` files:

```text
lang/
├── en/
│   ├── app.ftl
│   └── validation.ftl
├── es/
│   ├── app.ftl
│   └── validation.ftl
└── es-NI/
    └── app.ftl
```

Every configured locale needs its own directory, named with the canonical
identifier (`es-NI`, not `es-ni` or `es_NI`); a configured locale without
one is a build error. A regional directory may hold only the messages that
differ and rely on its fallback chain for the rest.

Files may be nested further. The build watches, parses, and embeds them in the
application binary. Invalid Fluent and a message or term declared twice within
one locale fail the build; a message and a term share one set of names, so
`brand` and `-brand` in one locale are refused too. Runtime deployment and native packaging therefore
do not read catalogs from the installation directory.

## Routes and Locale Selection

Put localized pages below a root dynamic segment named exactly `[locale]` or
`[lang]`:

```text
src/app/
├── page.rs
└── [locale]/
    ├── layout.rs
    ├── page.rs
    └── account/
        └── page.rs
```

On those routes the segment is authoritative. `/es/account` uses `es`;
a first segment that names no configured locale is not that route's: the
request goes where an unclaimed path goes. A file in `public/` is served, so
`/favicon.ico`, `/robots.txt` and `/llms.txt` still answer beside a root
`[locale]/page.rs`, and anything else, such as `/fr/account` or a mistyped
`/abuot`, renders the root `not-found.rs` page with status 404 (an empty 404
when the application has no `not-found.rs`).

A route without either segment negotiates `Accept-Language`, then uses the
configured default. Negotiation honours `q` weights and matches a regional
tag such as `es-MX` to the first configured locale of the same language. This
is useful for an unprefixed entry page that redirects
to a canonical localized URL:

```rust
use axum::response::Redirect;
use crate::rahti::i18n::localized_path;

pub async fn page() -> Redirect {
    Redirect::temporary(&localized_path("/"))
}
```

Once a URL has a locale segment, request headers never replace it. Links
within localized content should retain the explicit prefix.

## Translation

Catalog messages use Fluent syntax:

```ftl
welcome = Welcome, { $name }!

cart-items =
    { $count ->
        [one] One item
       *[other] { $count } items
    }
```

Read the active locale and translate in any page, component, layout, metadata
function, error boundary, API, or RPC reached during the request:

```rust
use crate::rahti::i18n::{Argument, locale, t, t_with};

let current = locale();
let heading = t_with("welcome", &[("name", Argument::from("Ada"))]);
let items = t_with("cart-items", &[("count", Argument::from(3_u32))]);
let label = t("navigation-account");
```

`Argument::from` takes `&str`, `String`, and the integer and float types up
to 64 bits (`i8`–`i64`, `u8`–`u64`, `isize`, `usize`, `f32`, `f64`). Pass a
`String` field as `name.as_str()` or `name.clone()`; a `&String` does not
convert. `t` and `t_with` return a message's value: a Fluent attribute
(`.placeholder = …`) is not addressable, so give each string its own
message id. Fluent
selects the locale's plural category. Interpolated values carry Unicode
directionality isolation.

### Numbers

A number a message writes as `{ $count }` is shown as Rust writes it, `12345`
in every locale. `NUMBER` writes it as the message's locale does, with its
separators, grouping and digits:

```ftl
people = { NUMBER($count) ->
    [one] { NUMBER($count) } person
   *[other] { NUMBER($count) } people
}
total = Total: { NUMBER($amount, minimumFractionDigits: 2, maximumFractionDigits: 2) }
founded = Founded in { NUMBER($year, useGrouping: "false") }
```

`12345` reads `12,345` in English, `12.345` in German and `12 345` in Finnish.
The call still selects the plural form. Its options:

| Option | Value |
| --- | --- |
| `minimumFractionDigits`, `maximumFractionDigits` | a number; at most 3 digits are written when no maximum is named, and halves round away from zero |
| `minimumIntegerDigits` | a number; pads with zeros |
| `useGrouping` | `"false"` leaves out the group separators |
| `type` | `"ordinal"` selects by the ordinal forms (`1st`, `2nd`) |

A catalog has no other function. Write a currency's sign and its place in the
message, and format a date in Rust and pass it as text. `cargo rahti check`
fails on a call or an option Rahti does not read, with the catalog's
`file:line`, because its message would show its key.

`locale`, `t`, `t_with`, and `localized_path` panic when the process has not
built an i18n-enabled router: a project with no `i18n` object, or a unit test
that calls them before `routes::router()`.

Lookup checks the active locale, its configured fallback chain, and finally
the default locale. A missing message returns its key. A message that fails
to format, such as one missing an argument, is treated as missing. Translation results are
ordinary strings: `@{t("key")}` is escaped by `html!` like every other
runtime value. A catalog is never trusted raw HTML.

The active request locale is task-local, not process-global. Concurrent
requests cannot change one another's language. Framework rendering outside a
matched dynamic route, such as the root 404 fallback, uses the immutable
configured default locale.

## Documents, Direction, and Metadata

Set the document language and direction in the root layout:

```rust
pub fn layout(children: Html) -> Html {
    let locale = rahti::i18n::locale();

    html! {
        <!DOCTYPE html>
        <html lang=@{locale.as_str()} dir=@{locale.direction()}>
            <head></head>
            <body>@{children}</body>
        </html>
    }
}
```

Use the real scaffold root-layout shape; the abbreviated example only shows
the locale attributes. `rahti::i18n::locale()` returns a `CurrentLocale`, the
request's canonical locale: `as_str()` is its tag and `direction()` its
writing direction. Common right-to-left language subtags (`ar`, `ckb`, `dv`,
`fa`, `he`, `ku`, `ps`, `ur`) return `rtl`; the rest return `ltr`.
`rahti::i18n::direction_for("fa-IR")` gives the same answer for any tag, such
as one a page offers a link to.

The localization layer is the outermost layer of each route group: it
surrounds the auth guard, the application request pipeline, metadata and
layouts, so `metadata()` and application middleware may call `t`. Every localized dynamic response receives `Content-Language`.

Name a page's other languages with
`Metadata::new().alternates(rahti::i18n::alternates("/about"))`; see "Language
Alternates" in `metadata-and-seo.md`.

## Links, Authentication, RPCs, and Caching

`localized_path("/account")` produces `/es/account` in an `es` request
and leaves an already supported locale prefix unchanged.

Authentication policies remain application-relative. A policy entry
`/account` also protects `/en/account` and `/es/account`; sign-in and
post-authentication targets are localized on the way out. On a URL that
names its locale they always are. On one that negotiated it, such as `/`, a
target is localized when the application serves it only under `[locale]`:
with `signin: "/signin"` and the page at `src/app/[locale]/signin/page.rs`,
a visitor signed out on `/` is sent to `/es/signin?next=/`, and a target
an unprefixed route serves is left as written. Keep `next=` pointing at
the concrete localized URL.

A page RPC posts to the page's current URL, so it inherits the same locale and
may translate its response. Server components, and the `@{…}` values a
route file or a client component works out on the server, use the same
request context. Client code in the browser receives no translation catalog;
hand it the translated strings it needs from Rust, as `@{…}` values or as
props.

Locale-prefixed URLs naturally partition page-cache keys because the complete
URI is part of the key. Every request on a route without a root locale
segment bypasses page caching, whether or not it sent `Accept-Language`; only
an explicit locale URL is safe to cache. Use an uncacheable negotiation redirect, then cache that URL.

## Static Export

A page whose only dynamic segment is `[locale]` or `[lang]` is expanded for
every configured locale automatically:

```text
src/app/[locale]/about/page.rs
    -> /en/about
    -> /es/about
```

Such a page exports no `static_paths()`; declaring one is a build error.

If the page has other dynamic segments, its `static_paths()` still returns
complete concrete URLs, including the locale:

```rust
pub async fn static_paths() -> Vec<&'static str> {
    vec!["/en/products/1", "/es/products/1"]
}
```

This keeps product slugs and locale-specific content under application
control while removing repetition for locale-only pages.

## Failure Modes

- Invalid configuration, locale identifiers, Fluent syntax, duplicate message
  or term identifiers, or missing locale directories fail the build.
- A first segment that names no configured locale on a locale-segment route
  falls through to public files and then the root 404.
- A missing message walks the configured fallback chain and ultimately
  renders its key.
- Translation strings are text. Deliberately trusted markup must still use
  `Html::from_raw` at the application boundary that established trust.

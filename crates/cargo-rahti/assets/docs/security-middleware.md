# Security Middleware

Rahti's generated router wraps the complete application in one browser
security-header middleware. It covers page responses, RPC success and error
responses, API routes, redirects, production probes, development endpoints,
404s, and files from `public/`. Applications do not add the layer themselves.
It is the outermost browser-policy layer and sits immediately inside production
observability, which adds correlation metadata after the downstream response.

The middleware adds a header only when the response has not already set it.
A handler, nested router, or hosting layer may therefore apply a stricter
per-response value without the framework overwriting it.

## Default headers

| Header | Default | Purpose |
| --- | --- | --- |
| `Content-Security-Policy` | PulsePoint-compatible baseline | Restricts resource loading, form targets, framing, base URLs, and plugins |
| `Permissions-Policy` | camera, geolocation, microphone, payment, and USB limited to this origin | Prevents embedded third-party frames from receiving those capabilities |
| `Referrer-Policy` | `strict-origin-when-cross-origin` | Keeps paths and queries out of cross-origin referrers |
| `X-Content-Type-Options` | `nosniff` | Prevents browser MIME guessing |
| `X-Frame-Options` | `SAMEORIGIN` | Clickjacking protection for browsers that do not read CSP `frame-ancestors` |
| `Strict-Transport-Security` | one year, this host only | Enforces HTTPS outside development mode only |
| `Cross-Origin-Opener-Policy` | off | With an embedder policy, makes the page cross-origin isolated |
| `Cross-Origin-Embedder-Policy` | off | Admits only resources that allow this origin to embed them |
| `Cross-Origin-Resource-Policy` | off | Says which origins may embed this application's responses |

HSTS is intentionally absent when Rahti development mode is active. In a
deployment it is sent even when TLS terminates at a reverse proxy: the browser
consumes the header from the final response. The default,
`max-age=31536000`, covers this host only. Add `includeSubDomains` only when
every subdomain of the site is served over HTTPS: a browser that has seen it
refuses plain HTTP on all of them for the whole `max-age`, and no later
response can take that back. Set the field to `None` when the proxy owns HSTS.
An application whose every subdomain is HTTPS opts in during startup:

```rust
rahti::security::configure(SecurityHeaders {
    strict_transport_security: Some("max-age=31536000; includeSubDomains".to_string()),
    ..SecurityHeaders::default()
});
```

## Content Security Policy

The default CSP is a compatibility baseline, not an application-specific host
allowlist. Its important locked directives are:

```text
default-src 'self'
script-src 'self'
object-src 'none'
base-uri 'self'
form-action 'self'
frame-ancestors 'self'
require-trusted-types-for 'script'
trusted-types pulsepoint
```

The complete default outside development mode is one header value, its
directives joined with `; ` and shown here one per line:

```text
default-src 'self'
script-src 'self'
worker-src 'self' blob:
style-src 'self' 'unsafe-inline' https:
img-src 'self' data: blob: https:
media-src 'self' data: blob: https:
font-src 'self' data: https:
connect-src 'self' ws: wss: https: blob:
frame-src 'self' https:
object-src 'none'
base-uri 'self'
form-action 'self'
frame-ancestors 'self'
require-trusted-types-for 'script'
trusted-types pulsepoint
```

`script-src` is `'self'` and nothing else: no `'unsafe-eval'` and no
`'unsafe-inline'`. PulsePoint never turns page text into code. Every binding,
handler and component script is compiled when the application is built and
served from `/_rahti/client.js`, which `public/js/main.js` imports before it
mounts the page; the runtime runs only what that registry holds. Authored
`onclick={...}` handlers travel in inert compiler-owned attributes and are
bound through event listeners. The browser parser never treats them as inline
JavaScript, even while initial HTML or detached render trees are parsed.
So an injected
inline `<script>`, an `onerror=` attribute, and a `<script src>` on another
host all stay inert — the browser refuses them and reports a violation, which
`rahti::browser` surfaces in `errors()`. An injected `{…}` cannot run new code
either, because the runtime compiles nothing, but it is looked up: a bare name
reads the block's state or a window global, the exact source of a compiled
binding runs that binding, and a call to one of the runtime's own `__pp_…`
render helpers is evaluated. Escaped `{pp.props.…}` values never carry live braces; `Html::from_raw`
markup does, which is why request data never goes through it.

`require-trusted-types-for 'script'` makes the browser refuse a plain string at
every sink that parses markup or code (`innerHTML`, `DOMParser`, a script's
text, an `on…` attribute). `trusted-types pulsepoint` lets exactly one policy
exist — PulsePoint's — so the runtime is the only code on the page that can
write markup. A library that assigns `innerHTML` with a string throws; give it
an element to own through `pp.ref` and its own DOM API, or replace it.

An application that loads a vendor SDK names that host in `script-src`
(`script-src 'self' https://js.stripe.com`); never `https:`, `'unsafe-inline'`
or `'unsafe-eval'`, any of which lets injected markup run script. An SDK that
creates its own Trusted Types policy needs its policy name added to
`trusted-types`. An application that compiles WebAssembly adds
`'wasm-unsafe-eval'`, which allows WebAssembly and nothing else. The default
permits HTTPS styles, fonts, images, media, frames, and connections, which
cannot run script in the page. Images and media additionally permit `data:` and
`blob:` where appropriate, and connections permit `ws:`/`wss:`. Applications
that know their external dependencies can replace these scheme allowances with
exact hosts. Keep the locked directives above. In development mode
`connect-src` additionally admits `http://localhost:*` and
`http://127.0.0.1:*`, and `img-src`, `media-src` and `frame-src` additionally
admit `http:`, for local tooling; production omits them.

## Cross-origin isolation

`SharedArrayBuffer`, `Atomics.wait` on the main thread and full-resolution
timers exist only in a cross-origin isolated page. Isolation is two headers
on the document and on every worker script it starts; turn both on in the
policy, and the security layer writes them on every response, files from
`public/` included:

```rust
rahti::security::configure(SecurityHeaders {
    cross_origin_opener_policy: Some("same-origin".to_string()),
    cross_origin_embedder_policy: Some("require-corp".to_string()),
    cross_origin_resource_policy: Some("same-origin".to_string()),
    ..SecurityHeaders::default()
});
```

`self.crossOriginIsolated` is `true` in the page once both arrive. Under
`require-corp` the browser loads a cross-origin image, script or frame only
when its response carries `Cross-Origin-Resource-Policy` or CORS headers that
admit this origin; `credentialless` instead loads it without cookies. A
`same-origin` opener policy also severs `window.opener` with a popup of
another origin, which an OAuth or payment popup may rely on. Isolate the
application only when it uses what isolation unlocks.

## Application configuration

Defaults require no startup call. To replace or disable individual headers,
install a complete policy during `initialize_application`, before building the
router:

```rust
use rahti::security::SecurityHeaders;

rahti::security::configure(SecurityHeaders {
    content_security_policy: Some(
        "default-src 'self'; \
         script-src 'self' https://js.stripe.com; \
         worker-src 'self' blob:; \
         style-src 'self' 'unsafe-inline' https:; \
         img-src 'self' data: blob: https:; \
         media-src 'self' data: blob: https:; \
         font-src 'self' data: https:; \
         connect-src 'self' ws: wss: https: blob:; \
         frame-src 'self' https:; \
         object-src 'none'; base-uri 'self'; \
         form-action 'self'; frame-ancestors 'self'; \
         require-trusted-types-for 'script'; trusted-types pulsepoint"
            .to_string(),
    ),
    // This deployment's proxy owns HSTS.
    strict_transport_security: None,
    ..SecurityHeaders::default()
});
```

A replacement `content_security_policy` is the whole policy. A fetch directive
it leaves out is governed by its fallback (`script-src` or `default-src`),
which is `'self'`, so start from the complete default and change only what
differs.

Every field is an `Option<String>`; `None` omits that header. `configure`
panics on a malformed header value, so a bad policy stops startup instead of
failing silently while serving requests. A later `configure` replaces the complete installed policy,
which allows router integration tests to install the same settings as
application startup.

Do not use configuration to remove a protection merely to silence a browser
console error. Read the violated directive, add the narrow source the
application actually needs, and keep the unrelated directives intact.

## Boundaries this does not replace

Security headers reduce what a browser will do with a response. They do not
validate input, authenticate a caller, authorize a resource, or prove request
origin. Keep using:

- `rahti::Validator` for application input rules;
- private routes and `#[rpc(auth)]` for authentication;
- `rahti::authorization` for abilities and resource policies;
- the generated CSRF layer for state-changing RPCs;
- escaped `html!` interpolation instead of `Html::from_raw` for untrusted data.

Tests for an application-specific CSP should request a real page through the
generated router and assert the final response header. Testing only the policy
builder does not prove that a proxy or a route-specific response left it in
place.

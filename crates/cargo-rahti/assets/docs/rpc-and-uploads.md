# RPC, Streaming, and Uploads

An rpc answers once, and a `TypedRpcStream<T>` answers in pieces. When both sides
need to speak for as long as the page is open, that is a WebSocket — see
`websockets.md` for `#[socket]` and `pp.socket`, which are optional and live
behind rahti's `ws` cargo feature.

## RPC Placement and Dispatch

The browser posts to the page URL it is currently on with an RPC function
header. The generated router dispatches page-owned names first, then falls
through to the global component RPC registry. A path no route claims answers
component RPCs too: the root `not-found.rs` renders inside the root layout,
so a component in that layout (a header cart, a sign-out button) posts to the
mistyped URL and is answered there.

- Page-owned RPC: place `#[rpc]` in the calling `page.rs`.
- Application component RPC: place it in `src/components/<component>.rs`,
  beside the client component whose script calls it.
- Do not place `#[rpc]` in layouts, errors, `not-found.rs`, or `route.rs`.
  Expose an ordinary HTTP method from `route.rs` instead.

A component that calls Rust is a client component: its `<script>` makes the
call, and the `#[rpc]` sits in the same file. A page writes
`<LikeButton label="Docs" />` and needs nothing else:

```rust
use crate::rahti::{Html, component, html, rpc};
use serde::Serialize;

#[component]
pub fn LikeButton(label: &str) -> Html {
    html! {
        <div>
            <h3>@{label}</h3>
            <button onclick={cheer()}>{caption}</button>
            <script>r##"
                const [likes, setLikes] = pp.state(0);
                const [caption, setCaption] = pp.state("Like");

                async function cheer() {
                    const result = await pp.rpc("like", { likes });
                    setLikes(result.likes);
                    setCaption("Liked " + result.likes + " times");
                }
            "##</script>
        </div>
    }
}

#[derive(Serialize)]
pub struct Likes {
    pub likes: u32,
}

#[rpc]
pub async fn like(likes: u32) -> Likes {
    Likes { likes: likes.saturating_add(1) }
}
```

Each `<x-like-button>` the page shows keeps its own `pp.state`, and every
instance posts to the URL the page is on.

Page RPCs are reachable only on their page URLs, so two different pages may
reuse a page RPC name. Component RPC names are application-wide because a
component can render on any page. All linked component RPC names must be
unique, and cannot collide with any page RPC name. A collision in the
application is a compile error in the generated `src/routes.rs` that names
both files, so `cargo rahti restart` keeps the running server; the linked set
is checked again at startup.

## Rust Signature

```rust
#[rpc]
pub async fn greet(name: String) -> Greeting {
    // ...
}
```

Rules:

- `#[rpc]` takes `auth`, or nothing. `#[rpc(auth)]` answers `401` unless the
  browser carries a session — see `authentication.md`. It does not authorize
  an action or resource; require a named ability inside the handler as
  described in `authorization.md`. The attribute has no other argument, and
  in particular no role.
- Functions may be sync or async, but cannot be methods or generic functions.
  A function `#[rpc]` cannot serve is refused as `RAHTI_RPC_FORM`.
- Parameters need plain names and owned deserializable types.
- The payload key must match the Rust parameter name.
- Return a serializable value or `rahti::Result<T>`. A function with no
  return type is a compile error.
- `Option<T>` accepts an absent/null argument.
- The original function remains callable from Rust.

JSON integers reach browser scripts as JavaScript `number` values. For
exact IDs or counters that can exceed ±9,007,199,254,740,991, use decimal
strings in both directions. Converting an already rounded number to text
in the browser cannot recover the lost digits. `cargo rahti status` names an
integer the browser rounded as `note[rounded-integer]`: see "Integers a
Browser Rounds" in `pulsepoint.md`.

```rust
#[rpc]
pub async fn ticket() -> String {
    9_007_199_254_740_993_u64.to_string()
}
```

From PulsePoint:

```javascript
const result = await pp.rpc("greet", { name });
```

Successful values resolve from JSON. `Err(Error)` becomes an HTTP status plus
JSON error message and rejects with a `PulsePoint.RuntimeRpcError`. Its `message` is
the server's `error` text; `status`, `errors`, `requestId`, and `body` expose
the HTTP status, validation field map, optional correlation id, and full parsed
JSON response. `errors` is `{}` and `requestId` is `null` when absent. Expected
messages remain public; unexpected 5xx diagnostics are generic in production
and stay in server telemetry. A `ValidationErrors`-backed error uses status
422 and named field messages; see `validation.md` and `error-handling.md`.

For 401 and 403, the `message` is the server's `error` text when the response
carries one, otherwise `Authentication required` or `Permission denied`; the
server's response is in `body`.
When `onStreamError` is supplied, PulsePoint calls it for a failed request or
stream instead of rejecting the outer Promise; handle the error there.

A parameter whose type Serde cannot read, or a return type Serde cannot
write, is a compile error on that type that names the derive to add:

```text
error[E0277]: `Row` cannot be an `#[rpc]` parameter
  |  async fn save(row: Row) -> String {
  |                     ^^^ add `#[derive(serde::Deserialize)]` to `Row`
  = note: run: cargo rahti explain RAHTI_RPC_PARAM

error[E0277]: `Row` cannot be returned from an `#[rpc]`
  = note: run: cargo rahti explain RAHTI_RPC_RETURN
```

A `#[job]` argument (`RAHTI_JOB_ARGUMENT`, both derives) and a `#[socket]`
parameter (`RAHTI_SOCKET_ARGUMENT`) are refused the same way.

### Request Context

An rpc takes no request. What a layer put in the request's extensions — the
tenant a `request_pipeline` middleware resolved, say — it reads with
`rahti::rpc_extension::<T>()`, where a page takes `Extension<T>`:

```rust
#[rpc]
pub async fn members() -> rahti::Result<Vec<Member>> {
    let tenant = rahti::rpc_extension::<Arc<Tenant>>()
        .ok_or_else(|| rahti::Error::new(StatusCode::NOT_FOUND, "no such team"))?;
    tenant.members().await
}
```

It reads a clone of the value: keep a large one behind an `Arc`. It is
`None` for a type no layer inserted, outside an rpc, and inside a stream's
body after the rpc returned it, so read what a stream needs before returning
it.

## Compile-Time Call Checking

`html!` checks every `pp.rpc` call in a template's client code — component
scripts, handlers and bindings — against the `#[rpc]` it names. A misspelled
name or payload key fails `cargo check` rather than answering 404 or 400 in
the browser.

The name resolves through the Rust module the `html!` is written in, so the
rpc has to be declared in that file: a page calls the `#[rpc]`s in its own
`page.rs`, and a component calls the ones in its own file (see "RPC Placement
and Dispatch"). Given

```rust
#[rpc]
pub async fn rename(id: i32, name: String, note: Option<String>) -> Result<user::Public> {
    // ...
}
```

each of these calls is a compile error:

```javascript
pp.rpc("renam", { id, name });     // cannot find value `__RAHTI_RPC_renam`;
                                   // rustc names `__RAHTI_RPC_rename` as similar
pp.rpc("rename", { id, nmae });    // `rename` has no parameter `nmae`
pp.rpc("rename", { id });          // this call to `rename` does not send `name`
pp.rpc("rename");                  // this call to `rename` sends no arguments
pp.rpc(which, { id, name });       // `pp.rpc` names its `#[rpc]` with a string literal
pp.rpc("rename", { id: 1, name: 12 }); // RAHTI_RPC_ARGUMENT_TYPE: name expects String
```

A call to an rpc another file declares is refused by name,
`RAHTI_RPC_OTHER_FILE`, with the file that declares it: move the call into
that file, or the rpc beside the call. Importing the rpc's generated marker
into the calling file does not make the call reach it, and is refused the
same way.

The name is always a string literal — `"rename"`, `'rename'` or
`` `rename` `` — and anything else is refused. A call that chooses between rpcs
is one literal call per branch:
`editing ? pp.rpc("update", { … }) : pp.rpc("create", { … })`.

What is checked depends on the payload:

- An object literal: every key must be a parameter, and every required
  parameter must be present. `Option<T>`, `Option<RpcFile>` and
  `Vec<RpcFile>` are optional; every other parameter is required.
- A payload the script builds elsewhere and that can be followed to its
  object literal (see "Payloads built in the script"): every required
  parameter must be present. The keys it brings are not checked one by one.
- An object literal with a spread that cannot be followed, or a computed key
  (`{ ...draft, id }`): the written keys are checked, and missing keys are
  not.
- No payload: the rpc must have no required parameters.
- Anything else — `Object.fromEntries(new FormData(event.currentTarget))`,
  `new FormData(form)`, a variable or a call that cannot be followed: only
  the name is checked.

#### Payloads built in the script

A script that calls several rpcs usually writes their shared keys once:

```javascript
function ids() {
    return { project_id: projectId, instance_id: serviceId() };
}
const filter = { status: "open" };

pp.rpc("list_events", { ...ids(), ...filter, page });
pp.rpc("load_service", ids());
```

Both payloads are followed to the literals they are made of, so every key
that is sent is known, and an rpc whose required parameter none of them
supplies is refused at the call: misspell `instance_id` inside `ids()` and
every call that relies on it fails to compile, naming the parameter it no
longer sends.

What is followed, in a component script:

- a function called with no arguments that is declared once, is not `async`,
  and ends in its one `return` of an object literal — a `function`, or a
  `const` arrow;
- a `const` holding an object literal that nothing else names except as a
  payload, a spread (`...filter`) or a field read (`filter.status`);
- spreads of either, to any depth.

A `let`, an object given a field afterwards (`params.extra = 1`), one handed
to a function or aliased, a function with arguments or more than one
`return`, and anything declared outside the script are not followed, and the
payload is checked as it was: by its written keys, or by name alone.

A key that arrives through a spread or a variable is not required to be a
parameter of the rpc. One helper often serves rpcs that take different
subsets of its keys, and the server ignores a key an rpc does not declare.
Only a key written in the call itself is refused when the rpc has no such
parameter.

A closed object literal also checks obvious value-shape mismatches against
standard Rust type spellings: strings/chars, booleans, numbers, vectors,
arrays, and their `Option` wrappers. For example, `name: 12` cannot satisfy
`name: String`. These are shape checks, not full JavaScript type inference:
numeric ranges, array element types, string contents, named application
types, aliases, and custom Serde representations are validated by the server.
A string written for a number, boolean or array parameter is one of them:
`id: "42"` cannot satisfy `id: i32` (`RAHTI_RPC_ARGUMENT_TYPE`). The server
reads text as JSON only for a form's fields, which arrive as text.
Multipart calls do not get literal shape checks because their ordinary fields
are encoded as text. A spread that cannot be followed, or a computed key, also
prevents value-shape checks, and a key that arrives through a followed spread
is not shape-checked.
The final duplicate property is the effective value. Objects with custom
`toJSON`, prototype setters, or unknown properties have unresolved shapes.

Only a call written `pp.rpc(…)` is checked. Beyond the payloads followed
above, JavaScript variables and functions are not type-checked, and of a call's result only the reads
described under "Response Reads" and "State Reads" are. An unchecked expression is not evidence
that its value satisfies the contract.

### Response Reads

A component script that holds an awaited result in a variable has every field
it reads off that variable checked against the rpc's response shape (see
"Wire Shapes"). Given `save` answering
`Saved = { contactId: number; tags: string[]; owner: Contact | null }`:

```javascript
const result = await pp.rpc("save", { name });
result.contactId;            // checked: a field of Saved
result.owner?.name;          // checked through `| null`, into Contact
result.tags[0]?.trim();      // checked up to `tags`; a string's members are not
result.contact_id;           // RAHTI_RPC_RESPONSE_FIELD: Saved has no field `contact_id`
const { tags, total } = await pp.rpc("save", { name });   // `total` is refused
```

`result.cancelled` on the result itself is never checked against the
response: it is the marker a cancelled call answers with (see "Client
Options"), so `if (result?.cancelled) return;` passes for every response
shape, and the reads after it are checked as usual.

The error names the rpc, the value read from, the field, and the fields that
value has. It is the JSON Serde writes that is checked, so a
`#[serde(rename_all = "camelCase")]` response is read as `contactId`, and
renaming a field in Rust is a compile error in every script that still reads
the old name.

A result that comes back through a helper of the script's own is checked the
same way. A helper is a function the script declares that returns what its
callback returns, or an empty value (`null`, `undefined`, `[]`, `{}`, `""`),
and nothing else:

```javascript
/**
 * @template T
 * @param {() => Promise<T>} request
 */
async function act(request) {
    setBusy(true);
    try {
        return await request();
    } catch (error) {
        setFailure(error.message);
        return null;
    } finally {
        setBusy(false);
    }
}

const result = await act(() => pp.rpc("save", { name }));
result.contact_id;           // RAHTI_RPC_RESPONSE_FIELD, as above
```

The callback is written at the call and does nothing but return one
`pp.rpc`: `() => pp.rpc(…)`, `async () => await pp.rpc(…)`, or a body of one
`return`. A helper that returns anything else — a fallback object, the result
after `normalize(…)`, `result.data`, a variable the result was put in — is not
followed, and neither is a callback that does more than return the call. Write
the helper to return `await request()` directly to have its results checked.

The first parameter of a `.then` callback written on the call is the response
too, and is checked the same way:

```javascript
pp.rpc("save", { name }).then((result) => show(result.contact_id));   // refused
```

Only that callback is: a second `.then` is handed what the first returned,
and `.catch` and `.finally` are handed something else.

A read is refused only when the value is an object whose every field is
known and the name is not one of them. These are left alone:

- a result that is not held as `const x = await pp.rpc("name", …)`,
  `const x = await helper(() => pp.rpc("name", …))`, destructured from
  either, or taken as the parameter of the call's own `.then` callback: one
  returned, passed down a longer promise chain, or handed to a function and
  read there (a result stored in state is covered by "State Reads");
- a variable that is assigned again, or given fields (`result.extra = …`,
  `Object.assign(result, …)`, `delete result.field`);
- what an array, a string or a number answers to (`length`, `map`, `trim`),
  and a computed key (`result[key]`);
- a shape that is not fully known: `unknown`, a flattened map, a type the
  build could not follow (`schemaStatus` other than `resolved`), a stream;
- bindings and handlers, which hold no awaited result.

To read a field the shape does not declare, read it through another
variable: `const loose = result; loose.anything`.

### State Reads

A `pp.state` value has no declared type, but a state that is only ever given
one rpc's response holds that response. `html!` then checks every field read
off it — in the script, in a `{binding}`, in a handler, and in the rows of a
`pp-for` over it — against the response's shape. Given `list_domains`
answering `Domain[]`, where
`Domain = { id: number; name: string; records: DnsRecord[] }`:

```rust
html! {
    <section>
        <p hidden={domains.length > 0}>"No domains yet."</p>
        <ul>
            <template pp-for="domain in domains">
                <li key={domain.id}>
                    {domain.name}
                    <template pp-for="record in domain.records">
                        <span key={record.kind}>{record.value}</span>
                    </template>
                </li>
            </template>
        </ul>
        <script>r##"
            const [domains, setDomains] = pp.state([]);
            async function load() {
                setDomains(await pp.rpc("list_domains", {}));
            }
            pp.effect(() => { load(); }, []);
        "##</script>
    </section>
}
```

`{domain.nmae}` in that template is `RAHTI_STATE_FIELD`: the error lands on
the field, names the state and the rpc whose response it holds, and lists the
fields the value has. Renaming a field in the Rust struct is a compile error
in every row that still reads the old name.

A state has a shape when **everything** the block puts into it is one of:

- `await pp.rpc("name", …)`, or a result a helper hands back (see "Response
  Reads"), passed straight to the setter;
- the setter handed to the call's own `.then`: `pp.rpc("name",
  …).then(setRows)`, or `.then((rows) => setRows(rows ?? []))`;
- a variable holding such a result, or a part of one: `setRows(page.rows)`,
  `setOwner(page.owner)`, `setRows(page.rows ?? [])`;
- an empty value, which contradicts nothing: `[]`, `{}`, `null`,
  `undefined`, `""` — as the initial value or in a setter call;
- either branch of `condition ? a : b`, when both are one of the above.

Every such value must have the same shape: two rpcs that both answer `Domain`
agree, `Domain` and `Domain[]` do not. The setter calls are read from the
script and from the markup's handlers alike.

A state has no shape, and none of its reads are checked, when any one of
these is true (a state that starts from a server value is covered below):

- its setter is called with anything else: an object or array literal, a
  spread, a `.map(…)`, an updater function, an event value, another state;
- its setter is named without being called, other than as a `pp.rpc`
  call's own `.then`: passed to a function, handed to a component as a
  callback (`on_update={setRows}`), handed to a second `.then` or to a
  promise that is not a `pp.rpc` call;
- a field is written on it or on one of its rows in place
  (`rows[0].open = true`, `onclick={row.open = !row.open}`);
- the block has no script, or more than one.

#### A state that starts from a server value

A state usually starts from data the page already loaded and is reloaded by
an rpc:

```rust
pub async fn page() -> Html {
    let domains: Vec<Domain> = list_domains().await;
    html! {
        <section>
            <template pp-for="domain in domains">
                <li key={domain.id}>{domain.name}</li>
            </template>
            <script>r##"
                const [domains, setDomains] = pp.state(@{domains});
                async function reload() {
                    setDomains(await pp.rpc("list_domains", {}));
                }
            "##</script>
        </section>
    }
}
```

Such a state holds the server value until the rpc answers, and the response
after. A field read off it is refused when **neither** has it: the response,
whose shape `html!` knows, and the server value, whose struct the compiler
knows (see "Server Value Reads" for which structs are checked). The two need
not be the same Rust type, and the state may be given a part of a response,
`setRows(page.rows)`.

A field only one of them has is not refused: a read that works before the
reload and yields `undefined` after it, or the reverse, is the page's to
handle. A server value whose struct has no shape — a private struct, a
`serde_json::Value` — leaves the read unrefused too, since nothing certain
can be said about it.

A state that is given nothing but the server value it starts from — or
`[]`, `null` and the like — holds that value, and is checked as a server
constant is: every field read off it, against the struct it is made of.

```javascript
const [filter, setFilter] = pp.state(@{filter});
// …
setFilter(null);            // contradicts nothing: `filter` is still checked
```

The error for one of these states is reported by the compiler rather than by
`html!`. It carries a `RAHTI_STATE_FIELD` message on the field, followed by a
line of the compiler's own naming a trait that is not implemented; read the
first line.

#### Loop rows

A `pp-for` row has a shape when its collection comes from a shaped state, or
from an outer row, through steps that cannot change what the rows are:

- a path: `domain in domains`, `record in domain.records`;
- a fallback to an empty value: `rows || []`, `detail?.variables ?? []`;
- a choice whose branches agree: `query ? matches : domains`,
  `plan ? plan.phases : []`;
- an array method that returns the same elements: `filter`, `slice`, `sort`,
  `toSorted`, `reverse`, `toReversed`;
- an element: `[0]`, `find`, `findLast`, `at`;
- a script function called with no arguments, or a top-level `const`, whose
  value is made of the steps above:

```javascript
function shown() {
    const all = domains || [];
    if (!query) return all;
    return all.filter((domain) => domain.name.includes(query));
}
```

`<template pp-for="domain in shown()">` has `domains`' rows, so
`{domain.nmae}` inside it is refused. Every `return` of the function has to
be one of those steps: the function is not `async`, is declared once at the
script's top level, and reads states and its own `const`s.

Rows have no shape, and are not checked, when the list is built rather than
picked: `map`, an array or object literal, a spread, `concat`, `flat`,
`Object.values(…)`, a function called with arguments, or a function with a
`return` of any of those. To check the rows of such a list, loop over the
state and compute the extra value in the row: `{label(domain)}`.

A read is refused only when it is certain. In addition to what "Response
Reads" leaves alone, a field name the block assigns anywhere
(`item.open = false` in any function) is never refused, on any value, because
a value reached through a callback's parameter or an alias can be given that
field in place; and a block that calls `Object.assign` or
`Object.defineProperty` on an existing value has no state read refused.

To keep fields of your own beside the response's, give the state a value
built in the script: `setDomains(list.map((domain) => ({ ...domain, open:
false })))`. That state has no shape and every read of it compiles. Markup
written in another `html!` block — a fragment a Rust function returns — is
compiled separately and is not checked against this block's states.

### Server Value Reads

A script also takes server values that are not state: data rendered once
with the page and never reloaded.

```rust
pub async fn page() -> Html {
    let projects = crate::services::projects::list().await;
    html! {
        <section>
            <p hidden={projects.length > 0}>"No projects yet."</p>
            <ul>
                <template pp-for="project in projects">
                    <li key={project.id}>{project.name}</li>
                </template>
            </ul>
            <script>r##"
                const projects = @{projects};
            "##</script>
        </section>
    }
}
```

No rpc gives `projects` a shape, and nothing has to be written for it to have
one. The build reads the application's structs, the compiler knows the type
of `projects`, and each field read off a top-level
`const name = @{…}` — in the script, in a binding or handler, and in the
rows of a `pp-for` over it — is checked against the struct the value is made
of. `{project.nmae}` above is `RAHTI_SERVER_VALUE_FIELD`, reported by the
compiler on the field. Loops are followed as in "Loop rows":
`projects || []`, `projects.filter(…)`, a script function that returns such a
list, and a list inside a row (`database in project.databases`).

The value may be the struct, a `Vec`, a slice or an `Option` of it, owned or
borrowed, behind a `Box`, `Rc` or `Arc`. Nested
structs are followed through their fields.

A struct is checked when all of these hold:

- it derives `Serialize`, has named fields, and is not generic;
- it is `pub` or `pub(crate)`, and so is every module on the way to it —
  except that a module declared in the crate root, and a page's or a
  layout's own file, may be private;
- neither it nor a module above it is behind a `#[cfg]`.

So a struct a page declares for its own data is written `pub struct Row`,
not `struct Row`. When the function around the template says plainly that a
server value is a struct its file declares private — a parameter or `let`
with that type, a struct literal, or a call of a function of the file that
returns it — and the script reads a field off the value, the compiler warns
`RAHTI_PRIVATE_SERVER_VALUE` at the script, naming the struct and the fix,
`pub(crate) struct Row`. Any other value whose struct does not qualify is not
checked, and the build is silent about it unless a report is requested: with
the
environment variable `RAHTI_STATE_REPORT` set to a file path during
`cargo check`, `html!` appends one tab-separated line per state, read, loop
and `pp.rpc` payload saying whether it was checked, and the compiler warns
`RAHTI_UNSHAPED` with the constant's name for each server value whose reads
are not checked. These are also left alone:

- an enum, a `#[serde(flatten)]` field, a map, a `serde_json::Value`: these
  have no fields to check a read against, here or nested inside a checked
  struct;
- a struct from another crate, and a struct with a hand-written `Serialize`.
  A struct with a field of either type, or with a `with = "…"` field, is not
  checked at all: every part of a checked struct has `schemaStatus`
  `resolved` (see "Wire Shapes");
- a field name the block assigns anywhere, and what an array, a string or
  any object answers to (`length`, `map`, `toString`);
- a server value that is not a top-level `const`: one used inside an
  expression (`@{count} + 1`), or declared with `let`.

Each field of a read is checked on its own, so the error names the step that
failed: for `project.owner.emial` it is `` `project.owner` has no field
`emial` ``. The struct is shown as its name followed by its first fields and a
count of the rest, `SessionView__id__name__ip_address__and_3_more`:

```text
error[E0277]: rahti[RAHTI_SERVER_VALUE_FIELD]: `project` has no field `nmae`: it comes
              from the server value `projects`, whose Rust struct has no such field
   |   {project.nmae}
   |            ^^^^ `Missing<Project__id__name__databases>` names the struct this is, then its fields
```

The shapes live in a module `rahti::shapes!()` expands to at the end of the
generated `src/routes.rs`. It is regenerated with the routes; never edit it,
and do not name it from application code.

In a binding or handler the error lands on the token: the name string, the
key, or the payload object. A `<script>` body is one Rust string literal,
which a compiler error cannot point inside, so a script's errors point at its
first character, and each message names the exact place of the call, `(at
src/app/page.rs:12:9)`, by file, line and column.

The check is a developer aid, not a security boundary. The server deserializes
every payload, and the handler validates business rules before side effects
(see `validation.md`).

## Agent RPC Workflow

1. Run `cargo check` after editing Rust RPC declarations. It regenerates
   `.rahti/manifest.json`; never edit that file.
2. Read `rpcContracts` in that manifest, or use the optional MCP server's
   `list_rpcs`. Match the RPC's `file`, `scope`, and `urls`, not its name alone:
   separate page URLs may use the same name. A component RPC has no fixed URL;
   it is called from the page rendering that component.
3. Read `parameters` (`name`, `rustType`, `required`, `transport`,
   `schemaStatus`, `typescript`) and `response` (`rustType`, `fallible`,
   `transport`, `schemaStatus`, `typescript`). `line` and `column` locate the declaration. `typescript` is
   the JSON the browser sends or reads, and `payload.typescript` is the whole
   object a call passes; write the caller's keys and field accesses from them
   (see "Wire Shapes"). `schemaStatus` says how far to trust a shape: anything
   but `resolved` means inspect the type and its Serde representation before
   using fields. `checks` names the checking limits.
4. Keep the caller and `#[rpc]` together and use the existing
   `pp.rpc("name", { ... })` shape. Prefer explicit object keys when the data
   is already available; submit forms with the documented `FormData` pattern.
5. Run `cargo check` and then the relevant router/browser tests. Compilation
   proves the fields read directly off an awaited result, including one a
   helper hands back (see "Response Reads"), and the fields read off a state
   that only ever holds one rpc's response, including one that starts from a
   server value of that response's type (see "State Reads"), and the fields
   read off a server constant made of the application's structs (see "Server Value
   Reads"). It does not
   prove a dynamic payload, a state given anything else, or a result passed
   on to other code.
6. Run `cargo rahti restart`. It type-checks every template's `<script>`
   against these contracts and follows a result where compilation stops:
   `map`, a spread, a helper whose JSDoc carries the type (`@template T`), a
   state that has a type. A state that starts empty has none, so cast its
   start — `pp.state(/** @type {Row[]} */ ([]))` — to have what is stored in
   it checked. Fix each error at the Rust file, line and column it names.

## Wire Shapes

The build reads each `#[rpc]`'s parameter and return types from source and
writes the JSON they become as TypeScript. Given

```rust
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub contact_id: i32,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[rpc]
pub async fn save(name: String, note: Option<String>) -> Result<Saved> {
    // ...
}
```

the contract for `save` carries

```json
"payload": { "typescript": "{ name: string; note?: string | null }", "schemaStatus": "resolved" },
"response": { "rustType": "Saved", "typescript": "Saved", "schemaStatus": "resolved" }
```

and the manifest's `rpcTypes`, keyed by the file the rpc is written in, holds
the declaration: `"Saved": "{ contactId: number; tags: string[]; note?: string }"`,
where `note` is left out when it is `None` and so is never `null`.
The caller reads `result.contactId`, not `result.contact_id`. A type name is
unique within its file, not across files; MCP `list_rpcs` puts the
declarations a contract names under that contract's `types`.

A type is followed through the file's own items, its `use` declarations,
`crate::`/`self::`/`super::` paths, and `mod` files, to a `struct`, `enum` or
`type` alias that derives `Serialize` (a response) or `Deserialize` (a
parameter). The shape honors `rename`, `rename_all`, `rename_all_fields`,
`skip`, `skip_serializing`, `skip_deserializing`, `skip_serializing_if`,
`default`, `flatten`, `transparent`, `tag`, `content`, `untagged`, `other`,
`into`, `from` and `try_from`. Generic types keep their parameters:
`Page<Hit>` names `"Page<Row>": "{ rows: Row[]; total: number }"`.

| Rust | TypeScript |
| --- | --- |
| `String`, `&str`, `char`, dates and times, `Uuid`, `Decimal` | `string` |
| integers, floats | `number` |
| `bool` | `boolean` |
| `()` | `null` |
| `Option<T>` | `T \| null` |
| `Vec<T>`, arrays, sets | `T[]` |
| `HashMap<K, V>`, `BTreeMap<K, V>` | `Record<string, V>` |
| tuples | `[A, B]` |
| `serde_json::Value` | `unknown` |
| `RpcFile`, `RpcUpload` | `File` |

A file parameter's manifest shape (`File`, `File[]`) names the Rust side.
The call passes a `File`, or for a `Vec<RpcFile>` an `<input type="file">`'s
`FileList` or an array of `File`s — files gathered from a drop zone or picked
one at a time.

`schemaStatus` is one of:

- `resolved` — every part was followed to a definition or a known type.
- `partial` — some part is `unknown`: a type from another crate, a
  hand-written `Serialize` or `Deserialize`, or a field with `with = "…"`,
  `serialize_with` or `deserialize_with`.
- `unresolved` — nothing about the type could be read.
- `dynamic` — JSON of any shape, such as `serde_json::Value`.

Each parameter and the response carry their own `schemaStatus`.
`payload.schemaStatus` is `resolved` when every parameter is, and `partial`
otherwise.

A shape is read from source, not from the compiler, so it describes what the
derive writes: a macro-generated type, a `#[path]` the scan cannot follow, or
a type shadowing a standard name is reported as `unknown` or under the
standard name's shape. `html!` checks against these shapes a script's reads
of an awaited result (see "Response Reads"), of a state holding one (see
"State Reads") and of a server constant (see "Server Value Reads"), and the
script check types every result with them (see "Typed Contracts").

The shapes `html!` reads are in `.rahti/rpc-shapes.tsv`, written by the build
before the crate compiles. It is generated beside the manifest: never edit
it, and a project without it compiles with no response check.

### Typed Contracts

The same contracts are written as TypeScript declarations in
`.rahti/contracts.d.ts`, which `jsconfig.json` includes, so an editor and
`tsc` read them. It is generated by every Cargo build; never edit it.

```typescript
declare namespace Rahti {
  /** src/app/domains/page.rs */
  namespace src_app_domains_page_rs {
    type Domain = { id: number; name: string };
    type Rpcs = {
      list_domains: { payload: { query?: string | null }; response: Domain[] };
      rename: { payload: { id: number; name: string }; response: Domain };
    };
  }
  type Files = {
    "src/app/domains/page.rs": { Rpcs: src_app_domains_page_rs.Rpcs; Sockets: Sockets };
  };
  type Sockets = { /* every #[socket] of the application */ };
}
```

- A file that declares an `#[rpc]` or a `#[socket]` has one namespace, named
  after its path, holding the types its signatures name and an `Rpcs` map.
  Reach it by path, `Rahti.Files["src/app/domains/page.rs"]`: the namespace
  name is the path with every other character replaced by `_`, and two paths
  that would share one are numbered.
- A `payload` is what each parameter's Rust type serializes from: `id: i32`
  is `id: number`. The server also reads text as JSON, which is how a form's
  fields arrive, but a call that writes its payload out is held to the
  type: `{ id: "42" }` is an error. An `Option<T>` parameter is optional. A file parameter is `RahtiUpload`, which is
  `File | FileList | File[]` — a `File`, the `FileList` of an
  `<input type="file">`, or an array of files.
- A type the build could not follow, `unknown` in the manifest, is `any`
  here: `unknown` would refuse every read of a value that is only
  undescribed.
- A `response` is the JSON the call resolves to; a stream's is `void`, since
  its events reach `onStream`.
- `Rahti.Sockets` maps every socket to its `args` (the first frame
  `pp.socket` sends), plus typed `send` and `receive` unions derived from
  `recv::<T>()`, `send(&...)`, and `typed_sender::<T>()` (falling back to
  `any` when a frame type cannot be resolved).

`Rpcs` and `Sockets` are the type arguments of the runtime's own
`PulsePoint.ComponentRuntime<Props, Rpcs, Sockets>` in `public/js/pp.d.ts`.
A template's `<script>` is checked with its own file's `Rpcs` without
writing anything (see "Typed Scripts" in `pulsepoint.md`): the name, each
payload key and value, and every field read off the result, through helpers,
`map` and spreads. `Rahti.RpcsOf<"src/app/domains/page.rs">` is that file's
map, and `{}` for a file that declares no rpc.

A `// @ts-check` module that is handed a component's `pp` names them itself:

```javascript
// @ts-check
/** @typedef {Rahti.Files["src/app/domains/page.rs"]} Page */
/** @typedef {Page["Rpcs"]["rename"]["response"]} Domain */

/**
 * @param {PulsePoint.ComponentRuntime<{}, Page["Rpcs"], Page["Sockets"]>} pp
 * @param {Domain} domain
 */
export async function rename(pp, domain) {
    const renamed = await pp.rpc("rename", { id: domain.id, name: "example.com" });
    return renamed.name;          // a field `Domain` does not have is an error
}
```

A payload with no known keys — `Object.fromEntries(new FormData(form))` — is
not checked: only the server can. The file also declares
`window.rahtiNative` (see `native-packaging.md`) and, in a Tailwind project,
`twMerge`. Declare a global of the application's own — a store a module
publishes on `globalThis` — in a `.d.ts` file under `public/js/`.

The manifest declares `rpcContractVersion: 1`. MCP requires this contract
inventory and reports `RAHTI_RPC_CONTRACT_MANIFEST` with a regeneration
instruction if it is missing or unsupported. Discovery is read-only and
never invokes an RPC.
`authRequired` describes the RPC session requirement, not route privacy or
resource authorization.

## Contract Diagnostics

After `cargo check`, run `cargo rahti diagnose --json` for the count of
contract gaps and `cargo rahti diagnose --full` for the `contractGaps`
entries. For `kind: "rpc"`, open the named file and line, check `part`
(payload or response) and `schemaStatus`, then follow `next`. Inspect
the Rust signature and Serde representation before relying on unresolved
fields. Component and template gaps have separate instructions. Rebuild
and recheck the relevant entry after editing.

Compile-time diagnostic codes are `RAHTI_RPC_CALL` for a mismatch with no
narrower code, `RAHTI_RPC_UNKNOWN_ARGUMENT`,
`RAHTI_RPC_MISSING_ARGUMENT`, `RAHTI_RPC_ARGUMENT_TYPE`,
`RAHTI_RPC_NAME_LITERAL`, `RAHTI_RPC_NAME_MISSING` and
`RAHTI_RPC_OTHER_FILE` for the call, and
`RAHTI_RPC_RESPONSE_FIELD`, `RAHTI_STATE_FIELD`, and
`RAHTI_SERVER_VALUE_FIELD` for a field read that the response, the state, or
the server value does not have. `RAHTI_PRIVATE_SERVER_VALUE` is a warning:
the fields read off a server value whose struct is private to its file are
not checked (see "Server Value Reads"). `RAHTI_UNSHAPED` appears only while
`RAHTI_STATE_REPORT` is set: rustc reports it as a `deprecated` warning
naming each server value whose struct has no shape, so its reads were not
checked. Unknown literal function
names use Rust's unresolved-signature diagnostic. A name that is not a Rust
identifier, `pp.rpc("save-contact", …)`, is refused (`RAHTI_RPC_UNKNOWN`): an rpc's
name is its Rust function's name. Each diagnostic names the
problem and the supported form to write.

A missing or mistyped JSON argument that fails server deserialization returns
HTTP 400 with `error`, `code`, `rpc`, `argument`, `path`, `expectedType`,
`receivedType`, and `hint`. `path` is the part that did not fit, such as
`items[1].cost`, or the argument's own name; `error` says what was expected
there and what kind of value came:

```text
rahti[RAHTI_RPC_ARGUMENT_TYPE]: `save` could not read its `items` argument: `items[1].cost`: expected a whole number, received a string.
```

`items[0]` has no `cost`, `steps[0].kind` naming no variant (with the ones there
are) and a number outside its Rust type's range are told the same way. Only the
first part that does not fit is named. `code` is `RAHTI_RPC_MISSING_ARGUMENT` or
`RAHTI_RPC_ARGUMENT_TYPE`. `receivedType` is a shape such as `string` or
`missing`, never the input value. `expectedType` is named in the same JSON
words — `string`, `number`, `boolean`, `array`, `object`, `any JSON value`
for a `serde_json::Value`, with `or null` for an `Option` — and an application's own type by its name alone, such as
`Row`; neither it nor `error` carries a Rust path. A custom deserializer that accepts an
absent argument as null succeeds. Business validation is HTTP 422 with named
field messages. A missing file and a streaming-upload ordering error are
HTTP 400 with an `error` message of their own and no `code`.

Read these fields through `failure.body`, for example:

```javascript
try {
    await pp.rpc("rename", draft);
} catch (failure) {
    if (failure.body.code === "RAHTI_RPC_ARGUMENT_TYPE") {
        console.warn(failure.body.argument, failure.body.expectedType);
    }
}
```

Contract deserialization failures are recorded under `rpc-contract` in
`.rahti/dev.log` during development. These diagnostics identify names and
types without echoing payload values. A type with a `Deserialize` of its own
may word its refusal with the value, so that text is left out and the type's
name is given.

## Database Errors

`rahti::Error` implements `From<E>` for every
`E: std::error::Error + Send + Sync + 'static`, so
`sea_orm::DbErr` works with `?` inside `rahti::Result<T>` with no conversion
written anywhere:

```rust
#[rpc]
pub async fn list() -> Result<Vec<invoice::Model>> {
    Ok(invoice::Entity::find().all(db()).await?)
}
```

That produces a 500. Return a real status where one exists — a missing row is
a 404 — and validate before querying rather than relying on the database to
refuse. See `validation.md` and `database.md`.

## Client Options

```javascript
pp.rpc(name, data?, options?)
```

Options:

- `abortPrevious`
- `signal`
- `url`
- `csrfUrl`
- `credentials`
- `onStream`
- `onStreamError`
- `onStreamComplete`
- `onUploadProgress`
- `onUploadComplete`

The options are an object. A boolean written in their place is refused at
build with the object to write (`RAHTI_RPC_OPTIONS`). `abortPrevious`
replaces this component's previous call of the same function: two components
calling `search` do not cancel each other. A call made with `abortPrevious` or `signal` resolves to
`{ cancelled: true }` instead of a response when it is stopped — replaced by
a later `abortPrevious` call, aborted through its `signal`, or cut off
because its component was destroyed or the page was left. A cancelled call
is not an error: nothing is logged and nothing rejects. A call of any kind
that the browser cuts off as the page is left — a stream above all — is
not reported either. Read such a call's result through the
marker first; `result?.cancelled` is the guard for every response shape —
object, array, string or number — and the check types the result as the
response after it:

```javascript
const result = await pp.rpc("search", { query }, { abortPrevious: true });
if (result?.cancelled) return;
setHits(result.hits);
```

A call made without either option is not cancellable by its caller, so its
type is the response alone, and the check refuses a `cancelled` guard on it
(`TS2339`): remove the guard, or pass one of the options. When its component is destroyed while it is in
flight, the request is aborted and the call never settles: the rest of that
script does not run against a component that is gone.

A call that is stopped in the browser is not undone on the server. Once an
RPC has arrived it runs to its end, whether the page was left, the call was
replaced or its `signal` fired: a save clicked as the tab closes is saved, and
a job enqueued after the commit is enqueued. Only what the client no longer
reads is dropped. After five minutes with nobody waiting the server gives the
call up: work that long is a `#[job]`.

- With `abortPrevious`, two saves can both run and end in either order. Send a
  number that grows with each, and write only over a lower one
  (`WHERE revision < ?`).
- The producer of a `TypedRpcStream<T>` does see that nobody reads: `send`
  answers `false`.
- Work a user can cancel needs an RPC of its own that says so, and a handler
  that looks.

`signal` takes an `AbortSignal` of the script's own, for a call the user can
stop or one with a deadline:

```javascript
const stop = pp.ref(/** @type {AbortController | null} */ (null));

async function load() {
    stop.current = new AbortController();
    const result = await pp.rpc("report", {}, { signal: stop.current.signal });
    if (result?.cancelled) return;
    setReport(result);
}
```

The second argument may be a plain object or a `FormData`. A `FormData` is
sent as its entries: one value per name becomes that field, several values
under one name become an array, and a `File` entry makes the request
multipart. `Object.fromEntries(new FormData(form))` keeps only the last
value of a repeated name, so a form with checkboxes sharing a name passes
the `FormData` itself.

A payload's keys are the Rust parameter names, snake_case as written; a
response's fields are what its type serializes to, camelCase when it says
`#[serde(rename_all = "camelCase")]`. The two are independent: write
`pp.rpc("save", { display_name })` and read `saved.displayName`.

By default the URL is the current route. A CSRF cookie is established by a
page GET and returned as `X-CSRF-Token`. The client includes Rahti/PulsePoint
wire headers. An rpc returns data and never redirects: the script calls
`pp.redirect(url)` with what it returned. Do not replace
`pp.rpc(...)` with raw `fetch` unless implementing a distinct external API.

`url`, `credentials` and `csrfUrl` change the request, never which function
it may name: the name is still one of the calling file's own `#[rpc]`s, and
another file's is refused at build (`RAHTI_RPC_OTHER_FILE`).

| Option | Default | What it does |
| --- | --- | --- |
| `url` | The current path, without a trailing slash or the query | Where the POST goes: a path of this application. A page's rpc is answered only at that page's URL, so a script that rewrites the address with `history.pushState` passes its page's path. A URL whose page does not own the name answers 404. |
| `credentials` | `"same-origin"` | The request's `credentials`, as `fetch` names them. `"include"` changes nothing for a call to the page's own origin. `"omit"` sends no cookie, so the call is refused with 403: the CSRF cookie never arrives. |
| `csrfUrl` | The call's URL | Where the token is asked for when the page holds no CSRF cookie: a page of this application. |

A page that holds no CSRF cookie when it calls sends one GET first, to
`csrfUrl` or else to the call's URL, and then the POST. Only a page response
sets the cookie: a `csrfUrl` that names a static file leaves the call without
a token, and it is refused with 403. With a cookie already held, or with
`credentials: "omit"`, that GET is not sent.

On the wire a call is a POST to the page URL with `X-PP-Function: <name>`
and `X-CSRF-Token`. The token must equal the CSRF cookie: `__Host-pp_csrf`
outside development mode; in development mode `pp_csrf_<port>` when the
`Host` header carries a port, otherwise `pp_csrf`. A router test
loads a page, then sends the cookie and the header together. The server
answers 400 when the function header is absent or the body is not a JSON
object, 403 when the token is absent or differs from the cookie, and 404 for
a name that is neither a page RPC of that URL nor a component RPC — on every
page, including one that declares no rpc of its own. An application with no
`#[rpc]` anywhere routes no POST to its pages, which then answer 405.

## Server Streaming

Return `rahti::TypedRpcStream<T>` to produce `text/event-stream`. The return
type declares the event, `T`, even when a different task produces it.

```rust
#[rpc]
pub async fn count(to: u32) -> rahti::TypedRpcStream<u32> {
    let (send, stream) = rahti::TypedRpcStream::channel(8);
    tokio::spawn(async move {
        for value in 1..=to {
            if !send.send(&value).await { break; }
        }
    });
    stream
}
```

The sender, a `rahti::TypedRpcSender<T>`, accepts a reference to the
declared serializable type, and it clones for a second producer.
Read `response.chunk` and the named `types` in the contract. Annotate an
`onStream` callback with `/** @param {Rahti.Chunk<"count">} value */`.
The awaited result is still void.

The construction forms and the sender:

- `TypedRpcStream::channel(capacity)` for `(TypedRpcSender<T>,
  TypedRpcStream<T>)`, fed by hand. `capacity` is how many events the
  producer may run ahead of the browser; beyond it `send` waits;
- `TypedRpcStream::new(stream)` for an asynchronous stream of `T`;
- `TypedRpcStream::from_iter(values)` for an iterator of `T`;
- `send.send(&value).await` sends one serialized event and returns a
  `bool`: `false` once the browser has stopped reading, which is the signal
  to break the producing loop, not an error to report;
- `send.is_open()` asks the same question without sending;
- `send.closed().await` waits until the browser has stopped reading. A
  producer that waits for something, a channel or a timer, waits for both:

```rust
let (send, stream) = rahti::TypedRpcStream::<Step>::channel(16);
let mut steps = channel_of(game_id).subscribe();
tokio::spawn(async move {
    loop {
        tokio::select! {
            step = steps.recv() => match step {
                Ok(step) => if !send.send(&step).await { break; },
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            // Nothing is sent while the channel is silent, so `send` cannot
            // say that the browser left. This does, and the task ends.
            () = send.closed() => break,
        }
    }
});
```

`#[rpc]` reads the return shape from how it is spelled: write a fallible rpc
as `Result<…>` and a stream as `TypedRpcStream<T>`. A type alias such as
`type Api<T> = rahti::Result<T>` is taken for a plain serializable value and
does not compile.

Return `rahti::Result<TypedRpcStream<T>>` to refuse before the stream starts:
an `Err` is an ordinary RPC failure with its status and JSON error.

Client:

```javascript
await pp.rpc("count", { to: 5 }, {
    onStream: value => append(value),
    onStreamError: error => showError(error),
    onStreamComplete: () => finish(),
});
```

Each event is one JSON value. The request remains active until the stream
closes and can be cancelled by `abortPrevious`, `signal`, or component
disposal; a cancelled stream stops calling `onStream` and calls neither
`onStreamError` nor `onStreamComplete`. `onStreamComplete` runs when the
server closes the stream, which is also what a server does when its
producer fails part way, so a stream whose end matters sends a last event
that says so — `{ done: true }` — and the client treats a completion
without it as cut short.

A browser can stay connected and stop reading, as a tab paused in a debugger
or a suspended phone does. A stream whose next event it does not take within
40 seconds, and one second more for each 16 KiB, is let go: `send` returns
`false`, a stream given to `TypedRpcStream::new` is dropped, and the browser gets
an error if it reads again, never a completion. A slow reader keeps its
stream, and so does a stream that has nothing to send for hours.

Events that arrive close together render once per animation frame: every
`onStream` call runs, and the state they set is drawn together. A handler
that only needs the newest value writes it to state as it arrives. One that
accumulates — log lines, chat tokens — appends to a `pp.ref` buffer and
publishes it, so a fast stream costs one render per frame rather than one
per event:

```javascript
const lines = pp.ref(/** @type {string[]} */ ([]));
const [shown, setShown] = pp.state(/** @type {string[]} */ ([]));

await pp.rpc("tail", {}, {
    onStream: (line) => {
        lines.current.push(line);
        setShown(lines.current.slice(-500));
    },
});
```

### How Many Streams at Once

A browser opens **six connections** to one address over HTTP/1.1, and all the
tabs a person has open on it share them. A stream keeps one for as long as it
runs. With six open, the next `pp.rpc`, page load or image waits for one to
end: nothing fails, nothing is logged in the browser, and the page looks hung.

- Keep one stream a page, and send what comes from several sources through it:
  an enum with a variant for each is one `TypedRpcStream<Event>`.
- For something that stays open as long as the page does, use a `#[socket]`. A
  WebSocket takes none of the six. See `websockets.md`.
- A proxy that speaks HTTP/2 to the browser lifts the limit; the server itself
  speaks HTTP/1.1.

`cargo rahti status` names pages that held five or more together, as
`note[open-streams]`. Development's live reload uses one connection for all the
tabs of a browser, so the page stops there one stream sooner.

## Buffered/Spilled Files: `RpcFile`

Including a browser `File` or non-empty `FileList` makes `pp.rpc` use
`multipart/form-data`. Use:

- `RpcFile` for exactly one file;
- `Option<RpcFile>` for zero or one;
- `Vec<RpcFile>` for several fields under the same payload key.

A form's file input nobody chose a file in is no file: `new FormData(form)`
sends it as a part with no name and no bytes, and it arrives as `None`, as an
empty `Vec`, or, for an `RpcFile` or `RpcUpload`, as a 400 that names the
missing file. Take an `Option<RpcFile>` and check it with a `Validator` to
answer with a field error instead. An empty file somebody chose has a name and
is a file, with `is_empty()` true.

Useful APIs:

- metadata: `name`, `safe_name`, `content_type`, `len`, `is_empty`,
  `is_spilled`;
- content: `bytes`, `into_bytes`, `text`, `reader`, `into_stream`;
- persistence: consuming `save`, non-consuming `copy_to`.

Content methods are `async` and fallible, because the file may be on disk:
`file.bytes().await?` is `Bytes`, and `file.text().await?` is an
`Option<String>` that is `None` when the content is not UTF-8.
`file.reader().await?` is an `RpcFileReader`, a `tokio::io::AsyncRead` over
the file wherever it lives, for reading it a piece at a time rather than all
at once:

```rust
use tokio::io::AsyncReadExt;

let mut reader = file.reader().await?;
let mut chunk = vec![0; 64 * 1024];
while reader.read(&mut chunk).await? > 0 { /* hash or parse the piece */ }
```

`safe_name()` returns `Option<String>`. A test that calls an `#[rpc]`
function directly builds its argument with
`RpcFile::from_bytes(name, content_type, bytes)`, where `content_type` is an
`Option<String>`.

The reported filename is user input. Use `safe_name()` before constructing a
path, and still choose the destination directory yourself. It keeps ASCII
letters, digits, `.`, `-` and `_`, in at most 120 characters, so
`领收书.pdf` is `___.pdf` there and two people's files can share a name: put
the row's id in front. Store `name()` beside the path for what people read, and
give the file back under it from a `route.rs` with `rahti::attachment(name)`,
the `Content-Disposition` value for a name in any script. Never write that
header by hand: a letter outside ASCII is not allowed in it as it is.

```rust
Ok(Response::builder()
    .header(header::CONTENT_TYPE, "application/octet-stream")
    .header(header::CONTENT_DISPOSITION, rahti::attachment(&row.name))
    .header(header::CACHE_CONTROL, "private, no-store")
    .body(Body::from_stream(tokio_util::io::ReaderStream::new(file)))
    .expect("a valid response"))
```

A file for anybody to load goes in `public/uploads/`, under a name and an
extension the handler chose:

```rust
#[rpc(auth)]
pub async fn add_photo(product: i32, photo: RpcFile) -> Result<String> {
    rahti::authorization::authorize("product.edit")?;
    if !photo.bytes().await?.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Err(Error::new(StatusCode::UNPROCESSABLE_ENTITY, "Choose a JPEG."));
    }
    let folder = rahti::public_dir(crate::routes::PUBLIC_DIR).join("uploads");
    tokio::fs::create_dir_all(&folder).await?;
    photo.save(folder.join(format!("{product}.jpg"))).await?;
    Ok(format!("/uploads/{product}.jpg"))
}
```

See "Files the Application Stores" in `configuration-and-tooling.md`.

A request keeps up to 256 KiB of its small files in memory, all of them
together. A larger file spills to a temporary file of its own while arriving,
and small files past the 256 KiB go one after the other into a single
temporary file. A handler reads them all the same way. Clones keep a spilled
file alive, and the temporary file is removed when no owner remains, or when
the upload is refused or cut off. An upload is taken from the connection no
faster than it is written or read, so it does not gather in memory.

## Direct Streaming Uploads: `RpcUpload`

Use `RpcUpload` when the server must process bytes as they arrive without
spooling the complete upload:

```rust
#[rpc]
pub async fn store(note: String, upload: RpcUpload) -> Result<Stored> {
    let bytes = upload.save(path).await?;
    // ...
}
```

Rules:

- at most one `RpcUpload` parameter;
- it must be the final parameter;
- the browser's file value must be last on the multipart wire. The
  PulsePoint client appends all non-file fields before files;
- a missing or non-multipart file is an RPC error.

APIs include `name`, `safe_name`, `content_type`, `read_so_far`, `chunk`,
`save`, `copy_to`, and `collect`. `chunk().await?` is `Option<Bytes>`, `None`
at the end; `save(path).await?` is the number of bytes written;
`copy_to(&mut writer).await?` consumes the upload into an async writer and is
the number of bytes copied, unlike `RpcFile::copy_to(path)`, which leaves the
file readable; and `collect(spill_at).await?` converts the remaining stream to an `RpcFile`,
spilling to disk past `spill_at` bytes.

## Limits and Environment

Defaults:

- total request: 128 MiB, whichever type takes the file;
- per-file: unlimited except by total request (`0`);
- files in one request: 1,000, for `Vec<RpcFile>` and every other `RpcFile`
  parameter together;
- spill threshold: 256 KiB, for one file and for the small files of a request
  together;
- spill directory: operating-system temporary directory;
- a JSON payload, and the arguments sent beside a file, all of them together
  with their names: 1 MiB.

Overrides:

- `RAHTI_MAX_JSON`
- `RAHTI_MAX_UPLOAD`
- `RAHTI_MAX_FILE`, the bytes of one file
- `RAHTI_MAX_FILE_COUNT`, a number of files, where `0` is no limit
- `RAHTI_SPILL_THRESHOLD`
- `RAHTI_SPILL_DIR`

Each default is a constant (`rahti::DEFAULT_MAX_JSON`, `DEFAULT_MAX_UPLOAD`,
`DEFAULT_MAX_FILE`, `DEFAULT_MAX_FILE_COUNT`, `DEFAULT_SPILL_THRESHOLD`) and each variable's name one
too (`rahti::MAX_JSON_ENV`, `MAX_UPLOAD_ENV`, `MAX_FILE_ENV`,
`MAX_FILE_COUNT_ENV`, `SPILL_THRESHOLD_ENV`, `SPILL_DIR_ENV`). `rahti::max_json()`, `max_upload()`,
`max_file()`, `max_file_count()`, `spill_threshold()` and `spill_dir()` return the limits in
effect, read once and resolved as described below.

Values are byte counts; a value that is not a number is logged as a warning
and the default applies. The effective per-file limit never exceeds the total
request limit, and the JSON limit never exceeds it either. A payload, file or
request over its limit answers HTTP 413, and so do the arguments beside a
file; the 413 for arguments names both ways past it. Data the size of a file — a large graph, a document
— travels as one: an `RpcFile` parameter, passed a `Blob` from the browser
(`new Blob([JSON.stringify(graph)], { type: "application/json" })`), and
read with `serde_json::from_slice` on the server. Raise `RAHTI_MAX_JSON`
only when the arguments really are one object that large. Keep application-level content validation separate from
transport limits.

Where someone may choose a whole folder, send the files in groups. A request
with more than 1,000 answers 413 before the rest is read, and a group is also
what a progress bar can count:

```javascript
const all = [...input.files];
for (let at = 0; at < all.length; at += 500) {
    await pp.rpc("store", { files: all.slice(at, at + 500) });
    setSent(Math.min(at + 500, all.length));
}
```

A handler with a smaller limit of its own checks `files.len()` with
`rahti::Validator` and answers 422.

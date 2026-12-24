# Validation

## Boundary

Serde and Rust types validate the payload's shape before an RPC runs. An
`i32` parameter does not receive text, and a required parameter does not
receive a missing value. `rahti::Validator` handles the next layer: readable,
typed input that violates application rules.

Validation belongs at the handler boundary, before a database query, external
call, cache write, or other side effect. Database constraints remain the final
authority for invariants such as uniqueness when requests race.

## Input a Function Recurses On

A function that calls itself once per bracket, per level or per link of what
the browser sent overflows the stack on a long enough value: a parser of `((((` in a
development build, at about 1,000 brackets. That is no panic. It ends the whole server, for every visitor, and no
`Result`, error boundary or `spawn_blocking` catches it. Bound the length
before the function runs, in the function itself, so no caller can forget:

```rust
/// The longest formula, in bytes. The parser recurses once per bracket.
const MAX_FORMULA: usize = 500;

pub fn parse(source: &str) -> Result<Formula, String> {
    if source.len() > MAX_FORMULA {
        return Err(format!("A formula is at most {MAX_FORMULA} characters."));
    }
    // …
}
```

Walk a tree or a graph that came from the browser or the database with a
`Vec` of nodes still to visit and a set of those seen, not with a function
that calls itself: a row whose parent is itself never ends. The JSON an rpc
receives is already refused past 128 levels.

Bound the work as well: a list of 10,000 items that each cost a millisecond
holds a thread for ten seconds. Refuse the count with
`validator.check("items", items.len() <= 200, "…")`.

## Collecting Field Errors

```rust
use crate::rahti::{Result, Validator, rpc};

#[rpc]
pub async fn register(
    email: String,
    password: String,
    confirmation: String,
) -> Result<Account> {
    let email = email.trim().to_lowercase();

    let mut validator = Validator::new();
    validator
        .required("email", &email)
        .email("email", &email)
        .max_chars("email", &email, 254)
        .required("password", &password)
        .min_chars("password", &password, 10)
        .same("confirmation", &confirmation, "password", &password);
    validator.finish()?;

    create_account(email, password).await
}
```

Rules run in the order they are called and collect every failure. Messages are
grouped by field in deterministic field-name order. Content rules such as
`email`, `min_chars`, and `max_chars` skip an empty string; combine them with
`required` when empty input is invalid. Character-length rules count Unicode
characters, not UTF-8 bytes.

Built-in rules are:

| Rule | Purpose |
| --- | --- |
| `required(field, text)` | Reject blank or whitespace-only text |
| `required_option(field, &value)` | Reject `None` |
| `min_chars` / `max_chars` | Bound user-facing character length |
| `email` | Check plausible email syntax, not mailbox ownership |
| `same` | Require two text fields to match |
| `one_of` | Require a typed value to be in an allowed slice |
| `min_value` / `max_value` | Bound a typed comparable number or value |
| `check(field, passes, message)` | Add an application-defined synchronous rule |

## Field Names in Messages

A built-in rule's message names its field as a person reads it, not by the
wire name: `required("full_name", …)` writes "Full name is required.", and
`postalCode` reads as "Postal code". The message is still filed under the wire
name, `full_name`, which is what a form matches its inputs by. Give a field a
name of your own with `label`, before the rules that describe it — a clearer
word, or a translated one in a localized form:

```rust
let mut validator = Validator::new();
validator
    .label("email", "Email address")
    .required("email", &input.email)
    .email("email", &input.email)
    .required("full_name", &input.full_name);
// "Email address is required." and "Full name is required."
```

`rahti::validation::humanize(field)` is the default naming on its own:
separators become spaces, the first letter is capitalized, and an index in
`items[0].sku` is counted from one ("Items 1 sku"). Messages written with
`check` or `errors_mut().add` are the application's own text and are used as
written.

Use `errors_mut().add(field, message)` when a rule needs several steps. An
asynchronous rule is checked outside the fluent chain, then added to the same
bag:

```rust
let mut validator = Validator::new();
validator.required("slug", &slug);

if slug_exists(&slug).await? {
    validator
        .errors_mut()
        .add("slug", "That slug is already in use.");
}

validator.finish()?;
```

Do not treat a pre-query uniqueness check as sufficient. Keep the database
unique constraint and translate a constraint race into the appropriate
application error.

## Reusable Input Types

Implement `Validate` when one input's rules are used in several handlers:

```rust
use crate::rahti::{Validate, ValidationResult, Validator};

struct ProfileInput {
    name: String,
}

impl Validate for ProfileInput {
    fn validate(&self) -> ValidationResult {
        let mut validator = Validator::new();
        validator
            .required("name", &self.name)
            .max_chars("name", &self.name, 80);
        validator.finish()
    }
}
```

`validator.validated(value)` is the compact alternative when validation and
construction happen together: it consumes the validator and returns
`Ok(value)` when no rule failed. `ValidationErrors` can also be built directly;
it provides `add`, `has`, `field`, `first`, `fields`, `len`, `is_empty`, and
`into_result`. `add` panics on a field name that is empty, only whitespace,
or contains a NUL byte, and on a blank message. `Validator::errors()` reads
what has been collected so far.

## Error Contract

The status is `rahti::VALIDATION_STATUS`, `StatusCode::UNPROCESSABLE_ENTITY`.
`ValidationErrors` converts into `rahti::Error`, so `validator.finish()?`
works inside an RPC's ordinary `rahti::Result<T>` alongside database and
other errors. No second RPC result type is required.

The field map travels on two wires only: an RPC response, and a `route.rs`
handler that returns `Result<T, ValidationErrors>`, which answers the same
422 JSON body with `Cache-Control: no-store` and, while observability is
enabled, the `requestId`. A `ValidationErrors` converted into `rahti::Error` in a page
or a `route.rs` handler is a 422 page boundary or Problem Details response
carrying the summary without `errors`, and a `#[socket]` error frame carries
the summary alone.

An RPC validation failure returns HTTP 422 with a readable summary and every
field message:

```json
{
  "error": "Email is required. Password must be at least 10 characters.",
  "errors": {
    "email": ["Email is required."],
    "password": ["Password must be at least 10 characters."]
  }
}
```

PulsePoint rejects with a `PulsePoint.RuntimeRpcError`. Its `message` is the `error` summary,
`status` is `422`, and `errors` is the field map. Read a field directly in
the caller:

```javascript
try {
    await pp.rpc("save_profile", { email });
} catch (error) {
    if (error.status === 422) {
        setEmailError(error.errors.email?.[0] ?? "Check the email field.");
    } else {
        setStatus(error.message);
    }
}
```

### A reusable field

A form kit keeps the field map in the form's state and hands each field its
own message as a `{…}` prop. `Field` is a client component: `name` and
`label` are its Rust parameters, and `error` is the caller's `{…}` prop, an
`Option<Prop<String>>` that a tag may leave out. Fields written between the form's tags read the
writing file's state, however many components deep they are placed:

```rust
use crate::rahti::client::Prop;

#[component]
pub fn Field(name: &str, label: &str, error: Option<Prop<String>>) -> Html {
    html! {
        <label class="field">
            @{label}
            <input name=@{name} aria-invalid={pp.props.error ? "true" : "false"} />
            <small hidden={!pp.props.error}>{pp.props.error}</small>
        </label>
    }
}
```

```rust
html! {
    <form onsubmit={save(event)}>
        <Card title="Profile">
            <Field name="email" label="Email" error={errors.email?.[0]} />
            <Field name="display_name" label="Name" error={errors.display_name?.[0]} />
        </Card>
        <p hidden={!summary}>{summary}</p>
        <button>"Save"</button>
        <script>r##"
            const [errors, setErrors] = pp.state(/** @type {Record<string, string[]>} */ ({}));
            const [summary, setSummary] = pp.state("");

            async function save(event) {
                event.preventDefault();
                try {
                    await pp.rpc("save_profile", new FormData(event.currentTarget));
                    setErrors({});
                    setSummary("");
                } catch (failure) {
                    setErrors(failure.status === 422 ? failure.errors : {});
                    setSummary(failure.message);
                }
            }
        "##</script>
    </form>
}
```

The keys of `errors` are the Rust parameter names (or the names passed to
`Validator`), so a field's `name` and its message share one spelling. When
the fields are not written in the form's own markup — a field component
rendered by another component's code — provide the map through a context
instead (see "Context" in `pulsepoint-hooks.md`), and let each field read
`pp.context(token)[name]`.

The same shape is available for file uploads made with `onUploadProgress`.
Never place secrets, password values, tokens, query text, or database
diagnostics in validation messages.

Malformed JSON and values that cannot deserialize are HTTP 400 RPC wire
errors. HTTP 422 means the payload was structurally readable and business
validation ran.

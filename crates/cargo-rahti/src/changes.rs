//! What a release changed that an application has to act on.
//!
//! `cargo rahti upgrade` moves a project from the version that last touched
//! it to this one. A release in between may have changed what a construct
//! means, and code written from the documents at the old version then
//! behaves differently, or is refused, with nothing to say why. This table
//! is the why: each entry names the release, what it does now, what to
//! write, and the section that teaches it, and knows how to find the
//! construct in a project's source. `upgrade` prints the entries a project
//! crosses with the `file:line` of every use.
//!
//! An entry describes Rahti as it is in this version. A change a later
//! release replaced is rewritten to what holds now, so nobody is told to
//! write a form that no longer exists. `docs/conventions/changelog.md`, which
//! stays in this workspace and ships nowhere, is the same list as prose,
//! release by release, and a test holds every entry here to it.

use std::fs;
use std::path::{Path, PathBuf};

#[cfg(test)]
#[path = "tests/changes.rs"]
mod tests;

/// One change an application may have to act on.
pub(crate) struct Change {
    /// The release that made it.
    pub version: &'static str,
    /// What that release does, in one sentence. The changelog carries the
    /// same words.
    pub title: &'static str,
    /// What to write, or what to check.
    pub now: &'static str,
    /// The convention document and the heading in it that teach the form.
    pub document: &'static str,
    pub section: &'static str,
    /// How the places a project meets the change are found.
    pub uses: Uses,
}

/// Where a project meets a change.
///
/// A finder matches the construct the change is about, never the text
/// around it: a place listed under "Used in" is one to open and edit, and a
/// list that flags places needing no edit teaches its reader to skip it.
pub(crate) enum Uses {
    /// The lines of one source file that hold the construct, counted from
    /// one.
    Lines(fn(&str) -> Vec<usize>),
    /// The places found by reading the project as a whole, as `file:line`.
    Project(fn(&Path) -> Vec<String>),
    /// Nothing in source to search for. The words say where the project
    /// meets the change instead: a command's output, a file `upgrade` wrote,
    /// the checks the upgrade ends with.
    Elsewhere(&'static str),
}

/// What the checks `upgrade` ends with report, for a change they find at its
/// exact place.
const CLOSING_CHECKS: &str = "the checks this command ends with name each place";

/// Every such change, newest first.
pub(crate) const BREAKING: &[Change] = &[
    Change {
        version: "0.0.116",
        title: "A component file whose name is not snake_case is refused at the build",
        now: "Rename `NodeCard.rs` to `node_card.rs`; the component inside keeps its \
              PascalCase name, and the refusal names the file to rename to. The name compiled \
              before with a `non_snake_case` warning on the generated `mod.rs`.",
        document: "rendering-and-components.md",
        section: "Components",
        uses: Uses::Elsewhere(CLOSING_CHECKS),
    },
    Change {
        version: "0.0.112",
        title: "A runtime report that means the page is not what was written is a \
                `[PP-ERROR]`, and fails `cargo rahti status` and `check` for its route",
        now: "Fix the cause the message names: a `pp-ref` no script declares, an object \
              rendered as text, a `pp-for` over something that is not a list, a prop or \
              attribute expression that throws, a hook called conditionally, state set on \
              every render. A browser test that asserts `errors()` is empty now fails on \
              them too. `[PP-WARN]` is left for a page that is right.",
        document: "pulsepoint.md",
        section: "Reading a Runtime Message",
        uses: Uses::Elsewhere("`cargo rahti status`, after each page has loaded"),
    },
    Change {
        version: "0.0.112",
        title: "Fragment-rooted children that read a name of the block that wrote them fail \
                `cargo rahti status` and `check` for their route, `RAHTI_UNSCOPED_BINDING`",
        now: "Root the children in an element, `<Frame><i>{tick}</i></Frame>`, which reads \
              the writer's state, or pass the value as a prop. `<Frame><><i>{tick}</i></></Frame>` \
              reads `Frame`'s scope and always threw in the browser.",
        document: "pulsepoint.md",
        section: "Names a Block Can Read",
        uses: Uses::Elsewhere(
            "`cargo rahti status` after each page has rendered, and \
             `rahti::testing::render_errors()` in a test",
        ),
    },
    Change {
        version: "0.0.112",
        title: "A template built in a `let` inside a `#[component]` belongs to that component",
        now: "Children such a template writes between another component's tags read the \
              component's own state. They used to be given to the block of the file the \
              component is written in, which in a page file is the page. Declare the name \
              in the component's script, or pass it as a prop.",
        document: "pulsepoint.md",
        section: "Names a Block Can Read",
        uses: Uses::Elsewhere("`cargo rahti status`, after each page has loaded"),
    },
    Change {
        version: "0.0.112",
        title: "An application's own client modules are imported by `public/js/app.js`, and \
                `public/js/main.js` is the scaffold's",
        now: "Move each import you added to `public/js/main.js` into `public/js/app.js`, by \
              the same relative path, then take the scaffold's `main.js` back with `cargo \
              rahti upgrade --force public/js/main.js`. `main.js` imports `app.js` before the \
              first mount, and an edited `main.js` is yours and is no longer kept current.",
        document: "pulsepoint.md",
        section: "Shared Client Helpers",
        uses: Uses::Project(imports_its_own_modules_in_main_js),
    },
    Change {
        version: "0.0.111",
        title: "`cargo rahti check` fails on a `.rs` file under `src/tests/` that no `mod` \
                line declares",
        now: "Declare the file with `mod name;` in the `mod.rs` beside it, or delete it: a \
              file no module declares is not compiled, and its tests never ran.",
        document: "testing.md",
        section: "Where Tests Live",
        uses: Uses::Elsewhere(CLOSING_CHECKS),
    },
    Change {
        version: "0.0.111",
        title: "A route that reported an error before the last restart fails `cargo rahti \
                status` and `check` until it is loaded again, `unresolved`",
        now: "Reload the route after a restart; a fixed page clears it, and so does deleting \
              the page. A script reads `browser.unresolved` in `status --json`.",
        document: "diagnostics.md",
        section: "What the Verdict Covers",
        uses: Uses::Elsewhere("`cargo rahti status`, after a restart"),
    },
    Change {
        version: "0.0.111",
        title: "`status --json` lists each distinct browser error once, and `note[hidden]` is \
                `note[no-frame]` with a `cause`",
        now: "Read `browser.problems[]` as `{level, message, count, routes, at, expression, \
              file, frames, lastAtMs}`, and a note's `routes`; `browser.note`, a problem's \
              `route` and `atMs`, and the note code `hidden` are gone.",
        document: "diagnostics.md",
        section: "How Problems Are Listed",
        uses: Uses::Elsewhere("whatever of yours reads `status --json`"),
    },
    Change {
        version: "0.0.111",
        title: "A binding rendered in a block whose script does not declare the name it reads \
                fails `cargo rahti status` and `check` for its route, `RAHTI_UNSCOPED_BINDING`",
        now: "A template built on its own, in a `let` or a helper function, reads the block \
              that renders it. Write it inside the markup of the block whose state it reads, \
              or hand the value on as a prop. The error names the binding's `file.rs:line` as \
              the page renders, in a build with debug assertions.",
        document: "pulsepoint.md",
        section: "Names a Block Can Read",
        uses: Uses::Elsewhere(
            "`cargo rahti status` after each page has rendered, and \
             `rahti::testing::render_errors()` in a test",
        ),
    },
    Change {
        version: "0.0.111",
        title: "A template written inside a server value of a block's markup is checked against \
                that block's script",
        now: "In `@{if admin { html! { … } } else { Html::empty() }}` a binding or handler that \
              reads a name the block's script does not declare is refused, \
              `RAHTI_UNKNOWN_NAME`. Declare the name in that script, or pass it as a prop.",
        document: "pulsepoint.md",
        section: "Names a Block Can Read",
        uses: Uses::Elsewhere(CLOSING_CHECKS),
    },
    Change {
        version: "0.0.111",
        title: "A `macro_rules!` repetition `$(…)*` inside a `{…}` binding is refused, \
                `RAHTI_MACRO_VARIABLE`",
        now: "Pass the whole binding as one `tt` variable, `title=$title`, and call the macro \
              with the braces: `row!({items[0]?.name})`. A single variable inside a binding, \
              `{points[$i]?.x}`, is substituted.",
        document: "rendering-and-components.md",
        section: "Templates",
        uses: Uses::Elsewhere(CLOSING_CHECKS),
    },
    Change {
        version: "0.0.111",
        title: "`upgradedWith` in `rahti.config.json` is the version `cargo rahti upgrade` last \
                brought the project to, and `createdWith` is never rewritten",
        now: "Read `upgradedWith` for the version a project is at, falling back to \
              `createdWith` in a project no upgrade has touched.",
        document: "configuration-and-tooling.md",
        section: "Scaffold CLI",
        uses: Uses::Elsewhere("rahti.config.json, which `cargo rahti upgrade` writes"),
    },
    Change {
        version: "0.0.111",
        title: "`cargo rahti upgrade` ends with the build, formatting, script-type and reuse \
                checks, and exits 1 when the upgraded project fails one",
        now: "A script that runs `upgrade` reads exit 1 as \"applied, with problems to fix\"; \
              the files are written either way.",
        document: "configuration-and-tooling.md",
        section: "Scaffold CLI",
        uses: Uses::Elsewhere("this command's own exit code"),
    },
    Change {
        version: "0.0.109",
        title: "`pp-style` is refused: a dynamic style is the `style` attribute, bound to CSS \
                text",
        now: "Write `style={\"width: \" + width + \"px\"}`. Declarations that never change \
              are part of the same string; a static `style` beside the binding is not merged \
              in.",
        document: "pulsepoint.md",
        section: "Template syntax",
        uses: Uses::Lines(writes_pp_style),
    },
    Change {
        version: "0.0.109",
        title: "`pp-spread={...object}` is refused: an object is spread as `{...object}`, \
                where an attribute name goes",
        now: "Write `<span {...object}>`, once per element. A component tag takes no spread: \
              pass the object as one named prop and write `{...pp.props.name}` on an element \
              inside the component.",
        document: "pulsepoint.md",
        section: "Template syntax",
        uses: Uses::Lines(writes_pp_spread),
    },
    Change {
        version: "0.0.108",
        title: "`cargo rahti status` exits 1 when a page loaded under this boot reported an \
                error or the job store failed, and 0 whenever nothing failed",
        now: "A script that branches on the exit code reads it as the report's `ok`; \
              `status --json` carries `ok`, `failures` and `notes`.",
        document: "diagnostics.md",
        section: "What `status` Exits With",
        uses: Uses::Elsewhere("`cargo rahti status`, after the pages are loaded"),
    },
    Change {
        version: "0.0.108",
        title: "An `<img>` that fails to load is an error of its page, and fails `cargo rahti \
                status`",
        now: "A placeholder is an image that loads: a real file, or no `<img>` until there \
              is a URL. `src={url || null}`, an empty `src` and `\"data:,\"` each fail to load.",
        document: "pulsepoint.md",
        section: "Value Rendering",
        uses: Uses::Lines(writes_an_image_that_cannot_load),
    },
    Change {
        version: "0.0.108",
        title: "`buildOutput.large` is gone from `status --json` and MCP `server_status`",
        now: "Read the `build-output` entry of the report's `notes`, said past \
              `buildOutput.warnAtGiB` (5 by default) in rahti.config.json.",
        document: "configuration-and-tooling.md",
        section: "Build output",
        uses: Uses::Elsewhere("whatever of yours reads `status --json`"),
    },
    Change {
        version: "0.0.108",
        title: "`rahti::browser::Browser::goto` is an error on a page that gets no animation \
                frame",
        now: "A browser test loads a page that is shown, and does not replace \
              `requestAnimationFrame` before `goto` returns.",
        document: "testing.md",
        section: "A Hidden Page Runs No Animation Frames",
        uses: Uses::Lines(replaces_animation_frames),
    },
    Change {
        version: "0.0.107",
        title: "A `{…}` binding spread with `@{..bindings}` in a block that has a `<script>` is \
                a prop of the component",
        now: "Nothing to edit where the element that spreads writes no handler of its own: \
              the caller's scope evaluates the binding and a click runs what the caller \
              wrote. A handler of the component's own on that element goes after the spread \
              and calls the caller's, `pp.props.onchange?.(event)`; the spread is written as \
              a plain name, `@{..bindings}`.",
        document: "rendering-and-components.md",
        section: "Passing everything to the input",
        uses: Uses::Lines(spreads_bindings_beside_its_own_handler),
    },
    Change {
        version: "0.0.104",
        title: "`cargo rahti check` fails on client code written twice, \
                `RAHTI_DUPLICATE_CLIENT_CODE`",
        now: "Keep one copy: a function goes in a module under `public/js/` that both \
              scripts import, and a block of markup with its handlers becomes a component.",
        document: "pulsepoint.md",
        section: "Shared Client Helpers",
        uses: Uses::Elsewhere(CLOSING_CHECKS),
    },
    Change {
        version: "0.0.104",
        title: "`cargo rahti fmt` formats `html!` markup after rustfmt, and `cargo rahti check` \
                fails on a file it would change",
        now: "Run `cargo rahti fmt` once and keep its output; it replaces `cargo fmt` for the \
              application.",
        document: "configuration-and-tooling.md",
        section: "Formatting authored markup",
        uses: Uses::Elsewhere(CLOSING_CHECKS),
    },
    Change {
        version: "0.0.102",
        title: "The error a `try` around `pp.rpc` catches is typed: its `errors` is \
                `Record<string, string[]>`",
        now: "Read one field's first message as `error.errors.email?.[0]`, and give a state \
              that holds them the same type, `pp.state(/** @type {Record<string, string[]>} \
              */ ({}))`.",
        document: "pulsepoint.md",
        section: "Typed Scripts",
        uses: Uses::Elsewhere(CLOSING_CHECKS),
    },
    Change {
        version: "0.0.98",
        title: "The root `not-found.rs` is rendered under the auth guard",
        now: "An unknown URL beneath a private route sends a signed-out visitor to sign in, \
              and answers 404 to a signed-in one. A test of the 404 page signs in first, or \
              asks for a URL under a public route.",
        document: "authentication.md",
        section: "Reading the session",
        uses: Uses::Project(expects_a_404_under_a_private_policy),
    },
    Change {
        version: "0.0.98",
        title: "Fragment-rooted (`<>…</>`) children written between component tags read the \
                scope of the component that finally places them",
        now: "Read that component's `pp.props` in such children, or root them in an element \
              so that they read the block that writes them.",
        document: "pulsepoint.md",
        section: "Names a Block Can Read",
        uses: Uses::Lines(fragment_children_with_a_binding),
    },
    Change {
        version: "0.0.98",
        title: "An rpc POST to a page that declares no rpc answers 404, where it answered 405",
        now: "Expect `StatusCode::NOT_FOUND` for a function name the page does not declare, \
              on every page of an application that has an `#[rpc]` anywhere.",
        document: "rpc-and-uploads.md",
        section: "Client Options",
        uses: Uses::Lines(expects_method_not_allowed),
    },
];

/// The lines where an element spreads a `Bindings` parameter and also writes
/// a handler of its own, in a component whose own block has a `<script>` —
/// and the spreads there that are not a plain name. Those are the spreads to
/// look at; every other one needs no edit.
///
/// Read component by component: a `<script>` elsewhere in the file belongs
/// to another block, and says nothing about this one.
fn spreads_bindings_beside_its_own_handler(source: &str) -> Vec<usize> {
    let mut found = Vec::new();
    for (name, body) in components_taking_bindings(source) {
        let text = &source[body.clone()];
        if !text.contains("<script>") {
            continue;
        }
        let spread = format!("@{{..{name}");
        for (at, _) in text.match_indices(&spread) {
            let after = &text[at + spread.len()..];
            // `@{..bindings_of_the_field}` is another name, not this one.
            if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let plain = after.starts_with('}');
            let own_handler = enclosing_tag(text, at).is_some_and(writes_a_handler);
            if !plain || own_handler {
                found.push(line_of(source, body.start + at));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Each function that takes a `Bindings` parameter: the parameter's name and
/// the span of the function's body.
fn components_taking_bindings(source: &str) -> Vec<(&str, std::ops::Range<usize>)> {
    let mut components = Vec::new();
    for (at, _) in source.match_indices(": Bindings") {
        let before = &source[..at];
        let start = before
            .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
            .map_or(0, |at| at + 1);
        let name = &before[start..];
        if name.is_empty() {
            continue;
        }
        // The body opens at the first brace after the parameter list.
        let Some(open) = source[at..].find('{').map(|open| at + open) else {
            continue;
        };
        let mut depth = 0usize;
        let mut end = source.len();
        for (offset, c) in source[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        components.push((name, open..end));
    }
    components
}

/// The opening tag that holds byte `at` of `markup`, from its `<` to its
/// `>`, with the braces of its bindings skipped.
fn enclosing_tag(markup: &str, at: usize) -> Option<&str> {
    let mut depth = 0usize;
    let mut start = None;
    // Back to the `<` that opened the tag: the nearest one outside a `{…}`.
    for (index, c) in markup[..at].char_indices().rev() {
        match c {
            '}' => depth += 1,
            '{' => depth = depth.saturating_sub(1),
            '<' if depth == 0 => {
                start = Some(index);
                break;
            }
            '>' if depth == 0 => return None,
            _ => {}
        }
    }
    let start = start?;
    let mut depth = 0usize;
    for (offset, c) in markup[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            '>' if depth == 0 => return Some(&markup[start..start + offset + 1]),
            _ => {}
        }
    }
    None
}

/// Whether an opening tag writes an `on…={…}` handler.
fn writes_a_handler(tag: &str) -> bool {
    tag.split_whitespace().any(|attribute| {
        attribute.strip_prefix("on").is_some_and(|rest| {
            rest.split_once("={")
                .is_some_and(|(event, _)| event.chars().all(|c| c.is_ascii_lowercase()))
        })
    })
}

/// The line of byte `at`, counted from one.
fn line_of(source: &str, at: usize) -> usize {
    source[..at].matches('\n').count() + 1
}

/// The `<>` lines that open fragment-rooted children: a fragment written
/// directly inside a component's tags, with a `{…}` binding in it.
fn fragment_children_with_a_binding(source: &str) -> Vec<usize> {
    let lines: Vec<&str> = source.lines().collect();
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if line.trim() != "<>" {
            continue;
        }
        let Some(parent) = lines[..at]
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
        else {
            continue;
        };
        let parent = parent.trim();
        let component_tag = parent
            .strip_prefix('<')
            .is_some_and(|tag| tag.starts_with(|c: char| c.is_ascii_uppercase()))
            && parent.ends_with('>')
            && !parent.ends_with("/>");
        if !component_tag {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let close = lines[at + 1..].iter().position(|line| {
            line.trim() == "</>" && line.len() - line.trim_start().len() == indent
        });
        let end = close.map_or(lines.len(), |close| at + 1 + close);
        if lines[at + 1..end]
            .iter()
            .any(|line| binds_a_client_value(line))
        {
            found.push(at + 1);
        }
    }
    found
}

/// Whether a line of markup holds a `{…}` binding: a brace that is not a
/// server value's, `@{…}`.
fn binds_a_client_value(line: &str) -> bool {
    line.match_indices('{')
        .any(|(at, _)| !line[..at].ends_with('@'))
}

/// The lines of `public/js/main.js` that import a module the scaffold's
/// `main.js` does not: the application's own.
fn imports_its_own_modules_in_main_js(root: &Path) -> Vec<String> {
    const ENTRY: &str = "public/js/main.js";
    const SCAFFOLD: [&str; 4] = [
        "./pp-reactive-v2.min.js",
        "../_rahti/client.js",
        "./tailwind-merge.mjs",
        "./app.js",
    ];
    let Ok(source) = fs::read_to_string(root.join(ENTRY)) else {
        return Vec::new();
    };
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let line = line.trim_start();
            line.starts_with("import ")
                && !SCAFFOLD
                    .iter()
                    .any(|module| line.contains(&format!("\"{module}\"")))
        })
        .map(|(index, _)| format!("{ENTRY}:{}", index + 1))
        .collect()
}

/// The test lines that expect `404 Not Found` from a request made without a
/// session, in a project whose policy makes every route private: the tests
/// an unknown URL now answers with a redirect to sign in. A test that signs
/// in still gets its 404 and is not listed.
fn expects_a_404_under_a_private_policy(root: &Path) -> Vec<String> {
    let private = fs::read_to_string(root.join("src/auth.rs")).is_ok_and(|policy| {
        policy.lines().any(|line| {
            let line = line.trim();
            !line.starts_with("//") && line.contains("all_private") && line.contains("true")
        })
    });
    if !private {
        return Vec::new();
    }
    places(root, &["src/tests", "tests"], expects_a_404_signed_out)
}

/// The lines of a test file that expect `StatusCode::NOT_FOUND` in a
/// function that never mentions a session: no sign-in, cookie or login.
fn expects_a_404_signed_out(source: &str) -> Vec<usize> {
    let lines: Vec<&str> = source.lines().collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let opens_a_function = |line: &str| {
        let line = line.trim_start();
        let line = line.strip_prefix("pub(crate) ").unwrap_or(line);
        let line = line.strip_prefix("pub ").unwrap_or(line);
        let line = line.strip_prefix("async ").unwrap_or(line);
        line.starts_with("fn ")
    };
    let mentions_a_session = |line: &str| {
        let line = line.to_ascii_lowercase();
        ["sign", "session", "cookie", "login", "log_in", "auth"]
            .iter()
            .any(|word| line.contains(word))
    };
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if !line.contains("StatusCode::NOT_FOUND") {
            continue;
        }
        // The function the line is in: from the nearest `fn` above it that
        // is indented less, to the next line indented no more than that `fn`.
        let Some(start) = (0..at)
            .rev()
            .find(|above| opens_a_function(lines[*above]) && indent(lines[*above]) < indent(line))
        else {
            found.push(at + 1);
            continue;
        };
        let depth = indent(lines[start]);
        let end = (at + 1..lines.len())
            .find(|below| {
                let text = lines[*below];
                !text.trim().is_empty() && indent(text) <= depth && text.trim() != "}"
            })
            .unwrap_or(lines.len());
        if !lines[start..end]
            .iter()
            .any(|line| mentions_a_session(line))
        {
            found.push(at + 1);
        }
    }
    found
}

/// The lines that give an image a source that cannot load: `"data:,"`, or a
/// `src` bound to a value that falls back to `null` or to nothing.
fn writes_an_image_that_cannot_load(source: &str) -> Vec<usize> {
    lines_with(source, |line| {
        line.contains("\"data:,\"")
            || line.split("src={").skip(1).any(|binding| {
                let binding = binding.split('}').next().unwrap_or(binding);
                [
                    "|| null", "?? null", ": null", "|| \"\"", "?? \"\"", ": \"\"",
                ]
                .iter()
                .any(|fallback| binding.trim_end().ends_with(fallback))
            })
    })
}

/// The lines that expect `405 Method Not Allowed`.
fn expects_method_not_allowed(source: &str) -> Vec<usize> {
    lines_with(source, |line| line.contains("METHOD_NOT_ALLOWED"))
}

/// The lines that name the `pp-style` attribute, in markup or in a set of
/// attributes built in Rust.
fn writes_pp_style(source: &str) -> Vec<usize> {
    lines_with(source, |line| line.contains("pp-style"))
}

/// The lines that name the `pp-spread` attribute.
fn writes_pp_spread(source: &str) -> Vec<usize> {
    lines_with(source, |line| line.contains("pp-spread"))
}

/// The lines of a test that assign `requestAnimationFrame`.
fn replaces_animation_frames(source: &str) -> Vec<usize> {
    lines_with(source, |line| {
        line.split("requestAnimationFrame").skip(1).any(|after| {
            after.trim_start().starts_with('=') && !after.trim_start().starts_with("==")
        })
    })
}

fn lines_with(source: &str, matches: impl Fn(&str) -> bool) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| matches(line))
        .map(|(at, _)| at + 1)
        .collect()
}

/// `0.0.107` as numbers that compare the way versions do. `None` for
/// anything else, such as a project that records no version.
fn parse(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The changes a project moving from `from` to `to` crosses: later than
/// `from`, and no later than `to`. A project that records no version
/// crosses every one.
pub(crate) fn crossed(from: &str, to: &str) -> Vec<&'static Change> {
    let from = parse(from).unwrap_or((0, 0, 0));
    let Some(to) = parse(to) else {
        return Vec::new();
    };
    BREAKING
        .iter()
        .filter(|change| parse(change.version).is_some_and(|at| at > from && at <= to))
        .collect()
}

/// Every place under `src/` and `tests/` that uses what `change` changed, as
/// `file:line` relative to the project. `None` for a change that is not
/// found by searching source.
pub(crate) fn uses(root: &Path, change: &Change) -> Option<Vec<String>> {
    match change.uses {
        Uses::Lines(find) => Some(places(root, &["src", "tests"], find)),
        Uses::Project(find) => Some(find(root)),
        Uses::Elsewhere(_) => None,
    }
}

/// The lines `find` names in every Rust file under `directories`, as
/// `file:line` relative to the project.
fn places(root: &Path, directories: &[&str], find: impl Fn(&str) -> Vec<usize>) -> Vec<String> {
    let mut files = Vec::new();
    for directory in directories {
        rust_files(&root.join(directory), &mut files);
    }
    let mut found = Vec::new();
    for file in files {
        let Ok(source) = fs::read_to_string(&file) else {
            continue;
        };
        let name = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        found.extend(
            find(&source)
                .into_iter()
                .map(|line| format!("{name}:{line}")),
        );
    }
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// What `upgrade` says about the releases a project crosses: each change,
/// where the project uses it, what to write, and where that is taught. Empty
/// when the project crosses none.
pub(crate) fn report(root: &Path, from: &str, to: &str) -> String {
    let crossed = crossed(from, to);
    if crossed.is_empty() {
        return String::new();
    }
    let since = if parse(from).is_some() {
        format!("since cargo-rahti {from}")
    } else {
        format!("up to cargo-rahti {to}")
    };
    let mut out = format!("  Changes to act on {since}:\n\n");
    for change in crossed {
        out.push_str(&format!("  {}  {}.\n", change.version, change.title));
        // Every entry says where the project meets it, so that a list with
        // no place under it reads as "searched, and found nothing" and never
        // as "not searched".
        match (&change.uses, uses(root, change).as_deref()) {
            (Uses::Elsewhere(place), _) => {
                out.push_str(&format!("    Not in source: {place}.\n"));
            }
            (_, None | Some([])) => out.push_str("    Used in: no file of this project.\n"),
            (_, Some(places)) => {
                for (at, place) in places.iter().enumerate() {
                    let label = if at == 0 { "Used in:" } else { "        " };
                    out.push_str(&format!("    {label} {place}\n"));
                }
            }
        }
        out.push_str(&format!("    Now: {}\n", change.now));
        out.push_str(&format!(
            "    Read: \"{}\" in docs/conventions/{}\n\n",
            change.section, change.document
        ));
    }
    out.push_str(
        "  Rahti keeps no replaced form working: write the current one. What an\n  \
         application builds on is in docs/conventions/stability.md.\n\n",
    );
    out
}

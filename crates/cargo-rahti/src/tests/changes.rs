use super::*;
use crate::templates as t;

const WRAPPER: &str = r###"
#[component]
pub fn DateInput(name: &str, bindings: Bindings) -> Html {
    html! {
        <span class="date-input">
            <input type="date" name=@{name} @{..bindings} onclick={toggle(event)} />
            <script>r##"
                function toggle(event) {}
            "##</script>
        </span>
    }
}
"###;

/// Only a spread that needs a look is listed: one beside a handler of the
/// component's own, in a component whose own block has a `<script>`.
#[test]
fn a_spread_beside_the_components_own_handler_is_found_at_its_line() {
    assert_eq!(spreads_bindings_beside_its_own_handler(WRAPPER), [6]);
    // Under the name the component gave the parameter.
    let renamed = WRAPPER.replace("bindings", "caller");
    assert_eq!(spreads_bindings_beside_its_own_handler(&renamed), [6]);
    // A spread that is not a plain name is refused at render.
    let cloned = WRAPPER.replace(
        "@{..bindings} onclick={toggle(event)}",
        "@{..bindings.clone()}",
    );
    assert_eq!(spreads_bindings_beside_its_own_handler(&cloned), [6]);
    // An attribute set is data, not a caller's bindings.
    let attrs = "fn F(attrs: Attrs) { <input @{..attrs} /> <script>r##\"\"##</script> }";
    assert!(spreads_bindings_beside_its_own_handler(attrs).is_empty());
}

/// A spread that needs no edit is not listed, whatever else its file holds.
#[test]
fn a_spread_that_needs_no_edit_is_not_listed() {
    // No handler of the component's own on the element: a click runs what
    // the caller wrote, with nothing to change.
    let plain = WRAPPER.replace(" onclick={toggle(event)}", "");
    assert!(spreads_bindings_beside_its_own_handler(&plain).is_empty());
    // A handler on another element of the same component is its own affair.
    let elsewhere = WRAPPER.replace(
        "@{..bindings} onclick={toggle(event)} />",
        "@{..bindings} />\n            <button onclick={toggle(event)}>\"Open\"</button>",
    );
    assert!(spreads_bindings_beside_its_own_handler(&elsewhere).is_empty());
    // A comparison inside a binding does not end the tag early.
    let compared = WRAPPER.replace(
        "@{..bindings} onclick",
        "hidden={count > 1} @{..bindings} onclick",
    );
    assert_eq!(spreads_bindings_beside_its_own_handler(&compared), [6]);

    // A component with no script renders in its caller's scope; a `<script>`
    // in another component of the same file is not this one's.
    let two = r###"
#[component]
pub fn Wrap(bindings: Bindings) -> Html {
    html! {
        <div @{..bindings} onclick={log()}></div>
    }
}

#[component]
pub fn Counter() -> Html {
    html! {
        <div>
            <button onclick={add()}>"Add"</button>
            <script>r##"
                function add() {}
            "##</script>
        </div>
    }
}
"###;
    assert!(spreads_bindings_beside_its_own_handler(two).is_empty());
}

/// Fragment-rooted children are found where they are written between a
/// component's tags and bind a client value; a root fragment is not children.
#[test]
fn fragment_children_that_bind_a_value_are_found() {
    let source = r###"
fn page() -> Html {
    html! {
        <>
            <Panel title="One">
                <>
                    <span>{heading}</span>
                </>
            </Panel>
            <Panel title="Two">
                <>
                    <span>@{server}</span>
                </>
            </Panel>
            <Panel title="Three">
                <span>{heading}</span>
            </Panel>
        </>
    }
}
"###;
    assert_eq!(fragment_children_with_a_binding(source), [6]);
}

/// A test that expects 404 is listed only in a project whose policy makes
/// an unknown URL private.
#[test]
fn a_404_test_is_found_under_an_all_private_policy() {
    let root = std::env::temp_dir().join(format!("rahti-changes-404-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/tests")).unwrap();
    fs::write(
        root.join("src/tests/pages.rs"),
        "fn t() {\n    assert_eq!(status, StatusCode::NOT_FOUND);\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app.rs"),
        "const X: StatusCode = StatusCode::NOT_FOUND;",
    )
    .unwrap();

    fs::write(root.join("src/auth.rs"), "    // all_private: true,\n").unwrap();
    assert!(expects_a_404_under_a_private_policy(&root).is_empty());
    fs::write(root.join("src/auth.rs"), "        all_private: true,\n").unwrap();
    assert_eq!(
        expects_a_404_under_a_private_policy(&root),
        ["src/tests/pages.rs:2"]
    );
    let _ = fs::remove_dir_all(root);

    // A test that signs in still gets its 404: only the request made with no
    // session is listed, function by function.
    let suite = "\
#[tokio::test]
async fn another_tenants_workspace_is_a_404() {
    let mut browser = signed_in(ADA).await;
    for (url, want) in [
        (\"/w/globex\", StatusCode::NOT_FOUND),
        (\"/w/nowhere\", StatusCode::NOT_FOUND),
    ] {}
}

#[tokio::test]
async fn an_unknown_url_is_the_404_page() {
    let res = get(\"/nowhere\").await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
}

async fn with_a_cookie() {
    let res = get_with(\"/nowhere\", &cookie).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
}
";
    assert_eq!(expects_a_404_signed_out(suite), [13]);

    // An image source that cannot load, and ones that can.
    assert_eq!(
        writes_an_image_that_cannot_load(
            "<img src={avatar || null} />\n<img src={avatar || \"data:,\"} />\n\
             <img src={avatar ? avatar : placeholder} />\n<a href={next || null}>\n\
             <img src={avatar ?? \"\"} />"
        ),
        [1, 2, 5]
    );
    assert_eq!(
        expects_method_not_allowed("a\nassert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);"),
        [2]
    );
}

#[test]
fn the_style_alias_and_the_spread_attribute_are_found_at_their_lines() {
    let markup = "<p
    pp-style={css}
    style={css}
    pp-spread={...rest}
    {...rest}
/>";
    assert_eq!(writes_pp_style(markup), [2]);
    assert_eq!(writes_pp_spread(markup), [4]);
    // A set of attributes built in Rust names it too.
    assert_eq!(writes_pp_style("Attrs::new().set(\"pp-style\", css)"), [1]);
}

#[test]
fn a_test_that_replaces_animation_frames_is_found() {
    assert_eq!(
        replaces_animation_frames("a\nwindow.requestAnimationFrame = () => 0;\n"),
        [2]
    );
    assert!(replaces_animation_frames("requestAnimationFrame(tick);").is_empty());
    assert!(replaces_animation_frames("if (requestAnimationFrame === undefined) {}").is_empty());
}

#[test]
fn a_project_crosses_the_releases_after_its_own_and_up_to_this_one() {
    let versions = |from: &str, to: &str| -> Vec<&str> {
        crossed(from, to)
            .iter()
            .map(|change| change.version)
            .collect()
    };
    assert!(versions("0.0.107", "0.0.107").is_empty());
    assert_eq!(versions("0.0.106", "0.0.107"), ["0.0.107"]);
    assert!(versions("0.0.105", "0.0.108").contains(&"0.0.107"));
    assert!(versions("0.0.105", "0.0.108").contains(&"0.0.108"));
    assert!(versions("0.0.108", "0.0.108").is_empty());
    // `0.0.99` is earlier than `0.0.107`: versions compare as numbers.
    assert!(versions("0.0.99", "0.0.107").contains(&"0.0.107"));
    // A project that records no version is told everything.
    assert_eq!(
        versions("an unknown version", "9.9.9").len(),
        BREAKING.len()
    );
    assert_eq!(versions("0.0.108", "0.0.109"), ["0.0.109", "0.0.109"]);
    // The releases a 0.0.97 scaffold crosses include the oldest recorded.
    assert!(versions("0.0.97", "0.0.110").contains(&"0.0.98"));
    assert!(!versions("0.0.98", "0.0.110").contains(&"0.0.98"));
}

/// The report names the file and line, what to write, and where to read.
#[test]
fn an_upgrade_names_each_file_that_uses_a_changed_construct() {
    let root = std::env::temp_dir().join(format!("rahti-changes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::write(root.join("src/components/date_input.rs"), WRAPPER).unwrap();
    fs::write(root.join("src/components/plain.rs"), "fn x() {}").unwrap();

    let said = report(&root, "0.0.105", "0.0.107");
    assert!(
        said.contains("Changes to act on since cargo-rahti 0.0.105:"),
        "{said}"
    );
    assert!(
        said.contains("  0.0.107  A `{…}` binding spread with `@{..bindings}` in a block"),
        "{said}"
    );
    assert!(
        said.contains("    Used in: src/components/date_input.rs:6\n"),
        "{said}"
    );
    assert!(
        said.contains(
            "    Read: \"Passing everything to the input\" in \
             docs/conventions/rendering-and-components.md"
        ),
        "{said}"
    );
    assert!(said.contains("docs/conventions/stability.md"), "{said}");
    assert!(!said.contains("changelog"), "{said}");
    assert!(!said.contains("0.0.108"), "{said}");

    // A change the project does not use still says so, and one that is not
    // in source names no file.
    fs::remove_file(root.join("src/components/date_input.rs")).unwrap();
    let said = report(&root, "0.0.105", "0.0.108");
    assert!(
        said.contains("    Used in: no file of this project.\n"),
        "{said}"
    );
    assert!(said.contains("`cargo rahti status` exits 1"), "{said}");
    // A change that is not in source says where it is met, so no entry is
    // left looking unsearched.
    assert!(
        said.contains("    Not in source: `cargo rahti status`, after the pages are loaded.\n"),
        "{said}"
    );
    for entry in said
        .split("\n\n")
        .filter(|entry| entry.contains("    Now: "))
    {
        assert!(
            entry.contains("    Used in: ") || entry.contains("    Not in source: "),
            "{entry}"
        );
    }

    assert_eq!(report(&root, "0.0.108", "0.0.108"), "");
    let _ = fs::remove_dir_all(root);
}

fn shipped(document: &str) -> &'static str {
    t::CORE_DOCS
        .iter()
        .find(|(name, _)| *name == document)
        .map(|(_, text)| *text)
        .unwrap_or_else(|| panic!("{document} is not a shipped document"))
}

/// Every entry is in the changelog under its release, in the same words, and
/// points at a heading that exists.
#[test]
fn every_change_is_in_the_changelog_and_names_a_real_section() {
    let changelog = include_str!("../../../../docs/conventions/changelog.md");
    for change in BREAKING {
        let release = changelog
            .split("\n## ")
            .find(|release| release.starts_with(change.version))
            .unwrap_or_else(|| panic!("changelog.md has no `## {}`", change.version));
        assert!(
            release.contains("### Breaking"),
            "{} has no Breaking section",
            change.version
        );
        let flat = release.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains(change.title),
            "changelog.md, {}: missing `{}`",
            change.version,
            change.title
        );
        let document = shipped(change.document);
        assert!(
            document
                .lines()
                .any(|line| line.trim_start_matches('#').trim() == change.section
                    && line.starts_with('#')),
            "{} has no heading `{}`",
            change.document,
            change.section
        );
    }
}

#[test]
fn changes_are_listed_newest_first() {
    let versions: Vec<_> = BREAKING
        .iter()
        .map(|change| parse(change.version))
        .collect();
    assert!(versions.iter().all(Option::is_some));
    assert!(versions.windows(2).all(|pair| pair[0] >= pair[1]));
}

#[test]
fn an_import_added_to_main_js_is_found_and_the_scaffolds_are_not() {
    let root = std::env::temp_dir().join(format!("rahti-changes-main-js-{}", std::process::id()));
    let js = root.join("public/js");
    std::fs::create_dir_all(&js).unwrap();
    std::fs::write(
        js.join("main.js"),
        "import \"./pp-reactive-v2.min.js\";\nimport \"../_rahti/client.js\";\n\
         import { twMerge } from \"./tailwind-merge.mjs\";\nimport \"./format.js\";\n\
         import \"./app.js\";\n",
    )
    .unwrap();
    assert_eq!(
        imports_its_own_modules_in_main_js(&root),
        ["public/js/main.js:4"]
    );
    assert!(imports_its_own_modules_in_main_js(&root.join("absent")).is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

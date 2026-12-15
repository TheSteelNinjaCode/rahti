use super::*;
use std::path::PathBuf;

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-duplicates-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/app")).unwrap();
    root
}

fn page(root: &Path, route: &str, script: &str) {
    let dir = root.join("src/app").join(route);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("page.rs"),
        format!(
            "pub async fn page() -> Html {{\n    html! {{\n        <main>\n            <script>r##\"\n{script}\n            \"##</script>\n        </main>\n    }}\n}}\n"
        ),
    )
    .unwrap();
}

const PAGE_OF: &str = "                function pageOf(rows, at) {\n                    return rows.slice((at - 1) * 10, at * 10);\n                }";

/// The function is the same in two pages, one of them respaced, commented
/// and renamed: both copies are named, each at its declaration.
#[test]
fn a_function_pasted_into_a_second_script_is_found_at_both_places() {
    let root = project("pasted");
    page(&root, "sales", PAGE_OF);
    page(
        &root,
        "users",
        "                const [at, setAt] = pp.state(pp.props.start);\n                // the same thing\n                function slice(rows, at) { return rows.slice((at - 1) * 10, at * 10); }",
    );
    let (scripts, found) = find(&root);
    assert_eq!(scripts, 2);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].copies,
        [
            Copy {
                file: "src/app/sales/page.rs".into(),
                line: 5,
                column: 17,
                name: "pageOf".into(),
            },
            Copy {
                file: "src/app/users/page.rs".into(),
                line: 7,
                column: 17,
                name: "slice".into(),
            },
        ]
    );
    assert_eq!(
        found[0].message(),
        "the function `pageOf` / `slice` is written the same in 2 scripts: \
         src/app/sales/page.rs:5, src/app/users/page.rs:7"
    );
    let _ = fs::remove_dir_all(root);
}

/// A one-line function every page has a reason to write is not a duplicate,
/// however often it recurs, and neither is a short one written twice.
#[test]
fn short_functions_recur_without_being_reported() {
    let root = project("short");
    for route in ["a", "b", "c", "d"] {
        page(
            &root,
            route,
            "                const [open, setOpen] = pp.state(false);\n                function close() { setOpen(false); }",
        );
    }
    for route in ["e", "f"] {
        page(
            &root,
            route,
            "                function filterBy(set, value) { set(value); setPage(1); }",
        );
    }
    assert_eq!(find(&root).1, []);
    let _ = fs::remove_dir_all(root);
}

/// A short function of two statements is a duplicate the third time.
#[test]
fn a_short_function_of_two_statements_is_reported_in_a_third_script() {
    let root = project("third");
    for route in ["a", "b", "c"] {
        page(
            &root,
            route,
            "                function filterBy(set, value) { set(value); setPage(1); }",
        );
    }
    let (_, found) = find(&root);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].copies.len(), 3);
    assert_eq!(found[0].names(), "`filterBy`");
    let _ = fs::remove_dir_all(root);
}

/// Functions that differ are each their own, and a test file's templates
/// are not read.
#[test]
fn different_functions_and_test_files_are_left_alone() {
    let root = project("different");
    page(&root, "a", PAGE_OF);
    page(
        &root,
        "b",
        "                function pageOf(rows, at) {\n                    return rows.slice((at - 1) * 25, at * 25);\n                }",
    );
    fs::create_dir_all(root.join("src/tests")).unwrap();
    fs::copy(
        root.join("src/app/a/page.rs"),
        root.join("src/tests/copy.rs"),
    )
    .unwrap();
    assert_eq!(find(&root).1, []);
    let _ = fs::remove_dir_all(root);
}

fn markup_page(root: &Path, route: &str, markup: &str) {
    let dir = root.join("src/app").join(route);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("page.rs"),
        format!("pub async fn page() -> Html {{\n    html! {{\n        <main>\n{markup}\n        </main>\n    }}\n}}\n"),
    )
    .unwrap();
}

const COMPOSE: &str = "            <div class=\"row\">\n                <input value={draft} oninput={setDraft(event.currentTarget.value)} />\n                <button onclick={send()}>\"Send\"</button>\n            </div>";

/// An input with its value, its handler and the button beside it, written
/// on two pages with different spacing: the block is named at both places,
/// outermost element only.
#[test]
fn a_block_of_markup_with_its_handlers_is_found_at_both_places() {
    let root = project("markup");
    markup_page(&root, "chat", COMPOSE);
    markup_page(
        &root,
        "echo",
        "            <h1>\"Echo\"</h1>\n            <div class=\"row\"><input value={draft}\n                oninput={setDraft(event.currentTarget.value)} /><button onclick={send()}>\"Send\"</button></div>",
    );
    let (_, found) = find(&root);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].handlers, Some(2));
    assert_eq!(
        found[0].copies,
        [
            Copy {
                file: "src/app/chat/page.rs".into(),
                line: 4,
                column: 13,
                name: "<div>".into(),
            },
            Copy {
                file: "src/app/echo/page.rs".into(),
                line: 5,
                column: 13,
                name: "<div>".into(),
            },
        ]
    );
    assert_eq!(
        found[0].message(),
        "the `<div>` block and its 2 handlers are written the same in 2 places: \
         src/app/chat/page.rs:4, src/app/echo/page.rs:5"
    );
}

/// What is expected to recur is not a duplicate: a lone button, markup with
/// no handler, a component used twice, and a block that differs.
#[test]
fn ordinary_repeated_markup_is_not_a_duplicate() {
    let root = project("markup-ordinary");
    let ordinary = "            <button class=\"close\" onclick={setOpen(false)}>\"Close\"</button>\n            <p class=\"lead\">{title}\" \"{subtitle}\" \"{count}</p>\n            <Field label=\"Name\" value={name} error={error} oninput={setName(event.currentTarget.value)} />";
    markup_page(&root, "a", ordinary);
    markup_page(
        &root,
        "b",
        &format!(
            "            <h1>\"B\"</h1>
{ordinary}"
        ),
    );
    markup_page(&root, "c", COMPOSE);
    markup_page(&root, "d", &COMPOSE.replace("send()", "post()"));
    let (_, found) = find(&root);
    assert!(found.is_empty(), "{found:?}");
}

/// The same block twice in one template is two copies, and a third place
/// that repeats only part of a repeated block is named for that part.
#[test]
fn copies_in_one_template_and_of_a_part_are_found() {
    let root = project("markup-parts");
    markup_page(&root, "twice", &format!("{COMPOSE}\n{COMPOSE}"));
    let (_, found) = find(&root);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].copies.len(), 2);
    assert_eq!(found[0].copies[1].line, 8);
}

/// Two components that each select and announce wrote the same wiring
/// without copying anything: it is not reported, however long its names.
#[test]
fn wiring_between_a_blocks_own_functions_is_not_a_copy() {
    let root = project("relay");
    let commit = "                const commit = (/** @type {string[]} */ next) => { setSelected(next); announce(next); };";
    page(&root, "calendar", commit);
    page(&root, "combobox", commit);
    let (_, found) = find(&root);
    assert!(found.is_empty(), "{found:?}");
}

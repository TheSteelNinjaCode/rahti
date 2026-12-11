//! The bindings a value carries, from the template that reads them to the
//! block that renders them.

use super::*;
use crate::Html;

static ORPHAN: [Binding; 2] = [
    Binding {
        name: "orphanTick",
        file: "src/app/page.rs",
        line: 12,
        children: false,
    },
    Binding {
        name: "orphanStep",
        file: "src/app/page.rs",
        line: 13,
        children: false,
    },
];

static FRAME: Placer = Placer {
    block: Some("frame_1"),
    file: "src/components/frame.rs",
    line: 9,
    names: &["orphanStep", "inner"],
};

/// The names the errors reported so far say are not declared.
fn reported(name: &str) -> usize {
    crate::testing::render_errors()
        .iter()
        .filter(|error| error.message.contains(&format!("`{name}`, read at")))
        .count()
}

/// A script-less template's markup carries the names it reads through
/// every value it becomes part of; the block that renders it answers for
/// the ones its script does not declare, once.
#[test]
fn a_value_carries_its_bindings_to_the_block_that_renders_it() {
    let shaped = bind(Html::from_raw("<p>{orphanTick}</p>".into()), &ORPHAN);
    // A copy, a list, an `Option`: the same bindings.
    let list = Html::concat([Html::from_raw("<hr>".into()), shaped.clone()]);
    let mut seen = Seen::new();
    see(&Some(&list), &mut seen);
    see(&"text", &mut seen);
    // A block with no scope of its own passes them on.
    let passed = carry(Html::from_raw("<section></section>".into()), seen);
    assert_eq!(reported("orphanTick"), 0);

    for _ in 0..2 {
        let mut seen = Seen::new();
        see(&passed, &mut seen);
        settle(seen, &FRAME);
    }
    // The block declares this one.
    assert_eq!(reported("orphanStep"), 0);
    if !cfg!(debug_assertions) {
        // A release build carries nothing, and reports nothing.
        assert_eq!(reported("orphanTick"), 0);
        return;
    }
    assert_eq!(reported("orphanTick"), 1);

    let errors = crate::testing::render_errors();
    let error = errors
        .iter()
        .find(|error| error.message.contains("`orphanTick`"))
        .unwrap();
    assert_eq!(error.at, "src/app/page.rs:12");
    assert!(
        error.message.starts_with(
            "rahti[RAHTI_UNSCOPED_BINDING]: `orphanTick`, read at src/app/page.rs:12, is not \
             declared by the block that renders it: `frame_1`, written at \
             src/components/frame.rs:9."
        ),
        "{error:?}"
    );
}

static UNPLACED: [Binding; 1] = [Binding {
    name: "unplacedOnline",
    file: "src/app/t/page.rs",
    line: 41,
    children: false,
}];

/// Markup that still carries names when it becomes a response was placed by
/// no block with a script: every block up to the page's root is script-less,
/// so nothing declares them, and each is reported.
#[test]
fn a_page_that_still_carries_bindings_reports_them() {
    let side = bind(Html::from_raw("<span>{online}</span>".into()), &UNPLACED);
    let mut seen = Seen::new();
    see(&side, &mut seen);
    let page = carry(Html::from_raw("<aside></aside>".into()), seen);
    let _ = axum::response::IntoResponse::into_response(page);
    if !cfg!(debug_assertions) {
        assert_eq!(reported("unplacedOnline"), 0);
        return;
    }
    assert_eq!(reported("unplacedOnline"), 1);
    let errors = crate::testing::render_errors();
    let error = errors
        .iter()
        .find(|error| error.message.contains("`unplacedOnline`"))
        .unwrap();
    assert_eq!(error.at, "src/app/t/page.rs:41");
    assert!(
        error.message.contains(
            "is not declared by the block that renders it: no block: every block that \
             places it, up to the page's root, has no `<script>`"
        ),
        "{error:?}"
    );
    assert!(
        error
            .message
            .contains("placed by no block with a `<script>`"),
        "{error:?}"
    );
}

/// What a value carries is not part of it.
#[test]
fn the_bindings_a_value_carries_are_not_part_of_the_value() {
    let plain = Html::from_raw("<p>{orphanTick}</p>".into());
    let shaped = bind(plain.clone(), &ORPHAN);
    assert_eq!(plain, shaped);
    assert_eq!(format!("{shaped:?}"), "Html(\"<p>{orphanTick}</p>\")");
    assert_eq!(
        std::mem::size_of::<Seen>() == 0,
        !cfg!(debug_assertions),
        "a release build keeps nothing"
    );
}

/// The report says which of the two forms was written: a template built on
/// its own, or fragment-rooted children, each with the form to write.
#[cfg(debug_assertions)]
#[test]
fn the_report_names_the_form_that_was_written() {
    let built = message(&ORPHAN[0], Some(&FRAME));
    assert!(built.contains("built on its own"), "{built}");
    let children = Binding {
        name: "fragmentTick",
        file: "src/app/page.rs",
        line: 30,
        children: true,
    };
    let said = message(&children, Some(&FRAME));
    assert!(
        said.starts_with(
            "rahti[RAHTI_UNSCOPED_BINDING]: `fragmentTick`, read at src/app/page.rs:30, is not \
             declared by the block that renders it: `frame_1`, written at \
             src/components/frame.rs:9."
        ),
        "{said}"
    );
    assert!(
        said.contains("Fragment-rooted (`<>…</>`) children"),
        "{said}"
    );
    assert!(
        said.contains("<Card><p>{fragmentTick}</p></Card>"),
        "{said}"
    );
    assert!(!said.contains("built on its own"), "{said}");
    assert!(
        said.ends_with("run: cargo rahti explain RAHTI_UNSCOPED_BINDING"),
        "{said}"
    );
}

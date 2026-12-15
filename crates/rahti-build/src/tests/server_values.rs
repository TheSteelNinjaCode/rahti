use super::*;
use crate::shapes::Sources;

/// The type each Rust name a script reads gets in a page written as `page`, with
/// `lib` beside it as the crate root and `store` as its `store` module.
fn types(name: &str, lib: &str, store: &str, page: &str, names: &[&str]) -> Vec<Option<String>> {
    let tree = crate::tree::Tree::new(name);
    tree.file("lib.rs", lib);
    tree.file("store.rs", store);
    tree.file("app/page.rs", page);
    let file = tree.path().join("app/page.rs");
    let found = contexts(page);
    assert_eq!(found.len(), 1, "one script, written directly in a template");
    let ((line, _), context) = found.iter().next().unwrap();
    let mut sources = Sources::default();
    let mut scope = Scope::new(&mut sources, &file.to_string_lossy());
    names
        .iter()
        .map(|name| slot_type(name, *line, Some(context), &mut scope).ok())
        .collect()
}

const LIB: &str = "pub mod app { pub mod page; }\npub mod store;\n";

#[test]
fn a_value_is_typed_when_the_function_says_plainly_what_it_is() {
    let tree = crate::tree::Tree::new("server-values-plain");
    tree.file("lib.rs", LIB);
    tree.file(
        "store.rs",
        "#[derive(Serialize)]\npub struct Project { pub id: i32, pub name: String }\n\
         pub async fn list(owner: &str) -> rahti::Result<Vec<Project>> { todo!() }\n\
         pub fn newest() -> Option<Project> { todo!() }\n\
         pub fn count() -> usize { todo!() }\n",
    );
    let page = r###"use crate::store;
#[derive(Serialize)]
pub struct Filter { pub open: bool, pub owner: Option<String> }

pub async fn page(owner: String, limit: u32) -> rahti::Result<Html> {
    let rows = store::list(&owner).await?;
    let newest = store::newest();
    let total = store::count();
    let filter = Filter { open: true, owner: None };
    let label: &str = "Projects";
    let page_size = 20;
    let (first, second): (Option<store::Project>, Vec<bool>) = both();
    Ok(html! {
        <section>
            <script>r##"const rows = pp.props.rows;"##</script>
        </section>
    })
}
"###;
    tree.file("app/page.rs", page);
    let file = tree.path().join("app/page.rs");
    let found = contexts(page);
    let ((line, _), context) = found.iter().next().unwrap();
    let mut sources = Sources::default();
    let mut scope = Scope::new(&mut sources, &file.to_string_lossy());
    let mut ty = |name: &str| slot_type(name, *line, Some(context), &mut scope).ok();

    // A function's declared return type, through `.await` and `?`.
    assert_eq!(ty("rows").as_deref(), Some("Project[]"));
    assert_eq!(ty("newest").as_deref(), Some("Project | null"));
    assert_eq!(ty("total").as_deref(), Some("number"));
    // A struct written out, a declared type, a literal, a parameter.
    assert_eq!(ty("filter").as_deref(), Some("Filter"));
    assert_eq!(ty("label").as_deref(), Some("string"));
    assert_eq!(ty("page_size").as_deref(), Some("number"));
    assert_eq!(ty("owner").as_deref(), Some("string"));
    assert_eq!(ty("limit").as_deref(), Some("number"));
    // Each name of a tuple whose type is declared.
    assert_eq!(ty("first").as_deref(), Some("Project | null"));
    assert_eq!(ty("second").as_deref(), Some("boolean[]"));

    // A name nothing binds is left open.
    assert_eq!(ty("nothing_binds_this"), None);

    assert_eq!(
        scope.types.get("Project").map(String::as_str),
        Some("{ id: number; name: string }")
    );
    assert_eq!(
        scope.types.get("Filter").map(String::as_str),
        Some("{ open: boolean; owner: string | null }")
    );
}

#[test]
fn a_value_the_source_does_not_settle_is_left_open() {
    let page = r###"use crate::store;
pub async fn page(session: Session) -> rahti::Result<Html> {
    let chained = store::list().await?.into_iter().take(3).collect::<Vec<_>>();
    let method = session.projects();
    let generic = store::pick::<Project>();
    let not_awaited = store::list();
    let awaited_plain = store::count().await;
    let tried_plain = store::count()?;
    let (left, right) = store::pair();
    let outside = imported_elsewhere::value();
    html! { <section><script>r##"const a = pp.props.chained;"##</script></section> }
}
"###;
    let found = types(
        "server-values-open",
        LIB,
        "pub async fn list() -> rahti::Result<Vec<u8>> { todo!() }\n\
         pub fn count() -> usize { todo!() }\n\
         pub fn pick<T>() -> T { todo!() }\n\
         pub fn pair() -> (u8, u8) { todo!() }\n",
        page,
        &[
            "chained",
            "method",
            "generic",
            "not_awaited",
            "awaited_plain",
            "tried_plain",
            "left",
            "outside",
        ],
    );
    assert!(found.iter().all(Option::is_none), "{found:?}");
}

/// Each open value says which of the plainly bound forms it is not, with the
/// line of the binding to change.
#[test]
fn an_open_value_says_why_it_is_open() {
    let tree = crate::tree::Tree::new("server-values-reasons");
    tree.file("lib.rs", LIB);
    tree.file("store.rs", "pub fn pick<T>() -> T { todo!() }\n");
    let page = r###"use crate::store;
const LIMIT: u32 = 20;
pub async fn page(session: Session, Form { slug, .. }: Form, extra: Option<u8>) -> Html {
    let method = session.projects();
    let field = session.user;
    let made = vec![1, 2];
    let generic = store::pick::<Project>();
    let (left, right) = store::pair();
    let hidden: serde_json::Value = load();
    let twice: u32 = 1;
    let twice = twice + 1;
    if let Some(inner) = extra {
        drop(inner);
    }
    let view = html! { <section><script>r##"const a = pp.props.method;"##</script></section> };
    let later: u32 = 1;
    view
}
"###;
    tree.file("app/page.rs", page);
    let file = tree.path().join("app/page.rs");
    let found = contexts(page);
    let ((line, _), context) = found.iter().next().unwrap();
    let mut sources = Sources::default();
    let mut scope = Scope::new(&mut sources, &file.to_string_lossy());
    let mut why = |name: &str| slot_type(name, *line, Some(context), &mut scope).expect_err(name);

    let open = why("method");
    assert_eq!(open.name.as_deref(), Some("method"));
    assert_eq!(open.bound_line, Some(4));
    assert_eq!(
        open.reason,
        "`method` is bound on line 4 from a method call, which states no type: write \
         `let method: Type = …;`"
    );
    assert_eq!(
        why("field").reason,
        "`field` is bound on line 5 from a field, which states no type: write \
         `let field: Type = …;`"
    );
    assert!(why("made").reason.contains("on line 6 from a macro"));
    let open = why("generic");
    assert_eq!(open.bound_line, Some(7));
    assert!(
        open.reason
            .starts_with("`generic` is bound on line 7 from a call to `store::pick`, whose"),
        "{}",
        open.reason
    );
    assert!(
        why("left")
            .reason
            .contains("on line 8 from a pattern with no declared type")
    );
    let open = why("hidden");
    assert_eq!(open.bound_line, Some(9));
    assert!(
        open.reason.starts_with(
            "`hidden` is bound on line 9 with a type that has no shape the build can read"
        ),
        "{}",
        open.reason
    );
    // The second `let` is the one the template reads.
    let open = why("twice");
    assert_eq!(open.bound_line, Some(11));
    assert!(
        open.reason
            .starts_with("`twice` is bound on line 11 from an expression, which states no type"),
        "{}",
        open.reason
    );
    let open = why("slug");
    assert_eq!(open.bound_line, Some(3));
    assert!(
        open.reason
            .contains("by a parameter pattern, which types the pattern and not the name: write `let slug: Type = slug;`"),
        "{}",
        open.reason
    );
    assert!(
        why("inner")
            .reason
            .contains("on line 12 inside a block, closure or pattern")
    );
    let open = why("later");
    assert_eq!(open.bound_line, Some(16));
    assert!(open.reason.contains("on line 16, below the template"));
    let open = why("LIMIT");
    assert_eq!(
        (open.name.as_deref(), open.bound_line),
        (Some("LIMIT"), None)
    );
    assert!(
        open.reason
            .starts_with("`LIMIT` is not bound in this function")
    );
    // A script with no function of its own around it has no value typed.
    let open = slot_type("rows", 1, None, &mut scope).unwrap_err();
    assert!(open.unplaced);
    assert!(open.reason.contains("not written in a function's `html!`"));
    assert!(open.reason.contains("move the script into the `html!`"));
}

/// A parameter written as a pattern is typed once a `let` names it.
#[test]
fn a_destructured_parameter_is_typed_by_a_let_of_its_own() {
    let page = "pub fn page(Path(slug): Path<String>) -> Html {\n    let slug: String = slug;\n    \
                html! { <section><script>r##\"const a = pp.props.slug;\"##</script></section> }\n}\n";
    assert_eq!(
        types("server-values-pattern", "", "", page, &["slug"]),
        [Some("string".to_string())]
    );
}

/// A name the function's own body binds again is the last binding above the
/// template, as Rust reads it: an extractor's name parsed by a `let`, with a
/// declared type or a call that states one.
#[test]
fn a_let_that_shadows_is_the_binding_the_template_reads() {
    for (shadow, expected) in [
        ("let id: i64 = parse(&id)?;", Some("number")),
        ("let id = store::parse(&id)?;", Some("number")),
        // The form of the last binding states no type: open, and for that.
        ("let id = id.parse::<i64>()?;", None),
        ("let id = id as u64;", None),
    ] {
        let page = format!(
            "use crate::store;\npub fn page(Path(id): Path<String>) -> rahti::Result<Html> {{\n    {shadow}\n    \
             Ok(html! {{ <section><script>r##\"const a = pp.props.id;\"##</script></section> }})\n}}\n"
        );
        let found = types(
            "server-values-shadow",
            LIB,
            "pub fn parse(id: &str) -> rahti::Result<i64> { todo!() }\n",
            &page,
            &["id"],
        );
        assert_eq!(found[0].as_deref(), expected, "{shadow}");
    }

    // A template above the second `let` reads the first.
    let page = "pub fn page(Path(id): Path<String>) -> Html {\n    let view = html! { <section><script>r##\"const a = pp.props.id;\"##</script></section> };\n    \
                let id: i64 = 1;\n    drop(id);\n    view\n}\n";
    assert_eq!(
        types("server-values-shadow-below", "", "", page, &["id"]),
        [Some("string".to_string())]
    );
}

#[test]
fn a_name_also_bound_inside_a_block_is_nobodys() {
    // A closure's parameter, an `if let`, a loop: any of them could be the
    // one a template inside it reads. A second `let` of the body is read as
    // Rust reads it, and this one states no type.
    for shadow in [
        "let again = rows.iter().map(|rows| rows.len()).count();",
        "if let Some(rows) = extra { drop(rows); }",
        "let rows = rows.len();",
        "for rows in 0..3 { drop(rows); }",
    ] {
        let page = format!(
            "pub fn page(extra: Option<u8>) -> Html {{\n    let rows: Vec<u32> = Vec::new();\n    {shadow}\n    \
             html! {{ <section><script>r##\"const a = pp.props.rows;\"##</script></section> }}\n}}\n"
        );
        let found = types("server-values-twice", "", "", &page, &["rows", "extra"]);
        assert_eq!(found[0], None, "{shadow}");
        // A name bound once is still known.
        if !shadow.contains("Some(rows) = extra") {
            assert_eq!(found[1].as_deref(), Some("number | null"), "{shadow}");
        }
    }
}

#[test]
fn a_binding_below_the_template_is_not_the_one_it_reads() {
    let page = "pub fn page() -> Html {\n    let view = html! { <section><script>r##\"const a = pp.props.later;\"##</script></section> };\n    \
                let later: u32 = 1;\n    view\n}\n";
    assert_eq!(
        types("server-values-below", "", "", page, &["later"]),
        [None]
    );
}

#[test]
fn a_script_in_a_closure_reads_the_function_and_a_macro_body_has_no_context() {
    let page = r###"
pub fn page(rows: Vec<u32>) -> Html {
    let items = Html::concat(rows.iter().map(|row| html! { <p><script>r##"const inClosure = pp.props.row;"##</script></p> }));
    html! {
        <section>
            {pp.props.items}
            <script>r##"const direct = pp.props.rows;"##</script>
        </section>
    }
}
macro_rules! panel {
    () => { html! { <div><script>r##"const inMacro = 1;"##</script></div> } };
}
"###;
    let found = contexts(page);
    let mut lines: Vec<usize> = found.keys().map(|(line, _)| *line).collect();
    lines.sort_unstable();
    let written: Vec<&str> = lines
        .iter()
        .map(|line| page.lines().nth(line - 1).unwrap())
        .collect();
    assert_eq!(written.len(), 2, "{written:?}");
    assert!(written[0].contains("const inClosure"));
    assert!(written[1].contains("const direct"));

    // In the closure, what the function binds is typed and what the
    // closure binds is open.
    let tree = crate::tree::Tree::new("server-values-closure");
    tree.file("app/page.rs", page);
    let file = tree.path().join("app/page.rs");
    let mut sources = Sources::default();
    let mut scope = Scope::new(&mut sources, &file.to_string_lossy());
    let closure = &found[found.keys().find(|(line, _)| *line == lines[0]).unwrap()];
    assert_eq!(
        slot_type("rows", lines[0], Some(closure), &mut scope)
            .ok()
            .as_deref(),
        Some("number[]")
    );
    let open = slot_type("row", lines[0], Some(closure), &mut scope).unwrap_err();
    assert!(
        open.reason.contains("inside a block, closure or pattern"),
        "{}",
        open.reason
    );
}

#[test]
fn a_part_the_build_could_not_follow_is_any_to_a_checker() {
    assert_eq!(open("unknown"), "any");
    assert_eq!(open("unknown[]"), "any[]");
    assert_eq!(open("unknown | null"), "any | null");
    assert_eq!(
        open("{ id: number; extra: unknown; tags: Record<string, unknown> }"),
        "{ id: number; extra: any; tags: Record<string, any> }"
    );
    // A field that happens to be called `unknown` keeps its name.
    assert_eq!(
        open("{ unknown: number; unknown_count?: unknown }"),
        "{ unknown: number; unknown_count?: any }"
    );
}

/// A server value made of a struct the file keeps private is listed, with
/// its script's line and which of the values the script reads it is: the
/// checks generated beside the routes cannot name that struct.
#[test]
fn a_server_value_of_a_private_struct_is_listed() {
    let page = r###"
pub fn page() -> Html {
    let user = User { name: "Ada" };
    let rows: Vec<Row> = Vec::new();
    let first = load();
    html! {
        <section>
            <script>r##"
                const count = 3;
                const user = pp.props.user;
                const rows = pp.props.rows;
                const first = pp.props.first;
            "##</script>
        </section>
    }
}
fn load() -> rahti::Result<Option<Row>> { todo!() }
#[derive(Serialize)]
struct User { name: &'static str }
#[derive(serde::Serialize, Clone)]
struct Row { id: u32 }
"###;
    let line = page
        .lines()
        .position(|line| line.contains("<script>"))
        .unwrap()
        + 1;
    assert_eq!(
        private_values(page),
        [
            (line, 0, "User".to_string()),
            (line, 1, "Row".to_string()),
            (line, 2, "Row".to_string()),
        ]
    );
}

/// A `pub` or `pub(crate)` struct is named by the generated checks, and a
/// struct that does not serialize is never a server value's JSON.
#[test]
fn a_reachable_or_unserialized_struct_is_not_listed() {
    let page = r###"
pub fn page() -> Html {
    let user = User { name: "Ada" };
    let team = Team { id: 1 };
    let plain = Plain { id: 1 };
    html! {
        <section>
            <script>r##"
                const user = pp.props.user;
                const team = pp.props.team;
                const plain = pp.props.plain;
            "##</script>
        </section>
    }
}
#[derive(Serialize)]
pub struct User { pub name: &'static str }
#[derive(Serialize)]
pub(crate) struct Team { pub id: u32 }
struct Plain { id: u32 }
"###;
    assert!(private_values(page).is_empty());
}

#[test]
fn an_extractor_a_let_else_and_a_rahti_function_say_what_a_value_is() {
    let page = r###"use crate::store;
use rahti::authorization::allows;
use rahti::i18n;
pub async fn page(
    Path(id): Path<i32>,
    Path((team, seat)): Path<(String, u8)>,
    Query(wrapped): Other<bool>,
    found: Option<store::Project>,
) -> rahti::Result<Html> {
    let Some(found) = found else { return Ok(Html::empty()); };
    let Some(first) = store::first().await? else { return Ok(Html::empty()); };
    let Some((left, right)) = pair() else { return Ok(Html::empty()); };
    let admin = allows("projects.manage");
    let owner = rahti::authorization::allows("projects.own");
    let title = i18n::t("title");
    let signed_in = rahti::auth::is_authenticated();
    let mine = allows_mine("x");
    Ok(html! {
        <section>
            <script>r##"const id = pp.props.id;"##</script>
        </section>
    })
}
"###;
    let types = types(
        "server-values-plain-forms",
        LIB,
        "#[derive(serde::Serialize)]\npub struct Project { pub id: i64 }\n\
         pub async fn first() -> rahti::Result<Option<Project>> { todo!() }\n",
        page,
        &[
            "id",
            "team",
            "seat",
            "wrapped",
            "found",
            "first",
            "left",
            "admin",
            "owner",
            "title",
            "signed_in",
            "mine",
        ],
    );
    let typed = |index: usize| types[index].as_deref();
    // An extractor's pattern, one name or a tuple of them.
    assert_eq!(typed(0), Some("number"));
    assert_eq!(typed(1), Some("string"));
    assert_eq!(typed(2), Some("number"));
    // A pattern that is not its type's own wrapper says nothing.
    assert_eq!(typed(3), None);
    // `let Some(name) = name else`, and the same over a call.
    assert_eq!(typed(4), Some("Project"));
    assert_eq!(typed(5), Some("Project"));
    assert_eq!(typed(6), None);
    // A function of Rahti, through a `use` or written in full.
    assert_eq!(typed(7), Some("boolean"));
    assert_eq!(typed(8), Some("boolean"));
    assert_eq!(typed(9), Some("string"));
    assert_eq!(typed(10), Some("boolean"));
    // A name that only looks like one is not.
    assert_eq!(typed(11), None);
}

/// The table of Rahti functions is written by hand, so each entry is held
/// to the signature in the `rahti` crate's source.
#[test]
fn each_rahti_function_returns_what_the_table_says() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rahti/src");
    for (path, ty) in RAHTI_FUNCTIONS {
        let segments: Vec<&str> = path.split("::").collect();
        let name = segments[segments.len() - 1];
        let file = match segments.as_slice() {
            ["rahti", "asset"] => "assets.rs".to_string(),
            ["rahti", "app_url"] => "app_url.rs".to_string(),
            ["rahti", module, _] => format!("{module}.rs"),
            other => panic!("{other:?} has no file"),
        };
        let source = std::fs::read_to_string(root.join(&file)).unwrap();
        let returns = match *ty {
            "boolean" => "-> bool {",
            "string" => "-> String {",
            "string | null" => "-> Option<String> {",
            other => panic!("{other} has no Rust type here"),
        };
        let declared = source.lines().any(|line| {
            (line.starts_with(&format!("pub fn {name}("))
                || line.starts_with(&format!("pub fn {name}<")))
                && line.ends_with(returns)
        });
        assert!(declared, "`{path}` is not `{returns}` in {file}");
    }
}

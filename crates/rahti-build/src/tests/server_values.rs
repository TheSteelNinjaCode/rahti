use super::*;
use crate::shapes::Sources;

/// The type each `@{…}` expression gets in a page written as `page`, with
/// `lib` beside it as the crate root and `store` as its `store` module.
fn types(
    name: &str,
    lib: &str,
    store: &str,
    page: &str,
    expressions: &[&str],
) -> Vec<Option<String>> {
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
    expressions
        .iter()
        .map(|expression| slot_type(expression, *line, context, &mut scope))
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
            <script>r##"const rows = @{Json(&rows)};"##</script>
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
    let mut ty = |expression: &str| slot_type(expression, *line, context, &mut scope);

    // A function's declared return type, through `.await` and `?`.
    assert_eq!(ty("Json(&rows)").as_deref(), Some("Project[]"));
    assert_eq!(ty("Json(rows)").as_deref(), Some("Project[]"));
    assert_eq!(ty("rows").as_deref(), Some("Project[]"));
    assert_eq!(ty("Json(&newest)").as_deref(), Some("Project | null"));
    assert_eq!(ty("total").as_deref(), Some("number"));
    // A struct written out, a declared type, a literal, a parameter.
    assert_eq!(ty("Json(&filter)").as_deref(), Some("Filter"));
    assert_eq!(ty("label").as_deref(), Some("string"));
    assert_eq!(ty("page_size").as_deref(), Some("number"));
    assert_eq!(ty("&owner").as_deref(), Some("string"));
    assert_eq!(ty("limit").as_deref(), Some("number"));
    // Each name of a tuple whose type is declared.
    assert_eq!(ty("Json(&first)").as_deref(), Some("Project | null"));
    assert_eq!(ty("Json(&second)").as_deref(), Some("boolean[]"));

    // Anything that is not the name itself is left open.
    assert_eq!(ty("Json(&rows.len())"), None);
    assert_eq!(ty("filter.open"), None);
    assert_eq!(ty("rows.clone()"), None);
    assert_eq!(ty("limit + 1"), None);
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
    html! { <section><script>r##"const a = @{chained};"##</script></section> }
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

#[test]
fn a_name_bound_twice_is_nobodys() {
    // A closure's parameter, an `if let`, a second `let`: any of them could be
    // the one a template inside it reads.
    for shadow in [
        "let again = rows.iter().map(|rows| rows.len()).count();",
        "if let Some(rows) = extra { drop(rows); }",
        "let rows = rows.len();",
        "for rows in 0..3 { drop(rows); }",
    ] {
        let page = format!(
            "pub fn page(extra: Option<u8>) -> Html {{\n    let rows: Vec<u32> = Vec::new();\n    {shadow}\n    \
             html! {{ <section><script>r##\"const a = @{{rows}};\"##</script></section> }}\n}}\n"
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
    let page = "pub fn page() -> Html {\n    let view = html! { <section><script>r##\"const a = @{later};\"##</script></section> };\n    \
                let later: u32 = 1;\n    view\n}\n";
    assert_eq!(
        types("server-values-below", "", "", page, &["later"]),
        [None]
    );
}

#[test]
fn only_a_script_written_directly_in_a_functions_template_has_a_context() {
    let page = r###"
pub fn page(rows: Vec<u32>) -> Html {
    html! {
        <section>
            @{rows.iter().map(|row| html! { <p><script>r##"const inClosure = @{row};"##</script></p> })}
            <script>r##"const direct = @{Json(&rows)};"##</script>
        </section>
    }
}
macro_rules! panel {
    () => { html! { <div><script>r##"const inMacro = 1;"##</script></div> } };
}
"###;
    let found = contexts(page);
    assert_eq!(found.len(), 1);
    let (line, _) = found.keys().next().unwrap();
    assert!(page.lines().nth(line - 1).unwrap().contains("const direct"));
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
/// its script's line and which `@{…}` it is: the checks generated beside
/// the routes cannot name that struct.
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
                const count = @{3};
                const user = @{Json(&user)};
                const rows = @{Json(&rows)};
                const first = @{Json(&first)};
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
            (line, 1, "User".to_string()),
            (line, 2, "Row".to_string()),
            (line, 3, "Row".to_string()),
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
                const user = @{Json(&user)};
                const team = @{Json(&team)};
                const plain = @{plain};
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

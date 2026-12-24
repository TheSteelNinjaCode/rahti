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
        .map(|expression| slot_type(expression, *line, Some(context), &mut scope).ok())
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
            <script>r##"const rows = @{rows};"##</script>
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
    let mut ty = |expression: &str| slot_type(expression, *line, Some(context), &mut scope).ok();

    // A function's declared return type, through `.await` and `?`.
    assert_eq!(ty("&rows").as_deref(), Some("Project[]"));
    assert_eq!(ty("rows").as_deref(), Some("Project[]"));
    // `Json` is no wrapper of Rahti's: a call of it is an expression.
    assert_eq!(ty("Json(&rows)"), None);
    assert_eq!(ty("newest").as_deref(), Some("Project | null"));
    assert_eq!(ty("total").as_deref(), Some("number"));
    // A struct written out, a declared type, a literal, a parameter.
    assert_eq!(ty("&filter").as_deref(), Some("Filter"));
    assert_eq!(ty("label").as_deref(), Some("string"));
    assert_eq!(ty("page_size").as_deref(), Some("number"));
    assert_eq!(ty("&owner").as_deref(), Some("string"));
    assert_eq!(ty("limit").as_deref(), Some("number"));
    // Each name of a tuple whose type is declared.
    assert_eq!(ty("first").as_deref(), Some("Project | null"));
    assert_eq!(ty("&second").as_deref(), Some("boolean[]"));

    // Anything that is not the name itself is left open.
    assert_eq!(ty("rows.len()"), None);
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
    let view = html! { <section><script>r##"const a = @{method};"##</script></section> };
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
    let mut why = |expression: &str| {
        slot_type(expression, *line, Some(context), &mut scope).expect_err(expression)
    };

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
    let open = why("&hidden");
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
    let open = why("method.len()");
    assert_eq!(open.name, None);
    assert!(open.reason.starts_with("it is an expression, not `name`"));

    // A script with no function of its own around it has no value typed.
    let open = slot_type("rows", 1, None, &mut scope).unwrap_err();
    assert!(open.unplaced);
    assert!(
        open.reason
            .contains("not written directly in a function's own `html!`")
    );
    assert!(open.reason.contains("move the script into the `html!`"));
}

/// A parameter written as a pattern is typed once a `let` names it.
#[test]
fn a_destructured_parameter_is_typed_by_a_let_of_its_own() {
    let page = "pub fn page(Path(slug): Path<String>) -> Html {\n    let slug: String = slug;\n    \
                html! { <section><script>r##\"const a = @{slug};\"##</script></section> }\n}\n";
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
             Ok(html! {{ <section><script>r##\"const a = @{{id}};\"##</script></section> }})\n}}\n"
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
    let page = "pub fn page(Path(id): Path<String>) -> Html {\n    let view = html! { <section><script>r##\"const a = @{id};\"##</script></section> };\n    \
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
        "let rows = rows.first();",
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
            <script>r##"const direct = @{rows};"##</script>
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
                const user = @{user};
                const rows = @{rows};
                const first = @{first};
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
                const user = @{user};
                const team = @{team};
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

#[test]
fn an_extractor_a_let_else_and_a_rahti_function_say_what_a_value_is() {
    let page = r###"use crate::store;
use crate::rahti::authorization::allows;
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
    let signed_in = crate::rahti::auth::is_authenticated();
    let mine = allows_mine("x");
    Ok(html! {
        <section>
            <script>r##"const id = @{id};"##</script>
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
            "&found",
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

#[test]
fn common_primitive_bindings_are_inferred() {
    let tree = crate::tree::Tree::new("server-values-primitives");
    tree.file("lib.rs", LIB);
    let page = r###"pub async fn page(flag: bool, role: &str, items: Vec<String>, maybe: Option<String>) -> Html {
    let empty = String::new();
    let owned = String::from("ok");
    let formatted = format!("hi {role}");
    let is_admin = role == "Admin";
    let negated = !flag;
    let has_val = maybe.is_some();
    let lower = role.to_lowercase();
    let count = items.len();
    let picked = if flag { "ulw" } else { "miq" };
    html! { <section><script>r##"const a = @{empty};"##</script></section> }
}
"###;
    tree.file("app/page.rs", page);
    let file = tree.path().join("app/page.rs");
    let found = contexts(page);
    let ((line, _), context) = found.iter().next().unwrap();
    let mut sources = Sources::default();
    let mut scope = Scope::new(&mut sources, &file.to_string_lossy());
    let mut ty = |expr: &str| slot_type(expr, *line, Some(context), &mut scope).unwrap();

    assert_eq!(ty("empty"), "string");
    assert_eq!(ty("owned"), "string");
    assert_eq!(ty("formatted"), "string");
    assert_eq!(ty("is_admin"), "boolean");
    assert_eq!(ty("negated"), "boolean");
    assert_eq!(ty("has_val"), "boolean");
    assert_eq!(ty("lower"), "string");
    assert_eq!(ty("count"), "number");
    assert_eq!(ty("picked"), "string");
}

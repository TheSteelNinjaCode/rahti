use super::*;

const LIB: &str = "pub mod routes;\n\npub async fn initialize_application() {\n    Ok(ApplicationRuntime {\n        router,\n    })\n}\n";

fn project(name: &str, config: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-generate-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/migrations")).unwrap();
    fs::create_dir_all(root.join("src/models")).unwrap();
    fs::write(root.join("rahti.config.json"), config).unwrap();
    fs::write(root.join("src/lib.rs"), LIB).unwrap();
    root
}

/// Asking for help is not an error, and needs no project to answer in.
#[test]
fn help_is_an_answer_not_an_error() {
    for args in [&["--help"][..], &["-h"], &[]] {
        assert_eq!(run(args), Ok(()), "{args:?}");
    }
    assert!(USAGE.contains("job-store") && USAGE.contains("native-routes"));
}

#[test]
fn a_first_job_creates_the_module_and_starts_the_workers() {
    let root = project("first", "{}");
    job(&root, "send_receipt", &["--params", "order_id:i64,note"]).unwrap();

    let jobs = fs::read_to_string(root.join(JOBS_FILE)).unwrap();
    assert!(jobs.contains("use crate::rahti::job;"), "{jobs}");
    assert!(jobs.contains("#[job]"), "{jobs}");
    assert!(
        jobs.contains("pub async fn send_receipt(order_id: i64, note: String)"),
        "{jobs}"
    );

    let lib = fs::read_to_string(root.join(LIB_FILE)).unwrap();
    assert!(lib.contains("pub mod jobs;"), "{lib}");
    assert!(lib.contains("rahti::jobs::Jobs::new().install();"), "{lib}");
    assert!(
        lib.find("install()").unwrap() < lib.find("Ok(ApplicationRuntime").unwrap(),
        "{lib}"
    );
}

/// A list written with spaces arrives as several arguments, and is the same
/// list.
#[test]
fn job_parameters_may_be_separated_by_spaces() {
    let root = project("spaced", "{}");
    job(&root, "one", &["--params", "a:i64", "b:String"]).unwrap();
    job(&root, "two", &["--params", "a:i64,", "b"]).unwrap();
    job(&root, "three", &["--params", "m:HashMap<String,", "i64>"]).unwrap();
    let jobs = fs::read_to_string(root.join(JOBS_FILE)).unwrap();
    for written in [
        "pub async fn one(a: i64, b: String)",
        "pub async fn two(a: i64, b: String)",
        "pub async fn three(m: HashMap<String,i64>)",
    ] {
        assert!(jobs.contains(written), "{written}: {jobs}");
    }
    for args in [&["--params"][..], &["--params", "a:i64", "--retries"]] {
        let error = job(&root, "four", args).unwrap_err();
        assert!(
            error.contains("--params order_id:i64,note:String"),
            "{error}"
        );
    }
}

#[test]
fn a_second_job_appends_and_changes_nothing_else() {
    let root = project("second", "{}");
    job(&root, "first_job", &[]).unwrap();
    let lib = fs::read_to_string(root.join(LIB_FILE)).unwrap();

    job(&root, "second_job", &[]).unwrap();
    let jobs = fs::read_to_string(root.join(JOBS_FILE)).unwrap();
    assert!(jobs.contains("pub async fn first_job()"), "{jobs}");
    assert!(jobs.contains("pub async fn second_job()"), "{jobs}");
    assert_eq!(jobs.matches("use crate::rahti::job;").count(), 1, "{jobs}");
    assert_eq!(fs::read_to_string(root.join(LIB_FILE)).unwrap(), lib);
}

#[test]
fn an_existing_job_is_refused_rather_than_duplicated() {
    let root = project("duplicate", "{}");
    job(&root, "send", &[]).unwrap();
    let message = job(&root, "send", &[]).unwrap_err();
    assert!(message.contains("already defines `send`"), "{message}");
}

#[test]
fn a_store_needs_a_database() {
    let root = project("no-db", "{}");
    let message = job_store(&root).unwrap_err();
    assert!(message.contains("cargo rahti upgrade --db"), "{message}");
}

#[test]
fn a_store_writes_its_table_and_points_the_queue_at_it() {
    let root = project("store", r#"{"db":{"backend":"sqlite"}}"#);
    job_store(&root).unwrap();

    assert!(root.join(STORE_FILE).is_file());
    assert!(root.join("src/models/job.rs").is_file());
    assert!(root.join("src/models/job_schedule.rs").is_file());
    let migrations = fs::read_dir(root.join("src/migrations")).unwrap().count();
    assert_eq!(migrations, 2);

    let lib = fs::read_to_string(root.join(LIB_FILE)).unwrap();
    assert!(lib.contains("pub mod job_store;"), "{lib}");
    assert!(lib.contains(".store(job_store::SeaJobStore)"), "{lib}");
    assert!(lib.contains(".install_checked()\n        .await"), "{lib}");

    let message = job_store(&root).unwrap_err();
    assert!(message.contains("already exists"), "{message}");
}

/// A new database project has no table, so neither directory exists until
/// its first build. The job table may be the first one.
#[test]
fn a_store_is_the_first_table_of_a_project_with_none() {
    let root = project("store-first", r#"{"db":{"backend":"sqlite"}}"#);
    fs::remove_dir_all(root.join("src/migrations")).unwrap();
    fs::remove_dir_all(root.join("src/models")).unwrap();

    job_store(&root).unwrap();

    assert!(root.join("src/models/job.rs").is_file());
    let migrations = fs::read_dir(root.join("src/migrations")).unwrap().count();
    assert_eq!(migrations, 2);
}

/// `db.models` and `db.migrations` move the directories the build reads, so
/// the generator writes where the build will look.
#[test]
fn a_store_follows_the_configured_directories() {
    let root = project(
        "store-dirs",
        r#"{"db":{"backend":"sqlite","models":"src/entities/","migrations":"src/schema"}}"#,
    );
    job_store(&root).unwrap();

    assert!(root.join("src/entities/job.rs").is_file());
    assert!(root.join("src/entities/job_schedule.rs").is_file());
    assert_eq!(fs::read_dir(root.join("src/schema")).unwrap().count(), 2);
    assert!(!root.join("src/models/job.rs").exists());
    assert_eq!(
        fs::read_dir(root.join("src/migrations")).unwrap().count(),
        0
    );

    let message = job_store(&root).unwrap_err();
    assert!(message.contains("already exists"), "{message}");
}

/// A file in the way stops the generator before it writes anything.
#[test]
fn a_store_writes_nothing_when_one_of_its_files_exists() {
    let root = project("store-partial", r#"{"db":{"backend":"sqlite"}}"#);
    fs::write(root.join("src/models/job_schedule.rs"), "// mine\n").unwrap();

    let message = job_store(&root).unwrap_err();
    assert!(
        message.contains("src/models/job_schedule.rs already exists"),
        "{message}"
    );
    assert!(!root.join(STORE_FILE).exists());
    assert!(!root.join("src/models/job.rs").exists());
    assert_eq!(
        fs::read_dir(root.join("src/migrations")).unwrap().count(),
        0
    );
}

/// A fresh database scaffold, once it has a store, asks the store whether
/// it is ready before starting durable workers.
#[test]
fn a_store_on_a_fresh_scaffold_is_installed_checked() {
    let scaffold = templates::lib_rs(true);
    assert_eq!(with_install(&scaffold), None, "the scaffold installs jobs");
    let lib = with_store(&scaffold).expect("a store is added");
    let install = "    rahti::jobs::Jobs::new()\n        \
                   .store(job_store::SeaJobStore)\n        \
                   .install_checked()\n        \
                   .await\n        \
                   .map_err(|error| StartupError::new(\"jobs\", error.to_string()))?;\n";
    assert!(lib.contains(install), "{lib}");
    assert!(!lib.contains(".install();"), "{lib}");
    assert!(
        lib.find("install_checked").unwrap() < lib.find("Ok(ApplicationRuntime").unwrap(),
        "{lib}"
    );
    // Inside the async function that returns the error it maps to.
    assert!(
        lib.find(
            "pub async fn initialize_application() -> Result<ApplicationRuntime, StartupError>"
        )
        .unwrap()
            < lib.find("install_checked").unwrap(),
        "{lib}"
    );
}

#[test]
fn a_store_replaces_nothing_a_project_already_chose() {
    let chosen = "rahti::jobs::Jobs::new().store(MyStore).install();";
    assert_eq!(with_store(chosen), None);
    assert_eq!(with_install(chosen), None);
}

#[test]
fn the_shipped_store_is_the_one_this_workspace_proves() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The demonstration application exists only in the development workspace.
    if !root.join("src/job_store.rs").is_file() {
        return;
    }
    for (file, template) in [
        ("src/job_store.rs", templates::JOB_STORE_RS),
        ("src/models/job.rs", templates::MODEL_JOB_RS),
        (
            "src/migrations/m20261030_000001_create_job.rs",
            templates::MIGRATION_JOB,
        ),
        (
            "src/models/job_schedule.rs",
            templates::MODEL_JOB_SCHEDULE_RS,
        ),
        (
            "src/migrations/m20261129_000001_create_job_schedule.rs",
            templates::MIGRATION_JOB_SCHEDULE,
        ),
        ("src/a2a_agent.rs", templates::A2A_AGENT),
        ("src/session_store.rs", templates::SESSION_STORE_RS),
        ("src/db.rs", &templates::db_rs(rahti_build::Backend::Sqlite)),
        ("src/tests/db_probe.rs", templates::DB_PROBE),
        ("src/models/session.rs", templates::MODEL_SESSION_RS),
        (
            "src/migrations/m20261129_000002_create_session.rs",
            templates::MIGRATION_SESSION,
        ),
    ] {
        let proven = fs::read_to_string(root.join(file))
            .unwrap()
            .replace('\r', "");
        assert_eq!(proven, template.replace('\r', ""), "{file} has drifted");
    }
}

#[test]
fn a_session_store_writes_its_table_and_turns_itself_on() {
    let root = project("sessions", r#"{"db":{"backend":"sqlite"}}"#);
    let auth = "pub fn settings() -> AuthSettings {\n    AuthSettings {\n        sliding: false,\n        ..AuthSettings::from_env()\n    }\n}\n";
    fs::write(root.join(AUTH_FILE), auth).unwrap();

    session_store(&root).unwrap();

    assert!(root.join(SESSION_STORE_FILE).is_file());
    assert!(root.join("src/models/session.rs").is_file());
    assert_eq!(
        fs::read_dir(root.join("src/migrations")).unwrap().count(),
        1
    );
    let lib = fs::read_to_string(root.join(LIB_FILE)).unwrap();
    assert!(lib.contains("pub mod session_store;"), "{lib}");
    let auth = fs::read_to_string(root.join(AUTH_FILE)).unwrap();
    assert!(
        auth.contains(&format!(
            "        {SESSIONS_FIELD}\n        ..AuthSettings::from_env()"
        )),
        "{auth}"
    );

    let message = session_store(&root).unwrap_err();
    assert!(message.contains("already exists"), "{message}");
}

#[test]
fn a_session_store_needs_a_database() {
    let root = project("sessions-no-db", "{}");
    let message = session_store(&root).unwrap_err();
    assert!(message.contains("cargo rahti upgrade --db"), "{message}");
    assert!(!root.join(SESSION_STORE_FILE).exists());
}

/// A policy the generator cannot read is left alone, and one that already
/// chose a store is not given a second.
#[test]
fn a_session_store_changes_only_a_policy_it_understands() {
    assert_eq!(with_sessions("AuthSettings { secret, cookie }"), None);
    assert_eq!(
        with_sessions("    sessions: None,\n    ..AuthSettings::from_env()\n"),
        None
    );
}

#[test]
fn parameters_keep_generic_types_whole() {
    assert_eq!(
        parse_params("id:i64, tags:Vec<String>, pairs:Vec<(i32,i32)>, note").unwrap(),
        vec![
            ("id".to_string(), "i64".to_string()),
            ("tags".to_string(), "Vec<String>".to_string()),
            ("pairs".to_string(), "Vec<(i32,i32)>".to_string()),
            ("note".to_string(), "String".to_string()),
        ]
    );
    assert!(parse_params("name:&str").unwrap_err().contains("by value"));
    assert!(parse_params("Bad:i64").is_err());
}

#[test]
fn a_name_has_to_be_a_function_name() {
    for name in ["send_receipt", "_private", "job2"] {
        check_identifier(name).unwrap();
    }
    for name in ["SendReceipt", "send-receipt", "fn", "", "_", "2fast"] {
        assert!(check_identifier(name).is_err(), "{name}");
    }
}

#[test]
fn a_definition_is_found_by_its_exact_name() {
    let source = "#[job]\npub async fn send_receipt(id: i64) {}\n";
    assert!(defines(source, "send_receipt"));
    assert!(!defines(source, "send"));
}

#[test]
fn migration_dates_are_the_utc_calendar() {
    assert_eq!(civil_date(0), (1970, 1, 1));
    assert_eq!(civil_date(951_782_400), (2000, 2, 29));
    assert_eq!(civil_date(1_793_318_400), (2026, 10, 30));
}

// ---------------------------------------------------------- native routes

const WEB_LAYOUT: &str = "pub fn layout(children: Html) -> Html {\n    html! {\n        <!DOCTYPE html>\n        <html lang=\"en\">\n            <head>\n                <meta charset=\"UTF-8\" />\n                <link href=@{rahti::asset(\"/css/app.css\")} rel=\"stylesheet\" />\n            </head>\n            <body>\n                <header>\"Site\"</header>\n                @{children}\n            </body>\n        </html>\n    }\n}\n";

fn app(name: &str, config: &str) -> std::path::PathBuf {
    let root = project(name, config);
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(root.join("src/app/layout.rs"), WEB_LAYOUT).unwrap();
    root
}

#[test]
fn each_native_package_gets_a_route_tree_of_its_own() {
    let root = app("native-routes", "{}");
    native_routes(&root).unwrap();

    for (folder, package) in [("android", "Android"), ("desktop", "Windows")] {
        let layout =
            fs::read_to_string(root.join(format!("src/native/{folder}/layout.rs"))).unwrap();
        // A document of its own, so the website's header is not around it.
        assert!(
            layout.contains("\npub const ROOT_LAYOUT: bool = true;\n"),
            "{layout}"
        );
        assert!(layout.contains("@{children}"), "{layout}");
        assert!(!layout.contains("<header>"), "{layout}");
        assert!(
            layout.contains(&format!("the {package} package")),
            "{layout}"
        );
        // The project's own stylesheet, at the template's indentation.
        assert!(
            layout.contains(
                &"            <head>\n                <meta charset=\"UTF-8\" />\n                \
                 <link href=@{rahti::asset(\"/css/app.css\")} rel=\"stylesheet\" />\n                \
                 <link href=@{rahti::asset(\"/css/{folder}.css\")} rel=\"stylesheet\" />\n            </head>"
                    .replace("{folder}", folder)
            ),
            "{layout}"
        );
        assert!(!layout.contains("__"), "{layout}");

        let page = fs::read_to_string(root.join(format!("src/native/{folder}/page.rs"))).unwrap();
        assert!(page.contains("pub async fn page() -> Html"), "{page}");
        assert!(
            page.contains(&format!("Edit src/native/{folder}/page.rs")),
            "{page}"
        );
        assert!(page.contains("class=\"page\""), "{page}");
        assert!(!page.contains("__"), "{page}");

        // Its look and feel: the platform's, not a web page's.
        let css = fs::read_to_string(root.join(format!("public/css/{folder}.css"))).unwrap();
        for rule in [
            "color-scheme: light dark;",
            "font-family: system-ui, sans-serif;",
            "user-select: none;",
            "-webkit-user-drag: none;",
        ] {
            assert!(css.contains(rule), "{folder}: {rule}");
        }
    }
    let android = fs::read_to_string(root.join("public/css/android.css")).unwrap();
    assert!(android.contains("-webkit-tap-highlight-color: transparent;"));
    assert!(android.contains("touch-action: manipulation;"));
    let desktop = fs::read_to_string(root.join("public/css/desktop.css")).unwrap();
    assert!(desktop.contains("cursor: default;"));
}

/// A stylesheet that is there is somebody's, like a tree that is.
#[test]
fn a_native_stylesheet_that_is_there_is_kept() {
    let root = app("native-routes-css", r#"{"app":{"public":"static"}}"#);
    fs::create_dir_all(root.join("static/css")).unwrap();
    fs::write(root.join("static/css/android.css"), "/* mine */\n").unwrap();

    native_routes(&root).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("static/css/android.css")).unwrap(),
        "/* mine */\n"
    );
    assert!(root.join("static/css/desktop.css").is_file());
}

#[test]
fn a_tree_that_is_there_is_somebodys() {
    let root = app("native-routes-kept", "{}");
    fs::create_dir_all(root.join("src/native/android")).unwrap();
    fs::write(root.join("src/native/android/page.rs"), "// mine\n").unwrap();

    native_routes(&root).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("src/native/android/page.rs")).unwrap(),
        "// mine\n"
    );
    assert!(!root.join("src/native/android/layout.rs").exists());
    assert!(root.join("src/native/desktop/page.rs").is_file());

    // Nothing left to write is said, not passed over.
    let message = native_routes(&root).unwrap_err();
    assert!(message.contains("does not overwrite"), "{message}");
}

#[test]
fn the_trees_follow_the_projects_app_directory_and_css_engine() {
    let root = project(
        "native-routes-config",
        r#"{"app":{"dir":"app"},"css":{"engine":"tailwind"}}"#,
    );
    native_routes(&root).unwrap();

    let page = fs::read_to_string(root.join("native/android/page.rs")).unwrap();
    assert!(page.contains("max-w-2xl"), "{page}");
    assert!(page.contains("Edit native/android/page.rs"), "{page}");

    // No root layout to read the head from: the scaffold's own.
    let layout = fs::read_to_string(root.join("native/desktop/layout.rs")).unwrap();
    assert!(
        layout.contains("rahti::asset(\"/css/styles.css\")"),
        "{layout}"
    );
    assert!(layout.contains("rahti::asset(\"/js/main.js\")"), "{layout}");
}

// ------------------------------------------------------------------ page

fn page_project(name: &str, config: &str) -> std::path::PathBuf {
    let root = project(name, config);
    fs::create_dir_all(root.join("src/tests")).unwrap();
    fs::write(
        root.join("src/tests/mod.rs"),
        "mod support;\nuse support::*;\n\nmod browser;\nmod pages;\nmod rpc;\n",
    )
    .unwrap();
    root
}

#[test]
fn a_route_is_read_as_segments() {
    use Segment::*;
    assert_eq!(parse_route("/notes"), Ok(vec![Static("notes".into())]));
    assert_eq!(
        parse_route("team/members/"),
        Ok(vec![Static("team".into()), Static("members".into())])
    );
    assert_eq!(
        parse_route("/(admin)/orders/[id]"),
        Ok(vec![
            Group("admin".into()),
            Static("orders".into()),
            Dynamic("id".into())
        ])
    );

    for (route, says) in [
        ("/", "names where the page goes"),
        ("/Notes", "is not a route segment"),
        ("/docs/[...slug]", "catch-all"),
        ("/docs/[[...slug]]", "catch-all"),
        ("/_private", "ignores such a directory"),
        ("/a/[x]/[y]", "one path parameter"),
        ("/[id]", "no plain segment"),
    ] {
        let error = parse_route(route).expect_err(route);
        assert!(error.contains(says), "{route}: {error}");
    }
}

#[test]
fn a_page_is_named_from_its_route() {
    let names = page_names(&parse_route("/(admin)/team-members/[id]").unwrap());
    assert_eq!(names.directory, "(admin)/team-members/[id]");
    assert_eq!(names.url, "/team-members/1");
    assert_eq!(names.pattern, "/team-members/{id}");
    assert_eq!(names.title, "Team members");
    assert_eq!(names.module, "team_members");
    assert_eq!(names.parameter.as_deref(), Some("id"));
}

#[test]
fn a_page_with_an_rpc_is_one_file_and_its_tests() {
    let root = page_project("page-rpc", "{}");
    page(&root, "/notes", &["--rpc", "save_note"]).unwrap();

    let source = fs::read_to_string(root.join("src/app/notes/page.rs")).unwrap();
    for part in [
        "use crate::rahti::{self, Html, Validator, html, rpc};",
        "pub struct SaveNoteReply {",
        "pub async fn page() -> Html {",
        "<form onsubmit={send(event)}>",
        "await pp.rpc(\"save_note\", Object.fromEntries(new FormData(form)))",
        "#[rpc]\npub async fn save_note(text: String) -> rahti::Result<SaveNoteReply> {",
        "class=\"page\"",
    ] {
        assert!(source.contains(part), "{part} is missing:\n{source}");
    }
    // What it writes needs no cast, and is as both formatters leave it.
    assert!(
        !source.contains("@type") && !source.contains("@param"),
        "{source}"
    );
    assert_eq!(crate::fmt::format_source(&source).unwrap(), source);

    let tests = fs::read_to_string(root.join("src/tests/notes.rs")).unwrap();
    for part in [
        "async fn the_notes_page_renders()",
        "get(\"/notes\")",
        "async fn the_save_note_rpc_answers()",
        "rpc(\"/notes\", \"save_note\", r#\"{\"text\":\"hello\"}\"#)",
        "StatusCode::UNPROCESSABLE_ENTITY",
        "StatusCode::BAD_REQUEST",
    ] {
        assert!(tests.contains(part), "{part} is missing:\n{tests}");
    }

    // Declared where rustfmt keeps it.
    let declared = fs::read_to_string(root.join("src/tests/mod.rs")).unwrap();
    assert!(
        declared.ends_with("mod browser;\nmod notes;\nmod pages;\nmod rpc;\n"),
        "{declared}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_page_alone_has_no_script_and_one_test() {
    let root = page_project(
        "page-plain",
        r#"{"app":{"dir":"app"},"css":{"engine":"tailwind"}}"#,
    );
    page(&root, "team/members", &[]).unwrap();

    let source = fs::read_to_string(root.join("app/team/members/page.rs")).unwrap();
    assert!(
        source.contains("use crate::rahti::{Html, html};"),
        "{source}"
    );
    assert!(source.contains("\"Team members\""), "{source}");
    assert!(source.contains("max-w-2xl"), "{source}");
    assert!(
        !source.contains("<script>") && !source.contains("#[rpc]"),
        "{source}"
    );

    let tests = fs::read_to_string(root.join("src/tests/team_members.rs")).unwrap();
    assert!(tests.contains("get(\"/team/members\")"), "{tests}");
    assert!(!tests.contains("rpc("), "{tests}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_dynamic_page_takes_its_parameter() {
    let root = page_project("page-dynamic", "{}");
    page(&root, "/orders/[id]", &["--rpc", "cancel_order"]).unwrap();

    let source = fs::read_to_string(root.join("src/app/orders/[id]/page.rs")).unwrap();
    assert!(source.contains("use axum::extract::Path;"), "{source}");
    assert!(
        source.contains("pub async fn page(Path(id): Path<String>) -> Html {"),
        "{source}"
    );
    assert!(source.contains("@{&id}"), "{source}");
    assert_eq!(crate::fmt::format_source(&source).unwrap(), source);

    let tests = fs::read_to_string(root.join("src/tests/orders.rs")).unwrap();
    assert!(tests.contains("get(\"/orders/1\")"), "{tests}");
    assert!(
        tests.contains("rpc(\"/orders/1\", \"cancel_order\""),
        "{tests}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_page_never_overwrites() {
    let root = page_project("page-refuse", "{}");
    page(&root, "/notes", &[]).unwrap();
    let written = fs::read_to_string(root.join("src/app/notes/page.rs")).unwrap();

    // The page is there.
    let error = page(&root, "/notes", &["--rpc", "save_note"]).unwrap_err();
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(
        fs::read_to_string(root.join("src/app/notes/page.rs")).unwrap(),
        written
    );

    // An API route holds the segment.
    fs::create_dir_all(root.join("src/app/api")).unwrap();
    fs::write(root.join("src/app/api/route.rs"), "").unwrap();
    let error = page(&root, "/api", &[]).unwrap_err();
    assert!(
        error.contains("src/app/api/route.rs already exists"),
        "{error}"
    );

    // Its tests' file is taken: nothing is written, the page included.
    fs::write(root.join("src/tests/reports.rs"), "").unwrap();
    let error = page(&root, "/reports", &[]).unwrap_err();
    assert!(
        error.contains("src/tests/reports.rs already exists"),
        "{error}"
    );
    assert!(!root.join("src/app/reports").exists());

    // An rpc is a Rust function's name, and not one a page already means.
    for (name, says) in [
        ("save-note", "snake_case"),
        ("page", "already gives a meaning"),
    ] {
        let error = page(&root, "/more", &["--rpc", name]).unwrap_err();
        assert!(error.contains(says), "{name}: {error}");
    }
    assert!(page(&root, "/more", &["--force"]).is_err());
    assert!(!root.join("src/app/more").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_project_without_a_suite_gets_the_page_alone() {
    let root = project("page-no-tests", "{}");
    page(&root, "/notes", &["--rpc", "save_note"]).unwrap();
    assert!(root.join("src/app/notes/page.rs").is_file());
    assert!(!root.join("src/tests").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_test_module_is_declared_once_and_in_order() {
    let tests = "mod support;\nuse support::*;\n\nmod browser;\nmod pages;\n";
    let amended = with_test_module(tests, "notes").unwrap();
    assert_eq!(
        amended,
        "mod support;\nuse support::*;\n\nmod browser;\nmod notes;\nmod pages;\n"
    );
    assert_eq!(with_test_module(&amended, "notes"), None);
    assert_eq!(
        with_test_module(tests, "zones").unwrap(),
        "mod support;\nuse support::*;\n\nmod browser;\nmod pages;\nmod zones;\n"
    );
    assert_eq!(
        with_test_module("use super::*;\n", "notes").unwrap(),
        "use super::*;\n\nmod notes;\n"
    );
}

#[test]
fn a_component_is_one_file_named_for_its_tag() {
    let root = project("component", r#"{ "css": { "engine": "plain" } }"#);
    component(&root, "DateField", &["--field"]).unwrap();
    component(&root, "Notice", &[]).unwrap();

    let field = fs::read_to_string(root.join("src/components/date_field.rs")).unwrap();
    // Its props are its parameters: its script declares no type for them.
    assert!(!field.contains("Props"), "{field}");
    for part in [
        "use crate::rahti::client::{Callback, Prop};",
        "`<DateField label=\"Email\" name=\"email\"",
        "#[component]\npub fn DateField(\n    label: &str,\n    name: &str,\n    value: Option<Prop<String>>,\n    error: Option<Prop<String>>,\n    on_change: Callback<String>,\n) -> Html {",
        "<label class=\"field\">",
        "@{label}",
        "name=@{name}",
        "value={pp.props.value ?? \"\"}",
        "<small class=\"field-error\" hidden={!pp.props.error}>{pp.props.error}</small>",
        "oninput={pp.props.onChange(event.currentTarget.value)}",
    ] {
        assert!(field.contains(part), "{part} is missing:\n{field}");
    }
    // A second field left as generated is the first one again, which
    // `check` says; once it is a field of its own the two are two.
    component(&root, "TimeField", &["--field"]).unwrap();
    assert_eq!(rahti_build::duplicates::find(&root).1.len(), 1);
    let time = root.join("src/components/time_field.rs");
    let own = fs::read_to_string(&time)
        .unwrap()
        .replace("name=@{name}", "type=\"time\" name=@{name}");
    fs::write(&time, own).unwrap();
    assert!(rahti_build::duplicates::find(&root).1.is_empty());
    assert_eq!(crate::fmt::format_source(&field).unwrap(), field);

    let notice = fs::read_to_string(root.join("src/components/notice.rs")).unwrap();
    assert!(
        notice.contains("pub fn Notice(title: &str, children: Html) -> Html {"),
        "{notice}"
    );
    assert!(!notice.contains("<script>"), "{notice}");
    assert_eq!(crate::fmt::format_source(&notice).unwrap(), notice);
}

#[test]
fn a_component_is_refused_rather_than_overwritten_or_misnamed() {
    let root = project("component-refused", "{}");
    component(&root, "Notice", &[]).unwrap();
    let written = fs::read_to_string(root.join("src/components/notice.rs")).unwrap();
    let error = component(&root, "Notice", &["--field"]).unwrap_err();
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(
        fs::read_to_string(root.join("src/components/notice.rs")).unwrap(),
        written
    );
    for name in ["notice", "date-field", "Date_Field", "9Lives", "Type"] {
        let error = component(&root, name, &[]).unwrap_err();
        assert!(error.contains("PascalCase"), "{name}: {error}");
    }
    assert!(
        component(&root, "Other", &["--input"])
            .unwrap_err()
            .contains("unknown option")
    );
    assert_eq!(snake("DateField"), "date_field");
    assert_eq!(snake("Notice"), "notice");
}

/// What the generator writes is rendered by `/contracts/fields` in this
/// workspace and proven there in a browser.
#[test]
fn the_generated_components_are_the_ones_this_workspace_proves() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The demonstration application exists only in the development workspace.
    if !root.join("src/components/text_field.rs").is_file() {
        return;
    }
    for (file, name, field) in [
        ("src/components/text_field.rs", "TextField", true),
        ("src/components/notice.rs", "Notice", false),
    ] {
        let proven = fs::read_to_string(root.join(file))
            .unwrap()
            .replace('\r', "");
        assert_eq!(
            proven,
            component_source(name, field, true),
            "{file} has drifted"
        );
    }
}

#[test]
fn table_generation_validates_names_and_never_overwrites() {
    let root = project(
        "table-creation",
        r#"{"db":{"backend":"sqlite","models":"src/entities","migrations":"src/schema"}}"#,
    );
    fs::create_dir_all(root.join("src/tests")).unwrap();
    fs::write(root.join("src/tests/mod.rs"), "mod pages;\n").unwrap();
    assert!(table::generate(&root, &["invoice", "reference:string"]).is_err());
    table::probe(&root).unwrap();
    for args in [
        &["../invoice", "field:i32"][..],
        &["invoice", "id:i32"],
        &["invoice", "price:unknown"],
        &["invoice", "paid:bool", "paid:bool"],
        &["invoice", "gen:i32"],
        &["invoice", "note:text:unique"],
    ] {
        assert!(table::generate(&root, args).is_err());
    }
    assert!(!root.join("src/entities/invoice.rs").exists());
    let fields = [
        "invoice",
        "reference:string:unique",
        "paid:bool",
        "note:text:nullable",
    ];
    table::generate(&root, &fields).unwrap();
    let source = fs::read_to_string(root.join("src/entities/invoice.rs")).unwrap();
    assert!(source.contains("pub note: Option<String>"));
    assert!(source.contains("#[sea_orm(unique)]"));
    assert!(table::generate(&root, &fields).is_err());
    assert_eq!(fs::read_dir(root.join("src/schema")).unwrap().count(), 1);
    assert!(
        fs::read_to_string(root.join("src/tests/mod.rs"))
            .unwrap()
            .contains("mod table_invoice;")
    );
}

const COUNTRIES: &str = "src/tests/data_load/countries.json";

/// A project with a `country` table and the rows the demo suite loads.
fn data_project(name: &str, backend: &str) -> std::path::PathBuf {
    let root = project(name, &format!(r#"{{"db":{{"backend":"{backend}"}}}}"#));
    for dir in ["src/models", "src/migrations", "src/tests/data_load"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("src/tests/mod.rs"), "mod pages;\n").unwrap();
    fs::write(
        root.join("src/models/country.rs"),
        r#"use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "country")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub iso_code: String,
    #[sea_orm(unique)]
    pub name: String,
    pub population: Option<i64>,
    pub area: f64,
    pub active: bool,
    pub r#type: String,
    pub added_at: i64,
}
"#,
    )
    .unwrap();
    root
}

fn migrations_of(root: &Path) -> Vec<std::path::PathBuf> {
    fs::read_dir(root.join("src/migrations"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// The migration the demo suite runs on a real database is, to the letter,
/// what the generator writes.
#[test]
fn the_data_migration_is_the_one_the_demo_suite_runs() {
    let root = data_project("data-load", "sqlite");
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The published CLI runs the same generator without the demonstration app.
    let has_demo = demo.join("src/tests/data_load.rs").is_file();
    if has_demo {
        fs::copy(demo.join(COUNTRIES), root.join(COUNTRIES)).unwrap();
    } else {
        let rows: Vec<_> = (1..=250)
            .map(|i| {
                serde_json::json!({
                    "isoCode": format!("C{i:03}"), "name": format!("Country {i}"),
                    "area": 1.5, "active": false, "source": "synthetic"
                })
            })
            .collect();
        fs::write(root.join(COUNTRIES), serde_json::to_vec(&rows).unwrap()).unwrap();
    }
    let args = [
        "country",
        "./src/tests/data_load/countries.json",
        "--key",
        "iso_code",
        "--skip",
        "source",
        "--set",
        "added_at=1700000000000",
        "--set",
        "type=state",
    ];
    data::generate(&root, &args).unwrap();
    let written = migrations_of(&root);
    assert_eq!(written.len(), 1);
    if has_demo {
        let proven = demo.join("src/tests/data_load/load_countries.rs");
        assert_eq!(
            fs::read_to_string(&written[0]).unwrap(),
            fs::read_to_string(proven).unwrap().replace('\r', "")
        );
    }
    let test = fs::read_to_string(root.join("src/tests/load_countries.rs")).unwrap();
    assert!(test.contains(r#"("country", 250)"#), "{test}");
    let collector = fs::read_to_string(root.join("src/tests/mod.rs")).unwrap();
    assert!(collector.contains("mod load_countries;"));

    // The same file is not written twice.
    data::generate(&root, &args).unwrap_err();
    assert_eq!(migrations_of(&root).len(), 1);
}

/// Every key of the file and every column of the table is accounted for, a
/// bad value is named by its row, and a refusal writes nothing.
#[test]
fn a_data_file_is_refused_with_the_reason_and_the_row() {
    let root = data_project("data-refused", "sqlite");
    let file = "data.json";
    let refused = |rows: &str, args: &[&str]| {
        fs::write(root.join(file), rows).unwrap();
        let args = [&["country", file][..], args].concat();
        data::generate(&root, &args).unwrap_err()
    };
    let set = [
        "--key",
        "iso_code",
        "--set",
        "added_at=1",
        "--set",
        "type=x",
    ];
    let row = |code: &str, name: &str, area: &str| {
        format!(r#"{{"isoCode":{code},"name":"{name}","area":{area},"active":true}}"#)
    };

    let good = format!("[{}]", row("\"A\"", "a", "1"));
    for (rows, args, said) in [
        ("{}", &set[..], "not a JSON array of objects"),
        ("[]", &set, "holds no rows"),
        (&good, &set[2..], "with --key. It can be `iso_code`, `name`"),
        (
            &good,
            &["--key", "area", "--set", "added_at=1", "--set", "type=x"],
            "`area` cannot be the key",
        ),
        (&good, &set[..4], "does not have: `type`"),
        (
            &good,
            &["--key", "iso_code", "--set", "added_at=soon"],
            "added_at=soon is not a i64",
        ),
        (
            &good,
            &["--key", "iso_code", "--set", "name=x"],
            "in the file and in --set",
        ),
        (
            &good,
            &["--key", "iso_code", "--skip", "nmae"],
            "`nmae` is neither",
        ),
        (
            r#"[{"isoCode":"A","colour":1}]"#,
            &set,
            "no column for: `colour`",
        ),
        (
            r#"[{"isoCode":"A","iso_code":"A"}]"#,
            &set,
            "are both the column `iso_code`",
        ),
    ] {
        let error = refused(rows, args);
        assert!(error.contains(said), "{rows} {args:?}: {error}");
    }

    let rows = [
        row("\"A\"", "a", "1"),
        row("7", "b", "1"),
        row("\"A\"", "c", "\"wide\""),
        row("null", "a", "1"),
    ];
    let error = refused(&format!("[{}]", rows.join(",")), &set);
    for said in [
        "has 5 problem(s). Nothing written.",
        "row 2: `isoCode` is 7, not a String",
        "row 3: `isoCode` \"A\" is also row 1",
        "row 4: `isoCode` is missing",
        "row 4: `name` \"a\" is also row 1",
        "row 3: `area` is \"wide\", not a f64",
    ] {
        assert!(error.contains(said), "{said}: {error}");
    }

    assert!(migrations_of(&root).is_empty());
    assert!(!root.join("src/tests/data.rs").exists());
    let error = data::generate(&root, &["countri", file]).unwrap_err();
    assert!(error.contains("The tables are: country"), "{error}");
    let outside = ["country", "../data.json", "--key", "iso_code"];
    data::generate(&root, &outside).unwrap_err();
}

/// PostgreSQL's own numbering does not see an id a migration wrote.
#[test]
fn an_automatic_id_is_not_loaded_on_postgres() {
    let rows = r#"[{"id":1,"isoCode":"A","name":"a","area":1,"active":true}]"#;
    let args = [
        "country",
        "data.json",
        "--key",
        "iso_code",
        "--set",
        "added_at=1",
        "--set",
        "type=x",
    ];
    let postgres = data_project("data-postgres", "postgres");
    fs::write(postgres.join("data.json"), rows).unwrap();
    let error = data::generate(&postgres, &args).unwrap_err();
    assert!(error.contains("--skip id"), "{error}");
    data::generate(&postgres, &[&args[..], &["--skip", "id"]].concat()).unwrap();

    let sqlite = data_project("data-sqlite-id", "sqlite");
    fs::write(sqlite.join("data.json"), rows).unwrap();
    data::generate(&sqlite, &args).unwrap();
}

/// A key made of two columns repeats in each of them, and a table named
/// after something the migration uses keeps its own name.
#[test]
fn a_key_of_several_columns_may_repeat_in_one() {
    let root = data_project("data-composite", "sqlite");
    fs::write(
        root.join("src/models/row.rs"),
        r#"use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "row")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub code: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub place: i32,
    pub label: String,
}
"#,
    )
    .unwrap();
    let rows = r#"[{"code":"A","place":1,"label":"a"},{"code":"B","place":1,"label":"b"}]"#;
    fs::write(root.join("places.json"), rows).unwrap();
    data::generate(&root, &["row", "places.json", "--key", "code"]).unwrap();
    let source = fs::read_to_string(&migrations_of(&root)[0]).unwrap();
    assert!(source.contains("enum RowTable {"), "{source}");
    assert!(source.contains("#[sea_orm(iden = \"row\")]"), "{source}");
}

const PLACES: &str = "src/tests/data_load/places.json";

/// Rows with every kind of link: more of them than one statement takes.
fn places() -> String {
    let rows: Vec<String> = (1..=120)
        .map(|n| {
            let region = ["North", "South"][n % 2];
            let guide = match n % 3 {
                0 => format!(r#""g{}@example.test""#, n % 2),
                _ => "null".to_string(),
            };
            let codes = ["[]", "[1]", "[1,2]"][n % 3];
            let notes = match n % 4 {
                0 => String::new(),
                _ => format!(r#","openingNotes":["Note {n}","Second line"]"#),
            };
            format!(
                r#"{{"name":"Place {n}","region":"{region}","guide":{guide},"languages":{codes},"aliases":["P{n}","Alias {n}"],"tags":["a","b{n}"]{notes}}}"#
            )
        })
        .collect();
    format!("[\n{}\n]\n", rows.join(",\n"))
}

/// Entities with only what the loader reads.
fn entity(root: &Path, table: &str, columns: &str) {
    let source = format!(
        "use sea_orm::entity::prelude::*;\n\n\
         #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]\n\
         #[sea_orm(table_name = \"{table}\")]\npub struct Model {{\n{columns}\n}}\n"
    );
    fs::write(root.join(format!("src/models/{table}.rs")), source).unwrap();
}

fn places_project(name: &str) -> std::path::PathBuf {
    let root = data_project(name, "sqlite");
    let id = "#[sea_orm(primary_key)] pub id: i32,";
    let held = "#[sea_orm(primary_key, auto_increment = false)]";
    entity(
        &root,
        "place",
        &format!(
            "{id} #[sea_orm(unique)] pub name: String, pub region_id: i32, \
             pub lead: Option<String>, pub tags: String, pub ratio: Option<f64>,"
        ),
    );
    let related = root.join("src/models/place.rs");
    let source = fs::read_to_string(&related).unwrap()
        + r#"
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::guide::Entity",
        from = "Column::Lead",
        to = "super::guide::Column::Code"
    )]
    Guide,
}
"#;
    fs::write(related, source).unwrap();
    entity(&root, "region", &format!("{id} pub name: String,"));
    entity(
        &root,
        "guide",
        &format!("{held} pub code: String, pub email: String,"),
    );
    entity(&root, "language", &format!("{id} pub number: i64,"));
    entity(
        &root,
        "place_language",
        &format!("{held} pub place_id: i32, {held} pub language_id: i32, pub added_at: i64,"),
    );
    entity(
        &root,
        "place_alias",
        &format!("{id} pub place_id: i32, #[sea_orm(unique)] pub alias: String,"),
    );
    entity(
        &root,
        "place_note",
        &format!("{held} pub place_id: i32, pub body: String,"),
    );
    entity(&root, "note", &format!("{id} pub body: String,"));
    fs::write(root.join(PLACES), places()).unwrap();
    root
}

const PLACE_ARGS: [&str; 19] = [
    "place",
    PLACES,
    "--key",
    "name",
    "--link",
    "region=region.name",
    "--link",
    "guide=guide.email",
    "--link",
    "languages=language.number",
    "--link",
    "aliases=place_alias.alias",
    "--link",
    "openingNotes=place_note.body",
    "--lines",
    "tags,openingNotes",
    "--set",
    "place_language.added_at=7",
    "--exact",
];

/// The linked migration the demo suite runs on a real database is, to the
/// letter, what the generator writes. The published CLI has no demo beside
/// it, and still generates one.
#[test]
fn a_data_file_fills_the_tables_linked_to_its_own() {
    let root = places_project("data-links");
    data::generate(&root, &PLACE_ARGS).unwrap();
    let written = fs::read_to_string(&migrations_of(&root)[0]).unwrap();
    let test = fs::read_to_string(root.join("src/tests/load_places.rs")).unwrap();
    for counted in [
        r#"("place", 120)"#,
        r#"("place_language", 120)"#,
        r#"("place_alias", 240)"#,
        r#"("place_note", 90)"#,
    ] {
        assert!(test.contains(counted), "{counted}: {test}");
    }

    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/tests/data_load");
    if demo.is_dir() {
        let proven = |name: &str| {
            fs::read_to_string(demo.join(name))
                .unwrap()
                .replace('\r', "")
        };
        assert_eq!(places(), proven("places.json"));
        assert_eq!(written, proven("load_places.rs"));
    }
}

/// A link that could mean two things, or nothing, is refused by name.
#[test]
fn a_link_is_refused_with_what_the_tables_lack() {
    let root = places_project("data-links-refused");
    let held = "#[sea_orm(primary_key, auto_increment = false)]";
    let refused = |rows: &str, args: &[&str]| {
        fs::write(root.join("p.json"), format!("[{rows}]")).unwrap();
        let args = [&["place", "p.json", "--key", "name"][..], args].concat();
        data::generate(&root, &args).unwrap_err()
    };
    let one = |key: &str, value: &str| format!(r#"{{"name":"a","tags":"t","{key}":{value}}}"#);
    let region = one("region", "\"N\"");
    let set = ["--set", "region_id=1"];
    let with = |link: &'static str| [&["--link", link][..], &set].concat();
    for (rows, args, said) in [
        (
            &region,
            vec!["--link", "region"],
            "written `--link key=table.column`",
        ),
        (&region, vec![], "--link <key>=<table>.<column>"),
        (
            &region,
            vec!["--link", "area=region.name"],
            "no row of the file has that key",
        ),
        (
            &region,
            vec!["--link", "region=regions.name"],
            "The tables are:",
        ),
        (
            &region,
            vec!["--link", "region=region.title"],
            "It has `id`, `name`",
        ),
        (
            &region,
            vec!["--link", "region=place.name"],
            "a row of `place` itself",
        ),
        (
            &region,
            with("region=region.name"),
            "given by --link and by the file or --set",
        ),
        (
            &one("region", "[\"N\"]"),
            vec!["--link", "region=region.name"],
            "has room for one in `region_id`",
        ),
        (
            &one("note", "\"n\""),
            with("note=note.body"),
            "nothing links `place` to `note`",
        ),
        (
            &one("spoken", "[1]"),
            with("spoken=language.number"),
            "--set place_language.added_at=<value>",
        ),
        (
            &one("notes", "[\"n\"]"),
            with("notes=place_note.body"),
            "--lines notes",
        ),
        (
            &one("notes", "\"n\""),
            [with("notes=place_note.body"), vec!["--lines", "notes"]].concat(),
            "is not a list",
        ),
        (
            &one("notes", "\"n\""),
            [
                with("notes=place_note.body"),
                vec!["--set", "place_note.at=1"],
            ]
            .concat(),
            "`place_note.at` is not a column",
        ),
        (
            &one("ratio", "[\"x\"]"),
            [&set[..], &["--lines", "ratio"]].concat(),
            "`ratio` is not text",
        ),
        (
            &one("alias", "[\"x\",\"x\"]"),
            with("alias=place_alias.alias"),
            "holds \"x\" twice",
        ),
        (
            &one("alias", "[\"x\",2]"),
            with("alias=place_alias.alias"),
            "row 1: `alias` holds 2, not a String",
        ),
    ] {
        let error = refused(rows, &args);
        assert!(error.contains(said), "{rows} {args:?}: {error}");
    }

    let mixed = format!("{},{}", one("alias", "\"x\""), one("alias", "[\"y\"]"));
    let error = refused(&mixed, &with("alias=place_alias.alias"));
    assert!(
        error.contains("one value in row 1 and a list in row 2"),
        "{error}"
    );
    let lines = r#"{"name":"a","tags":["one\ntwo"]}"#;
    let error = refused(lines, &["--set", "region_id=1", "--lines", "tags"]);
    assert!(error.contains("which is two lines"), "{error}");
    let missing = r#"{"name":"a","tags":"t","region":"N"},{"name":"b","tags":"t"}"#;
    let error = refused(missing, &["--link", "region=region.name"]);
    assert!(error.contains("row 2: `region` is missing"), "{error}");

    entity(
        &root,
        "place_dialect",
        &format!("{held} pub place_id: i32, {held} pub language_id: i32,"),
    );
    let error = refused(&one("spoken", "[1]"), &with("spoken=language.number"));
    assert!(
        error.contains("`place_dialect`, `place_language` each join"),
        "{error}"
    );
    assert!(migrations_of(&root).is_empty());
}

/// `pocket` beside `Pocket` is a slip until the command says otherwise.
#[test]
fn keys_that_differ_only_in_capitals_are_refused_unless_meant() {
    let root = data_project("data-capitals", "sqlite");
    let row = |code: &str, name: &str| {
        format!(r#"{{"isoCode":"{code}","name":"{name}","area":1,"active":true}}"#)
    };
    let rows = [row("Åx", "a"), row("b", "Same"), row("åX", "same")].join(",");
    fs::write(root.join("capitals.json"), format!("[{rows}]")).unwrap();
    let args = [
        "country",
        "capitals.json",
        "--key",
        "iso_code",
        "--set",
        "added_at=1",
        "--set",
        "type=x",
    ];
    let error = data::generate(&root, &args).unwrap_err();
    let said = r#"row 3: `isoCode` "åX" is "Åx" of row 1, but for capitals or the spaces around it. --exact loads both"#;
    assert!(error.contains(said), "{error}");
    // The other unique column is the database's to judge, and only noted.
    assert!(error.contains("has 1 problem(s)"), "{error}");
    assert!(migrations_of(&root).is_empty());

    data::generate(&root, &[&args[..], &["--exact"]].concat()).unwrap();
    let source = fs::read_to_string(&migrations_of(&root)[0]).unwrap();
    assert!(!source.contains("to_lowercase"), "{source}");

    let rows = r#"[{"isoCode":"A","name":"a","area":1,"active":true,"id":1}]"#;
    fs::write(root.join("numbers.json"), rows).unwrap();
    let args = [
        "country",
        "numbers.json",
        "--key",
        "id",
        "--set",
        "added_at=1",
        "--set",
        "type=x",
        "--exact",
    ];
    let error = data::generate(&root, &args).unwrap_err();
    assert!(error.contains("`id` is a i32"), "{error}");
}

/// A project of these tables, each one's columns, and `rows` in `rows.json`.
fn rows_project(name: &str, tables: &[(&str, &str)], rows: &str) -> std::path::PathBuf {
    let root = data_project(name, "sqlite");
    for (table, columns) in tables {
        entity(&root, table, columns);
    }
    fs::write(root.join("rows.json"), rows).unwrap();
    root
}

const ID: &str = "#[sea_orm(primary_key)] pub id: i32,";
const HELD: &str = "#[sea_orm(primary_key, auto_increment = false)]";

/// What a database would refuse only when the migration runs is refused here.
#[test]
fn a_data_file_is_refused_for_what_the_database_would_refuse() {
    let columns = format!(
        "{ID} #[sea_orm(column_type = \"String(StringLen::N(9))\")] pub name: String, \
         #[sea_orm(unique)] pub slug: Option<String>,"
    );
    let word = format!("{ID} pub item_id: i32, #[sea_orm(unique)] pub word: String,");
    let tables = [("item", columns.as_str()), ("word", word.as_str())];
    let root = rows_project("data-database", &tables, "[]");
    let refused = |rows: &str, args: &[&str]| {
        fs::write(root.join("rows.json"), rows).unwrap();
        let args = [&["item", "rows.json", "--key", "name"][..], args].concat();
        data::generate(&root, &args).unwrap_err()
    };
    let slug = ["--skip", "slug"];
    let error = refused(r#"[{"name":"a","name":"b"}]"#, &slug);
    assert!(error.contains("`name` is given twice in a row"), "{error}");
    let error = refused(r#"[{"name":"a"},{"name":" "}]"#, &slug);
    assert!(error.contains("row 2: `name` is blank"), "{error}");
    let error = refused(r#"[{"name":"pocket"},{"name":"Pocket "}]"#, &slug);
    assert!(error.contains("row 2: `name` \"Pocket \" is"), "{error}");
    let error = refused(r#"[{"name":"a\u0000b"}]"#, &slug);
    assert!(error.contains("which has a NUL character"), "{error}");
    let error = refused(r#"[{"name":"0123456789"}]"#, &slug);
    assert!(
        error.contains("is 10 characters, and the column holds 9"),
        "{error}"
    );
    let two = r#"[{"name":"a"},{"name":"b"}]"#;
    let error = refused(two, &["--set", "slug=x"]);
    assert!(error.contains("`slug` is unique, and --set"), "{error}");
    let error = refused(
        r#"[{"name":"a","w":["x"]},{"name":"b","w":["x"]}]"#,
        &["--skip", "slug", "--link", "w=word.word"],
    );
    assert!(
        error.contains("row 2: `w` \"x\" is also in row 1"),
        "{error}"
    );
    assert!(migrations_of(&root).is_empty());
}

/// A column or table named with a single letter, a sign or a leading digit
/// keeps that name in the migration, and a negative value its sign.
#[test]
fn a_data_migration_spells_out_the_names_a_derive_would_change() {
    let columns = format!(
        "{ID} pub x_y: String, #[sea_orm(column_name = \"first-name\")] pub first: String, \
         #[sea_orm(column_name = \"2fa\")] pub two: bool, pub rank: i32,"
    );
    let rows = r#"[{"x_y":"a","first":"b","two":true}]"#;
    let root = rows_project("data-names", &[("a_b", columns.as_str())], rows);
    let args = ["a_b", "rows.json", "--key", "x_y", "--set", "rank=-1"];
    data::generate(&root, &args).unwrap();
    let source = fs::read_to_string(&migrations_of(&root)[0]).unwrap();
    for expected in [
        "#[sea_orm(iden = \"a_b\")]\n    Table",
        "#[sea_orm(iden = \"x_y\")]\n    XY",
        "#[sea_orm(iden = \"first-name\")]\n    FirstName",
        "#[sea_orm(iden = \"2fa\")]\n    N2fa",
        "(-1i32).into()",
    ] {
        assert!(source.contains(expected), "{expected}\n{source}");
    }
    fs::write(root.join("src/tests/db_probe.rs"), "").unwrap();
    table::generate(&root, &["c_d", "x_y:i32"]).unwrap();
    let migrations = migrations_of(&root);
    let table = migrations
        .iter()
        .find(|path| path.to_string_lossy().ends_with("create_c_d.rs"))
        .unwrap();
    let source = fs::read_to_string(table).unwrap();
    for expected in ["(iden = \"c_d\")", "(iden = \"x_y\")"] {
        assert!(source.contains(expected), "{source}");
    }
}

/// A statement holds fewer rows when they are large, two files or tables of
/// one name get a migration each, and the same load is not written twice.
#[test]
fn a_data_migration_fits_its_rows_and_has_a_name_of_its_own() {
    let columns = format!("{ID} pub name: String,");
    let tables = [("item", columns.as_str()), ("copy", columns.as_str())];
    let long = "x".repeat(60_000);
    let rows: Vec<_> = (0..30)
        .map(|i| serde_json::json!({ "name": format!("{i}{long}") }))
        .collect();
    let rows = serde_json::to_string(&rows).unwrap();
    let root = rows_project("data-sizes", &tables, &rows);
    let load = |table: &str| data::generate(&root, &[table, "rows.json", "--key", "name"]);
    load("item").unwrap();
    let first = &migrations_of(&root)[0];
    let source = fs::read_to_string(first).unwrap();
    assert!(source.contains("const CHUNK: usize = 5;"), "{source}");
    let error = load("item").unwrap_err();
    assert!(
        error.contains("already loads rows.json into `item`"),
        "{error}"
    );
    // The next one runs after it, also when written in the same second or
    // after one named for the clock.
    let clock = first.to_string_lossy().replace("_load_rows.rs", "");
    let clock = format!("{}_235959_load_rows.rs", clock.rsplit_once('_').unwrap().0);
    fs::rename(first, &clock).unwrap();
    load("copy").unwrap();
    let last = migrations_of(&root)
        .into_iter()
        .find(|path| path.to_string_lossy().ends_with("load_copy_from_rows.rs"))
        .unwrap();
    assert!(last.to_string_lossy().contains("_235960_"), "{last:?}");
    assert!(root.join("src/tests/load_copy_from_rows.rs").is_file());
}

/// A pointer holds the column its relation names, two tables that point at
/// each other are looked up and not added to, and the kinds have to agree.
#[test]
fn a_link_follows_the_column_the_relation_names() {
    let group = format!("{ID} #[sea_orm(unique)] pub code: String, pub name: String,");
    let item = format!(
        "{ID} pub name: String, pub group_code: String, \
         #[sea_orm(belongs_to, from = \"group_code\", to = \"code\")] \
         pub group: HasOne<super::group::Entity>,"
    );
    let rows = r#"[{"name":"a","group":"G"}]"#;
    let tables = [("group", group.as_str()), ("item", item.as_str())];
    let root = rows_project("data-natural", &tables, rows);
    let args = [
        "item",
        "rows.json",
        "--key",
        "name",
        "--link",
        "group=group.name",
    ];
    data::generate(&root, &args).unwrap();
    let source = fs::read_to_string(&migrations_of(&root)[0]).unwrap();
    assert!(
        source.contains("HashMap<String, String> = ids("),
        "{source}"
    );
    assert!(source.contains(r#"["group", "name", "code"]"#), "{source}");

    let group = format!("{ID} pub name: String, pub item_id: Option<i32>,");
    let item = format!("{ID} pub name: String, pub group_id: i32,");
    let tables = [("group", group.as_str()), ("item", item.as_str())];
    let root = rows_project("data-mutual", &tables, rows);
    data::generate(&root, &args).unwrap();
    let source = fs::read_to_string(&migrations_of(&root)[0]).unwrap();
    assert!(source.contains("Item::GroupId"), "{source}");
    assert!(!source.contains("Group::ItemId"), "{source}");

    let item = format!("{ID} pub name: String, pub group_id: String,");
    let tables = [("group", group.as_str()), ("item", item.as_str())];
    let root = rows_project("data-kinds", &tables, rows);
    let error = data::generate(&root, &args).unwrap_err();
    assert!(
        error.contains("one is text and the other a number"),
        "{error}"
    );
}

/// Only rows of another table need the loaded row's id.
#[test]
fn a_table_with_a_key_of_two_columns_can_look_a_value_up() {
    let spot = format!("{HELD} pub a: i32, {HELD} pub b: i32, pub zone_id: i32,");
    let zone = format!("{ID} pub name: String,");
    let rows = r#"[{"a":1,"b":1,"zone":"N"},{"a":2,"b":1,"zone":"N"}]"#;
    let tables = [("spot", spot.as_str()), ("zone", zone.as_str())];
    let root = rows_project("data-two-keys", &tables, rows);
    let link = ["--key", "a", "--link", "zone=zone.name"];
    data::generate(&root, &[&["spot", "rows.json"][..], &link].concat()).unwrap();
    assert_eq!(migrations_of(&root).len(), 1);
}

/// What `generate data` answers for one table of `tables` and its file.
fn load(name: &str, tables: &[(&str, &str)], rows: &str, args: &str) -> Result<String, String> {
    let root = rows_project(name, tables, rows);
    let args: Vec<&str> = args.split(' ').collect();
    let args = [&args[..1], &["rows.json"], &args[1..]].concat();
    data::generate(&root, &args)?;
    Ok(fs::read_to_string(&migrations_of(&root)[0]).unwrap())
}

/// SeaORM leaves a lone numeric key to the database, and no other: a value
/// for one of those is missing until the file or the command gives it.
#[test]
fn a_key_the_database_does_not_number_is_asked_for() {
    let text = "#[sea_orm(primary_key)] pub id: String, pub name: String,";
    let error = load(
        "data-text-id",
        &[("item", text)],
        r#"[{"name":"a"}]"#,
        "item --key name",
    )
    .unwrap_err();
    assert!(error.contains("does not have: `id`"), "{error}");
    let pair = "#[sea_orm(primary_key)] pub code: i32, #[sea_orm(primary_key)] pub rank: i32,";
    let error = load(
        "data-pair-id",
        &[("step", pair)],
        r#"[{"code":1}]"#,
        "step --key code",
    )
    .unwrap_err();
    assert!(error.contains("does not have: `rank`"), "{error}");
    let item = format!("{ID} pub name: String,");
    let word = "#[sea_orm(primary_key)] pub id: Uuid, pub item_id: i32, pub word: String,";
    let error = load(
        "data-child-id",
        &[("item", &item), ("word", word)],
        r#"[{"name":"a","w":["x"]}]"#,
        "item --key name --link w=word.word",
    )
    .unwrap_err();
    assert!(error.contains("`word` needs a `id`"), "{error}");
}

/// A column is left out by its own name when the file writes it another way.
#[test]
fn a_skipped_column_is_not_loaded_under_the_files_name_for_it() {
    let item = format!("{ID} pub name: String, pub made_at: Option<i64>,");
    let source = load(
        "data-skip-column",
        &[("item", &item)],
        r#"[{"name":"a","madeAt":5}]"#,
        "item --key name --skip made_at",
    )
    .unwrap();
    assert!(!source.contains("MadeAt"), "{source}");
}

/// A row that has to name its parent is added to it. Another table that
/// happens to name both does not join them, and a list is not one cover.
#[test]
fn a_row_that_belongs_to_the_loaded_one_is_added_and_not_looked_up() {
    let post = format!("{ID} pub name: String, pub comment_id: Option<i32>,");
    let comment = format!("{ID} pub post_id: i32, pub body: String,");
    let notice = format!("{ID} pub post_id: i32, pub comment_id: i32, pub user_id: i32,");
    let source = load(
        "data-belongs",
        &[("post", &post), ("comment", &comment), ("notice", &notice)],
        r#"[{"name":"a","comments":["x","y"]}]"#,
        "post --key name --link comments=comment.body",
    )
    .unwrap();
    assert!(source.contains("is kept in `comment`"), "{source}");
    assert!(!source.contains("notice"), "{source}");
}

/// The rows of the file and of the tables it fills keep every unique key,
/// also one of several columns and one a link fills in.
#[test]
fn rows_that_share_a_unique_key_are_refused_by_number() {
    let owner = format!("{ID} pub name: String,");
    let profile = format!("{ID} pub name: String, #[sea_orm(unique)] pub owner_id: i32,");
    let error = load(
        "data-one-to-one",
        &[("owner", &owner), ("profile", &profile)],
        r#"[{"name":"a","owner":"x"},{"name":"b","owner":"x"}]"#,
        "profile --key name --link owner=owner.name",
    )
    .unwrap_err();
    assert!(error.contains("row 2: `owner` is also row 1"), "{error}");

    let page = format!(
        "{ID} pub name: String, #[sea_orm(unique_key = \"s\")] pub site: String, \
         #[sea_orm(unique_key = \"s\")] pub slug: String,"
    );
    let error = load(
        "data-group",
        &[("page", &page)],
        r#"[{"name":"a","site":"x","slug":"y"},{"name":"b","site":"x","slug":"z"},
            {"name":"c","site":"x","slug":"y"}]"#,
        "page --key name",
    )
    .unwrap_err();
    assert!(
        error.contains("row 3: `site`, `slug` are also row 1"),
        "{error}"
    );
    assert!(error.contains("has 1 problem(s)"), "{error}");

    let one = format!("{ID} #[sea_orm(unique)] pub owner_id: i32, pub tag_id: i32,");
    let error = load(
        "data-one-tag",
        &[("owner", &owner), ("tag", &owner), ("owner_tag", &one)],
        r#"[{"name":"a","tags":["x","y"]}]"#,
        "owner --key name --link tags=tag.name",
    )
    .unwrap_err();
    assert!(error.contains("and `owner_tag` takes one"), "{error}");

    let step = format!("{HELD} pub owner_id: i32, {HELD} pub rank: i32, pub body: String,");
    let error = load(
        "data-ranked",
        &[("owner", &owner), ("step", &step)],
        r#"[{"name":"a","steps":["x","y"]}]"#,
        "owner --key name --link steps=step.body --set step.rank=1",
    )
    .unwrap_err();
    assert!(error.contains("and `step` takes one"), "{error}");
}

/// A key may have a name Rust cannot write, and a file has to be in the
/// project to be compiled into it.
#[test]
fn a_reserved_key_is_renamed_and_a_file_outside_is_refused() {
    let item = format!("{ID} pub name: String, pub crate_id: i32,");
    let other = format!("{ID} pub name: String,");
    let source = load(
        "data-reserved",
        &[("item", &item), ("crate", &other)],
        r#"[{"name":"a","crate":"x"}]"#,
        "item --key name --link crate=crate.name",
    )
    .unwrap();
    assert!(source.contains("key_crate: String"), "{source}");

    let root = rows_project("data-outside", &[("item", &other)], "[]");
    for file in ["../rows.json", "C:/rows.json", "/rows.json"] {
        let error = data::generate(&root, &["item", file, "--key", "name"]).unwrap_err();
        assert!(error.contains("is outside the project"), "{error}");
    }
}

/// Problems are listed by row, whatever column or link found them.
#[test]
fn a_refusal_lists_its_rows_in_order() {
    let item = format!("{ID} pub name: String, pub size: i32,");
    let word = format!("{ID} pub item_id: i32, pub word: String,");
    let error = load(
        "data-row-order",
        &[("item", &item), ("word", &word)],
        r#"[{"name":"a","size":1,"w":[2]},{"name":"b","size":"x"},{"name":" ","size":1},
            {"name":"A","size":"y"}]"#,
        "item --key name --link w=word.word",
    )
    .unwrap_err();
    let rows: Vec<&str> = error
        .lines()
        .filter_map(|line| line.trim().split(':').next())
        .skip(1)
        .collect();
    assert_eq!(
        rows,
        ["row 1", "row 2", "row 3", "row 4", "row 4"],
        "{error}"
    );
}

/// The generated test runs on the project's isolated database, which is
/// installed for it. One without what the test needs is named.
#[test]
fn a_data_test_runs_on_the_projects_isolated_database() {
    let item = format!("{ID} pub name: String,");
    let root = rows_project("data-isolated", &[("item", &item)], r#"[{"name":"a"}]"#);
    let args = ["item", "rows.json", "--key", "name"];
    let probe = root.join("src/tests/db_probe.rs");
    fs::write(&probe, "pub(super) async fn isolated() {}").unwrap();
    let error = data::generate(&root, &args).unwrap_err();
    assert!(error.contains("cargo rahti upgrade"), "{error}");
    assert!(migrations_of(&root).is_empty());

    fs::remove_file(&probe).unwrap();
    data::generate(&root, &args).unwrap();
    let installed = fs::read_to_string(&probe).unwrap();
    assert!(installed.contains("async fn empty<T>"), "{installed}");
    let collector = fs::read_to_string(root.join("src/tests/mod.rs")).unwrap();
    assert!(collector.contains("mod db_probe;"), "{collector}");
    let test = fs::read_to_string(root.join("src/tests/load_rows.rs")).unwrap();
    assert!(
        test.contains("super::db_probe::empty(async |db| {"),
        "{test}"
    );
    assert!(!test.contains("sqlite"), "{test}");
}

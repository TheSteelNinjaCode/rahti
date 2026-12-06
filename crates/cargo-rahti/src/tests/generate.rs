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
    for args in [&["--help"][..], &["-h"], &["help"], &[]] {
        assert_eq!(run(args), Ok(()), "{args:?}");
    }
    assert!(USAGE.contains("job-store") && USAGE.contains("native-routes"));
}

#[test]
fn a_first_job_creates_the_module_and_starts_the_workers() {
    let root = project("first", "{}");
    job(&root, "send_receipt", &["--params", "order_id:i64,note"]).unwrap();

    let jobs = fs::read_to_string(root.join(JOBS_FILE)).unwrap();
    assert!(jobs.contains("use rahti::job;"), "{jobs}");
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

#[test]
fn a_second_job_appends_and_changes_nothing_else() {
    let root = project("second", "{}");
    job(&root, "first_job", &[]).unwrap();
    let lib = fs::read_to_string(root.join(LIB_FILE)).unwrap();

    job(&root, "second_job", &[]).unwrap();
    let jobs = fs::read_to_string(root.join(JOBS_FILE)).unwrap();
    assert!(jobs.contains("pub async fn first_job()"), "{jobs}");
    assert!(jobs.contains("pub async fn second_job()"), "{jobs}");
    assert_eq!(jobs.matches("use rahti::job;").count(), 1, "{jobs}");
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
        let layout = fs::read_to_string(root.join(format!("src/app/{folder}/layout.rs"))).unwrap();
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

        let page = fs::read_to_string(root.join(format!("src/app/{folder}/page.rs"))).unwrap();
        assert!(page.contains("pub async fn page() -> Html"), "{page}");
        assert!(
            page.contains(&format!("Edit src/app/{folder}/page.rs")),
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
    fs::create_dir_all(root.join("src/app/android")).unwrap();
    fs::write(root.join("src/app/android/page.rs"), "// mine\n").unwrap();

    native_routes(&root).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("src/app/android/page.rs")).unwrap(),
        "// mine\n"
    );
    assert!(!root.join("src/app/android/layout.rs").exists());
    assert!(root.join("src/app/desktop/page.rs").is_file());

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

    let page = fs::read_to_string(root.join("app/android/page.rs")).unwrap();
    assert!(page.contains("max-w-2xl"), "{page}");
    assert!(page.contains("Edit app/android/page.rs"), "{page}");

    // No root layout to read the head from: the scaffold's own.
    let layout = fs::read_to_string(root.join("app/desktop/layout.rs")).unwrap();
    assert!(
        layout.contains("rahti::asset(\"/css/styles.css\")"),
        "{layout}"
    );
    assert!(layout.contains("rahti::asset(\"/js/main.js\")"), "{layout}");
}

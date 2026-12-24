use super::*;
use crate::templates as t;

/// The lines that call `old_form(`.
fn calls_old_form(source: &str) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("old_form("))
        .map(|(at, _)| at + 1)
        .collect()
}

fn reads_the_project(root: &Path) -> Vec<String> {
    if root.join("public/js/main.js").is_file() {
        vec!["public/js/main.js:1".to_string()]
    } else {
        Vec::new()
    }
}

/// A table shaped as `BREAKING` is: newest first, one entry of each kind.
const TABLE: &[Change] = &[
    Change {
        version: "1.3.0",
        title: "`cargo rahti status` exits 1 on a page that reported an error",
        now: "Load the page and read what it reported.",
        document: "diagnostics.md",
        section: "Outcome",
        uses: Uses::Elsewhere("`cargo rahti status`, after the pages are loaded"),
    },
    Change {
        version: "1.2.0",
        title: "`main.js` is read as a whole",
        now: "Keep the mount call in `main.js`.",
        document: "pulsepoint.md",
        section: "Role in Rahti",
        uses: Uses::Project(reads_the_project),
    },
    Change {
        version: "1.2.0",
        title: "`old_form()` is written `new_form()`",
        now: "Write `new_form()`.",
        document: "rendering-and-components.md",
        section: "Components",
        uses: Uses::Lines(calls_old_form),
    },
];

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-changes-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/components")).unwrap();
    root
}

#[test]
fn a_project_crosses_the_releases_after_its_own_and_up_to_this_one() {
    let versions = |from: &str, to: &str| -> Vec<&str> {
        crossed(TABLE, from, to)
            .iter()
            .map(|change| change.version)
            .collect()
    };
    assert!(versions("1.2.0", "1.2.0").is_empty());
    assert_eq!(versions("1.1.0", "1.2.0"), ["1.2.0", "1.2.0"]);
    assert_eq!(versions("1.2.0", "1.3.0"), ["1.3.0"]);
    assert!(versions("1.3.0", "1.9.0").is_empty());
    // `1.9.0` is earlier than `1.10.0`: versions compare as numbers.
    assert_eq!(versions("0.9.0", "0.10.0"), Vec::<&str>::new());
    assert_eq!(versions("1.1.9", "1.2.10").len(), 2);
    // A version that does not read as one reports nothing.
    assert!(versions("a build", "9.9.9").is_empty());
    assert!(versions("1.0.0", "a build").is_empty());
}

/// The report names the file and line, what to write, and where to read.
#[test]
fn an_upgrade_names_each_file_that_uses_a_changed_construct() {
    let root = project("report");
    fs::write(
        root.join("src/components/date_input.rs"),
        "fn a() {\n    old_form();\n}\nfn b() { old_form(); }\n",
    )
    .unwrap();
    fs::write(root.join("src/components/plain.rs"), "fn x() {}").unwrap();

    let said = report_of(TABLE, &root, "1.1.0", "1.3.0");
    assert!(
        said.contains("Changes to act on since cargo-rahti 1.1.0:"),
        "{said}"
    );
    assert!(
        said.contains("  1.2.0  `old_form()` is written `new_form()`.\n"),
        "{said}"
    );
    assert!(
        said.contains(
            "    Used in: src/components/date_input.rs:2\n             src/components/date_input.rs:4\n"
        ),
        "{said}"
    );
    assert!(said.contains("    Now: Write `new_form()`.\n"), "{said}");
    assert!(
        said.contains("    Read: \"Components\" in docs/conventions/rendering-and-components.md"),
        "{said}"
    );
    assert!(said.contains("docs/conventions/stability.md"), "{said}");
    assert!(!said.contains("changelog"), "{said}");
    // A change the project does not use still says so, and one that is not
    // in source says where it is met, so no entry is left looking unsearched.
    assert!(
        said.contains("    Used in: no file of this project.\n"),
        "{said}"
    );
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

    // A change found by reading the project names the place it found.
    fs::create_dir_all(root.join("public/js")).unwrap();
    fs::write(root.join("public/js/main.js"), "pp.mount();\n").unwrap();
    let said = report_of(TABLE, &root, "1.1.0", "1.2.0");
    assert!(
        said.contains("    Used in: public/js/main.js:1\n"),
        "{said}"
    );
    assert!(!said.contains("1.3.0"), "{said}");

    assert_eq!(report_of(TABLE, &root, "1.3.0", "1.3.0"), "");
    let _ = fs::remove_dir_all(root);
}

/// A project crosses nothing the table does not hold, and `upgrade` then
/// prints nothing.
#[test]
fn a_project_that_crosses_no_change_is_told_nothing() {
    let root = project("quiet");
    assert_eq!(report_of(&[], &root, "0.0.1", "9.9.9"), "");
    assert_eq!(
        report(&root, env!("CARGO_PKG_VERSION"), env!("CARGO_PKG_VERSION")),
        ""
    );
    let _ = fs::remove_dir_all(root);
}

/// A change to a feature reaches the projects that have it.
#[test]
fn a_change_to_an_optional_feature_is_told_only_where_it_is_used() {
    let root = project("optional-feature");
    let told = || report(&root, "0.3.12", "0.4.0");
    assert!(!told().contains("#[socket]"), "{}", told());
    fs::create_dir_all(root.join("docs/conventions")).unwrap();
    fs::write(root.join("docs/conventions/websockets.md"), "").unwrap();
    let said = told();
    assert!(
        said.contains("0.4.0  A message a browser sends over a `#[socket]`"),
        "{said}"
    );
    assert!(
        said.contains("\"The Message Limit\" in docs/conventions/websockets.md"),
        "{said}"
    );
    assert!(!said.contains(".."), "{said}");
    let _ = fs::remove_dir_all(root);
}

fn shipped(document: &str) -> &'static str {
    t::CORE_DOCS
        .iter()
        .chain(&[("websockets.md", t::DOC_WEBSOCKETS)])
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

/// The test table names headings that exist, as an entry must.
#[test]
fn the_sections_a_change_names_are_found_by_their_heading() {
    for change in TABLE {
        assert!(
            shipped(change.document)
                .lines()
                .any(|line| line.starts_with('#')
                    && line.trim_start_matches('#').trim() == change.section),
            "{} has no heading `{}`",
            change.document,
            change.section
        );
    }
}

#[test]
fn changes_are_listed_newest_first() {
    for table in [BREAKING, TABLE] {
        let versions: Vec<_> = table.iter().map(|change| parse(change.version)).collect();
        assert!(versions.iter().all(Option::is_some));
        assert!(versions.windows(2).all(|pair| pair[0] >= pair[1]));
    }
}

/// Only a required file whose emptiness is tested needs an edit: an optional
/// one, a list, and a file no one asks about read as they did.
#[test]
fn a_required_file_that_is_tested_for_bytes_is_named() {
    let source = "pub async fn one(photo: RpcFile) -> Result<()> {\n\
                  if photo.is_empty() { return refuse(); }\n\
                  }\n\
                  pub async fn two(note: String, scan: rahti::RpcFile) {\n\
                  scan.is_empty();\n\
                  }\n\
                  pub async fn three(kept: RpcFile, list: Vec<RpcFile>, maybe: Option<RpcFile>) {\n\
                  list.is_empty(); maybe.is_empty();\n\
                  }\n\
                  use rahti::RpcFile;\n";
    assert_eq!(tests_a_required_file(source), [1, 4]);
}

/// The old name delays nothing and says nothing, so each use is named.
#[test]
fn a_wrapper_with_the_old_hydrate_name_is_named() {
    let old = "html! {\n<section data-rahti-hydrate=\"visible\">\n<Later />\n</section>\n}";
    assert_eq!(delays_by_the_old_name(old), [2]);
    assert!(delays_by_the_old_name(&old.replace("rahti", "pp")).is_empty());
}

/// The shell is beside `src/`, where a search of the source does not look.
#[test]
fn a_shell_that_binds_without_its_paths_is_named() {
    let root = project("native-bind");
    fs::create_dir_all(root.join("native/src")).unwrap();
    let shell = root.join("native/src/lib.rs");

    fs::write(
        &shell,
        "fn start() {\n    EmbeddedServer::bind().await;\n}\n",
    )
    .unwrap();
    assert_eq!(binds_without_paths(&root), ["native/src/lib.rs:2"]);

    fs::write(
        &shell,
        "fn start() { EmbeddedServer::bind(&paths).await; }\n",
    )
    .unwrap();
    assert!(binds_without_paths(&root).is_empty());
    let _ = fs::remove_dir_all(root);
}

/// The store this version writes is not one to replace.
#[test]
fn a_job_store_that_fails_to_find_a_duplicate_is_named() {
    let old = "impl JobStore for Mine {}\nmatch Entity::insert(row).exec_without_returning(connection).await {\n";
    assert_eq!(inserts_jobs_to_fail(old), [2]);
    let now = include_str!("../../assets/templates/job_store.rs");
    assert!(inserts_jobs_to_fail(now).is_empty());
}

/// A job named by a string is found in each form it had. The generated
/// `name::enqueue`, `install` and a handler of some other builder are not.
#[test]
fn a_job_named_by_a_string_is_named() {
    let old = "let queue = Jobs::new()\n\
               .handler(\"send\", send)\n\
               .start();\n\
               queue.enqueue(\"send\", &id).await;\n\
               queue.try_enqueue(\"send\", &id);\n\
               queue.try_enqueue_unique(\"send\", \"key\", &id);\n";
    assert_eq!(names_a_job_by_a_string(old), [2, 3, 4, 5, 6]);
    let now = "rahti::jobs::Jobs::new().install();\n\
               crate::jobs::send::enqueue(id).await?;\n\
               queue()?.submit_now(send::request(id)?).await;\n";
    assert!(names_a_job_by_a_string(now).is_empty());
    assert!(names_a_job_by_a_string("router.handler(index);\nserver.start();\n").is_empty());

    // One line is reported once, and a handler written as a closure does not
    // end the chain it is an argument of.
    let one_line = "let queue = Jobs::new().handler(\"a\", a).handler(\"b\", b).start();\n";
    assert_eq!(names_a_job_by_a_string(one_line), [1]);
    let closure = "let queue = Jobs::new()\n\
                   .handler(\"send\", |job| async move {\n\
                   send(job).await;\n\
                   Ok(())\n\
                   })\n\
                   .start();\n";
    assert_eq!(names_a_job_by_a_string(closure), [2, 6]);
}

/// `handler` and `start` are the removed forms only on the chain a
/// `Jobs::new` begins. A scheduler started in the file that installs the
/// workers is not one, nor is a chain a comment or a line of text names.
#[test]
fn a_scheduler_started_beside_the_workers_is_not_a_removed_job_form() {
    let installs_then_schedules = "rahti::jobs::Jobs::new()\n\
                                   .store(crate::job_store::Store)\n\
                                   .install();\n\
                                   let scheduler = Scheduler::new(queue)\n\
                                   .every(\"refresh\", every, refresh::NAME, payload)\n\
                                   .expect(\"valid interval schedule\")\n\
                                   .start();\n";
    assert!(names_a_job_by_a_string(installs_then_schedules).is_empty());

    let after_a_comment = "// Called after Jobs::new().install().\n\
                           pub fn start_schedule() {\n\
                           let scheduler = Scheduler::new(queue).start();\n\
                           }\n";
    assert!(names_a_job_by_a_string(after_a_comment).is_empty());

    let above_the_statement = "fn start() {\n\
                               // Jobs::new().install() ran first.\n\
                               let scheduler = Scheduler::new(queue)\n\
                               .start();\n\
                               }\n";
    assert!(names_a_job_by_a_string(above_the_statement).is_empty());

    // What an argument starts is the argument's, and so is what the code
    // around the installed queue starts.
    let around = "let scheduler = Scheduler::new(Jobs::new().install()).start();\n\
                  Jobs::new().poll_interval(spawn(|| timer.start())).install();\n";
    assert!(names_a_job_by_a_string(around).is_empty());

    // A page that writes both names as text.
    let text = "<code>\"Jobs::new().store(…)\"</code>\n\
                \" keeps its marks, and \"\n\
                <code>\".start()\"</code>\n";
    assert!(names_a_job_by_a_string(text).is_empty());

    // The documents teach the forms that are left, so nothing in them is
    // reported: the scheduling one starts a scheduler and names `Jobs::new`.
    for document in [
        include_str!("../../assets/docs/task-scheduling.md"),
        include_str!("../../assets/docs/background-jobs.md"),
    ] {
        assert_eq!(names_a_job_by_a_string(document), [0usize; 0]);
    }
}

/// The typed writer, and a `sender()` of something that is no socket, are
/// not the untyped one.
#[test]
fn a_sockets_untyped_sender_is_named() {
    let old = "use rahti::ws::{Socket, SocketSender};\n\
               let all = socket.sender();\n";
    assert_eq!(takes_an_untyped_sender(old), [1, 2]);
    let now = "use crate::rahti::ws::{Socket, TypedSocketSender};\n\
               let all = socket.typed_sender::<Line>();\n";
    assert!(takes_an_untyped_sender(now).is_empty());
    assert!(takes_an_untyped_sender("let tx = channel.sender();\n").is_empty());
}

/// A typed stream holds the untyped one's name and is not one.
#[test]
fn an_untyped_stream_is_named() {
    let old = "pub async fn tail() -> RpcStream {\n\
               let (send, stream): (RpcSender, _) = RpcStream::channel(8);\n";
    assert_eq!(names_an_untyped_stream(old), [1, 2]);
    let now = "pub async fn tail() -> TypedRpcStream<Line> {\n\
               let send: TypedRpcSender<Line> = send;\n";
    assert!(names_an_untyped_stream(now).is_empty());
}

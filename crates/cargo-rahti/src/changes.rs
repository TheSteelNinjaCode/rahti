//! What a release changed that an application has to act on.
//!
//! `cargo rahti upgrade` moves a project from the version that last touched
//! it to this one. A release in between may change what a construct means,
//! and code written from the documents at the earlier version then behaves
//! differently, or is refused, with nothing to say why. This table is the
//! why: each entry names the release, what it does, what to write, and the
//! section that teaches it, and knows how to find the construct in a
//! project's source. `upgrade` prints the entries a project crosses with the
//! `file:line` of every use.
//!
//! A release that replaces a form removes the one it replaces, so an entry
//! is the only place a project hears of it. An entry describes Rahti as it is
//! in this version.
//! `docs/conventions/changelog.md`, which stays in this workspace and ships
//! nowhere, is the same list as prose, release by release, and a test holds
//! every entry here to it.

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

/// The lines that name `EnqueueError::Closed`: a `match` that needs the new
/// arm, or the place a duplicate was read.
fn names_closed(source: &str) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("EnqueueError::Closed"))
        .map(|(at, _)| at + 1)
        .collect()
}

/// The lines that take one required file which the source then asks whether
/// it is empty: how a form with no file chosen was told from one with a file.
fn tests_a_required_file(source: &str) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            line.match_indices("RpcFile").any(|(at, _)| {
                let taken = line[..at].trim_end_matches("rahti::").trim_end();
                let name = taken.strip_suffix(':').map(|before| {
                    before
                        .rsplit(|letter: char| !letter.is_alphanumeric() && letter != '_')
                        .next()
                        .unwrap_or_default()
                });
                name.is_some_and(|name| {
                    !name.is_empty() && source.contains(&format!("{name}.is_empty()"))
                })
            })
        })
        .map(|(at, _)| at + 1)
        .collect()
}

/// The lines of a job store that find a held unique key by the insert that
/// fails, which ends the caller's transaction on PostgreSQL.
fn inserts_jobs_to_fail(source: &str) -> Vec<usize> {
    if !source.contains("impl JobStore for") {
        return Vec::new();
    }
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("Entity::insert(row).exec_without_returning(connection)"))
        .map(|(at, _)| at + 1)
        .collect()
}

/// The line of a native shell that binds its server without the
/// installation's paths. The shell is outside `src/`.
fn binds_without_paths(root: &Path) -> Vec<String> {
    places(root, &["native/src"], "rs", |source| {
        source
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains("EmbeddedServer::bind()"))
            .map(|(at, _)| at + 1)
            .collect()
    })
}

/// The lines that register a job handler by name, start workers without
/// installing them, or enqueue a job by a name written as a string.
fn names_a_job_by_a_string(source: &str) -> Vec<usize> {
    let mut lines: Vec<usize> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            line.contains(".try_enqueue(")
                || line.contains(".try_enqueue_unique(")
                || line.contains(".enqueue(\"")
        })
        .map(|(at, _)| at + 1)
        .collect();
    for (at, _) in source.match_indices("Jobs::new") {
        let line = &source[source[..at].rfind('\n').map_or(0, |end| end + 1)..at];
        if line.contains("//") {
            continue;
        }
        let quoted = line.matches('"').count() % 2 == 1;
        lines.extend(called_on_the_chain(
            source,
            at,
            quoted,
            &["handler(", "start()"],
        ));
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// The lines on which the builder chain written from `from` calls one of
/// `methods`. A chain ends at its `;`, where the brackets it is written in
/// close, or, for one `quoted` in a string, where that string does. What an
/// argument calls is its own, and so is a comment's text or a string's.
fn called_on_the_chain(source: &str, from: usize, quoted: bool, methods: &[&str]) -> Vec<usize> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut depth = 0usize;
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'"' if quoted => break,
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                at = source[at..].find('\n').map_or(bytes.len(), |end| at + end);
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => break,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth == 0 => break,
            b'.' if depth == 0
                && methods
                    .iter()
                    .any(|method| source[at + 1..].starts_with(method)) =>
            {
                lines.push(source[..at].matches('\n').count() + 1);
            }
            _ => {}
        }
        at += 1;
    }
    lines
}

/// The lines that write `name` as a whole type name, so that `RpcStream`
/// finds no `TypedRpcStream`.
fn names_the_type(source: &str, names: &[&str]) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            names.iter().any(|name| {
                line.match_indices(name).any(|(at, _)| {
                    !line[..at].ends_with(|letter: char| letter.is_alphanumeric() || letter == '_')
                        && !line[at + name.len()..]
                            .starts_with(|letter: char| letter.is_alphanumeric() || letter == '_')
                })
            })
        })
        .map(|(at, _)| at + 1)
        .collect()
}

/// The lines that take a socket's writer of any frame.
fn takes_an_untyped_sender(source: &str) -> Vec<usize> {
    let mut found = names_the_type(source, &["SocketSender"]);
    if source.contains("Socket") {
        found.extend(
            source
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains(".sender()"))
                .map(|(at, _)| at + 1),
        );
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// The lines that name a stream or its sender with no event type.
fn names_an_untyped_stream(source: &str) -> Vec<usize> {
    names_the_type(source, &["RpcStream", "RpcSender"])
}

/// The lines that delay client components by the attribute's old name.
fn delays_by_the_old_name(source: &str) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("data-rahti-hydrate"))
        .map(|(at, _)| at + 1)
        .collect()
}

/// Every such change, newest first.
pub(crate) const BREAKING: &[Change] = &[
    Change {
        version: "0.5.0",
        title: "A wrapper that delays its client components is `data-pp-hydrate=\"visible\"`, and `data-rahti-hydrate` does nothing",
        now: "Write `data-pp-hydrate=\"visible\"` on the wrapper.",
        document: "pulsepoint.md",
        section: "Visibility-based hydration",
        uses: Uses::Lines(delays_by_the_old_name),
    },
    Change {
        version: "0.4.0",
        title: "`cargo rahti native` refuses a `cargo-rahti-native` of another release line, and runs nothing",
        now: "Update both tools together: `cargo install cargo-rahti cargo-rahti-native`.",
        document: "native-packaging.md",
        section: "Prerequisites",
        uses: Uses::Elsewhere(
            "`cargo rahti native`, which names the version it found and the command that installs the one that fits",
        ),
    },
    Change {
        version: "0.4.0",
        title: "`status --visit <path>` fails when a named path answered with a 4xx",
        now: "Name a page the visitor may open: a real URL, and `--sign-in` with a seeded test account for a private one. Test a refusal with a router test.",
        document: "diagnostics.md",
        section: "Visiting Pages",
        uses: Uses::Elsewhere(
            "a script or an instruction that runs `cargo rahti status --visit <path>` and reads its exit code",
        ),
    },
    Change {
        version: "0.4.0",
        title: "A browser test's `errors()` and `expect_no_errors()` hold each request the server answered with 500 or more",
        now: "Fix the failure the entry names: it is the server's. A test that causes a 500 on purpose asserts that `errors()` holds that one entry.",
        document: "testing.md",
        section: "Browser Tests",
        uses: Uses::Elsewhere(
            "`cargo test`, where a browser test fails with the request, its rpc and `answered 500`",
        ),
    },
    Change {
        version: "0.4.0",
        title: "A handler reads its event as `event`, and `e`, `$event`, `target`, `currentTarget` and `el` are names nothing gives it (`RAHTI_UNKNOWN_NAME`)",
        now: "Write `event`, `event.target` or `event.currentTarget`. A function written as the handler names its own parameter, `(e) => save(e.target.value)`.",
        document: "pulsepoint.md",
        section: "Events",
        uses: Uses::Elsewhere(
            "the compiler, which names each handler of a template that holds its `<script>`: run `cargo rahti check`. One in a helper's template or in a macro of yours compiles and fails in the browser: search `src/` for `target.` and `currentTarget`",
        ),
    },
    Change {
        version: "0.4.0",
        title: "`pp.rpc` takes its options as an object, and `true` in their place is refused (`RAHTI_RPC_OPTIONS`)",
        now: "Write `{ abortPrevious: true }` as the third argument.",
        document: "rpc-and-uploads.md",
        section: "Client Options",
        uses: Uses::Elsewhere(
            "the compiler, which names each call with the object to write: run `cargo rahti check`",
        ),
    },
    Change {
        version: "0.4.0",
        title: "A job is a `#[job]` function enqueued through the functions it generates, and `Jobs::handler`, `Jobs::start`, `JobQueue::enqueue`, `try_enqueue` and `try_enqueue_unique` are removed",
        now: "Write the handler as a `#[job]` in `src/jobs.rs`, call `crate::jobs::name::enqueue(args).await`, and start the workers with `Jobs::new().install()`. An enqueue that never waits is `rahti::jobs::queue()?.submit_now(job).await`.",
        document: "background-jobs.md",
        section: "Write a Job",
        uses: Uses::Lines(names_a_job_by_a_string),
    },
    Change {
        version: "0.4.0",
        title: "A socket's detached writer is `socket.typed_sender::<T>()`, and `Socket::sender` and `SocketSender` are removed",
        now: "Write `socket.typed_sender::<T>()` and keep a `TypedSocketSender<T>`. Frames of several kinds are one enum.",
        document: "websockets.md",
        section: "The Socket",
        uses: Uses::Lines(takes_an_untyped_sender),
    },
    Change {
        version: "0.4.0",
        title: "A stream is a `TypedRpcStream<T>` whose sender takes `&value`, and `RpcStream` and `RpcSender` are removed",
        now: "Return `TypedRpcStream<T>`, build it with `TypedRpcStream::channel`, `new` or `from_iter`, and send `&value`.",
        document: "rpc-and-uploads.md",
        section: "Server Streaming",
        uses: Uses::Lines(names_an_untyped_stream),
    },
    Change {
        version: "0.4.0",
        title: "`upgrade` and `clean` take `--dry-run`, and `upgrade` takes `--force`, written in full: `-n`, `-f` and `generate help` are refused",
        now: "Write `--dry-run`, `--force` and `generate --help`.",
        document: "configuration-and-tooling.md",
        section: "Every command",
        uses: Uses::Elsewhere(
            "a script or a CI step that runs `cargo rahti upgrade -n`, `upgrade -f`, `clean -n` or `generate help`",
        ),
    },
    Change {
        version: "0.4.0",
        title: "Text in `html!` markup is one quoted string, and words written without quotes are refused (`RAHTI_UNQUOTED_TEXT`)",
        now: "Write each text as one string, `<p>\"Hello \"<b>\"world\"</b></p>`. The refusal gives the string, with a space beside a tag inside it.",
        document: "rendering-and-components.md",
        section: "Templates",
        uses: Uses::Elsewhere(
            "the compiler, which names each place with the string to write: run `cargo rahti check`",
        ),
    },
    Change {
        version: "0.4.0",
        title: "`JobQueue::submit` answers `EnqueueError::Duplicate` for a job whose unique key another job holds",
        now: "Give a `match` on `EnqueueError` an arm for `Duplicate`, and read a duplicate from it where the code read `Closed`.",
        document: "background-jobs.md",
        section: "Run a Job Later",
        uses: Uses::Lines(names_closed),
    },
    Change {
        version: "0.4.0",
        title: "A form's file input nobody chose a file in is no file",
        now: "Take an `Option<RpcFile>` where the handler tested `is_empty()`, and answer a `None` with a field error. An `RpcFile` answers 400 for it.",
        document: "rpc-and-uploads.md",
        section: "Buffered/Spilled Files: `RpcFile`",
        uses: Uses::Lines(tests_a_required_file),
    },
    Change {
        version: "0.4.0",
        title: "The arguments sent beside a file may be 1 MiB together, and more is refused with 413",
        now: "Pass data that large as a `File` or `Blob` to an `RpcFile` parameter, or raise `RAHTI_MAX_JSON` in `.env`.",
        document: "rpc-and-uploads.md",
        section: "Limits and Environment",
        uses: Uses::Elsewhere(
            "a 413 that names `RAHTI_MAX_JSON`, from an rpc that takes a file and is sent more than 1 MiB of text beside it",
        ),
    },
    Change {
        version: "0.4.0",
        title: "One upload may carry 1,000 files, and more is refused with 413",
        now: "Send them in several calls of at most 1,000 files, or raise `RAHTI_MAX_FILE_COUNT` in `.env`.",
        document: "rpc-and-uploads.md",
        section: "Limits and Environment",
        uses: Uses::Elsewhere(
            "a 413 that names `RAHTI_MAX_FILE_COUNT`, from an rpc that is sent a whole folder",
        ),
    },
    Change {
        version: "0.4.0",
        title: "A package keeps its port from launch to launch, and `EmbeddedServer::bind` takes the installation's paths",
        now: "Write `EmbeddedServer::bind(&paths)` in `native/src/lib.rs`, or run `cargo rahti native init`, which rewrites a shell nobody edited.",
        document: "native-packaging.md",
        section: "The embedded server is a boundary",
        uses: Uses::Project(binds_without_paths),
    },
    Change {
        version: "0.4.0",
        title: "A message a browser sends over a `#[socket]` may be 1 MiB, and a larger one is refused with close code 1009",
        now: "Send data that large through an rpc as an `RpcFile`, or raise `RAHTI_MAX_SOCKET` in `.env`.",
        document: "websockets.md",
        section: "The Message Limit",
        uses: Uses::Elsewhere(
            "an `onError`, or a page error where the socket has none, that names the limit, in a page that sends more than 1 MiB in one `send`",
        ),
    },
    Change {
        version: "0.4.0",
        title: "A job whose unique key is held leaves its transaction usable, which a job store written before does not do on PostgreSQL",
        now: "In its `enqueue_in`, give the insert `.on_conflict(OnConflict::column(Column::UniqueKey).do_nothing().to_owned())` unless the backend is MySQL, and answer `Ok(0)` with `Inserted::Duplicate`. Until then a held key loses every write of the transaction on PostgreSQL.",
        document: "background-jobs.md",
        section: "In the Same Transaction",
        uses: Uses::Lines(inserts_jobs_to_fail),
    },
];

/// `1.4.2` as numbers that compare the way versions do. `None` for
/// anything else.
pub(crate) fn parse(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The changes a project moving from `from` to `to` crosses: later than
/// `from`, and no later than `to`.
fn crossed<'a>(table: &'a [Change], from: &str, to: &str) -> Vec<&'a Change> {
    let (Some(from), Some(to)) = (parse(from), parse(to)) else {
        return Vec::new();
    };
    table
        .iter()
        .filter(|change| parse(change.version).is_some_and(|at| at > from && at <= to))
        .collect()
}

/// Every place under `src/` and `tests/` that uses what `change` changed, as
/// `file:line` relative to the project. `None` for a change that is not
/// found by searching source.
fn uses(root: &Path, change: &Change) -> Option<Vec<String>> {
    match change.uses {
        Uses::Lines(find) => Some(places(root, &["src", "tests"], "rs", find)),
        Uses::Project(find) => Some(find(root)),
        Uses::Elsewhere(_) => None,
    }
}

/// The lines `find` names in every file with `extension` under
/// `directories`, as `file:line` relative to the project.
fn places(
    root: &Path,
    directories: &[&str],
    extension: &str,
    find: impl Fn(&str) -> Vec<usize>,
) -> Vec<String> {
    let mut files = Vec::new();
    for directory in directories {
        source_files(&root.join(directory), extension, &mut files);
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

fn source_files(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            source_files(&path, extension, out);
        } else if path.extension().is_some_and(|found| found == extension) {
            out.push(path);
        }
    }
}

/// What `upgrade` says about the releases a project crosses: each change,
/// where the project uses it, what to write, and where that is taught. Empty
/// when the project crosses none.
pub(crate) fn report(root: &Path, from: &str, to: &str) -> String {
    report_of(BREAKING, root, from, to)
}

/// Documents only a project with the feature is given: a change one of them
/// teaches is about nothing in a project without it.
const OPTIONAL_DOCUMENTS: &[&str] = &["a2a.md", "database.md", "websockets.md"];

/// `report` over `table`.
fn report_of(table: &[Change], root: &Path, from: &str, to: &str) -> String {
    let documents = root.join("docs/conventions");
    let mut crossed = crossed(table, from, to);
    crossed.retain(|change| {
        !OPTIONAL_DOCUMENTS.contains(&change.document) || documents.join(change.document).exists()
    });
    if crossed.is_empty() {
        return String::new();
    }
    let mut out = format!("  Changes to act on since cargo-rahti {from}:\n\n");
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
        "  Each entry is a form a release replaced: write the form it names.\n  \
         What an application builds on is in docs/conventions/stability.md.\n\n",
    );
    out
}

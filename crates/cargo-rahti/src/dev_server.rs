//! `cargo rahti restart`, `dev`, `stop` and `status`.
//!
//! The apply step of working on a Rahti project. A coding agent cannot press
//! Ctrl+C and cannot see a terminal it did not open, and nothing it edits is
//! real until the running server is replaced, so this does the whole of that
//! and answers with one line it can act on.
//!
//! Order is what makes a failed edit safe: the project is built while the old
//! server still runs, so a compile error costs nothing and is reported as
//! "still running old code", and the server is down only for as long as one
//! process takes to stop and the next to boot.
//!
//! Windows refuses to overwrite a running executable, so the server never
//! runs the file cargo writes. Each start copies the built binary to
//! `.rahti/dev-server/` and runs the copy, which leaves `target/` free for
//! the next build — this command's, or a plain `cargo build` beside it. A
//! server started some other way still holds cargo's file, and for that one
//! start the library is built first and the server stopped before the
//! executable is linked.
//!
//! One build answers every question. Whether the source compiles is read from
//! the build's own diagnostics, never from a second `cargo check`: a check
//! keeps artifacts of its own, and filling them costs a full pass over every
//! dependency.
//!
//! Another program can hold a file the linker writes: an editor's language
//! server loads the compiled macro library, and Windows will not replace a
//! loaded file. Stopping the server releases nothing then, so that failure is
//! reported as what it is — the file, the process holding it, and the fix —
//! and a running server is left running.
//!
//! The new server has to outlive this command, and the shell that ran it.
//! On Windows an agent's tool runs each command inside a job object that kills
//! everything in it when the tool's process tree ends, so the server is
//! created through WMI, which puts it in no job.
//!
//! `cargo rahti dev` is the same replacement run by a person: it watches the
//! source, replaces the server on every edit, and starts each server as its
//! own child, so the server writes to that terminal and Ctrl+C there stops
//! it. Whoever builds tells the running server how the build is going, and
//! the server shows that on the pages it has open.

use rahti_build::build_output;
use rahti_build::dev_server::{self, BuildState, SERVER_LOG_PATH, ServerInfo};
use rahti_build::script_check;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::baseline;
use crate::watch::{self, Watched};

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const LAUNCH_SPEC: &str = ".rahti/dev-launch.json";
const LAUNCHED_PID: &str = ".rahti/dev-launch.pid";
/// Where the running server's own copy of the binary lives.
const STAGED_DIR: &str = ".rahti/dev-server";
/// The pid of the server started from that copy.
const STAGED_PID: &str = ".rahti/dev-server/pid";
const POLL: Duration = Duration::from_millis(100);

/// How often a restart looks at what the server itself wrote: its
/// announcement appearing when it is ready, and going when it has stopped.
/// Reading a small file costs nothing, so this is short.
const SERVER_POLL: Duration = Duration::from_millis(25);

/// How often a restart asks the operating system whether a process is still
/// there. On Windows that is a `tasklist` run of a third of a second, so it is
/// the fallback for a server that died without saying so, not the signal.
const PROCESS_POLL: Duration = Duration::from_millis(500);

/// How often `cargo rahti dev` reads the source tree for an edit.
const WATCH_POLL: Duration = Duration::from_millis(150);

/// How long the source has to stay as it is before an edit is built: an
/// editor that saves several files, or formats on save, writes in a burst.
const WATCH_SETTLE: Duration = Duration::from_millis(60);

/// The most compiler output a failed build hands to the pages that show it.
const MAX_BUILD_OUTPUT: usize = 48 * 1024;
/// Where a running `cargo rahti dev` says it is watching, with its process.
const WATCHER: &str = ".rahti/dev-watch.json";
/// How long `cargo rahti restart` gives a running `cargo rahti dev` to see
/// an edit before it reads what the server says of it.
const WATCHER_SEES: Duration = Duration::from_millis(600);
/// How long a running `cargo rahti dev` may leave an edit unapplied before
/// `cargo rahti restart` stops waiting for it.
const WATCHER_IDLE: Duration = Duration::from_secs(8);
/// The longest `cargo rahti restart` waits for a build `cargo rahti dev` runs.
const WATCHER_BUILDS: Duration = Duration::from_secs(900);

pub(crate) fn say(message: &str) {
    println!("[rahti] {message}");
}

pub(crate) fn project_root() -> Result<PathBuf, String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    if root.join("rahti.config.json").is_file() {
        return Ok(root);
    }
    Err(format!(
        "{} is not a Rahti project: rahti.config.json is missing. Run this from the \
         project root.",
        root.display()
    ))
}

fn timeout_from(args: &[&str]) -> Result<Duration, String> {
    let mut seconds = DEFAULT_TIMEOUT_SECS;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--timeout" => {
                seconds = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .ok_or("`--timeout` takes a number of seconds")?;
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    Ok(Duration::from_secs(seconds))
}

/// `cargo rahti restart`: make the running server run the source as it
/// reads now, by the cheapest means that does.
///
/// An edit inside a template is applied to the running server and then
/// compiled, which leaves that server and everything signed in to it as they
/// are. Any other edit is built while the server stays up and then replaces
/// it, and `--build` asks for that whatever was edited. When `cargo rahti
/// dev` is running it applies each edit itself, so this waits for it and
/// reports what it did.
pub fn run_restart(args: &[&str]) -> Result<(), String> {
    let always_build = args.contains(&"--build");
    let rest: Vec<&str> = args
        .iter()
        .copied()
        .filter(|arg| *arg != "--build")
        .collect();
    let timeout = timeout_from(&rest)?;
    let root = project_root()?;
    let began = Instant::now();
    let mut phases = Phases::default();
    // The build variants cargo reports using, which the sweep below keeps.
    let mut live = HashSet::new();
    let project = Project::read(&root);

    let before = running_server(&root).map(|info| info.boot);
    // The next server writes over the log this is read from.
    if before.is_none()
        && let Some(crash) = dev_server::crash(&root)
    {
        say(&format!(
            "The last server crashed: {crash}. The request that did it does so again: see \
             \"A Server That Crashed\" in docs/conventions/diagnostics.md."
        ));
    }
    let following = watcher(&root).filter(|_| !always_build);
    // A watcher checks each edit it sees; without one, this command does.
    if following.is_none() {
        let sources = baseline::capture(&root).sources;
        refuse_before_building(&root, sources.iter())?;
    }
    let applied = if always_build {
        None
    } else if let Some(pid) = following {
        Some(follow_watcher(&root, pid)?)
    } else {
        apply_without_build(&root, &project, &mut phases, &mut live).transpose()?
    };
    let info = match applied {
        Some(info) if before.as_deref() == Some(info.boot.as_str()) => {
            say(&format!(
                "{} is running the current source (pid {}, boot {}): the server was not \
                 replaced, and a page the edited files render on proves nothing until it \
                 is loaded again.",
                info.url, info.pid, info.boot
            ));
            info
        }
        Some(info) => {
            say(&format!(
                "Ready at {} (pid {}, boot {}): `cargo rahti dev` replaced the server.",
                info.url, info.pid, info.boot
            ));
            info
        }
        None => {
            let replacement = Replacement {
                root: &root,
                project: &project,
                timeout,
                launch: Launch::Detached,
                started_from: None,
            };
            let (Replaced::Started { info, .. } | Replaced::Unchanged(info)) =
                replacement.run(&mut phases, &mut live)?;
            say(&format!(
                "Ready at {} (pid {}, boot {}, output in {SERVER_LOG_PATH})",
                info.url, info.pid, info.boot
            ));
            info
        }
    };
    say(&format!("Took {}", phases.describe(began.elapsed())));
    sweep_build_output(&root, &live, true);

    // The Rust side is applied whatever this finds: a type error in a script
    // does not stop the server serving it, in `public/js` or in a template.
    // It still fails the command, because an agent reads the exit code.
    let scripts = script_check::run(&root);
    print!("{}", describe_scripts(&scripts));
    if scripts["status"] == "failed" {
        return Err(format!(
            "{} is running the current source, but its scripts have {} type error(s), \
             listed above. Fix them: one in a `.rs` file is in that template's `<script>` \
             and needs `cargo rahti restart`; one in public/js is served live, so \
             `cargo rahti status` checks again without a restart.",
            info.url, scripts["errorCount"]
        ));
    }
    say(&format!(
        "Next: load {}<route> for each affected route, exercise the change, then run \
         `cargo rahti status`.",
        info.url
    ));
    Ok(())
}

/// The process of a `cargo rahti dev` watching this project, when one is.
fn watcher(root: &Path) -> Option<u64> {
    let record: Value = serde_json::from_str(&fs::read_to_string(root.join(WATCHER)).ok()?).ok()?;
    let pid = record["pid"].as_u64()?;
    (pid != u64::from(std::process::id()) && !process_gone(pid)).then_some(pid)
}

/// Ask the `cargo rahti dev` watching this project to end, and answer its
/// process. The request is a mark on the record it keeps, which it reads on
/// every poll: an edit made after `cargo rahti stop` would otherwise be built
/// and start the server again.
fn ask_watcher_to_stop(root: &Path) -> Option<u64> {
    let path = root.join(WATCHER);
    let record: Value = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
    let pid = record["pid"].as_u64()?;
    fs::write(&path, json!({ "pid": pid, "stop": true }).to_string()).ok()?;
    Some(pid)
}

/// Whether `cargo rahti stop` asked the watch of process `pid` to end.
fn stop_asked(root: &Path, pid: u64) -> bool {
    fs::read_to_string(root.join(WATCHER))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|record| record["pid"].as_u64() == Some(pid) && record["stop"] == true)
}

/// Wait for the `cargo rahti dev` at `pid` to apply the edits it is watching
/// for, and answer the server that then runs the current source.
///
/// That command and this one would each build the same edit and replace the
/// same server. It is already doing it, so what is left for this one is to
/// say how it went: the compiler's output when the source does not compile,
/// and the server otherwise.
fn follow_watcher(root: &Path, pid: u64) -> Result<ServerInfo, String> {
    say(&format!(
        "`cargo rahti dev` (pid {pid}) is watching this project and applies each edit \
         itself: waiting for it."
    ));
    std::thread::sleep(WATCHER_SEES);
    let began = Instant::now();
    let mut busy = Instant::now();
    loop {
        let state = running_server(root)
            .and_then(|info| Some((dev_server::source_state(root, &info)?, info)));
        match state {
            // Building, checking a patched edit, or between two servers.
            None if began.elapsed() > WATCHER_BUILDS => {
                return Err(format!(
                    "`cargo rahti dev` (pid {pid}) has been building for {} minutes. Read \
                     its terminal.",
                    WATCHER_BUILDS.as_secs() / 60
                ));
            }
            None => busy = Instant::now(),
            Some((Ok(stale), info)) if stale.is_empty() => return Ok(info),
            Some((Ok(stale), info)) if busy.elapsed() > WATCHER_IDLE => {
                return Err(format!(
                    "`cargo rahti dev` (pid {pid}) has not applied the edit to {}, and {} is \
                     running older code. Run `cargo rahti restart --build`.",
                    stale.join(", "),
                    info.url
                ));
            }
            Some((Ok(_), _)) => {}
            Some((Err(output), info)) => {
                eprint!("{output}");
                return Err(format!(
                    "the source does not compile: the compiler's output is above. {} is \
                     still running, and the next save is applied to it.",
                    info.url
                ));
            }
        }
        std::thread::sleep(POLL);
    }
}

/// Apply the edits made since the running server was compiled without
/// replacing it, when every one of them is inside a template, and compile
/// them. `None` when there is nothing to apply that way: no server, no
/// record of what it was compiled from, no edit, or an edit that needs a
/// build, which is said.
fn apply_without_build(
    root: &Path,
    project: &Project,
    phases: &mut Phases,
    live: &mut HashSet<String>,
) -> Option<Result<ServerInfo, String>> {
    let info = running_server(root)?;
    let compiled = baseline::read(root).filter(|compiled| compiled.boot == info.boot)?;
    if !project.library {
        return None;
    }
    let watched = Watched::of(root, &project.packages);
    let mut edited = compiled.edited(root, &watched);
    // A file the server was patched for and that reads as compiled again
    // is not edited, and the server still renders the patch.
    let patched = dev_server::live_status(&info)?;
    for name in patched["patched"].as_object().into_iter().flatten() {
        let path = root.join(name.0);
        if !edited.contains(&path) {
            edited.push(path);
        }
    }
    if edited.is_empty() {
        return None;
    }
    say(&format!("Changed: {}", watched.listed(&edited)));
    let began = Instant::now();
    if let Err(why) = patch_templates(root, &compiled.sources, &edited) {
        say(&format!("Building: {why}."));
        return None;
    }
    say(&format!(
        "Applied to the running server without a build, in {} ms. Checking it.",
        began.elapsed().as_millis()
    ));
    // Always, also when the patch changed nothing a page renders: the edit
    // before this one may be the one that does not compile.
    Some(match build(root, project, Target::Library, phases, live) {
        Ok(Built::Failed(output)) => {
            let _ = dev_server::report_build(&info, BuildState::Failed, &output);
            Err(format!(
                "the edit does not compile: the compiler's output is above. {} shows the \
                 edit as written, and the next `cargo rahti restart` applies the fix.",
                info.url
            ))
        }
        Ok(_) => {
            let _ = dev_server::report_build(&info, BuildState::Finished, "");
            Ok(info)
        }
        Err(message) => {
            let _ = dev_server::report_build(&info, BuildState::Finished, "");
            Err(message)
        }
    })
}

/// What `html!` refuses in `sources`, found by reading them: see
/// `rahti_build::hot::refusals`. In file and line order.
pub(crate) fn refused<'a>(
    root: &Path,
    sources: impl Iterator<Item = (&'a PathBuf, &'a String)>,
) -> Vec<rahti_build::hot::Refusal> {
    let engine = rahti_build::hot::css_engine(root);
    let mut found = Vec::new();
    for (path, text) in sources {
        let name = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        found.extend(rahti_build::hot::refusals(&name, text, engine.as_deref()));
    }
    found.sort_by(|a, b| (&a.file, a.line, a.column).cmp(&(&b.file, b.line, b.column)));
    found
}

/// The refusals as the running server shows them and a terminal prints them.
fn describe_refusals(refusals: &[rahti_build::hot::Refusal]) -> String {
    refusals
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Fail before anything is built or applied when `html!` refuses a template
/// of `sources`: the build would end in the same error some seconds later,
/// and a patch would put the refused edit on the page first. The running
/// server is told, so its pages and `status` say what this command said.
fn refuse_before_building<'a>(
    root: &Path,
    sources: impl Iterator<Item = (&'a PathBuf, &'a String)>,
) -> Result<(), String> {
    let began = Instant::now();
    let refusals = refused(root, sources);
    if refusals.is_empty() {
        return Ok(());
    }
    let output = describe_refusals(&refusals);
    eprint!("{output}");
    let running = running_server(root);
    if let Some(info) = &running {
        let _ = dev_server::report_build(info, BuildState::Failed, &output);
    }
    Err(format!(
        "the source does not compile: `html!` refuses {} template(s), listed above. Found \
         by reading the source in {} ms; nothing was built or applied{}.",
        refusals.len(),
        began.elapsed().as_millis(),
        match &running {
            Some(info) => format!(", and {} still runs what it ran", info.url),
            None => String::new(),
        }
    ))
}

/// Keep the build directory from growing without bound, as part of a
/// restart. With `always_say` the line is printed whether or not anything
/// was measured this time; without it, only a sweep that ran is reported.
fn sweep_build_output(root: &Path, live: &HashSet<String>, always_say: bool) {
    // Stale means untouched for days, so measuring a build directory of many
    // gigabytes on every restart buys nothing: once an hour finds the same.
    // A lock file written since is an upgrade: the versions it replaced are
    // swept now, not an hour from now.
    let last = build_output::report(root);
    let recent = swept_recently(&last, now_ms()) && !lock_written_since(root, &last);
    if recent && !always_say {
        return;
    }
    let swept = if recent {
        print!("[rahti] {}", describe_build_output(&last));
        last
    } else {
        let swept = build_output::sweep(root, build_output::KEEP, live, true);
        say(&describe_sweep(&swept));
        swept
    };
    if let Some(note) = build_output::note(&swept, build_output::warn_bytes(root)) {
        print!("{}", describe_note(&note));
    }
}

/// Where a new server's output goes, and whose process it is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Launch {
    /// Outlives this command, with its output in the server log.
    Detached,
    /// A child of this command, writing to its terminal: Ctrl+C there
    /// reaches the server, which stops the way it does under `cargo run`.
    Attached,
}

/// How a replacement ended, when it did not fail.
enum Replaced {
    Started {
        info: ServerInfo,
        /// The server's process, when this one started it directly.
        child: Option<Child>,
        /// The executable cargo built, which the server runs a copy of.
        built: PathBuf,
    },
    /// The build wrote no new executable, so the running server is current.
    Unchanged(ServerInfo),
}

/// When a file was last written.
fn written(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// One replacement of the running server by a build of the current source.
struct Replacement<'a> {
    root: &'a Path,
    project: &'a Project,
    timeout: Duration,
    launch: Launch,
    /// When the executable the running server was started from was written.
    /// A build that leaves that file as it is replaces nothing. `None`
    /// replaces the server whatever the build did.
    started_from: Option<SystemTime>,
}

impl Replacement<'_> {
    /// Build while the old server stays up, stop it, start the new one.
    ///
    /// The running server is told how the build goes, and shows it on its
    /// open pages: that it is building, the compiler's output when the
    /// source does not compile, and nothing once the build is done.
    fn run(&self, phases: &mut Phases, live: &mut HashSet<String>) -> Result<Replaced, String> {
        let Self { root, project, .. } = *self;
        let source = baseline::capture(root);
        let running = running_server(root);
        let tell = |state: BuildState, output: &str| {
            if let Some(info) = &running {
                // A server that cannot be told still gets replaced.
                let _ = dev_server::report_build(info, state, output);
            }
        };

        let built = match &running {
            Some(info) => {
                // The server holds cargo's executable, which the linker could
                // not replace. The library is everything an edit changes, so
                // building that proves the source compiles and leaves only
                // the link.
                let target = if holds_cargo_binary(root, info.pid) && project.library {
                    Target::Library
                } else {
                    Target::Server
                };
                say("Building while the running server stays up.");
                tell(BuildState::Building, "");
                let built = build(root, project, target, phases, live);
                if built.is_err() {
                    tell(BuildState::Finished, "");
                }
                match built? {
                    Built::Executable(executable)
                        if self.started_from.is_some()
                            && written(&executable) == self.started_from =>
                    {
                        tell(BuildState::Finished, "");
                        source.record(root, &info.boot, &project.packages);
                        return Ok(Replaced::Unchanged(info.clone()));
                    }
                    Built::Executable(executable) => Some(executable),
                    Built::Library => None,
                    // Held by something other than the server: stopping the
                    // server would release nothing and leave nothing running.
                    Built::Locked(file) if !held_by(&file, info.pid) => {
                        let advice = locked_advice(&file);
                        tell(BuildState::Failed, &advice);
                        return Err(format!(
                            "{advice} {} is still running the old code.",
                            info.url
                        ));
                    }
                    // The source compiled and the link did not: the server
                    // holds a file the linker writes, which only stopping it
                    // releases.
                    Built::Locked(_) | Built::LinkFailed => None,
                    Built::Failed(output) => {
                        tell(BuildState::Failed, &output);
                        return Err(format!(
                            "the source does not compile. {} is still running the old code.",
                            info.url
                        ));
                    }
                }
            }
            None => None,
        };

        if let Some(info) = &running {
            let stop = Instant::now();
            stop_server(root, info, self.timeout)?;
            phases.stop = Some(stop.elapsed());
        }
        let built = match built {
            Some(executable) => executable,
            None => {
                say("Building.");
                match build(root, project, Target::Server, phases, live)? {
                    Built::Executable(executable) => executable,
                    Built::Locked(file) => {
                        return Err(format!(
                            "{} No server is running now.",
                            locked_advice(&file)
                        ));
                    }
                    Built::Failed(_) | Built::LinkFailed | Built::Library => {
                        return Err("the build failed, and no server is running now.".to_string());
                    }
                }
            }
        };

        let boot = Instant::now();
        let executable = stage(root, &built)?;
        let previous = dev_server::read_info(root).map(|info| info.boot);
        let (info, child) = start(
            root,
            &executable,
            previous.as_deref(),
            self.timeout,
            self.launch,
        )?;
        let _ = fs::write(root.join(STAGED_PID), info.pid.to_string());
        source.record(root, &info.boot, &project.packages);
        phases.boot = Some(boot.elapsed());
        Ok(Replaced::Started { info, child, built })
    }
}

/// `cargo rahti dev`: run the server, and replace it on every edit.
///
/// Each replacement is a restart: the build runs while the old server stays
/// up, so the page keeps working through it and through a compile error,
/// which the page shows. The server is a child of this command and writes
/// to its terminal, and Ctrl+C reaches both.
pub fn run_dev(args: &[&str]) -> Result<(), String> {
    let timeout = timeout_from(args)?;
    let root = project_root()?;
    let project = Project::read(&root);
    let watched = Watched::of(&root, &project.packages);
    let mut seen = watched.snapshot();
    // The source the running server was compiled from, which an edit to a
    // template is compared with, and which server that is.
    let mut compiled = baseline::capture(&root).sources;
    let mut compiled_boot = String::new();
    let _ = fs::write(
        root.join(WATCHER),
        json!({ "pid": std::process::id() }).to_string(),
    );
    let checker = Checker::start(&root, &project);
    // The servers this command started, kept until each has exited.
    let mut servers: Vec<Child> = Vec::new();
    let mut started_from = None;

    let mut replace = |forced: bool, started_from: &mut Option<SystemTime>| {
        let began = Instant::now();
        let mut phases = Phases::default();
        let mut live = HashSet::new();
        let mut current = false;
        let replacement = Replacement {
            root: &root,
            project: &project,
            timeout,
            launch: Launch::Attached,
            started_from: if forced { None } else { *started_from },
        };
        match replacement.run(&mut phases, &mut live) {
            Ok(Replaced::Started { info, child, built }) => {
                current = true;
                *started_from = written(&built);
                servers.extend(child);
                say(&format!(
                    "Ready at {} in {}",
                    info.url,
                    phases.describe(began.elapsed())
                ));
                sweep_build_output(&root, &live, false);
                // The page is already reloading: a type error in a script is
                // said here and stops nothing.
                let scripts = script_check::run(&root);
                if scripts["status"] == "failed" {
                    print!("{}", describe_scripts(&scripts));
                }
            }
            Ok(Replaced::Unchanged(info)) => {
                current = true;
                say(&format!(
                    "Nothing the server runs changed. {} is current.",
                    info.url
                ));
            }
            Err(message) => eprintln!("[rahti] error: {message}"),
        }
        servers.retain_mut(|server| !matches!(server.try_wait(), Ok(Some(_))));
        current
    };

    let read = baseline::capture(&root).sources;
    if replace(true, &mut started_from) {
        compiled = read;
        compiled_boot = running_boot(&root);
    }
    watched.absorb_generated(&mut seen);
    say(
        "Watching the source. An edit to a template's markup is applied at once; any other \
         edit is built and replaces the server. Ctrl+C or `cargo rahti stop` stops it.",
    );
    let own = u64::from(std::process::id());
    loop {
        std::thread::sleep(WATCH_POLL);
        if stop_asked(&root, own) {
            // `cargo rahti stop` stopped the server it found. One this command
            // started since, from a build that was running then, is stopped
            // here, so nothing is left serving the project.
            if let Some(info) = running_server(&root) {
                stop_server(&root, &info, timeout)?;
            }
            let _ = fs::remove_file(root.join(WATCHER));
            say("`cargo rahti stop` asked this watch to end. Stopped watching.");
            return Ok(());
        }
        let mut now = watched.snapshot();
        if now == seen {
            continue;
        }

        loop {
            std::thread::sleep(WATCH_SETTLE);
            let settled = watched.snapshot();
            if settled == now {
                break;
            }
            now = settled;
        }
        let mut edited = watch::changed(&seen, &now);
        seen = now;
        // The check of a patched edit builds, and a build writes the router
        // and the module lists: that is not an edit.
        edited.retain(|path| !watched.is_generated(path));
        if edited.is_empty() {
            continue;
        }
        say(&format!("Changed: {}", watched.listed(&edited)));
        let began = Instant::now();
        // What `html!` refuses is known before a build, and is not applied.
        // The library is still built, for the compiler's whole account.
        let texts = baseline::capture(&root).sources;
        let refusals = refused(
            &root,
            texts.iter().filter(|(path, _)| edited.contains(path)),
        );
        if !refusals.is_empty() && project.library {
            let output = describe_refusals(&refusals);
            eprint!("{output}");
            eprintln!(
                "[rahti] error: the edit does not compile, found in {} ms. It was not applied.",
                began.elapsed().as_millis()
            );
            if let Some(info) = running_server(&root) {
                let _ = dev_server::report_build(&info, BuildState::Failed, &output);
            }
            checker.check();
            continue;
        }
        let patched = if !project.library {
            Err("the project has no library to check an edit with".to_string())
        } else if running_boot(&root) != compiled_boot {
            Err("another command replaced the server".to_string())
        } else {
            patch_templates(&root, &compiled, &edited)
        };
        match patched {
            Ok(true) => {
                say(&format!(
                    "Applied to the running server without a build, in {} ms. Checking it.",
                    began.elapsed().as_millis()
                ));
                checker.check();
                continue;
            }
            Ok(false) => {
                say("Nothing a page renders changed.");
                // The edit before this one may be what did not compile.
                checker.check();
                continue;
            }
            Err(why) => say(&format!("Building: {why}.")),
        }
        checker.set_aside();
        let environment = edited.iter().any(|path| watched.is_environment(path));
        let read = baseline::capture(&root).sources;
        if replace(environment, &mut started_from) {
            compiled = read;
            compiled_boot = running_boot(&root);
        }
        watched.absorb_generated(&mut seen);
    }
}

/// The boot of the server running now, or nothing when none is.
fn running_boot(root: &Path) -> String {
    running_server(root)
        .map(|info| info.boot)
        .unwrap_or_default()
}

/// How long the check of a patched edit waits for another edit before it
/// builds.
const CHECK_SETTLE: Duration = Duration::from_millis(150);

#[derive(Default)]
struct Checking {
    /// An edit was patched in and nothing has compiled it yet.
    wanted: bool,
    /// A build is running.
    building: bool,
    /// The command is building the same source itself and reports that
    /// build: a check that ends now says nothing.
    aside: bool,
}

/// The compile of edits that reached the server as template patches.
///
/// A patch puts an edit on the page before anything has compiled it, so what
/// `html!` refuses, the stylesheet a new class needs and a script's types are
/// all still owed. This builds the project's library on a thread of its own
/// once the edits pause, and tells the server how it went: the pages show the
/// compiler's output when the edit does not compile, and nothing when it
/// does. The build script runs first, which is what regenerates the
/// stylesheet.
struct Checker {
    state: Arc<(Mutex<Checking>, Condvar)>,
}

impl Checker {
    fn start(root: &Path, project: &Project) -> Self {
        let state = Arc::new((Mutex::new(Checking::default()), Condvar::new()));
        let (root, project, shared) = (root.to_path_buf(), project.clone(), Arc::clone(&state));
        std::thread::spawn(move || {
            let (lock, changed) = &*shared;
            loop {
                let mut checking = lock.lock().unwrap_or_else(PoisonError::into_inner);
                while !checking.wanted {
                    checking = changed
                        .wait(checking)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                drop(checking);
                std::thread::sleep(CHECK_SETTLE);
                let mut checking = lock.lock().unwrap_or_else(PoisonError::into_inner);
                if !checking.wanted {
                    continue;
                }
                checking.wanted = false;
                checking.building = true;
                drop(checking);

                let began = Instant::now();
                let built = build(
                    &root,
                    &project,
                    Target::Library,
                    &mut Phases::default(),
                    &mut HashSet::new(),
                );

                let mut checking = lock.lock().unwrap_or_else(PoisonError::into_inner);
                checking.building = false;
                // An edit patched in while this ran is checked by the next
                // build, and a rebuild that set this aside reports itself.
                let superseded = checking.wanted || checking.aside;
                changed.notify_all();
                drop(checking);
                if superseded {
                    continue;
                }
                let Some(info) = running_server(&root) else {
                    continue;
                };
                match built {
                    Ok(Built::Failed(output)) => {
                        let _ = dev_server::report_build(&info, BuildState::Failed, &output);
                        eprintln!(
                            "[rahti] error: the edit does not compile: the compiler's output is above."
                        );
                    }
                    Ok(_) => {
                        let _ = dev_server::report_build(&info, BuildState::Finished, "");
                        say(&format!(
                            "Checked in {:.1}s: the edit compiles.",
                            began.elapsed().as_secs_f64()
                        ));
                        let scripts = script_check::run(&root);
                        if scripts["status"] == "failed" {
                            print!("{}", describe_scripts(&scripts));
                        }
                    }
                    Err(message) => {
                        let _ = dev_server::report_build(&info, BuildState::Finished, "");
                        eprintln!("[rahti] error: {message}");
                    }
                }
            }
        });
        Self { state }
    }

    /// Compile what was just patched in, once the edits pause.
    fn check(&self) {
        let (lock, changed) = &*self.state;
        let mut checking = lock.lock().unwrap_or_else(PoisonError::into_inner);
        checking.wanted = true;
        checking.aside = false;
        changed.notify_all();
    }

    /// Drop a check that has not started and wait for one that has: the
    /// caller is about to build the same source itself.
    fn set_aside(&self) {
        let (lock, changed) = &*self.state;
        let mut checking = lock.lock().unwrap_or_else(PoisonError::into_inner);
        checking.wanted = false;
        checking.aside = true;
        while checking.building {
            checking = changed
                .wait(checking)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Apply an edit to the running server without building, when every edited
/// file changed only in the markup and client code of its templates: see
/// `rahti_build::hot`. Answers whether a page can render differently for it,
/// which an edit to a comment does not do. The error is why the edit needs a
/// build.
fn patch_templates(
    root: &Path,
    compiled: &HashMap<PathBuf, String>,
    edited: &[PathBuf],
) -> Result<bool, String> {
    let info = running_server(root).ok_or("no server is running")?;
    let mut patches = Vec::new();
    for path in edited {
        let name = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let was = compiled
            .get(path)
            .ok_or_else(|| format!("{name} is not a page or component of this project"))?;
        let now = fs::read_to_string(path).map_err(|_| format!("{name} was removed"))?;
        patches.push(
            rahti_build::hot::plan(&name, was, &now).map_err(|why| format!("{name}: {why}"))?,
        );
    }
    let mut changed = false;
    for patch in patches {
        match dev_server::send_patch(&info, &patch)? {
            (204, _) => {}
            (205, _) => changed = true,
            (_, why) => return Err(why),
        }
    }
    Ok(changed)
}

pub fn run_stop(args: &[&str]) -> Result<(), String> {
    let timeout = timeout_from(args)?;
    let root = project_root()?;
    // A `cargo rahti dev` left watching would build the next edit and start
    // the server again, so it is asked to end before the server is stopped.
    let watching = watcher(&root).and_then(|_| ask_watcher_to_stop(&root));
    match running_server(&root) {
        Some(info) => stop_server(&root, &info, timeout)?,
        None if watching.is_none() => say("No development server is running."),
        None => {}
    }
    let Some(pid) = watching else {
        return Ok(());
    };
    let deadline = Instant::now() + timeout;
    while !process_gone(pid) {
        if Instant::now() >= deadline {
            return Err(format!(
                "`cargo rahti dev` (pid {pid}) was asked to stop and is still running after \
                 {}s: it ends once the build it is running finishes. Read its terminal.",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(PROCESS_POLL);
    }
    say(&format!(
        "Stopped `cargo rahti dev` (pid {pid}), which was watching this project."
    ));
    Ok(())
}

/// Exits `0` exactly when nothing failed, so a script can branch on it
/// without reading the words: the report's `ok`, which
/// `rahti_build::dev_server::judge` decides. A failure is no server, a server
/// running older source, a script type error, an error a loaded page
/// reported, a route that reported one before the last restart and has not
/// been loaded since, or a failed job store, and exits `1`. A note — a large
/// build output, a page that was not painted, the pages nothing loaded —
/// never changes the code.
pub fn run_status(args: &[&str]) -> Result<(), String> {
    let root = project_root()?;
    let options = status_options(args)?;

    if options.revoke_session {
        let Some(info) = running_server(&root) else {
            return Err("no development server is running".into());
        };
        let status = dev_server::revoke_session(&info)?;
        if status != 204 {
            return Err(format!(
                "dev server answered HTTP {status} when revoking session"
            ));
        }
        if options.json {
            println!("{}", json!({ "revoked": true }));
        } else {
            say("Revoked dev browser session.");
        }
        return Ok(());
    }

    let mut report = status_report(&root);
    let mut visited = None;
    if options.visit {
        if report["running"] != true {
            return Err(
                "no development server is running to visit: start it with `cargo rahti restart`"
                    .into(),
            );
        }
        let manifest = std::fs::read(root.join(".rahti/manifest.json"))
            .ok()
            .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
            .unwrap_or_default();
        let (open, needs_url) = if options.paths.is_empty() {
            crate::visit::targets(&report, manifest["i18n"]["default"].as_str())
        } else {
            (options.paths.clone(), Vec::new())
        };
        let url = report["url"].as_str().unwrap_or_default().to_string();
        let redeem_path = if options.browser_session && !open.is_empty() {
            if !crate::visit::is_local(&url) {
                return Err(format!(
                    "`--browser-session` is only allowed for a server on this machine, and {url} \
                     is not one"
                ));
            }
            let Some(info) = running_server(&root) else {
                return Err("no development server is running to request a session from".into());
            };
            Some(obtain_browser_session(
                &info,
                &open,
                options.wait_secs,
                options.json,
            )?)
        } else {
            None
        };
        let screenshot_dir = options
            .screenshot
            .then(|| root.join(".rahti").join("screenshots"));
        let config = crate::visit::VisitConfig {
            sign_in: &options.sign_in,
            redeem_path: redeem_path.as_deref(),
            screenshot_dir: screenshot_dir.as_deref(),
            full_page: options.full_page,
            viewport: options.viewport,
        };
        let page_visits = if open.is_empty() {
            Vec::new()
        } else {
            crate::visit::visit_with(&url, &open, &config)?
        };
        let pages: Vec<(String, crate::visit::Outcome)> = page_visits
            .iter()
            .map(|entry| (entry.path.clone(), entry.outcome.clone()))
            .collect();
        let visit_boot = report["boot"].clone();
        // What the pages reported is read back as any load's is.
        report = status_report(&root);
        let mut visit = visit_report(&pages, &needs_url);
        if options.screenshot {
            visit["screenshotsRequested"] = json!(true);
            if let Some(items) = visit["pages"].as_array_mut() {
                for (item, recorded) in items.iter_mut().zip(&page_visits) {
                    if let Some(path) = &recorded.screenshot {
                        item["screenshot"] = json!(path);
                    }
                }
            }
        }
        if options.browser_session && !open.is_empty() {
            visit["browserSession"] = json!(true);
        }
        // What signed in, never with what.
        visit["signedIn"] = json!(
            options
                .sign_in
                .iter()
                .filter(|_| !open.is_empty())
                .map(|step| json!({ "path": step.path, "rpc": step.rpc }))
                .collect::<Vec<_>>()
        );
        if visit_boot.is_string()
            && report["boot"] == visit_boot
            && page_visits.iter().any(|p| p.direct_success)
        {
            for (item, page) in visit["pages"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&page_visits)
            {
                if page.direct_success
                    && rahti_build::context::private_page(&manifest, &report, &page.path)
                {
                    item["authenticatedPaint"] = json!(true);
                }
            }
        }
        mark_landings(&mut visit, &report, &manifest);
        mark_answered(&mut visit, &report);
        count_errors(&mut visit, &report);
        judge_visit(&mut report, &visit, !options.paths.is_empty());
        report["visit"] = visit.clone();
        visited = Some(visit);
    }
    if options.json {
        println!("{report}");
    } else {
        if let Some(visit) = &visited {
            print!("{}", describe_visit(visit));
        }
        print!("{}", describe(&report));
    }
    match exit_code(&report) {
        0 => Ok(()),
        code => {
            // The report is the message; `finish` would add an `error:` line.
            use std::io::Write;
            let _ = std::io::stdout().flush();
            std::process::exit(code)
        }
    }
}

/// Reuse an active dev browser-session grant, or prompt the user's open browser
/// tab and wait up to `wait_secs` for approval, then mint a single-use redeem
/// path for the local headless browser. Never prints or returns any cookie.
pub(crate) fn obtain_browser_session(
    info: &ServerInfo,
    paths: &[String],
    wait_secs: u64,
    json_mode: bool,
) -> Result<String, String> {
    use std::io::Write;

    let current = dev_server::session_status(info)?;
    if current["active"] == true {
        let minted = dev_server::mint_session(info)?;
        return minted["redeemPath"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "dev server returned no redeemPath".into());
    }

    let req = dev_server::request_session(info, paths)?;
    let id = req["id"].as_str().unwrap_or_default().to_string();
    let code = req["code"].as_str().unwrap_or_default().to_string();
    let approve_path = req["approvePath"].as_str().unwrap_or_default();
    let approve_url = format!("{}{approve_path}", info.url.trim_end_matches('/'));
    let notice = format!(
        "[rahti] Waiting for browser session approval (code {code})...\n\
         [rahti] Click \"Share session\" in any open dev tab, or open:\n\
         [rahti]   {approve_url}\n"
    );
    if json_mode {
        eprint!("{notice}");
        let _ = std::io::stderr().flush();
    } else {
        print!("{notice}");
        let _ = std::io::stdout().flush();
    }

    if wait_secs == 0 {
        return Err(format!(
            "browser session approval requested (code {code}). Ask the user to click \
             \"Share session\" in their open dev tab or open {approve_url}, then run this \
             command again."
        ));
    }

    let deadline = Instant::now() + Duration::from_secs(wait_secs);
    loop {
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out after {wait_secs}s waiting for browser session approval (code {code}). \
                 Ask the user to approve in their browser or open {approve_url}, then re-run."
            ));
        }
        std::thread::sleep(Duration::from_millis(400));
        let state = dev_server::session_status(info)?;
        if state["active"] == true {
            let minted = dev_server::mint_session(info)?;
            return minted["redeemPath"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "dev server returned no redeemPath".into());
        }
        if state["lastDecision"]["id"].as_str() == Some(id.as_str())
            && state["lastDecision"]["decision"].as_str() == Some("denied")
        {
            return Err(
                "browser session request was denied in the browser; no page was visited.".into(),
            );
        }
    }
}

/// Default seconds `--browser-session` waits for the user to approve in their
/// browser.
const DEFAULT_SESSION_WAIT_SECS: u64 = 60;

/// Parse `<width>x<height>` for `--viewport`.
fn parse_viewport(raw: &str) -> Result<(u32, u32), String> {
    let usage = "`--viewport` takes `<width>x<height>`, e.g. `--viewport 1280x800` \
                 (width 320..=3840, height 320..=2160)";
    let (w, h) = raw
        .split_once('x')
        .or_else(|| raw.split_once('X'))
        .ok_or(usage)?;
    let width: u32 = w.parse().map_err(|_| usage)?;
    let height: u32 = h.parse().map_err(|_| usage)?;
    if !(320..=3840).contains(&width) || !(320..=2160).contains(&height) {
        return Err(usage.into());
    }
    Ok((width, height))
}

/// What `status` was asked for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StatusOptions {
    pub json: bool,
    /// Load pages in a headless browser before the report is read.
    pub visit: bool,
    /// The paths `--visit` named; none means the pages the report says were
    /// not loaded or not painted.
    pub paths: Vec<String>,
    /// `--sign-in <path> <rpc> <json>`, in the order written: run before
    /// any page is opened.
    pub sign_in: Vec<crate::visit::SignIn>,
    /// Reuse or request the user's current local browser session via in-browser
    /// approval before visiting pages.
    pub browser_session: bool,
    /// Seconds to wait for browser session approval (`0` returns immediately).
    pub wait_secs: u64,
    /// Revoke any active dev browser-session grant on the running server.
    pub revoke_session: bool,
    /// Capture PNG screenshots of painted pages under `.rahti/screenshots/`.
    pub screenshot: bool,
    /// Capture the full scrollable page height (requires `--screenshot`).
    pub full_page: bool,
    /// Optional headless browser viewport `(width, height)`.
    pub viewport: Option<(u32, u32)>,
}

impl Default for StatusOptions {
    fn default() -> Self {
        Self {
            json: false,
            visit: false,
            paths: Vec::new(),
            sign_in: Vec::new(),
            browser_session: false,
            wait_secs: DEFAULT_SESSION_WAIT_SECS,
            revoke_session: false,
            screenshot: false,
            full_page: false,
            viewport: None,
        }
    }
}

pub(crate) fn status_options(args: &[&str]) -> Result<StatusOptions, String> {
    let mut options = StatusOptions::default();
    let mut wait_set = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--json" => options.json = true,
            "--visit" => options.visit = true,
            "--browser-session" => options.browser_session = true,
            "--revoke-session" => options.revoke_session = true,
            "--screenshot" => options.screenshot = true,
            "--full-page" => options.full_page = true,
            "--wait" => {
                let raw = args
                    .next()
                    .ok_or("`--wait` takes a number of seconds (0..=300)")?;
                let secs: u64 = raw
                    .parse()
                    .ok()
                    .filter(|v| *v <= 300)
                    .ok_or("`--wait` takes a whole number of seconds from 0 to 300")?;
                options.wait_secs = secs;
                wait_set = true;
            }
            "--viewport" => {
                let raw = args
                    .next()
                    .ok_or("`--viewport` takes `<width>x<height>`, e.g. `1280x800`")?;
                options.viewport = Some(parse_viewport(raw)?);
            }
            "--sign-in" => {
                let usage = "`--sign-in` takes three values: the sign-in page's path, its \
                             rpc, and a JSON object of a test account's arguments, as \
                             `--sign-in /signin sign_in '{\"login\":\"ada\"}'`";
                let (Some(path), Some(rpc), Some(json)) = (args.next(), args.next(), args.next())
                else {
                    return Err(usage.into());
                };
                // The values are never echoed, not even when they do not parse.
                let parsed: Option<Value> = serde_json::from_str(json).ok();
                if !path.starts_with('/') || !parsed.is_some_and(|value| value.is_object()) {
                    return Err(usage.into());
                }
                options.sign_in.push(crate::visit::SignIn {
                    path: path.to_string(),
                    rpc: rpc.to_string(),
                    args: json.to_string(),
                });
            }
            path if options.visit && path.starts_with('/') => options.paths.push(path.to_string()),
            path if path.starts_with('/') => {
                return Err(format!(
                    "`{path}` is a path to visit: write it after `--visit`"
                ));
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    if options.revoke_session
        && (options.visit
            || options.browser_session
            || !options.sign_in.is_empty()
            || options.screenshot
            || options.full_page
            || options.viewport.is_some()
            || wait_set)
    {
        return Err("`--revoke-session` runs on its own (with optional `--json`)".into());
    }
    if !options.sign_in.is_empty() && !options.visit {
        return Err("`--sign-in` signs the visit in: write it with `--visit`".into());
    }
    if options.browser_session && !options.visit {
        return Err(
            "`--browser-session` shares a session with the visit: write it with `--visit`".into(),
        );
    }
    if options.browser_session && !options.sign_in.is_empty() {
        return Err("use either `--browser-session` or `--sign-in`, not both".into());
    }
    if wait_set && !options.browser_session {
        return Err("`--wait` applies to `--browser-session`".into());
    }
    if options.screenshot && !options.visit {
        return Err("`--screenshot` captures visited pages: write it with `--visit`".into());
    }
    if options.full_page && !options.screenshot {
        return Err("`--full-page` requires `--screenshot`".into());
    }
    if options.viewport.is_some() && !options.visit {
        return Err("`--viewport` sizes the visit browser: write it with `--visit`".into());
    }
    Ok(options)
}

/// The `visit` section of a status report: what each page did when the
/// headless browser opened it, and the untested routes it could not open
/// because their URL has a parameter.
pub(crate) fn visit_report(
    pages: &[(String, crate::visit::Outcome)],
    needs_url: &[String],
) -> Value {
    use crate::visit::Outcome;
    let pages: Vec<Value> = pages
        .iter()
        .map(|(path, outcome)| match outcome {
            Outcome::Painted => json!({ "path": path, "outcome": "painted" }),
            Outcome::Redirected(to) => json!({ "path": path, "outcome": "redirected", "to": to }),
            Outcome::Status(code) => json!({ "path": path, "outcome": "status", "status": code }),
            Outcome::NoFrame => json!({ "path": path, "outcome": "no-frame" }),
            Outcome::Failed(why) => json!({ "path": path, "outcome": "failed", "reason": why }),
        })
        .collect();
    json!({ "pages": pages, "needsUrl": needs_url })
}

/// Mark each redirected page whose redirect ended on another page of the
/// application that painted, as an entry page that sends a visitor to their
/// language does. The sign-in page is not one, by the auth policy or by the
/// query a guard puts on it to bring the visitor back.
pub(crate) fn mark_landings(visit: &mut Value, report: &Value, manifest: &Value) {
    let painted = |path: &str| {
        report["browser"]["routes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|route| route["route"] == path && route["animationFrame"] == true)
    };
    for page in visit["pages"].as_array_mut().into_iter().flatten() {
        let Some(to) = page["to"].as_str().filter(|to| !to.contains('?')) else {
            continue;
        };
        let policy = rahti_build::context::page_policy(manifest, report, to);
        if matches!(policy, Some("public" | "private")) && painted(to) {
            page["landed"] = json!(true);
        }
    }
}

/// Say of a visited page that painted that application middleware wrote what
/// was painted, where the server recorded so: the browser cannot tell a page
/// from another answer.
pub(crate) fn mark_answered(visit: &mut Value, report: &Value) {
    let early = &report["browser"]["coverage"]["answeredEarly"];
    for page in visit["pages"].as_array_mut().into_iter().flatten() {
        let asked = page["path"]
            .as_str()
            .and_then(|path| path.split(['?', '#']).next());
        let status = early
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["path"].as_str() == asked)
            .map(|entry| entry["status"].clone());
        if let Some(status) = status
            && matches!(page["outcome"].as_str(), Some("painted" | "no-frame"))
        {
            page["outcome"] = json!("answered-early");
            page["status"] = status;
            if let Some(page) = page.as_object_mut() {
                page.remove("authenticatedPaint");
            }
        }
    }
}

/// Fail the report when the visit loaded nothing it was sent to: a path
/// named on the command line that was redirected or failed to load, or, for
/// the pages the report chose, every one of them. A page never loaded
/// verifies nothing, so a visit that reached none says so in the verdict.
/// Nor does an error page: a named path that answered with a 4xx fails, and
/// so does any page that answered with a 5xx. An entry page that redirects to a page that painted is
/// working as written, unless it was the page named.
pub(crate) fn judge_visit(report: &mut Value, visit: &Value, named: bool) {
    let pages = visit["pages"].as_array().cloned().unwrap_or_default();
    let server_5xx: Vec<&str> = pages
        .iter()
        .filter(|page| {
            page["outcome"].as_str() == Some("status")
                && page["status"].as_u64().is_some_and(|code| code >= 500)
        })
        .filter_map(|page| page["path"].as_str())
        .collect();
    if !server_5xx.is_empty() {
        report["ok"] = json!(false);
        let failure = json!({
            "code": "visit",
            "message": format!(
                "{} visited path(s) returned a 5xx server error: {}",
                server_5xx.len(),
                server_5xx.join(", ")
            )
        });
        match report["failures"].as_array_mut() {
            Some(failures) => failures.push(failure),
            None => report["failures"] = json!([failure]),
        }
    }
    let refused: Vec<(&str, u64)> = pages
        .iter()
        .filter(|page| named && page["outcome"].as_str() == Some("status"))
        .filter_map(|page| Some((page["path"].as_str()?, page["status"].as_u64()?)))
        .filter(|(_, status)| (400..500).contains(status))
        .collect();
    if !refused.is_empty() {
        let mut message = format!(
            "{} path(s) named to visit answered with an error status, so none of them was \
             rendered: {}",
            refused.len(),
            refused
                .iter()
                .map(|(path, status)| format!("{path} ({status})"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if refused
            .iter()
            .any(|(_, status)| matches!(status, 401 | 403))
        {
            message.push_str(
                ". A page that refuses the visitor is reached with `--sign-in <path> <rpc> \
                 '<json>'` and a seeded test account that may open it",
            );
        }
        report["ok"] = json!(false);
        let failure = json!({ "code": "visit", "message": message });
        match report["failures"].as_array_mut() {
            Some(failures) => failures.push(failure),
            None => report["failures"] = json!([failure]),
        }
    }
    let unreached: Vec<&Value> = pages
        .iter()
        .filter(|page| matches!(page["outcome"].as_str(), Some("redirected" | "failed")))
        .filter(|page| named || page["landed"] != true)
        .collect();
    if unreached.is_empty() {
        return;
    }
    let paths: Vec<&str> = unreached
        .iter()
        .filter_map(|page| page["path"].as_str())
        .collect();
    let mut message = if named {
        format!(
            "{} path(s) named to visit were not loaded: {}",
            paths.len(),
            paths.join(", ")
        )
    } else if unreached.len() == pages.len() {
        format!(
            "the visit reached none of the {} page(s) it opened: {}",
            pages.len(),
            paths.join(", ")
        )
    } else {
        return;
    };
    let signed_in = visit["signedIn"]
        .as_array()
        .is_some_and(|steps| !steps.is_empty())
        || visit["browserSession"] == true;
    if !signed_in
        && unreached
            .iter()
            .any(|page| page["outcome"] == "redirected" && page["landed"] != true)
    {
        message.push_str(
            ". A page that sends a visitor to sign in is reached with `--browser-session` \
             (asks the user to approve sharing their current browser session) or \
             `--sign-in <path> <rpc> '<json>'` with a seeded test account",
        );
    }
    report["ok"] = json!(false);
    let failure = json!({ "code": "visit", "message": message });
    match report["failures"].as_array_mut() {
        Some(failures) => failures.push(failure),
        None => report["failures"] = json!([failure]),
    }
}

/// Give each visited page the errors and warnings the report now holds for
/// its route, so a page that painted and threw is not read as working.
pub(crate) fn count_errors(visit: &mut Value, report: &Value) {
    let routes = report["browser"]["routes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for page in visit["pages"].as_array_mut().into_iter().flatten() {
        let normalized = page["path"]
            .as_str()
            .map(|p| p.split(['?', '#']).next().unwrap_or(p));
        let Some(seen) = routes
            .iter()
            .find(|route| route["route"].as_str() == normalized)
        else {
            continue;
        };
        page["errors"] = seen["errors"].clone();
        page["warnings"] = seen["warnings"].clone();
    }
}

/// The lines `status --visit` prints above the report.
pub(crate) fn describe_visit(visit: &Value) -> String {
    let mut out = String::new();
    let pages = visit["pages"].as_array().cloned().unwrap_or_default();
    let screenshots_requested = visit["screenshotsRequested"] == true;
    if visit["browserSession"] == true {
        out.push_str("Visit: using approved browser session\n");
    }
    for step in visit["signedIn"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "Visit: signed in through `{}` on {}\n",
            step["rpc"].as_str().unwrap_or_default(),
            step["path"].as_str().unwrap_or_default()
        ));
    }
    if pages.is_empty() {
        let needs_url = visit["needsUrl"].as_array().map_or(0, Vec::len);
        if needs_url > 0 {
            out.push_str(&format!(
                "Visit: no static untested routes to open ({needs_url} dynamic route(s) still need concrete URLs)\n"
            ));
        } else {
            out.push_str("Visit: every page route was loaded and painted; nothing to open\n");
        }
    } else {
        out.push_str(&format!(
            "Visit: opened {} page(s) in a headless browser\n",
            pages.len()
        ));
        for page in &pages {
            let path = page["path"].as_str().unwrap_or_default();
            let reported = match (page["errors"].as_u64(), page["warnings"].as_u64()) {
                (Some(errors), _) if errors > 0 => {
                    format!(", and reported {errors} error(s), listed below")
                }
                (_, Some(warnings)) if warnings > 0 => {
                    format!(", and reported {warnings} warning(s), listed below")
                }
                _ => String::new(),
            };
            let shot = page["screenshot"]
                .as_str()
                .map(|file| format!(", screenshot {file}"))
                .unwrap_or_default();
            let no_shot = if screenshots_requested {
                " (no screenshot captured)"
            } else {
                ""
            };
            let said = match page["outcome"].as_str() {
                Some("painted") if page["authenticatedPaint"] == true => {
                    format!("painted with an authenticated session{shot}{reported}")
                }
                Some("painted") => format!("painted{shot}{reported}"),
                Some("status") => format!(
                    "answered HTTP {}, so the page asked for was not rendered{no_shot}{reported}",
                    page["status"]
                ),
                Some("answered-early") => format!(
                    "answered HTTP {} by application middleware, so this page was not \
                     loaded{shot}",
                    page["status"]
                ),
                Some("redirected") => format!(
                    "redirected to {}, so this page was not loaded{no_shot}",
                    page["to"].as_str().unwrap_or("another page")
                ),
                Some("no-frame") => {
                    format!("loaded, but no animation frame ran{no_shot}{reported}")
                }
                _ => format!(
                    "failed: {}{no_shot}",
                    page["reason"].as_str().unwrap_or("unknown")
                ),
            };
            out.push_str(&format!("  {path}: {said}\n"));
        }
    }
    let needs_url: Vec<&str> = visit["needsUrl"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !needs_url.is_empty() {
        out.push_str(&format!(
            "  not opened, a URL is needed: {}; name a real one, as `cargo rahti status --visit {}`\n",
            needs_url.join(", "),
            example_url(needs_url[0]),
        ));
    }
    out
}

/// `pattern` with each parameter written as a placeholder to fill in:
/// `/products/{slug}` is `/products/<slug>`. No value is made up: only the
/// application knows which exist.
fn example_url(pattern: &str) -> String {
    pattern
        .split('/')
        .map(|segment| match segment.strip_prefix('{') {
            Some(name) => format!("<{}>", name.trim_start_matches('*').trim_end_matches('}')),
            None => segment.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Everything `status` prints, as the one report its text, its JSON and its
/// exit code are all read from.
pub(crate) fn status_report(root: &Path) -> Value {
    // Always checked, never read back from the last record: what the check
    // writes for a template depends on this tool as well as on the source,
    // so a record no file is newer than can still be wrong. A check whose
    // inputs match the last pass does not run the compiler again.
    script_check::run(root);
    let mut report = dev_server::status(root);
    report["mcpMissing"] = json!(missing_mcp_commands(root));
    report
}

/// What `status` exits with: `0` when the report is `ok`, `1` otherwise, and
/// nothing else.
pub(crate) fn exit_code(report: &Value) -> i32 {
    if report["ok"] == true { 0 } else { 1 }
}

/// Whether `Cargo.lock` was written after `report`, the last recorded sweep,
/// was measured.
pub(crate) fn lock_written_since(root: &Path, report: &Value) -> bool {
    let measured = report["measuredAtMs"].as_u64().unwrap_or(0);
    fs::metadata(root.join("Cargo.lock"))
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .is_some_and(|modified| modified.as_millis() as u64 > measured)
}

/// How long a sweep's measurement stands before a restart takes another.
const SWEEP_EVERY_MS: u64 = 60 * 60 * 1000;

/// Whether `report`, the last recorded sweep, is recent enough to stand.
pub(crate) fn swept_recently(report: &Value, now_ms: u64) -> bool {
    report["status"] == "measured"
        && report["measuredAtMs"]
            .as_u64()
            .is_some_and(|at| now_ms.saturating_sub(at) < SWEEP_EVERY_MS)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// The report as an agent or a person reads it in a terminal.
pub(crate) fn describe(report: &Value) -> String {
    let mut out = String::new();
    let line = |out: &mut String, text: String| {
        out.push_str(&text);
        out.push('\n');
    };

    if report["running"] != true {
        line(
            &mut out,
            match report["crash"].as_str() {
                Some(crash) => format!("Server: CRASHED: {crash}"),
                None => "Server: not running".to_string(),
            },
        );
        out.push_str(&describe_scripts(&report["scripts"]));
        out.push_str(&describe_build_output(&report["buildOutput"]));
        mcp_line(&mut out, report);
        out.push_str(&describe_verdict(report));
        line(&mut out, format!("Next: {}", text(report, "next")));
        return out;
    }

    line(
        &mut out,
        format!(
            "Server: running at {} (pid {}, boot {})",
            text(report, "url"),
            report["pid"],
            text(report, "boot")
        ),
    );
    let changed = list(&report["changedFiles"]);
    let patched = list(&report["patchedFiles"]);
    if changed.is_empty() && !patched.is_empty() {
        line(
            &mut out,
            format!(
                "Source: current, with template edits applied since boot: {}",
                patched.join(", ")
            ),
        );
    } else if changed.is_empty() {
        line(&mut out, "Source: current".to_string());
    } else {
        line(
            &mut out,
            format!("Source: STALE, changed since boot: {}", changed.join(", ")),
        );
    }
    if report["build"]["state"] == "failed" {
        line(
            &mut out,
            "Build: FAILED, the source does not compile:".to_string(),
        );
        for said in text(&report["build"], "output").lines() {
            line(&mut out, format!("    {said}"));
        }
    }

    if report["devSession"]["active"] == true {
        line(
            &mut out,
            "Dev session: shared (browser session active; revoke with `cargo rahti status --revoke-session` or in the browser)".to_string(),
        );
    }

    let browser = &report["browser"];
    let routes = browser["routes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if routes.is_empty() {
        line(
            &mut out,
            "Browser: no page loaded under this boot, so nothing is verified".to_string(),
        );
    } else {
        line(
            &mut out,
            format!(
                "Browser: {} route(s) loaded, {} error(s), {} warning(s)",
                routes
                    .iter()
                    .filter(|route| route["loads"].as_u64().unwrap_or(0) > 0)
                    .count(),
                browser["errors"],
                browser["warnings"]
            ),
        );
        for route in routes {
            line(
                &mut out,
                format!(
                    "  {} loads={} errors={} warnings={}",
                    text(route, "route"),
                    route["loads"],
                    route["errors"],
                    route["warnings"]
                ),
            );
        }
        for problem in browser["problems"].as_array().into_iter().flatten() {
            out.push_str(&describe_problem(problem));
        }
        let omitted = &browser["omitted"];
        if omitted["errors"].as_u64().unwrap_or(0) + omitted["warnings"].as_u64().unwrap_or(0) > 0 {
            line(
                &mut out,
                format!(
                    "  not listed: {} older error(s), {} older warning(s); see .rahti/dev.log",
                    omitted["errors"], omitted["warnings"]
                ),
            );
        }
    }
    for route in browser["unresolved"].as_array().into_iter().flatten() {
        line(
            &mut out,
            format!(
                "  unresolved {}: reported before the last restart, not loaded since",
                text(route, "route")
            ),
        );
        for problem in route["problems"].as_array().into_iter().flatten() {
            line(
                &mut out,
                format!(
                    "      {}{}: {}{}",
                    text(problem, "level"),
                    times(problem),
                    text(problem, "message"),
                    written_at(problem)
                ),
            );
            let callers = list(&problem["calledFrom"]);
            if !callers.is_empty() {
                line(
                    &mut out,
                    format!("        called from {}", callers.join(", ")),
                );
            }
        }
    }
    for call in browser["native"].as_array().into_iter().flatten() {
        line(
            &mut out,
            format!(
                "  native (simulated){} on {}: {}",
                times(call),
                list(&call["routes"]).join(", "),
                text(call, "message")
            ),
        );
    }

    out.push_str(&describe_server_errors(&report["serverErrors"]));
    out.push_str(&describe_api(&report["api"]));

    let jobs = &report["jobs"];
    if jobs.is_object() {
        let store = if jobs["durable"] == true {
            "stored"
        } else {
            "in memory"
        };
        let mut summary = format!(
            "Jobs: {} handler(s), {store}, {} succeeded, {} failed",
            jobs["handlers"].as_array().map_or(0, Vec::len),
            jobs["metrics"]["succeeded"],
            jobs["metrics"]["failed"],
        );
        if jobs["stored"].is_object() {
            summary.push_str(&format!(
                ", {} pending, {} running",
                jobs["stored"]["pending"], jobs["stored"]["running"]
            ));
        }
        line(&mut out, summary);
        if !jobs["storeError"].is_null() {
            line(
                &mut out,
                format!("  store error: {}", text(jobs, "storeError")),
            );
        }
        for failure in jobs["recentFailures"].as_array().into_iter().flatten() {
            line(
                &mut out,
                format!(
                    "  {} {} after {} attempt(s): {}",
                    text(failure, "name"),
                    text(failure, "outcome"),
                    failure["attempt"],
                    text(failure, "error")
                ),
            );
        }
    }

    out.push_str(&describe_scripts(&report["scripts"]));
    out.push_str(&describe_build_output(&report["buildOutput"]));
    mcp_line(&mut out, report);
    out.push_str(&describe_verdict(report));
    line(&mut out, format!("Next: {}", text(report, "next")));
    out
}

/// The most distinct backend errors the text report lists; `--json` and
/// `.rahti/dev.log` have the rest.
const MAX_SERVER_ERRORS: usize = 5;

/// The backend errors recorded under this boot, each distinct one once with
/// how often it happened, the latest last. Nothing when there were none.
pub(crate) fn describe_server_errors(errors: &Value) -> String {
    let mut seen: Vec<(String, usize)> = Vec::new();
    let mut total = 0;
    for error in errors.as_array().into_iter().flatten() {
        total += 1;
        let said = dev_server::server_error_line(error);
        let count = match seen.iter().position(|(known, _)| *known == said) {
            Some(at) => seen.remove(at).1 + 1,
            None => 1,
        };
        seen.push((said, count));
    }
    if seen.is_empty() {
        return String::new();
    }
    let mut out = format!("Backend: {total} error(s) under this boot\n");
    let earlier = seen.len().saturating_sub(MAX_SERVER_ERRORS);
    for (said, count) in &seen[earlier..] {
        let times = match count {
            1 => String::new(),
            count => format!(" ×{count}"),
        };
        out.push_str(&format!("  {said}{times}\n"));
    }
    if earlier > 0 {
        out.push_str(&format!(
            "  and {earlier} earlier one(s): `serverErrors` in `--json`, or .rahti/dev.log\n"
        ));
    }
    out
}

/// The most uncalled endpoints the text report names; `--json` has them all.
const MAX_UNCALLED: usize = 8;

/// Which API routes answered under this boot. Nothing for an application
/// that has none.
pub(crate) fn describe_api(api: &Value) -> String {
    if api["endpoints"].as_u64().unwrap_or(0) == 0 {
        return String::new();
    }
    let mut out = format!(
        "API: {} of {} endpoint(s) called under this boot\n",
        api["called"], api["endpoints"]
    );
    for call in api["calls"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "  {} {} requests={} last={} 5xx={}\n",
            text(call, "method"),
            text(call, "route"),
            call["requests"],
            call["lastStatus"],
            call["serverErrors"],
        ));
    }
    let mut uncalled = list(&api["uncalled"]);
    if !uncalled.is_empty() {
        let more = uncalled.len().saturating_sub(MAX_UNCALLED);
        uncalled.truncate(MAX_UNCALLED);
        let more = match more {
            0 => String::new(),
            more => format!(", and {more} more"),
        };
        out.push_str(&format!("  not called: {}{more}\n", uncalled.join(", ")));
    }
    out
}

/// The notes, then the verdict the command exits with: `Result: ok`, or
/// `Result: FAILED` with each failure. A report that carries no verdict
/// gets no line.
pub(crate) fn describe_verdict(report: &Value) -> String {
    let mut out = String::new();
    for note in report["notes"].as_array().into_iter().flatten() {
        out.push_str(&describe_note(note));
    }
    match report["ok"].as_bool() {
        // An `ok` says what it is about: the pages loaded under this boot.
        Some(true) => match &report["browser"]["coverage"] {
            // No load is no evidence, and the verdict must not read as any.
            coverage if coverage.is_object() && coverage["loaded"] == 0 => out.push_str(&format!(
                "Result: ok for the server; none of the {} page route(s) was loaded under \
                     this boot, so no page is verified\n",
                coverage["pages"]
            )),
            coverage if coverage.is_object() => out.push_str(&format!(
                "Result: ok, for the {} of {} page route(s) loaded under this boot\n",
                coverage["loaded"], coverage["pages"]
            )),
            _ => out.push_str("Result: ok\n"),
        },
        Some(false) => {
            let failures: Vec<&str> = report["failures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|failure| failure["message"].as_str())
                .collect();
            out.push_str(&format!("Result: FAILED: {}\n", failures.join("; ")));
        }
        None => {}
    }
    out
}

/// One note: its code, what was seen, and the next step. A note is said and
/// fails nothing.
pub(crate) fn describe_note(note: &Value) -> String {
    format!(
        "note[{}] {}\n    next: {}\n",
        text(note, "code"),
        text(note, "message"),
        text(note, "next")
    )
}

/// One distinct problem pages reported: how often and on which routes, what
/// it said, the Rust line its code was written on, and the frames of its
/// stack that are the application's.
fn describe_problem(problem: &Value) -> String {
    let count = times(problem);
    let mut out = format!(
        "  {}{count} on {}: {}\n",
        text(problem, "level"),
        list(&problem["routes"]).join(", "),
        text(problem, "message")
    );
    let at = written_at(problem);
    if !at.is_empty() {
        out.push_str(&format!("     {at}\n"));
    }
    // One failure in several instances of a block: the message is the
    // latest, and these are every instance that reported it.
    let components = list(&problem["components"]);
    if components.len() > 1 {
        out.push_str(&format!("     reported by {}\n", components.join(", ")));
    }
    let callers = list(&problem["calledFrom"]);
    if !callers.is_empty() {
        out.push_str(&format!("     called from {}\n", callers.join(", ")));
    }
    for frame in list(&problem["frames"]) {
        out.push_str(&format!("      {frame}\n"));
    }
    out
}

/// ` ×3` for what was reported more than once.
fn times(counted: &Value) -> String {
    match counted["count"].as_u64() {
        Some(count) if count > 1 => format!(" ×{count}"),
        _ => String::new(),
    }
}

/// ` at src/app/page.rs:12`; empty when the record names no place. Code
/// written in several places, of which nothing says which ran, is
/// ` at one of: a.rs:1, b.rs:2`, and places left out are counted. A report
/// that names a block and no code is ` in the block at src/app/page.rs:9`.
pub(crate) fn written_at(problem: &Value) -> String {
    let places = list(&problem["at"]);
    if places.is_empty() {
        return match problem["blockAt"].as_str() {
            Some(start) => format!(" in the block at {start}"),
            None => String::new(),
        };
    }
    let lead = if problem["atAmbiguous"] == true {
        " at one of: "
    } else {
        " at "
    };
    let more = match problem["atOthers"].as_u64() {
        Some(others) if others > 0 => format!(" and {others} more"),
        _ => String::new(),
    };
    format!("{lead}{}{more}", places.join(", "))
}

/// The `Scripts:` line and one line per type error, each written the way an
/// editor links it: `file:line:column`.
pub(crate) fn describe_scripts(scripts: &Value) -> String {
    let mut out = String::new();
    match scripts["status"].as_str() {
        Some("passed") => {
            out.push_str("Scripts: type-check clean\n");
            out.push_str(&describe_open_values(scripts));
        }
        Some("failed") => {
            out.push_str(&format!(
                "Scripts: {} type error(s)\n",
                scripts["errorCount"]
            ));
            for error in scripts["errors"].as_array().into_iter().flatten() {
                let message = text(error, "message").replace('\n', "\n      ");
                let code = text(error, "code");
                out.push_str(&format!(
                    "  {}:{}:{} {}{}{}\n",
                    text(error, "file"),
                    error["line"],
                    error["column"],
                    code,
                    if code.is_empty() { "" } else { " " },
                    message
                ));
            }
            let listed = scripts["errors"].as_array().map_or(0, Vec::len);
            let total = scripts["errorCount"].as_u64().unwrap_or(0) as usize;
            if total > listed {
                out.push_str(&format!("  … and {} more\n", total - listed));
            }
            out.push_str(&describe_open_values(scripts));
        }
        Some("skipped") => out.push_str(&format!(
            "Scripts: not checked. {}\n",
            text(scripts, "reason")
        )),
        Some("unchecked") => out.push_str("Scripts: not checked yet\n"),
        _ => {}
    }
    if scripts["stale"] == true && scripts["status"] != "unchecked" {
        out.push_str("  (a script changed after this check)\n");
    }
    out
}

/// How much of the scripts' input the check could follow, and each server
/// value it could not: an open one is `any`, and nothing made from it was
/// checked. One line per value, `file:line:column` first as an editor links
/// it, then the `@{…}` and why it is open, which names the `let` to type.
fn describe_open_values(scripts: &Value) -> String {
    const LIMIT: usize = 5;
    let values = &scripts["serverValues"];
    let open = values["open"].as_u64().unwrap_or(0);
    if open == 0 {
        return String::new();
    }
    let mut out = format!(
        "  {} template script(s); server values: {} typed, {open} open (unchecked):\n",
        scripts["templateScripts"], values["typed"]
    );
    let items: Vec<&Value> = values["openValues"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    for value in items.iter().take(LIMIT) {
        out.push_str(&format!(
            "    {}:{}:{} @{{{}}} is open: {}\n",
            text(value, "file"),
            value["line"],
            value["column"],
            text(value, "expression"),
            text(value, "reason")
        ));
    }
    if items.len() > LIMIT {
        out.push_str(&format!(
            "    … and {} more (run with --json to see all)\n",
            items.len() - LIMIT
        ));
    }
    out
}

/// What a sweep did, in the one line `restart` and `clean` end with: the
/// size now, what was removed and why, and what a sweep that removes would
/// still take.
pub(crate) fn describe_sweep(swept: &Value) -> String {
    if let Some(none) = describe_no_build_dir(swept) {
        return none;
    }
    let bytes = |key: &str| swept[key].as_u64().unwrap_or(0);
    let size = |bytes: u64| build_output::human(bytes);
    let versions = replaced_versions(swept);
    let mut out = format!("Build output: {}", size(bytes("bytes")));

    let replaced = (
        bytes("removedReplacedBytes"),
        bytes("removedReplacedDirectories"),
    );
    let aged = (
        bytes("removedBytes").saturating_sub(replaced.0),
        bytes("removedDirectories").saturating_sub(replaced.1),
    );
    let of_replaced = |(bytes, count): (u64, u64), of: &str| {
        format!(
            "{}{of} in {count} build directories of {versions}",
            size(bytes)
        )
    };
    let of_aged = |(bytes, count): (u64, u64), of: &str, had: &str| {
        format!(
            "{}{of} in {count} build directories nothing {had} written for {} days",
            size(bytes),
            swept["keepDays"]
        )
    };
    match (replaced.1 > 0, aged.1 > 0) {
        (true, true) => out.push_str(&format!(
            " after removing {}: {} and {}",
            size(bytes("removedBytes")),
            of_replaced(replaced, ""),
            of_aged(aged, "", "had")
        )),
        (true, false) => out.push_str(&format!(" after removing {}", of_replaced(replaced, ""))),
        (false, true) => out.push_str(&format!(" after removing {}", of_aged(aged, "", "had"))),
        (false, false) => {}
    }
    if bytes("replacedBytes") > 0 {
        out.push_str(", ");
        out.push_str(&of_replaced(
            (bytes("replacedBytes"), bytes("replacedDirectories")),
            " of it",
        ));
    }
    if bytes("staleBytes") > 0 {
        out.push_str(", ");
        out.push_str(&of_aged(
            (bytes("staleBytes"), bytes("staleDirectories")),
            " of it",
            "has",
        ));
    }
    out.push('.');
    out
}

/// `replaced versions (rahti 0.1.0, serde 1.0.200, and 4 more)`.
fn replaced_versions(swept: &Value) -> String {
    let named = list(&swept["replacedVersions"]);
    if named.is_empty() {
        return "replaced versions".to_string();
    }
    let more =
        (swept["replacedVersionCount"].as_u64().unwrap_or(0) as usize).saturating_sub(named.len());
    let more = if more > 0 {
        format!(", and {more} more")
    } else {
        String::new()
    };
    format!("replaced versions ({}{more})", named.join(", "))
}

/// What a sweep that found no build directory of cargo's says instead of a
/// size: an unmarked `target/` is named, never measured as `0 B`.
pub(crate) fn describe_no_build_dir(swept: &Value) -> Option<String> {
    if !swept["directories"].as_array().is_some_and(Vec::is_empty) {
        return None;
    }
    let unrecognized: Vec<&str> = swept["unrecognized"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Some(if unrecognized.is_empty() {
        "Build output: no cargo build directory here yet.".to_string()
    } else {
        format!(
            "Build output: not measured. {} carries neither CACHEDIR.TAG nor .rustc_info.json, \
             so it is not taken for cargo's and nothing in it is swept. The next `cargo build` \
             writes .rustc_info.json.",
            unrecognized.join(" and ")
        )
    })
}

/// The `Build output:` line of a status report: what the last sweep measured.
pub(crate) fn describe_build_output(output: &Value) -> String {
    match output["status"].as_str() {
        Some("measured") => {
            if let Some(none) = describe_no_build_dir(output) {
                return none + "\n";
            }
            let size = |key: &str| build_output::human(output[key].as_u64().unwrap_or(0));
            let mut out = format!("Build output: {} at the last sweep", size("bytes"));
            if output["removedBytes"].as_u64().unwrap_or(0) > 0 {
                out.push_str(&format!(", which removed {}", size("removedBytes")));
            }
            out.push_str(".\n");
            out
        }
        Some("unmeasured") => "Build output: not measured yet. `cargo rahti restart` measures it \
                               and removes stale build directories.\n"
            .to_string(),
        _ => String::new(),
    }
}

/// An MCP server `.mcp.json` starts but this machine cannot: the client runs
/// the command, it is not found, and the agent sees only a closed connection.
fn mcp_line(out: &mut String, report: &Value) {
    for command in list(&report["mcpMissing"]) {
        let install = if command == "rahti-mcp" {
            format!(
                " Install it with `cargo install rahti-mcp --version {}`.",
                env!("CARGO_PKG_VERSION")
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "MCP: .mcp.json starts `{command}`, which is not installed, so MCP clients \
             cannot connect.{install}\n"
        ));
    }
}

/// The commands `.mcp.json` names that are not on `PATH`.
pub(crate) fn missing_mcp_commands(root: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(root.join(".mcp.json")) else {
        return Vec::new();
    };
    let Ok(config) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut missing = Vec::new();
    for server in config["mcpServers"].as_object().into_iter().flatten() {
        let Some(command) = server.1["command"].as_str() else {
            continue;
        };
        if !installed(command, &path) && !missing.iter().any(|known| known == command) {
            missing.push(command.to_string());
        }
    }
    missing
}

/// Whether `command` resolves the way a client starting it would resolve it:
/// a path as written, otherwise a `PATH` entry, with Windows' executable
/// extensions.
pub(crate) fn installed(command: &str, path: &std::ffi::OsStr) -> bool {
    let named = Path::new(command);
    if named.components().count() > 1 {
        return named.is_file();
    }
    let extensions: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    std::env::split_paths(path).any(|dir| {
        extensions
            .iter()
            .any(|extension| dir.join(format!("{command}{extension}")).is_file())
    })
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn list(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn running_server(root: &Path) -> Option<ServerInfo> {
    let info = dev_server::read_info(root)?;
    dev_server::live_status(&info).map(|_| info)
}

/// Ask for the graceful stop and wait until the address stops answering.
fn stop_server(root: &Path, info: &ServerInfo, timeout: Duration) -> Result<(), String> {
    match dev_server::request_shutdown(info) {
        Ok(202) => {}
        Ok(status) => {
            return Err(format!(
                "the server at {} refused the graceful stop (HTTP {status}). Stop it once \
                 with Ctrl+C in its terminal.",
                info.url
            ));
        }
        Err(error) => return Err(format!("cannot reach {}: {error}", info.url)),
    }

    let deadline = Instant::now() + timeout;
    let mut process_asked = Instant::now();
    while Instant::now() < deadline {
        // A server that shut down cleanly takes its announcement back as the
        // last thing it does, after its listener is closed and its jobs have
        // drained, so the file going is the stop.
        let retired = dev_server::read_info(root).is_none_or(|current| current.boot != info.boot);
        // The process, not the address: a connection to a port nobody
        // listens on takes Windows two seconds to refuse. Asked only now and
        // then, for a server that ended without retiring.
        let gone = retired || {
            let due = process_asked.elapsed() >= PROCESS_POLL;
            if due {
                process_asked = Instant::now();
            }
            due && process_gone(info.pid)
        };
        if gone {
            // A crash leaves this file behind, and the next start reads it
            // to tell its own boot from the last one.
            let _ = fs::remove_file(root.join(dev_server::INFO_PATH));
            say(&format!("Stopped the server at {}.", info.url));
            return Ok(());
        }
        std::thread::sleep(SERVER_POLL);
    }
    Err(format!(
        "the server at {} did not finish shutting down within {}s. Jobs may still be \
         draining: run `cargo rahti status`, and do not force-kill it.",
        info.url,
        timeout.as_secs()
    ))
}

/// How long each part of a restart took, for the line that says so.
#[derive(Default)]
pub(crate) struct Phases {
    /// Up to the application's library: the code an edit changes.
    pub compile: Option<Duration>,
    /// From the library to the executable.
    pub link: Option<Duration>,
    pub stop: Option<Duration>,
    /// Copying the binary and waiting for the new server to answer.
    pub boot: Option<Duration>,
}

impl Phases {
    pub(crate) fn describe(&self, total: Duration) -> String {
        let seconds = |duration: Duration| format!("{:.1}s", duration.as_secs_f64());
        let parts = [
            ("compile", self.compile),
            ("link", self.link),
            ("stop", self.stop),
            ("boot", self.boot),
        ]
        .into_iter()
        .filter_map(|(name, duration)| Some(format!("{name} {}", seconds(duration?))))
        .collect::<Vec<_>>();
        if parts.is_empty() {
            return format!("{}.", seconds(total));
        }
        format!("{}: {}.", seconds(total), parts.join(", "))
    }
}

/// Whether a running server is the file cargo writes, which Windows then
/// refuses to replace. Only a server this command started from its own copy
/// is known not to be.
fn holds_cargo_binary(root: &Path, pid: u64) -> bool {
    let staged = fs::read_to_string(root.join(STAGED_PID))
        .ok()
        .and_then(|pid| pid.trim().parse::<u64>().ok());
    cfg!(windows) && staged != Some(pid)
}

/// Copy the built binary to where the server runs it from.
///
/// Each start gets a directory of its own. Windows keeps a stopped process's
/// executable locked for a moment after the process is gone, so a copy over
/// the last server's file can be refused; a new path is never held. The
/// copies of earlier starts are removed once nothing holds them.
fn stage(root: &Path, built: &Path) -> Result<PathBuf, String> {
    let name = built.file_name().ok_or("the built binary has no name")?;
    let home = root.join(STAGED_DIR);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let directory = home.join(format!("{stamp:x}-{:x}", std::process::id()));
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let staged = directory.join(name);

    // A virus scanner can hold the file cargo just wrote for a moment too.
    let mut copied = fs::copy(built, &staged);
    for _ in 0..30 {
        if copied.is_ok() {
            break;
        }
        std::thread::sleep(POLL);
        copied = fs::copy(built, &staged);
    }
    copied.map_err(|error| {
        format!(
            "cannot copy {} to {}: {error}",
            built.display(),
            staged.display()
        )
    })?;

    // MSVC binaries can refer to the PDB by basename. Keep the matching
    // symbols beside this boot's executable even when cargo rebuilds.
    #[cfg(windows)]
    if let Some(stem) = built.file_stem().and_then(|s| s.to_str()) {
        let pdb = format!("{}.pdb", stem.replace('-', "_"));
        let source = built.with_file_name(&pdb);
        if source.is_file()
            && let Err(error) = fs::copy(&source, directory.join(&pdb))
        {
            eprintln!("[rahti] Could not stage {pdb} for source locations: {error}");
        }
    }

    for entry in fs::read_dir(&home).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() && path != directory {
            // Refused while the last server is still letting go of its file;
            // the start after this one removes it.
            let _ = fs::remove_dir_all(path);
        }
    }
    Ok(staged)
}

pub(crate) fn cargo_program() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

/// How a build ended.
enum Built {
    /// The path cargo reports for the project's binary.
    Executable(PathBuf),
    /// The project's library, which is all that was asked for.
    Library,
    /// The source did not compile, or its build script refused it: what
    /// the compiler said, as plain text.
    Failed(String),
    /// The source compiled and the linker failed.
    LinkFailed,
    /// The linker could not replace this file because a process has it open.
    Locked(PathBuf),
}

/// Build the project's binary.
///
/// Rendered diagnostics go to standard error as usual, and standard output
/// carries the JSON that names the artifact, so a compile error reads the same
/// as `cargo build` while the path is never guessed. Standard error passes
/// through this process on the way, which is where a file the linker could
/// not replace is noticed.
fn build(
    root: &Path,
    project: &Project,
    target: Target,
    phases: &mut Phases,
    live: &mut HashSet<String>,
) -> Result<Built, String> {
    let began = Instant::now();
    let color = if std::io::stderr().is_terminal() {
        "--color=always"
    } else {
        "--color=never"
    };
    let mut command = Command::new(cargo_program());
    command.args(["build", "--message-format=json-render-diagnostics", color]);
    match (target, &project.server) {
        (Target::Library, _) => {
            command.arg("--lib");
        }
        // A project with tools beside its server (a migrate or import binary)
        // builds them all, in an order cargo does not promise; the server is
        // the one `cargo run` would start, so that is the one built and
        // started.
        (Target::Server, Some(name)) => {
            command.args(["--bin", name]);
        }
        (Target::Server, None) => {}
    }
    let mut child = command
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run cargo: {error}"))?;

    let stderr = child.stderr.take().ok_or("cargo gave no error stream")?;
    let diagnostics = std::thread::spawn(move || {
        let mut locked = None;
        let mut output = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(file) = locked_file(&line) {
                locked = Some(file);
            }
            let line = readable(&line);
            eprintln!("{line}");
            let line = plain(&line);
            // Progress is not part of what went wrong.
            if output.len() < MAX_BUILD_OUTPUT && !line.trim_start().starts_with("Compiling ") {
                output.push_str(&line);
                output.push('\n');
            }
        }
        (locked, output)
    });

    let stdout = child.stdout.take().ok_or("cargo gave no output stream")?;
    let mut executable = None;
    // When the artifact before the executable was reported: everything up to
    // it is compiling, and what follows is the executable being linked.
    let mut compiled = began.elapsed();
    let mut linked = compiled;
    let mut source_errors = false;
    let mut link_errors = false;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        build_output::note_live(&line, live);
        if let Some(path) = artifact_executable(&line) {
            executable = Some(path);
            linked = began.elapsed();
        } else if line.contains("\"compiler-artifact\"") {
            compiled = began.elapsed();
        } else {
            match build_error(&line) {
                Some(BuildError::Source) => source_errors = true,
                Some(BuildError::Link) => link_errors = true,
                None => {}
            }
        }
    }

    let status = child.wait().map_err(|error| error.to_string())?;
    let (locked, output) = diagnostics.join().unwrap_or_default();
    if !status.success() {
        return Ok(match locked {
            Some(file) => Built::Locked(file),
            None if link_errors && !source_errors => Built::LinkFailed,
            None => Built::Failed(output),
        });
    }
    // A restart that builds twice says what both cost.
    let spent = |before: Option<Duration>, now: Duration| Some(before.unwrap_or_default() + now);
    if target == Target::Library {
        phases.compile = spent(phases.compile, began.elapsed());
        return Ok(Built::Library);
    }
    let executable = executable.ok_or("cargo built no executable: is this a binary project?")?;
    phases.compile = spent(phases.compile, compiled);
    phases.link = spent(phases.link, linked.saturating_sub(compiled));
    Ok(Built::Executable(executable))
}

/// What a build is asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    /// The executable the server runs.
    Server,
    /// The application's library alone: everything but the link.
    Library,
}

/// Why a build stopped, as one of rustc's own messages says it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BuildError {
    /// The source did not compile.
    Source,
    /// The linker failed, which no edit to the source causes.
    Link,
}

/// The error in one line of cargo's JSON output, if it is one. rustc ends
/// every failure with a summary line, which says nothing about which kind.
pub(crate) fn build_error(line: &str) -> Option<BuildError> {
    if !line.contains("\"compiler-message\"") {
        return None;
    }
    let message: Value = serde_json::from_str(line).ok()?;
    let diagnostic = &message["message"];
    if message["reason"] != "compiler-message" || diagnostic["level"] != "error" {
        return None;
    }
    let text = diagnostic["message"].as_str()?;
    if text.starts_with("aborting due to") {
        None
    } else if text.starts_with("linking with") {
        Some(BuildError::Link)
    } else {
        Some(BuildError::Source)
    }
}

/// The longest diagnostic line passed on whole.
const READABLE_LINE: usize = 2_000;

/// A diagnostic line as it is passed on. A failed link prints the linker's
/// whole command line as one note, tens of thousands of characters that bury
/// the one line saying what went wrong, so a line that long is cut short.
pub(crate) fn readable(line: &str) -> std::borrow::Cow<'_, str> {
    if line.len() <= READABLE_LINE {
        return line.into();
    }
    let kept: String = line.chars().take(200).collect();
    format!(
        "{kept} … ({} more characters omitted)",
        line.len() - kept.len()
    )
    .into()
}

/// A diagnostic line without the terminal's colours, for a place that shows
/// text: `ESC [ … letter` is a colour or a cursor move.
pub(crate) fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

/// The file a linker diagnostic says it could not open for writing: the
/// MSVC linker's `LNK1104`, which is what a file held open by another process
/// produces.
pub(crate) fn locked_file(line: &str) -> Option<PathBuf> {
    let (_, rest) = line.split_once("LNK1104")?;
    let (_, rest) = rest.split_once('\'')?;
    let (path, _) = rest.split_once('\'')?;
    Some(PathBuf::from(path))
}

/// What to do about a file the linker could not replace.
fn locked_advice(file: &Path) -> String {
    locked_message(file, &holders(file))
}

pub(crate) fn locked_message(file: &Path, holders: &[(u64, String)]) -> String {
    let held = if holders.is_empty() {
        "another process has it open".to_string()
    } else {
        let names: Vec<String> = holders
            .iter()
            .map(|(pid, name)| format!("{name} (pid {pid})"))
            .collect();
        format!("it is open in {}", names.join(", "))
    };
    let language_server = holders
        .iter()
        .any(|(_, name)| name.contains("rust-analyzer"));
    let fix = if language_server || holders.is_empty() {
        "An editor's rust-analyzer loads the compiled macro library from `target/`. Give it a \
         build directory of its own with `\"rust-analyzer.cargo.targetDir\": true` in the \
         editor's settings (`.vscode/settings.json` for VS Code), restart the language server \
         once so it lets go of this file, then run `cargo rahti restart` again."
    } else {
        "Close that program, then run `cargo rahti restart` again."
    };
    format!(
        "the build stopped because the linker cannot replace {}: {held}. {fix}",
        file.display()
    )
}

/// Whether `pid` is among the processes holding `file`.
fn held_by(file: &Path, pid: u64) -> bool {
    holders(file).iter().any(|(holder, _)| *holder == pid)
}

/// The processes that have `file` open, as Windows' Restart Manager reports
/// them. Empty when none are found or the question cannot be asked.
#[cfg(windows)]
fn holders(file: &Path) -> Vec<(u64, String)> {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class RahtiLock {
  [StructLayout(LayoutKind.Sequential)] public struct Proc { public int Pid; public System.Runtime.InteropServices.ComTypes.FILETIME Start; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct Info {
    public Proc Process;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string App;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string Service;
    public int Type; public uint Status; public uint Session; [MarshalAs(UnmanagedType.Bool)] public bool Restartable;
  }
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmStartSession(out uint handle, int flags, string key);
  [DllImport("rstrtmgr.dll")] static extern int RmEndSession(uint handle);
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmRegisterResources(uint handle, uint files, string[] names, uint apps, [In] Proc[] procs, uint services, string[] serviceNames);
  [DllImport("rstrtmgr.dll")] static extern int RmGetList(uint handle, out uint needed, ref uint count, [In, Out] Info[] info, ref uint reasons);
  public static int[] Holders(string path) {
    uint handle; if (RmStartSession(out handle, 0, Guid.NewGuid().ToString()) != 0) return new int[0];
    try {
      RmRegisterResources(handle, 1, new[] { path }, 0, null, 0, null);
      uint needed = 0, count = 0, reasons = 0;
      RmGetList(handle, out needed, ref count, null, ref reasons);
      if (needed == 0) return new int[0];
      var info = new Info[needed]; count = needed;
      if (RmGetList(handle, out needed, ref count, info, ref reasons) != 0) return new int[0];
      var pids = new int[count]; for (int i = 0; i < count; i++) pids[i] = info[i].Process.Pid; return pids;
    } finally { RmEndSession(handle); }
  }
}
'@
foreach ($id in [RahtiLock]::Holders($env:RAHTI_LOCKED_FILE)) {
  $p = Get-Process -Id $id -ErrorAction SilentlyContinue
  if ($p) { "$id`t$($p.ProcessName)" }
}
"#;
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("RAHTI_LOCKED_FILE", file)
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, name) = line.trim().split_once('\t')?;
            Some((pid.parse().ok()?, name.to_string()))
        })
        .collect()
}

#[cfg(not(windows))]
fn holders(_file: &Path) -> Vec<(u64, String)> {
    Vec::new()
}

/// What cargo's metadata says a restart builds in the project.
#[derive(Clone, Default)]
struct Project {
    /// The binary `cargo run` starts, when the metadata names one; `None`
    /// leaves the choice to the build's own report.
    server: Option<String>,
    /// Whether the package has a library target to build on its own.
    library: bool,
    /// The directory of every package in the workspace, and of every package
    /// outside it that one of those depends on by path: the source an edit to
    /// rebuilds the server.
    packages: Vec<PathBuf>,
}

impl Project {
    fn read(root: &Path) -> Self {
        let workspace_at = |directory: &Path| -> Option<Value> {
            let output = Command::new(cargo_program())
                .args(["metadata", "--no-deps", "--format-version", "1"])
                .current_dir(directory)
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|output| output.status.success())?;
            serde_json::from_slice(&output.stdout).ok()
        };
        let read = || {
            let metadata = workspace_at(root)?;
            let manifest = fs::canonicalize(root.join("Cargo.toml")).ok()?;
            Some(Self {
                server: server_binary_in(&metadata, &manifest),
                library: has_library_in(&metadata, &manifest),
                packages: local_packages(&metadata, workspace_at),
            })
        };
        read().unwrap_or_default()
    }
}

/// The directory of each package the metadata lists.
fn package_directories(metadata: &Value) -> Vec<PathBuf> {
    metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|package| package["manifest_path"].as_str())
        .filter_map(|manifest| Some(Path::new(manifest).parent()?.to_path_buf()))
        .collect()
}

/// The packages the metadata lists, and every package outside that workspace
/// they are built from by path, however many steps away. `workspace_at` reads
/// the metadata of the workspace a directory is in, and is asked once for
/// each workspace: a project that depends on none by path asks nothing.
fn local_packages(metadata: &Value, workspace_at: impl Fn(&Path) -> Option<Value>) -> Vec<PathBuf> {
    let listed = |metadata: &Value| -> Vec<Value> {
        let packages = metadata["packages"].as_array();
        packages.into_iter().flatten().cloned().collect()
    };
    let directory = |package: &Value| -> Option<PathBuf> {
        Some(
            Path::new(package["manifest_path"].as_str()?)
                .parent()?
                .into(),
        )
    };
    // A development dependency is compiled into no server.
    let by_path = |package: &Value| -> Vec<PathBuf> {
        let dependencies = package["dependencies"].as_array();
        dependencies
            .into_iter()
            .flatten()
            .filter(|dependency| dependency["kind"] != "dev")
            .filter_map(|dependency| Some(PathBuf::from(dependency["path"].as_str()?)))
            .collect()
    };

    let mut found = package_directories(metadata);
    let mut known = listed(metadata);
    let mut pending: Vec<PathBuf> = known.iter().flat_map(by_path).collect();
    while let Some(next) = pending.pop() {
        if found.contains(&next) {
            continue;
        }
        let is_next = |package: &&Value| directory(package).as_ref() == Some(&next);
        if !known.iter().any(|package| is_next(&package)) {
            known.extend(workspace_at(&next).iter().flat_map(listed));
        }
        pending.extend(known.iter().filter(is_next).flat_map(by_path));
        found.push(next);
    }
    found
}

/// The package whose manifest is `manifest`.
fn package_in<'a>(metadata: &'a Value, manifest: &Path) -> Option<&'a Value> {
    metadata["packages"].as_array()?.iter().find(|package| {
        package["manifest_path"]
            .as_str()
            .and_then(|path| fs::canonicalize(path).ok())
            .is_some_and(|path| path == manifest)
    })
}

/// Whether that package has a library target.
fn has_library_in(metadata: &Value, manifest: &Path) -> bool {
    package_in(metadata, manifest)
        .and_then(|package| package["targets"].as_array())
        .is_some_and(|targets| {
            targets.iter().any(|target| {
                target["kind"]
                    .as_array()
                    .is_some_and(|kinds| kinds.iter().any(|kind| kind == "lib"))
            })
        })
}

/// The binary `cargo run` starts in that package: its `default-run`, its only
/// binary, or the binary named after it — the order `cargo run` decides in.
fn server_binary_in(metadata: &Value, manifest: &Path) -> Option<String> {
    let package = package_in(metadata, manifest)?;
    if let Some(name) = package["default_run"].as_str() {
        return Some(name.to_string());
    }
    let bins: Vec<&str> = package["targets"]
        .as_array()?
        .iter()
        .filter(|target| {
            target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        })
        .filter_map(|target| target["name"].as_str())
        .collect();
    let own = package["name"].as_str()?;
    match bins.as_slice() {
        [only] => Some((*only).to_string()),
        _ => bins.contains(&own).then(|| own.to_string()),
    }
}

fn artifact_executable(line: &str) -> Option<PathBuf> {
    let message: Value = serde_json::from_str(line).ok()?;
    if message["reason"] != "compiler-artifact" {
        return None;
    }
    let kinds = message["target"]["kind"].as_array()?;
    if !kinds.iter().any(|kind| kind == "bin") {
        return None;
    }
    message["executable"].as_str().map(PathBuf::from)
}

/// Start `executable` and wait for a boot that is not `previous`. Answers
/// with the server's process when this one started it directly.
fn start(
    root: &Path,
    executable: &Path,
    previous: Option<&str>,
    timeout: Duration,
    launch: Launch,
) -> Result<(ServerInfo, Option<Child>), String> {
    let log = root.join(SERVER_LOG_PATH);
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    let mut direct = None;
    let _ = fs::remove_file(root.join(LAUNCHED_PID));
    match launch {
        Launch::Attached => direct = Some(spawn_attached(root, executable)?),
        Launch::Detached if launch_outside_job(root, executable, &log) => {}
        Launch::Detached => {
            direct = Some(spawn_detached(root, executable, &log, &environment())?);
        }
    }
    // An attached server wrote to this terminal, not to the log.
    let output = |so_far: &str| match launch {
        Launch::Attached => "Its output is above.".to_string(),
        Launch::Detached => format!("Its output{so_far}:\n{}", tail(&log)),
    };

    let deadline = Instant::now() + timeout;
    let mut process_asked = Instant::now();
    while Instant::now() < deadline {
        // Readiness first: it is a file the server writes and one request to
        // the address in it, and it is the answer nearly every time.
        if let Some(info) = dev_server::read_info(root)
            && Some(info.boot.as_str()) != previous
            && dev_server::live_status(&info).is_some()
        {
            return Ok((info, direct));
        }
        // A child this process spawned is asked directly, which is free. A
        // server launched outside it is found through the process list, so
        // that question is asked only now and then.
        if (direct.is_some() || process_asked.elapsed() >= PROCESS_POLL) && {
            process_asked = Instant::now();
            server_exited(root, &mut direct)
        } {
            return Err(format!("the server exited during startup. {}", output("")));
        }
        std::thread::sleep(SERVER_POLL);
    }
    Err(format!(
        "the server did not become ready within {}s. Is RAHTI_DEV turned off? {}",
        timeout.as_secs(),
        output(" so far")
    ))
}

fn server_exited(root: &Path, direct: &mut Option<Child>) -> bool {
    if let Some(child) = direct {
        return matches!(child.try_wait(), Ok(Some(_)));
    }
    fs::read_to_string(root.join(LAUNCHED_PID))
        .ok()
        .and_then(|pid| pid.trim().parse().ok())
        .is_some_and(process_gone)
}

fn tail(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines = text.lines().collect::<Vec<_>>();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

fn environment() -> Vec<(String, String)> {
    std::env::vars()
        // The dev server's own build-tool variables mean nothing to it, and a
        // fresh process must not inherit `cargo run`'s view of the world.
        .filter(|(name, _)| !name.starts_with("CARGO"))
        .collect()
}

/// Start the server as a child that shares this command's terminal.
fn spawn_attached(root: &Path, executable: &Path) -> Result<Child, String> {
    Command::new(executable)
        .current_dir(root)
        .env_clear()
        .envs(environment())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", executable.display()))
}

fn spawn_detached(
    root: &Path,
    executable: &Path,
    log: &Path,
    environment: &[(String, String)],
) -> Result<Child, String> {
    let output = fs::File::create(log).map_err(|error| error.to_string())?;
    let errors = output.try_clone().map_err(|error| error.to_string())?;
    let mut command = Command::new(executable);
    command
        .current_dir(root)
        .env_clear()
        .envs(environment.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors);
    detach(&mut command);
    command
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", executable.display()))
}

#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS | CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

/// Start this tool again through WMI, which then starts the server: a process
/// WMI creates belongs to no job object, and so does what it starts. The
/// environment travels in a short-lived file because WMI passes none, and the
/// launcher deletes that file as soon as it has read it.
#[cfg(windows)]
fn launch_outside_job(root: &Path, executable: &Path, log: &Path) -> bool {
    let Ok(tool) = std::env::current_exe() else {
        return false;
    };
    let spec = json!({
        "executable": executable,
        "log": log,
        "environment": environment(),
    });
    let spec_path = root.join(LAUNCH_SPEC);
    if fs::write(&spec_path, spec.to_string()).is_err() {
        return false;
    }

    let quote = |value: String| format!("'{}'", value.replace('\'', "''"));
    let command_line = format!("\"{}\" __launch", tool.display());
    let script = format!(
        "$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments \
         @{{CommandLine={}; CurrentDirectory={}}}; $r.ReturnValue",
        quote(command_line),
        quote(root.display().to_string()),
    );
    let launched = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .is_ok_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "0"
        });
    if !launched {
        let _ = fs::remove_file(&spec_path);
    }
    launched
}

#[cfg(not(windows))]
fn launch_outside_job(_root: &Path, _executable: &Path, _log: &Path) -> bool {
    false
}

/// `__launch`: the half of a Windows start that runs outside the job object.
pub fn run_launch() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let spec_path = root.join(LAUNCH_SPEC);
    let text = fs::read_to_string(&spec_path).map_err(|error| error.to_string())?;
    let _ = fs::remove_file(&spec_path);
    let spec: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;

    let environment = spec["environment"]
        .as_array()
        .ok_or("the launch spec has no environment")?
        .iter()
        .filter_map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string())))
        .collect::<Vec<_>>();
    let executable = spec["executable"]
        .as_str()
        .ok_or("the launch spec has no executable")?;
    let log = spec["log"].as_str().ok_or("the launch spec has no log")?;

    let child = spawn_detached(&root, Path::new(executable), Path::new(log), &environment)?;
    fs::write(root.join(LAUNCHED_PID), child.id().to_string()).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn process_gone(pid: u64) -> bool {
    Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .is_ok_and(|output| {
            !String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
        })
}

#[cfg(unix)]
fn process_gone(pid: u64) -> bool {
    !Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
#[path = "tests/dev_server.rs"]
mod tests;

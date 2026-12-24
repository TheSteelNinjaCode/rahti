//! Delegation to the optional packaging tool.

use super::*;

#[test]
fn the_missing_message_names_the_command_that_fixes_it() {
    let message = missing();
    assert!(
        message.contains("cargo install cargo-rahti-native"),
        "{message}"
    );
    // And says why it is not already there, so "optional" is a fact rather
    // than an apology.
    assert!(message.contains("optional"), "{message}");
}

#[test]
fn the_missing_message_offers_no_way_to_install_it_for_you() {
    // A tool that reacted to a missing dependency by fetching and running one
    // is a tool that decides what runs on somebody's machine.
    let message = missing().to_ascii_lowercase();
    for forbidden in ["installing", "downloading", "shall i", "would you like"] {
        assert!(!message.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn the_helper_is_looked_for_beside_this_executable_first() {
    // `cargo install` puts both binaries in one directory, and a workspace
    // checkout puts both in one `target/debug` — so a local build of one
    // should reach the local build of the other rather than an installed
    // version.
    let path = locate();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    assert_eq!(name, format!("{HELPER}{}", std::env::consts::EXE_SUFFIX));

    // In this workspace the sibling exists whenever it has been built, and
    // then the path is absolute rather than a bare name for `PATH` to resolve.
    let sibling = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{HELPER}{}", std::env::consts::EXE_SUFFIX));
    if sibling.is_file() {
        assert_eq!(path, sibling);
    }
}

/// The real thing, end to end, when the helper has been built.
///
/// Both are workspace members, so a `cargo test --workspace` run has the
/// binary — but `cargo test -p cargo-rahti` alone may not, and a test that
/// failed because of what else had been built would be a bad test. So it
/// checks and says which it did.
#[test]
fn a_forwarded_command_reaches_the_helper() {
    let helper = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{HELPER}{}", std::env::consts::EXE_SUFFIX));

    if !helper.is_file() {
        eprintln!(
            "skipped: {} has not been built — run `cargo build --workspace` first",
            helper.display()
        );
        return;
    }

    // What `cargo rahti native --help` forwards.
    let output = std::process::Command::new(&helper)
        .args(["native", "--help"])
        .output()
        .expect("the helper runs");

    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("cargo rahti native init"), "{text}");
    assert!(text.contains("--target"), "{text}");
}

#[test]
fn a_forwarded_failure_is_forwarded_as_a_failure() {
    let helper = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{HELPER}{}", std::env::consts::EXE_SUFFIX));

    if !helper.is_file() {
        eprintln!("skipped: the helper has not been built");
        return;
    }

    let output = std::process::Command::new(&helper)
        .args(["native", "build", "--target", "ios"])
        .output()
        .expect("the helper runs");

    assert!(!output.status.success(), "an unsupported target succeeded");
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("ios"), "{text}");
}

#[test]
fn a_helper_of_another_release_is_refused_with_the_command_that_replaces_it() {
    for (says, ours) in [
        ("cargo-rahti-native 0.3.12\n", "0.4.0"),
        ("cargo-rahti-native 0.5.0\n", "0.4.7"),
        ("cargo-rahti-native 1.0.0\n", "0.4.0"),
        ("cargo-rahti-native 1.4.0\n", "0.4.0"),
    ] {
        let refusal = mismatch(says, ours).unwrap_or_else(|| panic!("{says} beside {ours}"));
        let theirs = says.trim().rsplit(' ').next().unwrap();
        assert!(refusal.contains(theirs), "{refusal}");
        assert!(refusal.contains(ours), "{refusal}");
        assert!(
            refusal.contains("cargo install cargo-rahti-native --version \"^0.4\""),
            "{refusal}"
        );
    }
}

#[test]
fn a_helper_of_the_same_release_line_is_accepted() {
    // The two are installed apart, and a patch of either changes nothing the
    // other reads.
    for (says, ours) in [
        ("cargo-rahti-native 0.4.0\n", "0.4.0"),
        ("cargo-rahti-native 0.4.0\n", "0.4.9"),
        ("cargo-rahti-native 0.4.9\r\n", "0.4.0"),
        ("cargo-rahti-native 1.2.0\n", "1.7.3"),
    ] {
        assert_eq!(mismatch(says, ours), None, "{says} beside {ours}");
    }
}

#[test]
fn a_helper_that_does_not_say_its_version_is_refused() {
    for says in [
        "",
        "cargo-rahti-native",
        "cargo-rahti-native next",
        "other 0.4.0",
    ] {
        let refusal = mismatch(says, "0.4.0").unwrap_or_else(|| panic!("{says:?} was accepted"));
        assert!(refusal.contains("did not say its version"), "{refusal}");
    }
}

/// A program standing in for the helper: it says it is `version`, and leaves
/// a file named `ran` beside itself when a command reaches it.
fn stand_in(name: &str, version: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rahti-native-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("helper.rs");
    std::fs::write(
        &source,
        format!(
            r#"fn main() {{
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {{
        println!("{HELPER} {version}");
        return;
    }}
    let ran = std::env::current_exe().unwrap().with_file_name("ran");
    std::fs::write(ran, args.join(" ")).unwrap();
    std::process::exit(if args.contains(&"fail".to_string()) {{ 3 }} else {{ 0 }});
}}"#
        ),
    )
    .unwrap();
    let program = dir.join(format!("{HELPER}{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg(&source)
        .arg("-o")
        .arg(&program)
        .output()
        .expect("rustc runs");
    assert!(built.status.success(), "{built:?}");
    program
}

#[test]
fn a_refused_helper_is_never_given_the_command() {
    // `init` rewrites files, so a refusal that came after it would be late.
    let old = stand_in("old", "0.3.12");
    let refusal = forward(&old, "0.4.0", &["init"]).unwrap_err();
    assert!(refusal.contains("0.3.12"), "{refusal}");
    assert!(!old.with_file_name("ran").exists(), "the old helper ran");

    let current = stand_in("current", "0.4.2");
    assert_eq!(forward(&current, "0.4.0", &["init", "--force"]), Ok(true));
    assert_eq!(
        std::fs::read_to_string(current.with_file_name("ran")).unwrap(),
        "native init --force"
    );
    assert_eq!(forward(&current, "0.4.0", &["fail"]), Ok(false));

    let refusal = forward(&current.with_file_name("absent"), "0.4.0", &["init"]).unwrap_err();
    assert_eq!(refusal, missing());
    for helper in [old, current] {
        let _ = std::fs::remove_dir_all(helper.parent().unwrap());
    }
}

use super::*;
use crate::templates as t;

const WRAPPER: &str = r###"
#[component]
pub fn DateInput(name: &str, bindings: Bindings) -> Html {
    html! {
        <span class="date-input">
            <input type="date" name=@{name} @{..bindings} onclick={toggle(event)} />
            <script>r##"
                function toggle(event) {}
            "##</script>
        </span>
    }
}
"###;

#[test]
fn a_spread_of_bindings_beside_a_script_is_found_at_its_line() {
    assert_eq!(spreads_bindings_beside_a_script(WRAPPER), [6]);
    // Under the name the component gave the parameter.
    let renamed = WRAPPER.replace("bindings", "caller");
    assert_eq!(spreads_bindings_beside_a_script(&renamed), [6]);
    // A block with no script renders in its caller's scope: nothing changed.
    let plain = "pub fn Field(bindings: Bindings) -> Html { html! { <input @{..bindings} /> } }";
    assert!(spreads_bindings_beside_a_script(plain).is_empty());
    // An attribute set is data, not a caller's bindings.
    let attrs = "fn F(attrs: Attrs) { <input @{..attrs} /> <script>r##\"\"##</script> }";
    assert!(spreads_bindings_beside_a_script(attrs).is_empty());
}

#[test]
fn the_style_alias_and_the_spread_attribute_are_found_at_their_lines() {
    let markup = "<p
    pp-style={css}
    style={css}
    pp-spread={...rest}
    {...rest}
/>";
    assert_eq!(writes_pp_style(markup), [2]);
    assert_eq!(writes_pp_spread(markup), [4]);
    // A set of attributes built in Rust names it too.
    assert_eq!(writes_pp_style("Attrs::new().set(\"pp-style\", css)"), [1]);
}

#[test]
fn a_test_that_replaces_animation_frames_is_found() {
    assert_eq!(
        replaces_animation_frames("a\nwindow.requestAnimationFrame = () => 0;\n"),
        [2]
    );
    assert!(replaces_animation_frames("requestAnimationFrame(tick);").is_empty());
    assert!(replaces_animation_frames("if (requestAnimationFrame === undefined) {}").is_empty());
}

#[test]
fn a_project_crosses_the_releases_after_its_own_and_up_to_this_one() {
    let versions = |from: &str, to: &str| -> Vec<&str> {
        crossed(from, to)
            .iter()
            .map(|change| change.version)
            .collect()
    };
    assert!(versions("0.0.107", "0.0.107").is_empty());
    assert_eq!(versions("0.0.106", "0.0.107"), ["0.0.107"]);
    assert!(versions("0.0.105", "0.0.108").contains(&"0.0.107"));
    assert!(versions("0.0.105", "0.0.108").contains(&"0.0.108"));
    assert!(versions("0.0.108", "0.0.108").is_empty());
    // `0.0.99` is earlier than `0.0.107`: versions compare as numbers.
    assert!(versions("0.0.99", "0.0.107").contains(&"0.0.107"));
    // A project that records no version is told everything.
    assert_eq!(
        versions("an unknown version", "0.0.109").len(),
        BREAKING.len()
    );
    assert_eq!(versions("0.0.108", "0.0.109"), ["0.0.109", "0.0.109"]);
}

/// The report names the file and line, what to write, and where to read.
#[test]
fn an_upgrade_names_each_file_that_uses_a_changed_construct() {
    let root = std::env::temp_dir().join(format!("rahti-changes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::write(root.join("src/components/date_input.rs"), WRAPPER).unwrap();
    fs::write(root.join("src/components/plain.rs"), "fn x() {}").unwrap();

    let said = report(&root, "0.0.105", "0.0.107");
    assert!(
        said.contains("Changes to act on since cargo-rahti 0.0.105:"),
        "{said}"
    );
    assert!(
        said.contains("  0.0.107  A `{…}` binding spread with `@{..bindings}`"),
        "{said}"
    );
    assert!(
        said.contains("    Used in: src/components/date_input.rs:6\n"),
        "{said}"
    );
    assert!(
        said.contains(
            "    Read: \"Passing everything to the input\" in \
             docs/conventions/rendering-and-components.md"
        ),
        "{said}"
    );
    assert!(said.contains("docs/conventions/stability.md"), "{said}");
    assert!(!said.contains("changelog"), "{said}");
    assert!(!said.contains("0.0.108"), "{said}");

    // A change the project does not use still says so, and one that is not
    // in source names no file.
    fs::remove_file(root.join("src/components/date_input.rs")).unwrap();
    let said = report(&root, "0.0.105", "0.0.108");
    assert!(
        said.contains("    Used in: no file of this project.\n"),
        "{said}"
    );
    assert!(said.contains("`cargo rahti status` exits 1"), "{said}");

    assert_eq!(report(&root, "0.0.108", "0.0.108"), "");
    let _ = fs::remove_dir_all(root);
}

fn shipped(document: &str) -> &'static str {
    t::CORE_DOCS
        .iter()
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

#[test]
fn changes_are_listed_newest_first() {
    let versions: Vec<_> = BREAKING
        .iter()
        .map(|change| parse(change.version))
        .collect();
    assert!(versions.iter().all(Option::is_some));
    assert!(versions.windows(2).all(|pair| pair[0] >= pair[1]));
}

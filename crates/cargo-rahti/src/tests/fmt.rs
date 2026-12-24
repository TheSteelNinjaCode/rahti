use super::*;

#[test]
fn formatted_fixture_renders_the_same_html() {
    // These two macro bodies are also the formatter's input and exact expected
    // output below, so the real macro verifies the source transformation.
    let before = rahti::html! { <main><p>"Hello "{count}"!"</p><input disabled=@{false} aria-hidden=@{false} /><div class="a" @{..rahti::Attrs::new().set("class", "b")} class="c"></div></main> };
    let after = rahti::html! {
        <main>
            <p>"Hello "{count}"!"</p>
            <input disabled=@{false} aria-hidden=@{false} />
            <div class="a" @{..rahti::Attrs::new().set("class", "b")} class="c"></div>
        </main>
    };
    assert_eq!(before.as_str(), after.as_str());
    let source = include_str!("fmt.rs").replace("\r\n", "\n");
    let first = source.find("let before = rahti::html!").unwrap();
    let end = source[first..].find(";\n    let after").unwrap() + first;
    let original = &source[first..end];
    let expected_start = source[end..].find("let after = ").unwrap() + end;
    let expected_end = source[expected_start..].find(";\n    assert_eq!").unwrap() + expected_start;
    let expected = source[expected_start..expected_end].replace("let after", "let before");
    // Include the four-space containing-function indentation.
    assert_eq!(
        formatted(&format!("    {original}")),
        format!("    {expected}")
    );
}

/// A client spread stands where an attribute name does and is kept as
/// written.
#[test]
fn a_client_spread_is_formatted_as_an_attribute() {
    let source = "fn page() -> Html {
    html! { <div><span class=\"chip\" {...rest}>\"x\"</span></div> }
}
";
    let out = formatted(source);
    assert!(
        out.contains("<span class=\"chip\" {...rest}>\"x\"</span>"),
        "{out}"
    );
    assert_eq!(formatted(&out), out);
}

/// A file is reported as it would be typed, never as Windows' verbatim
/// canonical form.
#[test]
fn a_reported_path_has_no_verbatim_prefix() {
    assert_eq!(without_verbatim(r"\\?\C:\app\src\a.rs"), r"C:\app\src\a.rs");
    assert_eq!(
        without_verbatim(r"\\?\UNC\server\share\a.rs"),
        r"\\server\share\a.rs"
    );
    assert_eq!(without_verbatim("src/a.rs"), "src/a.rs");

    let here = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
    let file = here.join("src").join("main.rs");
    assert_eq!(
        shown(&file),
        Path::new("src").join("main.rs").display().to_string()
    );
}

fn formatted(source: &str) -> String {
    format_source(source).unwrap()
}

#[test]
fn nesting_and_mixed_children_are_readable_and_stable() {
    let source = "fn page() { html! { <main><div class=\"card\"><span>\"↟\"</span><div><small>\"ADVENTURE\"</small><strong>{stats.levelName}</strong></div></div><p>\"Score \"{score}\"!\"</p></main> }; }";
    let out = formatted(source);
    assert!(
        out.contains(
            "        <div class=\"card\">\n            <span>\"↟\"</span>\n            <div>"
        ),
        "{out}"
    );
    assert!(out.contains("<p>\"Score \"{score}\"!\"</p>"));
    assert_eq!(formatted(&out), out);
    assert!(out.starts_with("fn page() { html! {"));
    assert!(out.ends_with("}; }"));
}

#[test]
fn expressions_strings_raw_bodies_and_attribute_order_survive() {
    let source = r####"fn page() { html! { <main><button class="a" @{..attrs} class="b" onclick={save({nested: "<tag>", value: 2})} hidden={stats.shield > 0 || stats.mode !== "playing"}>@{value({ 1 })}</button><script>r###"
    const x = `line one
        line two`;
    const data = @{data}; // comment
    const literal = '@@{x}';
"###</script><style>r##".x { color: "#fff"; }"##</style></main> }; }"####;
    let out = formatted(source);
    for preserved in [
        r#"onclick={save({nested: "<tag>", value: 2})}"#,
        r#"hidden={stats.shield > 0 || stats.mode !== "playing"}"#,
        "@{value({ 1 })}",
    ] {
        assert!(out.contains(preserved), "{out}");
    }
    for tag in ["script", "style"] {
        let body = source
            .split(&format!("<{tag}>"))
            .nth(1)
            .unwrap()
            .split(&format!("</{tag}>"))
            .next()
            .unwrap();
        assert!(out.contains(body));
    }
    assert!(out.find("class=\"a\"").unwrap() < out.find("@{..attrs}").unwrap());
    assert!(out.find("@{..attrs}").unwrap() < out.find("class=\"b\"").unwrap());
    assert_eq!(formatted(&out), out);
}

#[test]
fn comments_fragments_components_doctypes_and_namespaces_survive() {
    let source = r##"fn f() { html! { <><Card title=@{name}>@{children}</Card>// sibling
<svg xml:space="preserve"><use xlink:href="#icon" /></svg>/* end */</> }; html! { <!DOCTYPE html><html><body>"Hi"</body></html> }; }"##;
    let out = formatted(source);
    assert!(out.contains("// sibling\n"));
    assert!(out.contains("/* end */"));
    assert!(out.contains("<Card title=@{name}>"));
    assert!(out.contains("<!DOCTYPE html>"));
    assert!(out.contains("xlink:href=\"#icon\""));
    assert_eq!(formatted(&out), out);
}

#[test]
fn bare_text_and_opening_tag_comments_are_left_intact() {
    let source = "fn f() { html! { <p>Hello <b>world</b> !</p> }; }";
    assert_eq!(formatted(source), source);
    let numeric = "fn f() { html! { <p>123 <b>world</b></p> }; }";
    assert_eq!(formatted(numeric), numeric);
    let mixed = "fn f() { html! { <p>\"Hello\" 123 <b>world</b></p> }; }";
    assert_eq!(formatted(mixed), mixed);
    let source = "fn f() { html! { <p /* keep */ class=\"x\">\"Hi\"</p> }; }";
    assert!(formatted(source).contains("<p /* keep */ class=\"x\">\"Hi\"</p>"));
}

#[test]
fn macro_rules_templates_are_left_intact() {
    let source = "macro_rules! plain { ($el:ident, $label:literal) => { fn f() -> Html { html! { <$el class=\"x\" title=$label>@{children}</$el> } } }; }";
    assert_eq!(formatted(source), source);
    let text = "macro_rules! t { ($text:literal) => { html! { <p>$text</p> } }; }";
    assert_eq!(formatted(text), text);
    // Ordinary blocks in the same file are still formatted.
    let mixed = "macro_rules! t { ($el:ident) => { html! { <$el></$el> } }; } fn f() { html! { <main><p>\"Hi\"</p></main> }; }";
    let out = formatted(mixed);
    assert!(out.contains("html! { <$el></$el> }"));
    assert!(out.contains("    <p>\"Hi\"</p>"));
}

#[test]
fn authored_workspace_sources_keep_tokens_and_are_idempotent() {
    fn fingerprint(stream: TokenStream, output: &mut Vec<String>) {
        for token in stream {
            match token {
                TokenTree::Group(g) => {
                    output.push(format!("open {:?}", g.delimiter()));
                    fingerprint(g.stream(), output);
                    output.push(format!("close {:?}", g.delimiter()));
                }
                // Tag punctuation can become separated when markup wraps,
                // while the punctuation characters themselves remain identical.
                TokenTree::Punct(p) => output.push(p.as_char().to_string()),
                other => output.push(other.to_string()),
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src");
    if !root.is_dir() {
        return;
    }
    let mut files = BTreeSet::new();
    collect(&root, &mut files).unwrap();
    // Published packages do not include the workspace demonstration sources.
    // The fixture tests above remain self-contained in the published crate.
    for path in files {
        let source = fs::read_to_string(&path).unwrap();
        let out = formatted(&source);
        assert_eq!(formatted(&out), out, "{}", path.display());
        let original_tokens: TokenStream = source.parse().unwrap();
        let formatted_tokens: TokenStream = out.parse().unwrap();
        let mut original = Vec::new();
        let mut actual = Vec::new();
        fingerprint(original_tokens, &mut original);
        fingerprint(formatted_tokens, &mut actual);
        assert_eq!(original, actual, "{}", path.display());
    }
}

#[test]
fn comments_and_strings_that_mention_macros_are_not_formatted() {
    let source = "// html! { <p></p> }\nconst X: &str = r#\"html! { <p></p> }\"#;";
    assert_eq!(formatted(source), source);
}

#[test]
fn crlf_unicode_and_existing_multiline_expressions_survive() {
    let source = "// 🌳\r\nfn f() { html! { <p title={one +\r\n two}>\"á\"</p> }; }\r\n";
    let out = formatted(source);
    assert!(out.contains("{one +\r\n two}"));
    assert!(!out.replace("\r\n", "").contains('\n'));
    assert_eq!(formatted(&out), out);
}

#[test]
fn long_tags_wrap_attributes_without_wrapping_bindings() {
    let out = formatted(
        r#"fn f() { html! { <button class="long-class-name-with-many-characters" onclick={save()} disabled={stats.shield > 0 || stats.mode !== "playing"}>"Go"</button> }; }"#,
    );
    assert!(out.contains("<button\n        class="), "{out}");
    assert!(out.contains("disabled={stats.shield > 0 || stats.mode !== \"playing\"}\n"));
    assert_eq!(formatted(&out), out);
}

#[test]
fn malformed_markup_and_rust_are_reported() {
    assert!(format_source("fn f() { html! { <div></span> }; }").is_err());
    assert!(format_source("fn f() { html! { <div> }; }").is_err());
    assert!(format_source("fn f() {").is_err());
}

#[test]
fn check_is_read_only_and_generated_files_are_excluded() {
    let root = std::env::temp_dir().join(format!("rahti-fmt-{}", std::process::id()));
    fs::create_dir_all(root.join("components")).unwrap();
    let source = "fn f() { html! { <main><p>\"Hi\"</p></main> }; }";
    let page = root.join("page.rs");
    fs::write(&page, source).unwrap();
    fs::write(root.join("routes.rs"), source).unwrap();
    fs::write(root.join("components/mod.rs"), source).unwrap();
    assert!(run(&["--check", root.to_str().unwrap()]).is_err());
    assert_eq!(fs::read_to_string(&page).unwrap(), source);
    run(&[root.to_str().unwrap()]).unwrap();
    run(&["--check", root.to_str().unwrap()]).unwrap();
    assert_eq!(fs::read_to_string(root.join("routes.rs")).unwrap(), source);
    assert_eq!(
        fs::read_to_string(root.join("components/mod.rs")).unwrap(),
        source
    );
    fs::write(&page, source).unwrap();
    let malformed = root.join("invalid.rs");
    fs::write(&malformed, "fn f() { html! { <p></div> }; }").unwrap();
    assert!(run(&[root.to_str().unwrap()]).is_err());
    assert_eq!(fs::read_to_string(&page).unwrap(), source);
    fs::remove_file(malformed).unwrap();
    // Remove only the files this test created, without recursive deletion.
    for path in [
        &page,
        &root.join("routes.rs"),
        &root.join("components/mod.rs"),
    ] {
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(root.join("components")).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn scaffold_teaches_the_formatting_commands_and_preservation_rules() {
    let guide = crate::templates::rules_md("example", false, false, false);
    for rule in [
        "cargo rahti fmt",
        "cargo rahti fmt --check",
        "script/style raw strings",
        "configuration-and-tooling.md",
    ] {
        assert!(guide.contains(rule));
    }
}

/// rustfmt is handed files, not a package, when paths are named, so it is
/// told the edition the manifest names.
#[test]
fn the_edition_is_read_from_the_manifest() {
    assert_eq!(
        edition("[package]\nname = \"app\"\nedition = \"2024\"\n"),
        "2024"
    );
    assert_eq!(edition("[workspace.package]\nedition=\"2018\""), "2018");
    assert_eq!(edition("[package]\nedition.workspace = true\n"), "2021");
    assert_eq!(edition(""), "2021");
}

/// One command formats Rust and markup: an unformatted function around a
/// formatted template is reported by `--check` and written without it.
#[test]
fn rust_and_markup_are_formatted_by_one_command() {
    let root = std::env::temp_dir().join(format!("rahti-fmt-both-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let page = root.join("page.rs");
    let source = "fn   f( )  {\n    html! {\n        <main><p>\"Hi\"</p></main>\n    };\n}\n";
    fs::write(&page, source).unwrap();
    assert!(run(&["--check", root.to_str().unwrap()]).is_err());
    assert_eq!(fs::read_to_string(&page).unwrap(), source);
    run(&[root.to_str().unwrap()]).unwrap();
    let written = fs::read_to_string(&page).unwrap();
    assert!(written.starts_with("fn f() {\n"), "{written}");
    assert!(written.contains("<main>\n"), "{written}");
    run(&["--check", root.to_str().unwrap()]).unwrap();
    fs::remove_file(&page).unwrap();
    fs::remove_dir(&root).unwrap();
}

/// A template the markup formatter spreads over several lines is Rust that
/// rustfmt then lays out differently, which moves the template again. One
/// run ends where neither formatter has anything left to change.
#[test]
fn one_run_reaches_the_layout_a_second_run_keeps() {
    let root = std::env::temp_dir().join(format!("rahti-fmt-settle-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let page = root.join("page.rs");
    let source = "\
fn list(items: &[String]) -> Html {
    let rows = Html::concat(items.iter().map(|item| html! { <li>@{item}</li> }));
    let state = if items.is_empty() { html! { <p>\"None\"</p> } } else { html! { <p>\"Some\"</p> } };
    html! { <ul>@{rows}@{state}</ul> }
}
";
    fs::write(&page, source).unwrap();
    // Each formatter alone leaves work for the other, in either order.
    let markup_only = format_source(source).unwrap();
    assert_ne!(markup_only, source);
    assert!(run(&["--check", root.to_str().unwrap()]).is_err());

    run(&[root.to_str().unwrap()]).unwrap();
    let once = fs::read_to_string(&page).unwrap();
    // rustfmt wrapped the closure's body in a block once the template in it
    // took several lines, and the markup followed it in.
    assert!(
        once.contains(
            ".map(|item| {\n        html! {\n            <li>@{item}</li>\n        }\n    })"
        ),
        "{once}"
    );
    assert_eq!(format_source(&once).unwrap(), once, "markup is settled");
    run(&["--check", root.to_str().unwrap()]).unwrap();

    run(&[root.to_str().unwrap()]).unwrap();
    assert_eq!(
        fs::read_to_string(&page).unwrap(),
        once,
        "a second run changed the file"
    );
    fs::remove_file(&page).unwrap();
    fs::remove_dir(&root).unwrap();
}

#[test]
fn a_route_table_that_names_a_deleted_page_is_found() {
    let root = std::env::temp_dir().join(format!("rahti-fmt-routes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/app/kept")).unwrap();
    fs::write(root.join("src/app/kept/page.rs"), "").unwrap();
    fs::write(
        root.join("src/routes.rs"),
        "#[path = \"app/kept/page.rs\"]\nmod p_kept;\n    #[path = \"app/gone/page.rs\"]\n    mod p_gone;\n",
    )
    .unwrap();

    assert_eq!(missing_routes(&root), ["app/gone/page.rs"]);
    assert!(missing_routes(&root.join("no-project")).is_empty());
    let _ = fs::remove_dir_all(&root);
}

/// A project that was just created declares a route table no build has written.
#[test]
fn a_project_that_was_never_built_is_known_by_its_missing_route_table() {
    let root = std::env::temp_dir().join(format!("rahti-fmt-unbuilt-{}", std::process::id()));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "mod components;\npub mod routes;\n",
    )
    .unwrap();
    // The declaration alone could be any crate's.
    assert!(!no_route_table(&root));
    fs::write(root.join("rahti.config.json"), "{}").unwrap();
    assert!(no_route_table(&root));
    fs::write(root.join("src/routes.rs"), "").unwrap();
    assert!(!no_route_table(&root));
    fs::remove_dir_all(&root).unwrap();
}

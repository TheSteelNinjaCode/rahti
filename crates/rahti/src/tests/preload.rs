use super::*;

fn paths(source: &str) -> Vec<String> {
    static_imports(source)
        .into_iter()
        .map(|import| import.path)
        .collect()
}

#[test]
fn static_imports_are_read_in_order_without_repeats() {
    let source = r#"
        import "./pp-reactive-v2.min.js";
        // import "/js/commented-out.js";
        /* import "/js/also-commented.js"; */
        import "../_rahti/client.js";
        import { twMerge } from './tailwind-merge.mjs';
        import {
            first,
            second,
        } from "/js/multi-line.js";
        import * as everything from "/js/namespace.js";
        import "/js/pp-reactive-v2.min.js";
    "#;

    assert_eq!(
        paths(source),
        [
            "/js/pp-reactive-v2.min.js",
            "/_rahti/client.js",
            "/js/tailwind-merge.mjs",
            "/js/multi-line.js",
            "/js/namespace.js",
        ]
    );
}

/// What the application's module imports joins the entry's own imports,
/// once each and within the budget.
#[test]
fn the_applications_module_adds_its_imports_to_the_entrys() {
    let mut imports = static_imports(r#"import "./pp-reactive-v2.min.js"; import "./app.js";"#);
    join(
        &mut imports,
        static_imports(r#"import "./format.js"; import "./pp-reactive-v2.min.js";"#),
    );
    let paths: Vec<&str> = imports.iter().map(|import| import.path.as_str()).collect();
    assert_eq!(
        paths,
        ["/js/pp-reactive-v2.min.js", "/js/app.js", "/js/format.js"]
    );
    assert!(imports.iter().all(|import| import.relative));

    let many = (0..MAX_LINKS + 4)
        .map(|index| format!("import \"/js/m{index}.js\";"))
        .collect::<String>();
    join(&mut imports, static_imports(&many));
    assert_eq!(imports.len(), MAX_LINKS);
}

#[test]
fn only_same_origin_static_imports_are_preloaded() {
    let source = r#"
        import "bare-specifier";
        import "https://cdn.example/module.js";
        import "//cdn.example/protocol-relative.js";
        import "../../above-the-root.js";
        const lazy = () => import("/js/dynamic.js");
        const meta = import.meta.url;
        const text = "import '/js/inside-a-string.js'";
        const important = "/js/not-an-import.js";
        export { text, important };
        import "/js/kept.js";
    "#;

    assert_eq!(paths(source), ["/js/kept.js"]);
}

#[test]
fn a_relative_specifier_resolves_against_the_entry() {
    let relative = |path: &str| {
        Some(Import {
            path: path.to_string(),
            relative: true,
        })
    };

    assert_eq!(resolve("./runtime.js"), relative("/js/runtime.js"));
    assert_eq!(
        resolve("./office/store.js"),
        relative("/js/office/store.js")
    );
    assert_eq!(
        resolve("../_rahti/client.js"),
        relative("/_rahti/client.js")
    );
    assert_eq!(resolve("../../escaped.js"), None);
    assert_eq!(resolve("bare"), None);
    assert_eq!(
        resolve("/js/absolute.js"),
        Some(Import {
            path: "/js/absolute.js".to_string(),
            relative: false,
        })
    );
}

#[test]
fn an_entry_cannot_preload_without_bound() {
    let source = (0..40)
        .map(|index| format!("import \"/js/module-{index}.js\";\n"))
        .collect::<String>();

    assert_eq!(static_imports(&source).len(), MAX_LINKS);
}

#[test]
fn links_are_written_as_escaped_modulepreloads() {
    let imports = static_imports("import \"/js/a.js\";\nimport \"/js/b\\\"&.js\";");

    assert_eq!(
        links(&imports[..1], None),
        "<link rel=\"modulepreload\" href=\"/js/a.js\" />"
    );
    assert!(
        links(&static_imports("import '/js/b\"&.js';"), None).contains("/js/b&quot;&amp;.js"),
        "{imports:?}"
    );
}

#[test]
fn a_relative_import_follows_a_versioned_entry_and_an_absolute_one_stays() {
    let imports = static_imports(
        "import \"./runtime.js\";\nimport \"../_rahti/client.js\";\nimport \"/js/absolute.js\";",
    );

    assert_eq!(
        links(&imports, Some("/_rahti/v/abc123")),
        "<link rel=\"modulepreload\" href=\"/_rahti/v/abc123/js/runtime.js\" />\
         <link rel=\"modulepreload\" href=\"/_rahti/v/abc123/_rahti/client.js\" />\
         <link rel=\"modulepreload\" href=\"/js/absolute.js\" />"
    );
    assert_eq!(
        links(&imports, None),
        "<link rel=\"modulepreload\" href=\"/js/runtime.js\" />\
         <link rel=\"modulepreload\" href=\"/_rahti/client.js\" />\
         <link rel=\"modulepreload\" href=\"/js/absolute.js\" />"
    );
}

#[test]
fn a_document_gets_the_links_only_when_it_loads_the_entry() {
    let loads = "<html><head><script type=\"module\" src=\"/js/main.js\"></script></head></html>";
    let versioned = "<html><head><script type=\"module\" \
                     src=\"/_rahti/v/abc123/js/main.js\"></script></head></html>";
    let plain = "<html><head></head><body></body></html>";
    let authored = "<html><head><link rel=\"modulepreload\" href=\"/js/x.js\" />\
                    <script type=\"module\" src=\"/js/main.js\"></script></head></html>";

    assert!(wanted(loads));
    assert!(wanted(versioned));
    assert!(!wanted(plain));
    assert!(!wanted(authored));
}

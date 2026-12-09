use super::*;

fn shapes(source: &str) -> Vec<(String, String)> {
    declared_functions(source)
        .into_iter()
        .map(|function| (function.name, function.shape))
        .collect()
}

/// Spacing, comments and the function's own name are not part of what a
/// function does.
#[test]
fn a_copy_has_the_same_shape_whatever_its_spacing_comments_or_name() {
    let first = declared_functions(
        "function pageOf(rows, at) {\n    // one page of ten\n    return rows.slice((at - 1) * 10, at * 10);\n}",
    );
    let second = declared_functions(
        "/** @param {number} at */\nfunction slicePage(rows, at) { return rows.slice((at - 1) * 10,\n at * 10); /* ten */ }",
    );
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].shape, second[0].shape);
    assert_eq!(first[0].name, "pageOf");
    assert_eq!(second[0].name, "slicePage");
    assert_eq!(first[0].statements, 1);
    assert_eq!(first[0].size, "{returnrows.slice((at-1)*10,at*10);}".len());
}

/// A different parameter list or body is a different function.
#[test]
fn a_different_body_or_parameter_is_a_different_shape() {
    let found = shapes(
        "function a(x) { return x + 1; }\nfunction b(x) { return x + 2; }\nfunction c(y) { return y + 1; }",
    );
    assert_ne!(found[0].1, found[1].1);
    assert_ne!(found[0].1, found[2].1);
}

/// A `const` given an arrow or a function expression is a function too; a
/// nested function, a state and a call are not top-level functions.
#[test]
fn arrows_and_function_expressions_are_read_and_the_rest_is_not() {
    let source = "const [open, setOpen] = pp.state(false);\n\
                  const money = (value) => value.toFixed(2);\n\
                  const number = function (value) { return String(value); };\n\
                  function outer() { function inner() {} return inner; }\n\
                  pp.effect(() => { setOpen(true); }, []);";
    let names: Vec<String> = declared_functions(source)
        .into_iter()
        .map(|function| function.name)
        .collect();
    assert_eq!(names, ["money", "number", "outer"]);
    let found = declared_functions(source);
    assert_eq!(found[0].statements, 1);
    assert_eq!(
        &source[found[1].offset..found[1].offset + 12],
        "const number"
    );
}

/// A body that is not JavaScript has nothing to compare.
#[test]
fn a_script_that_does_not_parse_declares_nothing() {
    assert!(declared_functions("function (").is_empty());
}

/// A body that only passes values on is a relay, and one that computes
/// anything is not.
#[test]
fn a_body_of_plain_calls_is_a_relay() {
    let relay = |source: &str| declared_functions(source)[0].relay;
    assert!(relay(
        "const commit = (next) => { setSelected(next); announce(next); };"
    ));
    assert!(relay("function close() { setOpen(false); }"));
    assert!(relay("const pick = (id) => select(id, \"row\");"));
    assert!(!relay(
        "function pageOf(rows, at) { return rows.slice((at - 1) * 10, at * 10); }"
    ));
    assert!(!relay("const bump = () => { setCount(count + 1); };"));
    assert!(!relay(
        "const send = (text) => sock.current.send({ text });"
    ));
}

/// The relay rule as the documents state it: a bare-named callee, also
/// behind `return` or `await`, and arguments that are names, dotted paths,
/// numbers or plain strings. A dotted callee or a call inside the call
/// computes, so a one-line wrapper around a `window` helper is compared.
#[test]
fn a_relay_calls_bare_names_with_plain_arguments() {
    let relay = |source: &str| declared_functions(source)[0].relay;
    assert!(relay("const close = () => setOpen(false);"));
    assert!(relay(
        "const pick = (id, row) => { select(id, row.id, 2, \"row\"); };"
    ));
    assert!(relay("function load(id) { return fetchRow(id); }"));
    assert!(relay("async function save(id) { await store(id); }"));

    assert!(!relay(
        "const sortBy = (key) => { setSorts(window.tables.next(sorts, key)); };"
    ));
    assert!(!relay(
        "const money = (value) => window.format.money(value);"
    ));
    assert!(!relay("const focus = () => { input.current.focus(); };"));
    assert!(!relay(
        "const stop = (event) => { event.preventDefault(); };"
    ));
    assert!(!relay("const add = (row) => { setRows([...rows, row]); };"));
    assert!(!relay("const patch = (id) => { update({ id }); };"));
    assert!(!relay("const later = (id) => { defer(() => open(id)); };"));
}

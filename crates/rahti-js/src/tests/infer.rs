use crate::{Caught, Param, event_calls, script_shape};

fn params(source: &str) -> Vec<(String, usize, String)> {
    script_shape(source)
        .params
        .into_iter()
        .map(
            |Param {
                 function,
                 index,
                 name,
                 ..
             }| (function, index, name),
        )
        .collect()
}

/// A parameter with no type is found, with where its name is written.
#[test]
fn an_untyped_parameter_is_found_where_it_is_written() {
    let source = "const [n, setN] = pp.state(0);\nasync function add(event, id) {\n}\n";
    let shape = script_shape(source);
    let names: Vec<&str> = shape.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["event", "id"]);
    let event = &shape.params[0];
    assert_eq!(event.function, "add");
    assert_eq!(event.index, 0);
    assert_eq!(&source[event.at..event.at + 5], "event");
    assert_eq!(shape.params[1].index, 1);
}

/// Arrow functions and function expressions are functions a handler calls.
#[test]
fn a_const_function_is_a_function() {
    assert_eq!(
        params("const pick = (event) => {};\nconst drop = async function (e) {};"),
        [
            ("pick".to_string(), 0, "event".to_string()),
            ("drop".to_string(), 0, "e".to_string())
        ]
    );
}

/// What the author typed stays the author's.
#[test]
fn a_typed_parameter_is_left_alone() {
    for source in [
        "/** @param {SubmitEvent} event */\nfunction add(event) {}",
        "/**\n * Adds one.\n * @param {SubmitEvent} event\n */\nasync function add(event) {}",
        "function add(/** @type {SubmitEvent} */ event) {}",
        "/** @type {(event: Event) => void} */\nconst add = (event) => {};",
        "/** @param {Event} event */\nconst add = (event) => {};",
    ] {
        assert_eq!(params(source), [], "{source}");
    }
    // A JSDoc that types another parameter leaves this one untyped.
    assert_eq!(
        params("/** @param {number} id */\nfunction move(event, id) {}"),
        [("move".to_string(), 0, "event".to_string())]
    );
    // `@param {{ id: number }} row` names `row`, not `id`.
    assert_eq!(
        params("/** @param {{ id: number }} row */\nfunction open(row, id) {}"),
        [("open".to_string(), 1, "id".to_string())]
    );
}

/// Only what a handler can call: a nested function is not, and neither is
/// a destructured or defaulted parameter a single name.
#[test]
fn only_top_level_functions_and_plain_names() {
    assert_eq!(
        params("function outer() { function inner(event) {} }\nfunction f({ a }, b = 1) {}"),
        []
    );
    assert_eq!(
        script_shape("function (").params,
        [],
        "a script that does not parse"
    );
}

/// The `catch` of a `try` that calls `pp.rpc` is found; another is not.
#[test]
fn a_catch_around_an_rpc_is_found() {
    let source = "async function save() {\n    try {\n        await pp.rpc(\"save\", {});\n    } catch (failure) {\n        report(failure.message);\n    }\n    try { JSON.parse(text); } catch (error) {}\n}";
    let shape = script_shape(source);
    assert_eq!(shape.caught.len(), 1, "{:?}", shape.caught);
    let Caught { name, param, body } = &shape.caught[0];
    assert_eq!(name, "failure");
    assert_eq!(&source[param.clone()], "failure");
    assert_eq!(&source[*body - 1..*body], "{");
    assert!(
        source[*body..]
            .trim_start()
            .starts_with("report(failure.message)")
    );
}

#[test]
fn a_catch_its_author_typed_or_left_bare_is_not_found() {
    for source in [
        "try { await pp.rpc(\"a\", {}); } catch (/** @type {any} */ e) {}",
        "try { await pp.rpc(\"a\", {}); } catch {}",
        "try { await pp.rpc(\"a\", {}); } catch ({ message }) {}",
    ] {
        assert_eq!(script_shape(source).caught, [], "{source}");
    }
}

/// A handler's calls that hand the event on, by position.
#[test]
fn a_handler_hands_its_event_on() {
    let names = ["event", "e", "$event"];
    assert_eq!(event_calls("add(event)", &names), [("add".to_string(), 0)]);
    assert_eq!(
        event_calls("move(task.id, e)", &names),
        [("move".to_string(), 1)]
    );
    assert_eq!(
        event_calls("if (ok) { pick(event); drop($event) }", &names),
        [("pick".to_string(), 0), ("drop".to_string(), 0)]
    );
    // Not the bare event, or not a plain callee: nothing is known.
    assert_eq!(event_calls("add(event.target.value)", &names), []);
    assert_eq!(event_calls("store.add(event)", &names), []);
    assert_eq!(event_calls("save()", &names), []);
}

/// A `@typedef` just above a function declares a type of its own. The
/// function is still untyped, so its event parameter is still filled in.
#[test]
fn a_typedef_above_a_function_types_nothing() {
    assert_eq!(
        params(
            "/** @typedef {{ onChange?: (value: string) => void }} Props */\nfunction changed(event) {}"
        ),
        [("changed".to_string(), 0, "event".to_string())]
    );
}

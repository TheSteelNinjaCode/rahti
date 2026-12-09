//! Whether an attribute is written, and what a spread does to a tag.

use super::*;

use crate::Html;

/// The attribute a value produces, name and all.
fn write(name: &str, value: &impl Render, boolean: bool) -> String {
    let mut out = String::new();
    attribute(&format!(" {name}"), value, boolean, &mut out);
    out
}

/// The attributes a list produces.
fn list(build: impl FnOnce(&mut AttrList)) -> String {
    let mut list = AttrList::new();
    build(&mut list);
    let mut out = String::new();
    list.write_into(&mut out);
    out
}

// ------------------------------------------------------------------ presence

#[test]
fn an_ordinary_value_is_written() {
    assert_eq!(write("href", &"/users", false), " href=\"/users\"");
    assert_eq!(write("tabindex", &0, false), " tabindex=\"0\"");
    assert_eq!(
        write("class", &String::from("card"), false),
        " class=\"card\""
    );
}

/// `href=""` is a link to the current page, which is not what "no href"
/// means. An absent optional writes nothing at all.
#[test]
fn an_absent_optional_writes_no_attribute() {
    let missing: Option<&str> = None;
    assert_eq!(write("href", &missing, false), "");
}

#[test]
fn a_present_optional_writes_what_is_inside_it() {
    let present: Option<&str> = Some("/users");
    assert_eq!(write("href", &present, false), " href=\"/users\"");
}

/// HTML reads a boolean attribute by whether it is there, so `disabled="false"`
/// disables the control. A `false` on one of these has to disappear.
#[test]
fn a_boolean_attribute_follows_the_flag() {
    assert_eq!(write("disabled", &true, true), " disabled=\"\"");
    assert_eq!(write("disabled", &false, true), "");
}

/// The same `false` on a name HTML does not read that way is a value, and
/// `aria-hidden="false"` says something no absent attribute says.
#[test]
fn a_flag_on_any_other_name_is_an_ordinary_value() {
    assert_eq!(
        write("aria-hidden", &false, false),
        " aria-hidden=\"false\""
    );
    assert_eq!(write("aria-hidden", &true, false), " aria-hidden=\"true\"");
}

/// The two rules compose, so `Option<bool>` behaves like the `bool` in it.
#[test]
fn an_optional_flag_answers_for_what_is_inside_it() {
    assert_eq!(write("disabled", &Some(true), true), " disabled=\"\"");
    assert_eq!(write("disabled", &Some(false), true), "");
    assert_eq!(write("disabled", &None::<bool>, true), "");
}

/// Everything else keeps the answer it always gave, including a type an
/// application implements `Render` for itself.
#[test]
fn anything_else_is_present_by_default() {
    struct Currency(u32);
    impl Render for Currency {
        fn render_into(&self, out: &mut String) {
            out.push_str(&format!("{}.00", self.0));
        }
    }

    assert_eq!(
        write("data-total", &Currency(12), false),
        " data-total=\"12.00\""
    );
    assert_eq!(
        write("data-total", &Currency(12), true),
        " data-total=\"12.00\""
    );
}

#[test]
fn a_value_is_escaped_where_it_is_written() {
    assert_eq!(
        write("title", &"a \" b & c < d", false),
        " title=\"a &quot; b &amp; c &lt; d\""
    );
}

/// Markup that is already trusted passes through, the same as it does in text
/// position.
#[test]
fn trusted_markup_is_not_escaped_again() {
    let value = Html::from_raw("a &amp; b".to_string());
    assert_eq!(write("data-x", &value, false), " data-x=\"a &amp; b\"");
}

// ---------------------------------------------------------------- the list

#[test]
fn the_list_writes_what_it_was_given_in_order() {
    let out = list(|list| {
        list.set("class", "card");
        list.set("id", "a");
    });

    assert_eq!(out, " class=\"card\" id=\"a\"");
}

/// The whole point of building the tag: writing a name twice replaces it,
/// rather than emitting a duplicate for the browser to take the first of.
#[test]
fn a_later_write_replaces_an_earlier_one_in_place() {
    let out = list(|list| {
        list.set("class", "card");
        list.set("id", "a");
        list.set("class", "panel");
    });

    assert_eq!(out, " class=\"panel\" id=\"a\"");
}

#[test]
fn a_value_that_writes_nothing_removes_what_came_before() {
    let out = list(|list| {
        list.set("hidden", "");
        list.value("hidden", &false, true);
    });

    assert_eq!(out, "");
}

#[test]
fn the_list_escapes_what_it_is_given() {
    let out = list(|list| list.set("title", "a \" b"));

    assert_eq!(out, " title=\"a &quot; b\"");
}

/// A value rendered through `Render` escapes itself, and must not be escaped
/// a second time on the way into the list.
#[test]
fn a_rendered_value_is_escaped_exactly_once() {
    let out = list(|list| list.value("title", &"a & b", false));

    assert_eq!(out, " title=\"a &amp; b\"");
}

// -------------------------------------------------------------------- spread

#[test]
fn a_spread_folds_its_attributes_in_where_it_was_written() {
    let out = list(|list| {
        list.set("class", "card");
        list.spread(&Attrs::new().set("id", "a").set("class", "panel"));
    });

    assert_eq!(out, " class=\"panel\" id=\"a\"");
}

/// Written before the attributes, a spread is a set of defaults; after them,
/// it overrides. Same rule, read in the order it is written — which is what
/// `{...props}` does in JSX.
#[test]
fn where_a_spread_sits_decides_whether_it_wins() {
    let defaults = list(|list| {
        list.spread(&Attrs::new().set("class", "spread"));
        list.set("class", "written");
    });
    assert_eq!(defaults, " class=\"written\"");

    let overrides = list(|list| {
        list.set("class", "written");
        list.spread(&Attrs::new().set("class", "spread"));
    });
    assert_eq!(overrides, " class=\"spread\"");
}

/// The one thing no attribute value can express: taking an attribute away.
#[test]
fn a_spread_can_remove_an_attribute() {
    let out = list(|list| {
        list.set("class", "card");
        list.set("stroke-width", "2");
        list.spread(&Attrs::new().unset("stroke-width"));
    });

    assert_eq!(out, " class=\"card\"");
}

#[test]
fn a_spread_reads_pairs_from_the_usual_shapes() {
    assert_eq!(
        list(|list| list.spread(&[("a", "1"), ("b", "2")])),
        " a=\"1\" b=\"2\""
    );
    assert_eq!(
        list(|list| list.spread(&vec![("a".to_string(), "1".to_string())])),
        " a=\"1\""
    );
    assert_eq!(
        list(|list| list.spread(&[("a", "1")][..].to_vec())),
        " a=\"1\""
    );
}

/// A spread that is sometimes nothing is an `Option`, rather than a branch
/// around the whole tag.
#[test]
fn an_optional_spread_writes_nothing_when_absent() {
    let nothing: Option<Attrs> = None;
    assert_eq!(list(|list| list.spread(&nothing)), "");

    let something = Some(Attrs::new().set("id", "a"));
    assert_eq!(list(|list| list.spread(&something)), " id=\"a\"");
}

/// A map has no order of its own, and markup that changes between two runs of
/// the same code is markup nobody can review.
#[test]
fn a_hash_map_spreads_in_a_stable_order() {
    let map: std::collections::HashMap<&str, &str> =
        [("z", "1"), ("a", "2"), ("m", "3")].into_iter().collect();

    assert_eq!(list(|list| list.spread(&map)), " a=\"2\" m=\"3\" z=\"1\"");
}

// ------------------------------------------------------------------ refusals

#[test]
fn an_ordinary_attribute_name_is_accepted() {
    for name in [
        "id",
        "class",
        "stroke-width",
        "aria-label",
        "data-user-id",
        "xlink:href",
        "xml:space",
        "_private",
        "data-x.y",
    ] {
        assert!(is_valid_name(name), "{name} should be a legal name");
    }
}

#[test]
fn a_name_that_could_escape_the_tag_is_refused() {
    for name in [
        "", " id", "id class", "id=\"x\"", "id>", "id/", "1st", "-dash",
    ] {
        assert!(!is_valid_name(name), "{name:?} should not be a legal name");
    }
}

/// A name is written verbatim, so one markup cannot carry is dropped.
/// Development says so; production serves the page without it.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "not an attribute name")]
fn an_illegal_name_is_reported_in_development() {
    let _ = list(|list| list.set("id=\"x\" onload", "boom()"));
}

#[test]
#[cfg(not(debug_assertions))]
fn an_illegal_name_is_dropped_in_release() {
    assert_eq!(list(|list| list.set("id=\"x\" onload", "boom()")), "");
}

/// The client runtime binds this name, and `html!` has already written the
/// block's own. A spread does not get to rename a component.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "pp-component")]
fn a_spread_cannot_write_the_component_name() {
    let _ = list(|list| list.spread(&Attrs::new().set("pp-component", "elsewhere")));
}

/// Written on the tag it is honoured, which is the documented way to pin a
/// block's name — and the refusal above is about where the name came from,
/// not about the name.
#[test]
fn the_component_name_written_on_the_tag_is_kept() {
    assert_eq!(
        list(|list| list.set("pp-component", "pinned")),
        " pp-component=\"pinned\""
    );
}

/// The flag comes back down after a spread, so an attribute written after one
/// is not still treated as part of it.
#[test]
fn the_tag_is_the_tag_again_once_a_spread_is_folded_in() {
    assert_eq!(
        list(|list| {
            list.spread(&Attrs::new().set("id", "a"));
            list.set("pp-component", "pinned");
        }),
        " id=\"a\" pp-component=\"pinned\""
    );
}

// -------------------------------------------------------------------- attrs

#[test]
fn set_replaces_and_unset_removes() {
    let attrs = Attrs::new().set("id", "a").set("id", "b").unset("class");

    assert_eq!(list(|list| list.set("class", "card")), " class=\"card\"");
    assert_eq!(
        list(|list| {
            list.set("class", "card");
            list.spread(&attrs);
        }),
        " id=\"b\""
    );
}

#[test]
fn a_set_can_be_built_from_an_array_or_an_iterator() {
    let from_array = Attrs::from([("id", "avatar"), ("data-user", "42")]);
    assert_eq!(
        list(|list| list.spread(&from_array)),
        " id=\"avatar\" data-user=\"42\""
    );

    let collected: Attrs = (1..=2)
        .map(|n| (format!("data-{n}"), n.to_string()))
        .collect();
    assert_eq!(
        list(|list| list.spread(&collected)),
        " data-1=\"1\" data-2=\"2\""
    );
}

/// A set is usually built and spread, but a component that merges a caller's
/// attributes into its own has to read what the caller named first.
#[test]
fn a_set_can_be_read_back() {
    let attrs = Attrs::new()
        .set("id", "a")
        .unset("class")
        .set("role", "img");

    assert_eq!(attrs.names().collect::<Vec<_>>(), ["id", "class", "role"]);
    assert_eq!(
        attrs.iter().collect::<Vec<_>>(),
        [("id", Some("a")), ("class", None), ("role", Some("img"))]
    );
    assert_eq!((&attrs).into_iter().count(), 3);
}

/// Three answers, not two: not named at all, named as a removal, or named
/// with a value.
#[test]
fn get_tells_a_removal_apart_from_an_absence() {
    let attrs = Attrs::new().set("id", "a").unset("class");

    assert_eq!(attrs.get("id"), Some(Some("a")));
    assert_eq!(attrs.get("class"), Some(None));
    assert_eq!(attrs.get("title"), None);
}

#[test]
fn an_empty_set_is_empty() {
    let attrs = Attrs::new();

    assert!(attrs.is_empty());
    assert_eq!(attrs.len(), 0);
    assert_eq!(attrs, Attrs::default());
    assert_eq!(list(|list| list.spread(&attrs)), "");
}

// -------------------------------------------------------- root event owner

/// On a root that handles its own events, a spread that brings a caller's
/// handler is refused: one element has one event owner, and the root's run
/// in its own block's scope.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "one event owner")]
fn a_spread_cannot_bring_a_handler_onto_a_root_that_owns_its_events() {
    let _ = list(|list| {
        list.own_events();
        list.set_source("onsubmit", "{save(event)}");
        list.spread(&Bindings::__from_html(&[("onclick", "pick()")]));
    });
}

#[test]
#[cfg(not(debug_assertions))]
fn a_spread_handler_is_dropped_on_an_owning_root_in_release() {
    let out = list(|list| {
        list.own_events();
        list.spread(&Bindings::__from_html(&[("onclick", "pick()")]));
    });
    assert_eq!(out, "");
}

/// Everything else a spread carries still lands — a class, an id, and a
/// kebab-case callback prop, which is not a native event.
#[test]
fn an_owning_root_still_takes_the_rest_of_a_spread() {
    let out = list(|list| {
        list.own_events();
        list.set_source("onsubmit", "{save(event)}");
        list.spread(&Attrs::new().set("class", "wide"));
        list.spread(&Bindings::__from_html(&[("on-select", "pick")]));
    });
    assert_eq!(
        out,
        " pp-onsubmit=\"{save(event)}\" class=\"wide\" on-select=\"{pick}\""
    );
}

/// Without the mark a spread's handler is written as always — carrying a
/// caller's `onclick` onto a root is the documented use of `bindings`.
#[test]
fn a_spread_handler_is_kept_on_a_root_that_does_not_own_its_events() {
    assert_eq!(
        list(|list| list.spread(&Bindings::__from_html(&[("onclick", "pick()")]))),
        " pp-onclick=\"{pick()}\""
    );
}

/// A root keeps its own `pp-ref` beside the one its caller forwards: both
/// names are written, and each is bound in the scope that has it. Data is
/// never a ref, and replaces as any attribute does.
#[test]
fn a_root_keeps_its_own_ref_beside_the_one_a_spread_brings() {
    let own_first = list(|list| {
        list.set_source("pp-ref", "{own}");
        list.spread(&Bindings::__from_html(&[("pp-ref", "box")]));
    });
    assert_eq!(own_first, " pp-ref=\"{own}{box}\"");

    let same = list(|list| {
        list.set_source("pp-ref", "{own}");
        list.spread(&Bindings::__from_html(&[("pp-ref", "own")]));
    });
    assert_eq!(same, " pp-ref=\"{own}\"");

    let data = list(|list| {
        list.set_source("pp-ref", "{own}");
        list.spread(&Attrs::new().set("pp-ref", "{other}"));
    });
    assert_eq!(data, " pp-ref=\"&#123;other&#125;\"");
}

// ------------------------------------------------------------ braces

/// A spread's values are data, like every `@{…}` value: their braces are
/// written as references, so a stored `{…}` cannot open a client expression.
#[test]
fn a_spread_value_cannot_open_a_client_expression() {
    let out = list(|list| {
        list.spread(&Attrs::new().set("title", "{steal()}"));
        list.spread(&[("data-note", "{x}")]);
    });
    assert_eq!(
        out,
        " title=\"&#123;steal()&#125;\" data-note=\"&#123;x&#125;\""
    );
}

/// `Bindings` is the source a component tag wrote, which only `html!` builds,
/// so its braces stay live while its quotes are still escaped.
#[test]
fn bindings_keep_their_source() {
    let bindings = Bindings::__from_html(&[("onclick", "pick({ id: 1 })"), ("title", "\"x\"")]);
    assert_eq!(
        list(|list| list.spread(&bindings)),
        " pp-onclick=\"{pick({ id: 1 })}\" title=\"{&quot;x&quot;}\""
    );
    assert_eq!(bindings.iter().count(), 2);
    assert!(Bindings::default().is_empty());
}

/// A handler goes back as JavaScript and every other binding as an
/// expression in braces — the forms an element writes. A value binding
/// without them would be the static text of its own source.
#[test]
fn a_value_binding_is_written_back_in_braces() {
    let bindings = Bindings::__from_html(&[
        ("class", "active ? classes.on : classes.off"),
        ("on-select", "pick"),
        ("onclick", "save()"),
    ]);
    assert_eq!(
        list(|list| list.spread(&bindings)),
        " class=\"{active ? classes.on : classes.off}\" on-select=\"{pick}\" pp-onclick=\"{save()}\""
    );
}

/// A data spread cannot write a native handler: the runtime would run the
/// string as JavaScript. A caller's handler travels as `Bindings`.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "run it as JavaScript")]
fn a_data_spread_cannot_write_a_handler() {
    let _ = list(|list| list.spread(&Attrs::new().set("onclick", "steal()")));
}

#[test]
#[cfg(not(debug_assertions))]
fn a_data_spread_handler_is_dropped_in_release() {
    let out = list(|list| list.spread(&[("onclick", "steal()"), ("id", "a")]));
    assert_eq!(out, " id=\"a\"");
}

/// A value set in Rust is data: its braces are escaped, so no stored value
/// can open a client expression. Client code is written in `html!`, where it
/// is compiled into the page.
#[test]
fn a_set_value_is_data() {
    let attrs = Attrs::new().set("title", "{steal()}");
    assert_eq!(
        list(|list| list.spread(&attrs)),
        " title=\"&#123;steal()&#125;\""
    );
}

/// Whatever names an attribute last decides it: an `unset` after a `set`
/// removes it.
#[test]
fn the_last_word_on_a_name_decides_it() {
    let attrs = Attrs::new().set("title", "a").unset("title");
    assert_eq!(list(|list| list.spread(&attrs)), "");
}

/// `merge` folds a caller's set into a component's own: last-wins in place,
/// and removals remove.
#[test]
fn merge_keeps_order_and_removals() {
    let own = Attrs::new()
        .set("class", "base")
        .set("role", "img")
        .set("id", "a");
    let caller = Attrs::new()
        .set("class", "wide")
        .unset("role")
        .set("data-x", "1");
    let merged = own.merge(&caller);

    assert_eq!(
        merged.iter().collect::<Vec<_>>(),
        [
            ("class", Some("wide")),
            ("role", None),
            ("id", Some("a")),
            ("data-x", Some("1")),
        ]
    );
    assert_eq!(
        list(|list| list.spread(&merged)),
        " class=\"wide\" id=\"a\" data-x=\"1\""
    );
}

/// `only` splits a set by name, keeping order and removals.
#[test]
fn only_keeps_the_named_entries_as_they_were() {
    let attrs = Attrs::new()
        .set("id", "a")
        .set("aria-label", "Close")
        .unset("aria-hidden")
        .set("title", "t");
    let aria = attrs.only(|name| name.starts_with("aria-"));

    assert_eq!(
        aria.iter().collect::<Vec<_>>(),
        [("aria-label", Some("Close")), ("aria-hidden", None)]
    );
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "compiler-owned event metadata")]
fn inert_event_metadata_cannot_be_supplied_as_attribute_data() {
    let _ = list(|list| list.set("pp-onclick", "pick()"));
}

#[test]
#[cfg(not(debug_assertions))]
fn inert_event_metadata_from_attribute_data_is_dropped_in_release() {
    assert_eq!(list(|list| list.set("pp-onclick", "pick()")), "");
}

// ------------------------------------------------- a script's own elements

/// Below the root of a block that has a script, an element reads that
/// block's names. A caller's value binding spread there would read names the
/// block does not have, so it is refused.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "below the root")]
fn a_spread_cannot_bring_a_callers_value_below_a_scripted_root() {
    let _ = list(|list| {
        list.own_scope();
        list.spread(&Bindings::__from_html(&[("value", "query")]));
    });
}

#[test]
#[cfg(not(debug_assertions))]
fn a_callers_value_is_dropped_below_a_scripted_root_in_release() {
    let out = list(|list| {
        list.own_scope();
        list.spread(&Bindings::__from_html(&[("value", "query")]));
    });
    assert_eq!(out, "");
}

/// A caller's handler keeps the caller's scope wherever it lands, and data
/// is data: both still arrive.
#[test]
fn a_scripted_blocks_element_still_takes_handlers_and_data() {
    let out = list(|list| {
        list.own_scope();
        list.spread(&Attrs::new().set("class", "wide"));
        list.spread(&Bindings::__from_html(&[("oninput", "setQuery(event)")]));
    });
    assert_eq!(out, " class=\"wide\" pp-oninput=\"{setQuery(event)}\"");
}

// ------------------------------------------------- a value carried as a prop

const CARRIED: Bindings = Bindings::__from_html(&[
    ("value", "query"),
    ("oninput", "setQuery(event)"),
    ("on-change", "setQuery"),
    ("aria-label", "\"Search \" + scope"),
    ("key", "row.id"),
])
.__carrying(&[
    ("pp-prop-value", "query", "pp.props.value"),
    (
        "pp-prop-oninput",
        "(event) => { setQuery(event) }",
        "pp.props.oninput?.(event)",
    ),
    ("pp-prop-on-change", "setQuery", ""),
    (
        "pp-prop-aria-label",
        "\"Search \" + scope",
        "pp.props.ariaLabel",
    ),
    ("", "", ""),
]);

/// The root's half: each binding as a prop, the caller's expression under
/// its carrying attribute, and nothing else a spread holds.
#[test]
fn a_root_carries_a_callers_bindings_as_props() {
    let out = list(|list| {
        list.carry(&CARRIED);
        list.carry(&Attrs::new().set("class", "wide"));
    });
    assert_eq!(
        out,
        " pp-prop-value=\"{query}\" pp-prop-oninput=\"{(event) =&gt; { setQuery(event) }}\" pp-prop-on-change=\"{setQuery}\" pp-prop-aria-label=\"{&quot;Search &quot; + scope}\" key=\"{row.id}\""
    );
}

/// The inner element's half: a read of each prop under the binding's own
/// name, a call of the handler it was handed, and no callback prop or row
/// key, which are the component's to use.
#[test]
fn an_element_below_a_scripted_root_reads_the_props() {
    let out = list(|list| {
        list.reads_props();
        list.spread(&Attrs::new().set("class", "wide"));
        list.spread(&CARRIED);
    });
    assert_eq!(
        out,
        " class=\"wide\" value=\"{pp.props.value}\" pp-oninput=\"{pp.props.oninput?.(event)}\" aria-label=\"{pp.props.ariaLabel}\""
    );
}

/// On the root of a block that has a scope of its own, a caller's handler
/// is the prop it is everywhere else: the root carries the function and runs
/// a call of it that the block owns. A value and a callback are written as
/// they are, for the runtime to evaluate in the caller's scope and hand over.
#[test]
fn a_scoped_root_takes_a_callers_handler_as_a_prop() {
    let out = list(|list| {
        list.props_root();
        list.spread(&CARRIED);
    });
    assert_eq!(
        out,
        " value=\"{query}\" pp-prop-oninput=\"{(event) =&gt; { setQuery(event) }}\" pp-oninput=\"{pp.props.oninput?.(event)}\" on-change=\"{setQuery}\" aria-label=\"{&quot;Search &quot; + scope}\" key=\"{row.id}\""
    );
}

/// The root's own handler and a caller's are last-wins, as every spread is,
/// and the caller's stays a prop the block's handler can call.
#[test]
fn a_scoped_roots_own_handler_and_a_callers_are_last_wins() {
    let own_last = list(|list| {
        list.props_root();
        list.spread(&CARRIED);
        list.set_source("oninput", "{counted(event)}");
    });
    assert!(
        own_last.contains(" pp-oninput=\"{counted(event)}\""),
        "{own_last}"
    );
    assert!(own_last.contains(" pp-prop-oninput="), "{own_last}");

    let caller_last = list(|list| {
        list.props_root();
        list.set_source("oninput", "{counted(event)}");
        list.spread(&CARRIED);
    });
    assert!(
        caller_last.contains(" pp-oninput=\"{pp.props.oninput?.(event)}\""),
        "{caller_last}"
    );
    assert!(!caller_last.contains("counted"), "{caller_last}");
}

/// A handler the block writes after the spread replaces the call of the
/// caller's, as a later prop replaces a spread one in React.
#[test]
fn a_handler_written_after_the_spread_is_the_blocks_own() {
    let out = list(|list| {
        list.reads_props();
        list.spread(&CARRIED);
        list.set_source("oninput", "{counted()}");
    });
    assert_eq!(
        out,
        " value=\"{pp.props.value}\" pp-oninput=\"{counted()}\" aria-label=\"{pp.props.ariaLabel}\""
    );
}

/// A carried prop is a write like any other, and the last one counts: it
/// replaces the attribute written before the spread, and an attribute
/// written after the spread replaces it.
#[test]
fn a_carried_prop_and_an_attribute_of_its_name_are_last_wins() {
    let before = list(|list| {
        list.reads_props();
        list.set("value", "typed");
        list.spread(&CARRIED);
    });
    assert!(
        before.starts_with(" value=\"{pp.props.value}\""),
        "{before}"
    );

    let after = list(|list| {
        list.reads_props();
        list.spread(&CARRIED);
        list.set("value", "typed");
    });
    assert!(after.starts_with(" value=\"typed\""), "{after}");
    assert!(!after.contains("pp.props.value"), "{after}");
}

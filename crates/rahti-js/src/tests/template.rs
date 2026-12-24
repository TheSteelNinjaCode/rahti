//! The grammar `html!` accepts, and the markup it produces.
//!
//! Every test here writes a template, as an author does, and goes through
//! [`parse`] — everything the macro does before it emits Rust: what comes back
//! is the list of writes, and joining it back together with [`show`] is the
//! markup a page would send.

use super::*;
use proc_macro2::TokenStream;
use std::str::FromStr;

/// The tokens `html! { {src} }` hands `parse`, or the lexer's refusal.
fn template(src: &str) -> Result<TokenStream, String> {
    // A leading `@component <id>` stands for the directive `#[component]`
    // writes in front of the template.
    let (directive, src) = match src.strip_prefix("@component ") {
        Some(rest) => {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            (format!("@component \"{}\" ", &rest[..end]), &rest[end..])
        }
        None => (String::new(), src),
    };
    TokenStream::from_str(&format!("{directive}{src}")).map_err(|e| e.to_string())
}

/// Parse a template, or fail the test with the message the author would see.
fn parse_ok(src: &str) -> Parsed {
    let tokens =
        template(src).unwrap_or_else(|msg| panic!("expected `{src}` to parse, got:\n{msg}"));
    match parse(tokens) {
        Ok(parsed) => parsed,
        Err(err) => panic!("expected `{src}` to parse, got:\n{}", err.msg),
    }
}

/// The ops of a block, joined the way `emit` would write them.
///
/// Interpolation has no value until runtime, so it is shown as it was
/// written: `@{expr}` for Rust and `@{children}` for the children binding.
fn show(ops: &[Op]) -> String {
    let mut out = String::new();
    for op in ops {
        match op {
            Op::Static(s) => out.push_str(s),
            Op::Text(expr) => out.push_str(&format!("@{{{expr}}}")),
            // The name travels with the value now, so the op writes the whole
            // attribute — quotes included.
            Op::Attr { name, expr, .. } => out.push_str(&format!("{name}=\"@{{{expr}}}\"")),
            Op::OpenTag(attrs) => {
                for attr in attrs {
                    match attr {
                        TagAttr::Literal {
                            name,
                            value,
                            quoted,
                        } => {
                            out.push(' ');
                            write_literal_attribute(&mut out, name, value.as_deref(), *quoted);
                        }
                        TagAttr::Value { name, expr, .. } => {
                            out.push_str(&format!(" {name}=\"@{{{expr}}}\""));
                        }
                        TagAttr::Spread(expr) => out.push_str(&format!(" @{{..{expr}}}")),
                    }
                }
            }
            Op::ScriptText(expr) => out.push_str(&format!("@{{{expr}}}")),
            Op::ScriptData(values) => {
                let values: Vec<String> = values.iter().map(|v| format!("@{{{v}}}")).collect();
                out.push_str(&format!(" pp-data=\"[{}]\"", values.join(",")));
            }
            Op::Children => out.push_str("@{children}"),
            Op::DollarGuard => out.push_str("@dollar"),
            Op::Component(call) => {
                out.push('<');
                out.push_str(&call.name.to_string());
                for (prop, value) in &call.props {
                    // A braced literal is shown as written, `wide={true}`.
                    let value = value.to_string();
                    let value = match value.rsplit_once("__literal (") {
                        Some((_, args)) => {
                            args.rsplit_once(", \"")
                                .map_or(value.clone(), |(_, source)| {
                                    source
                                        .trim_end_matches(')')
                                        .trim_end_matches('"')
                                        .to_string()
                                })
                        }
                        None => value,
                    };
                    out.push_str(&format!(" {prop}={value}"));
                }
                out.push_str(&client_attributes(&call.client));
                match &call.children {
                    None => out.push_str("/>"),
                    Some(children) => {
                        out.push('>');
                        out.push_str(&show(children));
                        out.push_str(&format!("</{}>", call.name));
                    }
                }
            }
            Op::ClientTag(tag) => {
                for piece in client_tag_pieces(tag) {
                    match piece {
                        Ok(markup) => out.push_str(&markup),
                        Err(ClientProp::Server { name, expr, .. }) => {
                            out.push_str(&format!(" {name}=\"@{{{expr}}}\""));
                        }
                        Err(_) => unreachable!("only a server prop is left to the caller"),
                    }
                }
                if let Some(children) = &tag.children {
                    out.push_str(&show(children));
                }
                out.push_str(&format!("</{}>", tag.name));
            }
        }
    }
    out
}

/// The markup a block renders.
fn render(src: &str) -> String {
    show(&parse_ok(src).ops)
}

/// The template the browser is sent for a client component's markup, its
/// parameters named in `params`, and what its function is left to work out.
fn client(src: &str, params: &[&str]) -> (String, ClientValues, Vec<ClientSource>) {
    let mut parsed = parse_ok(src);
    let params: Vec<String> = params.iter().map(|param| param.to_string()).collect();
    let mut code = Vec::new();
    let values = into_client(&mut parsed.ops, &params, &mut code);
    (show(&parsed.ops), values, code)
}

/// The code a block's component script registers.
fn script_source(parsed: &Parsed) -> String {
    parsed
        .client_code
        .iter()
        .find(|code| code.kind == ClientKind::Script)
        .map(|code| code.source.clone())
        .expect("a component script")
}

/// The message a template fails with, or a failure if it parsed.
fn error(src: &str) -> String {
    let stream = match template(src) {
        Ok(tokens) => tokens,
        Err(msg) => return msg,
    };
    match parse(stream) {
        Ok(parsed) => panic!(
            "expected `{src}` to fail, it rendered:\n{}",
            show(&parsed.ops)
        ),
        Err(err) => err.msg,
    }
}

/// What [`check`] says of a template written in `file`: `None` when it
/// holds to its kind.
fn checked(src: &str, file: &str) -> Option<String> {
    let parsed = parse_ok(src);
    check(&parsed, kind(file, &parsed), file)
        .err()
        .map(|err| err.msg)
}

/// The message [`check`] refuses a template written in `file` with.
fn rejected_as(src: &str, file: &str) -> String {
    checked(src, file).unwrap_or_else(|| panic!("expected `{src}` in {file} to be refused"))
}

/// A template written in `file` that holds to its kind.
fn accepted_as(src: &str, file: &str) {
    if let Some(msg) = checked(src, file) {
        panic!("expected `{src}` in {file} to be accepted, got:\n{msg}");
    }
}

// ---------------------------------------------------------------- elements

#[test]
fn element_with_text() {
    assert_eq!(render(r#"<h1>"Rahti"</h1>"#), "<h1>Rahti</h1>");
}

#[test]
fn elements_nest() {
    assert_eq!(
        render(r#"<div><section><p>"hi"</p></section></div>"#),
        "<div><section><p>hi</p></section></div>"
    );
}

#[test]
fn empty_element() {
    assert_eq!(render(r#"<div></div>"#), "<div></div>");
}

#[test]
fn hyphenated_tag_name() {
    assert_eq!(
        render(r#"<my-element>"x"</my-element>"#),
        "<my-element>x</my-element>"
    );
}

#[test]
fn void_element_gets_no_closing_tag() {
    assert_eq!(render(r#"<div><br></div>"#), "<div><br></div>");
    assert_eq!(
        render(r#"<div><img src="a.png" /></div>"#),
        "<div><img src=\"a.png\"></div>"
    );
}

/// HTML5 has no self-closing syntax for a normal tag: a browser reading
/// `<div />` would treat everything after it as a child.
#[test]
fn self_closing_non_void_expands_to_a_pair() {
    assert_eq!(render(r#"<div><span /></div>"#), "<div><span></span></div>");
}

#[test]
fn doctype_is_emitted_verbatim() {
    assert_eq!(
        render(r#"<!DOCTYPE html><html><body>"x"</body></html>"#),
        "<!DOCTYPE html><html><body>x</body></html>"
    );
}

// -------------------------------------------------------------- attributes

#[test]
fn string_attribute() {
    assert_eq!(
        render(r#"<a href="/users">"u"</a>"#),
        "<a href=\"/users\">u</a>"
    );
}

#[test]
fn several_attributes_keep_their_order() {
    assert_eq!(
        render(r#"<input type="text" name="q" />"#),
        "<input type=\"text\" name=\"q\">"
    );
}

/// `<input required>` — no value at all.
#[test]
fn boolean_attribute() {
    assert_eq!(render(r#"<input required />"#), "<input required>");
}

#[test]
fn non_string_literal_attribute_is_written_as_it_stands() {
    assert_eq!(
        render(r#"<div tabindex="0">"x"</div>"#),
        "<div tabindex=\"0\">x</div>"
    );
}

#[test]
fn hyphenated_and_numbered_attribute_names() {
    assert_eq!(
        render(r#"<div data-user-id="7" aria-level-2="x">"y"</div>"#),
        "<div data-user-id=\"7\" aria-level-2=\"x\">y</div>"
    );
}

#[test]
fn attribute_values_are_escaped() {
    assert_eq!(
        render(r#"<div title="a \" b & c < d">"x"</div>"#),
        "<div title=\"a &quot; b &amp; c &lt; d\">x</div>"
    );
}

/// A `:` separates a namespace prefix from the attribute under it, which is
/// how SVG carries `xlink:href` and how an icon exported from a drawing
/// program carries `xml:space`.
#[test]
fn namespaced_attribute_names() {
    assert_eq!(
        render(
            r##"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="#a" /></svg>"##
        ),
        "<svg xmlns:xlink=\"http://www.w3.org/1999/xlink\"><use xlink:href=\"#a\"></use></svg>"
    );
    assert_eq!(
        render(r#"<svg xml:space="preserve">"x"</svg>"#),
        "<svg xml:space=\"preserve\">x</svg>"
    );
}

#[test]
fn a_namespace_prefix_with_nothing_after_it_is_refused() {
    assert!(error(r#"<svg xmlns:>"x"</svg>"#).contains("expected a name after `:`"));
}

// ------------------------------------------------------------- boolean names

/// The table is consulted by name, and the flag it produces is what tells
/// `rahti::attribute` that `false` means "no attribute" rather than the word.
#[test]
fn a_boolean_attribute_name_is_marked_as_one() {
    let parsed = parse_ok(r#"<input disabled=@{off} />"#);
    let marked = parsed
        .ops
        .iter()
        .any(|op| matches!(op, Op::Attr { name, boolean, .. } if name == " disabled" && *boolean));
    assert!(marked, "{}", show(&parsed.ops));
}

/// The names that are *not* on it matter as much as the ones that are.
/// `aria-hidden="false"` says something no absent attribute says.
#[test]
fn an_aria_attribute_is_not_boolean() {
    for src in [
        r#"<span aria-hidden=@{flag}>"x"</span>"#,
        r#"<span aria-expanded=@{flag}>"x"</span>"#,
        r#"<div contenteditable=@{flag}>"x"</div>"#,
        r#"<div draggable=@{flag}>"x"</div>"#,
        r#"<div spellcheck=@{flag}>"x"</div>"#,
        "<input autocomplete=@{flag} />",
    ] {
        let parsed = parse_ok(src);
        let marked = parsed
            .ops
            .iter()
            .any(|op| matches!(op, Op::Attr { boolean, .. } if *boolean));
        assert!(!marked, "{src} should not be a boolean attribute");
    }
}

#[test]
fn the_boolean_table_covers_the_html_ones() {
    for name in [
        "disabled",
        "checked",
        "readonly",
        "required",
        "hidden",
        "open",
        "multiple",
        "selected",
        "autofocus",
        "async",
        "defer",
        "inert",
        "loop",
        "muted",
        "novalidate",
        "reversed",
    ] {
        assert!(is_boolean_attribute(name), "{name} is a boolean attribute");
    }
}

#[test]
fn the_boolean_table_leaves_the_enumerated_ones_out() {
    for name in [
        "aria-hidden",
        "aria-expanded",
        "aria-pressed",
        "contenteditable",
        "draggable",
        "spellcheck",
        "translate",
        "autocomplete",
        "class",
        "value",
    ] {
        assert!(
            !is_boolean_attribute(name),
            "{name} is read by value, not by presence"
        );
    }
}

// -------------------------------------------------------------------- spread

#[test]
fn a_spread_is_an_attribute_of_its_own() {
    assert_eq!(
        render(r#"<div class="a" @{..extra}>"x"</div>"#),
        "<div class=\"a\" @{..extra}>x</div>"
    );
}

/// A tag with a spread builds every one of its attributes, because they all
/// have to go through the same list for a later one to replace an earlier one.
#[test]
fn a_spread_takes_the_whole_tag_with_it() {
    let parsed = parse_ok(r#"<div class="a" id=@{n} @{..extra}>"x"</div>"#);
    let attrs = parsed
        .ops
        .iter()
        .find_map(|op| match op {
            Op::OpenTag(attrs) => Some(attrs),
            _ => None,
        })
        .expect("an open tag built at runtime");

    assert_eq!(attrs.len(), 3);
    assert!(matches!(&attrs[0], TagAttr::Literal { name, .. } if name == "class"));
    assert!(matches!(&attrs[1], TagAttr::Value { name, .. } if name == "id"));
    assert!(matches!(attrs[2], TagAttr::Spread(_)));
}

/// And a tag without one is untouched: its attributes still fold into the
/// static markup, and only an `@{…}` value survives to runtime.
#[test]
fn a_tag_without_a_spread_builds_nothing() {
    let parsed = parse_ok(r#"<div class="a" id=@{n}>"x"</div>"#);

    assert!(!parsed.ops.iter().any(|op| matches!(op, Op::OpenTag(_))));
}

#[test]
fn a_spread_may_stand_alone_or_beside_a_binding() {
    assert_eq!(
        render(r#"<div @{..extra}>"x"</div>"#),
        "<div @{..extra}>x</div>"
    );
    // A handler beside the spread keeps its inert name, as it does on a tag
    // built at compile time.
    assert_eq!(
        render(r#"<div><button onclick={save()} @{..extra}>"x"</button></div>"#),
        "<div><button pp-onclick=\"{save()}\" @{..extra}>x</button></div>"
    );
    // The root is written like any other element: nothing is added to it.
    assert_eq!(
        render(r#"<button onclick={save()} @{..extra}>"x"</button>"#),
        "<button pp-onclick=\"{save()}\" @{..extra}>x</button>"
    );
    assert_eq!(
        render(r###"<label @{..extra}><input /><script>r##"const a = 1;"##</script></label>"###)
            .split("<input")
            .next()
            .unwrap(),
        "<label @{..extra}>"
    );
}

#[test]
fn several_spreads_are_folded_in_written_order() {
    let parsed = parse_ok(r#"<div @{..a} @{..b}>"x"</div>"#);
    let attrs = parsed
        .ops
        .iter()
        .find_map(|op| match op {
            Op::OpenTag(attrs) => Some(attrs),
            _ => None,
        })
        .expect("an open tag built at runtime");

    assert_eq!(attrs.len(), 2);
    assert!(attrs.iter().all(|a| matches!(a, TagAttr::Spread(_))));
}

/// Three dots are the client spread, which takes no `@`. After one they are
/// refused with both spellings, so each dialect keeps its own.
#[test]
fn three_dots_in_the_server_dialect_are_refused_with_both_spreads() {
    let message = error(r#"<div @{...extra}>"x"</div>"#);

    assert!(message.contains("@{..attrs}"), "{message}");
    assert!(message.contains("{...object}"), "{message}");
}

#[test]
fn a_client_spread_is_written_where_an_attribute_name_goes() {
    let parsed = parse_ok(r#"<span class="chip" {...rest}>"x"</span>"#);

    // The runtime reads the spread where it stands, as written.
    assert_eq!(
        show(&parsed.ops),
        r#"<span class="chip" {...rest}>x</span>"#
    );
    let spread = parsed
        .client_code
        .iter()
        .find(|code| code.key == "rest")
        .expect("the spread is client code");
    assert_eq!(spread.kind, ClientKind::Expression);
    assert_eq!(spread.attribute, None);
    assert_eq!(spread.element.as_deref(), Some("span"));

    // Any expression that gives an object, a prop included.
    assert_eq!(
        render(r#"<div><span {...pp.props.rest}></span></div>"#),
        r#"<div><span {...pp.props.rest}></span></div>"#
    );
}

#[test]
fn a_client_spread_is_three_dots_and_one_per_element() {
    for src in [r#"<span {rest}></span>"#, r#"<span {...}></span>"#] {
        let message = error(src);
        assert!(message.contains("RAHTI_SPREAD_SYNTAX"), "{src}: {message}");
        assert!(message.contains("{...object}"), "{src}: {message}");
    }

    let twice = error(r#"<span {...first} {...second}></span>"#);
    assert!(twice.contains("spreads twice"), "{twice}");

    // Beside a server spread it is one of each.
    parse_ok(r#"<span @{..attrs} {...rest}></span>"#);
}

/// `{...rest}` on a component's tag spreads the writer's object into its
/// props: it is the tag's client code, registered with the writer's, and
/// written on the `x-` tag as JSX writes it.
#[test]
fn a_client_spread_on_a_component_tag_is_its_props() {
    let parsed = parse_ok(r#"<div><Card {...rest} title="x" /></div>"#);
    let call = call(&parsed);
    assert!(
        matches!(call.client.as_slice(), [ClientProp::Spread { source, .. }] if source == "{...rest}"),
        "{}",
        show(&parsed.ops)
    );
    assert!(
        parsed
            .client_code
            .iter()
            .any(|code| code.source == "rest" && code.component.as_deref() == Some("x-card")),
        "the spread is client code of the writer's"
    );
}

/// A tag spreads one object; two are joined in the script.
#[test]
fn a_component_tag_spreads_one_object() {
    let message = error(r#"<div><Card {...a} {...b} /></div>"#);
    assert!(message.contains("spreads two objects"), "{message}");
    assert!(message.contains("{ ...a, ...b }"), "{message}");
}

#[test]
fn a_spread_of_nothing_is_refused() {
    assert!(error(r#"<div @{..}>"x"</div>"#).contains("spreads nothing"));
}

/// A Rust value in the name position is the other way of writing this wrong,
/// and the message names both shapes.
#[test]
fn a_rust_value_where_a_name_belongs_is_refused() {
    let message = error(r#"<div @{extra}>"x"</div>"#);

    assert!(message.contains("class=@{name}"), "{message}");
    assert!(message.contains("@{..attrs}"), "{message}");
}

/// A component's props are named, and an attribute set has no way to know
/// which of them it is filling. The message says what to do instead.
#[test]
fn a_spread_on_a_component_tag_is_refused() {
    let message = error(r#"<div><Card @{..extra} /></div>"#);
    assert!(message.contains("RAHTI_SPREAD_ON_COMPONENT"), "{message}");
    assert!(message.contains("attrs: ::rahti::Attrs"), "{message}");
}

// ------------------------------------------------------------ interpolation

#[test]
fn rust_interpolation_in_text_becomes_a_render_call() {
    let parsed = parse_ok(r#"<h1>@{title}</h1>"#);
    assert!(matches!(parsed.ops[1], Op::Text(_)), "expected a text op");
    assert_eq!(show(&parsed.ops), "<h1>@{title}</h1>");
}

#[test]
fn rust_interpolation_in_an_attribute_becomes_an_attr_call() {
    let parsed = parse_ok(r#"<a href=@{url}>"x"</a>"#);
    assert!(
        parsed.ops.iter().any(|op| matches!(op, Op::Attr { .. })),
        "expected an attribute op"
    );
    assert_eq!(show(&parsed.ops), "<a href=\"@{url}\">x</a>");
}

/// The two sides are told apart by the `@`, and only by it.
#[test]
fn client_binding_is_copied_through_as_text() {
    let parsed = parse_ok(r#"<p>"Count: "{count}</p>"#);
    assert!(
        parsed.ops.iter().all(|op| matches!(op, Op::Static(_))),
        "a client binding is static as far as the server is concerned"
    );
    assert_eq!(show(&parsed.ops), "<p>Count: {count}</p>");
}

#[test]
fn client_binding_in_an_attribute_is_copied_through() {
    assert_eq!(
        render(r#"<button onclick={setCount(count + 1)}>"+"</button>"#),
        "<button pp-onclick=\"{setCount(count + 1)}\">+</button>"
    );
}

/// A custom element's own event is a handler too: `on` and the event's name,
/// hyphens included, written under its inert name. A kebab `on-…` is not one.
#[test]
fn a_hyphenated_event_is_a_handler() {
    assert_eq!(
        render(r#"<sl-select onsl-change={pick(event)}></sl-select>"#),
        "<sl-select pp-onsl-change=\"{pick(event)}\"></sl-select>"
    );
    assert!(crate::template::is_native_event_name("onitem-change"));
    assert!(crate::template::is_native_event_name("onstep2"));
    assert!(!crate::template::is_native_event_name("on-pick"));
    assert!(!crate::template::is_native_event_name("onitem-"));
    assert!(!crate::template::is_native_event_name("on"));
    assert!(!crate::template::is_native_event_name("on2"));
}

/// A binding is the client runtime's expression, in its language: nothing in
/// it is read, evaluated or rewritten.
#[test]
fn client_binding_contents_are_not_interpreted() {
    assert_eq!(
        render(r#"<p>{user.name ?? "anon"}</p>"#),
        "<p>{user.name ?? &quot;anon&quot;}</p>".replace("&quot;", "\"")
    );
}

#[test]
fn expressions_may_be_arbitrary_rust() {
    assert_eq!(
        render(r#"<p>@{format!("{}-{}", a, b)}</p>"#),
        "<p>@{format ! (\"{}-{}\" , a , b)}</p>"
    );
}

/// `@` opens interpolation only when a brace follows it. Everywhere else it
/// is a character in the text.
#[test]
fn bare_at_sign_is_text() {
    assert_eq!(
        render(r#"<p>"ada@example.com"</p>"#),
        "<p>ada@example.com</p>"
    );
}

// -------------------------------------------------------------------- text

/// Indentation is the shape of the source, not of the page.
#[test]
fn a_newline_between_words_collapses_to_one_space() {
    assert_eq!(render(r#"<p>"one two"</p>"#), "<p>one two</p>");
}

/// A gap the author typed on one line survives, so `Hello <b>world</b>`
/// does not run together.
#[test]
fn a_space_beside_a_tag_is_kept() {
    assert_eq!(
        render(r#"<p>"Hello "<b>"world"</b></p>"#),
        "<p>Hello <b>world</b></p>"
    );
}

#[test]
fn text_on_its_own_line_picks_up_no_space() {
    assert_eq!(
        render(
            r#"<p>
    "Hello"
</p>"#
        ),
        "<p>Hello</p>"
    );
}

#[test]
fn adjacent_characters_stay_together() {
    assert_eq!(render(r#"<p>"100%"</p>"#), "<p>100%</p>");
}

/// Spaces typed on one line are the author's, and stay as written.
#[test]
fn spaces_on_one_line_are_kept() {
    assert_eq!(
        render(r#"<p>"  it's  spaced  "</p>"#),
        "<p>  it's  spaced  </p>"
    );
}

/// A quote or an apostrophe in text is a character, not the start of a
/// string.
#[test]
fn quotes_in_text_are_text() {
    assert_eq!(
        render(r#"<p>"a \"quote\" here"</p>"#),
        "<p>a \"quote\" here</p>"
    );
}

#[test]
fn text_is_escaped() {
    assert_eq!(
        render(r#"<p>"1 &lt; 2 &gt; 0"</p>"#),
        "<p>1 &lt; 2 &gt; 0</p>"
    );
}

/// `&amp;` is how you write an ampersand in HTML; escaping it again would put
/// `&amp;amp;` on the page.
#[test]
fn character_references_are_left_alone() {
    assert_eq!(
        render(r#"<p>"a &amp; b &nbsp; &#160; &#x2014;"</p>"#),
        "<p>a &amp; b &nbsp; &#160; &#x2014;</p>"
    );
}

/// A brace reference is how text writes a brace that is not a binding. The
/// runtime reads a template with its own scanner, so the reference reaches it
/// as written: one layer.
#[test]
fn brace_references_are_sent_as_written() {
    assert_eq!(
        render(r#"<p>"&#123;user&#125;"</p>"#),
        "<p>&#123;user&#125;</p>"
    );
    assert_eq!(
        render(r#"<p>"&#x7B;a&#x7d; &lbrace;b&rbrace;"</p>"#),
        "<p>&#x7B;a&#x7d; &lbrace;b&rbrace;</p>"
    );
}

/// Two authored tokens stay two: the guard stands between a dollar sign and
/// the binding after it, and the binding it may write is registered.
#[test]
fn a_binding_after_a_dollar_sign_is_guarded() {
    for src in [
        r#"<p>"$"{price}</p>"#,
        r#"<p>"US$"{price}</p>"#,
        r#"<p>"&#36;"{price}</p>"#,
        r#"<p>{a}"$"{price}</p>"#,
    ] {
        let parsed = parse_ok(src);
        assert!(show(&parsed.ops).ends_with("@dollar{price}</p>"), "{src}");
        assert!(
            parsed.client_code.iter().any(|code| code.key == "\"$\""),
            "{src}"
        );
    }
}

/// What only rendering can tell is guarded too: a value, the children or a
/// component may end in the sign.
#[test]
fn a_binding_after_a_rendered_value_is_guarded() {
    assert_eq!(
        render("<p>@{symbol}{price}</p>"),
        "<p>@{symbol}@dollar{price}</p>"
    );
    assert_eq!(
        render("<p>@{children}{price}</p>"),
        "<p>@{children}@dollar{price}</p>"
    );
    assert_eq!(
        render("<p><Tag />{price}</p>"),
        "<p><Tag/>@dollar{price}</p>"
    );
}

/// Nothing that closes the text is guarded, and a page that never needs the
/// `"$"` binding does not register it.
#[test]
fn other_bindings_are_not_guarded() {
    for src in [
        "<p>{price}</p>",
        r#"<p>"Total: "{price}</p>"#,
        r#"<p>"$ "{price}</p>"#,
        r#"<p><b>"$"</b>{price}</p>"#,
        r#"<p>{a}{price}</p>"#,
    ] {
        let parsed = parse_ok(src);
        assert!(!show(&parsed.ops).contains("@dollar"), "{src}");
        assert!(
            !parsed.client_code.iter().any(|code| code.key == "\"$\""),
            "{src}"
        );
    }
}

/// An attribute's binding is the whole value; no text ever stands before it.
#[test]
fn an_attribute_binding_is_not_guarded() {
    assert!(!render(r#"<p title={price}>"$"</p>"#).contains("@dollar"));
}

/// A character reference in a quoted attribute value is the character, as it
/// is in quoted text and in HTML. A bare `&` is still escaped.
#[test]
fn a_reference_in_a_quoted_attribute_is_kept() {
    assert_eq!(
        render(r#"<p title="&#123;user&#125; &amp; &#x2014; &lt;b&gt; &quot;q&quot;">"x"</p>"#),
        "<p title=\"&#123;user&#125; &amp; &#x2014; &lt;b&gt; &quot;q&quot;\">x</p>"
    );
    assert_eq!(
        render(r#"<a href="/find?a=1&b=2&copy=3">"x"</a>"#),
        "<a href=\"/find?a=1&amp;b=2&amp;copy=3\">x</a>"
    );
    // The same beside a spread, where the tag is built at runtime.
    assert_eq!(
        render(r#"<p @{..attrs} title="a &amp; b">"x"</p>"#),
        "<p @{..attrs} title=\"a &amp; b\">x</p>"
    );
}

/// A binding is code, where `"&amp;"` is a string of five characters.
#[test]
fn a_reference_in_a_binding_is_escaped() {
    assert_eq!(
        render(r#"<p title={"a &amp; " + b}>"x"</p>"#),
        "<p title=\"{&quot;a &amp;amp; &quot; + b}\">x</p>"
    );
}

#[test]
fn a_bare_ampersand_is_escaped() {
    assert_eq!(render(r#"<p>"Tom & Jerry"</p>"#), "<p>Tom &amp; Jerry</p>");
    assert_eq!(
        render(r#"<p>"a &notanentity b"</p>"#),
        "<p>a &amp;notanentity b</p>"
    );
    assert_eq!(render(r#"<p>"a &amp b"</p>"#), "<p>a &amp;amp b</p>");
}

// ---------------------------------------------------------------- raw text

/// A bare `<script>` is a component script: compiled ahead of time and
/// registered, so the page carries only an empty element naming it. A brace
/// there is a block, and `<` a comparison — the body is never markup.
#[test]
fn a_component_script_is_registered_not_written() {
    let parsed = parse_ok(r###"<script>r##"const [a, set] = pp.state(0);"##</script>"###);
    let out = show(&parsed.ops);
    assert!(out.starts_with("<script pp-script=\"s"), "{out}");
    assert!(out.ends_with("\"></script>"), "{out}");
    assert!(!out.contains("pp.state"), "{out}");
    assert_eq!(script_source(&parsed), "const [a, set] = pp.state(0);");
}

#[test]
fn script_body_keeps_braces_and_comparisons() {
    let parsed = parse_ok(r###"<script>r##"if (a < b) { go(); }"##</script>"###);
    assert_eq!(script_source(&parsed), "if (a < b) { go(); }");
}

/// The key names the code, so the same script always lands on the same entry.
#[test]
fn a_script_key_is_the_hash_of_its_code() {
    let one = render(r###"<script>r##"const a = 1;"##</script>"###);
    let same = render(r###"<script>r##"const a = 1;"##</script>"###);
    let other = render(r###"<script>r##"const a = 2;"##</script>"###);
    assert_eq!(one, same);
    assert_ne!(one, other);
}

#[test]
fn style_body_is_not_parsed() {
    let out = render(r###"<style>r##".a { color: red; }"##</style>"###);
    assert!(out.contains(".a { color: red; }"), "{out}");
}

/// `@{expr}` in a component script is a server value: the compiled script
/// reads it as `__pp_server[i]`, and the page carries the values as the
/// script's `pp-data` JSON array, in order.
#[test]
fn script_server_values_become_pp_data() {
    let parsed = parse_ok(
        r###"<script>r##"const [n, setN] = pp.state(@{initial}); const s = @{label};"##</script>"###,
    );
    assert_eq!(
        script_source(&parsed),
        "const [n, setN] = pp.state(__pp_server[0]); const s = __pp_server[1];"
    );
    let out = show(&parsed.ops);
    assert!(
        out.ends_with(" pp-data=\"[@{initial},@{label}]\"></script>"),
        "{out}"
    );
}

/// The end of an `@{…}` is found by counting braces, past Rust strings.
#[test]
fn a_script_finds_the_end_of_a_nested_expression() {
    let parsed =
        parse_ok(r###"<script>r##"const a = @{format!("{}}", x)}; const b = 1;"##</script>"###);
    assert_eq!(
        script_source(&parsed),
        "const a = __pp_server[0]; const b = 1;"
    );
}

/// A bare `@` stays JavaScript; only `@` followed by a `{…}` group is lifted.
#[test]
fn a_bare_at_in_a_script_stays_raw() {
    let parsed = parse_ok(r###"<script>r##"const p = a @ b;"##</script>"###);
    assert_eq!(script_source(&parsed), "const p = a @ b;");
}

/// `@@{` is a literal `@{`, for the rare script that needs one.
#[test]
fn a_script_escapes_a_literal_at_brace() {
    let parsed = parse_ok(r###"<script>r##"const css = '@@{ not rust }';"##</script>"###);
    assert_eq!(script_source(&parsed), "const css = '@{ not rust }';");
}

/// A script with attributes is not a component script: a `type`d data block
/// is written as it stands, its `@{…}` rendered in place through `RenderJs`.
#[test]
fn a_typed_script_is_written_with_its_values_in_place() {
    let parsed =
        parse_ok(r###"<script type="application/json">r##"{"count": @{count}}"##</script>"###);
    assert!(
        parsed.ops.iter().any(|op| matches!(op, Op::ScriptText(_))),
        "{:?}",
        parsed.ops
    );
    assert_eq!(
        show(&parsed.ops),
        "<script type=\"application/json\">{\"count\": @{count}}</script>"
    );
    assert!(parsed.client_code.is_empty());
}

/// `<style>` keeps the raw-text rule even for `@media`/`@keyframes`: the `@`
/// is part of a CSS at-rule, and the `{…}` is a rule body.
#[test]
fn style_keeps_at_braces_raw() {
    let parsed =
        parse_ok(r###"<style>r##"@media (min-width: 1px) { .a { color: red; } }"##</style>"###);
    assert!(
        parsed.ops.iter().all(|op| matches!(op, Op::Static(_))),
        "expected nothing lifted in a style body, got {:?}",
        parsed.ops
    );
}

// ------------------------------------------------------------------ scripts

/// A script body is JavaScript verbatim: single quotes, template literals and
/// comments included.
#[test]
fn a_script_is_javascript_verbatim() {
    let parsed = parse_ok(
        r###"<script>r##"
        // a comment that stays
        const greeting = 'hi';
        const line = `${greeting}, it's ${new Date().getFullYear()}`;
    "##</script>"###,
    );
    let source = script_source(&parsed);
    assert!(source.contains("// a comment that stays"), "{source}");
    assert!(source.contains("const greeting = 'hi';"), "{source}");
    assert!(
        source.contains("`${greeting}, it's ${new Date().getFullYear()}`"),
        "{source}"
    );
}

#[test]
fn an_unclosed_at_brace_in_a_script_is_an_error() {
    let msg = error(r###"<script>r##"const a = @{x;"##</script>"###);
    assert!(msg.contains("never closed"), "{msg}");
}

/// A body that is one JavaScript string is still just JavaScript.
#[test]
fn a_script_that_is_one_string_is_javascript() {
    let parsed = parse_ok(r###"<script>r##""use strict";"##</script>"###);
    assert_eq!(script_source(&parsed), r#""use strict";"#);
}

/// Every binding, handler and loop collection a block writes is recorded for
/// registration, under the source the runtime reads back off the page.
#[test]
fn client_code_is_recorded_under_its_page_source() {
    let parsed = parse_ok(
        r#"<ul class="list" data-x={x + 1}>
            <template pp-for="(item, i) in items.slice(1)">
                <li key={item.id} onclick={pick(item)}>{item.name}</li>
            </template>
        </ul>"#,
    );
    let recorded: Vec<(ClientKind, &str)> = parsed
        .client_code
        .iter()
        .map(|code| (code.kind, code.key.as_str()))
        .collect();
    assert_eq!(
        recorded,
        [
            (ClientKind::Expression, "x + 1"),
            (ClientKind::Expression, "items.slice(1)"),
            (ClientKind::Expression, "item.id"),
            (ClientKind::Handler, "pick(item)"),
            (ClientKind::Expression, "item.name"),
        ]
    );
}

/// A `{…}` inside quoted text that holds an expression would be hidden client
/// code; braces around anything else are text.
#[test]
fn an_expression_in_quoted_text_is_refused() {
    for src in [
        r#"<p>"Hi {name}"</p>"#,
        r#"<p class="row {active}"></p>"#,
        r#"<p hidden="{count < max}"></p>"#,
    ] {
        let msg = error(src);
        assert!(msg.contains("inside quoted text"), "{src}: {msg}");
    }
    render(r#"<div data-config="{&quot;a&quot;: 1}"></div>"#);
    render(r#"<p>"a {b: 1} c"</p>"#);
}

#[test]
fn empty_script_body() {
    let parsed = parse_ok(r#"<div><script></script></div>"#);
    assert_eq!(show(&parsed.ops), "<div><script></script></div>");
    assert!(parsed.has_script);
    assert!(parsed.client_code.is_empty());
}

/// A file has one scope, so one component script: the runtime reads the
/// first and nothing else, so a second is refused rather than dropped.
#[test]
fn a_second_component_script_in_a_template_is_refused() {
    let msg = error(
        r###"<div><p>{a}</p><script>r##"const [a] = pp.state(1);"##</script><script>r##"const [b] = pp.state(2);"##</script></div>"###,
    );
    assert!(msg.contains("RAHTI_SECOND_SCRIPT"), "{msg}");
    assert!(msg.contains("this template has 2 `<script>`s"), "{msg}");
}

/// What the one-script rule must not catch: a data block, whose `type` the
/// browser never runs, is not the file's scope.
#[test]
fn a_data_block_beside_the_script_is_accepted() {
    render(
        r###"<div><script type="application/json">r##"{}"##</script><script type="importmap">r##"{}"##</script><script>r##"const a = 1;"##</script></div>"###,
    );
}

/// A `<script>` with attributes that the browser would load or run is not a
/// template's: code is the file's one script, and a module is loaded by the
/// application's own entry.
#[test]
fn a_script_the_browser_would_run_is_written_bare() {
    for src in [
        r#"<div><script src="/js/x.js"></script></div>"#,
        r###"<div><script type="module">r##"x"##</script></div>"###,
        r###"<div><script type="text/javascript">r##"x"##</script></div>"###,
        r###"<div><script defer>r##"x"##</script></div>"###,
    ] {
        let msg = error(src);
        assert!(msg.contains("RAHTI_SCRIPT_ATTRIBUTES"), "{src}: {msg}");
    }
}

/// A document's `<head>` is served as written, outside every template the
/// runtime renders, so it loads the entry module; the same script in the
/// body is still refused.
#[test]
fn the_head_of_a_document_loads_a_module() {
    render(
        r#"<html><head><script type="module" src="/js/main.js"></script></head><body></body></html>"#,
    );
    let msg = error(
        r#"<html><head></head><body><script type="module" src="/js/main.js"></script></body></html>"#,
    );
    assert!(msg.contains("RAHTI_SCRIPT_ATTRIBUTES"), "{msg}");
}

/// Children and a loop's rows read the script of the file that writes them,
/// so a `<script>` among them has no scope to be, and is refused.
#[test]
fn a_script_among_children_or_in_a_loop_is_refused() {
    let msg = error(r###"<main><Card><script>r##"const a = 1;"##</script></Card></main>"###);
    assert!(msg.contains("RAHTI_SCRIPT_PLACE"), "{msg}");
    assert!(msg.contains("between a component's tags"), "{msg}");

    let msg = error(
        r###"<main><Shell><div><p>{n}</p><script>r##"const [n] = pp.state(1);"##</script></div></Shell></main>"###,
    );
    assert!(msg.contains("RAHTI_SCRIPT_PLACE"), "{msg}");

    let msg = error(
        r###"<ul><template pp-for="row in rows"><li key={row.id}><script>r##"const a = 1;"##</script></li></template></ul>"###,
    );
    assert!(msg.contains("RAHTI_SCRIPT_PLACE"), "{msg}");
    assert!(msg.contains("inside a `<template>`"), "{msg}");
}

/// What it must not catch: the file's own script beside the children it
/// writes, which they read, and a data block among them.
#[test]
fn the_files_script_beside_its_children_is_accepted() {
    let parsed = parse_ok(
        r###"<main><Shell><p>{n}</p></Shell><Card><b>{n}</b></Card><script>r##"const [n] = pp.state(1);"##</script></main>"###,
    );
    assert_eq!(script_source(&parsed), "const [n] = pp.state(1);");
    render(
        r###"<main><Card><b>"a"</b><script type="application/json">r##"{}"##</script></Card></main>"###,
    );
}

// ---------------------------------------------------------------- children

#[test]
fn children_are_placed_where_they_are_interpolated() {
    let parsed = parse_ok(r#"<main>@{children}</main>"#);
    assert!(parsed.ops.iter().any(|op| matches!(op, Op::Children)));
    assert_eq!(parsed.children_at, Some(1));
    assert_eq!(show(&parsed.ops), "<main>@{children}</main>");
}

/// Any other value is just a value, even one built from the children.
#[test]
fn only_the_bare_name_places_children() {
    let parsed = parse_ok(r#"<main>@{children.clone()}</main>"#);
    assert!(!parsed.ops.iter().any(|op| matches!(op, Op::Children)));
    assert_eq!(parsed.children_at, None);
}

/// Every component places its children with `@{children}`, which a client
/// component's markup is sent as a `<slot>`; an authored `<slot>` is
/// refused, with the form to write.
#[test]
fn a_slot_is_written_as_children() {
    let client = r####"@component Card <section class="card">@{children}<script>r##"const [open] = pp.state(false);"##</script></section>"####;
    accepted_as(client, "src/components/card.rs");
    accepted_as(r#"<main>@{children}</main>"#, "src/app/layout.rs");

    for (src, file) in [
        (
            r#"<main><slot name="a"></slot></main>"#,
            "src/app/layout.rs",
        ),
        (
            r####"@component Card <section><slot /><script>r##"const a = 1;"##</script></section>"####,
            "src/components/card.rs",
        ),
        (r#"<div><slot>"x"</slot></div>"#, "src/helpers.rs"),
    ] {
        let msg = rejected_as(src, file);
        assert!(msg.contains("RAHTI_SLOT"), "{src}: {msg}");
        assert!(msg.contains("@{children}"), "{src}: {msg}");
    }
}

// -------------------------------------------------------------- components

/// A capital letter opens a server component call, not markup.
#[test]
fn an_uppercase_tag_is_a_component() {
    let parsed = parse_ok(r#"<div><Card /></div>"#);
    assert!(
        parsed.ops.iter().any(|op| matches!(op, Op::Component(_))),
        "expected an Op::Component in {:?}",
        parsed.ops
    );
    assert_eq!(show(&parsed.ops), "<div><Card/></div>");
}

/// The first component call in `ops`.
fn call(parsed: &Parsed) -> &ComponentCall {
    parsed
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Component(call) => Some(call),
            _ => None,
        })
        .expect("a component call")
}

#[test]
fn component_props_keep_their_order_and_values() {
    let parsed = parse_ok(r#"<div><Card title="Profile" count={3} wide flag=@{is_on} /></div>"#);
    let call = call(&parsed);
    let props: Vec<(String, String)> = call
        .props
        .iter()
        .map(|(p, v)| (p.to_string(), v.to_string()))
        .collect();
    assert_eq!(props[0], ("title".into(), "\"Profile\"".into()));
    assert_eq!(
        props[1],
        (
            "count".into(),
            ":: rahti :: client :: TagLiteral :: __literal (3 , \"{3}\")".into()
        )
    );
    // A bare prop is JSX's boolean shorthand, `wide={true}`.
    assert_eq!(
        props[2],
        (
            "wide".into(),
            ":: rahti :: client :: TagLiteral :: __literal (true , \"{true}\")".into()
        )
    );
    // `@{expr}` is parenthesised so the expression stays one value.
    assert_eq!(props[3], ("flag".into(), "(is_on)".into()));
    assert!(call.children.is_none(), "self-closing passes no children");
}

/// A prop is written as HTML writes it: `for="…"` fills the parameter Rust
/// has to spell `r#for`.
#[test]
fn a_keyword_prop_fills_its_raw_parameter() {
    let parsed = parse_ok(r#"<div><Label for="email" type="button" title="x" /></div>"#);
    let names: Vec<String> = call(&parsed)
        .props
        .iter()
        .map(|(p, _)| p.to_string())
        .collect();
    assert_eq!(names, ["r#for", "r#type", "title"]);
}

/// The markup between a component's tags is written in this template, as it
/// stands, and reads this template's scope.
#[test]
fn component_children_are_written_in_the_writers_template() {
    let parsed = parse_ok(
        r###"<div><Card title="x"><p>{n}</p><b>"b"</b></Card><script>r##"const n = 1;"##</script></div>"###,
    );
    let children = call(&parsed)
        .children
        .as_ref()
        .expect("a tag pair passes children");
    assert_eq!(show(children), "<p>{n}</p><b>b</b>");
    let read = parsed
        .client_code
        .iter()
        .find(|code| code.source == "n")
        .expect("the child's binding is this template's");
    assert_eq!(read.component, None);
}

#[test]
fn empty_children_are_still_children() {
    let parsed = parse_ok(r#"<div><Card></Card></div>"#);
    let children = call(&parsed)
        .children
        .as_ref()
        .expect("a tag pair passes children");
    assert!(children.is_empty());
}

#[test]
fn components_nest() {
    assert_eq!(
        render(r#"<div><Panel title="a"><Badge label="b" /></Panel></div>"#),
        "<div><Panel title=\"a\"><Badge label=\"b\"/></Panel></div>"
    );
}

/// Children are not roots, so the single-root rule does not reach inside
/// them.
#[test]
fn a_component_does_not_disturb_the_outer_root() {
    let parsed = parse_ok(r#"<main><Card><p>"x"</p><i>"y"</i></Card><footer>"y"</footer></main>"#);
    assert!(matches!(parsed.roots.as_slice(), [Root::Element(name, _)] if name == "main"));
}

/// Whether a component renders on the server is its own, so a tag that
/// hands it client code is the compiler's to check (`TakesClientCode`): the
/// tag records it. A native handler is refused here, whatever the
/// component is.
#[test]
fn client_code_on_a_component_tag_is_recorded() {
    let parsed = parse_ok(r#"<div><Button title={label} on_pick={pick} /></div>"#);
    let names: Vec<&str> = call(&parsed)
        .client
        .iter()
        .filter_map(ClientProp::name)
        .collect();
    assert_eq!(names, ["title", "on-pick"]);
    // What it must not catch: Rust values on the tag, and client code in
    // the markup between its tags.
    let parsed = parse_ok(
        r#"<div><Button title="x" count=@{n}><span onclick={save()}>{label}</span></Button></div>"#,
    );
    assert!(call(&parsed).client.is_empty());
}

#[test]
fn static_component_attributes_still_require_an_explicit_attrs_prop() {
    for source in [
        r#"<Button aria-label="Save" />"#,
        r#"<Button data-state=@{state} />"#,
        r#"<Button aria-hidden />"#,
    ] {
        let message = error(source);
        assert!(message.contains("attrs"), "{message}");
    }
}

/// Composition: a template may render another component as its whole
/// output, the way a React component returns another component.
#[test]
fn a_component_tag_may_be_the_root() {
    let parsed = parse_ok(r#"<Card title="x" />"#);
    assert!(matches!(parsed.ops.as_slice(), [Op::Component(_)]));
    assert!(parsed.root_element.is_none());
    assert!(!parsed.renders_document);
}

#[test]
fn a_composition_root_takes_children() {
    let parsed = parse_ok(r#"<Panel title="x"><p>"hi"</p></Panel>"#);
    let children = call(&parsed).children.as_ref().expect("children");
    assert_eq!(show(children), "<p>hi</p>");
}

#[test]
fn a_component_root_beside_an_element_is_rejected() {
    let msg = error(r#"<Card title="x" /><div>"y"</div>"#);
    assert!(msg.contains("single parent element"), "{msg}");
    assert!(msg.contains("<Card>, <div>"), "{msg}");
}

#[test]
fn two_component_roots_are_rejected() {
    let msg = error(r#"<Card /><Badge />"#);
    assert!(msg.contains("single parent element"), "{msg}");
    let msg = error(r#"<Card /><Badge />"#);
    assert!(msg.contains("<Card>, <Badge>"), "{msg}");
}

/// A document's parent element is `<html>`, written literally.
#[test]
fn a_doctype_does_not_precede_a_component_root() {
    let msg = error(r#"<!DOCTYPE html><Card />"#);
    assert!(msg.contains("writes its root element literally"), "{msg}");
    let msg = error(r#"<!DOCTYPE html><Page />"#);
    assert!(msg.contains("writes its root element literally"), "{msg}");
}

/// A component named `Html` is a component, not the document element.
#[test]
fn a_component_named_html_is_not_a_document() {
    let parsed = parse_ok(r#"<Html lang="en" />"#);
    assert!(!parsed.renders_document);
}

#[test]
fn an_unclosed_component_is_reported() {
    assert!(error(r#"<div><Card>"x"</div>"#).contains("`<Card>` is closed by `</div>`"));
    assert!(error(r#"<div><Card>"x"</div>"#).contains("`<Card>` is closed by `</div>`"));
}

#[test]
fn a_mismatched_component_closing_tag_is_reported() {
    assert!(error(r#"<div><Card>"x"</Cards></div>"#).contains("`<Card>` is closed by `</Cards>`"));
}

#[test]
fn an_uppercase_tag_with_a_hyphen_is_refused() {
    let msg = error(r#"<div><My-thing /></div>"#);
    assert!(msg.contains("PascalCase"), "{msg}");
    assert!(msg.contains("`<UserCard>`"), "{msg}");
}

/// A client component is written by its function's name, not the tag the
/// compiler writes for it; `<x-dynamic>` is the runtime's own.
#[test]
fn a_client_components_tag_is_written_by_its_name() {
    let msg = error(r#"<div><x-date-field label="From" /></div>"#);
    assert!(msg.contains("RAHTI_CLIENT_COMPONENT_NAME"), "{msg}");
    assert!(msg.contains("<DateField />"), "{msg}");
    // What it must not catch: a custom element that names no component.
    parse_ok(r#"<div><x-dynamic is={name} /><my-widget></my-widget></div>"#);
}

#[test]
fn a_prop_needs_a_usable_value() {
    assert!(error(r#"<div><Card title= /></div>"#).contains("`title` needs a value"));
}

// ------------------------------------------------------- client components

/// A component's tag passes its Rust props, as written, and hands the
/// browser its `{…}` props, by the attribute names the browser reads.
#[test]
fn a_component_tag_hands_its_client_code_on() {
    let parsed = parse_ok(
        r#"<div><Button variant="outline" count=@{n} on_pick={(v) => pick(v)} wide>"Go"</Button></div>"#,
    );
    assert_eq!(
        show(&parsed.ops),
        r#"<div><Button variant="outline" count=(n) wide={true} on-pick="{(v) =&gt; pick(v)}">Go</Button></div>"#
    );
    let call = call(&parsed);
    let names: Vec<&str> = call.client.iter().filter_map(ClientProp::name).collect();
    assert_eq!(names, ["on-pick"]);
}

/// A self-closing tag is a pair in HTML, which has no self-closing custom
/// element.
#[test]
fn a_self_closing_client_tag_is_written_as_a_pair() {
    let (template, _, _) = client(r#"<div><Spinner /></div>"#, &[]);
    assert_eq!(template, "<div><x-spinner></x-spinner></div>");
}

/// Each `{…}` on the tag is the writer's client code, recorded with the
/// attribute it is written under and the tag it is handed to. A Rust name
/// is the attribute with hyphens. A callback is a function value, so it is
/// an expression, not a handler.
#[test]
fn a_component_tags_bindings_are_named_as_rust_names_them() {
    let parsed = parse_ok(
        r#"<Button aria_pressed={selected} aria_label={label} data_state={state} pp-ref={button} on_select={choose} />"#,
    );
    let written: Vec<(Option<&str>, Option<&str>, ClientKind)> = parsed
        .client_code
        .iter()
        .map(|code| {
            (
                code.attribute.as_deref(),
                code.component.as_deref(),
                code.kind,
            )
        })
        .collect();
    let names: Vec<&str> = written.iter().filter_map(|(name, _, _)| *name).collect();
    assert_eq!(
        names,
        [
            "aria-pressed",
            "aria-label",
            "data-state",
            "pp-ref",
            "on-select"
        ]
    );
    assert!(
        written
            .iter()
            .all(|(_, tag, kind)| *tag == Some("x-button") && *kind == ClientKind::Expression)
    );
    // An HTML name is the parameter's to choose.
    for src in [
        r#"<Button aria-pressed={selected} />"#,
        r#"<Button xlink:href={url} />"#,
    ] {
        let msg = error(src);
        assert!(msg.contains("RAHTI_COMPONENT_ATTRIBUTE"), "{src}: {msg}");
    }
}

/// A tag's children are this template's markup, reading its scope.
#[test]
fn a_component_tags_children_are_the_writers() {
    let parsed = parse_ok(
        r###"<main><Card><h2>{heading}</h2><p>"body"</p></Card><script>r##"const heading = "Hi";"##</script></main>"###,
    );
    let call = call(&parsed);
    assert_eq!(
        show(call.children.as_ref().expect("children")),
        r#"<h2>{heading}</h2><p>body</p>"#
    );
    let heading = parsed
        .client_code
        .iter()
        .find(|code| code.source == "heading")
        .expect("the child's binding");
    assert_eq!(heading.component, None);
}

/// Everything on a component's tag is a prop, so a native handler there
/// handles nothing; the refusal names the callback to declare and write.
#[test]
fn a_native_handler_on_a_component_tag_is_refused() {
    let msg = error(r#"<div><Picker onclick={choose()} /></div>"#);
    assert!(msg.contains("RAHTI_HANDLER_ON_COMPONENT"), "{msg}");
    assert!(msg.contains("on_click: ::rahti::client::Callback"), "{msg}");
    assert!(msg.contains("on_click={(value) => …}"), "{msg}");
    assert!(msg.contains("pp.props.onClick?.(value)"), "{msg}");
    assert!(
        error(r#"<div><Picker pp-onclick={choose()} /></div>"#)
            .contains("RAHTI_HANDLER_ON_COMPONENT")
    );

    // What it must not catch: a callback, a prop whose name starts with `on`
    // given a value that is no code, and a handler between the tags.
    parse_ok(
        r#"<div><Picker on_pick={choose} online=@{online} once="yes"><button onclick={choose()}>"x"</button></Picker></div>"#,
    );
}

/// A callback is client code, and a prop is written once.
#[test]
fn a_client_tags_props_are_refused_where_they_cannot_work() {
    let msg = error(r#"<div><Picker on_pick="choose()" /></div>"#);
    assert!(msg.contains("RAHTI_QUOTED_HANDLER"), "{msg}");
    let msg = error(r#"<div><Picker on_pick=@{handler} /></div>"#);
    assert!(msg.contains("RAHTI_SERVER_HANDLER"), "{msg}");
    let msg = error(r#"<div><Picker label="a" label="b" /></div>"#);
    assert!(msg.contains("written twice"), "{msg}");
    let msg = error(r#"<div><Picker label="Hi @{name}" /></div>"#);
    assert!(msg.contains("RAHTI_SERVER_VALUE_IN_TEXT"), "{msg}");
}

/// `<x-dynamic>` renders the component its `is` prop names.
#[test]
fn a_dynamic_tag_names_its_component() {
    assert_eq!(
        render(r#"<div><x-dynamic is={tab} rows={rows} /></div>"#),
        r#"<div><x-dynamic is="{tab}" rows="{rows}"></x-dynamic></div>"#
    );
    render(r#"<div><x-dynamic is="x-grid" /></div>"#);
    let msg = error(r#"<div><x-dynamic rows={rows} /></div>"#);
    assert!(msg.contains("RAHTI_DYNAMIC_IS"), "{msg}");
}

/// The browser's parser moves a custom element out of these three, so a
/// component there must render on the server: its call says so, for the
/// compiler to check.
#[test]
fn a_component_where_the_parser_moves_it_must_render_on_the_server() {
    let container = |src: &str| {
        let parsed = parse_ok(src);
        fn find(ops: &[Op]) -> Option<&ComponentCall> {
            ops.iter().find_map(|op| match op {
                Op::Component(call) => Some(call),
                _ => None,
            })
        }
        find(&parsed.ops).and_then(|call| call.server_only.clone())
    };
    for (src, name) in [
        (r#"<select><Choice value="a" /></select>"#, "select"),
        (
            r#"<select><optgroup label="g"><Choice /></optgroup></select>"#,
            "optgroup",
        ),
        (r#"<table><colgroup><Col /></colgroup></table>"#, "colgroup"),
    ] {
        assert_eq!(
            container(src),
            Some(ServerOnly::Container(name.to_string())),
            "{src}"
        );
    }
    // What it must not catch: a tag beside them or in a table's cells.
    assert_eq!(
        container(r#"<form><select><option value="a">"A"</option></select><Hint /></form>"#),
        None
    );
    assert_eq!(
        container(r#"<table><tbody><tr><td><Cell /></td></tr></tbody></table>"#),
        None
    );
}

#[test]
fn a_client_tag_needs_a_name() {
    let msg = error(r#"<div><x- /></div>"#);
    assert!(
        msg.contains("names no component") || msg.contains("expected a name"),
        "{msg}"
    );
}

// --------------------------------------------------------------- kinds

/// A template is a route file's, a client component, or server markup, by
/// where it is written and what it holds.
#[test]
fn a_template_is_a_route_file_a_client_component_or_server_markup() {
    let kind_of = |src: &str, file: &str| kind(file, &parse_ok(src));
    for file in [
        "src/app/page.rs",
        "src/app/users/[id]/layout.rs",
        "src\\app\\error.rs",
        "src/app/not-found.rs",
        "src/app/users/loading.rs",
    ] {
        assert_eq!(kind_of(r#"<main>"x"</main>"#, file), Kind::Route, "{file}");
    }
    assert_eq!(
        kind_of(
            r####"@component Card <div><script>r##"const a = 1;"##</script></div>"####,
            "src/components/card.rs"
        ),
        Kind::Client
    );
    assert_eq!(
        kind_of(
            r#"@component Card <div>{pp.props.title}</div>"#,
            "src/components/card.rs"
        ),
        Kind::Client
    );
    assert_eq!(
        kind_of(
            r#"@component Card <div>@{children}</div>"#,
            "src/components/card.rs"
        ),
        Kind::Server
    );
    // A component written in a route file is still a component.
    assert_eq!(
        kind_of(r#"@component Card <div>"x"</div>"#, "src/app/page.rs"),
        Kind::Server
    );
    // A helper's template, and one placed inline, render where they are
    // placed.
    assert_eq!(kind_of(r#"<li>"x"</li>"#, "src/helpers.rs"), Kind::Server);
    let inline = parse(TokenStream::from_str("@inline <li>{x}</li>").unwrap())
        .ok()
        .expect("the template parses");
    assert_eq!(kind("src/app/page.rs", &inline), Kind::Server);
}

/// A client component's markup is sent once, so what differs per tag is a
/// prop: `@{label}` reads the parameter, and any other `@{…}` is worked out
/// where the tag renders. Its script is sent as written, so a server value
/// there, or a spread of server attributes, is refused.
#[test]
fn a_client_component_reads_its_parameters_as_props() {
    for src in [
        r#"@component Badge <span title=@{label}>@{label}{pp.props.x}</span>"#,
        r#"@component Badge <span>@{children}<Icon />@{format!("{n}")}{pp.props.x}</span>"#,
        r#"@component Badge <span><Chip count=@{n} />{pp.props.x}</span>"#,
        r####"@component Badge <span><script>r##"const a = @{n};"##</script></span>"####,
    ] {
        accepted_as(src, "src/components/badge.rs");
    }
    for (src, written) in [
        (
            r#"@component Badge <span @{..attrs}>{pp.props.x}</span>"#,
            "`@{..attrs}`",
        ),
        (
            r#"@component Badge <span><script type="application/json">@{n}</script>{pp.props.x}</span>"#,
            "`@{…}`",
        ),
    ] {
        let msg = rejected_as(src, "src/components/badge.rs");
        assert!(msg.contains("RAHTI_SERVER_VALUE_IN_CLIENT"), "{src}: {msg}");
        assert!(msg.contains(written), "{src}: {msg}");
    }
}

/// `@{…}` inside a client component's `<script>` becomes its prop (`pp.props.name`
/// for a parameter, `pp.props.rahtiValue0` for a computed expression), its hash
/// key updates to match, and no `pp-data` is emitted.
#[test]
fn a_client_components_script_server_values_become_props() {
    let mut parsed = parse_ok(
        r####"<div><script>r##"const a = @{user_name}; const b = @{ui};"##</script></div>"####,
    );
    let params = vec!["user_name".to_string()];
    let values = into_client(&mut parsed.ops, &params, &mut parsed.client_code);
    let template = show(&parsed.ops);
    let computed: Vec<String> = values.computed.iter().map(ToString::to_string).collect();
    assert_eq!(computed, ["ui"]);
    let script = parsed
        .client_code
        .iter()
        .find(|s| s.kind == ClientKind::Script)
        .expect("script registered");
    assert_eq!(
        script.source,
        "const a = pp.props.userName; const b = pp.props.rahtiValue0;"
    );
    assert!(
        template.contains(&format!("pp-script=\"{}\"", script.key)),
        "{template}"
    );
    assert!(!template.contains("pp-data"), "{template}");
}

/// `@{user_name}` is `{pp.props.userName}`, any other `@{…}` the next
/// computed prop, `@{children}` the slot, and each binding written is
/// registered as the writer's own would be.
#[test]
fn a_client_components_server_values_become_props() {
    let (template, values, code) = client(
        r#"<p title=@{user_name}>@{user_name}" "@{initials(user_name)}@{children}</p>"#,
        &["user_name"],
    );
    assert_eq!(
        template,
        r#"<p title="{pp.props.userName}">{pp.props.userName} {pp.props.rahtiValue0}<slot></slot></p>"#
    );
    let computed: Vec<String> = values.computed.iter().map(ToString::to_string).collect();
    assert_eq!(computed, ["initials (user_name)"]);
    let keys: Vec<&str> = code.iter().map(|code| code.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "pp.props.userName",
            "pp.props.userName",
            "pp.props.rahtiValue0"
        ]
    );
    assert!(code.iter().all(|code| code.kind == ClientKind::Expression));
}

/// A component placed in a client component's markup is its tag: a string
/// literal is its text, a number a binding of itself, a parameter its prop,
/// and the call is noted for the function to check.
#[test]
fn a_component_in_a_client_components_markup_is_its_tag() {
    let (template, values, _) = client(
        r#"<div><Chip label="New" count={3} name=@{name} total=@{rows.len()} on_pick={pick} aria_label={tip} key={id} /></div>"#,
        &["name"],
    );
    assert_eq!(
        template,
        r#"<div><x-chip label="New" count="{3}" name="{pp.props.name}" total="{pp.props.rahtiValue0}" on-pick="{pick}" aria-label="{tip}" key="{id}"></x-chip></div>"#
    );
    let [call] = values.nested.as_slice() else {
        panic!("one nested call: {:?}", values.nested);
    };
    assert_eq!(call.name.to_string(), "Chip");
    assert!(call.instance && call.client_only);
    assert_eq!(call.computed, 0..1);
    let props: Vec<String> = call
        .props
        .iter()
        .map(|(prop, _)| prop.to_string())
        .collect();
    assert_eq!(props, ["label", "count", "name", "total"]);
    // Each `{…}` prop is a binding, a callback or not; `key` is the tag's.
    let bindings: Vec<String> = call.bindings.iter().map(ToString::to_string).collect();
    assert_eq!(bindings, ["on_pick", "aria_label"]);
}

/// What it must not catch: server values in a route file and in server
/// markup, and a client component that reads what its tag is given.
#[test]
fn server_values_outside_client_components_are_accepted() {
    accepted_as(
        r####"<main>@{title}<p title=@{t}>{n}</p><Card /><Chip count=@{n} /><script>r##"const n = @{count};"##</script></main>"####,
        "src/app/page.rs",
    );
    accepted_as(
        r#"@component Card <section class=@{class}>@{children}</section>"#,
        "src/components/card.rs",
    );
    accepted_as(
        r####"@component Badge <span title={pp.props.title}>@{children}<Chip /><script>r##"const [on] = pp.state(false);"##</script></span>"####,
        "src/components/badge.rs",
    );
}

/// A `<script>` belongs to a file; markup placed elsewhere has none.
#[test]
fn a_script_in_server_markup_is_refused() {
    let msg = rejected_as(
        r####"<div><script>r##"const a = 1;"##</script></div>"####,
        "src/helpers.rs",
    );
    assert!(msg.contains("RAHTI_SCRIPT_IN_SERVER_MARKUP"), "{msg}");
    accepted_as(
        r####"<div><script type="application/json">r##"{}"##</script>{x}</div>"####,
        "src/helpers.rs",
    );
    accepted_as(
        r####"<div><script>r##"const a = 1;"##</script></div>"####,
        "src/app/page.rs",
    );
}

/// A `loading.rs` is shown as written while its page is on its way.
#[test]
fn a_loading_file_is_markup_and_nothing_to_run() {
    for (src, what) in [
        (r#"<p>{message}</p>"#, "a binding"),
        (r#"<button onclick={go()}>"x"</button>"#, "a handler"),
        (
            r####"<div><script>r##"const a = 1;"##</script></div>"####,
            "a `<script>`",
        ),
    ] {
        let msg = rejected_as(src, "src/app/users/loading.rs");
        assert!(msg.contains("RAHTI_LOADING_CODE"), "{src}: {msg}");
        assert!(msg.contains(what), "{src}: {msg}");
    }
    accepted_as(
        r####"<p class="loading">"Loading…"<style>r##".loading { opacity: .5 }"##</style></p>"####,
        "src/app/users/loading.rs",
    );
    // The same markup is a page's to run.
    accepted_as(r#"<p>{message}</p>"#, "src/app/users/page.rs");

    // A component's tag is the compiler's to check: there it must be a
    // server component.
    let mut parsed = parse_ok(r#"<div><Spinner><Dot /></Spinner></div>"#);
    mark_server_only(&mut parsed.ops);
    let call = call(&parsed);
    assert_eq!(call.server_only, Some(ServerOnly::Loading));
    let Some(Op::Component(inner)) = call.children.as_ref().and_then(|children| children.first())
    else {
        panic!("a nested call");
    };
    assert_eq!(inner.server_only, Some(ServerOnly::Loading));
}

/// The runtime mounts a route file's template and a client component whole:
/// one element. Server markup may be several siblings.
#[test]
fn a_fragment_is_server_markups_root_only() {
    let msg = rejected_as(r#"<><h1>"a"</h1><p>"b"</p></>"#, "src/app/page.rs");
    assert!(msg.contains("RAHTI_ONE_ROOT"), "{msg}");
    let msg = rejected_as(
        r#"@component Pair <><b>{pp.props.a}</b><i>"b"</i></>"#,
        "src/components/pair.rs",
    );
    assert!(msg.contains("RAHTI_ONE_ROOT"), "{msg}");
    accepted_as(r#"<><li>"a"</li><li>"b"</li></>"#, "src/helpers.rs");
}

// --------------------------------------------------------------- fragments

/// `<>…</>` — several roots for one template, written where it is placed with
/// nothing around them.
#[test]
fn a_fragment_wraps_several_roots() {
    assert_eq!(
        render(r#"<><h1>"a"</h1><p>"b"</p></>"#),
        "<h1>a</h1><p>b</p>"
    );
    let parsed = parse_ok(r#"<><p>"x"</p></>"#);
    assert!(matches!(parsed.roots.as_slice(), [Root::Fragment(_)]));
    assert!(!parsed.renders_document);
}

#[test]
fn an_empty_fragment_is_allowed() {
    assert_eq!(render(r#"<></>"#), "");
}

/// Interpolation, bindings and scripts are ordinary fragment children.
#[test]
fn a_fragment_holds_any_node() {
    let parsed = parse_ok(r###"<><p>@{title}</p><script>r##"const a = 1;"##</script></>"###);
    assert!(parsed.ops.iter().any(|op| matches!(op, Op::Text(_))));
    let out = show(&parsed.ops);
    assert!(
        out.starts_with("<p>@{title}</p><script pp-script=\"s"),
        "{out}"
    );
    assert!(out.ends_with("\"></script>"), "{out}");
    assert_eq!(script_source(&parsed), "const a = 1;");
}

#[test]
fn a_fragment_beside_another_root_is_rejected() {
    let msg = error(r#"<><p>"a"</p></><div>"b"</div>"#);
    assert!(msg.contains("single parent element"), "{msg}");
    assert!(msg.contains("<>…</>, <div>"), "{msg}");
}

/// Inside an element, siblings need no wrapper, so the form is a mistake —
/// or a literal `<` — and both readings are answered. Between a component's
/// tags it is the children, written out.
#[test]
fn a_fragment_inside_an_element_is_rejected() {
    let msg = error(r#"<div><><p>"a"</p></></div>"#);
    assert!(msg.contains("a fragment is a template's root"), "{msg}");
    assert!(msg.contains("&lt;"), "{msg}");

    assert_eq!(
        render(r#"<div><Panel><><p>"a"</p><p>"b"</p></></Panel></div>"#),
        "<div><Panel><p>a</p><p>b</p></Panel></div>"
    );
    // Only directly between the tags.
    let msg = error(r#"<div><Panel><p><>"a"</></p></Panel></div>"#);
    assert!(msg.contains("a fragment is a template's root"), "{msg}");
}

#[test]
fn an_unclosed_fragment_is_reported() {
    assert!(error(r#"<><p>"a"</p>"#).contains("`<>` is never closed"));
}

// ------------------------------------------------------------- single root

#[test]
fn two_root_elements_are_rejected() {
    let msg = error(r#"<h1>"a"</h1><p>"b"</p>"#);
    assert!(msg.contains("single parent element"), "{msg}");
    assert!(msg.contains("<h1>, <p>"), "{msg}");
}

#[test]
fn text_outside_the_root_is_rejected() {
    assert!(error(r#""hello "<p>"a"</p>"#).contains("sits outside the parent element"));
}

#[test]
fn interpolation_outside_the_root_is_rejected() {
    assert!(error(r#"@{title}<p>"a"</p>"#).contains("`@{expr}`"));
    assert!(error(r#"{count}<p>"a"</p>"#).contains("`{expr}`"));
}

#[test]
fn children_outside_the_root_are_rejected() {
    assert!(error(r#"@{children}<p>"a"</p>"#).contains("`@{children}`"));
}

#[test]
fn an_empty_block_is_rejected() {
    assert!(error("").contains("empty"));
}

/// The prologue is not an element, so it does not count against the rule.
#[test]
fn a_doctype_may_precede_the_root() {
    assert_eq!(
        render(r#"<!DOCTYPE html><html>"x"</html>"#),
        "<!DOCTYPE html><html>x</html>"
    );
}

// ------------------------------------------------------------------ errors

#[test]
fn unclosed_element() {
    assert!(error(r#"<div><p>"a"</p>"#).contains("`<div>` is never closed"));
}

#[test]
fn mismatched_closing_tag() {
    assert!(error(r#"<div>"a"</span>"#).contains("`<div>` is closed by `</span>`"));
}

#[test]
fn closing_tag_without_an_opening_one() {
    assert!(
        error(r#"<div>"a"</div></div>"#).contains("closing tag without a matching opening tag")
    );
}

#[test]
fn unterminated_tag() {
    assert!(error(r#"<div class="a""#).contains("unterminated tag"));
}

/// A `<` that opens nothing is text, and is escaped on the way out.
#[test]
fn a_less_than_sign_before_a_space_is_text() {
    assert_eq!(render(r#"<p>"a < 2"</p>"#), "<p>a &lt; 2</p>");
}

/// `a <b` opens the tag `<b`, exactly as in HTML, which is never closed
/// here. A literal `<` before a letter is written `&lt;`.
#[test]
fn a_less_than_sign_before_a_word_opens_a_tag() {
    let msg = error(r#"<p>"a "<b</p>"#);
    assert!(msg.contains("attribute name"), "{msg}");
    assert_eq!(render(r#"<p>"a &lt;b"</p>"#), "<p>a &lt;b</p>");
}

#[test]
fn attribute_without_a_usable_value() {
    assert!(error(r#"<div class=>"x"</div>"#).contains("`class` needs a string literal"));
}

/// A literal value is a string. A number or a character written bare is
/// refused with the quoted value, and a string in either Rust form is not.
#[test]
fn an_unquoted_literal_attribute_is_refused_with_the_quoted_one() {
    for (written, quoted) in [
        ("<rect width=100></rect>", "`width=\"100\"`"),
        ("<input step=0.5 />", "`step=\"0.5\"`"),
        ("<td align='c'></td>", "`align=\"'c'\"`"),
    ] {
        let msg = error(written);
        assert!(msg.contains("has no quotes"), "{msg}");
        assert!(msg.contains(&format!("Write {quoted}.")), "{msg}");
    }
    assert_eq!(
        render(r##"<rect width="100" pattern=r"\d+" title=r#"a "b""#></rect>"##),
        r#"<rect width="100" pattern="\d+" title="a &quot;b&quot;"></rect>"#
    );
}

#[test]
fn unclosed_script() {
    assert!(error(r###"<script>r##"const a = 1;"##"###).contains("never closed"));
}

#[test]
fn unterminated_doctype() {
    assert!(error(r#"<!DOCTYPE html"#).contains("unterminated doctype"));
}

// -------------------------------------------------- naming a block by hand

/// The runtime names its own elements, so a hand-written name is refused
/// with the tag that does the naming.
#[test]
fn a_hand_written_component_name_is_refused() {
    let msg = error(r#"<div pp-component="my_block">"x"</div>"#);
    assert!(msg.contains("RAHTI_RUNTIME_ATTRIBUTE"), "{msg}");
    assert!(msg.contains("`pp-for`"), "{msg}");
}

/// `#[component]` writes this in front of the markup; nobody types it.
#[test]
fn the_component_directive_names_the_block() {
    let parsed = parse_ok(r#"@component user_card_3b91f0ae <article>"x"</article>"#);
    assert_eq!(
        parsed.forced_component.as_deref(),
        Some("user_card_3b91f0ae")
    );
    assert_eq!(show(&parsed.ops), "<article>x</article>");
}

/// `html!` writes `@inline` in front of a template it finds in a server
/// value of the block's own markup, and reads that template's code with the
/// block's; nobody types the directive.
#[test]
fn a_template_in_a_server_value_of_the_blocks_markup_is_marked_inline() {
    let written = |parsed: &Parsed| show(&parsed.ops).replace(' ', "");
    let parsed = parse_ok(
        r#"<ul>@{if admin { html! { <li onclick={pick()}>{tick}</li> } } else { Html::empty() }}</ul>"#,
    );
    assert!(
        written(&parsed).contains("html!{@inline<li"),
        "{}",
        written(&parsed)
    );
    let read: Vec<&str> = parsed
        .nested_code
        .iter()
        .map(|code| code.source.as_str())
        .collect();
    assert_eq!(read, ["pick()", "tick"]);
    // The block's own code is its own: nothing the page runs is added.
    assert!(parsed.client_code.is_empty());
    assert!(!parsed.has_client_code);

    // The loops the value is written in come before the template's own.
    let parsed = parse_ok(
        r#"<ul><template pp-for="row in rows"><li key={row.id}>@{html! { <template pp-for="cell in row.cells"><b key={cell.id}>{cell.v}</b></template> }}</li></template></ul>"#,
    );
    let cell = parsed
        .nested_code
        .iter()
        .find(|code| code.source == "cell.v")
        .expect("the nested binding is read");
    assert_eq!(cell.loops, ["row in rows", "cell in row.cells"]);

    // A template with a script is not read with this one: it is refused as
    // server markup holding a script.
    let parsed = parse_ok(
        r####"<div>@{html! { <p>{own}<script>r##"const own = 1;"##</script></p> }}</div>"####,
    );
    assert!(
        written(&parsed).contains("html!{@inline<p"),
        "{}",
        written(&parsed)
    );
    assert!(parsed.nested_code.is_empty());

    // Between a component's tags the template is still written here, and
    // reads this template's scope.
    let parsed = parse_ok(r#"<div><Frame>@{html! { <p>{tick}</p> }}</Frame></div>"#);
    let read: Vec<&str> = parsed
        .nested_code
        .iter()
        .map(|code| code.source.as_str())
        .collect();
    assert_eq!(read, ["tick"]);

    // A prop or an attribute value is a value the component or element
    // places, and is left as written.
    for src in [
        r#"<div><Frame body=@{html! { <p>{tick}</p> }} /></div>"#,
        r#"<div title=@{html! { <p>{tick}</p> }}></div>"#,
    ] {
        let parsed = parse_ok(src);
        assert!(parsed.nested_code.is_empty(), "{src}");
    }
}

#[test]
fn the_inline_directive_is_read_before_the_markup() {
    let parsed = parse(TokenStream::from_str("@inline <p>{tick}</p>").unwrap())
        .ok()
        .expect("the template parses");
    assert!(parsed.inline);
    assert_eq!(show(&parsed.ops), "<p>{tick}</p>");
    assert!(!parse_ok("<p>{tick}</p>").inline);
}

/// The root element's attributes are recorded, for the checks that need to
/// know what a component's root is written with.
#[test]
fn the_root_elements_attributes_are_recorded() {
    let parsed = parse_ok(r#"<article class="card" id=@{id} hidden={!open}>"x"</article>"#);
    let (names, spreads) = parsed.root_element.expect("the root is an element");
    assert_eq!(names, ["class", "id", "hidden"]);
    assert!(spreads.is_empty());

    let parsed = parse_ok(r#"<article @{..attrs} class="card">"x"</article>"#);
    let (names, spreads) = parsed.root_element.expect("the root is an element");
    assert_eq!(names, ["class"]);
    assert_eq!(spreads, ["attrs"]);

    // Only the root: an element inside it is not recorded.
    let parsed = parse_ok(r#"<main><article class="card">"x"</article></main>"#);
    let (names, _) = parsed.root_element.expect("the root is an element");
    assert!(names.is_empty());
}

// --------------------------------------------------------- string literals

#[test]
fn unquote_reads_escapes() {
    assert_eq!(unquote("\"a\\nb\"").unwrap(), "a\nb");
    assert_eq!(unquote("\"a\\tb\"").unwrap(), "a\tb");
    assert_eq!(unquote("\"a\\\\b\"").unwrap(), "a\\b");
    assert_eq!(unquote("\"a\\\"b\"").unwrap(), "a\"b");
    assert_eq!(unquote("\"\\x41\"").unwrap(), "A");
    assert_eq!(unquote("\"\\u{1F600}\"").unwrap(), "\u{1F600}");
}

/// A backslash before a newline swallows the indentation that follows.
#[test]
fn unquote_folds_a_line_continuation() {
    assert_eq!(unquote("\"a\\\n    b\"").unwrap(), "ab");
}

#[test]
fn unquote_reads_raw_strings() {
    assert_eq!(unquote("r\"a\\nb\"").unwrap(), "a\\nb");
    assert_eq!(unquote("r#\"a \"b\" c\"#").unwrap(), "a \"b\" c");
    assert_eq!(unquote("r##\"a \"# b\"##").unwrap(), "a \"# b");
}

#[test]
fn unquote_rejects_what_is_not_a_string() {
    assert_eq!(unquote("42"), None);
    assert_eq!(unquote("\""), None);
}

// ------------------------------------------------------------- escaping

#[test]
fn entity_len_measures_a_reference() {
    assert_eq!(entity_len("&amp;"), Some(5));
    assert_eq!(entity_len("&nbsp; rest"), Some(6));
    assert_eq!(entity_len("&#160;"), Some(6));
    assert_eq!(entity_len("&#x2014;"), Some(8));
    assert_eq!(entity_len("&#X2014;"), Some(8));
}

#[test]
fn entity_len_rejects_what_is_not_one() {
    assert_eq!(entity_len("&amp"), None, "no semicolon");
    assert_eq!(entity_len("&;"), None, "no name");
    assert_eq!(entity_len("& amp;"), None, "a bare ampersand");
    assert_eq!(entity_len("&#;"), None, "no digits");
    assert_eq!(entity_len("&#xzz;"), None, "not hexadecimal");
}

#[test]
fn escape_text_leaves_ordinary_characters_alone() {
    assert_eq!(escape_text("Ada & Ada"), "Ada &amp; Ada");
    assert_eq!(escape_text("héllo — ok"), "héllo — ok");
    assert_eq!(
        escape_text("\"quoted\""),
        "\"quoted\"",
        "text position keeps quotes"
    );
}

#[test]
fn escape_attr_covers_the_quote() {
    assert_eq!(escape_attr("a\"b"), "a&quot;b");
    assert_eq!(escape_attr("<&>"), "&lt;&amp;&gt;");
    assert_eq!(
        escape_attr("&amp;"),
        "&amp;amp;",
        "an attribute escapes unconditionally"
    );
}

// ---------------------------------------------- server values in client code

/// A server value as a native handler: the browser decodes the HTML escaping
/// before the handler runs, so the value could end its string and execute.
#[test]
fn a_server_value_cannot_be_a_handler() {
    for src in [
        r#"<button onclick=@{handler}>"x"</button>"#,
        r#"<form onsubmit={save(event)} onclick=@{handler}>"x"</form>"#,
    ] {
        let msg = error(src);
        assert!(
            msg.contains("makes a server value a JavaScript handler"),
            "{msg}"
        );
        assert!(msg.contains("@{name}"), "{msg}");
    }
}

/// `@{…}` inside a client binding is copied through as browser source, never
/// interpolated — in text, in an attribute, nested in a call, or in a
/// handler.
#[test]
fn a_server_value_inside_client_code_is_refused() {
    for src in [
        "<p>{greet(@{name})}</p>",
        r#"<p title={label + @{suffix}}>"x"</p>"#,
        r#"<button onclick={pick(@{id})}>"x"</button>"#,
        "<p>{items.filter((i) => i.id === @{id})}</p>",
    ] {
        let msg = error(src);
        assert!(msg.contains("is not interpolated"), "{src}: {msg}");
    }
}

/// The refusals must not catch the ordinary forms around them.
#[test]
fn server_values_beside_client_code_still_parse() {
    parse_ok(r#"<button onclick={pick(id)} title=@{name}>@{label}</button>"#);
    parse_ok(r#"<p data-email="a@b.c" on-select={choose}>{user.email}</p>"#);
    parse_ok(r#"<input value={draft} oninput={setDraft(event.target.value)} />"#);
}

// ---------------------------------------------------------------- context

/// A context provider is `<Theme.Provider>`, written with its case, as the
/// runtime reads it; the dot is part of the tag name, closing tag included.
#[test]
fn a_context_provider_tag_keeps_its_dotted_name() {
    let out =
        render(r#"<section><Theme.Provider value={theme}><p>"in"</p></Theme.Provider></section>"#);
    assert!(out.contains(r#"<Theme.Provider value="{theme}">"#), "{out}");
    assert!(out.contains("</Theme.Provider>"), "{out}");
    // It is an element, not a server component call.
    let parsed = parse_ok(r#"<section><Theme.Provider value={theme}></Theme.Provider></section>"#);
    assert!(!parsed.ops.iter().any(|op| matches!(op, Op::Component(_))));
    render(r#"<section><theme.provider value={theme}></theme.provider></section>"#);
}

/// The only dotted tag is a provider.
#[test]
fn a_dotted_tag_that_is_no_provider_is_refused() {
    let msg = error(r#"<section><Theme.Value value={theme}></Theme.Value></section>"#);
    assert!(msg.contains("RAHTI_DOTTED_TAG"), "{msg}");
    assert!(msg.contains("<Theme.Provider value={theme}>"), "{msg}");
}

#[test]
fn a_provider_tag_must_close_with_the_same_name() {
    error(r#"<section><Theme.Provider value={theme}></Theme></section>"#);
}

// ------------------------------------------------- authoring refusals

fn refusal(src: &str) -> String {
    let stream = match template(src) {
        Ok(tokens) => tokens,
        Err(msg) => return msg,
    };
    match parse(stream) {
        Ok(_) => panic!("expected `{src}` to be refused"),
        Err(err) => err.msg,
    }
}

/// A binding renders text; JSX markup inside one is refused with the
/// PulsePoint form to write instead.
#[test]
fn jsx_markup_in_a_binding_is_refused() {
    for src in [
        "<div>{open && <p>hi</p>}</div>",
        "<ul>{items.map(i => <li>{i}</li>)}</ul>",
        "<div>{open ? <br/> : null}</div>",
        r#"<div title={open && <b>x</b>}></div>"#,
    ] {
        let msg = refusal(src);
        assert!(msg.contains("renders text, never elements"), "{src}: {msg}");
        assert!(msg.contains("pp-for"), "{msg}");
    }
}

/// Comparisons, arrows, division and strings are ordinary JavaScript.
#[test]
fn ordinary_expressions_are_not_mistaken_for_jsx() {
    for src in [
        "<p>{a < b ? \"less\" : \"more\"}</p>",
        "<p>{a <= b && c >= d}</p>",
        "<p>{(total / 2) > limit}</p>",
        "<p>{items.filter((i) => i.done).length}</p>",
        "<p>{\"</not a tag>\"}</p>",
        "<p hidden={count < max}></p>",
    ] {
        parse_ok(src);
    }
}

#[test]
fn jsx_attribute_names_are_refused_with_the_html_name() {
    for (src, html) in [
        ("<div className=\"card\"></div>", "class"),
        ("<label htmlFor=\"x\"></label>", "for"),
        ("<button onClick={save()}></button>", "onclick"),
        ("<input defaultValue={name} />", "value=\"…\""),
        ("<input defaultChecked={on} />", "checked"),
    ] {
        let msg = refusal(src);
        assert!(msg.contains(&format!("write `{html}`")), "{src}: {msg}");
    }
    assert!(refusal(r#"<div dangerouslySetInnerHTML={x}></div>"#).contains("Html::from_raw"));
}

/// SVG's camelCase attributes are real HTML, not JSX.
#[test]
fn svg_attributes_keep_their_case() {
    parse_ok(r#"<svg viewBox="0 0 10 10" preserveAspectRatio="none"></svg>"#);
}

#[test]
fn invented_directives_are_refused() {
    for (directive, hint) in [
        ("pp-if", "hidden={…}"),
        ("pp-show", "hidden={…}"),
        ("pp-model", "oninput"),
        ("pp-class", "class={…}"),
        ("pp-key", "key={…}"),
    ] {
        let msg = refusal(&format!(r#"<div {directive}={{x}}></div>"#));
        assert!(
            msg.contains("is not a PulsePoint directive"),
            "{directive}: {msg}"
        );
        assert!(msg.contains(hint), "{directive}: {msg}");
    }
}

#[test]
fn pp_for_goes_only_on_a_template() {
    let msg = refusal(r#"<ul><li pp-for="item in items">{item}</li></ul>"#);
    assert!(msg.contains("only on a `<template>`"), "{msg}");
    parse_ok(r#"<ul><template pp-for="item in items"><li key={item}>{item}</li></template></ul>"#);
}

#[test]
fn a_style_object_is_refused_for_css_text() {
    let msg = refusal(r#"<p style={{color: "red"}}></p>"#);
    assert!(msg.contains("takes CSS text, not an object"), "{msg}");
    assert_eq!(
        render(r#"<p style={"color: " + color}></p>"#),
        r#"<p style="{&quot;color: &quot; + color}"></p>"#
    );
}

// ------------------------------------------------------------ the token form

/// A template is markup written as tokens. A whole page in one raw string is
/// refused with the form to write instead.
#[test]
fn a_string_template_is_refused() {
    let msg = error(r###"r##"<section class="page">Hello</section>"##"###);
    assert!(msg.contains("written as tokens, not a string"), "{msg}");
    assert!(msg.contains("<script>r##"), "{msg}");
}

/// A `<script>` or `<style>` body is one raw string; JavaScript written as
/// tokens is refused, because the Rust lexer cannot carry it.
#[test]
fn a_token_written_body_is_refused() {
    for src in [
        r#"<section><script>const n = 1;</script></section>"#,
        r#"<section><style>.a { color: red; }</style></section>"#,
    ] {
        let msg = error(src);
        assert!(msg.contains("body is one raw string"), "{src}: {msg}");
    }
}

/// The raw body reaches the browser exactly as written: single quotes,
/// template literals and comments are JavaScript, not Rust.
#[test]
fn a_raw_body_is_written_as_it_is() {
    let out = script_source(&parse_ok(
        r###"<section><script>r##"
            // a comment
            const label = 'it\'s';
            const greeting = `hi ${label}`;
        "##</script></section>"###,
    ));
    assert!(out.contains("// a comment"), "{out}");
    assert!(out.contains(r"const label = 'it\'s';"), "{out}");
    assert!(out.contains("`hi ${label}`"), "{out}");
}

/// A handler is client code, so it is a `{…}` binding — on an element, and
/// as a callback on a component's tag. A quoted handler is refused with that
/// form.
#[test]
fn a_quoted_handler_is_refused() {
    for (src, write) in [
        (
            r#"<button onclick="save()">"Save"</button>"#,
            "onclick={save()}",
        ),
        (
            r#"<div><Button on_pick="save()" /></div>"#,
            "on-pick={save()}",
        ),
    ] {
        let msg = error(src);
        assert!(msg.contains("write it as a binding"), "{src}: {msg}");
        assert!(msg.contains(write), "{src}: {msg}");
    }
}

/// A binding's JavaScript reaches the page as the author spelled it, spacing
/// and all — the token's own source, not a respaced token stream.
#[test]
fn a_binding_keeps_its_source_spelling() {
    let out = render(r#"<p class={open ? "a" : "b"} hidden={!open}>{items.length+1}</p>"#);
    assert!(
        out.contains(r#"class="{open ? &quot;a&quot; : &quot;b&quot;}""#),
        "{out}"
    );
    assert!(out.contains(r#"hidden="{!open}""#), "{out}");
    assert!(out.contains("{items.length+1}"), "{out}");
}

/// Quoted text is verbatim, apostrophes included.
#[test]
fn text_is_one_quoted_string() {
    assert_eq!(render(r#"<p>"It's here."</p>"#), "<p>It's here.</p>");
    assert_eq!(
        render(r#"<p>"Clicked "{count}" times"</p>"#),
        "<p>Clicked {count} times</p>"
    );
}

/// Words without quotes, a number, and strings side by side are refused with
/// the one string to write, the space beside a tag inside it.
#[test]
fn unquoted_text_is_refused_with_the_string_to_write() {
    for (src, write) in [
        ("<p>Hello world</p>", r#"write `"Hello world"`"#),
        ("<p>Hello, <b></b></p>", r#"write `"Hello, "`"#),
        ("<p>123</p>", r#"write `"123"`"#),
        (r#"<p>"Hello" "world"</p>"#, r#"write `"Hello world"`"#),
        (r#"<p>"Hello" world</p>"#, r#"write `"Hello world"`"#),
        ("<p><b></b> done</p>", r#"write `" done"`"#),
    ] {
        let said = refusal(src);
        assert!(
            said.starts_with("rahti[RAHTI_UNQUOTED_TEXT]: "),
            "{src}: {said}"
        );
        assert!(said.contains(write), "{src}: {said}");
        assert!(
            said.ends_with("run: cargo rahti explain RAHTI_UNQUOTED_TEXT"),
            "{said}"
        );
    }
}

/// One compile names every text of a template that needs quotes, and what
/// else it refuses after them.
#[test]
fn every_unquoted_text_of_a_template_is_refused_at_once() {
    let said = |src: &str| -> Vec<String> {
        match parse_all(template(src).expect("tokens")) {
            Ok(_) => panic!("{src} was accepted"),
            Err(errors) => errors.into_iter().map(|error| error.msg).collect(),
        }
    };
    let all = said(
        r#"<div><h1>Old forms</h1><p>Hello <b>world</b>, late</p><p>"fine"</p><p>"a" "b"</p><Card>Inside</Card></div>"#,
    );
    let writes = [
        r#"write `"Old forms"`"#,
        r#"write `"Hello "`"#,
        r#"write `"world"`"#,
        r#"write `", late"`"#,
        r#"write `"a b"`"#,
        r#"write `"Inside"`"#,
    ];
    assert_eq!(all.len(), writes.len(), "{all:#?}");
    for (one, write) in all.iter().zip(writes) {
        assert!(one.contains(write), "{one}");
    }

    let mixed = said("<div><p>One</p></section>");
    assert_eq!(mixed.len(), 2, "{mixed:#?}");
    assert!(mixed[0].contains(r#"write `"One"`"#));
    assert!(mixed[1].contains("section"), "{}", mixed[1]);
}

/// `r##"…"##` is the one spelling for a body: fewer `#`s is refused with that
/// form, so a `"` or a `"#` — `"#fff"`, `querySelector("#id")` — can never
/// end the body early. A body that contains `"##` takes a third `#`.
#[test]
fn a_body_is_written_with_two_hashes() {
    for src in [
        r##"<section><script>r"const n = 1;"</script></section>"##,
        r###"<section><script>r#"const n = 1;"#</script></section>"###,
        r###"<section><style>r#".a { color: red; }"#</style></section>"###,
    ] {
        let msg = error(src);
        assert!(msg.contains("with two `#`s"), "{src}: {msg}");
        assert!(msg.contains("r##\"…\"##"), "{src}: {msg}");
    }
    let out = script_source(&parse_ok(
        r###"<section><script>r##"const c = "#fff";"##</script></section>"###,
    ));
    assert_eq!(out, r##"const c = "#fff";"##);
    let out = script_source(&parse_ok(
        r####"<section><script>r###"const s = "a"##b";"###</script></section>"####,
    ));
    assert_eq!(out, r###"const s = "a"##b";"###);
}

#[test]
fn inert_event_metadata_is_generated_instead_of_authored() {
    let message = error(r#"<button pp-onclick={save()}>"Save"</button>"#);
    assert!(
        message.contains("compiler-owned event metadata"),
        "{message}"
    );
    assert!(message.contains("onclick={handler(event)}"), "{message}");
    assert!(
        error(r#"<button PP-onclick={save()}>"Save"</button>"#)
            .contains("compiler-owned event metadata")
    );
    parse_ok(r#"<button onclick={save()}>"Save"</button>"#);
}

/// A tag writes a prop as HTML does. `r#type` is Rust's spelling of the
/// parameter, and belongs to the component's declaration.
#[test]
fn a_raw_identifier_prop_is_refused_with_the_html_spelling() {
    for (src, plain) in [
        (r##"<div><Input r#type="number" /></div>"##, "type"),
        (r##"<div><Label r#for=@{id} /></div>"##, "for"),
        (r##"<div><Card r#title="x" /></div>"##, "title"),
    ] {
        let msg = error(src);
        assert!(msg.contains("is Rust's spelling"), "{src}: {msg}");
        assert!(
            msg.contains(&format!("Write `{plain}=\"…\"`")),
            "{src}: {msg}"
        );
    }
    parse_ok(r#"<div><Input type="number" for=@{id} title="x" /></div>"#);
}

/// A JSX name is refused on a component's tag as on an element, with the
/// name to write.
#[test]
fn a_jsx_name_on_a_component_tag_is_refused() {
    for (src, write) in [
        (r#"<div><Card className="wide" /></div>"#, "write `class`"),
        (r#"<div><Label htmlFor="email" /></div>"#, "write `for`"),
        (
            r#"<div><Input defaultValue={name} /></div>"#,
            "write `value=\"…\"`",
        ),
    ] {
        let msg = error(src);
        assert!(msg.contains("is JSX"), "{src}: {msg}");
        assert!(msg.contains(write), "{src}: {msg}");
    }
    // A camelCase callback is named with the parameter to write.
    let msg = error(r#"<div><Card onRowPick={pick} /></div>"#);
    assert!(msg.contains("write `on_row_pick={…}`"), "{msg}");
    assert!(msg.contains("pp.props.onRowPick"), "{msg}");
    let msg = error(r#"<div><Card onClick={go} /></div>"#);
    assert!(msg.contains("write `on_click={…}`"), "{msg}");
    // The names a client tag is written with every day.
    parse_ok(r#"<div><Card class="wide" title="x" on_pick={pick} online_now={on} wide /></div>"#);
}

/// A server value on a component tag fills a typed Rust parameter, whatever
/// the parameter is called: `online=@{…}` is a `bool` prop named `online`,
/// not a handler. The element the component renders is where a server value
/// as a handler is refused.
#[test]
fn a_server_value_prop_may_start_with_on() {
    let parsed = parse_ok(r#"<div><Card title=@{title} online=@{online} once=@{once} /></div>"#);
    let names: Vec<String> = call(&parsed)
        .props
        .iter()
        .map(|(p, _)| p.to_string())
        .collect();
    assert_eq!(names, ["title", "online", "once"]);
    parse_ok(r#"<div><Card online=@{online} /></div>"#);

    // On an element the same spelling is a handler, and is refused.
    let msg = error(r#"<div><button onclick=@{handler}>"x"</button></div>"#);
    assert!(msg.contains("onclick"), "{msg}");
}

/// The pieces of a binding's tokens, as `token_pieces` lists them.
fn pieces(tokens: &str) -> Vec<String> {
    let group = proc_macro2::Group::new(Delimiter::Brace, TokenStream::from_str(tokens).unwrap());
    let mut out = Vec::new();
    token_pieces(TokenTree::Group(group), &mut out);
    out
}

/// A binding written in a `macro_rules!` template keeps the template's source
/// text, `$i` included, while its tokens hold what the macro substituted. The
/// binding is the text with each variable replaced, spaced as it was written:
/// the tokens no longer say that `?.` is one operator.
#[test]
fn a_macro_variable_in_a_binding_is_what_the_macro_substituted() {
    let cases = [
        ("{points[$i]?.x}", "points[0]?.x", "{points[0]?.x}"),
        ("{ row.$field }", "row.name", "{ row.name }"),
        (
            "{$label + \" \" + points[$i]?.name}",
            "\"Save\" + \" \" + points[11]?.name",
            "{\"Save\" + \" \" + points[11]?.name}",
        ),
        // Two variables side by side, and the same one twice.
        ("{$a + $b}", "1 + 2", "{1 + 2}"),
        (
            "{rows[$i] === rows[$i]}",
            "rows[2] === rows[2]",
            "{rows[2] === rows[2]}",
        ),
        // A variable holding more than one token: an expression, a path.
        ("{total > $limit}", "total > 2 * 5", "{total > 2 * 5}"),
        (
            "{select($row)}",
            "select(rows[0]?.id)",
            "{select(rows [ 0 ] ?. id)}",
        ),
        // A JavaScript `$` name beside a variable stays a name.
        ("{$el.at($i)}", "$el.at(4)", "{$el.at(4)}"),
    ];
    for (written, tokens, expected) in cases {
        assert_eq!(
            expanded(written, &pieces(tokens)).as_deref(),
            Some(expected),
            "{written}"
        );
    }
}

/// What cannot be laid beside its tokens is refused, never guessed: a
/// repetition, and a variable that only a comment mentions.
#[test]
fn a_binding_a_macro_cannot_be_placed_in_is_refused() {
    assert_eq!(expanded("{sum($($n),*)}", &pieces("sum(1, 2)")), None);
    assert_eq!(expanded("{count /* $i */}", &pieces("count")), None);
    assert_eq!(expanded("{points[$i]}", &pieces("rows[0]")), None);
}

/// `macro_rules!` hands a `$label:literal` over inside a group without
/// delimiters. Where markup is read, that group is the token it holds.
#[test]
fn a_substituted_literal_is_the_token_it_holds() {
    let wrapped = |source: &str| {
        TokenTree::Group(proc_macro2::Group::new(
            Delimiter::None,
            TokenStream::from_str(source).unwrap(),
        ))
    };
    let mut tokens: Vec<TokenTree> = template("<p title=></p>").unwrap().into_iter().collect();
    tokens.insert(4, wrapped("\"Totals\""));
    tokens.insert(6, wrapped("\"Sum\""));
    let parsed = parse(tokens.into_iter().collect()).unwrap_or_else(|e| panic!("{}", e.msg));
    assert_eq!(show(&parsed.ops), "<p title=\"Totals\">Sum</p>");

    // An expression keeps its group: it is one value, for `@{…}` to read.
    let sum = wrapped("1 + 1");
    assert!(matches!(substituted_token(sum), TokenTree::Group(_)));
}

// ------------------------------------------------ HTML's own form defaults

/// A React default is HTML's own `value` or `checked`, in any case.
#[test]
fn a_react_form_default_is_answered_with_htmls_own() {
    for (src, write) in [
        (r#"<input defaultvalue="3" />"#, "`value=\"…\"`"),
        (r#"<input defaultValue="3" />"#, "`value=\"…\"`"),
        (r#"<input type="checkbox" defaultchecked />"#, "`checked`"),
    ] {
        let msg = error(src);
        assert!(msg.contains("RAHTI_JSX_ATTRIBUTE"), "{src}: {msg}");
        assert!(msg.contains(write), "{src}: {msg}");
    }
    // What it must not catch: HTML's own defaults, and the two directives.
    parse_ok(
        r#"<form><input value="3" /><input type="checkbox" checked /><ul pp-ref={list}><template pp-for="row in rows"><li key={row.id}>{row.name}</li></template></ul></form>"#,
    );
}

/// Every other `pp-` name, and any `__pp_`, is the runtime's.
#[test]
fn a_runtime_attribute_is_refused() {
    for src in [
        r#"<div pp-event-owner="a">"x"</div>"#,
        r#"<div pp-prop-title="a">"x"</div>"#,
        r#"<div pp-anything={x}>"x"</div>"#,
        r#"<div data-__pp_owner="a">"x"</div>"#,
    ] {
        let msg = error(src);
        assert!(msg.contains("RAHTI_RUNTIME_ATTRIBUTE"), "{src}: {msg}");
    }
    let msg = error(r#"<div><Card pp-owner="a" /></div>"#);
    assert!(msg.contains("RAHTI_RUNTIME_ATTRIBUTE"), "{msg}");
    // What it must not catch: a name that only contains `pp`.
    parse_ok(r#"<div data-app="pp" class="pp-card" app-pp="x">"x"</div>"#);
}

/// A bound `selected` is HTML's default selection, which the select's own
/// value replaces.
#[test]
fn a_bound_selected_on_an_option_is_refused() {
    let msg = error(r#"<select><option value="a" selected={choice === "a"}>"A"</option></select>"#);
    assert!(msg.contains("RAHTI_BOUND_SELECTED"), "{msg}");
    assert!(msg.contains("<select value={choice}>"), "{msg}");
    // What it must not catch: the static default, and a bound value.
    parse_ok(
        r#"<select value={choice}><option value="a" selected>"A"</option><option value="b">"B"</option></select>"#,
    );
    parse_ok(r#"<div><input type="checkbox" checked={on} /></div>"#);
    // A multiple select is bound the same way, to an array.
    parse_ok(
        r#"<select multiple value={tags} onchange={setTags(Array.from(event.currentTarget.selectedOptions, (option) => option.value))}><option value="a">"A"</option></select>"#,
    );
}

#[test]
fn a_client_components_tag_is_its_name_in_kebab_case() {
    assert_eq!(component_tag("Card"), "x-card");
    assert_eq!(component_tag("DialogContent"), "x-dialog-content");
    assert_eq!(component_tag("H1Title"), "x-h1-title");
}

/// A tag names the PascalCase item in scope, and every name a client
/// component can have comes back from its own tag.
#[test]
fn a_tag_names_its_component_back() {
    assert_eq!(
        tag_component("x-dialog-content").as_deref(),
        Some("DialogContent")
    );
    assert_eq!(tag_component("x-other-card").as_deref(), Some("OtherCard"));
    for name in ["Card", "DialogContent", "H1Title", "HTMLBadge", "A"] {
        assert_eq!(
            tag_component(&component_tag(name)).as_deref(),
            Some(name),
            "{name}"
        );
    }
    // Not a component's tag.
    for tag in [
        "x-dynamic",
        "x-",
        "div",
        "x-Card",
        "x--card",
        "x-card-",
        "x-1card",
    ] {
        assert_eq!(tag_component(tag), None, "{tag}");
    }
}

/// An editor's macro server keeps no source text, so a binding is printed
/// from its tokens: as JavaScript wrote it, every joined mark kept joined.
#[test]
fn a_binding_without_its_source_text_prints_as_it_was_written() {
    for written in [
        "{pp.props.onClick?.(event)}",
        "{(value) => setEmail(value)}",
        "{count === 0 ? \"none\" : items[0].label}",
        "{{ ...pp.props.rest, open: !closed }}",
    ] {
        let tokens = TokenStream::from_str(written).unwrap();
        let group = tokens.into_iter().next().unwrap();
        let printed = printed(&group);
        assert!(
            crate::expression(&printed[1..printed.len() - 1]).is_ok(),
            "{written} printed as {printed}"
        );
        assert!(
            !printed.contains(" . ") && !printed.contains("? ."),
            "{printed}"
        );
    }
    let tokens = TokenStream::from_str("{pp.props.onClick?.(event)}").unwrap();
    assert_eq!(
        printed(&tokens.into_iter().next().unwrap()),
        "{pp.props.onClick?.(event)}"
    );
}

/// Where the file is not known, a template's `<script>` is not refused: the
/// compiler, which names the file, decides. Without one it is server markup.
#[test]
fn a_template_in_an_unknown_file_is_not_refused_for_its_script() {
    let scripted = parse_ok(r###"<div><script>r##"const [n] = pp.state(0);"##</script></div>"###);
    assert_eq!(kind("", &scripted), Kind::Route);
    assert_eq!(kind("src/components/card.rs", &scripted), Kind::Server);
    assert_eq!(kind("src/app/page.rs", &scripted), Kind::Route);
    let plain = parse_ok(r#"<div>"plain"</div>"#);
    assert_eq!(kind("", &plain), Kind::Server);
}

/// An object literal handed to a component is written in parentheses:
/// `{{…}}` is the runtime's server template block.
#[test]
fn an_object_literal_prop_is_written_in_parentheses() {
    assert_eq!(
        render(r#"<div><x-dynamic is={tab} card={{ id: 1 }} rows={rows} /></div>"#),
        r#"<div><x-dynamic is="{tab}" card="{({ id: 1 })}" rows="{rows}"></x-dynamic></div>"#
    );
}

/// A typed data `<script>` accepts `@{data}` directly and refuses a JS binding.
#[test]
fn a_typed_script_accepts_a_rust_value_and_refuses_a_binding() {
    let parsed = parse_ok(r#"<script type="application/ld+json">@{data}</script>"#);
    assert!(
        parsed
            .ops
            .iter()
            .any(|op| matches!(op, Op::ScriptText(expr) if expr.to_string() == "data"))
    );

    let message = error(r#"<script type="application/json">{count + 1}</script>"#);
    assert!(message.contains("RAHTI_DATA_SCRIPT"), "{message}");
}

/// A `Callback` written alone in text or as a non-event attribute is a
/// function where a value is shown, and is refused; handed to a handler it
/// is what the handler runs.
#[test]
fn a_callback_written_as_a_value_is_refused() {
    let callbacks = ["on_pick".to_string()];
    let text = parse_ok(r#"<p>{pp.props.onPick}</p>"#);
    let err = callback_as_value(&text.ops, &text.client_code, &callbacks).expect("refused in text");
    assert!(err.msg.contains("RAHTI_CALLBACK_AS_VALUE"), "{}", err.msg);
    assert!(err.msg.contains("in text"), "{}", err.msg);

    let attribute = parse_ok(r#"<p title={pp.props.onPick}>"x"</p>"#);
    let err = callback_as_value(&attribute.ops, &attribute.client_code, &callbacks)
        .expect("refused as an attribute");
    assert!(err.msg.contains("as the value of `title`"), "{}", err.msg);

    let handed = parse_ok(r#"<button onclick={pp.props.onPick}>"x"</button>"#);
    assert!(callback_as_value(&handed.ops, &handed.client_code, &callbacks).is_none());
    let value = parse_ok(r#"<p title={pp.props.card.title}>{pp.props.card}</p>"#);
    assert!(callback_as_value(&value.ops, &value.client_code, &callbacks).is_none());
}

/// Markup the browser runtime refuses to render is refused here, where it
/// is written, and the forms it is mistaken for are not.
#[test]
fn markup_the_runtime_cannot_render_is_refused() {
    for source in [
        r#"<Dialog><form><textarea value={second}>{first}</textarea></form></Dialog>"#,
        r#"<textarea>"label: "{first}</textarea>"#,
        r#"<textarea>{first}{second}</textarea>"#,
    ] {
        let err = parse(template(source).unwrap())
            .err()
            .expect("conflicting values");
        assert!(
            err.msg.contains("RAHTI_UNRENDERABLE") && err.msg.contains("value={first}"),
            "{}",
            err.msg
        );
    }
    parse_ok(r#"<textarea>{first}</textarea>"#);
    parse_ok(r#"<textarea value={first}></textarea>"#);
    parse_ok(r#"<Dialog><DialogContent><form>@{children}</form></DialogContent></Dialog>"#);
    let refused = [
        (r#"<main><frame src="/x"></frame></main>"#, "`<frame>`"),
        (
            r#"<ul><template pp-for="row in rows" class="r"><li key={row}>{row}</li></template></ul>"#,
            "also has `class`",
        ),
        (
            r#"<ul><template pp-for="row in rows" {...extra}><li key={row}>{row}</li></template></ul>"#,
            "also has `{...extra}`",
        ),
        (
            r#"<main><template><p>{label}</p></template></main>"#,
            "is inert",
        ),
        (
            r#"<main><template><template pp-for="row in rows"><p key={row}>"x"</p></template></template></main>"#,
            "is inert",
        ),
        (
            r#"<ul><template pp-for="row in rows"><Theme.Provider value={row}>"loose"<li key={row}>"x"</li></Theme.Provider></template></ul>"#,
            "text beside them",
        ),
        (
            r#"<ul><template pp-for="row in rows"><Theme.Provider value={row}>{row}<li key={row}>"x"</li></Theme.Provider></template></ul>"#,
            "text beside them",
        ),
        (
            r#"<div class="__pp_x">"a"</div>"#,
            "value of `class` holds `__pp_`",
        ),
    ];
    for (source, said) in refused {
        let tokens = template(source).expect("tokenizes");
        let err = match parse(tokens) {
            Ok(_) => panic!("expected `{source}` to be refused"),
            Err(err) => err.msg,
        };
        assert!(err.contains(said), "{source}: {err}");
        assert!(
            err.contains("RAHTI_UNRENDERABLE") || err.contains("RAHTI_RUNTIME_ATTRIBUTE"),
            "{source}: {err}"
        );
    }

    let kept = [
        r#"<main><iframe src="/x"></iframe></main>"#,
        r#"<ul><template pp-for="row in rows"><li key={row} class="r">{row}</li></template></ul>"#,
        r#"<main><template><p class="x">"Hi"</p></template></main>"#,
        r#"<ul><template pp-for="row in rows"><Theme.Provider value={row}><li key={row}>{row}</li></Theme.Provider></template></ul>"#,
        r#"<main><Theme.Provider value={theme}>"loose"<p>{theme}</p></Theme.Provider></main>"#,
        r#"<ul><template pp-for="row in rows"><li key={row}><Theme.Provider value={row}>"text"<b>"x"</b></Theme.Provider></li></template></ul>"#,
        r#"<div class="pp_x">"__pp_ in text is the author's"</div>"#,
    ];
    for source in kept {
        parse_ok(source);
    }
}

/// A binding between tags is marked as shown text, and one in an attribute,
/// a handler or a spread is not.
#[test]
fn a_binding_between_tags_is_marked_as_text() {
    let parsed = parse_ok(
        r#"<div title={title} onclick={save} {...extra}><p>{label}</p><template pp-for="row in rows"><b key={row}>{row}</b></template></div>"#,
    );
    let text: Vec<&str> = parsed
        .client_code
        .iter()
        .filter(|code| code.text)
        .map(|code| code.source.as_str())
        .collect();
    assert_eq!(text, ["label", "row"]);
}

/// A braced number or `bool` on a component's tag fills its parameter
/// through `TagLiteral`, with the literal as the browser reads it, so a Rust
/// parameter and a `Prop` take it alike.
#[test]
fn a_braced_literal_is_a_component_prop() {
    let parsed = parse_ok(
        r#"<div><Card open={false} wide={true} count={3} offset={-3} ratio={1_000.5} /></div>"#,
    );
    let call = parsed
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Component(call) => Some(call),
            _ => None,
        })
        .expect("a component call");
    let props: Vec<String> = call
        .props
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    assert_eq!(
        props,
        [
            "open=:: rahti :: client :: TagLiteral :: __literal (false , \"{false}\")",
            "wide=:: rahti :: client :: TagLiteral :: __literal (true , \"{true}\")",
            "count=:: rahti :: client :: TagLiteral :: __literal (3 , \"{3}\")",
            "offset=:: rahti :: client :: TagLiteral :: __literal (- 3 , \"{-3}\")",
            "ratio=:: rahti :: client :: TagLiteral :: __literal (1_000.5 , \"{1000.5}\")",
        ]
    );
    assert!(call.client.is_empty(), "a literal is no client code");
}

/// An unbraced number or `bool` is refused with the braced form; a quoted
/// string, the `wide` shorthand and a braced string are not.
#[test]
fn an_unbraced_literal_is_refused_with_the_braced_form() {
    for (src, written) in [
        ("<div><Card count=3 /></div>", "`count={3}`"),
        ("<div><Card open=false /></div>", "`open={false}`"),
        ("<div><Card wide=true /></div>", "`wide={true}`"),
        ("<div><Card offset=-3 /></div>", "`offset={-3}`"),
        ("<div><Card ratio=1.5 /></div>", "`ratio={1.5}`"),
    ] {
        let msg = refusal(src);
        assert!(msg.contains("RAHTI_UNBRACED_LITERAL"), "{src}: {msg}");
        assert!(msg.contains(written), "{src}: {msg}");
    }
    parse_ok(r#"<div><Card title="Hi" wide label={"Hi"} key={3} /></div>"#);
}

/// A number the browser would not read as Rust does is refused.
#[test]
fn a_braced_number_the_browser_reads_otherwise_is_refused() {
    for src in [
        "<div><Card count={0xff} /></div>",
        "<div><Card count={3u8} /></div>",
        "<div><Card count={1e3} /></div>",
    ] {
        assert!(refusal(src).contains("plain decimal"), "{src}");
    }
}

/// A value the template reads more than once is handed to each tag as a
/// clone; one read once is moved as written, and a literal is never cloned.
#[test]
fn a_value_read_twice_is_handed_to_each_tag_as_a_clone() {
    let mut parsed = parse_ok(
        r#"<div><Card item=@{item} label=@{label} count={3} /><Card item=@{item.child} /><p>@{other}</p></div>"#,
    );
    share_repeated(&mut parsed.ops);
    let values: Vec<String> = parsed
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Component(call) => Some(call),
            _ => None,
        })
        .flat_map(|call| call.props.iter().map(|(_, value)| value.to_string()))
        .collect();
    assert_eq!(
        values,
        [
            "(:: rahti :: client :: __share (& (item)))",
            "(label)",
            ":: rahti :: client :: TagLiteral :: __literal (3 , \"{3}\")",
            "(:: rahti :: client :: __share (& (item . child)))",
        ]
    );
}

/// `pp-for={…}` is refused by its own name, with the loop to write, and not
/// as a binding whose names nothing gives. A quoted loop is untouched.
#[test]
fn a_loop_in_braces_is_refused_with_the_quoted_one() {
    let body = "<li key={row.id}>{row.name}</li></template></ul>";
    for (braced, written) in [
        ("row in rows", "row in rows"),
        ("row of rows", "row in rows"),
        ("state.rows", "item in state.rows"),
        ("(row, at) in rows", "item in items"),
        ("rows.map(row => row)", "item in items"),
    ] {
        let msg = refusal(&format!("<ul><template pp-for={{{braced}}}>{body}"));
        assert!(msg.starts_with("rahti[RAHTI_FOR_BRACED]"), "{msg}");
        assert!(
            msg.contains(&format!("`<template pp-for=\"{written}\">`")),
            "{braced}: {msg}"
        );
    }
    parse_ok(&format!(
        "<ul><template pp-for=\"(row, at) in rows.filter(row => row.open)\">{body}"
    ));
}

/// A quoted loop is a row's name, or a row and its index, `in`, and the
/// list. Any other sentence is refused with the two forms, and each of the
/// two is read.
#[test]
fn a_quoted_loop_in_another_form_is_refused_with_the_two_forms() {
    let body = "<li key={row.id}>{row.name}</li></template></ul>";
    for (directive, hint) in [
        ("row of rows", "The word between them is `in`."),
        ("{ id, name } in rows", "A row is one name"),
        ("[id, name] in rows", "A row is one name"),
        ("(row, at, all) in rows", "names a row and the list"),
        ("rows", "names a row and the list"),
        ("row in ", "names a row and the list"),
    ] {
        let msg = refusal(&format!("<ul><template pp-for=\"{directive}\">{body}"));
        assert!(
            msg.starts_with("rahti[RAHTI_FOR_FORM]"),
            "{directive}: {msg}"
        );
        assert!(msg.contains(hint), "{directive}: {msg}");
        assert!(msg.contains("`pp-for=\"row in rows\"`"), "{msg}");
    }
    for directive in [
        "row in rows",
        "(row, at) in rows",
        "row in rows.filter((row) => row.open)",
    ] {
        parse_ok(&format!("<ul><template pp-for=\"{directive}\">{body}"));
    }
}

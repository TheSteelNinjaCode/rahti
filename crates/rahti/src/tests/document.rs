use super::*;

#[test]
fn a_document_with_nothing_to_add_is_returned_as_it_is() {
    let html = "<html><body>x</body></html>".to_string();
    assert_eq!(assemble(html.clone(), Vec::new()), html);
}

#[test]
fn pieces_before_one_closing_tag_keep_the_order_they_were_decided_in() {
    let html = "<body>x</body>".to_string();
    let at = html.find("</body>").unwrap();

    let out = assemble(
        html,
        vec![
            Insertion::before(at, "<a/>"),
            Insertion::before(at, "<b/>"),
            Insertion::before(at, "<c/>"),
        ],
    );

    assert_eq!(out, "<body>x<a/><b/><c/></body>");
}

#[test]
fn pieces_after_one_opening_tag_put_the_later_one_nearer_the_tag() {
    let out = assemble(
        "<p>x</p>".to_string(),
        vec![
            Insertion::after(0, "<first/>"),
            Insertion::after(0, "<second/>"),
        ],
    );

    assert_eq!(out, "<second/><first/><p>x</p>");
}

#[test]
fn an_empty_element_holds_what_follows_its_open_tag_then_what_precedes_its_close() {
    let html = "<head></head>".to_string();
    let at = "<head>".len();

    let either_order = [
        vec![
            Insertion::after(at, "<meta/>"),
            Insertion::before(at, "<title/>"),
        ],
        vec![
            Insertion::before(at, "<title/>"),
            Insertion::after(at, "<meta/>"),
        ],
    ];
    for plan in either_order {
        assert_eq!(assemble(html.clone(), plan), "<head><meta/><title/></head>");
    }
}

#[test]
fn pieces_at_different_places_are_written_wherever_they_were_decided() {
    let html = "<html><head></head><body>x</body></html>".to_string();
    let head = "<html><head>".len();
    let body = html.find("</body>").unwrap();

    let out = assemble(
        html.clone(),
        vec![
            Insertion::before(body, "<late/>"),
            Insertion::after(head, "<early/>"),
            Insertion::before(html.len(), "<end/>"),
        ],
    );

    assert_eq!(
        out,
        "<html><head><early/></head><body>x<late/></body></html><end/>"
    );
}

#[test]
fn an_offset_past_the_end_is_the_end() {
    let out = assemble("<p>x</p>".to_string(), vec![Insertion::before(999, "<a/>")]);
    assert_eq!(out, "<p>x</p><a/>");
}

#[test]
fn an_open_tag_is_found_by_its_name_and_not_by_a_longer_one() {
    assert_eq!(open_tag_end("<header></header><head>", "<head"), Some(23));
    assert_eq!(open_tag_end("<head lang=\"en\">x", "<head"), Some(16));
    assert_eq!(open_tag_end("<header></header>", "<head"), None);
}

#[test]
fn body_shares_the_final_buffer_with_tied_anchors_and_unicode() {
    let shell = "<head></head><body></body>";
    let at = shell.find("</body>").unwrap();
    let result = assemble_body(
        shell,
        vec![
            Insertion::before(at, "tail"),
            Insertion::after(at, "other"),
            Insertion::before(6, "title"),
            Insertion::after(6, "preload"),
        ],
        at,
        1,
        |out| out.push('🦀'),
    );
    assert_eq!(result, "<head>preloadtitle</head><body>🦀othertail</body>");
}

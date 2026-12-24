use super::attachment;

fn written(name: &str) -> String {
    attachment(name).to_str().unwrap().to_string()
}

#[test]
fn a_plain_name_is_written_once() {
    assert_eq!(
        written("report 2026.pdf"),
        "attachment; filename=\"report 2026.pdf\""
    );
}

#[test]
fn a_name_in_any_script_is_kept() {
    assert_eq!(
        written("领收书.pdf"),
        "attachment; filename=\"___.pdf\"; filename*=UTF-8''%E9%A2%86%E6%94%B6%E4%B9%A6.pdf"
    );
}

#[test]
fn nothing_in_a_name_ends_the_header_early() {
    assert_eq!(
        written("a\"; filename=\"b.exe\r\nSet-Cookie: x"),
        "attachment; filename=\"a_; filename=_b.exeSet-Cookie: x\"; \
         filename*=UTF-8''a%22%3B%20filename%3D%22b.exeSet-Cookie%3A%20x"
    );
    // A browser may decode a percent in the plain name.
    assert_eq!(
        written("100%25.txt"),
        "attachment; filename=\"100_25.txt\"; filename*=UTF-8''100%2525.txt"
    );
}

#[test]
fn a_path_and_marks_that_mislead_are_left_out() {
    assert_eq!(
        written("../../etc/passwd"),
        "attachment; filename=\"passwd\""
    );
    assert_eq!(written(r"C:\x\y.ini"), "attachment; filename=\"y.ini\"");
    assert_eq!(
        written("photo\u{202e}gpj.exe"),
        "attachment; filename=\"photogpj.exe\""
    );
    for nothing in ["", "..", "a/", "\u{202e}", "  "] {
        assert_eq!(written(nothing), "attachment; filename=\"download\"");
    }
}

#[test]
fn a_long_name_keeps_its_ending() {
    assert_eq!(
        written(&format!("{}.pdf", "a".repeat(400))),
        format!("attachment; filename=\"{}.pdf\"", "a".repeat(116))
    );
    assert_eq!(
        written(&"b".repeat(400)),
        format!("attachment; filename=\"{}\"", "b".repeat(120))
    );
}

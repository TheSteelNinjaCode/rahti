use super::*;

fn typed(args: &[&str]) -> Vec<String> {
    as_typed(
        args.iter().map(|arg| arg.to_string()).collect(),
        Some(Path::new(r"C:\Program Files\Git")),
    )
}

/// What Git Bash hands over for `/`, `/icons` and `/teams/{id}` is read as
/// the route that was typed.
#[test]
fn a_route_git_bash_rewrote_is_put_back() {
    assert_eq!(
        typed(&[
            "status",
            "--visit",
            "C:/Program Files/Git/",
            "C:/Program Files/Git/teams/{id}",
            "c:/program files/git/icons",
        ]),
        ["status", "--visit", "/", "/teams/{id}", "/icons"]
    );
}

/// A file, a directory and a neighbour of the installation are not routes.
#[test]
fn a_path_that_is_not_a_route_is_left_alone() {
    let new = ["new", "C:/Program Files/Git/home/ada/app"];
    assert_eq!(typed(&new), new);
    let project = [
        "context",
        "/orders",
        "--project",
        "C:/Program Files/Git/home/ada/app",
    ];
    assert_eq!(typed(&project), project);
    let others = [
        "status",
        "C:/Program Files/GitHub/x",
        "C:/Program Files/Git",
        r#"{"a":"/x"}"#,
        "é/ü",
    ];
    assert_eq!(typed(&others), others);
}

/// Outside Git Bash nothing is read differently.
#[test]
fn another_shell_changes_nothing() {
    let args = vec![
        "status".to_string(),
        "C:/Program Files/Git/icons".to_string(),
    ];
    assert_eq!(as_typed(args.clone(), None), args);
}

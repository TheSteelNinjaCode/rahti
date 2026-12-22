//! Route arguments as they were typed.
//!
//! Git Bash on Windows rewrites an argument that starts with `/` into a
//! Windows path under its own installation before any program sees it:
//! `/icons` arrives as `C:/Program Files/Git/icons`, and `/` as
//! `C:/Program Files/Git/`. Agents run most commands in that shell, and a
//! route is what most of them name, so the rewrite is undone here.

use std::path::{Path, PathBuf};

/// The commands whose arguments name routes. Every other command is handed
/// what the shell gave it, because a path there is a file.
const NAMES_ROUTES: &[&str] = &[
    "status", "context", "inspect", "budget", "task", "stress", "profile", "generate", "docs",
];

/// Where Git Bash is installed, when it started this process.
pub(crate) fn git_bash_root() -> Option<PathBuf> {
    if !cfg!(windows) || std::env::var_os("MSYSTEM").is_none() {
        return None;
    }
    ["SHELL", "EXEPATH"].iter().find_map(|name| {
        let inside = PathBuf::from(std::env::var_os(name)?);
        inside
            .ancestors()
            .find(|root| root.join("usr/bin/msys-2.0.dll").is_file())
            .map(Path::to_path_buf)
    })
}

/// `args`, a command and its arguments, with each route Git Bash rewrote put
/// back. The value of `--project` is a directory and stays as it is.
pub(crate) fn as_typed(mut args: Vec<String>, root: Option<&Path>) -> Vec<String> {
    let Some(root) = root else { return args };
    if !args
        .first()
        .is_some_and(|command| NAMES_ROUTES.contains(&command.as_str()))
    {
        return args;
    }
    let mut prefix = root.to_string_lossy().replace('\\', "/");
    while prefix.ends_with('/') {
        prefix.pop();
    }
    let mut directory = false;
    for arg in &mut args {
        let is_directory = std::mem::replace(&mut directory, arg == "--project");
        if is_directory {
            continue;
        }
        if let Some((start, route)) = arg.split_at_checked(prefix.len())
            && start.eq_ignore_ascii_case(&prefix)
            && route.starts_with('/')
        {
            *arg = route.to_string();
        }
    }
    args
}

#[cfg(test)]
#[path = "tests/shell.rs"]
mod tests;

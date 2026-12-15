use std::{env, path::PathBuf};

use rahti_mcp::{Project, RahtiMcp};
use rmcp::{ServiceExt, transport::stdio};

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("rahti-mcp: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let mut root = None;
    let mut additional = Vec::new();
    while let Some(option) = args.next() {
        if option == "--project" && root.is_none() {
            root = Some(PathBuf::from(
                args.next().ok_or("--project needs a directory")?,
            ));
        } else if option == "--also" {
            let pair = args
                .next()
                .and_then(|v| v.into_string().ok())
                .ok_or("--also needs alias=directory")?;
            let (alias, path) = pair
                .split_once('=')
                .filter(|(_, path)| !path.is_empty())
                .ok_or("--also needs alias=directory")?;
            additional.push((alias.to_owned(), Project::open(path)?));
        } else {
            return Err(format!("Unexpected argument {option:?}. Use rahti-mcp --project <dir> [--also alias=dir]...").into());
        }
    }
    let mut server = RahtiMcp::new(Project::open(root.map_or_else(env::current_dir, Ok)?)?);
    for (alias, project) in additional {
        server.add_project(alias, project)?;
    }
    server.serve(stdio()).await?.waiting().await?;
    Ok(())
}

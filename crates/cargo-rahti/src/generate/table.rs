//! Additive SeaORM scaffolding. Preflight every target before creating any.
use super::iden::{enum_name, table_variant, variant};
use super::{
    check_identifier, civil_date, database_config, db_dir, now_seconds, pascal, templates,
    with_test_module,
};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn name(s: &str) -> Result<(), String> {
    check_identifier(s)?;
    if s.len() > 48
        || s.split('_')
            .any(|word| !word.starts_with(|c: char| c.is_ascii_lowercase()))
        || matches!(
            s,
            "gen"
                | "try"
                | "become"
                | "box"
                | "do"
                | "final"
                | "macro"
                | "override"
                | "priv"
                | "typeof"
                | "unsized"
                | "virtual"
                | "table"
                | "union"
                | "yeet"
        )
        || super::snake(&pascal(s)) != s
    {
        return Err(format!(
            "Choose an unambiguous snake_case identifier for {s}"
        ));
    }
    Ok(())
}

pub(super) fn directory(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let mut dir = root.canonicalize().map_err(|e| e.to_string())?;
    if relative.is_empty() {
        return Err("A database directory is required".into());
    }
    for part in Path::new(relative).components() {
        match part {
            std::path::Component::Normal(segment) => dir.push(segment),
            std::path::Component::CurDir => continue,
            _ => return Err("Database directories must stay inside the project".into()),
        }
        if dir.is_symlink() {
            return Err(format!("Refusing symlink {}", dir.display()));
        }
    }
    Ok(dir)
}

pub(super) fn install(
    root: &Path,
    module: &str,
    files: Vec<(PathBuf, String)>,
) -> Result<(), String> {
    let collector = directory(root, "src/tests/mod.rs")?;
    let original = fs::read_to_string(&collector).map_err(|_| "Expected src/tests/mod.rs")?;
    let amended = with_test_module(&original, module).ok_or("Test module already declared")?;
    for (path, _) in &files {
        if path.try_exists().map_err(|e| e.to_string())? || path.is_symlink() {
            return Err(format!(
                "{} already exists. Nothing written.",
                path.display()
            ));
        }
    }
    let mut created = Vec::new();
    let result = (|| -> std::io::Result<()> {
        for (path, source) in &files {
            fs::create_dir_all(path.parent().unwrap())?;
            let mut file = fs::File::create_new(path)?;
            created.push(path);
            file.write_all(source.as_bytes())?;
        }
        let paths = files
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        crate::fmt::rustfmt(&paths, false).map_err(std::io::Error::other)?;
        if fs::read_to_string(&collector)? != original {
            return Err(std::io::Error::other(
                "Test collector changed during generation",
            ));
        }
        let tmp = collector.with_file_name(format!("mod.rs.{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp)?;
        let result = file.write_all(amended.as_bytes());
        drop(file);
        if let Err(error) = result.and_then(|_| fs::rename(&tmp, &collector)) {
            let _ = fs::remove_file(tmp);
            return Err(error);
        }
        Ok(())
    })();
    if let Err(e) = result {
        for file in created {
            let _ = fs::remove_file(file);
        }
        return Err(e.to_string());
    }
    let root = root.canonicalize().unwrap_or_default();
    for (path, _) in files {
        println!(
            "Wrote {}",
            path.strip_prefix(&root).unwrap_or(&path).display()
        );
    }
    Ok(())
}

/// The file name of a migration written now that does `what`, named to run
/// after the ones already there. Refused when one of them does the same, or
/// is dated after today.
pub(super) fn migration_file(migrations: &Path, what: &str) -> Result<String, String> {
    let now = now_seconds();
    let (y, m, d) = civil_date(now);
    let day = format!("m{y:04}{m:02}{d:02}");
    let mut moment = now % 86400;
    if migrations.is_dir() {
        for item in fs::read_dir(migrations).map_err(|e| e.to_string())? {
            let filename = item.map_err(|e| e.to_string())?.file_name();
            let filename = filename.to_string_lossy();
            if filename.ends_with(&format!("_{what}.rs")) {
                return Err(format!("{filename} already does this"));
            }
            if !filename.ends_with(".rs") || filename == "mod.rs" {
                continue;
            }
            // Written this second, or named for the clock and not the count
            // of seconds: `235900`.
            let today = filename.strip_prefix(&format!("{day}_"));
            let taken: Option<i64> =
                today.and_then(|rest| rest.split(['_', '.']).next()?.parse().ok());
            if let Some(taken) = taken.filter(|taken| *taken < 999_999) {
                moment = moment.max(taken + 1);
            } else if *filename > *day {
                return Err(format!(
                    "{filename} is dated after today, {}, and would run after this one. Review \
                     the names of the migrations",
                    &day[1..]
                ));
            }
        }
    }
    Ok(format!("{day}_{moment:06}_{what}.rs"))
}

/// The generated tests run on SQLite until they are given a server.
pub(super) fn note_engine(config: &serde_json::Value) {
    let backend = config["db"]["backend"].as_str().unwrap_or_default();
    if ["postgres", "mysql"].contains(&backend) {
        println!(
            "note: this project is on {backend}, and the test runs on SQLite. Set \
             RAHTI_TEST_DATABASE_URL to a {backend}:// test server to run it there"
        );
    }
}

pub(super) fn probe(root: &Path) -> Result<(), String> {
    database_config(root)?;
    install(
        root,
        "db_probe",
        vec![(
            directory(root, "src/tests/db_probe.rs")?,
            templates::DB_PROBE.into(),
        )],
    )
}

pub(super) fn generate(root: &Path, args: &[&str]) -> Result<(), String> {
    let config = database_config(root)?;
    let [table, fields @ ..] = args else {
        return Err("Expected table name and fields".into());
    };
    name(table)?;
    if fields.is_empty()
        || matches!(
            *table,
            "migration" | "manager" | "schema_manager" | "db_err" | "index" | "seaql_migrations"
        )
        || table.starts_with("sqlite_")
    {
        return Err("Choose a non-reserved table name and at least one field".into());
    }
    let models = directory(root, &db_dir(&config, "models", "src/models"))?;
    let migrations = directory(root, &db_dir(&config, "migrations", "src/migrations"))?;
    let tests = directory(root, "src/tests")?;
    if !tests.join("db_probe.rs").is_file() {
        return Err("Run cargo rahti generate db-probe first".into());
    }
    let ty = enum_name(table);
    let mut names = BTreeSet::from(["id"]);
    let mut members = String::new();
    let mut variants = table_variant(&ty, table);
    variants.push_str("Id,\n");
    let mut columns = String::new();
    let mut seed = String::new();
    for spec in fields {
        let mut parts = spec.split(':');
        let field = parts.next().unwrap();
        name(field)?;
        if !names.insert(field) {
            return Err(format!("Duplicate or automatic field {field}"));
        }
        let (rust, helper, value) = match parts.next() {
            Some("string") => ("String", "string", r#""example".to_string()"#),
            Some("text") => ("String", "text", r#""example".to_string()"#),
            Some("i32") => ("i32", "integer", "7"),
            Some("i64") => ("i64", "big_integer", "7"),
            Some("f64") => ("f64", "double", "1.5"),
            Some("bool") => ("bool", "boolean", "true"),
            _ => return Err(format!("Unsupported field {spec}")),
        };
        let (mut nullable, mut unique) = (false, false);
        for flag in parts {
            match flag {
                "nullable" if !nullable => nullable = true,
                "unique" if !unique => unique = true,
                _ => return Err(format!("Unknown or duplicate modifier in {spec}")),
            }
        }
        if unique && helper == "text" {
            return Err("Use string for a portable unique column".into());
        }
        if unique {
            members.push_str("#[sea_orm(unique)]\n");
        }
        let rust = if nullable {
            format!("Option<{rust}>")
        } else {
            rust.into()
        };
        members.push_str(&format!("pub {field}: {rust},\n"));
        let col = pascal(field);
        variants.push_str(&variant(&col, field));
        let suffix = if nullable { "_null" } else { "" };
        let key = if unique { ".unique_key()" } else { "" };
        columns.push_str(&format!(".col({helper}{suffix}({ty}::{col}){key})\n"));
        let value = if nullable {
            format!("Some({value})")
        } else {
            value.into()
        };
        seed.push_str(&format!("{field}: Set({value}),\n"));
    }
    let model = format!(
        r#"use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "{table}")]
pub struct Model {{
#[sea_orm(primary_key)]
pub id:i32,
{members}
}}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {{}}

impl ActiveModelBehavior for ActiveModel {{}}
"#
    );
    let migration = format!(
        r#"use sea_orm_migration::{{prelude::*, schema::*}};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {{
async fn up(&self,manager:&SchemaManager)->Result<(),DbErr>{{
manager.create_table(Table::create().table({ty}::Table).col(pk_auto({ty}::Id))
{columns}.to_owned()).await
}}

async fn down(&self,manager:&SchemaManager)->Result<(),DbErr>{{
manager.drop_table(Table::drop().table({ty}::Table).to_owned()).await
}}
}}

#[derive(DeriveIden)]
enum {ty} {{ {variants} }}
"#
    );
    let test = format!(
        r#"#[tokio::test]
async fn {table}_round_trip(){{
use crate::models::{table}::{{ActiveModel, Entity}};
use sea_orm::{{ActiveModelTrait,ActiveValue::Set,EntityTrait}};
super::db_probe::isolated(async |db|{{
let saved=ActiveModel{{{seed}..Default::default()}}.insert(db).await.unwrap();
let found=Entity::find_by_id(saved.id).one(db).await.unwrap();
assert_eq!(found,Some(saved));
}}).await;
}}
"#
    );
    let date = migration_file(&migrations, &format!("create_{table}"))?;
    let module = format!("table_{table}");
    install(
        root,
        &module,
        vec![
            (models.join(format!("{table}.rs")), model),
            (migrations.join(date), migration),
            (tests.join(format!("{module}.rs")), test),
        ],
    )?;
    println!("Run cargo check, cargo test --lib {module}, then cargo rahti db verify.");
    note_engine(&config);
    Ok(())
}

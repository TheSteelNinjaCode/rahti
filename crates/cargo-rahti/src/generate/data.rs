//! A migration that loads a JSON file of rows into one table.
//!
//! The file is checked here, row by row, so what is wrong with it is said
//! before a migration exists. The migration names the table's columns itself
//! instead of using the entity: an entity follows the table as it changes,
//! and a migration has to keep doing what it did.
use super::{
    check_identifier, database_config, db_dir, pascal, snake,
    table::{directory, install, migration_file},
};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

type Row = Map<String, Value>;

/// The largest file a migration embeds: it is compiled into the program and
/// held in memory while it loads.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// The most problems one refusal lists.
const MAX_PROBLEMS: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    I32,
    I64,
    F64,
    Bool,
}

impl Kind {
    /// Of a model's field type, as the entity writes it.
    fn of(rust: &str) -> Option<Kind> {
        let bare: String = rust.split_whitespace().collect();
        let bare = bare
            .strip_prefix("Option<")
            .and_then(|inner| inner.strip_suffix('>'))
            .unwrap_or(&bare);
        Some(match bare {
            "String" => Kind::Text,
            "i32" => Kind::I32,
            "i64" => Kind::I64,
            "f64" => Kind::F64,
            "bool" => Kind::Bool,
            _ => return None,
        })
    }

    fn rust(self) -> &'static str {
        match self {
            Kind::Text => "String",
            Kind::I32 => "i32",
            Kind::I64 => "i64",
            Kind::F64 => "f64",
            Kind::Bool => "bool",
        }
    }

    fn holds(self, value: &Value) -> bool {
        match self {
            Kind::Text => value.is_string(),
            Kind::I32 => value.as_i64().is_some_and(|n| i32::try_from(n).is_ok()),
            Kind::I64 => value.is_i64(),
            Kind::F64 => value.is_number(),
            Kind::Bool => value.is_boolean(),
        }
    }

    /// `written`, a value given on the command line, as a Rust literal.
    fn literal(self, written: &str) -> Option<String> {
        Some(match self {
            Kind::Text => format!("{written:?}"),
            Kind::I32 => format!("{}i32", written.parse::<i32>().ok()?),
            Kind::I64 => format!("{}i64", written.parse::<i64>().ok()?),
            Kind::F64 => {
                let number = written.parse::<f64>().ok().filter(|n| n.is_finite())?;
                format!("{number:?}f64")
            }
            Kind::Bool => written.parse::<bool>().ok()?.to_string(),
        })
    }
}

/// Where a loaded column's value comes from.
enum Source {
    /// This key of each row.
    Key(String),
    /// One Rust literal for every row.
    Same(String),
}

struct Column {
    name: String,
    field: String,
    kind: Kind,
    optional: bool,
    unique: bool,
    source: Source,
}

#[derive(Default)]
struct Options<'a> {
    key: Option<&'a str>,
    set: BTreeMap<&'a str, &'a str>,
    skip: BTreeSet<&'a str>,
}

fn options<'a>(args: &[&'a str]) -> Result<Options<'a>, String> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(&flag) = args.next() {
        let mut value = || {
            args.next()
                .copied()
                .ok_or(format!("`{flag}` takes a value"))
        };
        match flag {
            "--key" if options.key.is_none() => options.key = Some(value()?),
            "--set" => {
                let (column, value) = value()?
                    .split_once('=')
                    .ok_or("`--set` is written `--set column=value`")?;
                if options.set.insert(column, value).is_some() {
                    return Err(format!("`--set {column}` is given twice"));
                }
            }
            "--skip" => options
                .skip
                .extend(value()?.split(',').map(str::trim).filter(|s| !s.is_empty())),
            _ => return Err(format!("unknown or repeated option `{flag}`")),
        }
    }
    Ok(options)
}

pub(super) fn generate(root: &Path, args: &[&str]) -> Result<(), String> {
    let config = database_config(root)?;
    let [table, file, rest @ ..] = args else {
        return Err(
            "Expected a table and a file: cargo rahti generate data icon data/icons.json --key name"
                .into(),
        );
    };
    let options = options(rest)?;
    let models = directory(root, &db_dir(&config, "models", "src/models"))?;
    let migrations = directory(root, &db_dir(&config, "migrations", "src/migrations"))?;
    let tests = directory(root, "src/tests")?;
    let entity = rahti_build::db_catalog::entity(&models, table)?;
    if entity["schema"].is_string() {
        return Err(format!(
            "`{table}` is in a named schema, which this does not write. Copy the shape from \
             \"Load a data file\" in docs/conventions/database.md"
        ));
    }

    let file = file.replace('\\', "/");
    let file = file.trim_start_matches("./");
    if !file
        .chars()
        .all(|c| c.is_alphanumeric() || "/._- ".contains(c))
    {
        return Err(format!(
            "{file}: name the file with letters, digits, `_`, `-` and `.`"
        ));
    }
    let rows = read(&directory(root, file)?, file)?;
    let columns = columns(&entity, &rows, &options)?;
    let key = key_column(&columns, options.key)?;
    if config["db"]["backend"] == "postgres"
        && let Some(id) = entity["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| {
                c["autoIncrement"] == true
                    && c["rustType"] != "String"
                    && columns
                        .iter()
                        .any(|column| c["name"] == column.name.as_str())
            })
    {
        return Err(format!(
            "PostgreSQL numbers `{}` itself, and loading its values leaves the next insert to \
             collide with them. Leave it out: --skip {}",
            id["name"].as_str().unwrap_or_default(),
            id["name"].as_str().unwrap_or_default(),
        ));
    }
    check(file, &rows, &columns, key)?;

    let stem = Path::new(file)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let name = format!(
        "load_{}",
        stem.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
    );
    check_identifier(&name)?;
    let migration = migration_file(&migrations, &name)?;
    let module = migration.trim_end_matches(".rs").to_string();
    install(
        root,
        &name,
        vec![
            (
                migrations.join(&migration),
                migration_source(table, file, rows.len(), &columns, key),
            ),
            (
                tests.join(format!("{name}.rs")),
                test_source(table, file, rows.len(), &module, &name),
            ),
        ],
    )?;
    println!("{} row(s) of {file} are ready for `{table}`.", rows.len());
    println!(
        "Run cargo check, then cargo test --lib {name}. db::migrate() applies it. Commit {file} \
         with the migration and do not edit it afterwards: later rows go in a file of their own."
    );
    Ok(())
}

fn read(path: &Path, file: &str) -> Result<Vec<Row>, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("cannot read {file}: {error}"))?;
    if text.len() > MAX_BYTES {
        return Err(format!(
            "{file} is over {} MiB, which is too much to compile into the program. Split it, or \
             load it from a job that reads it in parts",
            MAX_BYTES / 1024 / 1024
        ));
    }
    if text.starts_with('\u{feff}') {
        return Err(format!(
            "{file} starts with a byte order mark. Save it as plain UTF-8"
        ));
    }
    let rows: Vec<Row> = serde_json::from_str(&text)
        .map_err(|error| format!("{file} is not a JSON array of objects: {error}"))?;
    if rows.is_empty() {
        return Err(format!("{file} holds no rows"));
    }
    Ok(rows)
}

/// `component_name` as a JSON file often writes it, `componentName`.
fn camel(name: &str) -> String {
    let mut parts = name.split('_');
    let first = parts.next().unwrap_or_default().to_string();
    first + &pascal(&parts.collect::<Vec<_>>().join("_"))
}

/// The columns the migration writes, in the entity's order. Every key of the
/// file and every column that needs a value is accounted for, so nothing is
/// dropped or left out without being named.
fn columns(entity: &Value, rows: &[Row], options: &Options) -> Result<Vec<Column>, String> {
    let keys: BTreeSet<&str> = rows
        .iter()
        .flat_map(|r| r.keys().map(String::as_str))
        .collect();
    let mut loaded = Vec::new();
    let mut unused: BTreeSet<&str> = keys.clone();
    let mut unknown: BTreeSet<&str> = options
        .skip
        .iter()
        .chain(options.set.keys())
        .copied()
        .collect();
    unknown.retain(|name| !(options.skip.contains(name) && keys.contains(name)));
    let mut missing = Vec::new();
    // The columns of a key made of several repeat, each on its own.
    let primary = |column: &&Value| column["primaryKey"] == true;
    let alone = entity["columns"]
        .as_array()
        .is_some_and(|all| all.iter().filter(primary).count() == 1);
    for column in entity["columns"].as_array().into_iter().flatten() {
        let name = column["name"].as_str().unwrap_or_default();
        let field = column["field"]
            .as_str()
            .unwrap_or_default()
            .trim_start_matches("r#");
        let rust = column["rustType"].as_str().unwrap_or_default();
        unknown.remove(name);
        let camel = camel(field);
        let written: Vec<&str> = keys
            .iter()
            .copied()
            .filter(|key| [name, field, camel.as_str()].contains(key))
            .filter(|key| !options.skip.contains(key))
            .collect();
        if written.len() > 1 {
            return Err(format!(
                "{} are both the column `{name}`. Leave one out with --skip",
                quoted(written)
            ));
        }
        let kind = || {
            Kind::of(rust).ok_or(format!(
                "`{name}` is a `{rust}`, and a data file loads String, i32, i64, f64 and bool. \
                 Leave it out with --skip {name} if the database can fill it in"
            ))
        };
        let (kind, source) = match (written.first(), options.set.get(name)) {
            (Some(key), Some(_)) => {
                return Err(format!(
                    "`{key}` is in the file and in --set. Drop one of them"
                ));
            }
            (Some(key), None) => {
                unused.remove(key);
                (kind()?, Source::Key(key.to_string()))
            }
            (None, Some(value)) => {
                let kind = kind()?;
                let literal = kind
                    .literal(value)
                    .ok_or(format!("--set {name}={value} is not a {}", kind.rust()))?;
                (kind, Source::Same(literal))
            }
            (None, None) => {
                let filled = options.skip.contains(name)
                    || column["optional"] == true
                    || column["autoIncrement"] == true;
                if !filled {
                    missing.push(name);
                }
                continue;
            }
        };
        loaded.push(Column {
            name: name.to_string(),
            field: field.to_string(),
            kind,
            optional: column["optional"] == true,
            unique: column["unique"] == true || (alone && column["primaryKey"] == true),
            source,
        });
    }
    if !unknown.is_empty() {
        return Err(format!(
            "{} is neither a column of the table nor a key of the file",
            quoted(unknown)
        ));
    }
    unused.retain(|key| !options.skip.contains(key));
    if !unused.is_empty() {
        let list = unused.iter().copied().collect::<Vec<_>>().join(",");
        return Err(format!(
            "the file has keys the table has no column for: {}. Leave them out with --skip {list}",
            quoted(unused)
        ));
    }
    if !missing.is_empty() {
        return Err(format!(
            "the table needs values the file does not have: {}. Give every row the same one with \
             --set {}=<value>, or --skip it if the database has a default",
            quoted(missing.iter().copied()),
            missing[0]
        ));
    }
    Ok(loaded)
}

fn quoted<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<String> = names.into_iter().map(|name| format!("`{name}`")).collect();
    names.join(", ")
}

/// The column that says whether a row is already there.
fn key_column<'a>(columns: &'a [Column], named: Option<&str>) -> Result<&'a Column, String> {
    let fits = |column: &&Column| {
        matches!(column.source, Source::Key(_))
            && !column.optional
            && matches!(column.kind, Kind::Text | Kind::I32 | Kind::I64)
    };
    let candidates = || {
        quoted(
            columns
                .iter()
                .filter(fits)
                .map(|column| column.name.as_str()),
        )
    };
    let Some(named) = named else {
        return Err(format!(
            "Name the column that tells one row from another with --key. It can be {}",
            candidates()
        ));
    };
    columns
        .iter()
        .filter(fits)
        .find(|column| column.name == named)
        .ok_or_else(|| {
            format!(
                "`{named}` cannot be the key: it has to be a required text or whole-number \
                 column the file gives. It can be {}",
                candidates()
            )
        })
}

/// Every value fits its column, and no two rows share a key or a unique
/// value. Rows are counted from 1.
fn check(file: &str, rows: &[Row], columns: &[Column], key: &Column) -> Result<(), String> {
    let mut problems = Vec::new();
    for column in columns {
        let Source::Key(json) = &column.source else {
            continue;
        };
        let distinct = column.unique || column.name == key.name;
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (at, row) in rows.iter().enumerate().map(|(at, row)| (at + 1, row)) {
            match row.get(json).filter(|value| !value.is_null()) {
                None if column.optional => {}
                None => problems.push(format!("row {at}: `{json}` is missing")),
                Some(value) if !column.kind.holds(value) => {
                    let mut said: String = value.to_string().chars().take(60).collect();
                    if said.len() < value.to_string().len() {
                        said.push('…');
                    }
                    problems.push(format!(
                        "row {at}: `{json}` is {said}, not a {}",
                        column.kind.rust()
                    ));
                }
                Some(value) if distinct => {
                    if let Some(first) = seen.insert(value.to_string(), at) {
                        problems.push(format!("row {at}: `{json}` {value} is also row {first}"));
                    }
                }
                Some(_) => {}
            }
        }
        if distinct && column.kind == Kind::Text {
            note_case(json, &seen);
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    let total = problems.len();
    problems.truncate(MAX_PROBLEMS);
    let more = match total - problems.len() {
        0 => String::new(),
        more => format!("\n  and {more} more"),
    };
    Err(format!(
        "{file} has {total} problem(s). Nothing written.\n  {}{more}",
        problems.join("\n  ")
    ))
}

/// Two keys that differ only in case are two rows on SQLite and PostgreSQL
/// and one on a MySQL column of the usual collation. It is often a slip.
fn note_case(json: &str, seen: &BTreeMap<String, usize>) {
    let mut folded: BTreeMap<String, &str> = BTreeMap::new();
    for value in seen.keys() {
        if let Some(other) = folded.insert(value.to_lowercase(), value) {
            println!("note: `{json}` {other} and {value} differ only in case");
        }
    }
}

/// The name of the migration's identifier enum: the table's, unless the
/// migration already uses that name for something else.
fn iden(table: &str) -> String {
    let name = pascal(table);
    match name.as_str() {
        "Row" | "Migration" | "Query" | "Expr" | "ExprTrait" | "DbErr" | "SchemaManager"
        | "MigrationTrait" | "ConnectionTrait" | "HashSet" | "Deserialize" | "String"
        | "Option" | "Vec" | "Result" | "Some" | "None" | "Ok" | "Err" | "Self" => {
            format!("{name}Table")
        }
        _ => name,
    }
}

fn variant(variant: &str, name: &str) -> String {
    if snake(variant) == name {
        format!("{variant},\n")
    } else {
        format!("#[sea_orm(iden = {name:?})]\n{variant},\n")
    }
}

fn migration_source(
    table: &str,
    file: &str,
    count: usize,
    columns: &[Column],
    key: &Column,
) -> String {
    let iden = iden(table);
    let mut fields = String::new();
    let mut variants = variant(
        "Table",
        if snake(&iden) == table {
            "table"
        } else {
            table
        },
    );
    let mut names = String::new();
    let mut values = String::new();
    for column in columns {
        let id = match pascal(&column.name) {
            name if name == "Table" => "TableColumn".to_string(),
            name => name,
        };
        variants.push_str(&variant(&id, &column.name));
        names.push_str(&format!("{iden}::{id},\n"));
        match &column.source {
            Source::Same(literal) => values.push_str(&format!("{literal}.into(),\n")),
            Source::Key(json) => {
                let field = rust_field(&column.field);
                if *json != column.field {
                    fields.push_str(&format!("#[serde(rename = {json:?})]\n"));
                }
                let rust = column.kind.rust();
                let clone = if column.kind == Kind::Text {
                    ".clone()"
                } else {
                    ""
                };
                if column.optional {
                    fields.push_str(&format!("{field}: Option<{rust}>,\n"));
                } else {
                    fields.push_str(&format!("{field}: {rust},\n"));
                }
                values.push_str(&format!("row.{field}{clone}.into(),\n"));
            }
        }
    }
    let field = rust_field(&key.field);
    let key_id = pascal(&key.name);
    let key_id = if key_id == "Table" {
        "TableColumn"
    } else {
        &key_id
    };
    let key_name = &key.name;
    let key_type = key.kind.rust();
    let (key_value, key_text) = match key.kind {
        Kind::Text => (format!("row.{field}.clone()"), ""),
        _ => (format!("row.{field}"), ".to_string()"),
    };
    format!(
        r#"//! Load the {count} rows of `{file}` into `{table}`, all or none.
//!
//! `{key_name}` tells one row from another. The load is refused before it
//! writes when the table already holds one of them, and `down` removes the
//! rows it added.

use std::collections::HashSet;

use sea_orm_migration::prelude::*;
use serde::Deserialize;

const FILE: &str = "{file}";
const DATA: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/{file}"));
const ROWS: usize = {count};
/// Rows to a statement, which keeps each one inside a database's limits.
const CHUNK: usize = 100;

#[derive(Deserialize)]
struct Row {{
{fields}
}}

fn rows() -> Result<Vec<Row>, DbErr> {{
    let rows: Vec<Row> = rahti::serde_json::from_str(DATA)
        .map_err(|error| DbErr::Custom(format!("{{FILE}}: {{error}}")))?;
    if rows.len() != ROWS {{
        return Err(DbErr::Custom(format!(
            "{{FILE}} holds {{}} rows, and this migration loads {{ROWS}}",
            rows.len()
        )));
    }}
    let mut seen = HashSet::new();
    if let Some(row) = rows.iter().find(|row| !seen.insert(&row.{field})) {{
        return Err(DbErr::Custom(format!(
            "{{FILE}} holds `{key_name}` {{}} twice",
            row.{field}
        )));
    }}
    Ok(rows)
}}

fn among(rows: &[Row]) -> Expr {{
    Expr::col({iden}::{key_id}).is_in(rows.iter().map(|row| {key_value}))
}}

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {{
    fn use_transaction(&self) -> Option<bool> {{
        Some(true)
    }}

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {{
        let rows = rows()?;
        let db = manager.get_connection();
        for chunk in rows.chunks(CHUNK) {{
            let select = Query::select()
                .column({iden}::{key_id})
                .from({iden}::Table)
                .and_where(among(chunk))
                .limit(5)
                .to_owned();
            let mut taken = Vec::new();
            for row in db.query_all(&select).await? {{
                taken.push(row.try_get::<{key_type}>("", "{key_name}")?{key_text});
            }}
            if !taken.is_empty() {{
                return Err(DbErr::Custom(format!(
                    "{{FILE}}: `{table}` already holds `{key_name}` {{}}. Nothing was loaded",
                    taken.join(", ")
                )));
            }}
        }}
        for chunk in rows.chunks(CHUNK) {{
            let mut insert = Query::insert();
            insert.into_table({iden}::Table).columns([
{names}
            ]);
            for row in chunk {{
                insert.values_panic([
{values}
                ]);
            }}
            db.execute(&insert).await?;
        }}
        Ok(())
    }}

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {{
        for chunk in rows()?.chunks(CHUNK) {{
            let delete = Query::delete()
                .from_table({iden}::Table)
                .and_where(among(chunk))
                .to_owned();
            manager.get_connection().execute(&delete).await?;
        }}
        Ok(())
    }}
}}

#[derive(DeriveIden)]
enum {iden} {{
{variants}
}}
"#
    )
}

fn rust_field(field: &str) -> String {
    // The names a struct field cannot be written with as they are.
    if check_identifier(field).is_err()
        || matches!(
            field,
            "gen"
                | "try"
                | "box"
                | "do"
                | "final"
                | "macro"
                | "override"
                | "priv"
                | "typeof"
                | "unsized"
                | "virtual"
                | "become"
        )
    {
        format!("r#{field}")
    } else {
        field.to_string()
    }
}

fn test_source(table: &str, file: &str, count: usize, module: &str, name: &str) -> String {
    format!(
        r#"//! `{file}` loads whole, is refused a second time, and rolls back.

use sea_orm::{{ConnectOptions, ConnectionTrait, Database, DatabaseConnection}};
use sea_orm_migration::prelude::*;

use crate::migrations::Migrator;

const MIGRATION: &str = "{module}";

async fn count(db: &DatabaseConnection) -> i64 {{
    let select = Query::select()
        .expr(Expr::col(Asterisk).count())
        .from("{table}")
        .to_owned();
    let row = db.query_one(&select).await.unwrap().unwrap();
    row.try_get_by_index(0).unwrap()
}}

/// A database of its own, brought to the migration before this one: what a
/// later migration does to the rows is not this test's to answer for. It is
/// in memory because no other test's runtime reaches it.
#[tokio::test]
async fn {name}_once_and_back() {{
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false).min_connections(1).max_connections(1);
    let db = Database::connect(options).await.unwrap();
    let migrations = Migrator::migrations();
    let at = migrations
        .iter()
        .position(|migration| migration.name() == MIGRATION)
        .unwrap();
    Migrator::up(&db, Some(at as u32)).await.unwrap();
    let before = count(&db).await;

    Migrator::up(&db, Some(1)).await.unwrap();
    assert_eq!(count(&db).await, before + {count});

    let again = migrations[at].up(&SchemaManager::new(&db)).await;
    let refused = again.unwrap_err().to_string();
    assert!(refused.contains("already holds"), "{{refused}}");
    assert_eq!(count(&db).await, before + {count});

    Migrator::down(&db, Some(1)).await.unwrap();
    assert_eq!(count(&db).await, before);
}}
"#
    )
}

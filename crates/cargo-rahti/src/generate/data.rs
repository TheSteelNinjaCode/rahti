//! A migration that loads a JSON file of rows into a table and the tables
//! linked to it.
//!
//! The file is checked here, row by row, so what is wrong with it is said
//! before a migration exists. The migration names the table's columns itself
//! instead of using the entity: an entity follows the table as it changes,
//! and a migration has to keep doing what it did.
use super::{
    check_identifier, database_config, db_dir,
    iden::{column_variant, enum_name, table_variant, variant},
    pascal,
    table::{directory, install, migration_file, note_engine, probe},
};
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, Visitor},
};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

mod links;

use links::{Link, Place};

type Row = Map<String, Value>;

/// A row as the file writes it. A key given twice is an error here, as it is
/// when the migration reads the file.
struct Written(Row);

impl<'de> Deserialize<'de> for Written {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Rows;
        impl<'de> Visitor<'de> for Rows {
            type Value = Written;

            fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
                out.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Written, A::Error> {
                let mut row = Row::new();
                while let Some((key, value)) = map.next_entry::<String, Value>()? {
                    if row.contains_key(&key) {
                        return Err(A::Error::custom(format!("`{key}` is given twice in a row")));
                    }
                    row.insert(key, value);
                }
                Ok(Written(row))
            }
        }
        from.deserialize_map(Rows)
    }
}

/// The largest file a migration embeds: it is compiled into the program and
/// held in memory while it loads.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// The most problems one refusal lists.
const MAX_PROBLEMS: usize = 10;

/// The most of the file one statement carries. A MySQL server may take as
/// little as a megabyte at once.
const STATEMENT_BYTES: usize = 512 * 1024;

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
        let literal = match self {
            Kind::Text if written.contains('\0') => return None,
            Kind::Text => format!("{written:?}"),
            Kind::I32 => format!("{}i32", written.parse::<i32>().ok()?),
            Kind::I64 => format!("{}i64", written.parse::<i64>().ok()?),
            Kind::F64 => {
                let number = written.parse::<f64>().ok().filter(|n| n.is_finite())?;
                format!("{number:?}f64")
            }
            Kind::Bool => written.parse::<bool>().ok()?.to_string(),
        };
        // `-1i32.into()` negates what `into` returns.
        Some(match literal.starts_with('-') {
            true => format!("({literal})"),
            false => literal,
        })
    }
}

/// Where a loaded column's value comes from.
enum Source {
    /// This key of each row.
    Key(String),
    /// One Rust literal for every row.
    Same(String),
    /// The id a linked value was looked up as.
    Linked,
}

struct Column {
    name: String,
    field: String,
    kind: Kind,
    optional: bool,
    unique: bool,
    /// The most characters the entity says the column holds.
    length: Option<u64>,
    /// The file holds a list, stored as lines of one text.
    lines: bool,
    source: Source,
}

#[derive(Default)]
struct Options<'a> {
    key: Option<&'a str>,
    set: BTreeMap<&'a str, &'a str>,
    skip: BTreeSet<&'a str>,
    /// A key of the file, and the table and column it belongs to.
    link: BTreeMap<&'a str, (&'a str, &'a str)>,
    lines: BTreeSet<&'a str>,
    /// Text keys that differ only in capitals are two rows.
    exact: bool,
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
            "--exact" if !options.exact => options.exact = true,
            "--skip" => options
                .skip
                .extend(value()?.split(',').map(str::trim).filter(|s| !s.is_empty())),
            "--lines" => options
                .lines
                .extend(value()?.split(',').map(str::trim).filter(|s| !s.is_empty())),
            "--link" => {
                let written = value()?;
                let (key, (table, column)) = written
                    .split_once('=')
                    .and_then(|(key, to)| Some((key, to.split_once('.')?)))
                    .ok_or("`--link` is written `--link key=table.column`")?;
                if options.link.insert(key, (table, column)).is_some() {
                    return Err(format!("`--link {key}` is given twice"));
                }
            }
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
    if file.contains(':') || file.starts_with('/') || file.split('/').any(|part| part == "..") {
        return Err(format!(
            "{file} is outside the project, and the migration compiles the file into it. Copy it \
             in and name it from the project's root"
        ));
    }
    let file = file.trim_start_matches("./");
    if !file
        .chars()
        .all(|c| c.is_alphanumeric() || "/._- ".contains(c))
    {
        return Err(format!(
            "{file}: name the file with letters, digits, `_`, `-` and `.`"
        ));
    }
    let path = directory(root, file)?;
    let rows = read(&path, file)?;
    let file = &as_stored(root, &path).unwrap_or(file.to_string());
    let mut links = links::resolve(&models, &entity, &rows, &options)?;
    let columns = columns(&entity, &rows, &options, &links)?;
    let key = key_column(&columns, options.key)?;
    if config["db"]["backend"] == "postgres"
        && let Some(id) = entity["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| {
                c["autoIncrement"] == true
                    && columns.iter().any(|column| {
                        c["name"] == column.name.as_str()
                            && !matches!(column.source, Source::Linked)
                    })
            })
    {
        return Err(format!(
            "PostgreSQL numbers `{}` itself, and loading its values leaves the next insert to \
             collide with them. Leave it out: --skip {}. If the table does not number it, say so \
             in the entity: auto_increment = false",
            id["name"].as_str().unwrap_or_default(),
            id["name"].as_str().unwrap_or_default(),
        ));
    }
    if options.exact && key.kind != Kind::Text {
        return Err(format!(
            "--exact is about capital letters, and `{}` is a {}",
            key.name,
            key.kind.rust()
        ));
    }
    check(
        file,
        &rows,
        &columns,
        key,
        &links,
        &unique_sets(&entity),
        options.exact,
    )?;
    let fields = columns
        .iter()
        .filter(|column| matches!(column.source, Source::Key(_)));
    let fields: Vec<&str> = fields.map(|column| column.field.as_str()).collect();
    links::name_fields(&mut links, &fields);

    let stem = Path::new(file)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let stem = stem.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let name = load_name(&migrations, table, file, &stem)?;
    check_identifier(&name)?;
    let migration = migration_file(&migrations, &name)?;
    let module = migration.trim_end_matches(".rs").to_string();
    match fs::read_to_string(tests.join("db_probe.rs")) {
        Ok(source) if !source.contains("pub(super) async fn empty") => {
            return Err(
                "src/tests/db_probe.rs has no `empty`, which the generated test runs on. Run \
                 cargo rahti upgrade, and if you have edited the file, cargo rahti upgrade \
                 --force src/tests/db_probe.rs"
                    .into(),
            );
        }
        Ok(_) => {}
        Err(_) => probe(root)?,
    }
    let mut loaded = vec![(*table, rows.len())];
    loaded.extend(links.iter().filter_map(|link| link.added(&rows)));
    install(
        root,
        &name,
        vec![
            (
                migrations.join(&migration),
                migration_source(file, &rows, &entity, &columns, key, &links, options.exact)?,
            ),
            (
                tests.join(format!("{name}.rs")),
                test_source(file, &loaded, &module, &name),
            ),
        ],
    )?;
    println!("{} row(s) of {file} are ready for `{table}`.", rows.len());
    for link in &links {
        let added = match link.added(&rows) {
            Some((_, count)) => format!(": {count} row(s)"),
            None => String::new(),
        };
        println!("  {}{added}", link.described());
    }
    if ignored(root, file) {
        println!(
            "note: Git ignores {file}, and the program does not compile without it. Take it out \
             of .gitignore"
        );
    }
    println!(
        "Run cargo check, then cargo test --lib {name}. db::migrate() applies it. Commit {file} \
         with the migration and do not edit it afterwards: later rows go in a file of their own."
    );
    note_engine(&config);
    Ok(())
}

/// The path as the disk spells it. Windows opens `Data/icons.json` for
/// `data/icons.json`, and the server the migration is compiled on may not.
fn as_stored(root: &Path, path: &Path) -> Option<String> {
    let stored = path.canonicalize().ok()?;
    let inside = stored.strip_prefix(root.canonicalize().ok()?).ok()?;
    Some(inside.to_str()?.replace('\\', "/"))
}

/// What the migration is called: after the file, and after the table as well
/// when a migration for another table or another file has that name.
fn load_name(migrations: &Path, table: &str, file: &str, stem: &str) -> Result<String, String> {
    let taken = |name: &str| -> Option<(String, String)> {
        let end = format!("_{name}.rs");
        fs::read_dir(migrations)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .find(|existing| existing.ends_with(&end))
            .map(|existing| {
                let source = fs::read_to_string(migrations.join(&existing)).unwrap_or_default();
                (existing, source)
            })
    };
    let plain = format!("load_{stem}");
    let target = table.to_lowercase();
    let target = target.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let both = format!("load_{target}_from_{stem}");
    for name in [plain, both] {
        let Some((existing, source)) = taken(&name) else {
            return Ok(name);
        };
        let first = source.lines().next().unwrap_or_default();
        if first.contains(&format!("of `{file}` into `{table}`")) {
            return Err(format!(
                "{existing} already loads {file} into `{table}`. Later rows go in a file of \
                 their own"
            ));
        }
    }
    Err(format!(
        "migrations for other files are named after `{stem}` already. Rename {file}"
    ))
}

/// Whether Git leaves the file out, so that only this checkout has it.
fn ignored(root: &Path, file: &str) -> bool {
    std::process::Command::new("git")
        .args(["check-ignore", "--quiet", "--", file])
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// How many rows a statement takes: a hundred, or fewer of them when that
/// many would be too much for one.
fn chunk(rows: &[Row]) -> usize {
    let sizes: Vec<usize> = rows
        .iter()
        .map(|row| row.values().map(|value| value.to_string().len()).sum())
        .collect();
    let fits = |chunk: &usize| {
        sizes
            .chunks(*chunk)
            .all(|sizes| sizes.iter().sum::<usize>() <= STATEMENT_BYTES)
    };
    [100, 50, 20, 10, 5, 2].into_iter().find(fits).unwrap_or(1)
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
    let rows: Vec<Written> = serde_json::from_str(&text)
        .map_err(|error| format!("{file} is not a JSON array of objects: {error}"))?;
    if rows.is_empty() {
        return Err(format!("{file} holds no rows"));
    }
    Ok(rows.into_iter().map(|Written(row)| row).collect())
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
fn columns(
    entity: &Value,
    rows: &[Row],
    options: &Options,
    links: &[Link],
) -> Result<Vec<Column>, String> {
    let keys: BTreeSet<&str> = rows
        .iter()
        .flat_map(|r| r.keys().map(String::as_str))
        .filter(|key| !options.link.contains_key(key))
        .collect();
    let mut loaded = Vec::new();
    let mut unused: BTreeSet<&str> = keys.clone();
    let mut unknown: BTreeSet<&str> = options
        .skip
        .iter()
        .chain(options.set.keys())
        .chain(&options.lines)
        .copied()
        .filter(|name| !options.link.contains_key(name))
        // `table.column` belongs to a link, which has settled it.
        .filter(|name| !name.contains('.') || keys.contains(name))
        .collect();
    unknown.retain(|name| {
        !(keys.contains(name) && (options.skip.contains(name) || options.lines.contains(name)))
    });
    let mut missing = Vec::new();
    let mut empty = Vec::new();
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
        unknown.remove(name);
        let linked = links
            .iter()
            .any(|link| matches!(&link.place, Place::Column(own) if own == name));
        let camel = camel(field);
        // The column left out by its own name, whatever the file calls it.
        let skipped = options.skip.contains(name) || options.skip.contains(field);
        let written: Vec<&str> = keys
            .iter()
            .copied()
            .filter(|key| [name, field, camel.as_str()].contains(key))
            .collect();
        if skipped {
            unused.retain(|key| !written.contains(key));
        }
        let written: Vec<&str> = written
            .into_iter()
            .filter(|key| !skipped && !options.skip.contains(key))
            .collect();
        if written.len() > 1 {
            return Err(format!(
                "{} are both the column `{name}`. Leave one out with --skip",
                quoted(written)
            ));
        }
        let kind = || {
            kind_of(column)
                .map_err(|e| format!("{e}. --skip {name} if the database can fill it in"))
        };
        let lines = written.iter().any(|key| options.lines.contains(key));
        let unique = column["unique"] == true || (alone && column["primaryKey"] == true);
        if lines && kind()? != Kind::Text {
            return Err(format!(
                "--lines stores a list as one text, and `{name}` is not text"
            ));
        }
        if linked && (!written.is_empty() || options.set.contains_key(name)) {
            return Err(format!(
                "`{name}` is given by --link and by the file or --set. Drop one of them"
            ));
        }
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
                if unique && rows.len() > 1 {
                    return Err(same_in_all(name));
                }
                (kind, Source::Same(literal))
            }
            (None, None) if linked => (kind()?, Source::Linked),
            (None, None) => {
                if !skipped && column["autoIncrement"] != true {
                    match column["optional"] == true {
                        true => empty.push(name),
                        false => missing.push(name),
                    }
                }
                continue;
            }
        };
        loaded.push(Column {
            name: name.to_string(),
            field: field.to_string(),
            kind,
            optional: column["optional"] == true,
            unique,
            length: column["length"].as_u64(),
            lines,
            source,
        });
    }
    if !unknown.is_empty() {
        return Err(format!(
            "{} is neither a column of the table nor a key of the file",
            quoted(unknown)
        ));
    }
    if !empty.is_empty() {
        println!(
            "note: the file has no value for {}, left empty in every row",
            quoted(empty)
        );
    }
    unused.retain(|key| !options.skip.contains(key));
    if !unused.is_empty() {
        let list = unused.iter().copied().collect::<Vec<_>>().join(",");
        return Err(format!(
            "the file has keys the table has no column for: {}. Say where one that belongs to \
             another table goes with --link <key>=<table>.<column>, or leave them out with --skip \
             {list}",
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

fn same_in_all(column: &str) -> String {
    format!("`{column}` is unique, and --set gives every row the same one")
}

fn whole_number_or_text(kind: Kind) -> bool {
    matches!(kind, Kind::Text | Kind::I32 | Kind::I64)
}

fn kind_of(column: &Value) -> Result<Kind, String> {
    let rust = column["rustType"].as_str().unwrap_or_default();
    Kind::of(rust).ok_or(format!(
        "`{}` is a `{rust}`, and a data file loads String, i32, i64, f64 and bool alone",
        column["name"].as_str().unwrap_or_default()
    ))
}

/// The column that says whether a row is already there.
fn key_column<'a>(columns: &'a [Column], named: Option<&str>) -> Result<&'a Column, String> {
    let fits = |column: &&Column| {
        matches!(column.source, Source::Key(_))
            && !column.optional
            && !column.lines
            && whole_number_or_text(column.kind)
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

/// A value as a problem quotes it.
fn said(value: &Value) -> String {
    let whole = value.to_string();
    let mut said: String = whole.chars().take(60).collect();
    if said.len() < whole.len() {
        said.push('…');
    }
    said
}

/// What is wrong with a file, by the row it is in.
#[derive(Default)]
struct Problems(BTreeMap<usize, Vec<String>>);

impl Problems {
    fn add(&mut self, row: usize, problem: String) {
        self.0.entry(row).or_default().push(problem);
    }
}

/// What is wrong with a value for a column of this kind and length.
fn fault(kind: Kind, length: Option<u64>, value: &Value) -> Option<String> {
    if !kind.holds(value) {
        return Some(format!("{}, not a {}", said(value), kind.rust()));
    }
    // PostgreSQL has no text with one in it, and others cut the text short.
    let nul = value.as_str().is_some_and(|text| text.contains('\0'));
    if nul {
        return Some(format!("{}, which has a NUL character", said(value)));
    }
    let long = value.as_str()?.chars().count() as u64;
    let length = length.filter(|length| long > *length)?;
    Some(format!(
        "{}, which is {long} characters, and the column holds {length}",
        said(value)
    ))
}

/// Every value fits its column, and no two rows share a key or a unique
/// value. Rows are counted from 1.
fn check(
    file: &str,
    rows: &[Row],
    columns: &[Column],
    key: &Column,
    links: &[Link],
    unique: &[BTreeSet<String>],
    exact: bool,
) -> Result<(), String> {
    let mut problems = Problems::default();
    for set in unique {
        check_set(set, rows, columns, links, &mut problems);
    }
    for column in columns {
        let Source::Key(json) = &column.source else {
            continue;
        };
        let distinct = column.unique || column.name == key.name;
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (at, row) in rows.iter().enumerate().map(|(at, row)| (at + 1, row)) {
            match row.get(json).filter(|value| !value.is_null()) {
                None if column.optional => {}
                None => problems.add(at, format!("`{json}` is missing")),
                Some(value) if column.lines => {
                    if let Some(said) = links::not_lines(value) {
                        problems.add(at, format!("`{json}` {said}"));
                    }
                }
                Some(value) if fault(column.kind, column.length, value).is_some() => {
                    let list = match value {
                        Value::Array(_) if column.kind == Kind::Text => {
                            format!(". --lines {json} stores a list as lines of one text")
                        }
                        _ => String::new(),
                    };
                    problems.add(
                        at,
                        format!(
                            "`{json}` is {}{list}",
                            fault(column.kind, column.length, value).unwrap_or_default()
                        ),
                    );
                }
                Some(value)
                    if column.name == key.name
                        && value.as_str().is_some_and(|text| text.trim().is_empty()) =>
                {
                    problems.add(at, format!("`{json}` is blank"));
                }
                Some(value) if distinct => {
                    if let Some(first) = seen.insert(value.to_string(), at) {
                        problems.add(at, format!("`{json}` {value} is also row {first}"));
                    }
                }
                Some(_) => {}
            }
        }
        if distinct && column.kind == Kind::Text {
            for (value, other) in alike(&seen) {
                if column.name == key.name && !exact {
                    problems.add(
                        seen[value],
                        format!(
                            "`{json}` {value} is {other} of row {}, but for capitals or \
                         the spaces around it. --exact loads both",
                            seen[other]
                        ),
                    );
                } else {
                    println!(
                        "note: `{json}` {other} and {value} differ only in capitals or the \
                         spaces around them"
                    );
                }
            }
        }
    }
    links::check(links, rows, &mut problems);
    note_accents(key, rows);
    let mut problems: Vec<String> = problems
        .0
        .into_iter()
        .flat_map(|(row, found)| {
            found
                .into_iter()
                .map(move |problem| format!("row {row}: {problem}"))
        })
        .collect();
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

/// The sets of columns no two rows of the table share.
fn unique_sets(entity: &Value) -> Vec<BTreeSet<String>> {
    let mut sets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for column in entity["columns"].as_array().into_iter().flatten() {
        let name = column["name"].as_str().unwrap_or_default();
        let group = column["uniqueKey"].as_str();
        let of = [
            (column["primaryKey"] == true).then(|| "primary key".to_string()),
            (column["unique"] == true).then(|| format!("column {name}")),
            group.map(|group| format!("group {group}")),
        ];
        for set in of.into_iter().flatten() {
            sets.entry(set).or_default().insert(name.to_string());
        }
    }
    sets.into_values().collect()
}

/// No two rows share what `set` names. One column of the file alone is
/// looked at with its values.
fn check_set(
    set: &BTreeSet<String>,
    rows: &[Row],
    columns: &[Column],
    links: &[Link],
    problems: &mut Problems,
) {
    let mut keys = Vec::new();
    for name in set {
        // One the database fills in is its own to keep apart.
        let Some(column) = columns.iter().find(|column| column.name == *name) else {
            return;
        };
        match &column.source {
            Source::Key(_) if set.len() == 1 => return,
            Source::Key(json) => keys.push(json.as_str()),
            Source::Same(_) => {}
            Source::Linked => keys.extend(
                links
                    .iter()
                    .filter(|link| matches!(&link.place, Place::Column(own) if own == name))
                    .map(|link| link.key.as_str()),
            ),
        }
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (at, row) in rows.iter().enumerate().map(|(at, row)| (at + 1, row)) {
        let values: Option<Vec<&Value>> = keys
            .iter()
            .map(|key| row.get(*key).filter(|value| !value.is_null()))
            .collect();
        // A row without one of them is unlike every other.
        let Some(values) = values else { continue };
        let first = *seen.entry(format!("{values:?}")).or_insert(at);
        if first != at {
            problems.add(
                at,
                format!(
                    "{} {} also row {first}, and the table takes it once",
                    match keys.is_empty() {
                        true => quoted(set.iter().map(String::as_str)),
                        false => quoted(keys.iter().copied()),
                    },
                    if keys.len() == 1 { "is" } else { "are" }
                ),
            );
        }
    }
}

/// `é` is one letter or an `e` and an accent, and looks the same as either.
fn note_accents(key: &Column, rows: &[Row]) {
    let Source::Key(json) = &key.source else {
        return;
    };
    let apart = |row: &&Row| {
        let text = row.get(json).and_then(Value::as_str).unwrap_or_default();
        text.contains(|c| ('\u{300}'..='\u{36f}').contains(&c))
    };
    if let Some(row) = rows.iter().find(apart) {
        println!(
            "note: `{json}` {} writes an accent apart from its letter. Written as one, it would \
             be another key",
            row[json]
        );
    }
}

/// The values, as JSON, that differ from one in an earlier row only in
/// capitals or the spaces around them, each with that
/// one. They are two values on SQLite and PostgreSQL and one on a MySQL column
/// of the usual collation. It is often a slip.
fn alike(seen: &BTreeMap<String, usize>) -> Vec<(&str, &str)> {
    let mut rows: Vec<(usize, &str)> = seen.iter().map(|(v, at)| (*at, v.as_str())).collect();
    rows.sort_unstable();
    let mut folded: BTreeMap<String, &str> = BTreeMap::new();
    let mut found = Vec::new();
    for (_, value) in rows {
        let text: String = serde_json::from_str(value).unwrap_or_default();
        let first = *folded.entry(text.trim().to_lowercase()).or_insert(value);
        if first != value {
            found.push((value, first));
        }
    }
    found
}

/// A field of the migration's `Row`, read from `json`.
fn field_source(json: &str, field: &str, rust: &str, optional: bool) -> String {
    let rename = match json == field {
        true => String::new(),
        false => format!("#[serde(rename = {json:?})]\n"),
    };
    let field = rust_field(field);
    match optional {
        true => format!("{rename}{field}: Option<{rust}>,\n"),
        false => format!("{rename}{field}: {rust},\n"),
    }
}

/// `.clone()` for what is not copied.
fn clone(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => ".clone()",
        _ => "",
    }
}

/// The value of the loaded row's own column for a linked key.
fn linked_value(link: &Link) -> String {
    let (ids, field) = (format!("{}_ids", link.field), rust_field(&link.field));
    let clone = clone(link.lookup.as_ref().map_or(link.kind, |l| l.id_kind));
    match link.optional {
        true => format!("row.{field}.as_ref().map(|value| {ids}[value]{clone}).into(),\n"),
        false => format!("{ids}[&row.{field}]{clone}.into(),\n"),
    }
}

/// The parts of a migration only one with links has.
#[derive(Default)]
struct Linked {
    about: String,
    tables: String,
    helpers: &'static str,
    /// The ids of the rows the file names, read before anything is written.
    lookups: String,
    /// The rows that link, written after the loaded ones.
    inserts: String,
    removes: String,
}

fn linked(
    table: &str,
    iden: &str,
    key: &Column,
    id: Option<(String, Kind)>,
    links: &[Link],
) -> Linked {
    let id = id.unwrap_or((String::new(), Kind::I32));
    let mut out = Linked {
        about: "//!\n".to_string(),
        helpers: HELPERS,
        ..Linked::default()
    };
    let mut tables = Vec::new();
    let mut inserts = String::new();
    for link in links {
        out.about.push_str(&format!("//! - {}\n", link.described()));
        let field = rust_field(&link.field);
        if let Some(l) = &link.lookup {
            let values = match (link.list, link.optional) {
                (false, false) => format!("rows.iter().map(|row| row.{field}.clone())"),
                (true, true) => {
                    format!("rows.iter().flat_map(|row| row.{field}.iter().flatten().cloned())")
                }
                _ => format!("rows.iter().flat_map(|row| row.{field}.iter().cloned())"),
            };
            let values = match link.kind {
                Kind::Text => values,
                _ => values.replace(".clone()", ""),
            };
            out.lookups.push_str(&format!(
                "let {}_ids: HashMap<{}, {}> = ids(db, [{:?}, {:?}, {:?}], {values}.collect()).await?;\n",
                link.field,
                link.kind.rust(),
                l.id_kind.rust(),
                l.table,
                l.column,
                l.id,
            ));
        }
        let Place::Rows(place) = &link.place else {
            continue;
        };
        tables.push(format!("({:?}, {:?})", place.table, place.parent));
        let whole = link.lines || !link.list;
        // What one value is called where the row is built.
        let value = match (whole, link.optional) {
            (true, false) => format!("row.{field}"),
            _ => "value".to_string(),
        };
        let stored = match &link.lookup {
            Some(l) if value == "value" => {
                format!("{}_ids[value]{}", link.field, clone(l.id_kind))
            }
            Some(l) => format!("{}_ids[&{value}]{}", link.field, clone(l.id_kind)),
            None if link.lines => format!("{value}.join(\"\\n\")"),
            None if link.kind == Kind::Text => format!("{value}.clone()"),
            None if value == "value" => "(*value)".to_string(),
            None => value.clone(),
        };
        let mut names = format!("{:?}, {:?}", place.parent, place.column);
        let mut values = format!(
            "loaded[&row.{}]{}.into(), {stored}.into()",
            rust_field(&key.field),
            clone(id.1)
        );
        for (name, literal) in &place.rest {
            names.push_str(&format!(", {name:?}"));
            values.push_str(&format!(", {literal}.into()"));
        }
        let push = format!("links.push([{values}]);");
        let each = match (whole, link.optional) {
            (true, false) => push,
            (true, true) => format!("if let Some(value) = &row.{field} {{ {push} }}"),
            (false, true) => format!("for value in row.{field}.iter().flatten() {{ {push} }}"),
            (false, false) => format!("for value in &row.{field} {{ {push} }}"),
        };
        inserts.push_str(&format!(
            "\nlet mut links = Vec::new();\nfor row in &rows {{ {each} }}\ninsert(db, {:?}, [{names}], links).await?;\n",
            place.table
        ));
    }
    if tables.is_empty() {
        out.helpers = HELPERS.split("\n/// Insert").next().unwrap_or(HELPERS);
        return out;
    }
    out.tables = format!(
        "/// The tables of rows linked to the loaded ones, and their column for its id.\n\
         const LINKED: [(&str, &str); {}] = [{}];\n",
        tables.len(),
        tables.join(", ")
    );
    out.inserts = format!(
        "let loaded: HashMap<{}, {}> = ids(db, [{table:?}, {:?}, {:?}], rows.iter().map(|row| row.{}{}).collect()).await?;\n{inserts}",
        key.kind.rust(),
        id.1.rust(),
        key.name,
        id.0,
        rust_field(&key.field),
        clone(key.kind),
    );
    out.removes = format!(
        "for (table, column) in LINKED {{
            let loaded = Query::select()
                .column({iden}::{})
                .from({iden}::Table)
                .and_where(among(chunk))
                .to_owned();
            let delete = Query::delete()
                .from_table(table)
                .and_where(Expr::col(column).in_subquery(loaded))
                .to_owned();
            manager.get_connection().execute(&delete).await?;
        }}\n",
        column_variant(&id.0)
    );
    out
}

const HELPERS: &str = r#"
/// The `id` of every row of `table` whose `key` is one of `wanted`. One the
/// table does not hold, or holds twice, refuses the load.
async fn ids<K, I>(
    db: &SchemaManagerConnection<'_>,
    [table, key, id]: [&'static str; 3],
    wanted: BTreeSet<K>,
) -> Result<HashMap<K, I>, DbErr>
where
    K: Clone + std::fmt::Display + Ord + std::hash::Hash + TryGetable + Into<Value>,
    I: TryGetable,
{
    let wanted: Vec<K> = wanted.into_iter().collect();
    let mut found = HashMap::new();
    for chunk in wanted.chunks(CHUNK) {
        let select = Query::select()
            .columns([key, id])
            .from(table)
            .and_where(Expr::col(key).is_in(chunk.iter().cloned()))
            .to_owned();
        for row in db.query_all(&select).await? {
            let name: K = row.try_get("", key)?;
            if found.insert(name.clone(), row.try_get("", id)?).is_some() {
                return Err(DbErr::Custom(format!(
                    "{FILE}: `{table}` holds `{key}` {name} twice. Nothing was loaded"
                )));
            }
        }
    }
    let missing = wanted.iter().filter(|name| !found.contains_key(*name));
    let missing: Vec<String> = missing.take(5).map(K::to_string).collect();
    if !missing.is_empty() {
        return Err(DbErr::Custom(format!(
            "{FILE}: `{table}` has no `{key}` {}. Nothing was loaded",
            missing.join(", ")
        )));
    }
    Ok(found)
}

/// Insert `rows` into `table`.
async fn insert<const N: usize>(
    db: &SchemaManagerConnection<'_>,
    table: &'static str,
    columns: [&'static str; N],
    rows: Vec<[Expr; N]>,
) -> Result<(), DbErr> {
    for chunk in rows.chunks(CHUNK) {
        let mut insert = Query::insert();
        insert.into_table(table).columns(columns);
        for row in chunk {
            insert.values_panic(row.clone());
        }
        db.execute(&insert).await?;
    }
    Ok(())
}
"#;

fn migration_source(
    file: &str,
    rows: &[Row],
    entity: &Value,
    columns: &[Column],
    key: &Column,
    links: &[Link],
    exact: bool,
) -> Result<String, String> {
    let (count, chunk) = (rows.len(), chunk(rows));
    let table = entity["name"].as_str().unwrap_or_default();
    let iden = enum_name(table);
    let mut fields = String::new();
    let mut variants = table_variant(&iden, table);
    let mut spelled = BTreeSet::new();
    if let Some(twin) = columns
        .iter()
        .find(|column| !spelled.insert(column_variant(&column.name)))
    {
        return Err(format!(
            "`{}` and another column of `{table}` differ only in signs a Rust name cannot have",
            twin.name
        ));
    }
    let mut names = String::new();
    let mut values = String::new();
    for column in columns {
        let id = column_variant(&column.name);
        variants.push_str(&variant(&id, &column.name));
        names.push_str(&format!("{iden}::{id},\n"));
        match &column.source {
            Source::Same(literal) => values.push_str(&format!("{literal}.into(),\n")),
            Source::Linked => values.extend(
                links
                    .iter()
                    .find(|link| matches!(&link.place, Place::Column(own) if *own == column.name))
                    .map(linked_value),
            ),
            Source::Key(json) => {
                let field = rust_field(&column.field);
                let (rust, value) = match (column.lines, column.optional) {
                    (true, true) => (
                        "Vec<String>",
                        format!("{field}.as_ref().map(|lines| lines.join(\"\\n\"))"),
                    ),
                    (true, false) => ("Vec<String>", format!("{field}.join(\"\\n\")")),
                    _ => (column.kind.rust(), format!("{field}{}", clone(column.kind))),
                };
                fields.push_str(&field_source(json, &column.field, rust, column.optional));
                values.push_str(&format!("row.{value}.into(),\n"));
            }
        }
    }
    for link in links {
        let rust = match link.list {
            true => format!("Vec<{}>", link.kind.rust()),
            false => link.kind.rust().to_string(),
        };
        fields.push_str(&field_source(&link.key, &link.field, &rust, link.optional));
    }
    let extra = if links.is_empty() {
        Linked::default()
    } else {
        // Only rows of another table hold the loaded row's id.
        let id = match links.iter().any(|l| matches!(l.place, Place::Rows(_))) {
            true => Some(links::id(entity)?),
            false => None,
        };
        if let Some((id, _)) = &id
            && !columns.iter().any(|column| column.name == *id)
        {
            variants.push_str(&variant(&column_variant(id), id));
        }
        linked(table, &iden, key, id, links)
    };
    // Capitals do not tell two text keys apart, unless --exact says so.
    let folded = key.kind == Kind::Text && !exact;
    let sets = match (links.is_empty(), folded) {
        (true, false) => "HashSet",
        (true, true) => "{HashMap, HashSet}",
        (false, _) => "{BTreeSet, HashMap, HashSet}",
    };
    let prelude = match links.is_empty() {
        true => "prelude::*",
        false => "{prelude::*, sea_orm::TryGetable}",
    };
    let removed = match extra.tables.is_empty() {
        true => "rows it added.",
        false => "rows it added with all that is linked to them.",
    };
    let Linked {
        about,
        tables,
        helpers,
        lookups,
        inserts,
        removes,
    } = extra;
    let field = rust_field(&key.field);
    let key_id = column_variant(&key.name);
    let key_name = &key.name;
    let key_type = key.kind.rust();
    let (key_value, key_text) = match key.kind {
        Kind::Text => (format!("row.{field}.clone()"), ""),
        _ => (format!("row.{field}"), ".to_string()"),
    };
    let (told, seen) = match folded {
        true => (
            ", whatever its capitals\n//! and the spaces around it",
            format!("row.{field}.trim().to_lowercase()"),
        ),
        false => ("", format!("&row.{field}")),
    };
    // Lowercased here and not in SQL: SQLite's LOWER knows ASCII alone.
    let refuse = match folded {
        true => format!(
            r#"let given: HashMap<String, &str> = rows
            .iter()
            .map(|row| (row.{field}.trim().to_lowercase(), row.{field}.as_str()))
            .collect();
        let select = Query::select()
            .column({iden}::{key_id})
            .from({iden}::Table)
            .to_owned();
        let mut taken = Vec::new();
        for row in db.query_all(&select).await? {{
            let stored: String = row.try_get("", "{key_name}")?;
            match given.get(&stored.trim().to_lowercase()) {{
                Some(given) if *given == stored => taken.push(stored),
                Some(given) => taken.push(format!("{{stored:?}} (written {{given:?}} in the file)")),
                None => {{}}
            }}
        }}
        // The database may take more as equal, as MySQL does `e` and `é`, and
        // `down` would remove that too.
        let unlike = if taken.is_empty() {{ &rows[..] }} else {{ &[] }};
        for chunk in unlike.chunks(CHUNK) {{
            let select = Query::select()
                .column({iden}::{key_id})
                .from({iden}::Table)
                .and_where(among(chunk))
                .to_owned();
            for row in db.query_all(&select).await? {{
                taken.push(row.try_get("", "{key_name}")?);
            }}
        }}
        taken.truncate(5);
        if !taken.is_empty() {{
            return Err(DbErr::Custom(format!(
                "{{FILE}}: `{table}` already holds `{key_name}` {{}}. Nothing was loaded",
                taken.join(", ")
            )));
        }}"#
        ),
        false => format!(
            r#"for chunk in rows.chunks(CHUNK) {{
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
        }}"#
        ),
    };
    Ok(format!(
        r#"//! Load the {count} rows of `{file}` into `{table}`, all or none.
//!
//! `{key_name}` tells one row from another{told}.
//! The load is refused before it writes when the table already holds one of
//! them, and `down` removes the {removed}
{about}
use std::collections::{sets};

use sea_orm_migration::{prelude};
use serde::Deserialize;

const FILE: &str = "{file}";
const DATA: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/{file}"));
const ROWS: usize = {count};
/// Rows to a statement, which keeps each one inside a database's limits.
const CHUNK: usize = {chunk};
{tables}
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
    if let Some(row) = rows.iter().find(|row| !seen.insert({seen})) {{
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
{helpers}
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
        {refuse}
        {lookups}for chunk in rows.chunks(CHUNK) {{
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
        {inserts}Ok(())
    }}

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {{
        for chunk in rows()?.chunks(CHUNK) {{
            {removes}            let delete = Query::delete()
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
    ))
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

/// `loaded` is each table the migration writes, with how many rows it adds.
fn test_source(file: &str, loaded: &[(&str, usize)], module: &str, name: &str) -> String {
    let tables = loaded.len();
    let loaded: Vec<String> = loaded
        .iter()
        .map(|(table, count)| format!("({table:?}, {count})"))
        .collect();
    let loaded = loaded.join(", ");
    format!(
        r#"//! `{file}` loads whole, is refused a second time, and rolls back.

use sea_orm::{{ConnectionTrait, DatabaseConnection}};
use sea_orm_migration::prelude::*;

use crate::migrations::Migrator;

const MIGRATION: &str = "{module}";
/// Each table the migration writes, and how many rows it adds.
const LOADED: [(&str, i64); {tables}] = [{loaded}];

async fn count(db: &DatabaseConnection) -> Vec<i64> {{
    let mut counts = Vec::new();
    for (table, _) in LOADED {{
        let select = Query::select()
            .expr(Expr::col(Asterisk).count())
            .from(table)
            .to_owned();
        let row = db.query_one(&select).await.unwrap().unwrap();
        counts.push(row.try_get_by_index(0).unwrap());
    }}
    counts
}}

/// A database of its own, brought to the migration before this one: what a
/// later migration does to the rows is not this test's to answer for.
#[tokio::test]
async fn {name}_once_and_back() {{
    super::db_probe::empty(async |db| {{
        let migrations = Migrator::migrations();
        let at = migrations
            .iter()
            .position(|migration| migration.name() == MIGRATION)
            .unwrap();
        Migrator::up(db, Some(at as u32)).await.unwrap();
        let before = count(db).await;
        let after: Vec<i64> = before.iter().zip(LOADED).map(|(n, (_, added))| n + added).collect();

        Migrator::up(db, Some(1)).await.unwrap();
        assert_eq!(count(db).await, after);

        let again = migrations[at].up(&SchemaManager::new(db)).await;
        let refused = again.unwrap_err().to_string();
        assert!(refused.contains("already holds"), "{{refused}}");
        assert_eq!(count(db).await, after);

        Migrator::down(db, Some(1)).await.unwrap();
        assert_eq!(count(db).await, before);
    }})
    .await;
}}
"#
    )
}

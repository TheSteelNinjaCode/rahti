//! The keys of a data file that belong to another table.
//!
//! `--link category=category.name` names a table and a column, and the
//! entities say the rest. A table with a column for the loaded row's id takes
//! the values as rows of its own. Any other is looked up, and the id found
//! goes in the loaded row's own column or in the table that joins the two.
use super::{
    Kind, Options, Problems, Row, fault, kind_of, quoted, said, same_in_all, whole_number_or_text,
};
use crate::generate::{pascal, snake};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    path::Path,
};

/// The table a value is looked up in.
pub(super) struct Lookup {
    pub table: String,
    pub column: String,
    pub id: String,
    pub id_kind: Kind,
}

/// The table that gets a row for each value.
pub(super) struct Rows {
    pub table: String,
    /// Its column for the loaded row's id.
    pub parent: String,
    /// Its column for the value, or for the id the value was looked up as.
    pub column: String,
    /// The same value in every row, as a Rust literal.
    pub rest: Vec<(String, String)>,
}

pub(super) enum Place {
    /// This column of the loaded row.
    Column(String),
    Rows(Rows),
}

pub(super) struct Link {
    pub key: String,
    /// The key as a field of the migration's `Row`.
    pub field: String,
    pub kind: Kind,
    /// Each row holds an array of values.
    pub list: bool,
    /// The array is one text, a value to a line.
    pub lines: bool,
    /// A row may leave the key out.
    pub optional: bool,
    /// What the added rows may not share: the row they are linked to, their
    /// value, or the two together.
    single: BTreeSet<(bool, bool)>,
    /// The most characters the entity says the column holds.
    length: Option<u64>,
    pub lookup: Option<Lookup>,
    pub place: Place,
}

impl Link {
    /// What the migration does with the key, for its reader.
    pub fn described(&self) -> String {
        match (&self.lookup, &self.place) {
            (Some(l), Place::Column(own)) => format!(
                "`{}` is the row of `{}` with that `{}`, kept in `{own}`",
                self.key, l.table, l.column
            ),
            (Some(l), Place::Rows(rows)) => format!(
                "`{}` is the row of `{}` with that `{}`, joined by `{}`",
                self.key, l.table, l.column, rows.table
            ),
            (None, Place::Rows(rows)) => format!(
                "`{}` is kept in `{}`, as its `{}`",
                self.key, rows.table, rows.column
            ),
            (None, Place::Column(own)) => format!("`{}` is kept in `{own}`", self.key),
        }
    }

    /// The table the migration adds rows to for this key, and how many.
    pub fn added(&self, rows: &[Row]) -> Option<(&str, usize)> {
        let Place::Rows(place) = &self.place else {
            return None;
        };
        let count = rows
            .iter()
            .filter_map(|row| row.get(&self.key))
            .map(|value| match value {
                Value::Null => 0,
                Value::Array(values) if !self.lines => values.len(),
                _ => 1,
            })
            .sum();
        Some((&place.table, count))
    }
}

impl Rows {
    /// The unique columns of `table`, by whether the parent and the value are
    /// among them. The rest are the same in every row.
    fn single(&self, table: &Value) -> BTreeSet<(bool, bool)> {
        let given = |name: &String| {
            [&self.parent, &self.column].contains(&name)
                || self.rest.iter().any(|(rest, _)| rest == name)
        };
        super::unique_sets(table)
            .into_iter()
            .filter(|set| set.iter().all(given))
            .map(|set| (set.contains(&self.parent), set.contains(&self.column)))
            .collect()
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn all(entity: &Value) -> impl Iterator<Item = &Value> {
    entity["columns"].as_array().into_iter().flatten()
}

fn named<'a>(entity: &'a Value, column: &str) -> Option<&'a Value> {
    all(entity).find(|c| c["name"] == column)
}

/// The one column that is the table's primary key, and its type.
pub(super) fn id(entity: &Value) -> Result<(String, Kind), String> {
    let mut keys = all(entity).filter(|c| c["primaryKey"] == true);
    let (Some(only), None) = (keys.next(), keys.next()) else {
        return Err(format!(
            "`{}` has no single-column primary key for another table to hold",
            text(&entity["name"])
        ));
    };
    let kind = kind_of(only)?;
    if !whole_number_or_text(kind) {
        return Err(format!(
            "`{}` is a {}, and an id is text or a whole number",
            text(&only["name"]),
            kind.rust()
        ));
    }
    Ok((text(&only["name"]).to_string(), kind))
}

/// The columns of `from` that point at a row of `to`, each with the column of
/// `to` it holds: those of a `belongs_to` relation, and the one named after
/// the table, which holds its id.
fn pointers(from: &Value, to: &Value) -> BTreeMap<String, String> {
    let id = id(to).map(|(name, _)| name).unwrap_or_default();
    // A relation names a column by its variant, or by its field.
    let column = |entity: &Value, written: &Value| -> Option<String> {
        let name = text(written).rsplit("::").next()?.trim().to_string();
        let found = all(entity).find(|c| {
            let field = text(&c["field"]).trim_start_matches("r#");
            field == name || pascal(field) == name
        })?;
        Some(text(&found["name"]).to_string())
    };
    let relations = from["relations"].as_array().into_iter().flatten();
    let mut found: BTreeMap<String, String> = relations
        .filter(|r| r["kind"] == "belongs_to")
        .filter(|r| {
            let path: Vec<&str> = text(&r["target"]).split("::").map(str::trim).collect();
            path.len() > 1 && path[path.len() - 2].trim_start_matches("r#") == to["module"]
        })
        .filter_map(|r| {
            let held = match r["to"].is_string() {
                true => column(to, &r["to"])?,
                false => id.clone(),
            };
            Some((column(from, &r["from"])?, held))
        })
        .collect();
    let usual = format!("{}_id", text(&to["name"]));
    if !id.is_empty() && named(from, &usual).is_some() {
        found.entry(usual).or_insert(id);
    }
    found
}

/// The column of `from` for the loaded row's id. One that holds another of
/// its columns is not written.
fn parent(from: &Value, main: &Value) -> Result<Option<String>, String> {
    let Some((column, held)) = pointer(from, main, text(&main["name"]))? else {
        return Ok(None);
    };
    if held != id(main)?.0 {
        return Err(format!(
            "`{}.{column}` holds the `{held}` of a `{}` and not its id. {BY_HAND}",
            text(&from["name"]),
            text(&main["name"])
        ));
    }
    Ok(Some(column))
}

/// The pointer to use for `key`: the only one, or the one named after it.
fn pointer(from: &Value, to: &Value, key: &str) -> Result<Option<(String, String)>, String> {
    let found = pointers(from, to);
    let after = format!("{}_id", field_name(key));
    if found.len() < 2 || found.contains_key(&after) {
        let one = found.get_key_value(&after).or(found.first_key_value());
        let Some((column, held)) = one else {
            return Ok(None);
        };
        let kinds = [(from, column), (to, held)]
            .map(|(entity, column)| named(entity, column).map_or(Err(String::new()), kind_of));
        let [holds, held_kind] = kinds;
        if (holds? == Kind::Text) != (held_kind? == Kind::Text) {
            return Err(format!(
                "`{}.{column}` cannot hold `{}.{held}`: one is text and the other a number",
                text(&from["name"]),
                text(&to["name"])
            ));
        }
        return Ok(Some((column.clone(), held.clone())));
    }
    Err(format!(
        "`{}` points at `{}` from {}, and `{key}` could be any of them. {BY_HAND}",
        text(&from["name"]),
        text(&to["name"]),
        quoted(found.keys().map(String::as_str))
    ))
}

const BY_HAND: &str = "Leave it out with --skip and add it to the migration: see \"Linked tables\" in \
     docs/conventions/database.md";

fn field_name(key: &str) -> String {
    let plain = key.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let name = snake(&plain);
    let starts_well = name.starts_with(|c: char| c.is_ascii_lowercase());
    // Rust has no field of these names, not even a raw one.
    if starts_well && !["crate", "self", "super"].contains(&name.as_str()) {
        name
    } else {
        format!("key_{}", name.trim_start_matches('_'))
    }
}

/// Whether the key holds arrays, and whether a row goes without it.
fn shape(rows: &[Row], key: &str) -> Result<(bool, bool), String> {
    let mut first: [Option<usize>; 2] = [None, None];
    let mut optional = false;
    for (at, row) in rows.iter().enumerate() {
        match row.get(key) {
            None | Some(Value::Null) => optional = true,
            Some(value) => {
                first[usize::from(value.is_array())].get_or_insert(at + 1);
            }
        }
    }
    match first {
        [Some(one), Some(list)] => Err(format!(
            "`{key}` is one value in row {one} and a list in row {list}. Write it one way"
        )),
        [_, list] => Ok((list.is_some(), optional)),
    }
}

/// The columns of a table of links that are neither side of the link: the
/// same value for every row, or one the database fills in.
fn rest<'a>(
    entity: &'a Value,
    used: [&str; 2],
    options: &Options<'a>,
    settled: &mut BTreeSet<String>,
) -> Result<Vec<(String, String)>, String> {
    let table = text(&entity["name"]);
    let mut rest = Vec::new();
    for column in all(entity) {
        let name = text(&column["name"]);
        if used.contains(&name) {
            continue;
        }
        let alone = all(entity).filter(|c| c["primaryKey"] == true).count() == 1;
        let unique = column["unique"] == true || (alone && column["primaryKey"] == true);
        let full = format!("{table}.{name}");
        if let Some(value) = options.set.get(full.as_str()) {
            let kind = kind_of(column)?;
            let literal = kind
                .literal(value)
                .ok_or(format!("--set {full}={value} is not a {}", kind.rust()))?;
            if unique {
                return Err(same_in_all(&full));
            }
            rest.push((name.to_string(), literal));
            settled.insert(full);
        } else if options.skip.contains(full.as_str()) {
            settled.insert(full);
        } else if column["optional"] == true {
            println!("note: nothing gives `{full}` a value, and it is left empty");
        } else if column["autoIncrement"] != true {
            return Err(format!(
                "`{table}` needs a `{name}`. Give every row the same one with --set \
                 {full}=<value>, or --skip {full} if the database has a default"
            ));
        }
    }
    Ok(rest)
}

/// Every `--link`, settled against the entities in `models`.
pub(super) fn resolve(
    models: &Path,
    entity: &Value,
    rows: &[Row],
    options: &Options,
) -> Result<Vec<Link>, String> {
    let main = text(&entity["name"]);
    let entities = rahti_build::db_catalog::entities(models)?;
    let mut links: Vec<Link> = Vec::new();
    let mut settled = BTreeSet::new();
    for (&key, &(table, column)) in &options.link {
        if options.skip.contains(key) {
            return Err(format!("`{key}` is in --link and in --skip. Drop one"));
        }
        if !rows.iter().any(|row| row.contains_key(key)) {
            return Err(format!("--link {key}: no row of the file has that key"));
        }
        let target = rahti_build::db_catalog::entity(models, table)?;
        if target["schema"].is_string() {
            return Err(format!(
                "`{table}` is in a named schema, which --link does not write. {BY_HAND}"
            ));
        }
        if table == main {
            return Err(format!(
                "`{key}` points at a row of `{main}` itself, which may be further down the same \
                 file. {BY_HAND}"
            ));
        }
        let target_column = named(&target, column).ok_or_else(|| {
            format!(
                "`{table}` has no column `{column}`. It has {}",
                quoted(all(&target).map(|c| text(&c["name"])))
            )
        })?;
        let kind = kind_of(target_column)?;
        let lines = options.lines.contains(key);
        let (list, mut optional) = shape(rows, key)?;
        let mut joins: Vec<&Value> = entities
            .iter()
            .filter(|e| e["name"] != main && e["name"] != table && !e["schema"].is_string())
            .filter(|e| !pointers(e, entity).is_empty() && !pointers(e, &target).is_empty())
            .collect();
        // A table keyed by the pair is there to join them. One with a key of
        // its own, a notification of a comment on a post, may be more.
        let paired = |join: &&Value| {
            let keyed = |found: BTreeMap<String, String>| {
                found
                    .keys()
                    .any(|name| named(join, name).is_some_and(|c| c["primaryKey"] == true))
            };
            keyed(pointers(join, entity)) && keyed(pointers(join, &target))
        };
        let pair = joins.iter().any(paired);
        if pair {
            joins.retain(paired);
        }
        // A row that has to name its `main` row belongs to it, and is added. One
        // that may is looked up when the tables have another way to meet.
        let back = pointers(&target, entity);
        let belongs = back
            .keys()
            .any(|name| named(&target, name).is_some_and(|c| c["optional"] != true));
        let other_way = pair || !list && !pointers(entity, &target).is_empty();
        let child = match belongs || !back.is_empty() && !other_way {
            true => parent(&target, entity)?,
            false => None,
        };

        let (lookup, place) = if let Some(parent) = child {
            if parent == column {
                return Err(format!(
                    "`{table}.{column}` holds the id of the `{main}` row. Name the column that \
                     holds `{key}`"
                ));
            }
            let is_key = |c: &Value| c["primaryKey"] == true;
            let single = named(&target, &parent).is_some_and(|c| c["unique"] == true)
                || all(&target).filter(|c| is_key(c)).count() == 1
                    && named(&target, &parent).is_some_and(is_key);
            if list && single && !lines {
                return Err(format!(
                    "`{key}` is a list, and `{table}` holds one row for each `{main}`. Store the \
                     list as lines of one text with --lines {key}"
                ));
            }
            let rest = rest(&target, [&parent, column], options, &mut settled)?;
            let place = Rows {
                table: table.to_string(),
                parent,
                column: column.to_string(),
                rest,
            };
            (None, Place::Rows(place))
        } else {
            if !whole_number_or_text(kind) {
                return Err(format!(
                    "`{table}.{column}` is a {}, and a row is looked up by text or a whole number",
                    kind.rust()
                ));
            }
            let own = pointer(entity, &target, key)?;
            let held;
            let place = match (own, joins.as_slice()) {
                (Some((own, column)), _) if !list => {
                    held = column;
                    optional = named(entity, &own).is_some_and(|c| c["optional"] == true);
                    Place::Column(own)
                }
                (_, [join]) => {
                    let missing = || format!("`{}` does not join them", text(&join["name"]));
                    let parent = parent(join, entity)?.ok_or_else(missing)?;
                    let (column, of) = pointer(join, &target, key)?.ok_or_else(missing)?;
                    held = of;
                    Place::Rows(Rows {
                        table: text(&join["name"]).to_string(),
                        rest: rest(join, [&parent, &column], options, &mut settled)?,
                        parent,
                        column,
                    })
                }
                (Some((own, _)), []) => {
                    return Err(format!(
                        "`{key}` is a list, and `{main}` has room for one in `{own}`"
                    ));
                }
                (None, []) => {
                    return Err(format!(
                        "nothing links `{main}` to `{table}`: no `{table}_id` in `{main}`, no \
                         `{main}_id` in `{table}`, and no table with both"
                    ));
                }
                (_, several) => {
                    return Err(format!(
                        "{} each join `{main}` to `{table}`. {BY_HAND}",
                        quoted(several.iter().map(|e| text(&e["name"])))
                    ));
                }
            };
            let id_kind = named(&target, &held).map_or(Err(String::new()), kind_of)?;
            let lookup = Lookup {
                table: table.to_string(),
                column: column.to_string(),
                id: held,
                id_kind,
            };
            (Some(lookup), place)
        };
        if lines && (lookup.is_some() || !list || kind != Kind::Text) {
            return Err(format!(
                "--lines {key} stores a list as one text, and this is not a list kept in a text \
                 column"
            ));
        }
        let same = links.iter().find(|other| match (&other.place, &place) {
            (Place::Rows(a), Place::Rows(b)) => a.table == b.table,
            (Place::Column(a), Place::Column(b)) => a == b,
            _ => false,
        });
        if let Some(other) = same {
            return Err(format!(
                "`{}` and `{key}` go to the same place. {BY_HAND}",
                other.key
            ));
        }
        let single = match &place {
            Place::Rows(added) => {
                let holder = match lookup {
                    Some(_) => joins[0],
                    None => &target,
                };
                let mut single = added.single(holder);
                if lookup.is_some() {
                    single.insert((true, true));
                }
                single
            }
            Place::Column(_) => BTreeSet::new(),
        };
        links.push(Link {
            key: key.to_string(),
            field: field_name(key),
            kind,
            list,
            lines,
            optional,
            single,
            length: target_column["length"].as_u64(),
            lookup,
            place,
        });
    }
    let stray: Vec<&str> = options
        .set
        .keys()
        .chain(&options.skip)
        .copied()
        .filter(|name| name.contains('.') && !settled.contains(*name))
        .filter(|name| !rows.iter().any(|row| row.contains_key(*name)))
        .collect();
    if !stray.is_empty() {
        return Err(format!(
            "{} is not a column of a table a --link adds rows to",
            quoted(stray)
        ));
    }
    Ok(links)
}

/// Give every link a field of its own beside the ones `taken`.
pub(super) fn name_fields(links: &mut [Link], taken: &[&str]) {
    let mut taken: BTreeSet<String> = taken.iter().map(|name| name.to_string()).collect();
    for link in links {
        while !taken.insert(link.field.clone()) {
            link.field.push_str("_name");
        }
    }
}

/// A list stored as lines of one text: strings, none of them two lines.
pub(super) fn not_lines(value: &Value) -> Option<String> {
    let Some(values) = value.as_array() else {
        return Some(format!("is {}, not a list", said(value)));
    };
    values.iter().find_map(|value| match value.as_str() {
        None => Some(format!("holds {}, not a String", said(value))),
        Some(line) if line.contains('\0') => {
            Some(format!("holds {}, which has a NUL character", said(value)))
        }
        Some(line) if line.contains(['\n', '\r']) => {
            Some(format!("holds {}, which is two lines", said(value)))
        }
        Some(_) => None,
    })
}

/// Every linked value has its column's type, and none is given twice in a row.
pub(super) fn check(links: &[Link], rows: &[Row], problems: &mut Problems) {
    for link in links {
        let key = &link.key;
        let mut without = 0;
        let mut first: BTreeMap<(Option<usize>, Option<String>), usize> = BTreeMap::new();
        for (at, row) in rows.iter().enumerate().map(|(at, row)| (at + 1, row)) {
            let Some(value) = row.get(key).filter(|value| !value.is_null()) else {
                if !link.optional {
                    problems.add(at, format!("`{key}` is missing"));
                }
                without += 1;
                continue;
            };
            if link.lines {
                if let Some(said) = not_lines(value) {
                    problems.add(at, format!("`{key}` {said}"));
                }
                continue;
            }
            let one = std::slice::from_ref(value);
            for value in value.as_array().map_or(one, Vec::as_slice) {
                if let Some(fault) = fault(link.kind, link.length, value) {
                    problems.add(at, format!("`{key}` holds {fault}"));
                    continue;
                }
                for &(parent, own) in &link.single {
                    let same = (parent.then_some(at), own.then(|| value.to_string()));
                    let row = match first.entry(same) {
                        Entry::Vacant(free) => {
                            free.insert(at);
                            continue;
                        }
                        Entry::Occupied(taken) => *taken.get(),
                    };
                    let table = match &link.place {
                        Place::Rows(added) => &added.table,
                        Place::Column(own) => own,
                    };
                    problems.add(
                        at,
                        match (row == at, own) {
                            (true, true) => format!("`{key}` holds {value} twice"),
                            (false, true) => {
                                format!("`{key}` {value} is also in row {row}")
                            }
                            (true, false) => {
                                format!("`{key}` holds more than one, and `{table}` takes one")
                            }
                            (false, false) => {
                                format!("`{key}` adds a second row, and `{table}` takes one")
                            }
                        },
                    );
                    break;
                }
            }
        }
        if link.optional && without > 0 {
            println!("note: {without} row(s) have no `{key}`, and are loaded without one");
        }
    }
}

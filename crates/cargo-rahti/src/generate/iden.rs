//! The identifier enum a migration names its table and columns with.
use super::{pascal, snake};

/// The enum's name: the table's, unless the migration already uses that name
/// for something else.
pub(super) fn enum_name(table: &str) -> String {
    let name = ident(table);
    match name.as_str() {
        "Row"
        | "Migration"
        | "Query"
        | "Expr"
        | "ExprTrait"
        | "DbErr"
        | "SchemaManager"
        | "SchemaManagerConnection"
        | "MigrationTrait"
        | "ConnectionTrait"
        | "HashSet"
        | "HashMap"
        | "BTreeSet"
        | "TryGetable"
        | "Table"
        | "Value"
        | "Deserialize"
        | "String"
        | "Option"
        | "Vec"
        | "Box"
        | "Result"
        | "Some"
        | "None"
        | "Ok"
        | "Err"
        | "Clone"
        | "Ord"
        | "Into"
        | "Send"
        | "Sync"
        | "Self" => format!("{name}Table"),
        _ => name,
    }
}

/// The enum's variant for a column.
pub(super) fn column_variant(column: &str) -> String {
    match ident(column) {
        name if name == "Table" || name == "Self" => format!("{name}Column"),
        name => name,
    }
}

/// A variant as the enum declares it, spelled out when the derive would read
/// another name from it: `x_y` is `XY`, and `XY` alone would be `xy`.
pub(super) fn variant(variant: &str, name: &str) -> String {
    let letters: Vec<char> = variant.chars().collect();
    let run = letters
        .windows(2)
        .any(|pair| pair.iter().all(char::is_ascii_uppercase));
    if snake(variant) == name && !run {
        format!("{variant},\n")
    } else {
        format!("#[sea_orm(iden = {name:?})]\n{variant},\n")
    }
}

/// The `Table` variant of the enum named `iden`.
pub(super) fn table_variant(iden: &str, table: &str) -> String {
    // The derive reads the table from the enum's own name.
    match variant(iden, table).starts_with('#') {
        true => format!("#[sea_orm(iden = {table:?})]\nTable,\n"),
        false => "Table,\n".to_string(),
    }
}

/// A database name as a Rust type or variant name. One can be anything a
/// quoted SQL name can: `first-name`, `2fa`.
fn ident(name: &str) -> String {
    let plain = name.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let name = pascal(&plain);
    match name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        true => name,
        false => format!("N{name}"),
    }
}

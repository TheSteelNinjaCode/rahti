//! Best-effort source evidence. Never load the application's database or run a migration.
use crate::{components::snake_case, db::Scan, scanner::Entry};
use quote::ToTokens;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use syn::{
    Attribute, Expr, Item, Meta, Token, Type,
    punctuated::Punctuated,
    visit::{self, Visit},
};

#[cfg(test)]
#[path = "tests/db_catalog.rs"]
mod tests;

fn literal(expr: &Expr) -> Option<String> {
    if let Expr::Lit(l) = expr
        && let syn::Lit::Str(s) = &l.lit
    {
        Some(s.value())
    } else {
        None
    }
}

fn flags(attrs: &[Attribute]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for attr in attrs.iter().filter(|a| a.path().is_ident("sea_orm")) {
        let Ok(meta) = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else {
            continue;
        };
        for part in meta {
            let Some(key) = part.path().get_ident() else {
                continue;
            };
            match &part {
                Meta::Path(_) => {
                    out.insert(key.to_string(), String::new());
                }
                Meta::NameValue(n) if let Some(v) = literal(&n.value) => {
                    out.insert(key.to_string(), v);
                }
                Meta::NameValue(n) if key == "auto_increment" => {
                    out.insert(key.to_string(), n.value.to_token_stream().to_string());
                }
                _ => {}
            }
        }
    }
    out
}

/// The entities in the files directly in `dir`, read from their source as it
/// is now and ordered by table. Each has a `name`, `schema`, `module`,
/// `relations` and `columns`, and each column a `name`, `field`, `rustType`,
/// `optional`, `primaryKey`, `autoIncrement` and `unique`.
pub fn entities(dir: &Path) -> Result<Vec<Value>, String> {
    let files = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut found: Vec<Value> = files
        .flatten()
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "rs"))
        .filter_map(|path| {
            let ast = syn::parse_file(&fs::read_to_string(&path).ok()?).ok()?;
            model(&path.to_string_lossy(), &ast)
        })
        .collect();
    found.sort_by_key(|entity| entity["name"].to_string());
    Ok(found)
}

/// The entity of `table` among [`entities`]. The error names the tables
/// there are.
pub fn entity(dir: &Path, table: &str) -> Result<Value, String> {
    let mut all = entities(dir)?;
    if let Some(at) = all.iter().position(|entity| entity["name"] == table) {
        return Ok(all.swap_remove(at));
    }
    let known: Vec<&str> = all.iter().filter_map(|e| e["name"].as_str()).collect();
    Err(format!(
        "no entity is of the table `{table}`. The tables are: {}",
        known.join(", ")
    ))
}

fn model(file: &str, ast: &syn::File) -> Option<Value> {
    let module = Path::new(file).file_stem()?.to_str()?;
    let mut relations = Vec::new();
    let mut table = None;
    for item in &ast.items {
        match item {
            Item::Struct(s) if s.ident == "Model" => {
                let attrs = flags(&s.attrs);
                let name = attrs.get("table_name")?;
                let mut columns = Vec::new();
                for field in &s.fields {
                    let Some(id) = &field.ident else { continue };
                    let a = flags(&field.attrs);
                    if a.contains_key("ignore") {
                        continue;
                    }
                    if let Some(target) = related(&field.ty) {
                        for kind in ["belongs_to", "has_one", "has_many"] {
                            if a.contains_key(kind) {
                                relations.push(json!({"name":id.to_string(),"kind":kind,
                                    "target":target,"from":a.get("from"),"to":a.get("to"),
                                    "line":id.span().start().line}));
                            }
                        }
                        continue;
                    }
                    let optional = matches!(&field.ty,Type::Path(p) if p.path.segments.last().is_some_and(|s|s.ident=="Option"));
                    let rust = id.to_string();
                    let plain = rust.trim_start_matches("r#");
                    let style = attrs.get("rename_all").map(String::as_str);
                    let column = match a.get("column_name") {
                        Some(name) => name.clone(),
                        None => column_of(plain, style),
                    };
                    columns.push(json!({"name":column,"field":rust,"rustType":field.ty.to_token_stream().to_string(),
                        "line":id.span().start().line,"optional":optional,"primaryKey":a.contains_key("primary_key"),
                        "autoIncrement":a.get("auto_increment").map(|v|v!="false"),
                        "unique":a.contains_key("unique"),"indexed":a.contains_key("indexed"),
                        "uniqueKey":a.get("unique_key"),
                        "length":a.get("column_type").and_then(|ty| length(ty))}));
                }
                number_keys(&mut columns);
                table = Some(
                    json!({"name":name,"schema":attrs.get("schema_name"),"module":module,"file":file,"columns":columns,
                    "migrations":[],"readers":[],"writers":[]}),
                );
            }
            Item::Enum(e) if e.ident == "Relation" => {
                for variant in &e.variants {
                    let a = flags(&variant.attrs);
                    for kind in ["belongs_to", "has_one", "has_many"] {
                        if let Some(target) = a.get(kind) {
                            relations.push(json!({"name":variant.ident.to_string(),"kind":kind,"target":target,
                                "from":a.get("from"),"to":a.get("to"),"line":variant.ident.span().start().line}));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut table = table?;
    table["relations"] = json!(relations);
    Some(table)
}

/// The entity a field of SeaORM's own relation types stands for: such a field
/// is a relation and not a column.
fn related(ty: &Type) -> Option<String> {
    let Type::Path(path) = ty else { return None };
    let last = path.path.segments.last()?;
    if !["HasOne", "HasMany", "BelongsTo"].contains(&last.ident.to_string().as_str()) {
        return None;
    }
    let inside = last.arguments.to_token_stream().to_string();
    let inside = inside.trim_matches(|c| "<> ".contains(c));
    Some(inside.rsplit('<').next()?.trim().to_string())
}

/// The characters a `column_type` has room for: `String(StringLen::N(50))`.
fn length(ty: &str) -> Option<u64> {
    let (kind, size) = ty.split_once('(')?;
    if !["String", "Char"].contains(&kind.trim()) {
        return None;
    }
    let digits: String = size.chars().filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The column SeaORM gives a field under the entity's `rename_all`, or under
/// none: `type_` is `type`.
fn column_of(field: &str, style: Option<&str>) -> String {
    use heck::*;
    let Some(style) = style else {
        return field.to_snake_case();
    };
    // It renames the variant and not the field.
    let variant = field.to_upper_camel_case();
    match style {
        "PascalCase" | "camel_case" => variant,
        "camelCase" | "mixed_case" => variant.to_lower_camel_case(),
        "SCREAMING_SNAKE_CASE" | "shouty_snake_case" | "shouty_snek_case" => {
            variant.to_shouty_snake_case()
        }
        "kebab-case" | "kebab_case" => variant.to_kebab_case(),
        "SCREAMING-KEBAB-CASE" => variant.to_kebab_case().to_uppercase(),
        "title_case" => variant.to_title_case(),
        "UPPERCASE" => variant.to_uppercase(),
        "lowercase" => variant.to_lowercase(),
        _ => variant.to_snake_case(),
    }
}

/// SeaORM leaves a key to the database when it is the table's only one and a
/// number.
fn number_keys(columns: &mut [Value]) {
    let keys = columns.iter().filter(|c| c["primaryKey"] == true).count();
    for column in columns {
        let ty = column["rustType"].as_str().unwrap_or_default();
        let numbered = !ty.ends_with("String") && !ty.ends_with("Uuid");
        if keys > 1 || column["autoIncrement"].is_null() && !numbered {
            column["autoIncrement"] = json!(false);
        } else if column["autoIncrement"].is_null() {
            column["autoIncrement"] = column["primaryKey"].clone();
        }
    }
}

fn chain(mut expr: &Expr) -> (&Expr, Vec<&syn::ExprMethodCall>) {
    let mut calls = Vec::new();
    while let Expr::MethodCall(call) = expr {
        calls.push(call);
        expr = &call.receiver;
    }
    calls.reverse();
    (expr, calls)
}

fn identifier(expr: &Expr, table: bool) -> Option<String> {
    if let Expr::Path(p) = expr {
        let mut segments = p.path.segments.iter().rev();
        let last = &segments.next()?.ident;
        let id = if table && last == "Table" {
            &segments.next()?.ident
        } else {
            last
        };
        Some(snake_case(&id.to_string()))
    } else {
        literal(expr)
    }
}

struct Migration<'a> {
    file: &'a str,
    tables: &'a mut [Value],
    gaps: &'a mut BTreeSet<String>,
}

impl<'a> Visit<'a> for Migration<'_> {
    fn visit_expr_method_call(&mut self, call: &'a syn::ExprMethodCall) {
        let kind = call.method.to_string();
        if matches!(
            kind.as_str(),
            "create_table"
                | "create_index"
                | "alter_table"
                | "drop_index"
                | "drop_table"
                | "rename_table"
                | "execute"
                | "execute_unprepared"
        ) {
            let line = call.method.span().start().line;
            let mut name = None;
            let mut index = None;
            let mut columns = Vec::new();
            let mut unique = false;
            let mut unresolved = false;
            if let Some(builder) = call.args.first() {
                for part in chain(builder).1 {
                    let arg = part.args.first();
                    match part.method.to_string().as_str() {
                        "table" => name = arg.and_then(|a| identifier(a, true)),
                        "name" => index = arg.and_then(literal),
                        "unique" => unique = true,
                        "col" if let Some(arg) = arg => {
                            let (base, mods) = chain(arg);
                            let (column, helper) = if let Expr::Call(f) = base
                                && let Expr::Path(p) = &*f.func
                            {
                                (
                                    f.args.first().and_then(|x| identifier(x, false)),
                                    p.path.segments.last().map(|s| s.ident.to_string()),
                                )
                            } else {
                                (identifier(base, false), None)
                            };
                            if let Some(column) = column {
                                columns.push(json!({"name":column,"helper":helper,
                                    "unique":mods.iter().any(|m|m.method=="unique_key"),
                                    "primaryKey":helper.as_deref()==Some("pk_auto")||mods.iter().any(|m|m.method=="primary_key")}));
                            } else {
                                unresolved = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            let mut matched = false;
            if name.is_some()
                && self
                    .tables
                    .iter()
                    .filter(|t| t["name"].as_str() == name.as_deref())
                    .count()
                    > 1
            {
                self.gaps
                    .insert(format!("{}:{line} ambiguous table name", self.file));
                return;
            }
            for table in self
                .tables
                .iter_mut()
                .filter(|t| name.is_some() && t["name"].as_str() == name.as_deref())
            {
                table["migrations"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"file":self.file,"line":line,
                    "operation":kind,"index":index,"unique":unique,"columns":columns}));
                matched = true;
            }
            if !matched || unresolved || !matches!(kind.as_str(), "create_table" | "create_index") {
                self.gaps
                    .insert(format!("{}:{line} review {kind} manually", self.file));
            }
        }
        visit::visit_expr_method_call(self, call);
    }
}

struct Usage<'a> {
    file: &'a str,
    routes: &'a [String],
    tables: &'a mut [Value],
    imports: BTreeMap<String, Vec<String>>,
    locals: BTreeMap<String, String>,
    /// Queries kept in a variable to be waited on together: where the call
    /// that sends each one is written.
    unsent: BTreeMap<String, (String, usize)>,
    function: String,
    gaps: &'a mut BTreeSet<String>,
}

/// Whether a call that sends a query reads or writes its table.
fn direction(method: &str) -> Option<&'static str> {
    match method {
        "all" | "one" | "count" | "exists" | "stream" | "fetch_page" => Some("readers"),
        "exec"
        | "exec_without_returning"
        | "exec_with_returning"
        | "insert"
        | "save"
        | "update"
        | "delete" => Some("writers"),
        _ => None,
    }
}

impl Usage<'_> {
    fn path(&self, path: &syn::Path) -> Vec<String> {
        let mut names = path.segments.iter().map(|s| s.ident.to_string());
        let Some(first) = names.next() else {
            return Vec::new();
        };
        let mut full = self
            .imports
            .get(&first)
            .cloned()
            .unwrap_or_else(|| vec![first]);
        full.extend(names);
        full
    }

    fn module(&self, path: &syn::Path) -> Option<String> {
        let names = self.path(path);
        match names.as_slice() {
            [root, models, module, ty]
                if root == "crate"
                    && models == "models"
                    && matches!(ty.as_str(), "Entity" | "ActiveModel") =>
            {
                Some(module.clone())
            }
            [models, module, ty]
                if models == "models" && matches!(ty.as_str(), "Entity" | "ActiveModel") =>
            {
                Some(module.clone())
            }
            [local] => self.locals.get(local).cloned(),
            _ => None,
        }
    }

    fn source(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Struct(s) => self.module(&s.path),
            Expr::Path(p) => self.module(&p.path),
            Expr::Call(c) if let Expr::Path(p) = &*c.func => {
                let mut path = p.path.clone();
                path.segments.pop();
                path.segments.pop_punct();
                self.module(&path)
            }
            _ => None,
        }
    }
}

impl Usage<'_> {
    /// A query this expression sends once it is waited on.
    fn sent(&mut self, expr: &Expr) {
        let (base, parts) = chain(expr);
        let (method, line) = match (parts.last(), base) {
            (Some(call), _) => (call.method.to_string(), call.method.span().start().line),
            (None, Expr::Path(path)) => {
                let kept = path.path.get_ident().map(ToString::to_string);
                match kept.and_then(|name| self.unsent.get(&name).cloned()) {
                    Some(kept) => kept,
                    None => return,
                }
            }
            _ => return,
        };
        let Some(kind) = direction(&method) else {
            return;
        };
        let Some(module) = self.source(base) else {
            return;
        };
        if let Some(table) = self.tables.iter_mut().find(|t| t["module"] == module) {
            table[kind].as_array_mut().unwrap().push(json!({
                "file":self.file,"line":line,
                "function":self.function,"method":method,"routes":self.routes}));
        }
    }
}

impl<'a> Visit<'a> for Usage<'_> {
    fn visit_item_fn(&mut self, item: &'a syn::ItemFn) {
        self.function = item.sig.ident.to_string();
        self.visit_block(&item.block);
    }
    fn visit_impl_item_fn(&mut self, item: &'a syn::ImplItemFn) {
        self.function = item.sig.ident.to_string();
        self.visit_block(&item.block);
    }
    fn visit_block(&mut self, block: &'a syn::Block) {
        let outer = self.locals.clone();
        let mut named = Vec::new();
        for stmt in &block.stmts {
            if let syn::Stmt::Item(Item::Use(u)) = stmt {
                crate::shapes::imports(&u.tree, &mut vec![], &mut named, &mut vec![]);
            }
        }
        let parent = (!named.is_empty()).then(|| self.imports.clone());
        self.imports.extend(named);
        visit::visit_block(self, block);
        if let Some(imports) = parent {
            self.imports = imports;
        }
        self.locals = outer;
    }
    fn visit_local(&mut self, local: &'a syn::Local) {
        visit::visit_local(self, local);
        let (pat, typed) = match &local.pat {
            syn::Pat::Type(t) if let Type::Path(p) = &*t.ty => (&*t.pat, self.module(&p.path)),
            pat => (pat, None),
        };
        if let syn::Pat::Ident(id) = pat {
            let key = id.ident.to_string();
            let inferred = typed.or_else(|| {
                local
                    .init
                    .as_ref()
                    .and_then(|i| self.source(chain(&i.expr).0))
            });
            self.locals.remove(&key);
            self.unsent.remove(&key);
            if let Some(init) = &local.init
                && let Some(call) = chain(&init.expr).1.last()
                && direction(&call.method.to_string()).is_some()
            {
                let line = call.method.span().start().line;
                self.unsent
                    .insert(key.clone(), (call.method.to_string(), line));
            }
            if let Some(module) = inferred {
                self.locals.insert(key, module);
            }
        }
    }
    fn visit_expr_await(&mut self, expr: &'a syn::ExprAwait) {
        visit::visit_expr_await(self, expr);
        self.sent(&expr.base);
    }
    fn visit_macro(&mut self, mac: &'a syn::Macro) {
        use crate::context::queries::{MacroBody, macro_body};
        match macro_body(mac) {
            MacroBody::Awaited(items) => {
                for item in &items {
                    self.visit_expr(item);
                    self.sent(item);
                }
            }
            MacroBody::Values(items) => items.iter().for_each(|item| self.visit_expr(item)),
            MacroBody::Opaque => {
                let name = &mac.path.segments.last().unwrap().ident;
                let line = name.span().start().line;
                self.gaps
                    .insert(format!("{}:{line} {name}! was not inspected", self.file));
            }
            MacroBody::Nothing => {}
        }
    }
}

fn parse(file: &str, gaps: &mut BTreeSet<String>) -> Option<syn::File> {
    let ast = fs::read_to_string(file)
        .ok()
        .and_then(|src| syn::parse_file(&src).ok());
    if ast.is_none() {
        gaps.insert(format!("{file}: source unavailable"));
    }
    ast
}

pub(crate) fn build(scan: &Scan, entries: &[Entry], files: BTreeSet<&str>) -> Value {
    let mut gaps = BTreeSet::new();
    let mut tables = Vec::new();
    for file in &scan.models {
        if let Some(ast) = parse(file, &mut gaps) {
            if let Some(table) = model(file, &ast) {
                tables.push(table);
            } else {
                gaps.insert(format!("{file}: no literal Model table_name"));
            }
        }
    }
    for file in &scan.migrations {
        if let Some(ast) = parse(file, &mut gaps) {
            let mut migration = Migration {
                file,
                tables: &mut tables,
                gaps: &mut gaps,
            };
            for item in &ast.items {
                if let Item::Impl(i) = item {
                    for part in &i.items {
                        if let syn::ImplItem::Fn(f) = part
                            && f.sig.ident == "up"
                        {
                            migration.visit_block(&f.block);
                        }
                    }
                }
            }
        }
    }
    for file in files {
        let Some(ast) = parse(file, &mut gaps) else {
            continue;
        };
        let routes = entries
            .iter()
            .find(|e| e.file == file)
            .map_or(&[][..], |e| &e.urls);
        let mut usage = Usage {
            file,
            routes,
            tables: &mut tables,
            imports: crate::shapes::file_uses(&ast).into_iter().collect(),
            locals: BTreeMap::new(),
            unsent: BTreeMap::new(),
            function: String::new(),
            gaps: &mut gaps,
        };
        usage.visit_file(&ast);
    }
    json!({"coverage":"partial","source":"Rust declarations and direct call candidates",
        "tables":tables,"gaps":gaps})
}

//! Resolve equal literal cache references to build-local numbers. Never export literal keys.
use serde_json::{Value, json};
use std::collections::BTreeMap;
use syn::{Expr, Item, visit::Visit};

#[derive(Default)]
pub(crate) struct References(BTreeMap<(&'static str, String), usize>);
impl References {
    pub(crate) fn sites(&mut self, file: &syn::File, url: Option<&str>) -> Vec<Value> {
        let mut sites = vec![];
        for item in &file.items {
            let Item::Fn(f) = item else { continue };
            let mut visitor = Sites {
                keys: self,
                sites: &mut sites,
                function: f.sig.ident.to_string(),
            };
            if visitor.function == "cache"
                && let Some(url) = url
            {
                visitor.add(
                    "page",
                    "path",
                    Some(url.into()),
                    f.sig.ident.span().start().line,
                );
            }
            visitor.visit_block(&f.block);
        }
        sites
    }
}
struct Sites<'a> {
    keys: &'a mut References,
    sites: &'a mut Vec<Value>,
    function: String,
}
fn literal(expr: &Expr) -> Option<String> {
    if let Expr::Lit(l) = expr
        && let syn::Lit::Str(value) = &l.lit
    {
        Some(value.value())
    } else {
        None
    }
}
impl Sites<'_> {
    fn add(&mut self, op: &str, kind: &'static str, value: Option<String>, line: usize) {
        let reference = value.map(|s| {
            let next = self.keys.0.len() + 1;
            *self.keys.0.entry((kind, s)).or_insert(next)
        });
        self.sites.push(json!({"operation":op,"kind":kind,"reference":reference,"function":self.function,"line":line}));
    }
}
impl<'ast> Visit<'ast> for Sites<'_> {
    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        if let Expr::Path(p) = c.func.as_ref() {
            let mut parts = p.path.segments.iter().rev();
            if let (Some(last), Some(module)) = (parts.next(), parts.next()) {
                let op = last.ident.to_string();
                let kind = match (module.ident.to_string().as_str(), op.as_str()) {
                    ("cache", "get" | "put" | "put_forever" | "remove") => Some("key"),
                    ("cache", "clear") => Some("namespace"),
                    ("cache", "revalidate_tag") => Some("tag"),
                    ("cache", "revalidate_path") => Some("path"),
                    ("authorization", "authorize" | "authorize_resource" | "allows") => {
                        Some("ability")
                    }
                    _ => None,
                };
                if let Some(kind) = kind {
                    self.add(
                        &op,
                        kind,
                        c.args.first().and_then(literal),
                        last.ident.span().start().line,
                    );
                }
            }
        }
        syn::visit::visit_expr_call(self, c);
    }
    fn visit_expr_method_call(&mut self, c: &'ast syn::ExprMethodCall) {
        if self.function == "cache" && c.method == "tags" {
            let line = c.method.span().start().line;
            if let Some(Expr::Array(a)) = c.args.first() {
                for tag in &a.elems {
                    self.add("tags", "tag", literal(tag), line);
                }
            } else {
                self.add("tags", "tag", None, line);
            }
        }
        syn::visit::visit_expr_method_call(self, c);
    }
}

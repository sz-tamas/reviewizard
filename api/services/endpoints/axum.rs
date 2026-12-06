//! Axum registration discovery. Lower Rust syntax into owned data for reuse across scans.
use super::{Contract, Endpoint, Inventory, Location, contract};
use proc_macro2::Span;
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use syn::{Expr, Item, ItemFn, Lit, Pat, Stmt, visit::Visit};

const METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options"];

#[derive(Clone, Debug)]
enum Value {
    Ref(String),
    Literal(String),
    Filter(Vec<String>),
    Inline(String),
    Call(String, Vec<Value>),
    Method(Box<Value>, String, Vec<Value>, usize),
    Unknown,
}

#[derive(Debug)]
struct Function {
    name: String,
    module: String,
    file: String,
    result: Value,
    roots: Vec<Value>,
    contract: Contract,
}

#[derive(Debug, Default)]
pub(super) struct File {
    functions: Vec<Function>,
    schemas: BTreeMap<String, Vec<String>>,
    imports: BTreeMap<String, String>,
    paths: BTreeMap<String, String>,
    error_mappers: BTreeMap<String, Vec<super::Response>>,
}

pub(super) fn tokens(node: &impl ToTokens) -> String {
    node.to_token_stream().to_string()
}

fn path(value: &syn::Path) -> String {
    value
        .segments
        .iter()
        .map(|part| part.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn value(expr: &Expr, bindings: &BTreeMap<String, Value>) -> Value {
    match expr {
        Expr::Path(expr) => {
            let name = path(&expr.path);
            bindings.get(&name).cloned().unwrap_or(Value::Ref(name))
        }
        Expr::Lit(expr) => match &expr.lit {
            Lit::Str(text) => Value::Literal(text.value()),
            _ => Value::Unknown,
        },
        Expr::MethodCall(expr) => Value::Method(
            Box::new(value(&expr.receiver, bindings)),
            expr.method.to_string(),
            expr.args.iter().map(|arg| value(arg, bindings)).collect(),
            expr.method.span().start().line,
        ),
        Expr::Call(expr) => match expr.func.as_ref() {
            Expr::Path(callee) => Value::Call(
                path(&callee.path),
                expr.args.iter().map(|arg| value(arg, bindings)).collect(),
            ),
            _ => Value::Unknown,
        },
        Expr::Binary(expr) if matches!(expr.op, syn::BinOp::BitOr(_)) => Value::Filter(
            [&expr.left, &expr.right]
                .into_iter()
                .flat_map(|operand| match value(operand, bindings) {
                    Value::Ref(name) => vec![name],
                    Value::Filter(list) => list,
                    _ => Vec::new(),
                })
                .collect(),
        ),
        Expr::Closure(closure) => Value::Inline(closure_name(closure)),
        Expr::Paren(expr) => value(&expr.expr, bindings),
        Expr::Group(expr) => value(&expr.expr, bindings),
        Expr::Reference(expr) => value(&expr.expr, bindings),
        _ => Value::Unknown,
    }
}

fn closure_name(closure: &syn::ExprClosure) -> String {
    let start = closure.or1_token.span.start();
    format!("Inline handler at {}:{}", start.line, start.column + 1)
}

struct Closures<'a> {
    module: &'a str,
    file: &'a str,
    source: &'a str,
    functions: &'a mut Vec<Function>,
}

impl<'ast> Visit<'ast> for Closures<'_> {
    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.functions.push(Function {
            name: closure_name(closure),
            module: self.module.into(),
            file: self.file.into(),
            result: Value::Unknown,
            roots: Vec::new(),
            contract: contract::inline(closure, self.file, self.source),
        });
        syn::visit::visit_expr_closure(self, closure);
    }

    fn visit_item(&mut self, _: &'ast Item) {}
}

#[derive(Default)]
struct Body {
    bindings: BTreeMap<String, Value>,
    roots: Vec<Value>,
    returned: Option<Value>,
}

impl<'ast> Visit<'ast> for Body {
    fn visit_local(&mut self, local: &'ast syn::Local) {
        syn::visit::visit_local(self, local);
        let binding = match &local.pat {
            Pat::Ident(binding) => Some(binding),
            Pat::Type(typed) => match typed.pat.as_ref() {
                Pat::Ident(binding) => Some(binding),
                _ => None,
            },
            _ => None,
        };
        if let (Some(binding), Some(initializer)) = (binding, &local.init) {
            self.bindings.insert(
                binding.ident.to_string(),
                value(&initializer.expr, &self.bindings),
            );
        }
    }

    fn visit_expr_assign(&mut self, assignment: &'ast syn::ExprAssign) {
        syn::visit::visit_expr_assign(self, assignment);
        if let Expr::Path(target) = assignment.left.as_ref() {
            self.bindings
                .insert(path(&target.path), value(&assignment.right, &self.bindings));
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(callee) = call.func.as_ref()
            && callee
                .path
                .segments
                .last()
                .is_some_and(|p| p.ident == "serve")
            && let Some(router) = call.args.iter().nth(1)
        {
            self.roots.push(value(router, &self.bindings));
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_expr_return(&mut self, result: &'ast syn::ExprReturn) {
        if let Some(expr) = &result.expr {
            self.returned = Some(value(expr, &self.bindings));
        }
        syn::visit::visit_expr_return(self, result);
    }

    fn visit_item(&mut self, _: &'ast Item) {}
}

fn function(item: &ItemFn, module: &str, file: &str, source: &str) -> Function {
    let mut body = Body::default();
    body.visit_block(&item.block);
    let result = match item.block.stmts.last() {
        Some(Stmt::Expr(expr, None)) => value(expr, &body.bindings),
        _ => body.returned.unwrap_or(Value::Unknown),
    };
    Function {
        name: item.sig.ident.to_string(),
        module: module.into(),
        file: file.into(),
        result,
        roots: body.roots,
        contract: contract::extract(item, file, source),
    }
}

fn items(items: &[Item], module: &str, file: &str, source: &str, output: &mut File) {
    for item in items {
        match item {
            Item::Fn(item) if !test_only(&item.attrs) => {
                output.functions.push(function(item, module, file, source));
                Closures {
                    module,
                    file,
                    source,
                    functions: &mut output.functions,
                }
                .visit_block(&item.block);
            }
            Item::Mod(item) if !test_only(&item.attrs) => {
                if let Some((_, children)) = &item.content {
                    self::items(
                        children,
                        &format!("{module}::{}", item.ident),
                        file,
                        source,
                        output,
                    );
                }
            }
            Item::Use(item) => imports(&item.tree, "", module, &mut output.imports),
            Item::Const(item) => {
                if let Value::Literal(value) = value(&item.expr, &BTreeMap::new()) {
                    output
                        .paths
                        .insert(format!("{module}::{}", item.ident), value);
                }
            }

            Item::Impl(item)
                if item.trait_.as_ref().is_some_and(|(_, path, _)| {
                    path.segments
                        .last()
                        .is_some_and(|part| part.ident == "IntoResponse")
                }) =>
            {
                if let syn::Type::Path(ty) = item.self_ty.as_ref() {
                    for member in &item.items {
                        if let syn::ImplItem::Fn(method) = member
                            && method.sig.ident == "into_response"
                        {
                            let name = path(&ty.path);
                            output
                                .error_mappers
                                .insert(name, contract::error_mapper(method, file));
                        }
                    }
                }
            }

            Item::Struct(item) => {
                let fields = item
                    .fields
                    .iter()
                    .map(|field| {
                        let name = field
                            .ident
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_default();
                        let serde = field
                            .attrs
                            .iter()
                            .filter(|attr| {
                                attr.path().is_ident("serde") || attr.path().is_ident("validate")
                            })
                            .map(tokens)
                            .collect::<Vec<_>>()
                            .join(" ");
                        let ty = tokens(&field.ty);
                        let optional = ty.starts_with("Option <") || serde.contains("default");
                        format!(
                            "{name}: {ty}{} {}",
                            if optional { " (optional/default)" } else { "" },
                            serde
                        )
                        .trim_end()
                        .to_owned()
                    })
                    .collect();
                output
                    .schemas
                    .insert(format!("{module}::{}", item.ident), fields);
            }
            _ => {}
        }
    }
}

fn imports(tree: &syn::UseTree, prefix: &str, module: &str, names: &mut BTreeMap<String, String>) {
    use syn::UseTree::*;
    match tree {
        Path(path) => imports(
            &path.tree,
            &format!("{prefix}{}::", path.ident),
            module,
            names,
        ),
        Group(group) => group
            .items
            .iter()
            .for_each(|tree| imports(tree, prefix, module, names)),
        Name(name) => {
            names.insert(
                format!("{module}::{}", name.ident),
                format!("{prefix}{}", name.ident),
            );
        }
        Rename(name) => {
            names.insert(
                format!("{module}::{}", name.rename),
                format!("{prefix}{}", name.ident),
            );
        }
        Glob(_) => {}
    }
}

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("test")
            || (attr.path().is_ident("cfg") && tokens(&attr.meta) == "cfg (test)")
    })
}

pub(super) fn parse(file: &str, source: &str) -> Result<File, String> {
    let syntax = syn::parse_file(source)
        .map_err(|error| format!("{}: {error}", error.span().start().line))?;
    let mut parts: Vec<_> = file.trim_end_matches(".rs").split('/').collect();
    if matches!(parts.last(), Some(&"mod" | &"lib" | &"main")) {
        parts.pop();
    }
    let module = parts.join("::");
    let mut result = File::default();
    items(&syntax.items, &module, file, source, &mut result);
    Ok(result)
}

pub(super) fn location(file: &str, span: Span) -> Location {
    Location {
        file: file.into(),
        line: span.start().line,
    }
}

type Methods = Vec<(String, String)>;
type Layers = Vec<(usize, Vec<String>)>;

#[derive(Debug)]
struct Route {
    path: String,
    registration: Location,
    methods: Methods,
    layers: Layers,
    owner: usize,
}

struct Resolver<'a> {
    functions: Vec<&'a Function>,
    schemas: BTreeMap<&'a str, &'a Vec<String>>,
    imports: BTreeMap<&'a str, &'a str>,
    paths: BTreeMap<&'a str, &'a str>,
    error_mappers: Vec<(&'a str, &'a Vec<super::Response>)>,
    reached: BTreeSet<(usize, usize)>,
    diagnostics: BTreeSet<String>,
}

impl Resolver<'_> {
    fn names(&self, owner: usize, name: &str) -> Vec<String> {
        let module = &self.functions[owner].module;
        let (first, rest) = name.split_once("::").unwrap_or((name, ""));
        let imported = self.imports.get(format!("{module}::{first}").as_str());
        let full = imported.map_or_else(
            || name.to_owned(),
            |imported| {
                if rest.is_empty() {
                    (*imported).into()
                } else {
                    format!("{imported}::{rest}")
                }
            },
        );
        let mut scope = module.as_str();
        let mut relative = full.as_str();
        while let Some(rest) = relative.strip_prefix("super::") {
            scope = scope.rsplit_once("::").map_or("", |(parent, _)| parent);
            relative = rest;
        }
        relative = relative.strip_prefix("self::").unwrap_or(relative);
        let suffix = relative.strip_prefix("crate::").unwrap_or(relative);
        vec![format!("{scope}::{relative}"), suffix.into()]
    }

    fn find(&self, owner: usize, name: &str) -> Option<usize> {
        let names = self.names(owner, name);
        let function_name = |func: &Function| format!("{}::{}", func.module, func.name);
        let choose = |name: &str, exact| {
            let mut matches = self.functions.iter().enumerate().filter(|(_, func)| {
                let qualified = function_name(func);
                if exact {
                    qualified == name
                } else {
                    qualified
                        .strip_suffix(name)
                        .is_some_and(|base| base.ends_with("::"))
                }
            });
            let first = matches.next()?.0;
            matches.next().is_none().then_some(first)
        };
        choose(&names[0], true)
            .or_else(|| choose(&names[1], false))
            .or_else(|| {
                // Rust binaries can import their sibling library by crate name.
                let (library, suffix) = names[1].split_once("::")?;
                if matches!(library, "std" | "core" | "axum" | "tokio") || !suffix.contains("::") {
                    return None;
                }
                choose(suffix, false)
            })
    }

    fn route_path(&self, owner: usize, expression: &Value) -> Option<String> {
        match expression {
            Value::Literal(text) => Some(text.clone()),
            Value::Ref(name) => {
                let names = self.names(owner, name);
                if let Some(path) = self.paths.get(names[0].as_str()) {
                    return Some((*path).to_owned());
                }
                let mut candidates = self.paths.iter().filter(|(key, _)| {
                    key.strip_suffix(&names[1])
                        .is_some_and(|base| base.ends_with("::"))
                });
                let path = *candidates.next()?.1;
                candidates.next().is_none().then(|| path.to_owned())
            }
            _ => None,
        }
        .filter(|path| path.starts_with('/'))
    }

    fn methods(&mut self, owner: usize, expression: &Value, depth: usize) -> (Methods, Layers) {
        if depth > 48 {
            return Default::default();
        }
        match expression {
            Value::Call(name, _) if name == "MethodRouter::new" => Default::default(),
            Value::Call(name, args) => {
                let imported = &self.names(owner, name)[1];
                let method = imported.rsplit("::").next().unwrap_or(imported);
                if METHODS.contains(&method) || method == "any" {
                    let handler = args.first().map(label).unwrap_or_default();
                    return (expand(method, &handler), Vec::new());
                }
                if method == "on" {
                    return (filters(args), Vec::new());
                }
                self.find(owner, name)
                    .map(|target| self.methods(target, &self.functions[target].result, depth + 1))
                    .unwrap_or_default()
            }
            Value::Method(receiver, method, args, _) => {
                let (mut methods, mut layers) = self.methods(owner, receiver, depth + 1);
                if METHODS.contains(&method.as_str()) || method == "any" {
                    methods.extend(expand(method, &args.first().map(label).unwrap_or_default()));
                } else if method == "on" {
                    methods.extend(filters(args));
                } else if matches!(method.as_str(), "layer" | "route_layer") {
                    layers.extend(args.iter().map(|arg| (owner, layer_names(arg))));
                }
                (methods, layers)
            }
            _ => Default::default(),
        }
    }

    fn routes(
        &mut self,
        owner: usize,
        expr: &Value,
        prefix: &str,
        active: &mut Vec<usize>,
        mounted: bool,
    ) -> Vec<Route> {
        let Value::Method(receiver, method, args, line) = expr else {
            if let Value::Call(name, _) = expr
                && let Some(target) = self.find(owner, name)
                && active.len() < 48
                && !active.contains(&target)
            {
                active.push(target);
                let result = self.routes(
                    target,
                    &self.functions[target].result,
                    prefix,
                    active,
                    mounted,
                );
                active.pop();
                return result;
            }
            return Vec::new();
        };
        let mut routes = self.routes(owner, receiver, prefix, active, mounted);
        let file = &self.functions[owner].file;
        match (method.as_str(), args.as_slice()) {
            ("route", [path, methods]) => {
                let Some(path) = self.route_path(owner, path) else {
                    self.diagnostics
                        .insert(format!("{file}:{line}: unresolved route path"));
                    return routes;
                };
                if mounted {
                    self.reached.insert((owner, *line));
                }
                let (methods, layers) = self.methods(owner, methods, 0);
                if methods.is_empty() {
                    self.diagnostics.insert(format!(
                        "{file}:{line}: could not resolve HTTP methods for {path}"
                    ));
                }
                let route_path = join(prefix, &path);
                routes.push(Route {
                    owner,
                    path: route_path,
                    methods,
                    layers,
                    registration: Location {
                        file: file.clone(),
                        line: *line,
                    },
                });
            }
            ("nest", [path, router]) => {
                let Some(path) = self.route_path(owner, path) else {
                    self.diagnostics
                        .insert(format!("{file}:{line}: unresolved nest prefix"));
                    return routes;
                };
                let nested = self.routes(owner, router, &join(prefix, &path), active, mounted);
                routes.extend(nested);
            }
            ("merge" | "fallback_service", [router]) => {
                routes.extend(self.routes(owner, router, prefix, active, mounted))
            }
            ("layer" | "route_layer", [layer]) => {
                let layers = layer_names(layer);
                for route in &mut routes {
                    route.layers.push((owner, layers.clone()));
                }
            }
            ("route" | "nest" | "nest_service" | "route_service", _) => {
                self.diagnostics
                    .insert(format!("{file}:{line}: unresolved {method} registration"));
            }
            _ => {}
        }
        routes
    }

    fn endpoints(&self, route: Route) -> Vec<Endpoint> {
        let explicit_head = route.methods.iter().any(|(method, _)| method == "HEAD");
        let mut methods = route.methods;
        if !explicit_head
            && let Some((_, handler)) = methods.iter().find(|(method, _)| method == "GET")
        {
            methods.push(("HEAD".into(), handler.clone()));
        }
        methods
            .into_iter()
            .map(|(method, handler)| {
                let mut contract = self
                    .find(route.owner, &handler)
                    .map(|id| {
                        let mut contract = self.functions[id].contract.clone();
                        for request in &mut contract.request {
                            if let Some((_, ty)) = request.split_once(" < ")
                                && let Some(ty) = ty.strip_suffix(" >")
                                && let Some(fields) = self.schema(id, ty)
                            {
                                request.push_str(&format!(" {{ {} }}", fields.join(", ")));
                                contract.validation.extend(fields.iter().filter(|field| field.contains("validate")).cloned());
                            }
                        }
                        if let Some(error_type) = &contract.error_type {
                            let name = error_type.rsplit("::").next().unwrap_or(error_type);
                            let mut matches = self.error_mappers.iter().filter(|(ty, _)| ty.rsplit("::").next() == Some(name));
                            if let Some((_, responses)) = matches.next() && matches.next().is_none() {
                                contract.responses.extend(responses.iter().cloned().map(|mut response| {
                                    response.evidence = "inferred";
                                    response.message = Some(format!("Possible {error_type} conversion; triggering conditions unresolved"));
                                    response
                                }));
                            }
                        }
                        for response in &mut contract.responses {
                            if let Some(body) = &mut response.body
                                && let Some(ty) = body.strip_prefix("JSON ")
                                && let Some(fields) = self.schema(id, ty)
                            {
                                body.push_str(&format!(" {{ {} }}", fields.join(", ")));
                            }
                        }
                        contract
                    })
                    .unwrap_or_default();
                let mut unresolved = false;
                let mut middleware = Vec::new();
                for (owner, names) in &route.layers {
                    for name in names {
                        middleware.push(name.clone());
                        if let Some(id) = self.find(*owner, name) {
                            let evidence = &self.functions[id].contract;
                            contract::inherit(&mut contract, evidence);
                        } else if !contract::known_non_auth_layer(name) {
                            unresolved = true;
                        }
                    }
                }
                for segment in route.path.split('/') {
                    if let Some(parameter) = segment
                        .strip_prefix('{')
                        .and_then(|part| part.strip_suffix('}'))
                    {
                        contract.request.push(format!(
                            "Path parameter: {}",
                            parameter.trim_start_matches('*')
                        ));
                    }
                }
                if contract.protection.is_empty() || contract.protection == "unknown" {
                    contract.protection = if !unresolved
                        && contract.source.is_some()
                        && !contract.responses.iter().any(|response| response.status == 401)
                        && !contract
                            .errors
                            .iter()
                            .any(|error| error.starts_with("Error propagated"))
                    {
                        "public"
                    } else {
                        "unknown"
                    };
                }
                if method == "HEAD" {
                    for response in &mut contract.responses {
                        response.body = None;
                    }
                }
                Endpoint {
                    method,
                    path: route.path.clone(),
                    registration: route.registration.clone(),
                    handler,
                    middleware,
                    contract,
                }
            })
            .collect()
    }

    fn schema(&self, owner: usize, ty: &str) -> Option<&Vec<String>> {
        let names = self.names(owner, ty);
        self.schemas.get(names[0].as_str()).copied().or_else(|| {
            let mut matches = self.schemas.iter().filter(|(name, _)| {
                name.strip_suffix(&names[1])
                    .is_some_and(|base| base.ends_with("::"))
            });
            let first = *matches.next()?.1;
            matches.next().is_none().then_some(first)
        })
    }
}

fn join(prefix: &str, path: &str) -> String {
    if prefix.is_empty() || prefix == "/" {
        return path.into();
    }
    if prefix.ends_with('/') {
        return format!("{prefix}{}", path.trim_start_matches('/'));
    }
    if path == "/" {
        return prefix.into();
    }
    format!("{prefix}{path}")
}

fn label(value: &Value) -> String {
    match value {
        Value::Ref(name) | Value::Call(name, _) | Value::Inline(name) => name.clone(),
        Value::Method(_, method, _, _) => method.clone(),
        _ => "Unresolved expression".into(),
    }
}

fn layer_names(value: &Value) -> Vec<String> {
    match value {
        Value::Call(name, args)
            if name.ends_with("from_fn") || name.ends_with("from_fn_with_state") =>
        {
            args.last().map(label).into_iter().collect()
        }
        Value::Method(receiver, method, args, _) if method == "layer" => layer_names(receiver)
            .into_iter()
            .chain(args.iter().flat_map(layer_names))
            .collect(),
        Value::Call(name, _) if name == "ServiceBuilder::new" => Vec::new(),
        _ => vec![label(value)],
    }
}

fn expand(method: &str, handler: &str) -> Vec<(String, String)> {
    METHODS
        .iter()
        .filter(|candidate| method == "any" || **candidate == method)
        .map(|candidate| (candidate.to_uppercase(), handler.to_owned()))
        .collect()
}

fn filters(args: &[Value]) -> Methods {
    let [filter, handler] = args else {
        return Vec::new();
    };
    let names = match filter {
        Value::Ref(name) => std::slice::from_ref(name),
        Value::Filter(names) => names.as_slice(),
        _ => return Vec::new(),
    };
    names
        .iter()
        .filter_map(|name| name.rsplit_once("::").map(|(_, method)| method))
        .flat_map(|method| expand(&method.to_lowercase(), &label(handler)))
        .collect()
}

pub(super) fn resolve(files: &[&File]) -> Inventory {
    let mut resolver = Resolver {
        functions: files
            .iter()
            .flat_map(|file| file.functions.iter())
            .collect(),
        schemas: files
            .iter()
            .flat_map(|file| file.schemas.iter())
            .map(|(key, value)| (key.as_str(), value))
            .collect(),
        imports: files
            .iter()
            .flat_map(|file| file.imports.iter())
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect(),
        paths: files
            .iter()
            .flat_map(|file| file.paths.iter())
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect(),
        error_mappers: files
            .iter()
            .flat_map(|file| file.error_mappers.iter())
            .map(|(key, value)| (key.as_str(), value))
            .collect(),
        reached: BTreeSet::new(),
        diagnostics: BTreeSet::new(),
    };
    let mut registered = Vec::new();
    for id in 0..resolver.functions.len() {
        let function = resolver.functions[id];
        if function.name == "main" {
            for root in &function.roots {
                registered.extend(resolver.routes(id, root, "", &mut vec![id], true));
            }
        }
    }
    let mut unregistered = Vec::new();
    let mut detached = BTreeSet::new();
    for id in 0..resolver.functions.len() {
        let function = resolver.functions[id];
        for route in resolver.routes(id, &function.result, "", &mut vec![id], false) {
            let origin = (route.owner, route.registration.line);
            if !resolver.reached.contains(&origin) && detached.insert((origin, route.path.clone()))
            {
                unregistered.push(route);
            }
        }
    }
    if registered.is_empty() && !unregistered.is_empty() {
        resolver.diagnostics.insert("No Axum serve entry point could be resolved. Router declarations appear under Unregistered.".into());
    }
    let materialize = |routes: Vec<Route>| {
        let mut endpoints: Vec<_> = routes
            .into_iter()
            .flat_map(|route| resolver.endpoints(route))
            .collect();
        endpoints.sort_by(|a, b| {
            (
                &a.path,
                &a.method,
                &a.registration.file,
                a.registration.line,
            )
                .cmp(&(
                    &b.path,
                    &b.method,
                    &b.registration.file,
                    b.registration.line,
                ))
        });
        endpoints.dedup_by(|a, b| {
            a.path == b.path
                && a.method == b.method
                && a.registration.file == b.registration.file
                && a.registration.line == b.registration.line
                && a.handler == b.handler
        });
        endpoints
    };
    Inventory {
        registered: materialize(registered),
        unregistered: materialize(unregistered),
        diagnostics: resolver.diagnostics.into_iter().collect(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_reviewizard_from_binary_to_library_router() {
        let sources = [
            ("api/main.rs", include_str!("../../main.rs")),
            ("api/services/http/mod.rs", include_str!("../http/mod.rs")),
            ("api/routes/mod.rs", include_str!("../../routes/mod.rs")),
            (
                "api/routes/projects.rs",
                include_str!("../../routes/projects.rs"),
            ),
        ];
        let files: Vec<_> = sources
            .into_iter()
            .map(|(file, source)| parse(file, source).unwrap())
            .collect();
        let inventory = resolve(&files.iter().collect::<Vec<_>>());
        assert!(
            inventory
                .registered
                .iter()
                .any(|route| route.path == "/api/projects/{id}/endpoints"
                    && route.method == "GET"
                    && route.contract.source.is_some())
        );
        assert!(
            inventory
                .registered
                .iter()
                .any(|route| route.path == "/api/reviews/{id}/events" && route.method == "GET")
        );
    }
}

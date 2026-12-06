//! Local handler and middleware evidence. Dynamic behavior stays unresolved.
use super::{
    Contract, Response,
    axum::{location, tokens},
};
use syn::{Expr, FnArg, ItemFn, Lit, ReturnType, Type, spanned::Spanned, visit::Visit};

pub(super) fn extract(function: &ItemFn, file: &str, source: &str) -> Contract {
    let span = function.span();
    let start = span.start().line.saturating_sub(1);
    let end = span.end().line;
    let code = source
        .lines()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect::<Vec<_>>()
        .join("\n");
    let description = function
        .attrs
        .iter()
        .filter_map(|attr| {
            let syn::Meta::NameValue(meta) = &attr.meta else {
                return None;
            };
            let Expr::Lit(expr) = &meta.value else {
                return None;
            };
            if meta.path.is_ident("doc")
                && let Lit::Str(text) = &expr.lit
            {
                return Some(text.value().trim().to_owned());
            }
            None
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut contract = Contract {
        description,
        source: Some(location(file, span)),
        code,
        protection: "unknown",
        ..Default::default()
    };
    for arg in &function.sig.inputs {
        if let FnArg::Typed(arg) = arg {
            let original = tokens(&arg.ty);
            let caught = type_args(&arg.ty, "Result").and_then(|args| args.first().copied());
            let optional = type_args(&arg.ty, "Option").and_then(|args| args.first().copied());
            let extractor = caught.or(optional).unwrap_or(&arg.ty);
            let ty = tokens(extractor);
            let name = type_name(extractor);
            if caught.is_some() {
                add(
                    &mut contract.errors,
                    format!("Locally handled extractor: {original}"),
                );
            }
            match name.as_str() {
                "Path" | "Query" | "Json" | "CompatJson" | "Form" | "Multipart" | "TypedHeader"
                | "HeaderMap" | "Bytes" | "String" => {
                    contract.request.push(ty);
                    if matches!(name.as_str(), "Json" | "CompatJson") {
                        add(
                            &mut contract.request,
                            "Content-Type: application/json".into(),
                        );
                    }
                    if name == "Form" {
                        add(
                            &mut contract.request,
                            "Content-Type: application/x-www-form-urlencoded".into(),
                        );
                    }
                    if caught.is_none()
                        && optional.is_none()
                        && matches!(
                            name.as_str(),
                            "Path" | "Query" | "Json" | "Form" | "Multipart"
                        )
                    {
                        let statuses: &[u16] = match name.as_str() {
                            "Json" => &[400, 415, 422],
                            _ => &[400],
                        };
                        for &status in statuses {
                            contract.responses.push(Response {
                                status,
                                evidence: "inferred",
                                body: None,
                                message: Some(format!("Axum {name} extractor rejection")),
                                source: location(file, arg.span()),
                            });
                        }
                    }
                }
                "State" | "Request" | "Next" | "ConnectInfo" => {}
                _ => {
                    if auth_name(&name) {
                        contract
                            .authorization
                            .push(format!("Identity extractor: {original}"));
                        contract.protection = if caught.is_some() || optional.is_some() {
                            "conditional"
                        } else {
                            "authenticated"
                        };
                    }
                    contract.request.push(ty);
                }
            }
        }
    }
    let mut evidence = Evidence {
        contract: &mut contract,
        file,
    };
    evidence.visit_block(&function.block);
    if let ReturnType::Type(_, ty) = &function.sig.output {
        let (success, error) = match type_args(ty, "Result") {
            Some(args) => (args.first().copied().unwrap_or(ty), args.get(1).copied()),
            None => (ty.as_ref(), None),
        };
        if let Some(error) = error {
            let name = tokens(error).replace(" :: ", "::");
            contract.error_type = Some(name.clone());
            add(
                &mut contract.errors,
                format!("Errors returned or propagated through {name}"),
            );
        }
        if !contract
            .responses
            .iter()
            .any(|response| (200..300).contains(&response.status))
            && let Some(body) = type_args(success, "Json").and_then(|args| args.first().copied())
        {
            contract.responses.push(Response {
                status: 200,
                evidence: "inferred",
                body: Some(format!("JSON {}", tokens(body).replace(" :: ", "::"))),
                message: None,
                source: location(file, function.sig.output.span()),
            });
        }
    }
    contract
        .responses
        .sort_by_key(|response| (response.status, response.source.line));
    contract
}

fn type_args<'a>(ty: &'a Type, name: &str) -> Option<Vec<&'a Type>> {
    let Type::Path(path) = ty else { return None };
    let part = path.path.segments.last()?;
    if part.ident != name {
        return None;
    }
    let syn::PathArguments::AngleBracketed(args) = &part.arguments else {
        return None;
    };
    Some(
        args.args
            .iter()
            .filter_map(|arg| match arg {
                syn::GenericArgument::Type(ty) => Some(ty),
                _ => None,
            })
            .collect(),
    )
}

fn type_name(ty: &Type) -> String {
    if let Type::Path(path) = ty
        && let Some(part) = path.path.segments.last()
    {
        if matches!(part.ident.to_string().as_str(), "Option" | "Result")
            && let syn::PathArguments::AngleBracketed(args) = &part.arguments
            && let Some(syn::GenericArgument::Type(inner)) = args.args.first()
            && auth_name(&type_name(inner))
        {
            return type_name(inner);
        }
        return part.ident.to_string();
    }
    String::new()
}

struct Evidence<'a> {
    contract: &'a mut Contract,
    file: &'a str,
}

impl Evidence<'_> {
    fn response(
        &mut self,
        expr: &Expr,
        status: u16,
        evidence: &'static str,
        body: Option<String>,
        message: Option<String>,
    ) {
        let source = location(self.file, expr.span());
        if !self.contract.responses.iter().any(|r| {
            r.status == status
                && r.source.line == source.line
                && r.body == body
                && r.message == message
        }) {
            self.contract.responses.push(Response {
                status,
                evidence,
                body,
                message,
                source,
            });
        }
    }
}

impl<'ast> Visit<'ast> for Evidence<'_> {
    fn visit_expr_binary(&mut self, expr: &'ast syn::ExprBinary) {
        // Status constants used in comparisons are observations of an existing response.
        for operand in [&expr.left, &expr.right] {
            if status(operand).is_none() {
                self.visit_expr(operand);
            }
        }
    }

    fn visit_expr_tuple(&mut self, expr: &'ast syn::ExprTuple) {
        if let Some(status) = expr.elems.first().and_then(status) {
            let body = expr
                .elems
                .last()
                .filter(|_| expr.elems.len() > 1)
                .map(response_body);
            self.response(&Expr::Tuple(expr.clone()), status, "explicit", body, None);
            for element in expr.elems.iter().skip(1) {
                self.visit_expr(element);
            }
        } else {
            syn::visit::visit_expr_tuple(self, expr);
        }
    }

    fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
        let value = Expr::Path(expr.clone());
        if let Some(status) = status(&value) {
            self.response(&value, status, "explicit", None, None);
        }
    }

    fn visit_expr_call(&mut self, expr: &'ast syn::ExprCall) {
        if let Expr::Path(path) = expr.func.as_ref() {
            let name = tokens(&path.path).replace(' ', "");
            let last = name.rsplit("::").next().unwrap_or(&name);
            if matches!(last, "validate" | "validate_input" | "validate_request") {
                add(&mut self.contract.validation, tokens(expr));
            }
            if matches!(
                last,
                "require_role"
                    | "require_permission"
                    | "require_owner"
                    | "check_permission"
                    | "authorize"
            ) {
                add(&mut self.contract.authorization, tokens(expr));
                if self.contract.protection == "unknown" {
                    self.contract.protection = "conditional";
                }
            }
            if matches!(
                last,
                "require_auth" | "require_user" | "authenticate" | "verify_token"
            ) {
                add(&mut self.contract.authorization, tokens(expr));
                if self.contract.protection == "unknown" {
                    self.contract.protection = "conditional";
                }
            }
        }
        syn::visit::visit_expr_call(self, expr);
    }

    fn visit_expr_method_call(&mut self, expr: &'ast syn::ExprMethodCall) {
        let method = expr.method.to_string();
        if method.starts_with("validate") {
            add(&mut self.contract.validation, tokens(expr));
        }
        if matches!(
            method.as_str(),
            "require_role"
                | "require_permission"
                | "require_owner"
                | "authorize"
                | "authenticate"
                | "require_auth"
        ) {
            add(&mut self.contract.authorization, tokens(expr));
            if self.contract.protection == "unknown" {
                self.contract.protection = "conditional";
            }
        }
        if matches!(method.as_str(), "get" | "contains_key")
            && tokens(&expr.receiver).contains("headers")
            && let Some(header) = expr.args.first()
        {
            add(
                &mut self.contract.request,
                format!("Reads header: {}", tokens(header)),
            );
        }
        if matches!(method.as_str(), "map_err" | "unwrap_or_else" | "or_else") {
            add(&mut self.contract.errors, tokens(expr));
        }
        syn::visit::visit_expr_method_call(self, expr);
    }

    fn visit_expr_if(&mut self, expr: &'ast syn::ExprIf) {
        let condition = tokens(&expr.cond);
        if condition.contains("is_empty")
            || condition.contains(". len ()")
            || condition.contains("contains_key")
        {
            add(&mut self.contract.validation, condition);
        }
        syn::visit::visit_expr_if(self, expr);
    }

    fn visit_expr_try(&mut self, expr: &'ast syn::ExprTry) {
        add(
            &mut self.contract.errors,
            format!("Error propagated from {}", tokens(&expr.expr)),
        );
        syn::visit::visit_expr_try(self, expr);
    }

    fn visit_item(&mut self, _: &'ast syn::Item) {}
}

fn add(items: &mut Vec<String>, item: String) {
    if !items.contains(&item) {
        items.push(item);
    }
}

fn auth_name(name: &str) -> bool {
    matches!(
        name,
        "AuthUser" | "AuthenticatedUser" | "CurrentUser" | "Identity" | "Claims" | "SessionUser"
    )
}

fn response_body(expr: &Expr) -> String {
    if let Expr::Call(call) = expr
        && let Expr::Path(path) = call.func.as_ref()
        && path
            .path
            .segments
            .last()
            .is_some_and(|part| part.ident == "Json")
        && let Some(arg) = call.args.first()
    {
        if let Expr::Macro(expr) = arg
            && expr
                .mac
                .path
                .segments
                .last()
                .is_some_and(|part| part.ident == "json")
        {
            return format!("JSON {}", expr.mac.tokens);
        }
        if let Expr::Struct(expr) = arg {
            return format!("JSON {}", tokens(&expr.path).replace(" :: ", "::"));
        }
        return format!("JSON expression: {}", tokens(arg));
    }
    tokens(expr)
}

fn status(expr: &Expr) -> Option<u16> {
    if let Expr::Call(call) = expr
        && tokens(call.func.as_ref()).ends_with("StatusCode :: from_u16")
        && let Some(Expr::Lit(lit)) = call.args.first()
        && let Lit::Int(number) = &lit.lit
    {
        return number.base10_parse().ok();
    }
    let Expr::Path(path) = expr else { return None };
    let mut parts = path.path.segments.iter().rev();
    let part = parts.next()?;
    if parts.next()?.ident != "StatusCode" {
        return None;
    }
    Some(match part.ident.to_string().as_str() {
        "CONTINUE" => 100,
        "SWITCHING_PROTOCOLS" => 101,
        "PROCESSING" => 102,
        "OK" => 200,
        "CREATED" => 201,
        "ACCEPTED" => 202,
        "NON_AUTHORITATIVE_INFORMATION" => 203,
        "NO_CONTENT" => 204,
        "RESET_CONTENT" => 205,
        "PARTIAL_CONTENT" => 206,
        "MULTI_STATUS" => 207,
        "MOVED_PERMANENTLY" => 301,
        "FOUND" => 302,
        "SEE_OTHER" => 303,
        "NOT_MODIFIED" => 304,
        "TEMPORARY_REDIRECT" => 307,
        "PERMANENT_REDIRECT" => 308,
        "BAD_REQUEST" => 400,
        "UNAUTHORIZED" => 401,
        "PAYMENT_REQUIRED" => 402,
        "FORBIDDEN" => 403,
        "NOT_FOUND" => 404,
        "METHOD_NOT_ALLOWED" => 405,
        "NOT_ACCEPTABLE" => 406,
        "PROXY_AUTHENTICATION_REQUIRED" => 407,
        "REQUEST_TIMEOUT" => 408,
        "CONFLICT" => 409,
        "GONE" => 410,
        "LENGTH_REQUIRED" => 411,
        "PRECONDITION_FAILED" => 412,
        "PAYLOAD_TOO_LARGE" => 413,
        "URI_TOO_LONG" => 414,
        "UNSUPPORTED_MEDIA_TYPE" => 415,
        "RANGE_NOT_SATISFIABLE" => 416,
        "EXPECTATION_FAILED" => 417,
        "IM_A_TEAPOT" => 418,
        "MISDIRECTED_REQUEST" => 421,
        "UNPROCESSABLE_ENTITY" => 422,
        "LOCKED" => 423,
        "FAILED_DEPENDENCY" => 424,
        "TOO_EARLY" => 425,
        "UPGRADE_REQUIRED" => 426,
        "PRECONDITION_REQUIRED" => 428,
        "TOO_MANY_REQUESTS" => 429,
        "REQUEST_HEADER_FIELDS_TOO_LARGE" => 431,
        "UNAVAILABLE_FOR_LEGAL_REASONS" => 451,
        "INTERNAL_SERVER_ERROR" => 500,
        "NOT_IMPLEMENTED" => 501,
        "BAD_GATEWAY" => 502,
        "SERVICE_UNAVAILABLE" => 503,
        "GATEWAY_TIMEOUT" => 504,
        "HTTP_VERSION_NOT_SUPPORTED" => 505,
        "VARIANT_ALSO_NEGOTIATES" => 506,
        "INSUFFICIENT_STORAGE" => 507,
        "LOOP_DETECTED" => 508,
        "NOT_EXTENDED" => 510,
        "NETWORK_AUTHENTICATION_REQUIRED" => 511,
        _ => return None,
    })
}

pub(super) fn inherit(contract: &mut Contract, middleware: &Contract) {
    for response in &middleware.responses {
        let mut response = response.clone();
        response.evidence = "inferred";
        if response.status == 401 && contract.protection != "restricted" {
            contract.protection = "authenticated";
        }
        if response.status == 403 && !middleware.authorization.is_empty() {
            contract.protection = "restricted";
        }
        contract.responses.push(response);
    }
    if contract.protection == "unknown" && !middleware.protection.is_empty() {
        contract.protection = middleware.protection;
    }
    for (target, source) in [
        (&mut contract.authorization, &middleware.authorization),
        (&mut contract.request, &middleware.request),
        (&mut contract.errors, &middleware.errors),
        (&mut contract.validation, &middleware.validation),
    ] {
        for item in source {
            add(target, item.clone());
        }
    }
}

pub(super) fn known_non_auth_layer(name: &str) -> bool {
    matches!(
        name,
        "DefaultBodyLimit::max"
            | "DefaultBodyLimit::disable"
            | "TraceLayer::new_for_http"
            | "CompressionLayer::new"
    )
}

pub(super) fn error_mapper(method: &syn::ImplItemFn, file: &str) -> Vec<Response> {
    let mut contract = Contract::default();
    Evidence {
        contract: &mut contract,
        file,
    }
    .visit_block(&method.block);
    if let Some(syn::Stmt::Expr(Expr::MethodCall(tail), _)) = method.block.stmts.last()
        && tail.method == "into_response"
        && let Expr::Tuple(tuple) = tail.receiver.as_ref()
        && tuple.elems.len() >= 2
        && let Some(Expr::Path(_)) = tuple.elems.first()
        && tuple.elems.first().and_then(status).is_none()
        && let Some(body) = tuple.elems.last()
    {
        for response in &mut contract.responses {
            if response.body.is_none() {
                response.body = Some(response_body(body));
            }
        }
    }
    contract.responses
}

pub(super) fn inline(closure: &syn::ExprClosure, file: &str, source: &str) -> Contract {
    let span = closure.span();
    let code = span.source_text().unwrap_or_else(|| {
        source
            .lines()
            .skip(span.start().line.saturating_sub(1))
            .take(span.end().line.saturating_sub(span.start().line) + 1)
            .collect::<Vec<_>>()
            .join("\n")
    });
    let mut contract = Contract {
        source: Some(location(file, span)),
        code,
        protection: "unknown",
        ..Default::default()
    };
    for input in &closure.inputs {
        if let syn::Pat::Type(input) = input {
            contract.request.push(tokens(&input.ty));
        }
    }
    Evidence {
        contract: &mut contract,
        file,
    }
    .visit_expr(&closure.body);
    contract
}

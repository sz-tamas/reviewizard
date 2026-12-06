use super::*;

fn ts_imports(tokens: &[Token], output: &mut File) {
    for index in 0..tokens.len() {
        if !is(tokens, index, "import") {
            continue;
        }
        let Some(from) = tokens
            .iter()
            .enumerate()
            .skip(index + 1)
            .take_while(|(_, token)| !token.string && !matches!(token.text, ";" | "=" | "import"))
            .find_map(|(i, token)| (token.text == "from").then_some(i))
        else {
            continue;
        };
        let Some(module) = tokens.get(from + 1).filter(|token| token.string) else {
            continue;
        };
        if !module.text.starts_with('.') {
            continue;
        }
        let bindings = &tokens[index + 1..from];
        if let Some(first) = bindings.first().filter(|token| token.text != "{") {
            output
                .imports
                .insert(first.text.into(), (module.text.into(), "default".into()));
        }
        if let Some(open) = bindings.iter().position(|token| token.text == "{")
            && let Some(end) = closing(bindings, open)
        {
            for binding in arguments(&bindings[open + 1..end]) {
                if let Some(first) = binding.first()
                    && first.text != "type"
                {
                    let local = if is(binding, 1, "as") {
                        binding.get(2).unwrap_or(first)
                    } else {
                        first
                    };
                    output
                        .imports
                        .insert(local.text.into(), (module.text.into(), first.text.into()));
                }
            }
        }
    }
}

#[derive(Debug)]
struct Scope<'a> {
    declaration: usize,
    first: usize,
    last: usize,
    param: &'a str,
    name: &'a str,
}

fn ts_scopes<'a>(tokens: &[Token<'a>]) -> Vec<Scope<'a>> {
    let mut scopes = Vec::new();
    for i in 0..tokens.len() {
        if !is(tokens, i, "const") && !is(tokens, i, "function") {
            continue;
        }
        let Some(binding) = tokens
            .get(i + 1)
            .and_then(|token| name(std::slice::from_ref(token)))
        else {
            continue;
        };
        let Some(open) = (i + 2..tokens.len().min(i + 30))
            .take_while(|&j| !matches!(tokens[j].text, ";" | "{" | "const" | "function"))
            .find(|&j| is(tokens, j, "("))
        else {
            continue;
        };
        let Some(params_end) = closing(tokens, open) else {
            continue;
        };
        let Some(param) = tokens.get(open + 1).map(|token| token.text) else {
            continue;
        };
        let Some(body) = (params_end + 1..tokens.len().min(params_end + 25))
            .take_while(|&j| !matches!(tokens[j].text, ";" | ")" | "const" | "function"))
            .find(|&j| is(tokens, j, "{"))
        else {
            continue;
        };
        if !(is(tokens, i, "function")
            || body >= 2 && is(tokens, body - 1, ">") && is(tokens, body - 2, "="))
        {
            continue;
        }
        if let Some(last) = closing(tokens, body) {
            scopes.push(Scope {
                declaration: i,
                first: body,
                last,
                param,
                name: binding,
            });
        }
    }
    scopes
}

fn auth_hook(file: &str, source: &str, args: &[&[Token]]) -> Option<AuthHook> {
    let [stage, handler] = args else { return None };
    if !matches!(stage, [token] if token.string && matches!(token.text, "onRequest" | "preValidation" | "preHandler"))
    {
        return None;
    }
    let mut responses = contract(file, source, handler, Language::TypeScript).responses;
    responses.retain(|response| matches!(response.status, 401 | 403));
    if !responses.iter().any(|response| response.status == 401)
        || !handler.iter().any(|token| {
            matches!(
                token.text,
                "authorization" | "getAuthenticatedSession" | "authenticate"
            )
        })
    {
        return None;
    }
    for response in &mut responses {
        response.evidence = "inferred";
    }
    let body = handler
        .windows(3)
        .position(|part| is(part, 0, "=") && is(part, 1, ">") && is(part, 2, "{"))
        .map(|i| i + 3)?;
    let mut hook = AuthHook {
        bypasses: Vec::new(),
        unresolved_bypass: false,
        responses,
    };
    // Only a leading OR-list of literal URL checks followed by a bare return is
    // a statically known exemption. Other bare returns may depend on runtime state.
    for (i, token) in handler.iter().enumerate().skip(body) {
        if token.text == "return" && !token.string && is(handler, i + 1, ";") {
            hook.unresolved_bypass = true;
        }
    }
    if is(handler, body, "if")
        && is(handler, body + 1, "(")
        && let Some(end) = closing(handler, body + 1)
        && (is(handler, end + 1, "return") && is(handler, end + 2, ";")
            || is(handler, end + 1, "{")
                && is(handler, end + 2, "return")
                && is(handler, end + 3, ";")
                && is(handler, end + 4, "}"))
    {
        let condition = &handler[body + 2..end];
        let mut start = 0;
        let mut branches = Vec::new();
        for i in 0..condition.len() {
            if is(condition, i, "|") && is(condition, i + 1, "|") {
                branches.push(&condition[start..i]);
                start = i + 2;
            }
        }
        branches.push(&condition[start..]);
        if let Some(paths) = branches
            .into_iter()
            .map(bypass_path)
            .collect::<Option<Vec<_>>>()
        {
            hook.bypasses = paths;
            let after_guard = if is(handler, end + 1, "{") {
                end + 5
            } else {
                end + 3
            };
            let rest = &handler[after_guard..];
            hook.unresolved_bypass = rest
                .windows(2)
                .any(|part| is(part, 0, "return") && is(part, 1, ";"));
        }
    }
    Some(hook)
}

fn bypass_path(branch: &[Token]) -> Option<(String, bool)> {
    let path = branch
        .iter()
        .find(|token| token.string && token.text.starts_with('/'))?;
    let matches = |pattern: &[&str]| {
        branch.len() == pattern.len() + 1
            && pattern
                .iter()
                .enumerate()
                .all(|(index, value)| is(branch, index, value))
            && branch.last().is_some_and(|last| last.offset == path.offset)
    };
    if matches(&[
        branch.first()?.text,
        ".",
        "routeOptions",
        ".",
        "url",
        "=",
        "=",
        "=",
    ]) || matches(&[branch.first()?.text, ".", "url", "=", "=", "="])
    {
        return Some((path.text.into(), false));
    }
    if branch.len() == 8
        && is(branch, 1, ".")
        && is(branch, 2, "url")
        && is(branch, 3, ".")
        && is(branch, 4, "startsWith")
        && is(branch, 5, "(")
        && is(branch, 7, ")")
        && branch[6].offset == path.offset
    {
        return Some((path.text.into(), true));
    }
    None
}

pub(super) fn parse(file: &str, source: &str, tokens: &[Token]) -> File {
    let mut output = File::default();
    ts_imports(tokens, &mut output);
    let scopes = ts_scopes(tokens);
    for scope in &scopes {
        output.handlers.insert(
            scope.name.into(),
            contract(
                file,
                source,
                &tokens[scope.declaration..=scope.last],
                Language::TypeScript,
            ),
        );
    }
    super::next::register(file, source, tokens, &mut output);
    let mut nodes = BTreeSet::new();
    for i in 0..tokens.len() {
        if !matches!(tokens[i].text, "const" | "let" | "var") {
            continue;
        }
        let Some(binding) = tokens
            .get(i + 1)
            .and_then(|token| name(std::slice::from_ref(token)))
        else {
            continue;
        };
        let Some(equal) = (i + 2..tokens.len().min(i + 16))
            .take_while(|&j| !matches!(tokens[j].text, ";" | "const" | "=>" | "{"))
            .find(|&j| is(tokens, j, "="))
        else {
            continue;
        };
        let Some(constructor) = tokens.get(equal + 1).map(|token| token.text) else {
            continue;
        };
        let call = is(tokens, equal + 2, "(")
            || (is(tokens, equal + 2, ".")
                && is(tokens, equal + 3, "Router")
                && is(tokens, equal + 4, "("));
        if call
            && matches!(
                constructor.to_ascii_lowercase().as_str(),
                "fastify" | "express" | "router" | "createrouter"
            )
        {
            nodes.insert(binding.to_owned());
            if matches!(
                constructor.to_ascii_lowercase().as_str(),
                "fastify" | "express"
            ) && is(tokens, equal + 2, "(")
            {
                output.roots.insert(binding.into());
            }
        }
        if is(tokens, equal + 2, ".") && is(tokens, equal + 3, "plugin") {
            output.aliases.insert(binding.into(), constructor.into());
        }
    }
    for i in 0..tokens.len() {
        if is(tokens, i, "export")
            && is(tokens, i + 1, "default")
            && let Some(target) = tokens
                .get(i + 2)
                .and_then(|token| name(std::slice::from_ref(token)))
            && target != "function"
            && target != "async"
        {
            output.aliases.insert("default".into(), target.into());
        }
        if is(tokens, i + 1, "(")
            && is(tokens, i + 3, ")")
            && (i == 0 || !is(tokens, i - 1, "."))
            && let Some(receiver) = tokens.get(i + 2)
            && output.roots.contains(receiver.text)
            && (output.imports.contains_key(tokens[i].text)
                || scopes.iter().any(|scope| scope.name == tokens[i].text))
        {
            output.mounts.push(Mount {
                owner: receiver.text.into(),
                target: tokens[i].text.into(),
                prefix: String::new(),
            });
        }
        if !is(tokens, i + 1, ".") || !is(tokens, i + 3, "(") || tokens[i].string {
            continue;
        }
        let receiver = tokens[i].text;
        let operation = tokens[i + 2].text;
        let scope = scopes.iter().rev().find(|scope| {
            scope.param == receiver
                && scope.first < i
                && i < scope.last
                && (matches!(
                    receiver,
                    "app" | "server" | "fastify" | "router" | "instance"
                ) || tokens[scope.declaration..scope.first]
                    .iter()
                    .any(|token| token.text.starts_with("Fastify") || token.text == "Router"))
        });
        let owner = if let Some(scope) = scope {
            scope.name
        } else if nodes.contains(receiver) {
            receiver
        } else {
            continue;
        };
        let Some(end) = closing(tokens, i + 3) else {
            continue;
        };
        let values = &tokens[i + 4..end];
        let args = arguments(values);
        if operation == "addHook" {
            if let Some(hook) = auth_hook(file, source, &args) {
                output
                    .auth_hooks
                    .entry(owner.into())
                    .or_default()
                    .push(hook);
            }
            continue;
        }
        if matches!(operation, "use" | "register") {
            let config_prefix = property(values, "prefix", ":");
            let path_prefix = args.first().and_then(|arg| literal(arg));
            let dynamic_register = operation == "register"
                && config_prefix.is_none()
                && has_property(values, "prefix", ":");
            let dynamic_use = operation == "use" && path_prefix.is_none() && args.len() > 1;
            if dynamic_register || dynamic_use {
                output.diagnostics.push(format!(
                    "{file}:{}: unresolved {operation} mount prefix",
                    tokens[i].line
                ));
                continue;
            }
            let candidates = if path_prefix.is_some() {
                &args[1..]
            } else {
                &args[..args.len().min(1)]
            };
            for candidate in candidates {
                if let Some(target) = name(candidate) {
                    output.mounts.push(Mount {
                        owner: owner.into(),
                        target: target.into(),
                        prefix: path_prefix.or(config_prefix).unwrap_or("").into(),
                    });
                }
            }
            continue;
        }
        let (path, methods, handler) = if METHODS.contains(&operation) || operation == "all" {
            (
                args.first().and_then(|arg| literal(arg)),
                METHODS
                    .iter()
                    .filter(|&&method| method == operation || operation == "all")
                    .map(|method| method.to_ascii_uppercase())
                    .collect(),
                args.last().copied().unwrap_or_default(),
            )
        } else if operation == "route" && is(values, 0, "{") {
            (
                property(values, "url", ":").or_else(|| property(values, "path", ":")),
                method_list(values, "method", ":"),
                values,
            )
        } else {
            continue;
        };
        let Some(path) = path.filter(|path| path.starts_with('/')) else {
            output.diagnostics.push(format!(
                "{file}:{}: unresolved {operation} route path",
                tokens[i].line
            ));
            continue;
        };
        let mut evidence = contract(file, source, handler, Language::TypeScript);
        if name(handler).is_some() {
            evidence.source = None;
            evidence.code.clear();
        }
        push_route(
            &mut output,
            Route {
                owner: owner.into(),
                path: path.into(),
                methods,
                location: Location {
                    file: file.into(),
                    line: tokens[i].line,
                },
                handler: name(handler).unwrap_or("Inline handler").into(),
                middleware: args
                    .iter()
                    .skip(1)
                    .take(args.len().saturating_sub(2))
                    .filter_map(|arg| name(arg))
                    .map(str::to_owned)
                    .collect(),
                contract: evidence,
            },
        );
    }
    output
}

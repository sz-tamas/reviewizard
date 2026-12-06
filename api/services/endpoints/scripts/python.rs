use super::*;

fn indent(source: &str, token: Token) -> usize {
    token.offset
        - source[..token.offset]
            .rfind('\n')
            .map_or(0, |offset| offset + 1)
}

pub(super) fn parse(file: &str, source: &str, tokens: &[Token]) -> File {
    let mut output = File::default();
    let mut nodes = BTreeSet::new();
    for i in 0..tokens.len() {
        if is(tokens, i + 1, "=")
            && is(tokens, i + 3, "(")
            && let Some(factory) = tokens.get(i + 2).map(|token| token.text)
            && matches!(factory, "FastAPI" | "Flask" | "APIRouter" | "Blueprint")
            && let Some(end) = closing(tokens, i + 3)
        {
            nodes.insert(tokens[i].text);
            if matches!(factory, "FastAPI" | "Flask") {
                output.roots.insert(tokens[i].text.into());
            }
            if let Some(prefix) = property(&tokens[i + 4..end], "prefix", "=")
                .or_else(|| property(&tokens[i + 4..end], "url_prefix", "="))
            {
                output.prefixes.insert(tokens[i].text.into(), prefix.into());
            }
        }
        if is(tokens, i, "from") {
            let line = tokens[i].line;
            if let Some(import) = (i + 1..tokens.len())
                .take_while(|&index| tokens[index].line == line)
                .find(|&index| is(tokens, index, "import"))
            {
                let module = tokens[i + 1..import]
                    .iter()
                    .map(|token| token.text)
                    .collect::<String>();
                let end = (import + 1..tokens.len())
                    .find(|&index| tokens[index].line != line)
                    .unwrap_or(tokens.len());
                for binding in arguments(&tokens[import + 1..end]) {
                    if let Some(first) = binding.first() {
                        let alias = if is(binding, 1, "as") {
                            binding.get(2).unwrap_or(first)
                        } else {
                            first
                        };
                        output
                            .imports
                            .insert(alias.text.into(), (module.clone(), first.text.into()));
                    }
                }
            }
        }
    }
    for i in 0..tokens.len() {
        if !nodes.contains(tokens[i].text) || !is(tokens, i + 1, ".") || !is(tokens, i + 3, "(") {
            continue;
        }
        let Some(end) = closing(tokens, i + 3) else {
            continue;
        };
        let operation = tokens[i + 2].text;
        let values = &tokens[i + 4..end];
        let args = arguments(values);
        if matches!(operation, "include_router" | "register_blueprint") {
            let prefix =
                property(values, "prefix", "=").or_else(|| property(values, "url_prefix", "="));
            if prefix.is_none()
                && (has_property(values, "prefix", "=") || has_property(values, "url_prefix", "="))
            {
                output.diagnostics.push(format!(
                    "{file}:{}: unresolved {operation} mount prefix",
                    tokens[i].line
                ));
                continue;
            }
            if let Some(target) = args.first().and_then(|arg| name(arg)) {
                output.mounts.push(Mount {
                    owner: tokens[i].text.into(),
                    target: target.into(),
                    prefix: prefix.unwrap_or("").into(),
                });
            }
            continue;
        }
        let decorator = i > 0 && is(tokens, i - 1, "@");
        let explicit = matches!(operation, "add_api_route" | "add_url_rule");
        if !explicit
            && (!decorator
                || (!METHODS.contains(&operation) && !matches!(operation, "route" | "api_route")))
        {
            continue;
        }
        let Some(path) = args.first().and_then(|arg| {
            if matches!(arg, [token] if token.string && token.text.is_empty()) {
                Some("")
            } else {
                literal(arg)
            }
        }) else {
            output.diagnostics.push(format!(
                "{file}:{}: unresolved {operation} route path",
                tokens[i].line
            ));
            continue;
        };
        let methods = if METHODS.contains(&operation) {
            vec![operation.to_ascii_uppercase()]
        } else {
            let methods = method_list(values, "methods", "=");
            if methods.is_empty() && !values.iter().any(|token| token.text == "methods") {
                vec!["GET".into()]
            } else {
                methods
            }
        };
        let mut body = &tokens[0..0];
        let mut handler = None;
        if decorator {
            let level = indent(source, tokens[i - 1]);
            if let Some(def) = (end + 1..tokens.len())
                .take_while(|&index| {
                    let token = tokens[index];
                    indent(source, token) > level || matches!(token.text, "@" | "async" | "def")
                })
                .find(|&index| is(tokens, index, "def"))
            {
                handler = tokens.get(def + 1).map(|token| token.text);
                let end = (def + 1..tokens.len())
                    .find(|&index| {
                        tokens[index].line > tokens[def].line
                            && indent(source, tokens[index]) <= level
                    })
                    .unwrap_or(tokens.len());
                let start = if def > 0
                    && tokens[def - 1].line == tokens[def].line
                    && is(tokens, def - 1, "async")
                {
                    def - 1
                } else {
                    def
                };
                body = &tokens[start..end];
            }
        } else {
            handler = args.get(1).and_then(|arg| name(arg));
        }
        let mut evidence = contract(file, source, body, Language::Python);
        if let Some(status) = values.windows(3).find_map(|part| {
            if part[0].text == "status_code" && part[1].text == "=" {
                part[2].text.parse::<u16>().ok()
            } else {
                None
            }
        }) {
            evidence.responses.push(Response {
                status,
                evidence: "explicit",
                body: None,
                message: None,
                source: Location {
                    file: file.into(),
                    line: tokens[i].line,
                },
            });
        }
        if let Some(open) = body.iter().position(|token| token.text == "(")
            && let Some(end) = closing(body, open)
        {
            evidence
                .request
                .extend(arguments(&body[open + 1..end]).into_iter().map(|arg| {
                    arg.iter()
                        .map(|token| token.text)
                        .collect::<Vec<_>>()
                        .join(" ")
                }));
        }
        push_route(
            &mut output,
            Route {
                owner: tokens[i].text.into(),
                path: path.into(),
                methods,
                location: Location {
                    file: file.into(),
                    line: tokens[i].line,
                },
                handler: handler.unwrap_or("Unresolved handler").into(),
                middleware: Vec::new(),
                contract: evidence,
            },
        );
    }
    output
}

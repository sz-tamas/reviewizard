//! Next.js App Router route handlers are registered by file path and named export.
use super::*;

const OWNER: &str = "<Next.js route module>";

fn route_path(file: &str) -> Option<String> {
    let (parent, filename) = file.rsplit_once('/')?;
    if !matches!(
        filename,
        "route.ts" | "route.js" | "route.tsx" | "route.jsx"
    ) {
        return None;
    }
    let folders: Vec<_> = parent.split('/').collect();
    let app = folders.iter().position(|&part| part == "app")?;
    let mut path = String::new();
    for &segment in &folders[app + 1..] {
        if segment.starts_with('_')
            || segment.starts_with("(.)")
            || segment.starts_with("(..)")
            || segment.starts_with("(...)")
        {
            return None;
        }
        if segment.starts_with('@') || (segment.starts_with('(') && segment.ends_with(')')) {
            continue;
        }
        path.push('/');
        path.push_str(segment);
    }
    Some(if path.is_empty() { "/".into() } else { path })
}

fn method(token: Token<'_>) -> Option<String> {
    let lower = token.text.to_ascii_lowercase();
    (!token.string && METHODS.contains(&lower.as_str()) && token.text == lower.to_ascii_uppercase())
        .then(|| token.text.to_owned())
}

pub(super) fn register(file: &str, source: &str, tokens: &[Token], output: &mut File) {
    let Some(path) = route_path(file) else { return };
    let mut index = 0;
    while index < tokens.len() {
        let start = index;
        index += 1;
        if !tokens[start].string
            && matches!(tokens[start].text, "(" | "[" | "{")
            && let Some(end) = closing(tokens, start)
        {
            index = end + 1;
        }
        if !is(tokens, start, "export") {
            continue;
        }
        let mut add =
            |exported: Token, handler: &str, evidence: Contract, import: Option<(&str, &str)>| {
                let Some(method) = method(exported) else {
                    return;
                };
                let handler = if let Some((module, symbol)) = import {
                    let key = format!("{symbol} from {module}");
                    output
                        .imports
                        .insert(key.clone(), (module.into(), symbol.into()));
                    key
                } else {
                    handler.into()
                };
                let evidence = if output.handlers.contains_key(&handler) {
                    Contract {
                        protection: "unknown",
                        ..Default::default()
                    }
                } else {
                    evidence
                };
                output.roots.insert(OWNER.into());
                push_route(
                    output,
                    Route {
                        owner: OWNER.into(),
                        path: path.clone(),
                        methods: vec![method],
                        location: Location {
                            file: file.into(),
                            line: exported.line,
                        },
                        handler,
                        middleware: Vec::new(),
                        contract: evidence,
                    },
                );
            };
        let empty = || Contract {
            protection: "unknown",
            ..Default::default()
        };
        if is(tokens, index, "{")
            && let Some(end) = closing(tokens, index)
        {
            let module = tokens
                .get(end + 2)
                .filter(|token| is(tokens, end + 1, "from") && token.string);
            for binding in arguments(&tokens[index + 1..end]) {
                let (local, exported) = match binding {
                    [local] => (*local, *local),
                    [local, alias, exported] if !alias.string && alias.text == "as" => {
                        (*local, *exported)
                    }
                    _ => continue,
                };
                add(
                    exported,
                    local.text,
                    empty(),
                    module.map(|module| (module.text, local.text)),
                );
            }
            index = end + 1;
            continue;
        }
        let declaration = index + usize::from(is(tokens, index, "async"));
        if !is(tokens, declaration, "function")
            && !is(tokens, declaration, "const")
            && !is(tokens, declaration, "let")
            && !is(tokens, declaration, "var")
        {
            continue;
        }
        let Some(&exported) = tokens.get(declaration + 1) else {
            continue;
        };
        if method(exported).is_none() {
            continue;
        }
        let value = declaration + 3;
        let mut end = declaration + 2;
        if is(tokens, end, "=") {
            end = value;
            while let Some(token) = tokens.get(end) {
                if !token.string
                    && matches!(
                        token.text,
                        ";" | "," | "export" | "import" | "const" | "let" | "var"
                    )
                {
                    break;
                }
                if !token.string
                    && matches!(token.text, "(" | "[" | "{")
                    && let Some(close) = closing(tokens, end)
                {
                    end = close + 1;
                } else {
                    end += 1;
                }
            }
        }
        if end == value + 1
            && let Some(handler) = name(&tokens[value..end])
        {
            add(exported, handler, empty(), None);
        } else {
            // Keep the declaration as evidence when the shared parser cannot
            // resolve a handler, for example an expression-bodied arrow.
            let evidence = contract(file, source, &tokens[start..end], Language::TypeScript);
            add(exported, exported.text, evidence, None);
        }
        index = end;
    }
}

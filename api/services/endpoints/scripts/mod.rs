//! Static registration adapters for Express, Fastify, FastAPI and Flask.
mod next;
mod python;
mod typescript;

use super::{Contract, Endpoint, Location, Response};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

const METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Language {
    TypeScript,
    Python,
}

#[derive(Debug, Default)]
pub(super) struct File {
    roots: BTreeSet<String>,
    prefixes: BTreeMap<String, String>,
    aliases: BTreeMap<String, String>,
    imports: BTreeMap<String, (String, String)>,
    routes: Vec<Route>,
    handlers: BTreeMap<String, Contract>,
    mounts: Vec<Mount>,
    auth_hooks: BTreeMap<String, Vec<AuthHook>>,
    diagnostics: Vec<String>,
}

#[derive(Debug)]
struct Route {
    owner: String,
    path: String,
    methods: Vec<String>,
    location: Location,
    handler: String,
    middleware: Vec<String>,
    contract: Contract,
}

#[derive(Debug)]
struct AuthHook {
    bypasses: Vec<(String, bool)>,
    unresolved_bypass: bool,
    responses: Vec<Response>,
}

#[derive(Debug)]
struct Mount {
    owner: String,
    target: String,
    prefix: String,
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    text: &'a str,
    string: bool,
    offset: usize,
    end: usize,
    line: usize,
}

fn lex(source: &str, language: Language) -> Vec<Token<'_>> {
    let bytes = source.as_bytes();
    let (mut index, mut line) = (0, 1);
    let mut result = Vec::new();
    while index < bytes.len() {
        let start = index;
        let start_line = line;
        let first = bytes[index];
        if first.is_ascii_whitespace() || !first.is_ascii() {
            line += usize::from(first == b'\n');
            index += 1;
            continue;
        }
        if (language == Language::Python && first == b'#')
            || (language == Language::TypeScript && bytes[index..].starts_with(b"//"))
        {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if language == Language::TypeScript && bytes[index..].starts_with(b"/*") {
            index += 2;
            while index < bytes.len() && !bytes[index..].starts_with(b"*/") {
                line += usize::from(bytes[index] == b'\n');
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            continue;
        }
        if matches!(first, b'\'' | b'"' | b'`') {
            let delimiter =
                if language == Language::Python && bytes[index..].starts_with(&[first; 3]) {
                    3
                } else {
                    1
                };
            index += delimiter;
            let content = index;
            let mut escaped = false;
            while index < bytes.len() {
                let byte = bytes[index];
                if !escaped && bytes[index..].starts_with(&[first; 3][..delimiter]) {
                    break;
                }
                line += usize::from(byte == b'\n');
                escaped = !escaped && byte == b'\\';
                index += 1;
            }
            result.push(Token {
                text: &source[content..index],
                string: true,
                offset: start,
                end: (index + delimiter).min(bytes.len()),
                line: start_line,
            });
            index = (index + delimiter).min(bytes.len());
            continue;
        }
        index += 1;
        if first.is_ascii_alphanumeric() || matches!(first, b'_' | b'$') {
            while bytes
                .get(index)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$'))
            {
                index += 1;
            }
        }
        result.push(Token {
            text: &source[start..index],
            string: false,
            offset: start,
            end: index,
            line: start_line,
        });
    }
    result
}

fn is(tokens: &[Token], offset: usize, text: &str) -> bool {
    tokens
        .get(offset)
        .is_some_and(|token| !token.string && token.text == text)
}

fn closing(tokens: &[Token], open: usize) -> Option<usize> {
    let mut stack = Vec::new();
    for (index, token) in tokens.iter().enumerate().skip(open) {
        if token.string {
            continue;
        }
        match token.text {
            "(" => stack.push(")"),
            "[" => stack.push("]"),
            "{" => stack.push("}"),
            ")" | "]" | "}" => {
                if stack.pop() != Some(token.text) {
                    return None;
                }
                if stack.is_empty() {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn arguments<'a>(tokens: &'a [Token<'a>]) -> Vec<&'a [Token<'a>]> {
    let mut args = Vec::new();
    let (mut start, mut index) = (0, 0);
    while index < tokens.len() {
        if !tokens[index].string
            && matches!(tokens[index].text, "(" | "[" | "{")
            && let Some(end) = closing(tokens, index)
        {
            index = end + 1;
            continue;
        }
        if is(tokens, index, ",") {
            args.push(&tokens[start..index]);
            start = index + 1;
        }
        index += 1;
    }
    if start < tokens.len() {
        args.push(&tokens[start..]);
    }
    args
}

fn property<'a>(tokens: &[Token<'a>], name: &str, assignment: &str) -> Option<&'a str> {
    tokens.windows(3).find_map(|part| {
        (part[0].text == name && part[1].text == assignment && part[2].string)
            .then_some(part[2].text)
    })
}

fn has_property(tokens: &[Token], name: &str, assignment: &str) -> bool {
    tokens.windows(2).any(|part| {
        !part[0].string && !part[1].string && part[0].text == name && part[1].text == assignment
    })
}

fn literal<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    match tokens {
        [token] if token.string && token.text.starts_with('/') && !token.text.contains("${") => {
            Some(token.text)
        }
        _ => None,
    }
}

fn name<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    match tokens {
        [token]
            if !token.string
                && token
                    .text
                    .as_bytes()
                    .first()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_') =>
        {
            Some(token.text)
        }
        _ => None,
    }
}

fn method_list(tokens: &[Token], key: &str, assignment: &str) -> Vec<String> {
    let Some(start) = tokens
        .windows(2)
        .position(|part| part[0].text == key && part[1].text == assignment)
        .map(|offset| offset + 2)
    else {
        return Vec::new();
    };
    let end = if is(tokens, start, "[") {
        closing(tokens, start).map_or(start, |end| end + 1)
    } else {
        (start + 1).min(tokens.len())
    };
    tokens[start..end]
        .iter()
        .filter_map(|token| {
            let method = token.text.to_ascii_lowercase();
            (token.string && METHODS.contains(&method.as_str()))
                .then(|| method.to_ascii_uppercase())
        })
        .collect()
}

fn section<'a>(source: &'a str, tokens: &[Token]) -> &'a str {
    let Some(first) = tokens.first() else {
        return "";
    };
    &source[first.offset..tokens.last().unwrap().end]
}

fn contract(file: &str, source: &str, tokens: &[Token], language: Language) -> Contract {
    let mut output = Contract {
        protection: "unknown",
        ..Default::default()
    };
    let Some(first) = tokens.first() else {
        return output;
    };
    output.source = Some(Location {
        file: file.into(),
        line: first.line,
    });
    output.code = section(source, tokens).trim().into();
    for part in tokens.windows(3) {
        if language == Language::TypeScript
            && part[1].text == "."
            && matches!(part[2].text, "body" | "params" | "query" | "headers")
        {
            let field = format!("{} . {}", part[0].text, part[2].text);
            if !output.request.contains(&field) {
                output.request.push(field);
            }
        }
    }
    for (index, token) in tokens.iter().enumerate() {
        if token.string {
            continue;
        }
        if language == Language::TypeScript && matches!(token.text, "Response" | "NextResponse") {
            let json = is(tokens, index + 1, ".") && is(tokens, index + 2, "json");
            let open = index + if json { 3 } else { 1 };
            if (json || (index > 0 && is(tokens, index - 1, "new")))
                && is(tokens, open, "(")
                && let Some(end) = closing(tokens, open)
            {
                let args = arguments(&tokens[open + 1..end]);
                if let [body, options] = args.as_slice()
                    && is(options, 0, "{")
                    && is(options, options.len() - 1, "}")
                    && let Some(status) = arguments(&options[1..options.len() - 1])
                        .into_iter()
                        .find_map(|property| match property {
                            [key, colon, value] if key.text == "status" && colon.text == ":" => {
                                value.text.parse::<u16>().ok()
                            }
                            _ => None,
                        })
                        .filter(|status| (100..600).contains(status))
                {
                    output.responses.push(Response {
                        status,
                        evidence: "explicit",
                        body: (!body.is_empty() && !is(body, 0, "null"))
                            .then(|| section(source, body).to_owned()),
                        message: None,
                        source: Location {
                            file: file.into(),
                            line: token.line,
                        },
                    });
                }
            }
        }
        let status_call = language == Language::TypeScript
            && matches!(token.text, "status" | "code")
            && index > 0
            && is(tokens, index - 1, ".")
            && is(tokens, index + 1, "(");
        let status_argument = language == Language::Python
            && token.text == "status_code"
            && is(tokens, index + 1, "=");
        let number = if status_call || status_argument {
            tokens.get(index + 2)
        } else {
            None
        };
        if let Some(status) = number
            .and_then(|number| number.text.parse::<u16>().ok())
            .filter(|status| (100..600).contains(status))
        {
            output.responses.push(Response {
                status,
                evidence: "explicit",
                body: if status_call
                    && is(tokens, index + 4, ".")
                    && (is(tokens, index + 5, "json") || is(tokens, index + 5, "send"))
                    && is(tokens, index + 6, "(")
                {
                    closing(tokens, index + 6)
                        .filter(|end| *end > index + 7)
                        .map(|end| section(source, &tokens[index + 7..end]).to_owned())
                } else {
                    None
                },
                message: if status_argument && is(tokens, index + 3, ",") {
                    property(
                        &tokens[index + 4..tokens.len().min(index + 8)],
                        "detail",
                        "=",
                    )
                    .map(str::to_owned)
                } else {
                    None
                },
                source: Location {
                    file: file.into(),
                    line: token.line,
                },
            });
        }
    }
    output
}

fn push_route(output: &mut File, route: Route) {
    if !route.methods.is_empty() {
        output.routes.push(route);
    }
}

pub(super) fn parse(file: &str, source: &str, language: Language) -> File {
    let tokens = lex(source, language);
    match language {
        Language::TypeScript => typescript::parse(file, source, &tokens),
        Language::Python => python::parse(file, source, &tokens),
    }
}

fn normalized(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            _ => output.push(component),
        }
    }
    output
}

fn imported_file<'a>(
    files: &BTreeMap<&'a str, &File>,
    source: &str,
    module: &str,
    language: Language,
) -> Option<&'a str> {
    let parent = Path::new(source).parent()?;
    let mut candidates = Vec::new();
    match language {
        Language::TypeScript => {
            let path = normalized(&parent.join(module));
            candidates.push(path.clone());
            for extension in ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"] {
                candidates.push(path.with_extension(extension));
                candidates.push(path.join(format!("index.{extension}")));
            }
        }
        Language::Python => {
            let dots = module.bytes().take_while(|byte| *byte == b'.').count();
            let relative = module.trim_start_matches('.').replace('.', "/");
            let mut base = parent.to_path_buf();
            for _ in 1..dots {
                base.pop();
            }
            for path in [base.join(&relative), PathBuf::from(relative)] {
                candidates.push(path.with_extension("py"));
                candidates.push(path.join("__init__.py"));
            }
        }
    }
    for candidate in candidates {
        if let Some((key, _)) = files.get_key_value(candidate.to_str()?) {
            return Some(*key);
        }
    }
    None
}

fn join(prefix: &str, path: &str) -> String {
    if path.is_empty() {
        return if prefix.is_empty() { "/" } else { prefix }.to_owned();
    }
    if prefix.is_empty() || prefix == "/" {
        return path.to_owned();
    }
    format!(
        "{}/{}",
        prefix.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

struct Graph<'a> {
    language: Language,
    files: BTreeMap<&'a str, &'a File>,
    reached: BTreeSet<(&'a str, usize)>,
    registered: Vec<Endpoint>,
}

impl<'a> Graph<'a> {
    fn handler(&self, file: &str, route: &Route) -> Option<&Contract> {
        if route.contract.source.is_some() {
            return None;
        }
        let data = self.files.get(file)?;
        data.handlers.get(&route.handler).or_else(|| {
            let (module, symbol) = data.imports.get(&route.handler)?;
            let file = imported_file(&self.files, file, module, self.language)?;
            self.files[file].handlers.get(symbol)
        })
    }

    fn visit(
        &mut self,
        file: &'a str,
        owner: &'a str,
        prefix: &str,
        active: &mut Vec<(&'a str, &'a str)>,
    ) {
        if active.len() >= 48 || active.contains(&(file, owner)) {
            return;
        }
        let data = self.files[file];
        if let Some(alias) = data.aliases.get(owner) {
            active.push((file, owner));
            self.visit(file, alias, prefix, active);
            active.pop();
            return;
        }
        let prefix = data
            .prefixes
            .get(owner)
            .map_or_else(|| prefix.to_owned(), |local| join(prefix, local));
        active.push((file, owner));
        for (index, route) in data
            .routes
            .iter()
            .enumerate()
            .filter(|(_, route)| route.owner == owner)
        {
            self.reached.insert((file, index));
            let contract = self.handler(file, route).unwrap_or(&route.contract);
            let mut endpoints = materialize(route, &prefix, contract);
            for endpoint in &mut endpoints {
                for (file, owner) in active.iter() {
                    if let Some(hooks) = self.files[file].auth_hooks.get(*owner) {
                        for hook in hooks {
                            apply_auth_hook(endpoint, hook);
                        }
                    }
                }
            }
            self.registered.extend(endpoints);
        }
        for mount in data.mounts.iter().filter(|mount| mount.owner == owner) {
            let mounted = if mount.prefix.is_empty() {
                prefix.clone()
            } else {
                join(&prefix, &mount.prefix)
            };
            if let Some((module, symbol)) = data.imports.get(&mount.target) {
                if let Some(target) = imported_file(&self.files, file, module, self.language) {
                    self.visit(target, symbol, &mounted, active);
                }
            } else {
                self.visit(file, &mount.target, &mounted, active);
            }
        }
        active.pop();
    }
}

fn apply_auth_hook(endpoint: &mut Endpoint, hook: &AuthHook) {
    let bypassed = hook.bypasses.iter().any(|(path, prefix)| {
        if *prefix {
            endpoint.path.starts_with(path)
        } else {
            endpoint.path == *path
        }
    });
    if bypassed {
        if endpoint.contract.protection == "unknown"
            && endpoint.middleware.is_empty()
            && !endpoint
                .contract
                .responses
                .iter()
                .any(|response| matches!(response.status, 401 | 403))
        {
            endpoint.contract.protection = "public";
        }
        return;
    }
    if endpoint.contract.protection != "restricted"
        && endpoint.contract.protection != "authenticated"
    {
        endpoint.contract.protection = if hook.unresolved_bypass {
            "conditional"
        } else {
            "authenticated"
        };
    }
    endpoint
        .middleware
        .push("Fastify authentication hook".into());
    endpoint
        .contract
        .responses
        .extend(hook.responses.iter().cloned());
}

fn materialize(route: &Route, prefix: &str, evidence: &Contract) -> Vec<Endpoint> {
    let path = join(prefix, &route.path);
    route
        .methods
        .iter()
        .map(|method| {
            let mut contract = evidence.clone();
            for segment in path.split('/') {
                let parameter = segment
                    .strip_prefix("[[...")
                    .and_then(|part| part.strip_suffix("]]"))
                    .or_else(|| {
                        segment
                            .strip_prefix('[')
                            .and_then(|part| part.strip_suffix(']'))
                            .map(|part| part.strip_prefix("...").unwrap_or(part))
                    })
                    .or_else(|| segment.strip_prefix(':'))
                    .or_else(|| {
                        segment
                            .strip_prefix('{')
                            .and_then(|part| part.strip_suffix('}'))
                    })
                    .or_else(|| {
                        segment
                            .strip_prefix('<')
                            .and_then(|part| part.strip_suffix('>'))
                            .map(|part| part.rsplit(':').next().unwrap_or(part))
                    });
                if let Some(parameter) = parameter {
                    contract
                        .request
                        .push(format!("Path parameter: {parameter}"));
                }
            }
            Endpoint {
                path: path.clone(),
                method: method.clone(),
                handler: route.handler.clone(),
                registration: route.location.clone(),
                contract,
                middleware: route.middleware.clone(),
            }
        })
        .collect()
}

pub(super) fn resolve<'a>(
    language: Language,
    files: impl IntoIterator<Item = (&'a str, &'a File)>,
) -> super::Inventory {
    let mut graph = Graph {
        language,
        files: files.into_iter().collect(),
        reached: BTreeSet::new(),
        registered: Vec::new(),
    };
    let roots: Vec<_> = graph
        .files
        .iter()
        .flat_map(|(&file, data)| data.roots.iter().map(move |owner| (file, owner.as_str())))
        .collect();
    for (file, owner) in roots {
        graph.visit(file, owner, "", &mut Vec::new());
    }
    let mut unregistered = Vec::new();
    let mut diagnostics = Vec::new();
    for (&file, data) in &graph.files {
        diagnostics.extend(data.diagnostics.iter().cloned());
        for (index, route) in data.routes.iter().enumerate() {
            if !graph.reached.contains(&(file, index)) {
                let prefix = data.prefixes.get(&route.owner).map_or("", String::as_str);
                let contract = graph.handler(file, route).unwrap_or(&route.contract);
                unregistered.extend(materialize(route, prefix, contract));
            }
        }
    }
    super::Inventory {
        registered: graph.registered,
        unregistered,
        diagnostics,
        ..Default::default()
    }
}

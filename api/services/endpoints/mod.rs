//! Incremental, read-only source index for the current project working tree.
mod axum;
mod contract;
mod scripts;

use crate::{services::git::Repo, utils::errors::ServiceError};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, Serialize)]
pub struct Location {
    file: String,
    line: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Response {
    status: u16,
    evidence: &'static str,
    body: Option<String>,
    message: Option<String>,
    source: Location,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Contract {
    description: String,
    source: Option<Location>,
    code: String,
    request: Vec<String>,
    validation: Vec<String>,
    authorization: Vec<String>,
    protection: &'static str,
    errors: Vec<String>,
    #[serde(skip)]
    error_type: Option<String>,
    responses: Vec<Response>,
}

#[derive(Debug, Serialize)]
pub struct Endpoint {
    method: String,
    path: String,
    registration: Location,
    handler: String,
    middleware: Vec<String>,
    #[serde(flatten)]
    contract: Contract,
}

#[derive(Debug, Default, Serialize)]
pub struct Inventory {
    registered: Vec<Endpoint>,
    unregistered: Vec<Endpoint>,
    diagnostics: Vec<String>,
    files: usize,
    languages: Vec<&'static str>,
    unsupported_languages: Vec<&'static str>,
    status: IndexStatus,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
enum IndexStatus {
    #[default]
    Ready,
    UnsupportedLanguage,
    NoEndpoints,
    NoSourceFiles,
}

#[derive(Debug)]
enum Parsed {
    Rust(axum::File),
    Script(scripts::Language, scripts::File),
}

fn source_language(name: &str) -> Option<(&'static str, bool)> {
    Some(
        match name.rsplit_once('.').map(|(_, extension)| extension)? {
            "rs" => ("Rust", true),
            "ts" | "tsx" | "mts" | "cts" if !name.ends_with(".d.ts") => ("TypeScript", true),
            "py" => ("Python", true),
            "js" | "jsx" | "mjs" | "cjs" => ("JavaScript", true),
            "go" => ("Go", false),
            "rb" => ("Ruby", false),
            "php" => ("PHP", false),
            "java" => ("Java", false),
            "kt" | "kts" => ("Kotlin", false),
            "cs" => ("C#", false),
            "ex" | "exs" => ("Elixir", false),
            "c" | "h" => ("C", false),
            "cpp" | "cc" | "hpp" => ("C++", false),
            "swift" => ("Swift", false),
            "scala" => ("Scala", false),
            "dart" => ("Dart", false),
            "lua" => ("Lua", false),
            "pl" => ("Perl", false),
            _ => return None,
        },
    )
}

#[derive(Debug)]
struct CachedFile {
    hash: [u8; 32],
    parsed: Result<Parsed, String>,
}

type Files = BTreeMap<String, CachedFile>;
#[derive(Debug, Default)]
struct ProjectIndex {
    gate: Arc<tokio::sync::Mutex<()>>,
    files: Mutex<Files>,
}

type Projects = BTreeMap<(i64, PathBuf), Arc<ProjectIndex>>;

#[derive(Clone, Debug, Default)]
pub struct Index(Arc<Mutex<Projects>>);

impl Index {
    pub async fn refresh(&self, project: i64, root: PathBuf) -> Result<Inventory, ServiceError> {
        let repo = Repo { path: root.clone() };
        let files = {
            let mut projects = self.0.lock().map_err(ServiceError::internal)?;
            if projects.len() >= 8
                && !projects.contains_key(&(project, root.clone()))
                && let Some(key) = projects
                    .iter()
                    .find(|(_, index)| Arc::strong_count(index) == 1)
                    .map(|(key, _)| key.clone())
            {
                projects.remove(&key);
            }
            projects.entry((project, root.clone())).or_default().clone()
        };
        // Serialize refreshes of the same project, including the file listing.
        let permit = files.gate.clone().lock_owned().await;
        let listing = repo
            .run(&[
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
            ])
            .await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            scan(root, &files.files, &listing)
        })
        .await
        .map_err(ServiceError::internal)?
    }
}

fn scan(root: PathBuf, cache: &Mutex<Files>, listing: &[u8]) -> Result<Inventory, ServiceError> {
    let mut diagnostics = Vec::new();
    let mut files = cache.lock().map_err(ServiceError::internal)?;
    let mut seen = BTreeSet::new();
    let mut languages = BTreeSet::new();
    let mut unsupported = BTreeSet::new();
    for raw in listing
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        let Ok(name) = std::str::from_utf8(raw) else {
            diagnostics.push("Skipped a source path with invalid UTF-8".into());
            continue;
        };
        let Some((language, supported)) = source_language(name) else {
            continue;
        };
        if !seen.insert(name) {
            continue;
        }
        let path = root.join(name);
        let metadata = match path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                files.remove(name);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if !supported {
            if metadata.is_file() {
                unsupported.insert(language);
            }
            continue;
        }
        languages.insert(language);
        if !metadata.is_file()
            || !path.canonicalize()?.starts_with(&root)
            || metadata.len() > 4 * 1024 * 1024
        {
            files.remove(name);
            diagnostics.push(format!(
                "Skipped {name}: expected a confined regular source file of at most 4 MiB"
            ));
            continue;
        }
        let source = std::fs::read(path)?;
        let hash = Sha256::digest(&source).into();
        if files.get(name).is_some_and(|file| file.hash == hash) {
            continue;
        }
        let parsed = std::str::from_utf8(&source)
            .map_err(|error| error.to_string())
            .and_then(|source| {
                use scripts::Language::{Python, TypeScript};
                match language {
                    "Rust" => axum::parse(name, source).map(Parsed::Rust),
                    "TypeScript" | "JavaScript" => Ok(Parsed::Script(
                        TypeScript,
                        scripts::parse(name, source, TypeScript),
                    )),
                    "Python" => Ok(Parsed::Script(Python, scripts::parse(name, source, Python))),
                    _ => unreachable!(),
                }
            });
        files.insert(name.to_owned(), CachedFile { hash, parsed });
    }
    files.retain(|name, _| seen.contains(name.as_str()));
    let mut rust = Vec::new();
    let mut scripts = Vec::new();
    for (name, file) in files.iter() {
        match &file.parsed {
            Ok(Parsed::Rust(file)) => rust.push(file),
            Ok(Parsed::Script(language, file)) => scripts.push((*language, name.as_str(), file)),
            Err(error) => diagnostics.push(format!("{name}: {error}")),
        }
    }
    let mut inventory = axum::resolve(&rust);
    for language in [scripts::Language::TypeScript, scripts::Language::Python] {
        let mut detected = scripts::resolve(
            language,
            scripts
                .iter()
                .filter_map(|&(kind, name, file)| (kind == language).then_some((name, file))),
        );
        inventory.registered.append(&mut detected.registered);
        inventory.unregistered.append(&mut detected.unregistered);
        inventory.diagnostics.append(&mut detected.diagnostics);
    }
    for endpoints in [&mut inventory.registered, &mut inventory.unregistered] {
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
    }
    inventory.files = files.len();
    inventory.status = if !inventory.registered.is_empty() {
        IndexStatus::Ready
    } else if !languages.is_empty() {
        IndexStatus::NoEndpoints
    } else if !unsupported.is_empty() {
        IndexStatus::UnsupportedLanguage
    } else {
        IndexStatus::NoSourceFiles
    };
    inventory.languages = languages.into_iter().collect();
    inventory.unsupported_languages = unsupported.into_iter().collect();
    inventory.diagnostics.splice(..0, diagnostics);
    Ok(inventory)
}

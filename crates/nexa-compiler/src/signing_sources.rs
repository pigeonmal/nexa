use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use nexa_diagnostics::{CompileError, Span};
use nexa_syntax::ast::ImportDecl;

use super::{
    IncrementalProjectCompiler, LoadedProject, ProjectLoadContext, Target, file_level_span,
    load_file, semantic, validate_portable_project_platforms,
};

/// Bounded, caller-supplied source snapshot for portable signing workflows.
///
/// Member names are canonical, root-relative Nexa module paths, not filesystem
/// addresses. Compilation reads only this snapshot: no plugin analyzers, plugin
/// packages, config, icons, or other auxiliary inputs are read or generated.
/// A packaging caller opening real files must independently enforce physical
/// root confinement and read limits before inserting them here.
#[derive(Default)]
pub struct PortableSigningSources {
    sources: HashMap<PathBuf, String>,
    total_bytes: usize,
}

impl PortableSigningSources {
    /// Also used by callers to bound reads before allocating source strings.
    pub const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;
    pub const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
    pub const MAX_FILES: usize = 128;
    pub(super) const MAX_IMPORTS: usize = 4096;
    const MAX_IMPORT_DEPTH: usize = 32;
    const MAX_PATH_BYTES: usize = 1024;

    /// Inserts a UTF-8 module at a normalized, slash-separated `.nx` name.
    /// A duplicate may not silently replace the first snapshot member.
    pub fn insert(&mut self, path: &str, source: String) -> Result<(), CompileError> {
        let path = member_path(path)?;
        let error = |message| {
            CompileError::new(file_level_span(), message).with_file(path.display().to_string())
        };
        if self.sources.contains_key(&path) {
            return Err(error("duplicate portable signing source member"));
        }
        if self.sources.len() >= Self::MAX_FILES {
            return Err(error("portable signing source graph exceeds 128 files"));
        }
        if source.len() > Self::MAX_FILE_BYTES {
            return Err(error("portable signing source member exceeds 16 MiB"));
        }
        if source.len() > Self::MAX_TOTAL_BYTES - self.total_bytes {
            return Err(error("portable signing source graph exceeds 64 MiB"));
        }
        self.total_bytes += source.len();
        self.sources.insert(path, source);
        Ok(())
    }

    /// Type-checks the declared entry and its relative imports using portable
    /// semantics. The returned module is not a bytecode or signing verdict.
    pub fn compile(&self, entry: &str) -> Result<crate::Compilation, CompileError> {
        let entry = member_path(entry)?;
        let mut compiler = IncrementalProjectCompiler::default();
        let mut context = ProjectLoadContext {
            active: HashSet::new(),
            loaded_paths: HashSet::new(),
            loaded: LoadedProject::default(),
            use_watch: false,
            plugin_roots: &HashMap::new(),
            source_overrides: &HashMap::new(),
            signing_sources: Some(self),
            signing_imports: 0,
            compiler: &mut compiler,
        };
        load_file(&entry, true, None, &mut context)?;
        let app = context.loaded.into_app(&entry)?;
        validate_portable_project_platforms(&app, &entry)?;
        let entry_name = entry.display().to_string();
        let (module, mut warnings, tests) =
            semantic::lower_with_portable_async_roots(app, Target::All, None)
                .map_err(|error| error.with_file(entry_name.clone()))?;
        for warning in &mut warnings {
            if warning.file.is_none() {
                warning.file = Some(entry_name.clone());
            }
        }
        Ok(crate::Compilation {
            module,
            warnings,
            optimization_report: None,
            plugins: Vec::new(),
            tests,
        })
    }

    pub(super) fn source(
        &self,
        path: &Path,
        import_site: Option<(&str, Span)>,
        depth: usize,
    ) -> Result<&str, CompileError> {
        let (file, span) = import_site
            .map(|(file, span)| (file.to_owned(), span))
            .unwrap_or_else(|| (path.display().to_string(), file_level_span()));
        if depth > Self::MAX_IMPORT_DEPTH {
            return Err(CompileError::new(
                span,
                "portable signing source graph exceeds 32 levels of imports",
            )
            .with_file(file));
        }
        self.sources.get(path).map(String::as_str).ok_or_else(|| {
            CompileError::new(
                span,
                format!(
                    "portable signing source member `{}` is not in the supplied snapshot",
                    path.display()
                ),
            )
            .with_file(file)
        })
    }
}

fn member_path(path: &str) -> Result<PathBuf, CompileError> {
    let normalized = normalized_nexa_path("", path)
        .and_then(|normalized| {
            if normalized == path {
                Ok(normalized)
            } else {
                Err("portable signing source member paths must already be normalized")
            }
        })
        .map_err(|message| CompileError::new(file_level_span(), message).with_file(path))?;
    Ok(PathBuf::from(normalized))
}

pub(super) fn resolve_import(
    importing_file: &str,
    import: &ImportDecl,
) -> Result<PathBuf, CompileError> {
    let parent = importing_file
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent);
    normalized_nexa_path(parent, &import.path)
        .map(PathBuf::from)
        .map_err(|message| CompileError::new(import.span, message).with_file(importing_file))
}

fn normalized_nexa_path(parent: &str, path: &str) -> Result<String, &'static str> {
    if path.len() > PortableSigningSources::MAX_PATH_BYTES
        || path.starts_with('/')
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
    {
        return Err("portable signing sources require bounded relative slash-separated paths");
    }
    let mut parts = parent
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for part in path.split('/') {
        match part {
            "" => return Err("portable signing source paths cannot contain empty segments"),
            "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err("portable signing source import escapes the snapshot root");
                }
            }
            name => parts.push(name),
        }
    }
    if !parts.last().is_some_and(|last| {
        last.strip_suffix(".nx")
            .is_some_and(|stem| !stem.is_empty())
    }) {
        return Err("portable signing source paths must name a .nx module");
    }
    let normalized = parts.join("/");
    if normalized.len() > PortableSigningSources::MAX_PATH_BYTES {
        return Err("portable signing source path exceeds 1024 bytes");
    }
    Ok(normalized)
}

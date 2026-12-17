use std::{
    collections::{HashMap, HashSet},
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use nexa_diagnostics::{CompileError, Span};
use nexa_plugin_compiler_api::{
    ANALYZER_PROTOCOL_VERSION, AnalysisRequest, AnalyzerProcess, SourceFile as AnalyzerSourceFile,
    TargetConfiguration,
};
use nexa_plugin_idl::{
    manifest::parse_file as parse_plugin_manifest, parse_file as parse_plugin_idl,
};
use nexa_syntax::ast::{self, App, ClassDecl, ComponentDecl, ImportDecl, PluginDecl, StructDecl};

use crate::{Target, semantic};

#[path = "signing_sources.rs"]
mod signing_sources;
pub use signing_sources::PortableSigningSources;

pub fn compile_file(path: impl AsRef<Path>) -> Result<nexa_ir::Module, CompileError> {
    Ok(compile_file_with_warnings(path)?.module)
}

pub fn compile_file_with_warnings(
    path: impl AsRef<Path>,
) -> Result<crate::Compilation, CompileError> {
    compile_file_with_target(path, Target::All)
}

pub fn compile_file_for_target(
    path: impl AsRef<Path>,
    target: Target,
) -> Result<nexa_ir::Module, CompileError> {
    Ok(compile_file_with_warnings_for_target(path, target)?.module)
}

pub fn compile_file_with_warnings_for_target(
    path: impl AsRef<Path>,
    target: Target,
) -> Result<crate::Compilation, CompileError> {
    compile_file_with_warnings_for_targets(path, &[target])
        .map(|mut compilations| compilations.remove(0))
}

/// Loads a source project once and lowers it for each requested native target.
///
/// `generate --target all` uses this path so imported files are canonicalized,
/// read, lexed, and parsed once instead of once per backend. Semantic lowering
/// still runs independently for each target because compile-time platform
/// blocks and target-specific diagnostics must remain isolated.
pub fn compile_file_with_warnings_for_targets(
    path: impl AsRef<Path>,
    targets: &[Target],
) -> Result<Vec<crate::Compilation>, CompileError> {
    compile_file_with_warnings_for_targets_and_plugin_roots(path, targets, &HashMap::new())
}

/// Loads and compiles a project while resolving plugin package IDs to local
/// package roots supplied by the CLI dependency resolver.
pub fn compile_file_with_warnings_for_targets_and_plugin_roots(
    path: impl AsRef<Path>,
    targets: &[Target],
    plugin_roots: &HashMap<String, PathBuf>,
) -> Result<Vec<crate::Compilation>, CompileError> {
    IncrementalProjectCompiler::default().compile_file_with_warnings_for_targets_and_plugin_roots(
        path,
        targets,
        plugin_roots,
    )
}

/// Type-check an on-disk project for one shared portable baseline, resolving
/// relative imports, local plugin contracts, and the project's icon registry.
/// This retains declared async entry points like the bare portable compiler;
/// it does not lower bytecode or bind packaged resource bytes. External plugin
/// analyzers are not run; the target-specific host build owns their diagnostics.
pub fn compile_portable_project_with_plugin_roots(
    path: impl AsRef<Path>,
    plugin_roots: &HashMap<String, PathBuf>,
) -> Result<crate::Compilation, CompileError> {
    let path = path.as_ref();
    let mut output = IncrementalProjectCompiler::default()
        .compile_file_with_warnings_for_targets_and_plugin_roots_in_mode(
            path,
            &[Target::All],
            plugin_roots,
            ProjectCompileMode::Portable,
            &HashMap::new(),
        )?;
    output.pop().ok_or_else(|| {
        CompileError::new(
            file_level_span(),
            "portable project produced no typed module",
        )
        .with_file(path.display().to_string())
    })
}

/// Compiles a project and returns an optimizer report when the IR is lowered
/// for each requested target. Ordinary compilation does not collect this data.
pub fn compile_file_with_optimization_report_for_targets_and_plugin_roots(
    path: impl AsRef<Path>,
    targets: &[Target],
    plugin_roots: &HashMap<String, PathBuf>,
) -> Result<Vec<crate::Compilation>, CompileError> {
    IncrementalProjectCompiler::default()
        .compile_file_with_optimization_report_for_targets_and_plugin_roots(
            path,
            targets,
            plugin_roots,
        )
}

/// Compiles source for the hot-reload interpreter. This accepts nullable
/// generic plugin reads because DevRuntime carries decode validity separately
/// from nullable values in its plugin codec results.
pub fn compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
    path: impl AsRef<Path>,
    targets: &[Target],
    plugin_roots: &HashMap<String, PathBuf>,
) -> Result<Vec<crate::Compilation>, CompileError> {
    IncrementalProjectCompiler::default()
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            path,
            targets,
            plugin_roots,
        )
}

#[derive(Clone)]
struct PluginWarning {
    target: Option<String>,
    warning: nexa_diagnostics::CompileWarning,
}

#[derive(Clone, Default)]
struct PluginAnalysis {
    warnings: Vec<PluginWarning>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectCompileMode {
    Native,
    NativeWithReport,
    DevRuntime,
    Portable,
}

/// Reuses parsed source files across builds in a long-lived development
/// session. Semantic analysis still runs for the assembled project so changes
/// to shared declarations are checked against every dependent declaration.
#[derive(Default)]
pub struct IncrementalProjectCompiler {
    parsed_sources: HashMap<PathBuf, CachedProgram>,
    forced_source_reads: HashSet<PathBuf>,
    native_watch_root: Option<PathBuf>,
    dev_icon_registry: Option<std::sync::Arc<nexa_icon_font::IconRegistry>>,
    analyzers: HashMap<String, AnalyzerProcess>,
    dev_function_caches: Mutex<HashMap<Target, semantic::DevFunctionLoweringCache>>,
    last_dev_change_hints: Mutex<HashMap<Target, crate::DevChangeHint>>,
    last_stats: ProjectCompileStats,
    canonical_paths: HashMap<PathBuf, PathBuf>,
    cached_plugin_analysis: Option<PluginAnalysis>,
    modified_paths: HashSet<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProjectCompileStats {
    pub parsed_source_files: usize,
    pub reused_source_files: usize,
    pub reused_program_environments: usize,
    pub reused_functions: usize,
    pub lowered_functions: usize,
    pub reused_screens: usize,
    pub lowered_screens: usize,
}

struct CachedProgram {
    source: Arc<str>,
    program: nexa_syntax::ast::Program,
    mtime: Option<std::time::SystemTime>,
    file_size: u64,
}

/// A source-backed declaration slice. Cloning a snippet is constant time, and
/// equality is constant time for ASTs retained from the same parsed file.
#[derive(Clone, Debug)]
pub(crate) struct SourceSnippet {
    source: Arc<str>,
    range: Range<usize>,
}

impl SourceSnippet {
    fn new(source: Arc<str>, range: Range<usize>) -> Option<Self> {
        source.get(range.clone())?;
        Some(Self { source, range })
    }

    pub(crate) fn owned(source: String) -> Self {
        let source: Arc<str> = Arc::from(source);
        let range = 0..source.len();
        Self { source, range }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.source[self.range.clone()]
    }
}

impl PartialEq for SourceSnippet {
    fn eq(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.source, &other.source) && self.range == other.range)
            || self.as_str() == other.as_str()
    }
}

impl Eq for SourceSnippet {}

#[cfg(test)]
mod source_snippet_tests {
    use super::SourceSnippet;
    use std::sync::Arc;

    #[test]
    fn clones_share_source_and_distinct_snapshots_compare_by_text() {
        let source: Arc<str> = Arc::from("component Card() { Text(\"Card\") }");
        let original =
            SourceSnippet::new(Arc::clone(&source), 0..source.len()).expect("valid source range");
        let clone = original.clone();
        let same_text = SourceSnippet::new(Arc::from(original.as_str()), 0..source.len())
            .expect("valid copied source range");
        let changed = SourceSnippet::owned("component Card() { Text(\"Changed\") }".to_owned());

        assert!(Arc::ptr_eq(&original.source, &clone.source));
        assert_eq!(original, clone);
        assert_eq!(original, same_text);
        assert_ne!(original, changed);
    }
}

fn function_source_snippets(
    functions: &[nexa_syntax::ast::FunctionDecl],
    parsed_sources: &HashMap<PathBuf, CachedProgram>,
) -> HashMap<String, SourceSnippet> {
    functions
        .iter()
        .filter_map(|function| {
            let source_file = function.source_file.as_deref()?;
            let source = parsed_sources.get(Path::new(source_file))?;
            let snippet = SourceSnippet::new(
                Arc::clone(&source.source),
                function.span.start..function.span.end,
            )?;
            Some((function.name.clone(), snippet))
        })
        .collect()
}

fn screen_source_snippets(
    screens: &[nexa_syntax::ast::ScreenDecl],
    parsed_sources: &HashMap<PathBuf, CachedProgram>,
) -> HashMap<String, SourceSnippet> {
    screens
        .iter()
        .filter_map(|screen| {
            let source_file = screen.source_file.as_deref()?;
            let source = parsed_sources.get(Path::new(source_file))?;
            let snippet = SourceSnippet::new(
                Arc::clone(&source.source),
                screen.span.start..screen.span.end,
            )?;
            Some((screen.name.clone(), snippet))
        })
        .collect()
}

fn component_source_snippets(
    components: &[nexa_syntax::ast::ComponentDecl],
    parsed_sources: &HashMap<PathBuf, CachedProgram>,
) -> HashMap<String, SourceSnippet> {
    components
        .iter()
        .filter_map(|component| {
            let source_file = component.source_file.as_deref()?;
            let source = parsed_sources.get(Path::new(source_file))?;
            let snippet = SourceSnippet::new(
                Arc::clone(&source.source),
                component.span.start..component.span.end,
            )?;
            Some((component.name.clone(), snippet))
        })
        .collect()
}

impl IncrementalProjectCompiler {
    /// Reuse known sources under a recursively watched root until notified
    /// that they changed. The caller must start watching before the initial
    /// compile and invalidate all cached sources on an event overflow.
    pub fn use_native_source_watcher(&mut self, root: &Path) -> Result<(), String> {
        let root = fs::canonicalize(root).map_err(|error| {
            format!(
                "cannot resolve watched source root {}: {error}",
                root.display()
            )
        })?;
        self.mark_all_sources_changed();
        self.native_watch_root = Some(root);
        Ok(())
    }

    /// The CLI calls this when a watched icon input or native host input changes.
    pub fn invalidate_dev_icon_registry(&mut self) {
        self.dev_icon_registry = None;
    }

    /// Marks a file reported by the native watcher as changed. Its source is
    /// read on the next compile even when the filesystem timestamp and size
    /// still match the cached metadata.
    pub fn mark_source_changed(&mut self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        let cached_path = self.canonical_paths.remove(path);
        let canonical = fs::canonicalize(path)
            .ok()
            .or_else(|| cached_path.clone())
            .unwrap_or_else(|| path.to_owned());
        if let Some(previous) = cached_path {
            self.forced_source_reads.insert(previous);
        }
        self.forced_source_reads.insert(canonical);
    }

    /// Marks every currently cached source for the next explicit full reload.
    pub fn mark_all_sources_changed(&mut self) {
        self.forced_source_reads
            .extend(self.parsed_sources.keys().cloned());
        self.canonical_paths.clear();
        self.dev_icon_registry = None;
    }

    /// Counts source files freshly parsed and reused by the last compilation
    /// attempt. Counts reset for every compile call.
    pub fn last_compile_stats(&self) -> ProjectCompileStats {
        self.last_stats
    }

    /// Returns compiler-proven unchanged Dev IR declaration indices from the
    /// most recent DevRuntime compile for a concrete target.
    pub fn last_dev_change_hint(&self, target: Target) -> Option<crate::DevChangeHint> {
        self.last_dev_change_hints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&target)
            .cloned()
    }

    /// Incrementally loads and compiles a Nexa source graph for the requested
    /// native targets, reusing parsed ASTs whose source text is unchanged.
    pub fn compile_file_with_warnings_for_targets_and_plugin_roots(
        &mut self,
        path: impl AsRef<Path>,
        targets: &[Target],
        plugin_roots: &HashMap<String, PathBuf>,
    ) -> Result<Vec<crate::Compilation>, CompileError> {
        self.compile_file_with_warnings_for_targets_and_plugin_roots_in_mode(
            path,
            targets,
            plugin_roots,
            ProjectCompileMode::Native,
            &HashMap::new(),
        )
    }

    pub fn compile_file_with_optimization_report_for_targets_and_plugin_roots(
        &mut self,
        path: impl AsRef<Path>,
        targets: &[Target],
        plugin_roots: &HashMap<String, PathBuf>,
    ) -> Result<Vec<crate::Compilation>, CompileError> {
        self.compile_file_with_warnings_for_targets_and_plugin_roots_in_mode(
            path,
            targets,
            plugin_roots,
            ProjectCompileMode::NativeWithReport,
            &HashMap::new(),
        )
    }

    /// Compiles an on-disk project while substituting in-memory source text for
    /// any canonical source paths in `source_overrides`. Language servers use
    /// this to analyze open, unsaved buffers together with their import graph.
    pub fn compile_file_with_warnings_for_targets_and_plugin_roots_with_overrides(
        &mut self,
        path: impl AsRef<Path>,
        targets: &[Target],
        plugin_roots: &HashMap<String, PathBuf>,
        source_overrides: &HashMap<PathBuf, String>,
    ) -> Result<Vec<crate::Compilation>, CompileError> {
        self.compile_file_with_warnings_for_targets_and_plugin_roots_in_mode(
            path,
            targets,
            plugin_roots,
            ProjectCompileMode::Native,
            source_overrides,
        )
    }

    /// Compiles source for hot reload, enabling type shapes interpreted by
    /// DevRuntime that AOT Kotlin cannot represent without additional runtime
    /// wrappers.
    pub fn compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
        &mut self,
        path: impl AsRef<Path>,
        targets: &[Target],
        plugin_roots: &HashMap<String, PathBuf>,
    ) -> Result<Vec<crate::Compilation>, CompileError> {
        self.compile_file_with_warnings_for_targets_and_plugin_roots_in_mode(
            path,
            targets,
            plugin_roots,
            ProjectCompileMode::DevRuntime,
            &HashMap::new(),
        )
    }

    fn compile_file_with_warnings_for_targets_and_plugin_roots_in_mode(
        &mut self,
        path: impl AsRef<Path>,
        targets: &[Target],
        plugin_roots: &HashMap<String, PathBuf>,
        mode: ProjectCompileMode,
        source_overrides: &HashMap<PathBuf, String>,
    ) -> Result<Vec<crate::Compilation>, CompileError> {
        let dev_runtime = mode == ProjectCompileMode::DevRuntime;
        let t_mode_start = Instant::now();
        self.last_stats = ProjectCompileStats::default();
        self.modified_paths.clear();
        self.last_dev_change_hints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        let entry_path = path.as_ref();
        let use_watch = dev_runtime && self.native_watch_root.is_some();
        if !use_watch {
            self.mark_source_changed(entry_path);
        }
        let project_load_started = Instant::now();
        let custom_icons = if use_watch {
            match &self.dev_icon_registry {
                Some(registry) => std::sync::Arc::clone(registry),
                None => {
                    let registry = std::sync::Arc::new(project_icon_registry(entry_path)?);
                    self.dev_icon_registry = Some(std::sync::Arc::clone(&registry));
                    registry
                }
            }
        } else {
            std::sync::Arc::new(project_icon_registry(entry_path)?)
        };
        let mut context = ProjectLoadContext {
            active: HashSet::new(),
            loaded_paths: HashSet::new(),
            loaded: LoadedProject::default(),
            use_watch,
            plugin_roots,
            source_overrides,
            signing_sources: None,
            signing_imports: 0,
            compiler: self,
        };
        load_file(entry_path, true, None, &mut context)?;
        let ProjectLoadContext {
            loaded,
            loaded_paths,
            ..
        } = context;
        self.parsed_sources
            .retain(|path, _| loaded_paths.contains(path));
        self.forced_source_reads
            .retain(|path| loaded_paths.contains(path));

        let t_after_load = Instant::now();
        let app = loaded.into_app(entry_path)?;
        if mode == ProjectCompileMode::Portable {
            validate_portable_project_platforms(&app, entry_path)?;
        }
        let t_after_assemble = Instant::now();
        let function_sources = function_source_snippets(&app.functions, &self.parsed_sources);
        let screen_sources = screen_source_snippets(&app.screens, &self.parsed_sources);
        let component_sources = component_source_snippets(&app.components, &self.parsed_sources);
        // `App::span` points at the app's name token, not its complete body.
        // Use the source snapshot as the Dev body-cache key so body edits
        // cannot accidentally reuse the previous lowered tree.
        let app_source = app.source_file.as_deref().and_then(|source_file| {
            let source = self.parsed_sources.get(Path::new(source_file))?;
            Some(source.source.clone())
        });
        let t_after_snippets = Instant::now();
        let project_load_elapsed = project_load_started.elapsed();
        // The portable baseline is built alongside the native host targets.
        // Parse and type-check the same plugin contracts, but do not launch
        // external analyzer processes a second time for the shared target.
        let plugin_analysis = if mode != ProjectCompileMode::Portable
            && app
                .plugins
                .iter()
                .any(|plugin| !plugin.compiler_analyzer.is_empty())
        {
            let can_reuse = dev_runtime
                && self.cached_plugin_analysis.is_some()
                && self.modified_paths.iter().all(|path| {
                    if let Some(cached) = self.parsed_sources.get(path) {
                        if !cached.program.plugins.is_empty() {
                            return false;
                        }
                        for plugin in &app.plugins {
                            if !plugin.compiler_analyzer.is_empty()
                                && cached.source.contains(&plugin.namespace)
                            {
                                return false;
                            }
                        }
                        true
                    } else {
                        false
                    }
                });

            if can_reuse {
                self.cached_plugin_analysis.clone().unwrap()
            } else {
                let (ios_minimum, android_min_sdk) = project_target_minimums(entry_path)?;
                let analysis = self.run_plugin_analyzers(
                    &app.plugins,
                    entry_path,
                    targets,
                    &ios_minimum,
                    android_min_sdk,
                    &loaded_paths,
                )?;
                if dev_runtime {
                    self.cached_plugin_analysis = Some(analysis.clone());
                }
                analysis
            }
        } else {
            PluginAnalysis {
                warnings: Vec::new(),
            }
        };
        let t_after_plugins = Instant::now();
        let semantic_cache_stats = std::sync::Mutex::new(ProjectCompileStats::default());
        let lower_target = |target: Target, mut target_app: App| {
            let semantic_started = Instant::now();
            target_app.tests.retain(|test| {
                !test.source_file.as_deref().is_some_and(|source_file| {
                    let source_file = Path::new(source_file);
                    plugin_roots
                        .values()
                        .any(|plugin_root| source_file.starts_with(plugin_root))
                })
            });
            let plugins = target_app.plugins.clone();
            let lowered = if mode == ProjectCompileMode::Portable {
                semantic::lower_with_portable_async_roots(target_app, target, Some(&custom_icons))
                    .map(|(module, warnings, tests)| (module, warnings, tests, None))
            } else if mode == ProjectCompileMode::NativeWithReport {
                semantic::lower_with_project_targets_and_optimization_report(
                    target_app,
                    target,
                    dev_runtime,
                    &custom_icons,
                )
                .map(|(module, warnings, tests, report)| (module, warnings, tests, Some(report)))
            } else if dev_runtime {
                let mut cache = self
                    .dev_function_caches
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&target)
                    .unwrap_or_default();
                let lowered = semantic::lower_with_project_targets_and_dev_cache(
                    target_app,
                    target,
                    &custom_icons,
                    &mut cache,
                    &function_sources,
                    &screen_sources,
                    &component_sources,
                    app_source.as_deref(),
                );
                let cache_stats = cache.last_stats();
                let mut totals = semantic_cache_stats
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                totals.reused_program_environments += cache_stats.reused_program_environments;
                totals.reused_functions += cache_stats.reused_functions;
                totals.lowered_functions += cache_stats.lowered_functions;
                totals.reused_screens += cache_stats.reused_screens;
                totals.lowered_screens += cache_stats.lowered_screens;
                if let Ok((module, _, _)) = &lowered {
                    self.last_dev_change_hints
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(target, cache.change_hint(module));
                }
                self.dev_function_caches
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(target, cache);
                lowered.map(|(module, warnings, tests)| (module, warnings, tests, None))
            } else {
                semantic::lower_with_project_targets(target_app, target, dev_runtime, &custom_icons)
                    .map(|(module, warnings, tests)| (module, warnings, tests, None))
            };
            eprintln!(
                "Nexa semantic lowering {target:?}: {} ms",
                semantic_started.elapsed().as_millis()
            );
            let (module, mut warnings, tests, optimization_report) =
                lowered.map_err(|error| error.with_file(entry_path.display().to_string()))?;
            warnings.extend(
                plugin_analysis
                    .warnings
                    .iter()
                    .filter(|warning| {
                        warning.target.as_deref().is_none_or(|warning_target| {
                            target == Target::All || warning_target == target.as_str()
                        })
                    })
                    .map(|warning| warning.warning.clone()),
            );
            for warning in &mut warnings {
                if warning.file.is_none() {
                    warning.file = Some(entry_path.display().to_string());
                }
            }
            Ok(crate::Compilation {
                module,
                warnings,
                optimization_report,
                plugins,
                tests,
            })
        };

        eprintln!(
            "Nexa project source graph load: {} ms",
            project_load_elapsed.as_millis()
        );

        eprintln!(
            "Nexa project detail timings: load_file {} ms, assemble {} ms, snippets {} ms, plugins {} ms",
            t_after_load.duration_since(t_mode_start).as_millis(),
            t_after_assemble.duration_since(t_after_load).as_millis(),
            t_after_snippets
                .duration_since(t_after_assemble)
                .as_millis(),
            t_after_plugins.duration_since(t_after_snippets).as_millis(),
        );

        if targets.is_empty() {
            return Ok(Vec::new());
        }
        if let [target] = targets {
            let res = lower_target(*target, app).map(|compilation| vec![compilation]);
            merge_semantic_cache_stats(&mut self.last_stats, &semantic_cache_stats);
            eprintln!(
                "Nexa compile mode total: {} ms",
                t_mode_start.elapsed().as_millis()
            );
            return res;
        }

        let result = std::thread::scope(|scope| {
            const LOWERING_WORKER_STACK_SIZE: usize = 16 * 1024 * 1024;
            let mut handles = Vec::with_capacity(targets.len());
            let mut first_error = None;
            let total_targets = targets.len();
            let mut app_opt = Some(app);
            for (idx, target) in targets.iter().copied().enumerate() {
                let target_app = if idx == total_targets - 1 {
                    app_opt.take().unwrap_or_else(|| unreachable!())
                } else {
                    app_opt.as_ref().unwrap().clone()
                };
                let lower_target = &lower_target;
                let worker = std::thread::Builder::new()
                    .name(format!("nexa-lower-{}", target.as_str()))
                    .stack_size(LOWERING_WORKER_STACK_SIZE)
                    .spawn_scoped(scope, move || lower_target(target, target_app));
                match worker {
                    Ok(handle) => handles.push((target, handle)),
                    Err(error) => {
                        if first_error.is_none() {
                            first_error = Some(
                                CompileError::new(
                                    file_level_span(),
                                    format!(
                                        "could not start the {} semantic lowering worker: {error}",
                                        target.as_str()
                                    ),
                                )
                                .with_file(entry_path.display().to_string()),
                            );
                        }
                    }
                }
            }
            let mut compilations = Vec::with_capacity(handles.len());
            for (target, handle) in handles {
                match handle.join() {
                    Ok(Ok(compilation)) => compilations.push(compilation),
                    Ok(Err(error)) => {
                        if first_error.is_none() {
                            first_error = Some(error);
                        }
                    }
                    Err(_) => {
                        if first_error.is_none() {
                            first_error = Some(
                                CompileError::new(
                                    file_level_span(),
                                    format!("semantic lowering worker for {target:?} panicked"),
                                )
                                .with_file(entry_path.display().to_string()),
                            );
                        }
                    }
                }
            }
            match first_error {
                Some(error) => Err(error),
                None => Ok(compilations),
            }
        });
        merge_semantic_cache_stats(&mut self.last_stats, &semantic_cache_stats);
        result
    }

    fn run_plugin_analyzers(
        &mut self,
        plugins: &[PluginDecl],
        entry_path: &Path,
        targets: &[Target],
        ios_minimum: &str,
        android_min_sdk: u32,
        loaded_paths: &HashSet<PathBuf>,
    ) -> Result<PluginAnalysis, CompileError> {
        if !plugins
            .iter()
            .any(|plugin| !plugin.compiler_analyzer.is_empty())
        {
            return Ok(PluginAnalysis {
                warnings: Vec::new(),
            });
        }
        let target_configurations =
            analyzer_target_configurations(targets, ios_minimum, android_min_sdk);
        let mut warnings = Vec::new();
        for plugin in plugins
            .iter()
            .filter(|plugin| !plugin.compiler_analyzer.is_empty())
        {
            let Some(package_id) = plugin.package_id.as_deref() else {
                return Err(CompileError::new(
                    plugin.span,
                    "a compiler analyzer requires a plugin package ID",
                )
                .with_file(entry_path.display().to_string()));
            };
            let Some(package_root) = plugin.package_root.as_deref() else {
                return Err(CompileError::new(
                    plugin.span,
                    "a compiler analyzer requires a resolved plugin package root",
                )
                .with_file(entry_path.display().to_string()));
            };
            let mut source_files = loaded_paths
                .iter()
                .filter_map(|path| {
                    let source = self.parsed_sources.get(path)?;
                    let touches_plugin = source.program.app.is_some()
                        || !source.program.plugins.is_empty()
                        || !source.program.structs.is_empty()
                        || !source.program.enums.is_empty()
                        || source.source.contains(&plugin.namespace);
                    if touches_plugin {
                        Some(AnalyzerSourceFile {
                            path: path.display().to_string(),
                            contents: source.source.to_string(),
                        })
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            source_files.sort_by(|left, right| left.path.cmp(&right.path));
            let request = AnalysisRequest::new(
                package_id,
                &plugin.namespace,
                package_root,
                entry_path.display().to_string(),
                target_configurations.clone(),
                source_files,
            );
            let process_key = format!(
                "{package_id}:{package_root}:{}",
                plugin.compiler_analyzer.join("\0")
            );
            if !self.analyzers.contains_key(&process_key) {
                let process =
                    AnalyzerProcess::spawn(&plugin.compiler_analyzer, Path::new(package_root))
                        .map_err(|message| {
                            CompileError::new(plugin.span, message)
                                .with_file(entry_path.display().to_string())
                        })?;
                self.analyzers.insert(process_key.clone(), process);
            }
            let response = self
                .analyzers
                .get_mut(&process_key)
                .map(|process| process.analyze(&request))
                .ok_or_else(|| {
                    CompileError::new(plugin.span, "plugin analyzer process was not retained")
                        .with_file(entry_path.display().to_string())
                })?;
            let response = match response {
                Ok(response) => response,
                Err(message) => {
                    self.analyzers.remove(&process_key);
                    return Err(CompileError::new(plugin.span, message)
                        .with_file(entry_path.display().to_string()));
                }
            };
            if response.protocol_version != ANALYZER_PROTOCOL_VERSION {
                return Err(CompileError::new(
                    plugin.span,
                    format!(
                        "plugin analyzer protocol mismatch: Nexa supports {}, analyzer returned {}",
                        ANALYZER_PROTOCOL_VERSION, response.protocol_version
                    ),
                )
                .with_file(entry_path.display().to_string()));
            }
            for diagnostic in response.diagnostics {
                if diagnostic
                    .target
                    .as_deref()
                    .is_some_and(|diagnostic_target| {
                        !target_configurations
                            .iter()
                            .any(|target| target.target == diagnostic_target)
                    })
                {
                    continue;
                }
                let span = Span {
                    start: diagnostic.start,
                    end: diagnostic.end,
                    line: diagnostic.line,
                    column: diagnostic.column,
                };
                let file = Some(diagnostic.file);
                match diagnostic.severity {
                    nexa_plugin_compiler_api::DiagnosticSeverity::Error => {
                        return Err(CompileError {
                            span,
                            message: diagnostic.message,
                            file,
                        });
                    }
                    nexa_plugin_compiler_api::DiagnosticSeverity::Warning => {
                        warnings.push(PluginWarning {
                            target: diagnostic.target,
                            warning: nexa_diagnostics::CompileWarning {
                                code: nexa_diagnostics::WarningCode::PLUGIN_ANALYZER,
                                span,
                                message: diagnostic.message,
                                file,
                            },
                        });
                    }
                }
            }
        }
        Ok(PluginAnalysis { warnings })
    }

    fn parse_source(
        &mut self,
        path: &Path,
        source: String,
        mtime: Option<std::time::SystemTime>,
        file_size: u64,
    ) -> Result<nexa_syntax::ast::Program, CompileError> {
        if let Some(cached) = self.parsed_sources.get_mut(path)
            && cached.source.as_ref() == source.as_str()
        {
            cached.mtime = mtime;
            cached.file_size = file_size;
            self.forced_source_reads.remove(path);
            self.last_stats.reused_source_files += 1;
            return Ok(cached.program.clone());
        }
        let program = nexa_syntax::parse_program(&source)
            .map_err(|error| error.with_file(path.display().to_string()))?;
        self.forced_source_reads.remove(path);
        self.last_stats.parsed_source_files += 1;
        self.modified_paths.insert(path.to_owned());
        self.parsed_sources.insert(
            path.to_owned(),
            CachedProgram {
                source: Arc::from(source),
                program: program.clone(),
                mtime,
                file_size,
            },
        );
        Ok(program)
    }
}

fn merge_semantic_cache_stats(
    total: &mut ProjectCompileStats,
    semantic: &std::sync::Mutex<ProjectCompileStats>,
) {
    let semantic = semantic
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    total.reused_program_environments += semantic.reused_program_environments;
    total.reused_functions += semantic.reused_functions;
    total.lowered_functions += semantic.lowered_functions;
    total.reused_screens += semantic.reused_screens;
    total.lowered_screens += semantic.lowered_screens;
}

impl Target {
    fn as_str(self) -> &'static str {
        match self {
            Self::Swift => "swift",
            Self::Kotlin => "kotlin",
            Self::All => "all",
        }
    }
}

fn analyzer_target_configurations(
    targets: &[Target],
    ios_minimum: &str,
    android_min_sdk: u32,
) -> Vec<TargetConfiguration> {
    let mut configurations = Vec::with_capacity(2);
    for target in targets {
        match target {
            Target::Swift => configurations.push(TargetConfiguration {
                target: "swift".to_owned(),
                ios_minimum_version: Some(ios_minimum.to_owned()),
                android_min_sdk: None,
            }),
            Target::Kotlin => configurations.push(TargetConfiguration {
                target: "kotlin".to_owned(),
                ios_minimum_version: None,
                android_min_sdk: Some(android_min_sdk),
            }),
            Target::All => {
                configurations.push(TargetConfiguration {
                    target: "swift".to_owned(),
                    ios_minimum_version: Some(ios_minimum.to_owned()),
                    android_min_sdk: None,
                });
                configurations.push(TargetConfiguration {
                    target: "kotlin".to_owned(),
                    ios_minimum_version: None,
                    android_min_sdk: Some(android_min_sdk),
                });
            }
        }
    }
    configurations.sort_by(|left, right| left.target.cmp(&right.target));
    configurations.dedup_by(|left, right| left.target == right.target);
    configurations
}

fn validate_portable_project_platforms(app: &App, entry: &Path) -> Result<(), CompileError> {
    let bodies = std::iter::once((app.body.as_slice(), app.source_file.as_deref()))
        .chain(
            app.components
                .iter()
                .map(|item| (item.body.as_slice(), item.source_file.as_deref())),
        )
        .chain(
            app.screens
                .iter()
                .map(|item| (item.body.as_slice(), item.source_file.as_deref())),
        )
        .chain(
            app.widgets
                .iter()
                .map(|item| (item.body.as_slice(), item.source_file.as_deref())),
        );
    for (body, file) in bodies {
        if let Some(span) = platform_block_in(body) {
            // Target::All's normal lowering excludes platform containers.
            // That is not equivalent to either native app's intended UI.
            return Err(CompileError::new(
                span,
                "a shared portable project cannot include platform-specific UI blocks; move separate platform UI into a native build",
            )
            .with_file(file.map(str::to_owned).unwrap_or_else(|| entry.display().to_string())));
        }
    }
    Ok(())
}

fn platform_block_in(nodes: &[ast::Node]) -> Option<Span> {
    nodes.iter().find_map(|node| match node {
        ast::Node::Platform { span, .. } => Some(*span),
        ast::Node::If {
            then_body,
            else_body,
            ..
        } => platform_block_in(then_body)
            .or_else(|| else_body.as_deref().and_then(platform_block_in)),
        ast::Node::When {
            cases, else_body, ..
        } => cases
            .iter()
            .find_map(|case| platform_block_in(&case.body))
            .or_else(|| platform_block_in(else_body)),
        ast::Node::ComponentCall { children, .. }
        | ast::Node::NativeComponentCall { children, .. } => {
            children.as_deref().and_then(platform_block_in)
        }
        ast::Node::ComponentInvocation(invocation) => {
            let body = match &invocation.children {
                ast::ChildBody::None | ast::ChildBody::Actions(_) => None,
                ast::ChildBody::Nodes(children) => platform_block_in(children),
                ast::ChildBody::Tabs(tabs) => {
                    tabs.iter().find_map(|tab| platform_block_in(&tab.children))
                }
                ast::ChildBody::AppBottomBar { tabs, custom_bar } => tabs
                    .iter()
                    .find_map(|tab| platform_block_in(&tab.children))
                    .or_else(|| custom_bar.as_deref().and_then(platform_block_in)),
                ast::ChildBody::SplitPanes { sidebar, detail } => {
                    platform_block_in(sidebar).or_else(|| platform_block_in(detail))
                }
                ast::ChildBody::Rows(rows) | ast::ChildBody::ForEachRows(rows) => {
                    platform_block_in(&rows.children)
                }
            };
            body.or_else(|| {
                invocation
                    .modifiers
                    .iter()
                    .find_map(|modifier| match &modifier.body {
                        ast::ModifierBody::Nodes(nodes)
                        | ast::ModifierBody::BoundNodes { nodes, .. } => platform_block_in(nodes),
                        ast::ModifierBody::None
                        | ast::ModifierBody::Actions(_)
                        | ast::ModifierBody::EventActions { .. } => None,
                    })
            })
        }
    })
}

fn compile_file_with_target(
    path: impl AsRef<Path>,
    target: Target,
) -> Result<crate::Compilation, CompileError> {
    compile_file_with_warnings_for_targets(path, &[target])
        .map(|mut compilations| compilations.remove(0))
}

fn project_target_minimums(entry_path: &Path) -> Result<(String, u32), CompileError> {
    let config_path = entry_path
        .ancestors()
        .map(|directory| directory.join("nexa.config.nx"))
        .find(|candidate| candidate.is_file());
    let Some(config_path) = config_path else {
        // These match the project generator's defaults, so direct project
        // compilation and generated builds report the same compatibility floor.
        return Ok(("16.0".to_owned(), 23));
    };
    let source = fs::read_to_string(&config_path).map_err(|error| {
        CompileError::new(
            file_level_span(),
            format!("cannot read project config: {error}"),
        )
        .with_file(config_path.display().to_string())
    })?;
    let config = nexa_syntax::parse_config(&source)
        .map_err(|error| error.with_file(config_path.display().to_string()))?;
    Ok((
        config
            .ios
            .and_then(|ios| ios.min_version)
            .unwrap_or_else(|| "16.0".to_owned()),
        config
            .android
            .and_then(|android| android.min_sdk)
            .unwrap_or(23),
    ))
}

/// Loads and validates project icon aliases once before target-specific
/// semantic lowering. Font files remain ordinary project assets; this table
/// only turns names into statically typed glyphs in the IR.
fn project_icon_registry(entry_path: &Path) -> Result<nexa_icon_font::IconRegistry, CompileError> {
    let config_path = entry_path
        .ancestors()
        .map(|directory| directory.join("nexa.config.nx"))
        .find(|candidate| candidate.is_file());
    let project_root = config_path
        .as_deref()
        .and_then(Path::parent)
        .or_else(|| entry_path.parent())
        .unwrap_or_else(|| Path::new("."));
    let generated_root = project_root.join(".nexa/build/icon-fonts");
    nexa_icon_font::IconRegistry::load(project_root, &generated_root).map_err(|error| {
        CompileError::new(file_level_span(), error).with_file(project_root.display().to_string())
    })
}

#[cfg(test)]
mod icon_registry_tests {
    use super::compile_file;
    use nexa_testkit::TestProject;

    #[test]
    fn project_icon_registry_compiles_svg_sets_for_icon_values() {
        let project = TestProject::new("nexa-project-svg-icons");
        let entry = project.write_app(r#"app BrandIcons {  Icon(Icons.Brand.marker)  }"#);
        let icon_path = project.join("assets/icons/Brand/marker.svg");
        std::fs::create_dir_all(icon_path.parent().expect("icon directory"))
            .expect("create icon directory");
        std::fs::write(
            icon_path,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#,
        )
        .expect("write SVG icon");

        let compilation = compile_file(&entry).expect("compile project icon");
        assert!(matches!(
            compilation.body.first(),
            Some(nexa_ir::Node::FontIcon { .. })
        ));
    }
}

#[cfg(test)]
mod target_config_tests {
    use super::project_target_minimums;
    use nexa_testkit::TestProject;

    #[test]
    fn reads_platform_minimums_from_the_nearest_project_config() {
        let project = TestProject::new("nexa-plugin-platform-minimums");
        let entry = project.write_app("app Demo {  Text(\"ready\")  }\n");
        project.write_config("config { ios { minVersion: \"13.2\" } android { minSdk: 27 } }\n");

        assert_eq!(
            project_target_minimums(&entry).expect("valid project config"),
            ("13.2".to_owned(), 27)
        );
    }

    #[test]
    fn uses_the_same_defaults_as_the_project_generator_when_config_is_absent() {
        let project = TestProject::new("nexa-plugin-default-platform-minimums");
        let entry = project.write_app("app Demo {  Text(\"ready\")  }\n");
        assert_eq!(
            project_target_minimums(&entry).expect("default targets"),
            ("16.0".to_owned(), 23)
        );
    }
}

#[cfg(all(test, unix))]
mod plugin_analyzer_tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::{IncrementalProjectCompiler, compile_portable_project_with_plugin_roots};
    use crate::Target;
    use nexa_testkit::TestProject;

    #[test]
    fn invokes_plugin_analyzers_once_and_routes_targeted_diagnostics() {
        let project = TestProject::new("nexa-plugin-analyzer-project");
        let source = "plugin \"./analyzer\" as Analyzer\napp Demo {\n    state value = 1\n     Text(\"ready\") \n}\n";
        let entry = project.write_app(source);
        let package = project.join("analyzer");
        fs::create_dir_all(&package).expect("plugin package directory");
        fs::write(
            package.join("plugin.config.nx"),
            r#"plugin {
                schema: 2
                id: "dev.example.analyzer"
                version: "1.0.0"
                sources { native: "native.nxid" }
                compiler { analyzer: ["./analyzer.sh"] }
            }"#,
        )
        .expect("plugin manifest");
        fs::write(
            package.join("native.nxid"),
            "native class Marker { init() }\n",
        )
        .expect("plugin contract");
        let analyzer = package.join("analyzer.sh");
        let analyzer_source = "#!/bin/sh\nwhile IFS= read -r _request; do printf '%s\\n' '{\"protocol_version\":1,\"diagnostics\":[{\"severity\":\"warning\",\"message\":\"analyzer warning\",\"file\":\"App.nx\",\"start\":0,\"end\":1,\"line\":1,\"column\":1,\"target\":\"swift\"}]}'; done\n";
        fs::write(&analyzer, analyzer_source).expect("analyzer executable source");
        fs::set_permissions(&analyzer, fs::Permissions::from_mode(0o700))
            .expect("analyzer executable permissions");

        let mut compiler = IncrementalProjectCompiler::default();
        let compiled = compiler
            .compile_file_with_warnings_for_targets_and_plugin_roots(
                &entry,
                &[Target::Swift, Target::Kotlin],
                &std::collections::HashMap::new(),
            )
            .expect("project compiles");
        assert_eq!(compiled.len(), 2);
        assert!(
            compiled[0]
                .warnings
                .iter()
                .any(|warning| warning.message == "analyzer warning")
        );
        assert!(
            !compiled[1]
                .warnings
                .iter()
                .any(|warning| warning.message == "analyzer warning")
        );

        compiler
            .compile_file_with_warnings_for_targets_and_plugin_roots(
                &entry,
                &[Target::Swift],
                &std::collections::HashMap::new(),
            )
            .expect("the retained analyzer accepts a second request");

        fs::remove_file(analyzer).expect("make launching a new analyzer impossible");
        let portable =
            compile_portable_project_with_plugin_roots(&entry, &std::collections::HashMap::new())
                .expect("portable baseline does not launch a second analyzer");
        assert_eq!(
            portable.plugins[0].package_id.as_deref(),
            Some("dev.example.analyzer")
        );
        assert!(
            !portable
                .warnings
                .iter()
                .any(|warning| warning.message == "analyzer warning")
        );

        fs::remove_file(package.join("native.nxid")).expect("remove declared plugin contract");
        let Err(error) =
            compile_portable_project_with_plugin_roots(&entry, &std::collections::HashMap::new())
        else {
            panic!("portable baseline still validates plugin contracts");
        };
        assert!(
            error.message.contains("cannot resolve plugin IDL"),
            "{error}"
        );
    }
}

#[cfg(test)]
mod plugin_host_capability_tests {
    use std::fs;

    use crate::{Target, compile_file_with_warnings_for_targets_and_plugin_roots};
    use nexa_testkit::TestProject;

    #[test]
    fn network_host_capability_is_carried_from_plugin_manifest() {
        let project = TestProject::new("nexa-plugin-network-host-capability");
        let entry = project.write_app(
            "plugin \"./network-plugin\" as NetworkPlugin\napp Demo {  Text(\"ready\")  }\n",
        );
        let package = project.join("network-plugin");
        fs::create_dir_all(&package).expect("plugin package directory");
        fs::write(
            package.join("plugin.config.nx"),
            r#"plugin {
                schema: 2
                id: "dev.example.network-plugin"
                version: "1.0.0"
                hostCapabilities: ["network"]
                sources { native: "native.nxid" }
            }"#,
        )
        .expect("plugin manifest");
        fs::write(
            package.join("native.nxid"),
            "native class Marker { init() }\n",
        )
        .expect("plugin contract");

        let compiled = compile_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[Target::Swift, Target::Kotlin],
            &std::collections::HashMap::new(),
        )
        .expect("project compiles");

        assert_eq!(compiled.len(), 2);
        assert!(compiled[0].plugins[0].requires_network);
        assert!(compiled[1].plugins[0].requires_network);
    }
}

#[derive(Default)]
struct LoadedProject {
    app: Option<App>,
    enums: Vec<nexa_syntax::ast::EnumDecl>,
    components: Vec<ComponentDecl>,
    structs: Vec<StructDecl>,
    classes: Vec<ClassDecl>,
    functions: Vec<nexa_syntax::ast::FunctionDecl>,
    globals: Vec<nexa_syntax::ast::StateDecl>,
    screens: Vec<nexa_syntax::ast::ScreenDecl>,
    widgets: Vec<nexa_syntax::ast::WidgetDecl>,
    tests: Vec<nexa_syntax::ast::TestDecl>,
    plugins: Vec<PluginDecl>,
}

impl LoadedProject {
    fn into_app(self, entry_path: &Path) -> Result<App, CompileError> {
        let mut app = self.app.ok_or_else(|| {
            CompileError::new(
                file_level_span(),
                "entry file is missing an `app` declaration",
            )
            .with_file(entry_path.display().to_string())
        })?;
        app.plugins = self.plugins;
        app.components = self.components;
        app.enums.extend(self.enums);
        app.structs = self.structs;
        app.classes = self.classes;
        app.screens.extend(self.screens);
        app.widgets.extend(self.widgets);
        app.functions.extend(self.functions);
        app.globals.extend(self.globals);
        app.tests = self.tests;
        Ok(app)
    }
}

struct ProjectLoadContext<'a> {
    active: HashSet<PathBuf>,
    loaded_paths: HashSet<PathBuf>,
    loaded: LoadedProject,
    use_watch: bool,
    plugin_roots: &'a HashMap<String, PathBuf>,
    source_overrides: &'a HashMap<PathBuf, String>,
    signing_sources: Option<&'a PortableSigningSources>,
    signing_imports: usize,
    compiler: &'a mut IncrementalProjectCompiler,
}

fn load_file(
    path: &Path,
    is_entry: bool,
    import_site: Option<(&str, Span)>,
    context: &mut ProjectLoadContext<'_>,
) -> Result<(), CompileError> {
    let canonical_path = if context.signing_sources.is_some() {
        // Signing paths are already normalized logical member names, not
        // disk addresses. In particular, do not canonicalize or suggest files.
        path.to_owned()
    } else if let Some(cached) = context.compiler.canonical_paths.get(path) {
        cached.clone()
    } else {
        let canonical = fs::canonicalize(path).map_err(|error| {
            let Some((importing_file, span)) = import_site else {
                return CompileError::new(
                    file_level_span(),
                    format!("cannot resolve source file `{}`: {error}", path.display()),
                )
                .with_file(path.display().to_string());
            };
            let importing_path = Path::new(importing_file);
            let import_base = importing_path.parent().unwrap_or_else(|| Path::new("."));
            let requested_path = path.strip_prefix(import_base).unwrap_or(path);
            let suggestions = source_import_suggestions(path, import_base);
            let hint = if suggestions.is_empty() {
                String::new()
            } else {
                format!("; similar files: {}", suggestions.join(", "))
            };
            CompileError::new(
                span,
                format!(
                    "cannot resolve imported source `{}`: {error}{hint}",
                    requested_path.display()
                ),
            )
            .with_file(importing_file.to_owned())
        })?;
        context
            .compiler
            .canonical_paths
            .insert(path.to_owned(), canonical.clone());
        canonical
    };

    if context.active.contains(&canonical_path) {
        let (span, file) = import_site
            .map(|(file, span)| (span, file.to_owned()))
            .unwrap_or((file_level_span(), canonical_path.display().to_string()));
        return Err(CompileError::new(span, "cyclic source import detected").with_file(file));
    }
    if context.loaded_paths.contains(&canonical_path) {
        return Ok(());
    }

    let mut program = match (
        context.signing_sources,
        context.source_overrides.get(&canonical_path),
    ) {
        (Some(sources), _) => {
            let source = sources.source(&canonical_path, import_site, context.active.len())?;
            context
                .compiler
                .parse_source(&canonical_path, source.to_owned(), None, 0)?
        }
        (None, Some(source)) => {
            context
                .compiler
                .parse_source(&canonical_path, source.clone(), None, 0)?
        }
        (None, None) => {
            let trusted_path = context.use_watch
                && context
                    .compiler
                    .native_watch_root
                    .as_ref()
                    .is_some_and(|root| canonical_path.starts_with(root));
            if !context
                .compiler
                .forced_source_reads
                .contains(&canonical_path)
                && let Some(cached) = context.compiler.parsed_sources.get(&canonical_path)
                && (trusted_path
                    || fs::metadata(&canonical_path).is_ok_and(|metadata| {
                        metadata
                            .modified()
                            .ok()
                            .is_some_and(|mtime| cached.mtime == Some(mtime))
                            && cached.file_size == metadata.len()
                    }))
            {
                context.compiler.last_stats.reused_source_files += 1;
                cached.program.clone()
            } else {
                let metadata = fs::metadata(&canonical_path).ok();
                let mtime = metadata.as_ref().and_then(|m| m.modified().ok());
                let file_size = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
                let source = fs::read_to_string(&canonical_path).map_err(|error| {
                    CompileError::new(
                        file_level_span(),
                        format!("cannot read source file: {error}"),
                    )
                    .with_file(canonical_path.display().to_string())
                })?;
                context
                    .compiler
                    .parse_source(&canonical_path, source, mtime, file_size)?
            }
        }
    };

    if context.signing_sources.is_some()
        && let Some(plugin) = program
            .plugins
            .first()
            .or_else(|| program.app.as_ref().and_then(|app| app.plugins.first()))
    {
        return Err(CompileError::new(
            plugin.span,
            "portable signing source graphs do not support plugin declarations; plugin contracts and analyzers are not loaded",
        )
        .with_file(canonical_path.display().to_string()));
    }

    if !program.plugins.is_empty() {
        for plugin in &mut program.plugins {
            let declared_path = context
                .plugin_roots
                .get(&plugin.path)
                .cloned()
                .unwrap_or_else(|| {
                    canonical_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(&plugin.path)
                });
            let manifest_path = if declared_path.is_dir() {
                Some(declared_path.join("plugin.config.nx"))
            } else {
                None
            };
            let manifest = manifest_path
                .as_ref()
                .map(|path| {
                    parse_plugin_manifest(path).map_err(|error| {
                        CompileError::new(plugin.span, error)
                            .with_file(canonical_path.display().to_string())
                    })
                })
                .transpose()?;
            if let Some(manifest) = manifest.as_ref() {
                plugin.package_id = Some(manifest.id.clone());
                plugin.package_root = fs::canonicalize(&declared_path)
                    .ok()
                    .map(|path| path.display().to_string());
                plugin.compiler_analyzer = manifest
                    .compiler
                    .as_ref()
                    .map(|compiler| compiler.analyzer.clone())
                    .unwrap_or_default();
                plugin.ios_sources =
                    resolve_manifest_sources(&declared_path, &manifest.ios.sources);
                plugin.ios_extension_sources =
                    resolve_manifest_sources(&declared_path, &manifest.ios.extension_sources);
                plugin.ios_objective_cpp_sources =
                    resolve_manifest_sources(&declared_path, &manifest.ios.objective_cpp_sources);
                plugin.android_sources =
                    resolve_manifest_sources(&declared_path, &manifest.android.sources);
                plugin.android_cpp_sources =
                    resolve_manifest_sources(&declared_path, &manifest.android.cpp_sources);
                plugin.android_cpp_cmake = manifest
                    .android
                    .cpp_cmake
                    .as_ref()
                    .map(|path| declared_path.join(path).display().to_string());
                plugin.android_jni_initialize = manifest.android.jni_initialize.clone();
                plugin.ios_app_resources_from = manifest.ios.app_resources_from.clone();
                plugin.android_app_resources_from = manifest.android.app_resources_from.clone();
                plugin.cpp_sources =
                    resolve_manifest_sources(&declared_path, &manifest.cpp.sources);
                plugin.cpp_headers =
                    resolve_manifest_sources(&declared_path, &manifest.cpp.headers);
                plugin.cpp_standard = manifest.cpp.standard;
                plugin.ios_min_version = manifest.ios.min_version.clone();
                plugin.android_min_sdk = manifest.android.min_sdk;
                plugin.ios_frameworks = manifest.ios.frameworks.clone();
                plugin.ios_xcframeworks =
                    resolve_manifest_sources(&declared_path, &manifest.ios.xcframeworks);
                plugin.ios_resources =
                    resolve_manifest_sources(&declared_path, &manifest.ios.resources);
                plugin.ios_privacy_manifest = manifest
                    .ios
                    .privacy_manifest
                    .as_ref()
                    .map(|path| declared_path.join(path).display().to_string());
                plugin.swift_packages = manifest.ios.swift_packages.clone();
                plugin.maven_dependencies = manifest.android.maven_dependencies.clone();
                plugin.android_aars =
                    resolve_manifest_sources(&declared_path, &manifest.android.aars);
                plugin.android_resources =
                    resolve_manifest_sources(&declared_path, &manifest.android.resources);
                plugin.android_proguard_rules =
                    resolve_manifest_sources(&declared_path, &manifest.android.proguard_rules);
                plugin.android_maven_repositories = manifest.android.repositories.clone();
                plugin.ios_usage_descriptions = manifest.ios.usage_descriptions.clone();
                plugin.ios_entitlements = manifest
                    .ios
                    .entitlements
                    .iter()
                    .map(|(key, value)| {
                        let value = match value {
                            nexa_plugin_idl::manifest::EntitlementValue::String(value) => {
                                nexa_syntax::ast::PluginEntitlementValue::String(value.clone())
                            }
                            nexa_plugin_idl::manifest::EntitlementValue::Bool(value) => {
                                nexa_syntax::ast::PluginEntitlementValue::Bool(*value)
                            }
                            nexa_plugin_idl::manifest::EntitlementValue::Strings(values) => {
                                nexa_syntax::ast::PluginEntitlementValue::Strings(values.clone())
                            }
                        };
                        (key.clone(), value)
                    })
                    .collect();
                plugin.ios_linker_flags = manifest.ios.linker_flags.clone();
                plugin.android_permissions = manifest.android.permissions.clone();
                plugin.android_optional_native_libraries =
                    manifest.android.optional_native_libraries.clone();
                plugin.android_application_metadata = manifest.android.application_metadata.clone();
                plugin.ios_application_delegate = manifest.ios.application_delegate.clone();
                plugin.android_firebase_messaging_service =
                    manifest.android.firebase_messaging_service.clone();
                plugin.android_picture_in_picture = manifest.android.picture_in_picture;
                plugin.ios_background_modes = manifest.ios.background_modes.clone();
                plugin.android_media_playback_service =
                    manifest.android.media_playback_service.clone();
                plugin.requires_network = manifest
                    .host_capabilities
                    .contains(&nexa_plugin_idl::manifest::HostCapability::Network);
                plugin.assets_path = manifest
                    .assets
                    .first()
                    .and_then(|asset| asset.strip_suffix("/**"))
                    .map(|asset| declared_path.join(asset).display().to_string());
            }
            let pure_source = manifest
                .as_ref()
                .and_then(|manifest| manifest.nexa.as_ref())
                .map(|source| declared_path.join(source))
                .filter(|source| source.is_file());
            if let Some(source) = pure_source.as_ref() {
                // Pure Nexa plugins are ordinary source modules. Loading them
                // through the existing project graph keeps component/function
                // reachability and diagnostics identical to local imports.
                load_file(
                    source,
                    false,
                    Some((&source.display().to_string(), plugin.span)),
                    context,
                )?;
                if plugin.assets_path.is_none() {
                    plugin.assets_path = source
                        .parent()
                        .map(|parent| parent.join("assets"))
                        .filter(|path| path.is_dir())
                        .map(|path| path.display().to_string());
                }
            }
            if let Some(source) = &pure_source
                && manifest
                    .as_ref()
                    .is_some_and(|manifest| manifest.native.is_none())
            {
                plugin.pure = true;
                plugin.path = source.display().to_string();
                continue;
            }
            let idl_path = if declared_path.is_dir() {
                let manifest = manifest.ok_or_else(|| {
                    CompileError::new(
                        plugin.span,
                        "plugin directory is missing `plugin.config.nx`",
                    )
                    .with_file(canonical_path.display().to_string())
                })?;
                let native = manifest.native.as_ref().ok_or_else(|| {
                    CompileError::new(
                        plugin.span,
                        "plugin package must declare `sources.native` or `sources.nexa`",
                    )
                    .with_file(canonical_path.display().to_string())
                })?;
                declared_path.join(native)
            } else {
                declared_path
            };
            let idl_path = fs::canonicalize(&idl_path).map_err(|error| {
                CompileError::new(
                    plugin.span,
                    format!("cannot resolve plugin IDL `{}`: {error}", plugin.path),
                )
                .with_file(canonical_path.display().to_string())
            })?;
            plugin.idl = Some(parse_plugin_idl(&idl_path).map_err(|error| {
                CompileError::new(plugin.span, error)
                    .with_file(canonical_path.display().to_string())
            })?);
            plugin.path = idl_path.display().to_string();
        }
        for plugin in program.plugins.drain(..) {
            if let Some(previous) = context
                .loaded
                .plugins
                .iter()
                .find(|previous| previous.namespace == plugin.namespace)
            {
                if previous.path != plugin.path {
                    return Err(CompileError::new(
                        plugin.span,
                        format!(
                            "plugin namespace `{}` refers to more than one package",
                            plugin.namespace
                        ),
                    )
                    .with_file(canonical_path.display().to_string()));
                }
                continue;
            }
            context.loaded.plugins.push(plugin);
        }
    }

    context.active.insert(canonical_path.clone());
    for import in &program.imports {
        if context.signing_sources.is_some() {
            if context.signing_imports >= PortableSigningSources::MAX_IMPORTS {
                return Err(CompileError::new(
                    import.span,
                    "portable signing source graph exceeds 4096 import declarations",
                )
                .with_file(canonical_path.display().to_string()));
            }
            context.signing_imports += 1;
        }
        load_import(import, &canonical_path, context)?;
    }

    let source_file = canonical_path.display().to_string();
    context
        .loaded
        .components
        .extend(program.components.into_iter().map(|mut component| {
            component.source_file = Some(source_file.clone());
            component
        }));
    context.loaded.enums.extend(program.enums);
    context
        .loaded
        .structs
        .extend(program.structs.into_iter().map(|mut structure| {
            structure.source_file = Some(source_file.clone());
            structure
        }));
    context
        .loaded
        .classes
        .extend(program.classes.into_iter().map(|mut class| {
            class.source_file = Some(source_file.clone());
            class
        }));
    context
        .loaded
        .functions
        .extend(program.functions.into_iter().map(|mut function| {
            function.source_file = Some(source_file.clone());
            function
        }));
    context
        .loaded
        .globals
        .extend(program.globals.into_iter().map(|mut state| {
            state.source_file = Some(source_file.clone());
            state
        }));
    context
        .loaded
        .screens
        .extend(program.screens.into_iter().map(|mut screen| {
            screen.source_file = Some(source_file.clone());
            screen
        }));
    context
        .loaded
        .widgets
        .extend(program.widgets.into_iter().map(|mut widget| {
            widget.source_file = Some(source_file.clone());
            widget
        }));
    context
        .loaded
        .tests
        .extend(program.tests.into_iter().map(|mut test| {
            test.source_file = Some(source_file.clone());
            test
        }));

    if let Some(mut app) = program.app {
        app.source_file = Some(source_file.clone());
        for state in app.states.iter_mut().chain(app.globals.iter_mut()) {
            state.source_file = Some(source_file.clone());
        }
        for function in &mut app.functions {
            function.source_file = Some(source_file.clone());
        }
        for screen in &mut app.screens {
            screen.source_file = Some(source_file.clone());
            for state in &mut screen.states {
                state.source_file = Some(source_file.clone());
            }
        }
        for component in &mut app.components {
            component.source_file = Some(source_file.clone());
            for state in &mut component.states {
                state.source_file = Some(source_file.clone());
            }
        }
        for widget in &mut app.widgets {
            widget.source_file = Some(source_file.clone());
        }
        if !is_entry {
            return Err(
                CompileError::new(app.span, "an imported file cannot declare an `app`")
                    .with_file(source_file),
            );
        }
        if context.loaded.app.replace(app).is_some() {
            return Err(CompileError::new(
                file_level_span(),
                "a project can only declare one `app` in its entry file",
            )
            .with_file(source_file));
        }
    } else if is_entry {
        return Err(CompileError::new(
            file_level_span(),
            "entry file is missing an `app` declaration",
        )
        .with_file(source_file));
    }

    context.active.remove(&canonical_path);
    context.loaded_paths.insert(canonical_path);
    Ok(())
}

fn resolve_manifest_sources(root: &Path, patterns: &[String]) -> Vec<String> {
    patterns
        .iter()
        .map(|pattern| root.join(pattern).display().to_string())
        .collect()
}

fn file_level_span() -> Span {
    Span {
        line: 1,
        column: 1,
        ..Span::default()
    }
}

fn load_import(
    import: &ImportDecl,
    importing_file: &Path,
    context: &mut ProjectLoadContext<'_>,
) -> Result<(), CompileError> {
    let importing_path = importing_file.display().to_string();
    let imported_path = if context.signing_sources.is_some() {
        signing_sources::resolve_import(&importing_path, import)?
    } else {
        importing_file
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(&import.path)
    };
    load_file(
        &imported_path,
        false,
        Some((&importing_path, import.span)),
        context,
    )
}

/// Suggests nearby `.nx` files only after an import failed to resolve.
/// Looking in the expected import directory keeps the diagnostic path bounded
/// and avoids walking the project tree during successful builds.
fn source_import_suggestions(requested_path: &Path, import_base: &Path) -> Vec<String> {
    let Some(expected_name) = requested_path.file_stem().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let expected_directory = requested_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| import_base.join(parent))
        .unwrap_or_else(|| import_base.to_path_buf());
    let Ok(entries) = fs::read_dir(expected_directory) else {
        return Vec::new();
    };

    let max_distance = match expected_name.chars().count() {
        0..=4 => 1,
        5..=9 => 2,
        _ => 3,
    };
    let mut candidates = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("nx") {
                return None;
            }
            let stem = path.file_stem()?.to_str()?;
            let distance = edit_distance(expected_name, stem);
            (distance <= max_distance).then(|| {
                let display_path = path.strip_prefix(import_base).unwrap_or(&path);
                (distance, display_path.display().to_string())
            })
        })
        .collect::<Vec<_>>();
    candidates.sort();
    candidates.dedup_by(|left, right| left.1 == right.1);
    candidates
        .into_iter()
        .take(3)
        .map(|(_, path)| format!("`{path}`"))
        .collect()
}

fn edit_distance(left: &str, right: &str) -> usize {
    let right = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    for (left_index, left_char) in left.chars().enumerate() {
        let mut current = vec![left_index + 1; right.len() + 1];
        for (right_index, right_char) in right.iter().enumerate() {
            current[right_index + 1] = (previous[right_index + 1] + 1)
                .min(current[right_index] + 1)
                .min(previous[right_index] + usize::from(left_char != *right_char));
        }
        previous = current;
    }
    previous[right.len()]
}

#[cfg(test)]
mod import_diagnostic_tests {
    use super::compile_file_with_warnings_for_targets;
    use crate::Target;
    use nexa_testkit::TestProject;

    #[test]
    fn unresolved_import_reports_requested_path_and_nearby_source_file() {
        let project = TestProject::new("nexa-import-suggestion");
        let entry = project
            .write_app("import \"screens/OrderDetial.nx\"\napp Demo {  Text(\"ready\")  }\n");
        project.write(
            "screens/OrderDetail.nx",
            "screen OrderDetail {  Text(\"order\")  }\n",
        );

        let error = match compile_file_with_warnings_for_targets(&entry, &[Target::Swift]) {
            Err(error) => error,
            Ok(_) => panic!("misspelled import should fail"),
        };
        let canonical_entry = std::fs::canonicalize(&entry).expect("canonical test path");

        assert_eq!(error.span.line, 1);
        assert!(error.message.contains("screens/OrderDetial.nx"));
        assert!(error.message.contains("screens/OrderDetail.nx"));
        assert_eq!(
            error.file.as_deref(),
            Some(canonical_entry.to_str().expect("UTF-8 test path"))
        );
    }
}

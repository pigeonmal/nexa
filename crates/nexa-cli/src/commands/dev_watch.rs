//! Coordinates native file notifications, compiler updates, and native host rebuilds.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

use notify::{EventKind, RecursiveMode, Watcher};

use super::{
    BuildMode, DevConsoleCommand, DevDashboard, DeviceLogDeduplicator, DeviceLogEvent,
    build_platforms, cycle_dev_device, dev_targets, display_device_platform, is_dev_icon_input,
    is_relevant_dev_path, open_editor_location, refresh_device_log_streams,
    requires_native_rebuild, start_dev_console_input, start_device_log_stream,
    start_device_log_streams,
};

pub(super) struct DevSourceEvents {
    sender: Sender<DevConsoleCommand>,
    receiver: Receiver<DevConsoleCommand>,
    watcher: notify::RecommendedWatcher,
    plugin_roots: HashMap<String, PathBuf>,
}

impl DevSourceEvents {
    pub(super) fn start(
        root: &Path,
        plugin_roots: &HashMap<String, PathBuf>,
    ) -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel();
        let watcher = start_dev_source_watcher(root, plugin_roots, sender.clone())?;
        Ok(Self {
            sender,
            receiver,
            watcher,
            plugin_roots: plugin_roots.clone(),
        })
    }
}

pub(super) struct DevWatchContext<'a> {
    pub(super) root: &'a Path,
    pub(super) entry: &'a Path,
    pub(super) platform: &'a str,
    pub(super) project_name: &'a str,
    pub(super) output: &'a Path,
    pub(super) project_args: &'a [String],
    pub(super) server: &'a nexa_dev_server::DevServer,
}

pub(super) fn watch_sources(
    context: &DevWatchContext<'_>,
    background_tasks: &mut Vec<Vec<nexa_ir::BackgroundTask>>,
    compiler: &mut crate::project::DevProjectCompiler,
    plugin_roots: &mut HashMap<String, PathBuf>,
    mut source_events: DevSourceEvents,
) -> Result<(), String> {
    let mut performance_overlay_enabled = false;
    let mut runtime_trace_enabled = false;
    let mut native_rebuild_pending = false;
    let mut active_device: Option<(String, String)> = None;
    let (device_log_sender, device_log_receiver) = mpsc::channel();
    let mut dashboard = DevDashboard::new(context);
    let mut device_log_streams =
        start_device_log_streams(context, &device_log_sender, &mut dashboard);
    let mut log_deduplicator = DeviceLogDeduplicator::default();
    let _raw_terminal = start_dev_console_input(source_events.sender.clone());
    let console_commands = &source_events.receiver;
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        println!("Watching .nx sources. Press Ctrl-C to stop.");
    }
    let translation_catalog_path = context.root.join("locales/translations.json");
    let mut pending_commands = VecDeque::new();
    loop {
        while let Ok(event) = device_log_receiver.try_recv() {
            match event {
                DeviceLogEvent::Line(line) => {
                    for output in log_deduplicator.push(line, Instant::now()) {
                        dashboard.device_log(output);
                    }
                }
                DeviceLogEvent::Ended {
                    platform,
                    device_id,
                } => dashboard.warning(format!(
                    "[{platform}] device log stream ended ({device_id})"
                )),
                DeviceLogEvent::Error {
                    platform,
                    device_id,
                    message,
                } => dashboard.warning(format!(
                    "[{platform}] device log stream failed ({device_id}): {message}"
                )),
            }
        }
        for output in log_deduplicator.flush_expired(Instant::now()) {
            dashboard.device_log(output);
        }
        let command = pending_commands
            .pop_front()
            .or_else(|| console_commands.recv_timeout(Duration::from_millis(5)).ok());
        match command {
            Some(DevConsoleCommand::HotReload) => {
                dashboard.set_status("Reloading Nexa source".to_owned());
                dashboard.info("Hot reloading Nexa source...");
                let detected_at = Instant::now();
                compiler.sources.mark_all_sources_changed();
                compiler.invalidate_icon_assets();
                match dashboard.with_terminal_output(|| {
                    reload_or_rebuild_dev_app(
                        context,
                        background_tasks,
                        compiler,
                        plugin_roots,
                        detected_at,
                    )
                }) {
                    Ok(true) => {
                        dashboard.info("Native app rebuilt for background task changes.");
                        refresh_device_log_streams(
                            context,
                            &device_log_sender,
                            &mut device_log_streams,
                            &mut dashboard,
                        );
                        dashboard.set_status("Watching .nx sources".to_owned());
                    }
                    Ok(false) => {
                        dashboard.info("Nexa source reloaded in the running app.");
                        dashboard.set_status("Watching .nx sources".to_owned());
                    }
                    Err(error) => {
                        dashboard.error(error.clone());
                        dashboard.set_status("Reload failed".to_owned());
                        publish_dev_error(context.server, context.entry, context.platform, error);
                    }
                }
            }
            Some(DevConsoleCommand::HotRestart) => {
                dashboard.set_status("Restarting app state".to_owned());
                dashboard.info("Hot restarting Nexa app state...");
                let detected_at = Instant::now();
                compiler.sources.mark_all_sources_changed();
                compiler.invalidate_icon_assets();
                match dashboard.with_terminal_output(|| {
                    reload_or_rebuild_dev_app(
                        context,
                        background_tasks,
                        compiler,
                        plugin_roots,
                        detected_at,
                    )
                }) {
                    Ok(rebuilt) => {
                        if !rebuilt {
                            context.server.publish_restart("hot restart requested");
                        } else {
                            refresh_device_log_streams(
                                context,
                                &device_log_sender,
                                &mut device_log_streams,
                                &mut dashboard,
                            );
                        }
                        dashboard.info("Nexa app state restarted in the running app.");
                        dashboard.set_status("Watching .nx sources".to_owned());
                    }
                    Err(error) => {
                        dashboard.error(error.clone());
                        dashboard.set_status("Restart failed".to_owned());
                        publish_dev_error(context.server, context.entry, context.platform, error);
                    }
                }
            }
            Some(DevConsoleCommand::Rebuild) => {
                dashboard.set_status("Rebuilding native app".to_owned());
                dashboard.info("Rebuilding native app...");
                let rebuilt = match dashboard
                    .with_terminal_output(|| rebuild_dev_app(context, compiler, plugin_roots))
                {
                    Ok(task_sets) => {
                        *background_tasks = task_sets;
                        dashboard.info("Native app rebuilt and relaunched.");
                        true
                    }
                    Err(error) => {
                        dashboard.error(format!("native dev rebuild failed: {error}"));
                        dashboard.set_status("Native rebuild failed".to_owned());
                        false
                    }
                };
                if rebuilt {
                    refresh_device_log_streams(
                        context,
                        &device_log_sender,
                        &mut device_log_streams,
                        &mut dashboard,
                    );
                }
                if rebuilt {
                    native_rebuild_pending = false;
                    dashboard.set_status("Watching .nx sources".to_owned());
                }
                dashboard.render();
                continue;
            }
            Some(DevConsoleCommand::NextDevice) => {
                match dashboard.with_terminal_output(|| cycle_dev_device(context, &active_device)) {
                    Ok(device) => {
                        dashboard.info(format!(
                            "Selected [{}] {} ({})",
                            device.platform, device.name, device.id
                        ));
                        dashboard.set_device(&device);
                        active_device = Some((device.platform.clone(), device.id.clone()));
                        let platform = display_device_platform(&device.platform);
                        device_log_streams.retain(|stream| stream.platform != platform);
                        match start_device_log_stream(context, &device, device_log_sender.clone()) {
                            Ok(stream) => device_log_streams.push(stream),
                            Err(error) => dashboard.warning(format!("warning: {error}")),
                        }
                    }
                    Err(error) => dashboard.warning(format!("device selector: {error}")),
                }
            }
            Some(DevConsoleCommand::TogglePerformanceOverlay) => {
                performance_overlay_enabled = !performance_overlay_enabled;
                context
                    .server
                    .set_performance_overlay(performance_overlay_enabled);
                dashboard.set_overlay(performance_overlay_enabled);
                let state = if performance_overlay_enabled {
                    "on"
                } else {
                    "off"
                };
                dashboard.info(format!("Nexa performance overlay {state}."));
            }
            Some(DevConsoleCommand::ToggleRuntimeTrace) => {
                runtime_trace_enabled = !runtime_trace_enabled;
                context.server.set_runtime_trace(runtime_trace_enabled);
                let state = if runtime_trace_enabled { "on" } else { "off" };
                dashboard.info(format!(
                    "Nexa runtime trace {state}. Trace events omit values."
                ));
            }
            Some(DevConsoleCommand::ClearConsole) => {
                dashboard.clear();
            }
            Some(DevConsoleCommand::Stop) => {
                dashboard.finish("Stopping Nexa dev.");
                return Ok(());
            }
            Some(DevConsoleCommand::SourceChanges { paths, detected_at }) => {
                let changes = coalesce_source_changes(
                    paths,
                    detected_at,
                    console_commands,
                    &mut pending_commands,
                );
                let mut changed = changes.paths;
                if changed.contains(&translation_catalog_path) {
                    match compiler.catalog_changed(&translation_catalog_path) {
                        Ok(true) => {}
                        Ok(false) => changed.retain(|path| path != &translation_catalog_path),
                        Err(error) => {
                            dashboard.error(error.clone());
                            publish_dev_error(
                                context.server,
                                context.entry,
                                context.platform,
                                error,
                            );
                            changed.retain(|path| path != &translation_catalog_path);
                        }
                    }
                }
                if changed.is_empty() {
                    continue;
                }
                let host_changed = changed
                    .iter()
                    .any(|path| requires_native_rebuild(path, plugin_roots));
                if host_changed {
                    if !native_rebuild_pending {
                        dashboard.info(
                            "Native host changes are waiting. Press 'b' to rebuild and relaunch the app.",
                        );
                    }
                    native_rebuild_pending = true;
                    dashboard.set_status("Native host changes waiting for rebuild".to_owned());
                }
                // Reload the non-host paths in this batch even when a native
                // rebuild is pending: edits to .nx sources must not be
                // swallowed just because an earlier (possibly already-built
                // or generated) host input changed. Only the host paths
                // themselves wait for the manual rebuild.
                let reload_paths: Vec<&PathBuf> = changed
                    .iter()
                    .filter(|path| !requires_native_rebuild(path, plugin_roots))
                    .collect();
                if reload_paths.is_empty() {
                    continue;
                }
                {
                    for path in &reload_paths {
                        if is_dev_icon_input(path) {
                            compiler.invalidate_icon_assets();
                        } else {
                            compiler.sources.mark_source_changed(path);
                        }
                    }
                    dashboard.set_status("Reloading changed .nx files".to_owned());
                    match dashboard.with_terminal_output(|| {
                        reload_or_rebuild_dev_app(
                            context,
                            background_tasks,
                            compiler,
                            plugin_roots,
                            changes.detected_at,
                        )
                    }) {
                        Ok(true) => {
                            native_rebuild_pending = false;
                            dashboard.info(
                                "Background task changes rebuilt and relaunched the native app.",
                            );
                            refresh_device_log_streams(
                                context,
                                &device_log_sender,
                                &mut device_log_streams,
                                &mut dashboard,
                            );
                            dashboard.set_status("Watching .nx sources".to_owned());
                        }
                        Ok(false) => {
                            dashboard.info("Nexa source reloaded in the running app.");
                            dashboard.set_status("Watching .nx sources".to_owned());
                        }
                        Err(error) => {
                            dashboard.error(error.clone());
                            dashboard.set_status("Reload failed".to_owned());
                            publish_dev_error(
                                context.server,
                                context.entry,
                                context.platform,
                                error,
                            );
                        }
                    }
                }
            }
            Some(DevConsoleCommand::WatchError(error)) => {
                dashboard.warning(format!("file watcher: {error}"));
            }
            None => {}
        }
        if source_events.plugin_roots != *plugin_roots {
            source_events.watcher =
                start_dev_source_watcher(context.root, plugin_roots, source_events.sender.clone())?;
            source_events.plugin_roots.clone_from(plugin_roots);
        }
        if let Some(request) = context.server.try_recv_editor_request()
            && let Err(error) = open_editor_location(&request.file, request.line, request.column)
        {
            dashboard.warning(format!(
                "cannot open {}:{}:{} in an editor: {error}",
                request.file, request.line, request.column
            ));
        }
        dashboard.render();
    }
}

pub(super) fn start_dev_source_watcher(
    root: &Path,
    plugin_roots: &HashMap<String, PathBuf>,
    sender: Sender<DevConsoleCommand>,
) -> Result<notify::RecommendedWatcher, String> {
    let project_root = fs::canonicalize(root)
        .map_err(|error| format!("cannot watch {}: {error}", root.display()))?;
    let mut canonical_plugin_roots = Vec::new();
    for path in plugin_roots.values() {
        if !path.is_dir() {
            continue;
        }
        let path = fs::canonicalize(path)
            .map_err(|error| format!("cannot watch plugin {}: {error}", path.display()))?;
        if !canonical_plugin_roots.contains(&path) {
            canonical_plugin_roots.push(path);
        }
    }
    let watched_plugin_roots = canonical_plugin_roots.clone();
    let external_plugin_roots = canonical_plugin_roots
        .into_iter()
        .filter(|path| !path.starts_with(&project_root))
        .collect::<Vec<_>>();
    let callback_root = project_root.clone();
    let mut watcher =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) if event.need_rescan() => {
                let _ = sender.send(DevConsoleCommand::HotReload);
            }
            Ok(event) if !matches!(event.kind, EventKind::Access(_)) => {
                let paths = event
                    .paths
                    .into_iter()
                    .filter(|path| {
                        is_relevant_dev_path(path, &callback_root, &watched_plugin_roots)
                    })
                    .collect::<Vec<_>>();
                if !paths.is_empty() {
                    let _ = sender.send(DevConsoleCommand::SourceChanges {
                        paths,
                        detected_at: Instant::now(),
                    });
                }
            }
            Ok(_) => {}
            Err(error) => {
                let _ = sender.send(DevConsoleCommand::WatchError(error.to_string()));
            }
        })
        .map_err(|error| format!("cannot start Nexa file watcher: {error}"))?;

    watcher
        .watch(&project_root, RecursiveMode::Recursive)
        .map_err(|error| format!("cannot watch {}: {error}", project_root.display()))?;
    for path in external_plugin_roots {
        watcher
            .watch(&path, RecursiveMode::Recursive)
            .map_err(|error| format!("cannot watch plugin {}: {error}", path.display()))?;
    }
    Ok(watcher)
}

pub(super) struct SourceChangeBatch {
    pub(super) paths: Vec<PathBuf>,
    pub(super) detected_at: Instant,
}

pub(super) fn coalesce_source_changes(
    paths: Vec<PathBuf>,
    detected_at: Instant,
    receiver: &Receiver<DevConsoleCommand>,
    pending: &mut VecDeque<DevConsoleCommand>,
) -> SourceChangeBatch {
    // Editors often save one file through multiple writes or a temporary-file
    // rename. Wait for the complete save burst before compiling, even when the
    // first notification names only one path. Single-path batches (the
    // dominant atomic-save pattern) use a shorter quiet window: a lone
    // file's write burst settles in a few ms, and the remaining saves still
    // arrive as follow-up batches that recompile incrementally. Multi-path
    // bursts keep the full window so cross-file state is never compiled
    // half-saved (which would tear the portable session via RebuildRequired).
    let short_window = Duration::from_millis(15);
    let multi_window = Duration::from_millis(40);
    let mut changed = paths.into_iter().collect::<BTreeSet<_>>();
    let mut source_paths = changed.iter().filter(|path| !is_translation_catalog(path));
    let mut seen_source = source_paths.next().is_some();
    let mut quiet_window = if source_paths.next().is_some() {
        multi_window
    } else {
        short_window
    };
    let mut first_detected_at = detected_at;
    let mut deadline = detected_at + quiet_window;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining) {
            Ok(DevConsoleCommand::SourceChanges { paths, detected_at })
                if detected_at <= deadline =>
            {
                let has_source = paths.iter().any(|path| !is_translation_catalog(path));
                changed.extend(paths);
                if has_source
                    && quiet_window == short_window
                    && changed
                        .iter()
                        .filter(|path| !is_translation_catalog(path))
                        .nth(1)
                        .is_some()
                {
                    quiet_window = multi_window;
                }
                if has_source || !seen_source {
                    deadline = deadline.max(detected_at + quiet_window);
                }
                seen_source |= has_source;
                first_detected_at = first_detected_at.min(detected_at);
            }
            Ok(command @ DevConsoleCommand::SourceChanges { .. }) => {
                pending.push_back(command);
                break;
            }
            Ok(command) => pending.push_back(command),
            Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    SourceChangeBatch {
        paths: changed.into_iter().collect(),
        detected_at: first_detected_at,
    }
}

fn is_translation_catalog(path: &Path) -> bool {
    path.ends_with("locales/translations.json")
}

fn reload_or_rebuild_dev_app(
    context: &DevWatchContext<'_>,
    background_tasks: &mut Vec<Vec<nexa_ir::BackgroundTask>>,
    compiler: &mut crate::project::DevProjectCompiler,
    plugin_roots: &mut HashMap<String, PathBuf>,
    detected_at: Instant,
) -> Result<bool, String> {
    let compile_started = Instant::now();
    let modules = crate::project::compile_dev_modules_with_compiler(
        context.entry,
        context.platform,
        plugin_roots,
        compiler,
    )?;
    let compile_elapsed = compile_started.elapsed();
    let event_to_compile_elapsed = detected_at.elapsed();
    let next_tasks = background_tasks_by_target(&modules);
    if next_tasks != *background_tasks {
        println!(
            "Background task declarations or actions changed; rebuilding the native host because the OS runs compiled handlers."
        );
        *background_tasks = rebuild_dev_app(context, compiler, plugin_roots)?;
        return Ok(true);
    }
    let publish_started = Instant::now();
    for (target, _module) in &modules {
        publish_compiled_target(context.server, compiler, *target, context.entry)?;
    }
    let publish_elapsed = publish_started.elapsed();
    let root = context.entry.parent().unwrap_or(context.root);
    if let Err(error) = compiler.synchronize_dev_catalog(root, modules) {
        eprintln!("{error}");
    }
    let stats = compiler.sources.last_compile_stats();
    println!(
        "Nexa dev reload: file event->compile {} ms, compile/IR {} ms, publish {} ms ({} parsed, {} reused source files; semantic cache: {} env, {} functions reused / {} lowered, {} screens reused / {} lowered)",
        event_to_compile_elapsed.as_millis(),
        compile_elapsed.as_millis(),
        publish_elapsed.as_millis(),
        stats.parsed_source_files,
        stats.reused_source_files,
        stats.reused_program_environments,
        stats.reused_functions,
        stats.lowered_functions,
        stats.reused_screens,
        stats.lowered_screens,
    );
    Ok(false)
}

fn publish_compiled_target(
    server: &nexa_dev_server::DevServer,
    compiler: &mut crate::project::DevProjectCompiler,
    target: nexa_dev_protocol::TargetPlatform,
    entry: &Path,
) -> Result<(), String> {
    let portable = compiler
        .pending_portable
        .remove(&target)
        .unwrap_or_else(|| Err("portable compiler result is unavailable".to_owned()));

    let next = match portable {
        Ok(next) => next,
        Err(error) => {
            // Portable lowering rejected this construct. Publish the explicit
            // diagnostic and stop: there is no legacy publication to fall
            // back to, and the last portable baseline/session stays intact.
            let diagnostic =
                crate::project::unsupported_portable_construct_diagnostic(entry, &error);
            server.publish_diagnostics(target, vec![diagnostic])?;
            eprintln!("Nexa {target:?} portable update unavailable: {error}");
            return Ok(());
        }
    };

    if server.has_program_delta_client(target)? {
        return publish_typed_portable_update(server, compiler, target, next);
    }

    // No connected client: retain the compilation as the baseline the next
    // portable host will mount.
    match install_retained_portable_baseline(server, compiler, target, next) {
        Ok(()) => Ok(()),
        Err((error, next))
            if error.contains("while typed clients are connected")
                && server.has_program_delta_client(target)? =>
        {
            // A typed host connected between the mode query and the baseline
            // install; it already holds the previous baseline, so route this
            // compilation through the delta path instead.
            publish_typed_portable_update(server, compiler, target, *next)
        }
        Err((error, _next)) => Err(error),
    }
}

fn install_retained_portable_baseline(
    server: &nexa_dev_server::DevServer,
    compiler: &mut crate::project::DevProjectCompiler,
    target: nexa_dev_protocol::TargetPlatform,
    next: nexa_compiler::PortableCompilation,
) -> Result<(), (String, Box<nexa_compiler::PortableCompilation>)> {
    let unchanged = compiler.active_portable.get(&target).is_some_and(|active| {
        active.compilation.program == next.program
            && active.compilation.declarations == next.declarations
    });
    let revision = match compiler.active_portable.get(&target) {
        Some(active) if unchanged => active.revision,
        Some(active) => match active.revision.checked_add(1) {
            Some(revision) => revision,
            None => {
                return Err((
                    format!("portable revision overflow for {target:?}"),
                    Box::new(next),
                ));
            }
        },
        None => 0,
    };
    if let Err(error) = server.publish_portable_baseline(
        target,
        revision,
        next.program.clone(),
        next.declarations.clone(),
    ) {
        return Err((error, Box::new(next)));
    }
    compiler.active_portable.insert(
        target,
        crate::project::DevPortableProgram {
            compilation: next,
            revision,
        },
    );
    Ok(())
}

fn publish_typed_portable_update(
    server: &nexa_dev_server::DevServer,
    compiler: &mut crate::project::DevProjectCompiler,
    target: nexa_dev_protocol::TargetPlatform,
    next: nexa_compiler::PortableCompilation,
) -> Result<(), String> {
    let Some(active) = compiler.active_portable.get(&target) else {
        server.require_program_delta_rebuild(
            target,
            "no active portable baseline is retained for this typed host",
        )?;
        return Ok(());
    };
    if active.compilation.program == next.program
        && active.compilation.declarations == next.declarations
    {
        return Ok(());
    }

    let delta = match nexa_program::ProgramDelta::between(
        &active.compilation.program,
        &next.program,
        active.revision,
        &active.compilation.declarations,
        &next.declarations,
    ) {
        Ok(delta) => delta,
        Err(error) => {
            server.require_program_delta_rebuild(
                target,
                format!("portable candidate validation failed: {error}"),
            )?;
            compiler.active_portable.remove(&target);
            return Ok(());
        }
    };
    let Some(delta) = delta else {
        server.require_program_delta_rebuild(
            target,
            "source change requires a new portable baseline; rebuild the dev host",
        )?;
        compiler.active_portable.remove(&target);
        return Ok(());
    };
    let next_revision = delta.next_revision;
    match server.publish_program_delta(target, delta) {
        Ok(()) => {
            compiler.active_portable.insert(
                target,
                crate::project::DevPortableProgram {
                    compilation: next,
                    revision: next_revision,
                },
            );
            Ok(())
        }
        Err(error) if error.contains("no connected client negotiated") => {
            // The typed host can disconnect after the mode query. If it is
            // gone, retain the compilation as the baseline for its reconnect.
            if !server.has_program_delta_client(target)? {
                install_retained_portable_baseline(server, compiler, target, next)
                    .map_err(|error| error.0)
            } else {
                server.require_program_delta_rebuild(target, error)?;
                compiler.active_portable.remove(&target);
                Ok(())
            }
        }
        Err(error) => {
            server.require_program_delta_rebuild(
                target,
                format!("portable delta could not be activated: {error}"),
            )?;
            compiler.active_portable.remove(&target);
            Ok(())
        }
    }
}

fn rebuild_dev_app(
    context: &DevWatchContext<'_>,
    compiler: &mut crate::project::DevProjectCompiler,
    plugin_roots: &mut HashMap<String, PathBuf>,
) -> Result<Vec<Vec<nexa_ir::BackgroundTask>>, String> {
    let dependencies =
        crate::config::load_plugin_dependencies(&context.root.join("nexa.config.nx"))?;
    let refreshed_plugin_roots =
        crate::dependencies::resolve(context.root, &dependencies)?.plugin_roots;
    compiler.sources.mark_all_sources_changed();
    compiler.invalidate_icon_assets();
    let modules = crate::project::compile_dev_modules_with_compiler(
        context.entry,
        context.platform,
        &refreshed_plugin_roots,
        compiler,
    )?;
    let task_sets = background_tasks_by_target(&modules);
    for (target, _module) in &modules {
        if context.server.has_program_delta_client(*target)? {
            context.server.require_program_delta_rebuild(
                *target,
                "native host inputs changed; rebuild the dev host",
            )?;
        }
    }
    crate::project::run(context.project_args)?;
    crate::project::build_runtime_artifacts(
        context.output,
        context.project_name,
        context.platform,
        crate::project::RuntimeArtifactMode::Dev,
    )?;
    build_platforms(
        context.output,
        context.project_name,
        context.platform,
        BuildMode::Dev,
        Some(context.server.address().port()),
    )?;
    compiler.install_initial_portable_baselines(context.server, context.entry);
    *plugin_roots = refreshed_plugin_roots;
    Ok(task_sets)
}

pub(super) fn background_tasks_by_target(
    modules: &[crate::project::DevTargetModule],
) -> Vec<Vec<nexa_ir::BackgroundTask>> {
    modules
        .iter()
        .map(|(_target, module)| module.background_tasks.clone())
        .collect()
}

fn publish_dev_error(
    server: &nexa_dev_server::DevServer,
    entry: &Path,
    platform: &str,
    message: String,
) {
    let diagnostic = parse_dev_diagnostic(entry, &message);
    for target in dev_targets(platform) {
        let _ = server.publish_diagnostics(target, vec![diagnostic.clone()]);
    }
}

pub(super) fn parse_dev_diagnostic(entry: &Path, message: &str) -> nexa_dev_protocol::Diagnostic {
    let parsed = message.lines().find_map(|line| {
        let (location, detail) = line.split_once(": error: ")?;
        let mut parts = location.rsplitn(3, ':');
        let column = parts.next()?.parse::<u32>().ok()?;
        let line_number = parts.next()?.parse::<u32>().ok()?;
        let file = parts.next()?;
        Some((file, line_number, column, detail))
    });
    let (file, line, column, detail) =
        parsed.unwrap_or((entry.to_str().unwrap_or("<unknown>"), 1, 1, message));
    nexa_dev_protocol::Diagnostic {
        severity: nexa_dev_protocol::Severity::Error,
        file: file.to_owned(),
        line,
        column,
        message: detail.to_owned(),
    }
}

#[cfg(test)]
mod portable_watcher_tests {
    use super::publish_compiled_target;
    use crate::project::{DevProjectCompiler, unsupported_portable_construct_diagnostic};
    use std::path::Path;

    const TARGET: nexa_dev_protocol::TargetPlatform = nexa_dev_protocol::TargetPlatform::Android;
    fn entry() -> &'static Path {
        Path::new("App.nx")
    }

    fn compilation(source: &str) -> nexa_compiler::Compilation {
        nexa_compiler::compile_with_warnings(source).expect("source compiles to typed IR")
    }

    fn source_with_count(initial: i32) -> String {
        format!("app Watcher {{ state count: Int32 = {initial} Column {{ Text(count) }} }}")
    }

    fn bind_with_baseline(
        compiler: &mut DevProjectCompiler,
        portable: nexa_compiler::PortableCompilation,
    ) -> nexa_dev_server::DevServer {
        let server = nexa_dev_server::DevServer::bind([TARGET]).expect("bind");
        compiler.pending_portable.insert(TARGET, Ok(portable));
        compiler.install_initial_portable_baselines(&server, entry());
        server
    }

    #[test]
    fn initial_portable_baseline_uses_the_existing_typed_compilation() {
        let compiled = compilation(&source_with_count(1));
        let portable = nexa_compiler::lower_portable_with_declarations(&compiled.module)
            .expect("typed module lowers to portable program");
        let mut compiler = DevProjectCompiler::default();
        let server = bind_with_baseline(&mut compiler, portable);

        assert!(
            server
                .has_portable_baseline(TARGET)
                .expect("baseline query")
        );
        assert_eq!(compiler.active_portable[&TARGET].revision, 0);
    }

    #[test]
    fn portable_update_refreshes_retained_baseline_without_reparsing() {
        let first = compilation(&source_with_count(1));
        let first_portable = nexa_compiler::lower_portable_with_declarations(&first.module)
            .expect("first typed module lowers");
        let first_program = first_portable.program.clone();
        let mut compiler = DevProjectCompiler::default();
        let server = bind_with_baseline(&mut compiler, first_portable);

        let next = compilation(&source_with_count(2));
        let next_portable = nexa_compiler::lower_portable_with_declarations(&next.module)
            .expect("next typed module lowers");
        compiler.pending_portable.insert(TARGET, Ok(next_portable));
        publish_compiled_target(&server, &mut compiler, TARGET, entry())
            .expect("portable update publishes");

        assert!(
            server
                .has_portable_baseline(TARGET)
                .expect("baseline query")
        );
        let active = &compiler.active_portable[&TARGET];
        assert_eq!(active.revision, 1);
        assert_ne!(active.compilation.program, first_program);
    }

    #[test]
    fn unsupported_source_publishes_diagnostic_and_keeps_portable_baseline() {
        let first = compilation(&source_with_count(1));
        let first_portable = nexa_compiler::lower_portable_with_declarations(&first.module)
            .expect("first typed module lowers");
        let mut compiler = DevProjectCompiler::default();
        let server = bind_with_baseline(&mut compiler, first_portable);

        // Shared-element image transitions remain outside the portable subset.
        let unsupported = compilation(
            "app Watcher { state count: Int32 = 0\n Column { Image(url: \"https://example.com/a.png\", description: \"a\").sharedElement(id: \"hero\")\n Text(count) } }",
        );
        let portable_error = nexa_compiler::lower_portable_with_declarations(&unsupported.module)
            .expect_err("shared-element transition is outside the portable subset")
            .to_string();
        assert!(
            portable_error.contains("shared-element"),
            "expected the shared-element blocker, got: {portable_error}"
        );
        compiler
            .pending_portable
            .insert(TARGET, Err(portable_error.clone()));

        publish_compiled_target(&server, &mut compiler, TARGET, entry())
            .expect("unsupported portable source is a diagnosed no-op publish");

        // The last portable baseline and compiler-side active program stay
        // intact: no legacy frame replaced them.
        assert!(
            server
                .has_portable_baseline(TARGET)
                .expect("baseline query"),
            "retained portable baseline must survive an unsupported edit"
        );
        assert!(compiler.active_portable.contains_key(&TARGET));

        let diagnostic = unsupported_portable_construct_diagnostic(entry(), &portable_error);
        assert!(
            diagnostic
                .message
                .starts_with("UnsupportedPortableConstruct"),
            "diagnostic must start with UnsupportedPortableConstruct, got: {}",
            diagnostic.message
        );
        assert!(
            diagnostic.message.contains(&portable_error),
            "diagnostic must carry the portable construct path and detail"
        );
    }

    #[test]
    fn initial_unsupported_source_installs_no_baseline() {
        let unsupported = compilation(
            "app Watcher { state count: Int32 = 0\n Column { Image(url: \"https://example.com/a.png\", description: \"a\").sharedElement(id: \"hero\")\n Text(count) } }",
        );
        let portable_error = nexa_compiler::lower_portable_with_declarations(&unsupported.module)
            .expect_err("shared-element transition is outside the portable subset")
            .to_string();
        let server = nexa_dev_server::DevServer::bind([TARGET]).expect("bind");
        let mut compiler = DevProjectCompiler::default();
        compiler
            .pending_portable
            .insert(TARGET, Err(portable_error));

        compiler.install_initial_portable_baselines(&server, entry());

        assert!(
            !server
                .has_portable_baseline(TARGET)
                .expect("baseline query"),
            "no portable program exists to publish for an unsupported source"
        );
        assert!(!compiler.active_portable.contains_key(&TARGET));
    }
}

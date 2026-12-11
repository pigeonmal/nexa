//! Coordinates native file notifications, compiler updates, and native host rebuilds.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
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
        let command = pending_commands.pop_front().or_else(|| {
            console_commands
                .recv_timeout(Duration::from_millis(50))
                .ok()
        });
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
                } else if native_rebuild_pending {
                    continue;
                } else {
                    for path in &changed {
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
    // first notification names only one path.
    let quiet_window = Duration::from_millis(40);
    let mut seen_source = paths.iter().any(|path| !is_translation_catalog(path));
    let mut changed = paths.into_iter().collect::<BTreeSet<_>>();
    let mut first_detected_at = detected_at;
    let mut deadline = detected_at + quiet_window;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining) {
            Ok(DevConsoleCommand::SourceChanges { paths, detected_at })
                if detected_at <= deadline =>
            {
                let has_source = paths.iter().any(|path| !is_translation_catalog(path));
                if has_source || !seen_source {
                    deadline = deadline.max(detected_at + quiet_window);
                }
                seen_source |= has_source;
                changed.extend(paths);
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
    for (target, module) in &modules {
        context.server.publish_module_with_timing(
            *target,
            Arc::clone(module),
            detected_at,
            compile_elapsed,
        )?;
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
    crate::project::run(context.project_args)?;
    build_platforms(
        context.output,
        context.project_name,
        context.platform,
        BuildMode::Dev,
        Some(context.server.address().port()),
    )?;
    for (target, module) in modules {
        context.server.publish_module(target, module)?;
    }
    *plugin_roots = refreshed_plugin_roots;
    Ok(task_sets)
}

pub(super) fn background_tasks_by_target(
    modules: &[crate::project::DevTargetProgram],
) -> Vec<Vec<nexa_ir::BackgroundTask>> {
    modules
        .iter()
        .map(|(_, module)| module.module.background_tasks.clone())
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

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    time::Instant,
};

use nexa_ir::walk::{
    IrFolder, IrVisitor, fold_expr_children, fold_node_children, walk_action_children,
    walk_expr_children, walk_node_children,
};
use nexa_ir::{
    Action, ArithmeticOp, BinaryOp, CollectionUtilityKind, Expr, Function, LayoutKind, Module,
    Node, NumericType, SelectionCase, Type, ViewEffects, ViewStyle,
};

use crate::Target;

/// Summary of the optimizations applied to a typed IR module.
#[derive(Clone, Debug, Default)]
pub struct OptimizationReport {
    pub constant_folds: BTreeMap<&'static str, usize>,
    pub constant_branches_removed: usize,
    pub simplified_layouts: usize,
    pub removed_items: BTreeMap<&'static str, Vec<String>>,
}

/// Function dependencies kept beside cached DevRuntime function IR so module
/// pruning can avoid walking every unchanged function body after each edit.
#[derive(Clone, Debug, Default)]
pub(crate) struct FunctionOptimizationFacts {
    pub(crate) called_functions: HashSet<String>,
    pub(crate) struct_names: HashSet<String>,
}

/// References contained by a folded screen. Dev compilation reuses these for
/// unchanged screens so module reachability passes do not repeatedly walk
/// every unchanged screen tree.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScreenOptimizationFacts {
    pub(crate) called_functions: HashSet<String>,
    pub(crate) state_references: HashSet<String>,
    pub(crate) state_initializer_references: HashMap<String, HashSet<String>>,
    pub(crate) struct_names: HashSet<String>,
    pub(crate) plugin_names: HashSet<String>,
}

pub(crate) fn function_optimization_facts(
    function: &Function,
    declared_functions: &HashSet<&str>,
) -> FunctionOptimizationFacts {
    let mut facts = FunctionOptimizationFacts::default();
    for local in &function.locals {
        collect_expression_function_references(
            &local.initial,
            declared_functions,
            &mut facts.called_functions,
        );
    }
    for initializer in &function.class_initializers {
        collect_expression_function_references(
            &initializer.initial,
            declared_functions,
            &mut facts.called_functions,
        );
    }
    collect_expression_function_references(
        &function.body,
        declared_functions,
        &mut facts.called_functions,
    );
    if let Some(actions) = &function.body_actions {
        collect_action_function_references(
            actions,
            declared_functions,
            &mut facts.called_functions,
        );
    }
    collect_function_struct_names(function, &mut facts.struct_names);
    facts
}

#[derive(Default)]
struct OptimizationRecorder(Option<RefCell<OptimizationReport>>);

impl OptimizationRecorder {
    fn new(enabled: bool) -> Self {
        Self(enabled.then(|| RefCell::new(OptimizationReport::default())))
    }

    fn constant_fold(&self, kind: &'static str) {
        if let Some(report) = &self.0
            && let Ok(mut report) = report.try_borrow_mut()
        {
            *report.constant_folds.entry(kind).or_default() += 1;
        }
    }

    fn constant_branch_removed(&self) {
        if let Some(report) = &self.0
            && let Ok(mut report) = report.try_borrow_mut()
        {
            report.constant_branches_removed += 1;
        }
    }

    fn simplified_layout(&self) {
        if let Some(report) = &self.0
            && let Ok(mut report) = report.try_borrow_mut()
        {
            report.simplified_layouts += 1;
        }
    }

    fn removed(&self, kind: &'static str, name: impl Into<String>) {
        if let Some(report) = &self.0
            && let Ok(mut report) = report.try_borrow_mut()
        {
            report
                .removed_items
                .entry(kind)
                .or_default()
                .push(name.into());
        }
    }

    fn is_enabled(&self) -> bool {
        self.0.is_some()
    }

    fn finish(self) -> Option<OptimizationReport> {
        self.0.map(|report| {
            let mut report = report.into_inner();
            for names in report.removed_items.values_mut() {
                names.sort();
                names.dedup();
            }
            report
        })
    }
}

/// Applies small, semantics-preserving optimizations to the typed IR before
/// either native backend sees it. The pass deliberately stays conservative:
/// it folds only pure constant expressions, removes branches whose conditions
/// are statically known, and drops declarations with no reachable use when
/// their initializers are pure.
pub(crate) fn fold_constant_expression(expression: Expr) -> Expr {
    IrOptimizer {
        recorder: &OptimizationRecorder(None),
    }
    .fold_expr(expression)
}

pub(crate) fn optimize(module: &mut Module) {
    let recorder = OptimizationRecorder::default();
    optimize_with_recorder(module, &recorder, None, None, None, None);
}

/// Optimizes a portable compilation while keeping its explicit async entry
/// functions and the synchronous helpers they call reachable.
pub(crate) fn optimize_with_function_roots(module: &mut Module, roots: &HashSet<String>) {
    let recorder = OptimizationRecorder::default();
    optimize_with_recorder(module, &recorder, None, None, None, Some(roots));
}

/// Reuses function and unchanged-screen analysis while retaining module-wide
/// pruning. Screen bodies are reused only when no animation action can alter
/// the rendered IR after folding.
pub(crate) fn optimize_with_cached_function_names(
    module: &mut Module,
    unchanged_functions: &HashSet<String>,
    cached_function_facts: &HashMap<String, FunctionOptimizationFacts>,
    cached_screen_facts: &HashMap<String, ScreenOptimizationFacts>,
    cached_folded_screen_names: &HashSet<String>,
) -> (HashMap<String, ScreenOptimizationFacts>, bool) {
    let recorder = OptimizationRecorder::default();
    optimize_with_recorder(
        module,
        &recorder,
        Some((unchanged_functions, cached_function_facts)),
        Some(cached_screen_facts),
        Some(cached_folded_screen_names),
        None,
    )
}

pub(crate) fn optimize_with_report(module: &mut Module) -> OptimizationReport {
    let recorder = OptimizationRecorder::new(true);
    optimize_with_recorder(module, &recorder, None, None, None, None);
    recorder.finish().unwrap_or_default()
}

fn optimize_with_recorder(
    module: &mut Module,
    recorder: &OptimizationRecorder,
    cached_functions: Option<(
        &HashSet<String>,
        &HashMap<String, FunctionOptimizationFacts>,
    )>,
    cached_screen_facts: Option<&HashMap<String, ScreenOptimizationFacts>>,
    cached_folded_screen_names: Option<&HashSet<String>>,
    portable_function_roots: Option<&HashSet<String>>,
) -> (HashMap<String, ScreenOptimizationFacts>, bool) {
    let has_animations = has_with_animation_action(module);
    let mut folder = IrOptimizer { recorder };
    let profile = cached_functions.is_some();
    let before = recorder
        .is_enabled()
        .then(|| OptimizationInventory::capture(module));
    let functions_started = profile.then(Instant::now);
    for function in &mut module.functions {
        if cached_functions.is_some_and(|(functions, _)| functions.contains(&function.name)) {
            continue;
        }
        for local in &mut function.locals {
            local.initial =
                folder.fold_expr(std::mem::replace(&mut local.initial, Expr::Bool(false)));
        }
        function.body = folder.fold_expr(std::mem::replace(&mut function.body, Expr::Bool(false)));
        function.body_actions = function
            .body_actions
            .take()
            .map(|actions| folder.fold_actions(actions));
        prune_unused_function_locals(function);
    }
    log_profile_elapsed("function bodies", functions_started);
    let tree_started = profile.then(Instant::now);
    for task in &mut module.background_tasks {
        task.actions = folder.fold_actions(std::mem::take(&mut task.actions));
    }
    module.states.iter_mut().for_each(|state| {
        folder.fold_state_initial(state);
    });
    module.globals.iter_mut().for_each(|state| {
        folder.fold_state_initial(state);
    });
    // Both backends wrap a multi-node app body in an implicit
    // `Column { spacing: 0 }` before rendering it, so two adjacent
    // zero-spaced plain columns at the top level merge into exactly that
    // wrapper and the wrapper disappears with them.
    let optimized_body = folder.fold_nodes(std::mem::take(&mut module.body));
    module.body = hoist_nested_layouts(
        optimized_body,
        LayoutKind::Column,
        &nexa_ir::NumberExpression::Static(0.0),
        &ViewStyle::default(),
        recorder,
    );
    if let Some(actions) = &mut module.on_appear {
        *actions = folder.fold_actions(std::mem::take(actions));
    }
    if let Some(actions) = &mut module.on_disappear {
        *actions = folder.fold_actions(std::mem::take(actions));
    }
    if let Some(actions) = &mut module.on_active {
        *actions = folder.fold_actions(std::mem::take(actions));
    }
    if let Some(actions) = &mut module.on_inactive {
        *actions = folder.fold_actions(std::mem::take(actions));
    }
    if let Some(actions) = &mut module.on_background {
        *actions = folder.fold_actions(std::mem::take(actions));
    }
    for screen in &mut module.screens {
        for state in &mut screen.states {
            folder.fold_state_initial(state);
        }
        let body_is_cached = !has_animations
            && cached_folded_screen_names.is_some_and(|names| names.contains(&screen.name));
        if !body_is_cached {
            screen.body = folder.fold_nodes(std::mem::take(&mut screen.body));
        }
        if let Some(actions) = &mut screen.on_appear {
            *actions = folder.fold_actions(std::mem::take(actions));
        }
        if let Some(actions) = &mut screen.on_disappear {
            *actions = folder.fold_actions(std::mem::take(actions));
        }
    }
    for widget in &mut module.widgets {
        widget.entry_provider = folder.fold_expr(std::mem::replace(
            &mut widget.entry_provider,
            Expr::Bool(false),
        ));
        if let Some(placeholder) = &mut widget.placeholder_provider {
            *placeholder = folder.fold_expr(std::mem::replace(placeholder, Expr::Bool(false)));
        }
        if let Some(configuration) = &mut widget.configuration {
            configuration.default = folder.fold_expr(std::mem::replace(
                &mut configuration.default,
                Expr::Bool(false),
            ));
        }
        widget.body = folder.fold_nodes(std::mem::take(&mut widget.body));
    }
    for component in &mut module.components {
        component.body = folder.fold_nodes(std::mem::take(&mut component.body));
        for method in &mut component.ref_methods {
            method.body = folder.fold_expr(std::mem::replace(&mut method.body, Expr::Bool(false)));
            if let Some(actions) = &mut method.body_actions {
                *actions = folder.fold_actions(std::mem::take(actions));
            }
            for local in &mut method.locals {
                local.initial =
                    folder.fold_expr(std::mem::replace(&mut local.initial, Expr::Bool(false)));
            }
        }
        if let Some(actions) = &mut component.on_appear {
            *actions = folder.fold_actions(std::mem::take(actions));
        }
        if let Some(actions) = &mut component.on_disappear {
            *actions = folder.fold_actions(std::mem::take(actions));
        }
        for state in &mut component.states {
            folder.fold_state_initial(state);
        }
    }
    log_profile_elapsed("app/screens/components", tree_started);
    // Collect screen facts after expression folding but before declaration
    // pruning. Initializer references are retained in the facts because the
    // existing passes analyze them before removing unused states.
    let screen_facts = module
        .screens
        .iter()
        .map(|screen| {
            let facts = cached_screen_facts
                .filter(|_| !has_animations)
                .and_then(|cached| cached.get(&screen.name))
                .cloned()
                .unwrap_or_else(|| screen_optimization_facts(screen, module));
            (screen.name.clone(), facts)
        })
        .collect::<HashMap<_, _>>();
    let analysis_started = profile.then(Instant::now);
    let stage_started = profile.then(Instant::now);
    let (unchanged_functions, cached_function_facts) = cached_functions
        .map(|(functions, facts)| (Some(functions), Some(facts)))
        .unwrap_or((None, None));
    // Module-wide pruning runs for every lowering mode. It used to be skipped
    // whenever a dev lowering cache existed, which made a cold DevRuntime
    // compile retain unused functions/states/structs/plugins while a release
    // compile of the same source removed them. That is a mode-only semantic
    // difference in the canonical IR; cached facts are complete enough to
    // prune any module the compiler just assembled.
    {
        prune_unused_functions(
            module,
            unchanged_functions,
            cached_function_facts,
            Some(&screen_facts),
            portable_function_roots,
        );
        log_profile_elapsed("prune functions", stage_started);
        let stage_started = profile.then(Instant::now);
        prune_unused_states(module, Some(&screen_facts));
        log_profile_elapsed("prune states", stage_started);
        let stage_started = profile.then(Instant::now);
        prune_unused_structs(
            module,
            unchanged_functions,
            cached_function_facts,
            Some(&screen_facts),
        );
        log_profile_elapsed("prune structs", stage_started);
        let stage_started = profile.then(Instant::now);
        prune_unused_plugins(module, Some(&screen_facts));
        log_profile_elapsed("prune plugins", stage_started);
    }
    let stage_started = profile.then(Instant::now);
    mark_animated_presentation_reads(module, has_animations);
    log_profile_elapsed("mark animations", stage_started);
    log_profile_elapsed("reachability/animation", analysis_started);
    if let Some(before) = before {
        before.record_removed(module, recorder);
    }
    (screen_facts, !has_animations)
}

fn screen_optimization_facts(screen: &nexa_ir::Screen, module: &Module) -> ScreenOptimizationFacts {
    let declared_functions = module
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect::<HashSet<_>>();
    let declared_plugins = module
        .plugins
        .iter()
        .map(|plugin| plugin.namespace.as_str())
        .collect::<HashSet<_>>();
    let mut facts = ScreenOptimizationFacts::default();

    for state in &screen.states {
        collect_expression_function_references(
            &state.initial,
            &declared_functions,
            &mut facts.called_functions,
        );
        let mut references = HashSet::new();
        collect_expression_state_references(&state.initial, &mut references);
        facts
            .state_initializer_references
            .insert(state.name.clone(), references);
    }
    collect_node_function_references(
        &screen.body,
        &declared_functions,
        &mut facts.called_functions,
    );
    collect_node_state_references(&screen.body, &mut facts.state_references);
    collect_screen_plugin_names(screen, &declared_plugins, &mut facts.plugin_names);
    if let Some(config) = &screen.navigation_title {
        nexa_ir::walk::visit_navigation_title_config(
            config,
            &mut FunctionRefCollector {
                declared: &declared_functions,
                used: &mut facts.called_functions,
            },
        );
        collect_navigation_title_state_references(config, &mut facts.state_references);
    }
    for actions in [
        screen.on_appear.as_deref(),
        screen.on_disappear.as_deref(),
        screen.on_focus.as_deref(),
        screen.on_blur.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        collect_action_function_references(
            actions,
            &declared_functions,
            &mut facts.called_functions,
        );
        collect_action_state_references(actions, &mut facts.state_references);
    }
    collect_screen_struct_names(screen, &mut facts.struct_names);
    facts
}

fn log_profile_elapsed(stage: &str, started: Option<Instant>) {
    if let Some(started) = started {
        eprintln!(
            "Nexa optimize {stage}: {} ms",
            started.elapsed().as_millis()
        );
    }
}

#[derive(Default)]
struct OptimizationInventory {
    functions: HashSet<String>,
    locals: HashSet<String>,
    states: HashSet<String>,
    structs: HashSet<String>,
    plugins: HashSet<String>,
}

impl OptimizationInventory {
    fn capture(module: &Module) -> Self {
        let mut inventory = Self::default();
        for function in &module.functions {
            inventory.functions.insert(function.name.clone());
            for local in &function.locals {
                inventory
                    .locals
                    .insert(format!("{}::{}", function.name, local.name));
            }
        }
        for state in &module.states {
            inventory.states.insert(format!("app::{}", state.name));
        }
        for screen in &module.screens {
            for state in &screen.states {
                inventory
                    .states
                    .insert(format!("screen:{}::{}", screen.name, state.name));
            }
        }
        for component in &module.components {
            for state in &component.states {
                inventory
                    .states
                    .insert(format!("component:{}::{}", component.name, state.name));
            }
        }
        inventory.structs.extend(
            module
                .structs
                .iter()
                .map(|declaration| declaration.name.clone()),
        );
        inventory
            .plugins
            .extend(module.plugins.iter().map(|plugin| plugin.namespace.clone()));
        inventory
    }

    fn record_removed(self, module: &Module, recorder: &OptimizationRecorder) {
        let after = Self::capture(module);
        for name in self.functions.difference(&after.functions) {
            recorder.removed("functions", name.clone());
        }
        for name in self.locals.difference(&after.locals) {
            recorder.removed("functionLocals", name.clone());
        }
        for name in self.states.difference(&after.states) {
            recorder.removed("states", name.clone());
        }
        for name in self.structs.difference(&after.structs) {
            recorder.removed("structs", name.clone());
        }
        for name in self.plugins.difference(&after.plugins) {
            recorder.removed("plugins", name.clone());
        }
    }
}

fn mark_animated_presentation_reads(module: &mut Module, has_animations: bool) {
    if !has_animations {
        return;
    }

    let mut app_targets = HashSet::new();
    collect_animated_targets(&module.body, &mut app_targets);
    collect_actions_targets(
        [
            module.on_appear.as_deref(),
            module.on_disappear.as_deref(),
            module.on_active.as_deref(),
            module.on_inactive.as_deref(),
            module.on_background.as_deref(),
        ]
        .into_iter()
        .flatten(),
        &mut app_targets,
    );

    let app_state_names = module
        .states
        .iter()
        .map(|state| state.name.as_str())
        .collect::<HashSet<_>>();
    let mut screen_app_targets = HashSet::new();
    for screen in &module.screens {
        let mut targets = HashSet::new();
        collect_animated_targets(&screen.body, &mut targets);
        collect_actions_targets(
            [screen.on_appear.as_deref(), screen.on_disappear.as_deref()]
                .into_iter()
                .flatten(),
            &mut targets,
        );
        screen_app_targets.extend(
            targets
                .iter()
                .filter(|name| app_state_names.contains(name.as_str()))
                .cloned(),
        );
    }
    app_targets.extend(screen_app_targets);
    mark_nodes(&mut module.body, &app_targets);
    let mut app_reads = animated_presentation_reads(&module.body);

    for screen in &mut module.screens {
        let mut screen_targets = app_targets.clone();
        collect_animated_targets(&screen.body, &mut screen_targets);
        collect_actions_targets(
            [screen.on_appear.as_deref(), screen.on_disappear.as_deref()]
                .into_iter()
                .flatten(),
            &mut screen_targets,
        );
        mark_nodes(&mut screen.body, &screen_targets);
        let reads = animated_presentation_reads(&screen.body);
        app_reads.extend(
            reads
                .iter()
                .filter(|name| app_state_names.contains(name.as_str()))
                .cloned(),
        );
        screen_targets.retain(|name| reads.contains(name));
        filter_node_animation_targets(&mut screen.body, &screen_targets);
        for actions in [&mut screen.on_appear, &mut screen.on_disappear]
            .into_iter()
            .flatten()
        {
            filter_animation_targets(actions, &screen_targets);
        }
    }
    app_targets.retain(|name| app_reads.contains(name));
    filter_node_animation_targets(&mut module.body, &app_targets);
    for actions in [
        &mut module.on_appear,
        &mut module.on_disappear,
        &mut module.on_active,
        &mut module.on_inactive,
        &mut module.on_background,
    ]
    .into_iter()
    .flatten()
    {
        filter_animation_targets(actions, &app_targets);
    }

    for component in &mut module.components {
        let mut targets = HashSet::new();
        collect_animated_targets(&component.body, &mut targets);
        mark_nodes(&mut component.body, &targets);
        let reads = animated_presentation_reads(&component.body);
        targets.retain(|name| reads.contains(name));
        filter_node_animation_targets(&mut component.body, &targets);
    }
}

/// Avoid the module-wide animation dependency passes for the common case where
/// no `withAnimation` action can produce animated state reads. This single
/// short-circuit scan replaces multiple full walks when the module has no
/// animation targets.
fn has_with_animation_action(module: &Module) -> bool {
    struct Finder(bool);

    impl IrVisitor for Finder {
        fn visit_node(&mut self, node: &Node) {
            if !self.0 {
                walk_node_children(node, self);
            }
        }

        fn visit_expr(&mut self, expression: &Expr) {
            if !self.0 {
                walk_expr_children(expression, self);
            }
        }

        fn visit_action(&mut self, action: &Action) {
            if self.0 {
                return;
            }
            if matches!(action, Action::WithAnimation { .. }) {
                self.0 = true;
            } else {
                walk_action_children(action, self);
            }
        }
    }

    let mut finder = Finder(false);
    finder.visit_nodes(&module.body);
    if finder.0 {
        return true;
    }
    for actions in [
        module.on_appear.as_deref(),
        module.on_disappear.as_deref(),
        module.on_active.as_deref(),
        module.on_inactive.as_deref(),
        module.on_background.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        finder.visit_actions(actions);
        if finder.0 {
            return true;
        }
    }
    for screen in &module.screens {
        finder.visit_nodes(&screen.body);
        if finder.0 {
            return true;
        }
        for actions in [screen.on_appear.as_deref(), screen.on_disappear.as_deref()]
            .into_iter()
            .flatten()
        {
            finder.visit_actions(actions);
            if finder.0 {
                return true;
            }
        }
    }
    for component in &module.components {
        finder.visit_nodes(&component.body);
        if finder.0 {
            return true;
        }
    }
    false
}

fn collect_animated_targets(nodes: &[Node], targets: &mut HashSet<String>) {
    struct Collector<'a>(&'a mut HashSet<String>);
    impl IrVisitor for Collector<'_> {
        fn visit_action(&mut self, action: &Action) {
            if let Action::WithAnimation {
                animated_states, ..
            } = action
            {
                self.0.extend(animated_states.iter().cloned());
            }
            walk_action_children(action, self);
        }
    }
    Collector(targets).visit_nodes(nodes);
}

fn collect_actions_targets<'a>(
    action_groups: impl IntoIterator<Item = &'a [Action]>,
    targets: &mut HashSet<String>,
) {
    struct Collector<'a>(&'a mut HashSet<String>);
    impl IrVisitor for Collector<'_> {
        fn visit_action(&mut self, action: &Action) {
            if let Action::WithAnimation {
                animated_states, ..
            } = action
            {
                self.0.extend(animated_states.iter().cloned());
            }
            walk_action_children(action, self);
        }
    }
    let mut collector = Collector(targets);
    for actions in action_groups {
        collector.visit_actions(actions);
    }
}

fn mark_nodes(nodes: &mut Vec<Node>, targets: &HashSet<String>) {
    struct Marker<'a>(&'a HashSet<String>);
    impl IrFolder for Marker<'_> {
        fn fold_node(&mut self, node: Node) -> Option<Node> {
            match node {
                mut node @ Node::Slider { .. } => {
                    if let Node::Slider {
                        state, animated, ..
                    } = &mut node
                        && self.0.contains(state)
                    {
                        *animated = true;
                    }
                    Some(node)
                }
                node => fold_node_children(node, self),
            }
        }

        fn fold_expr(&mut self, expr: Expr) -> Expr {
            match expr {
                Expr::State(name, ty) if self.0.contains(&name) => Expr::AnimatedState(name, ty),
                expr => fold_expr_children(expr, self),
            }
        }

        fn fold_action(&mut self, action: Action) -> Option<Action> {
            Some(action)
        }
    }
    *nodes = Marker(targets).fold_nodes(std::mem::take(nodes));
}

fn animated_presentation_reads(nodes: &[Node]) -> HashSet<String> {
    struct Reads(HashSet<String>);
    impl IrVisitor for Reads {
        fn visit_node(&mut self, node: &Node) {
            if let Node::Slider { state, .. } = node {
                self.0.insert(state.clone());
            }
            nexa_ir::walk::walk_node_children(node, self);
        }

        fn visit_expr(&mut self, expr: &Expr) {
            if let Expr::AnimatedState(name, _) = expr {
                self.0.insert(name.clone());
            }
            nexa_ir::walk::walk_expr_children(expr, self);
        }
    }
    let mut reads = Reads(HashSet::new());
    reads.visit_nodes(nodes);
    reads.0
}

fn filter_node_animation_targets(nodes: &mut Vec<Node>, targets: &HashSet<String>) {
    struct Filter<'a>(&'a HashSet<String>);
    impl IrFolder for Filter<'_> {
        fn fold_expr(&mut self, expr: Expr) -> Expr {
            expr
        }

        fn fold_action(&mut self, action: Action) -> Option<Action> {
            match action {
                Action::WithAnimation {
                    animation,
                    mut animated_states,
                    actions,
                } => {
                    animated_states.retain(|name| self.0.contains(name));
                    Some(Action::WithAnimation {
                        animation,
                        animated_states,
                        actions: self.fold_actions(actions),
                    })
                }
                action => nexa_ir::walk::fold_action_children(action, self),
            }
        }
    }
    *nodes = Filter(targets).fold_nodes(std::mem::take(nodes));
}

fn filter_animation_targets(actions: &mut Vec<Action>, targets: &HashSet<String>) {
    struct Filter<'a>(&'a HashSet<String>);
    impl IrFolder for Filter<'_> {
        fn fold_expr(&mut self, expr: Expr) -> Expr {
            expr
        }

        fn fold_action(&mut self, action: Action) -> Option<Action> {
            match action {
                Action::WithAnimation {
                    animation,
                    mut animated_states,
                    actions,
                } => {
                    animated_states.retain(|name| self.0.contains(name));
                    Some(Action::WithAnimation {
                        animation,
                        animated_states,
                        actions: self.fold_actions(actions),
                    })
                }
                action => nexa_ir::walk::fold_action_children(action, self),
            }
        }
    }
    *actions = Filter(targets).fold_actions(std::mem::take(actions));
}

fn prune_unused_function_locals(function: &mut nexa_ir::Function) {
    let mut referenced = HashSet::new();
    collect_expression_state_names(&function.body, &mut referenced);
    let mut kept = Vec::with_capacity(function.locals.len());
    for local in function.locals.drain(..).rev() {
        if referenced.contains(&local.name) || !is_pure_expression(&local.initial) {
            collect_expression_state_names(&local.initial, &mut referenced);
            kept.push(local);
        }
    }
    kept.reverse();
    function.locals = kept;
}

struct StateNameCollector<'a> {
    names: &'a mut HashSet<String>,
}

impl IrVisitor for StateNameCollector<'_> {
    fn visit_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::State(name, _) | Expr::AnimatedState(name, _) => {
                self.names.insert(name.clone());
            }
            Expr::Closure { parameters, body } => {
                let mut closure_names = HashSet::new();
                let mut inner = StateNameCollector {
                    names: &mut closure_names,
                };
                inner.visit_expr(body);
                for name in closure_names {
                    if !parameters.iter().any(|parameter| parameter == &name) {
                        self.names.insert(name);
                    }
                }
                return;
            }
            _ => {}
        }
        nexa_ir::walk::walk_expr_children(expr, self);
    }
}

fn collect_expression_state_names(expression: &Expr, names: &mut HashSet<String>) {
    StateNameCollector { names }.visit_expr(expression);
}

fn is_pure_expression(expression: &Expr) -> bool {
    match expression {
        Expr::PluginEnumConstructor { arguments, .. } => arguments.iter().all(is_pure_expression),
        Expr::PluginEnumOptionalConstructor { value, .. } => is_pure_expression(value),
        Expr::Call {
            arguments,
            is_async,
            ..
        } => !is_async && arguments.iter().all(is_pure_expression),
        Expr::CollectionTransform {
            collection,
            initial,
            closure,
            ..
        } => {
            is_pure_expression(collection)
                && initial.as_deref().is_none_or(is_pure_expression)
                && is_pure_expression(closure)
        }
        Expr::CollectionUtility {
            operation,
            collection,
            start,
            end,
            ..
        } => {
            !matches!(
                operation,
                CollectionUtilityKind::Random | CollectionUtilityKind::Shuffled
            ) && is_pure_expression(collection)
                && start.as_deref().is_none_or(is_pure_expression)
                && end.as_deref().is_none_or(is_pure_expression)
        }
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            is_pure_expression(condition)
                && is_pure_expression(then_value)
                && is_pure_expression(else_value)
        }
        Expr::Selection {
            value,
            cases,
            else_value,
            ..
        } => {
            is_pure_expression(value)
                && cases
                    .iter()
                    .all(|case| is_pure_expression(&case.value) && is_pure_expression(&case.result))
                && else_value.as_deref().is_none_or(is_pure_expression)
        }
        Expr::Closure { body, .. } => is_pure_expression(body),
        Expr::LocalizedText { value, .. } => is_pure_expression(value),
        Expr::Located { expression, .. } => is_pure_expression(expression),
        // Byte conversions are pure like any other value-producing function;
        // only the platform I/O and network calls above are impure.
        Expr::BytesFromText { text } => is_pure_expression(text),
        Expr::BytesFromArray { values } => is_pure_expression(values),
        Expr::BytesCount { bytes } => is_pure_expression(bytes),
        Expr::ComponentRefCreate { .. }
        | Expr::NativeCall { .. }
        | Expr::NetworkFetch(_)
        | Expr::NetworkDownload { .. }
        | Expr::PathJoin { .. }
        | Expr::FileExists { .. }
        | Expr::FileReadText { .. }
        | Expr::FileReadBytes { .. }
        | Expr::FileWriteText { .. }
        | Expr::FileWriteBytes { .. }
        | Expr::FileDelete { .. }
        | Expr::PermissionOp { .. }
        | Expr::NavigationCanGoBack => false,
        Expr::Await(_) | Expr::TryAwait(_) | Expr::Try { .. } => false,
        Expr::Add(left, right, _)
        | Expr::Concat(left, right)
        | Expr::Arithmetic { left, right, .. }
        | Expr::Binary { left, right, .. } => is_pure_expression(left) && is_pure_expression(right),
        Expr::Contains {
            value, collection, ..
        } => is_pure_expression(value) && is_pure_expression(collection),
        Expr::Not(value) | Expr::Negate { value, .. } => is_pure_expression(value),
        Expr::ResultOk { value, .. } => is_pure_expression(value),
        Expr::ResultErr { error, .. } => is_pure_expression(error),
        Expr::Index {
            collection, index, ..
        } => is_pure_expression(collection) && is_pure_expression(index),
        Expr::Range {
            start, end, step, ..
        } => {
            is_pure_expression(start)
                && is_pure_expression(end)
                && step.as_deref().is_none_or(is_pure_expression)
        }
        Expr::Member { base, .. } => is_pure_expression(base),
        Expr::Coalesce(left, right) => is_pure_expression(left) && is_pure_expression(right),
        Expr::Array(items) | Expr::Set(items) => items.iter().all(is_pure_expression),
        Expr::Map(entries) => entries
            .iter()
            .all(|(key, value)| is_pure_expression(key) && is_pure_expression(value)),
        Expr::Pair(first, second) => is_pure_expression(first) && is_pure_expression(second),
        Expr::Triple(first, second, third) => {
            is_pure_expression(first) && is_pure_expression(second) && is_pure_expression(third)
        }
        Expr::Interpolation(parts) => parts.iter().all(|part| match part {
            nexa_ir::InterpolatedPart::Literal(_) => true,
            nexa_ir::InterpolatedPart::Value(value) => is_pure_expression(value),
        }),
        Expr::EnumPayloadValue { payload, .. } => is_pure_expression(payload),
        Expr::String(_)
        | Expr::AdaptiveColor { .. }
        | Expr::Bool(_)
        | Expr::Number { .. }
        | Expr::EnumValue { .. }
        | Expr::PluginEnumValue { .. }
        | Expr::State(_, _)
        | Expr::Local(_, _)
        | Expr::AnimatedState(_, _)
        | Expr::Null(_)
        | Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::ScreenWidth
        | Expr::ScreenHeight
        | Expr::SystemInset(_)
        | Expr::This(_)
        | Expr::Icon(_) => true,
        Expr::IconWith {
            base,
            size,
            color,
            layer_colors,
            ..
        } => {
            is_pure_expression(base)
                && !matches!(
                    size,
                    Some(nexa_ir::NumberExpression::Dynamic(expr)) if !is_pure_expression(expr)
                )
                && !matches!(
                    color,
                    Some(nexa_ir::ColorExpression::Dynamic(expr)) if !is_pure_expression(expr)
                )
                && layer_colors.iter().all(|c| {
                    !matches!(
                        c,
                        nexa_ir::ColorExpression::Dynamic(expr) if !is_pure_expression(expr)
                    )
                })
        }
        Expr::TimeCall {
            method:
                nexa_ir::TimeMethod::Now
                | nexa_ir::TimeMethod::Monotonic
                | nexa_ir::TimeMethod::Iso8601
                | nexa_ir::TimeMethod::Iso8601ToMillis,
            ..
        } => true,
        // Suspending changes when the rest of the action runs, so it is not
        // folded away.
        Expr::TimeCall { .. } | Expr::LogCall { .. } | Expr::NavigationPushForResult { .. } => {
            false
        }
    }
}

fn prune_unused_functions(
    module: &mut Module,
    unchanged_functions: Option<&HashSet<String>>,
    cached_function_facts: Option<&HashMap<String, FunctionOptimizationFacts>>,
    cached_screen_facts: Option<&HashMap<String, ScreenOptimizationFacts>>,
    portable_function_roots: Option<&HashSet<String>>,
) {
    let declared = module
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect::<HashSet<_>>();
    let mut used = HashSet::new();
    for global in &module.globals {
        collect_expression_function_references(&global.initial, &declared, &mut used);
    }
    for state in &module.states {
        collect_expression_function_references(&state.initial, &declared, &mut used);
    }
    collect_node_function_references(&module.body, &declared, &mut used);
    for widget in &module.widgets {
        collect_expression_function_references(&widget.entry_provider, &declared, &mut used);
        if let Some(placeholder) = &widget.placeholder_provider {
            collect_expression_function_references(placeholder, &declared, &mut used);
        }
        if let Some(configuration) = &widget.configuration {
            collect_expression_function_references(&configuration.default, &declared, &mut used);
        }
        collect_node_function_references(&widget.body, &declared, &mut used);
    }
    if let Some(actions) = &module.on_appear {
        collect_action_function_references(actions, &declared, &mut used);
    }
    if let Some(actions) = &module.on_disappear {
        collect_action_function_references(actions, &declared, &mut used);
    }
    for actions in module
        .on_active
        .iter()
        .chain(module.on_inactive.iter())
        .chain(module.on_background.iter())
    {
        collect_action_function_references(actions, &declared, &mut used);
    }
    if let Some(roots) = portable_function_roots {
        used.extend(
            roots
                .iter()
                .filter(|root| declared.contains(root.as_str()))
                .cloned(),
        );
    }
    for task in &module.background_tasks {
        collect_action_function_references(&task.actions, &declared, &mut used);
    }
    for screen in &module.screens {
        if let Some(facts) = cached_screen_facts.and_then(|facts| facts.get(&screen.name)) {
            used.extend(facts.called_functions.iter().cloned());
            continue;
        }
        for state in &screen.states {
            collect_expression_function_references(&state.initial, &declared, &mut used);
        }
        collect_node_function_references(&screen.body, &declared, &mut used);
        if let Some(config) = &screen.navigation_title {
            nexa_ir::walk::visit_navigation_title_config(
                config,
                &mut FunctionRefCollector {
                    declared: &declared,
                    used: &mut used,
                },
            );
        }
        if let Some(actions) = &screen.on_appear {
            collect_action_function_references(actions, &declared, &mut used);
        }
        if let Some(actions) = &screen.on_disappear {
            collect_action_function_references(actions, &declared, &mut used);
        }
        if let Some(actions) = &screen.on_focus {
            collect_action_function_references(actions, &declared, &mut used);
        }
        if let Some(actions) = &screen.on_blur {
            collect_action_function_references(actions, &declared, &mut used);
        }
    }
    for component in &module.components {
        collect_node_function_references(&component.body, &declared, &mut used);
        for method in &component.ref_methods {
            collect_expression_function_references(&method.body, &declared, &mut used);
            if let Some(actions) = &method.body_actions {
                collect_action_function_references(actions, &declared, &mut used);
            }
        }
        for actions in component
            .on_appear
            .iter()
            .chain(component.on_disappear.iter())
        {
            collect_action_function_references(actions, &declared, &mut used);
        }
        for state in &component.states {
            collect_expression_function_references(&state.initial, &declared, &mut used);
        }
    }

    let functions_by_name = module
        .functions
        .iter()
        .map(|function| (function.name.as_str(), function))
        .collect::<HashMap<_, _>>();
    let mut expanded = HashSet::with_capacity(used.len());
    let mut pending = used.iter().cloned().collect::<Vec<_>>();
    while let Some(name) = pending.pop() {
        if !expanded.insert(name.clone()) {
            continue;
        }
        let cached_facts = unchanged_functions
            .is_some_and(|functions| functions.contains(&name))
            .then(|| cached_function_facts.and_then(|facts| facts.get(&name)))
            .flatten();
        let references = if let Some(facts) = cached_facts {
            &facts.called_functions
        } else if let Some(function) = functions_by_name.get(name.as_str()) {
            let mut references = HashSet::new();
            for local in &function.locals {
                collect_expression_function_references(&local.initial, &declared, &mut references);
            }
            for initializer in &function.class_initializers {
                collect_expression_function_references(
                    &initializer.initial,
                    &declared,
                    &mut references,
                );
            }
            collect_expression_function_references(&function.body, &declared, &mut references);
            if let Some(actions) = &function.body_actions {
                collect_action_function_references(actions, &declared, &mut references);
            }
            for reference in references {
                if used.insert(reference.clone()) {
                    pending.push(reference);
                }
            }
            continue;
        } else {
            continue;
        };
        for reference in references {
            if used.insert(reference.clone()) {
                pending.push(reference.clone());
            }
        }
    }
    module
        .functions
        .retain(|function| used.contains(function.name.as_str()));
}

struct FunctionRefCollector<'a> {
    declared: &'a HashSet<&'a str>,
    used: &'a mut HashSet<String>,
}

impl IrVisitor for FunctionRefCollector<'_> {
    fn visit_expr(&mut self, expr: &Expr) {
        if let Expr::Call { name, .. } = expr
            && self.declared.contains(name.as_str())
        {
            self.used.insert(name.clone());
        }
        if let Expr::NativeCall {
            namespace,
            name,
            receiver: Some(_),
            ..
        } = expr
            && let Some(class_name) = namespace.strip_prefix("__NexaUserClass:")
        {
            let qualified = format!("{class_name}.{name}");
            if self.declared.contains(qualified.as_str()) {
                self.used.insert(qualified);
            }
        }
        nexa_ir::walk::walk_expr_children(expr, self);
    }
}

fn collect_node_function_references(
    nodes: &[Node],
    declared: &HashSet<&str>,
    used: &mut HashSet<String>,
) {
    FunctionRefCollector { declared, used }.visit_nodes(nodes);
}

fn collect_expression_function_references(
    expression: &Expr,
    declared: &HashSet<&str>,
    used: &mut HashSet<String>,
) {
    FunctionRefCollector { declared, used }.visit_expr(expression);
}

fn collect_action_function_references(
    actions: &[Action],
    declared: &HashSet<&str>,
    used: &mut HashSet<String>,
) {
    FunctionRefCollector { declared, used }.visit_actions(actions);
}

fn prune_unused_states(
    module: &mut Module,
    cached_screen_facts: Option<&HashMap<String, ScreenOptimizationFacts>>,
) {
    let mut used = HashSet::new();
    collect_node_state_references(&module.body, &mut used);
    for widget in &module.widgets {
        collect_node_state_references(&widget.body, &mut used);
        collect_expression_state_references(&widget.entry_provider, &mut used);
        if let Some(placeholder) = &widget.placeholder_provider {
            collect_expression_state_references(placeholder, &mut used);
        }
        if let Some(configuration) = &widget.configuration {
            collect_expression_state_references(&configuration.default, &mut used);
        }
    }
    if let Some(actions) = &module.on_appear {
        collect_action_state_references(actions, &mut used);
    }
    if let Some(actions) = &module.on_disappear {
        collect_action_state_references(actions, &mut used);
    }
    for actions in module
        .on_active
        .iter()
        .chain(module.on_inactive.iter())
        .chain(module.on_background.iter())
    {
        collect_action_state_references(actions, &mut used);
    }
    for screen in &module.screens {
        if let Some(facts) = cached_screen_facts.and_then(|facts| facts.get(&screen.name)) {
            used.extend(facts.state_references.iter().cloned());
            continue;
        }
        collect_node_state_references(&screen.body, &mut used);
        if let Some(actions) = &screen.on_appear {
            collect_action_state_references(actions, &mut used);
        }
        if let Some(actions) = &screen.on_disappear {
            collect_action_state_references(actions, &mut used);
        }
        if let Some(actions) = &screen.on_focus {
            collect_action_state_references(actions, &mut used);
        }
        if let Some(actions) = &screen.on_blur {
            collect_action_state_references(actions, &mut used);
        }
        if let Some(nav_title) = &screen.navigation_title {
            collect_navigation_title_state_references(nav_title, &mut used);
        }
    }
    loop {
        let previous_len = used.len();
        for screen in &module.screens {
            for state in &screen.states {
                if used.contains(&state.name) {
                    if let Some(references) = cached_screen_facts
                        .and_then(|facts| facts.get(&screen.name))
                        .and_then(|facts| facts.state_initializer_references.get(&state.name))
                    {
                        used.extend(references.iter().cloned());
                    } else {
                        collect_expression_state_references(&state.initial, &mut used);
                    }
                }
            }
        }
        if used.len() == previous_len {
            break;
        }
    }
    retain_referenced_states(&mut module.states, used.clone());
    for screen in &mut module.screens {
        retain_referenced_states(&mut screen.states, used.clone());
    }

    for component in &mut module.components {
        let mut used = HashSet::new();
        collect_node_state_references(&component.body, &mut used);
        for method in &component.ref_methods {
            collect_expression_state_references(&method.body, &mut used);
            if let Some(actions) = &method.body_actions {
                collect_action_state_references(actions, &mut used);
            }
        }
        for actions in component
            .on_appear
            .iter()
            .chain(component.on_disappear.iter())
        {
            collect_action_state_references(actions, &mut used);
        }
        retain_referenced_states(&mut component.states, used);
    }
}

fn prune_unused_structs(
    module: &mut Module,
    unchanged_functions: Option<&HashSet<String>>,
    cached_function_facts: Option<&HashMap<String, FunctionOptimizationFacts>>,
    cached_screen_facts: Option<&HashMap<String, ScreenOptimizationFacts>>,
) {
    let declarations = module
        .structs
        .iter()
        .map(|declaration| (declaration.name.as_str(), declaration))
        .collect::<std::collections::HashMap<_, _>>();
    let mut used = HashSet::new();
    for global in &module.globals {
        collect_type_struct_names(&global.ty, &mut used);
        collect_expression_struct_names(&global.initial, &mut used);
    }
    for state in &module.states {
        collect_type_struct_names(&state.ty, &mut used);
        collect_expression_struct_names(&state.initial, &mut used);
    }
    for function in &module.functions {
        let cached_facts = unchanged_functions
            .is_some_and(|functions| functions.contains(&function.name))
            .then(|| cached_function_facts.and_then(|facts| facts.get(&function.name)))
            .flatten();
        if let Some(facts) = cached_facts {
            used.extend(facts.struct_names.iter().cloned());
        } else {
            collect_function_struct_names(function, &mut used);
        }
    }
    for component in &module.components {
        for parameter in &component.parameters {
            collect_type_struct_names(&parameter.ty, &mut used);
        }
        for state in &component.states {
            collect_type_struct_names(&state.ty, &mut used);
            collect_expression_struct_names(&state.initial, &mut used);
        }
        collect_node_struct_names(&component.body, &mut used);
        for method in &component.ref_methods {
            for parameter in &method.parameters {
                collect_type_struct_names(&parameter.ty, &mut used);
            }
            collect_type_struct_names(&method.return_type, &mut used);
            for local in &method.locals {
                collect_type_struct_names(&local.ty, &mut used);
                collect_expression_struct_names(&local.initial, &mut used);
            }
            collect_expression_struct_names(&method.body, &mut used);
            if let Some(actions) = &method.body_actions {
                collect_action_struct_names(actions, &mut used);
            }
        }
        for actions in component
            .on_appear
            .iter()
            .chain(component.on_disappear.iter())
        {
            collect_action_struct_names(actions, &mut used);
        }
    }
    collect_node_struct_names(&module.body, &mut used);
    for widget in &module.widgets {
        collect_type_struct_names(&widget.entry_type, &mut used);
        collect_expression_struct_names(&widget.entry_provider, &mut used);
        if let Some(placeholder) = &widget.placeholder_provider {
            collect_expression_struct_names(placeholder, &mut used);
        }
        if let Some(configuration) = &widget.configuration {
            collect_type_struct_names(&configuration.ty, &mut used);
            collect_expression_struct_names(&configuration.default, &mut used);
        }
        collect_node_struct_names(&widget.body, &mut used);
    }
    for screen in &module.screens {
        if let Some(facts) = cached_screen_facts.and_then(|facts| facts.get(&screen.name)) {
            used.extend(facts.struct_names.iter().cloned());
        } else {
            collect_screen_struct_names(screen, &mut used);
        }
    }
    if let Some(actions) = &module.on_appear {
        collect_action_struct_names(actions, &mut used);
    }
    for task in &module.background_tasks {
        collect_action_struct_names(&task.actions, &mut used);
    }
    if let Some(actions) = &module.on_disappear {
        collect_action_struct_names(actions, &mut used);
    }
    for actions in module
        .on_active
        .iter()
        .chain(module.on_inactive.iter())
        .chain(module.on_background.iter())
    {
        collect_action_struct_names(actions, &mut used);
    }

    let mut pending = used.iter().cloned().collect::<Vec<_>>();
    let mut expanded = HashSet::new();
    while let Some(name) = pending.pop() {
        if !expanded.insert(name.clone()) {
            continue;
        }
        let Some(declaration) = declarations.get(name.as_str()) else {
            continue;
        };
        for field in &declaration.fields {
            collect_type_struct_names(&field.ty, &mut used);
        }
        pending.extend(
            used.iter()
                .filter(|name| !expanded.contains(*name))
                .cloned(),
        );
    }
    module
        .structs
        .retain(|declaration| used.contains(declaration.name.as_str()));
}

fn collect_screen_struct_names(screen: &nexa_ir::Screen, used: &mut HashSet<String>) {
    for parameter in &screen.parameters {
        collect_type_struct_names(&parameter.ty, used);
    }
    if let Some(ty) = &screen.return_type {
        collect_type_struct_names(ty, used);
    }
    for state in &screen.states {
        collect_type_struct_names(&state.ty, used);
        collect_expression_struct_names(&state.initial, used);
    }
    collect_node_struct_names(&screen.body, used);
    visit_screen_presentation(screen, &mut StructNameCollector { used });
}

fn visit_screen_presentation(screen: &nexa_ir::Screen, visitor: &mut impl IrVisitor) {
    if let Some(config) = &screen.navigation_title {
        nexa_ir::walk::visit_navigation_title_config(config, visitor);
    }
    for actions in screen
        .on_appear
        .iter()
        .chain(screen.on_disappear.iter())
        .chain(screen.on_focus.iter())
        .chain(screen.on_blur.iter())
    {
        visitor.visit_actions(actions);
    }
}

fn collect_function_struct_names(function: &Function, used: &mut HashSet<String>) {
    for parameter in &function.parameters {
        collect_type_struct_names(&parameter.ty, used);
    }
    collect_type_struct_names(&function.return_type, used);
    for local in &function.locals {
        collect_type_struct_names(&local.ty, used);
        collect_expression_struct_names(&local.initial, used);
    }
    for initializer in &function.class_initializers {
        collect_type_struct_names(&initializer.ty, used);
        collect_expression_struct_names(&initializer.initial, used);
    }
    collect_expression_struct_names(&function.body, used);
    if let Some(actions) = &function.body_actions {
        collect_action_struct_names(actions, used);
    }
}

fn collect_screen_plugin_names(
    screen: &nexa_ir::Screen,
    declared: &HashSet<&str>,
    used: &mut HashSet<String>,
) {
    let mut collector = PluginUsageCollector { declared, used };
    for state in &screen.states {
        collector.visit_expr(&state.initial);
    }
    collector.visit_nodes(&screen.body);
    visit_screen_presentation(screen, &mut collector);
}

struct PluginUsageCollector<'a> {
    declared: &'a HashSet<&'a str>,
    used: &'a mut HashSet<String>,
}

impl IrVisitor for PluginUsageCollector<'_> {
    fn visit_node(&mut self, node: &Node) {
        if let Node::NativeComponentCall { namespace, .. } = node
            && self.declared.contains(namespace.as_str())
        {
            self.used.insert(namespace.clone());
        }
        walk_node_children(node, self);
    }

    fn visit_expr(&mut self, expression: &Expr) {
        let namespace = match expression {
            Expr::NativeCall { namespace, .. }
            | Expr::PluginEnumConstructor { namespace, .. }
            | Expr::PluginEnumOptionalConstructor { namespace, .. } => Some(namespace.as_str()),
            Expr::Call {
                return_type: nexa_ir::Type::Plugin { namespace, .. },
                ..
            } => Some(namespace.as_str()),
            _ => None,
        };
        if let Some(namespace) = namespace
            && self.declared.contains(namespace)
        {
            self.used.insert(namespace.to_owned());
        }
        walk_expr_children(expression, self);
    }
}

fn prune_unused_plugins(
    module: &mut Module,
    cached_screen_facts: Option<&HashMap<String, ScreenOptimizationFacts>>,
) {
    let declared = module
        .plugins
        .iter()
        .map(|plugin| plugin.namespace.as_str())
        .collect::<HashSet<_>>();
    let mut used = cached_screen_facts
        .into_iter()
        .flat_map(|facts| facts.values())
        .flat_map(|facts| facts.plugin_names.iter().cloned())
        .collect::<HashSet<_>>();
    for screen in &module.screens {
        if !cached_screen_facts.is_some_and(|facts| facts.contains_key(&screen.name)) {
            collect_screen_plugin_names(screen, &declared, &mut used);
        }
    }
    let mut used_by_component = HashSet::new();
    let mut collect_node = |node: &nexa_ir::Node| {
        if let nexa_ir::Node::NativeComponentCall { namespace, .. } = node
            && declared.contains(namespace.as_str())
        {
            used_by_component.insert(namespace.clone());
        }
    };
    let mut collect = |expression: &Expr| match expression {
        Expr::NativeCall { namespace, .. } if declared.contains(namespace.as_str()) => {
            used.insert(namespace.clone());
        }
        Expr::Call {
            return_type: nexa_ir::Type::Plugin { namespace, .. },
            ..
        } if declared.contains(namespace.as_str()) => {
            used.insert(namespace.clone());
        }
        Expr::PluginEnumConstructor { namespace, .. }
        | Expr::PluginEnumOptionalConstructor { namespace, .. }
            if declared.contains(namespace.as_str()) =>
        {
            used.insert(namespace.clone());
        }
        _ => {}
    };
    for state in &module.states {
        nexa_ir::walk::walk_expression(&state.initial, &mut collect);
    }
    for global in &module.globals {
        nexa_ir::walk::walk_expression(&global.initial, &mut collect);
    }
    nexa_ir::walk::walk_ir(&module.body, &mut collect_node, &mut collect);
    for widget in &module.widgets {
        nexa_ir::walk::walk_expression(&widget.entry_provider, &mut collect);
        if let Some(placeholder) = &widget.placeholder_provider {
            nexa_ir::walk::walk_expression(placeholder, &mut collect);
        }
        if let Some(configuration) = &widget.configuration {
            nexa_ir::walk::walk_expression(&configuration.default, &mut collect);
        }
        nexa_ir::walk::walk_ir(&widget.body, &mut collect_node, &mut collect);
    }
    if let Some(actions) = &module.on_appear {
        nexa_ir::walk::walk_actions(actions, &mut collect);
    }
    for task in &module.background_tasks {
        nexa_ir::walk::walk_actions(&task.actions, &mut collect);
    }
    if let Some(actions) = &module.on_disappear {
        nexa_ir::walk::walk_actions(actions, &mut collect);
    }
    for actions in module
        .on_active
        .iter()
        .chain(module.on_inactive.iter())
        .chain(module.on_background.iter())
    {
        nexa_ir::walk::walk_actions(actions, &mut collect);
    }
    for component in &module.components {
        nexa_ir::walk::walk_ir(&component.body, &mut collect_node, &mut collect);
        for method in &component.ref_methods {
            nexa_ir::walk::walk_expression(&method.body, &mut collect);
            if let Some(actions) = &method.body_actions {
                nexa_ir::walk::walk_actions(actions, &mut collect);
            }
            for local in &method.locals {
                nexa_ir::walk::walk_expression(&local.initial, &mut collect);
            }
        }
        for actions in component
            .on_appear
            .iter()
            .chain(component.on_disappear.iter())
        {
            nexa_ir::walk::walk_actions(actions, &mut collect);
        }
        for state in &component.states {
            nexa_ir::walk::walk_expression(&state.initial, &mut collect);
        }
    }
    for function in &module.functions {
        for local in &function.locals {
            nexa_ir::walk::walk_expression(&local.initial, &mut collect);
        }
        nexa_ir::walk::walk_expression(&function.body, &mut collect);
        if let Some(actions) = &function.body_actions {
            nexa_ir::walk::walk_actions(actions, &mut collect);
        }
        for initializer in &function.class_initializers {
            nexa_ir::walk::walk_expression(&initializer.initial, &mut collect);
        }
    }
    used.extend(used_by_component);
    module
        .plugins
        .retain(|plugin| used.contains(plugin.namespace.as_str()));
}

fn collect_type_struct_names(ty: &nexa_ir::Type, used: &mut HashSet<String>) {
    match ty {
        nexa_ir::Type::Struct { name, fields } | nexa_ir::Type::Class { name, fields, .. } => {
            used.insert(name.clone());
            for (_, field) in fields {
                collect_type_struct_names(field, used);
            }
        }
        nexa_ir::Type::Optional(inner)
        | nexa_ir::Type::Array(inner)
        | nexa_ir::Type::Set(inner)
        | nexa_ir::Type::Signal(inner)
        | nexa_ir::Type::ComponentRefError(inner) => collect_type_struct_names(inner, used),
        nexa_ir::Type::Map(key, value)
        | nexa_ir::Type::Pair(key, value)
        | nexa_ir::Type::Result(key, value) => {
            collect_type_struct_names(key, used);
            collect_type_struct_names(value, used);
        }
        nexa_ir::Type::Triple(first, second, third) => {
            collect_type_struct_names(first, used);
            collect_type_struct_names(second, used);
            collect_type_struct_names(third, used);
        }
        nexa_ir::Type::Void
        | nexa_ir::Type::TypeParam(_)
        | nexa_ir::Type::String
        | nexa_ir::Type::Bytes
        | nexa_ir::Type::Bool
        | nexa_ir::Type::Numeric(_)
        | nexa_ir::Type::Enum(_)
        | nexa_ir::Type::Plugin { .. }
        | nexa_ir::Type::TaskHandle
        | nexa_ir::Type::ComponentRef { .. }
        | nexa_ir::Type::NetworkResponse
        | nexa_ir::Type::Icon => {}
    }
}

struct StructNameCollector<'a> {
    used: &'a mut HashSet<String>,
}

impl IrVisitor for StructNameCollector<'_> {
    fn visit_action(&mut self, action: &Action) {
        match action {
            Action::Let { ty, .. } => collect_type_struct_names(ty, self.used),
            Action::TryCatch { error_catches, .. } => {
                for arm in error_catches {
                    for (_, _, ty) in &arm.parameters {
                        collect_type_struct_names(ty, self.used);
                    }
                }
            }
            _ => {}
        }
        walk_action_children(action, self);
    }

    fn visit_expr(&mut self, expr: &Expr) {
        collect_expression_type_struct_names(expr, self.used);
        nexa_ir::walk::walk_expr_children(expr, self);
    }
}

fn collect_expression_struct_names(expression: &Expr, used: &mut HashSet<String>) {
    StructNameCollector { used }.visit_expr(expression);
}

fn collect_expression_type_struct_names(expression: &Expr, used: &mut HashSet<String>) {
    match expression {
        Expr::State(_, ty) | Expr::Local(_, ty) | Expr::AnimatedState(_, ty) | Expr::Null(ty) => {
            collect_type_struct_names(ty, used)
        }
        Expr::This(ty) => collect_type_struct_names(ty, used),
        Expr::Call { return_type, .. }
        | Expr::PluginEnumConstructor { return_type, .. }
        | Expr::PluginEnumOptionalConstructor { return_type, .. } => {
            collect_type_struct_names(return_type, used)
        }
        Expr::NativeCall { return_type, .. } => {
            collect_type_struct_names(return_type, used);
        }
        Expr::TimeCall { return_type, .. } => collect_type_struct_names(return_type, used),
        Expr::Conditional { value_type, .. } => collect_type_struct_names(value_type, used),
        Expr::Selection { value_type, .. } => collect_type_struct_names(value_type, used),
        Expr::NetworkFetch(_) | Expr::NetworkDownload { .. } => {}
        Expr::PathJoin { .. }
        | Expr::FileExists { .. }
        | Expr::FileReadText { .. }
        | Expr::FileReadBytes { .. }
        | Expr::FileWriteText { .. }
        | Expr::FileWriteBytes { .. }
        | Expr::FileDelete { .. }
        | Expr::PermissionOp { .. }
        | Expr::BytesFromText { .. }
        | Expr::BytesFromArray { .. }
        | Expr::BytesCount { .. }
        | Expr::LogCall { .. } => {}
        Expr::Index {
            collection_type,
            element_type,
            ..
        } => {
            collect_type_struct_names(collection_type, used);
            collect_type_struct_names(element_type, used);
        }
        Expr::Member {
            base_type,
            field_type,
            ..
        } => {
            collect_type_struct_names(base_type, used);
            collect_type_struct_names(field_type, used);
        }
        Expr::Contains {
            collection_type, ..
        } => collect_type_struct_names(collection_type, used),
        Expr::CollectionUtility { element_type, .. } => {
            collect_type_struct_names(element_type, used)
        }
        Expr::Located { expression, .. } => collect_expression_type_struct_names(expression, used),
        Expr::CollectionTransform { .. } | Expr::Closure { .. } | Expr::LocalizedText { .. } => {}
        Expr::String(_)
        | Expr::AdaptiveColor { .. }
        | Expr::Interpolation(_)
        | Expr::Bool(_)
        | Expr::Number { .. }
        | Expr::EnumValue { .. }
        | Expr::EnumPayloadValue { .. }
        | Expr::PluginEnumValue { .. }
        | Expr::Add(_, _, _)
        | Expr::Concat(_, _)
        | Expr::Arithmetic { .. }
        | Expr::Negate { .. }
        | Expr::Not(_)
        | Expr::Binary { .. }
        | Expr::Array(_)
        | Expr::Set(_)
        | Expr::Map(_)
        | Expr::Pair(_, _)
        | Expr::Triple(_, _, _)
        | Expr::Range { .. }
        | Expr::Coalesce(_, _)
        | Expr::Await(_)
        | Expr::TryAwait(_)
        | Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::ScreenWidth
        | Expr::ScreenHeight
        | Expr::SystemInset(_) => {}
        Expr::ComponentRefCreate { .. } => {}
        Expr::ResultOk {
            value_type,
            error_type,
            ..
        }
        | Expr::ResultErr {
            value_type,
            error_type,
            ..
        }
        | Expr::Try {
            value_type,
            error_type,
            ..
        } => {
            collect_type_struct_names(value_type, used);
            collect_type_struct_names(error_type, used);
        }
        Expr::NavigationPushForResult { result_type, .. } => {
            collect_type_struct_names(result_type, used);
        }
        Expr::Icon(_) | Expr::IconWith { .. } | Expr::NavigationCanGoBack => {}
    }
}

fn collect_node_struct_names(nodes: &[Node], used: &mut HashSet<String>) {
    StructNameCollector { used }.visit_nodes(nodes);
}

fn collect_action_struct_names(actions: &[Action], used: &mut HashSet<String>) {
    StructNameCollector { used }.visit_actions(actions);
}

fn retain_referenced_states(states: &mut Vec<nexa_ir::State>, mut used: HashSet<String>) {
    loop {
        let previous_len = used.len();
        let initializers = states
            .iter()
            .filter(|state| used.contains(&state.name))
            .map(|state| state.initial.clone())
            .collect::<Vec<_>>();
        for initializer in &initializers {
            collect_expression_state_references(initializer, &mut used);
        }
        if used.len() == previous_len {
            break;
        }
    }
    states.retain(|state| used.contains(&state.name));
}

fn collect_navigation_title_state_references(
    nav_title: &nexa_ir::NavigationTitleConfig,
    used: &mut HashSet<String>,
) {
    for expression in [
        &nav_title.title,
        &nav_title.subtitle,
        &nav_title.search_prompt,
        &nav_title.back_title,
    ]
    .into_iter()
    .flatten()
    {
        collect_expression_state_references(expression, used);
    }
    if let Some(expression) = nav_title.hide_back_button.dynamic_expr() {
        collect_expression_state_references(expression, used);
    }
    for color in [&nav_title.background, &nav_title.tint]
        .into_iter()
        .flatten()
    {
        if let nexa_ir::ColorExpression::Dynamic(expression) = color {
            collect_expression_state_references(expression, used);
        }
    }
    if let Some(searchable) = &nav_title.searchable {
        used.insert(searchable.clone());
    }
    collect_node_state_references(&nav_title.custom_content, used);
    collect_node_state_references(&nav_title.toolbars, used);
}

fn collect_node_state_references(nodes: &[Node], used: &mut HashSet<String>) {
    let mut bindings = Vec::new();
    nexa_ir::walk::walk_ir(
        nodes,
        &mut |node| match node {
            Node::Button { actions, .. } => {
                collect_action_bindings(actions, &mut bindings);
            }
            Node::Pressable {
                actions,
                double_tap_actions,
                long_press_actions,
                drag_actions,
                pinch_actions,
                pointer_actions,
                ..
            } => {
                collect_action_bindings(actions, &mut bindings);
                collect_action_bindings(double_tap_actions, &mut bindings);
                collect_action_bindings(long_press_actions, &mut bindings);
                collect_action_bindings(drag_actions, &mut bindings);
                collect_action_bindings(pinch_actions, &mut bindings);
                collect_action_bindings(pointer_actions, &mut bindings);
            }
            Node::RefreshControl { state, actions, .. } => {
                collect_action_bindings(actions, &mut bindings);
                bindings.push(state.clone());
            }
            Node::TextInput {
                state,
                actions,
                on_focus,
                on_change,
                ..
            } => {
                collect_action_bindings(actions, &mut bindings);
                if let Some(actions) = on_focus {
                    collect_action_bindings(actions, &mut bindings);
                }
                if let Some(change) = on_change {
                    collect_action_bindings(&change.actions, &mut bindings);
                }
                bindings.push(state.clone());
            }
            Node::Switch {
                state, on_change, ..
            } => {
                if let Some(change) = on_change {
                    collect_action_bindings(&change.actions, &mut bindings);
                }
                bindings.push(state.clone());
            }
            Node::AppBottomBar { state, tabs, .. } => {
                bindings.push(state.clone());
                for tab in tabs {
                    if let Some(searchable) = tab
                        .navigation_title
                        .as_ref()
                        .and_then(|nav| nav.searchable.as_ref())
                    {
                        bindings.push(searchable.clone());
                    }
                }
            }
            Node::Slider { state, .. }
            | Node::SegmentedControl { state, .. }
            | Node::Picker { state, .. }
            | Node::Dialog { state, .. }
            | Node::ConfirmationDialog { state, .. } => {
                bindings.push(state.clone());
            }
            Node::PagePager {
                state, progress, ..
            } => {
                bindings.push(state.clone());
                bindings.extend(progress.iter().cloned());
            }
            Node::PickerDate { props } => {
                bindings.extend(props.timestamp_state.iter().cloned());
                bindings.extend(props.start_timestamp_state.iter().cloned());
                bindings.extend(props.end_timestamp_state.iter().cloned());
            }
            Node::NavigationSplitView { detail_visible, .. } => {
                bindings.push(detail_visible.clone());
            }
            Node::BottomSheet {
                is_presented,
                on_dismiss,
                ..
            } => {
                bindings.extend(is_presented.iter().cloned());
                collect_action_bindings(on_dismiss, &mut bindings);
            }
            Node::KeyboardAware {
                on_show, on_hide, ..
            } => {
                for handler in [on_show, on_hide].into_iter().flatten() {
                    collect_action_bindings(&handler.actions, &mut bindings);
                }
            }
            Node::FastList { plan } => {
                if let Some(scroll_position) = plan.scroll_position() {
                    bindings.push(scroll_position.to_owned());
                }
                if let Some(actions) = plan.on_end_reached() {
                    collect_action_bindings(actions, &mut bindings);
                }
                if let Some(actions) = plan.on_scroll() {
                    collect_action_bindings(actions, &mut bindings);
                }
                if let Some(refresh) = plan.refresh() {
                    bindings.push(refresh.state.clone());
                    collect_action_bindings(&refresh.actions, &mut bindings);
                }
            }
            Node::NativeComponentCall { event_handlers, .. } => {
                for handler in event_handlers {
                    collect_action_bindings(&handler.actions, &mut bindings);
                }
            }
            _ => {}
        },
        &mut |expression| {
            collect_expression_state_references(expression, used);
        },
    );
    used.extend(bindings);
}

struct ActionBindingCollector<'a> {
    used: &'a mut Vec<String>,
}

impl IrVisitor for ActionBindingCollector<'_> {
    fn visit_action(&mut self, action: &Action) {
        match action {
            Action::Assign { name, .. } | Action::CollectionMutation { name, .. } => {
                self.used.push(name.clone());
            }
            Action::TaskLaunch {
                handle: Some(handle),
                ..
            }
            | Action::TaskCancel { handle } => self.used.push(handle.clone()),
            _ => {}
        }
        nexa_ir::walk::walk_action_children(action, self);
    }

    fn visit_expr(&mut self, expr: &Expr) {
        if let Expr::State(name, _) = expr {
            self.used.push(name.clone());
        }
        nexa_ir::walk::walk_expr_children(expr, self);
    }
}

fn collect_action_bindings(actions: &[Action], used: &mut Vec<String>) {
    ActionBindingCollector { used }.visit_actions(actions);
}

struct ActionStateRefCollector<'a> {
    used: &'a mut HashSet<String>,
}

impl IrVisitor for ActionStateRefCollector<'_> {
    fn visit_action(&mut self, action: &Action) {
        match action {
            Action::Assign { name, .. } | Action::CollectionMutation { name, .. } => {
                self.used.insert(name.clone());
            }
            Action::TaskLaunch {
                handle: Some(handle),
                ..
            }
            | Action::TaskCancel { handle } => {
                self.used.insert(handle.clone());
            }
            _ => {}
        }
        nexa_ir::walk::walk_action_children(action, self);
    }

    fn visit_expr(&mut self, expr: &Expr) {
        collect_expression_state_names(expr, self.used);
    }
}

fn collect_action_state_references(actions: &[Action], used: &mut HashSet<String>) {
    ActionStateRefCollector { used }.visit_actions(actions);
}

fn collect_expression_state_references(expression: &Expr, used: &mut HashSet<String>) {
    collect_expression_state_names(expression, used);
}

struct IrOptimizer<'a> {
    recorder: &'a OptimizationRecorder,
}

impl IrOptimizer<'_> {
    fn fold_state_initial(&mut self, state: &mut nexa_ir::State) {
        state.initial = self.fold_expr(std::mem::replace(&mut state.initial, Expr::Bool(false)));
    }

    fn fold_color(&mut self, color: nexa_ir::ColorExpression) -> nexa_ir::ColorExpression {
        match color {
            nexa_ir::ColorExpression::Dynamic(expression) => {
                nexa_ir::ColorExpression::Dynamic(Box::new(self.fold_expr(*expression)))
            }
            other => other,
        }
    }
}

impl IrFolder for IrOptimizer<'_> {
    fn fold_node(&mut self, node: Node) -> Option<Node> {
        match node {
            Node::Layout {
                kind,
                gap,
                style,
                children,
            } => {
                let gap = match gap {
                    nexa_ir::NumberExpression::Dynamic(expression) => {
                        match self.fold_expr(*expression) {
                            Expr::Number { raw, ty } => match raw.parse::<f32>() {
                                Ok(value) if value.is_finite() && value >= 0.0 => {
                                    nexa_ir::NumberExpression::Static(value)
                                }
                                _ => nexa_ir::NumberExpression::Dynamic(Box::new(Expr::Number {
                                    raw,
                                    ty,
                                })),
                            },
                            expression => nexa_ir::NumberExpression::Dynamic(Box::new(expression)),
                        }
                    }
                    value => value,
                };
                let style = self.fold_view_style(style);
                let children = self.fold_nodes(children);
                let children = hoist_nested_layouts(children, kind, &gap, &style, self.recorder);
                if children.len() == 1
                    && gap == nexa_ir::NumberExpression::Static(0.0)
                    && is_plain_style(&style)
                {
                    self.recorder.simplified_layout();
                    return children.into_iter().next();
                }
                Some(Node::Layout {
                    kind,
                    gap,
                    style,
                    children,
                })
            }
            Node::ContentUnavailable {
                title,
                icon,
                description,
                title_color,
                description_color,
                icon_tint,
                background,
            } => Some(Node::ContentUnavailable {
                title: self.fold_expr(title),
                icon,
                description: description.map(|value| self.fold_expr(value)),
                title_color: title_color.map(|value| self.fold_color(value)),
                description_color: description_color.map(|value| self.fold_color(value)),
                icon_tint: icon_tint.map(|value| self.fold_color(value)),
                background: background.map(|value| self.fold_color(value)),
            }),
            Node::Button {
                label,
                icon,
                loading,
                disabled,
                style,
                size,
                shape,
                tint,
                glass,
                accessibility_label,
                actions,
            } => Some(Node::Button {
                label: self.fold_expr(label),
                icon,
                loading: loading.and_then(|loading| match loading {
                    nexa_ir::BoolExpression::Static(false) => None,
                    nexa_ir::BoolExpression::Static(true) => {
                        Some(nexa_ir::BoolExpression::Static(true))
                    }
                    nexa_ir::BoolExpression::Dynamic(expr) => match self.fold_expr(*expr) {
                        Expr::Bool(false) => None,
                        Expr::Bool(true) => Some(nexa_ir::BoolExpression::Static(true)),
                        expr => Some(nexa_ir::BoolExpression::Dynamic(Box::new(expr))),
                    },
                }),
                disabled: disabled.and_then(|disabled| match disabled {
                    nexa_ir::BoolExpression::Static(false) => None,
                    nexa_ir::BoolExpression::Static(true) => {
                        Some(nexa_ir::BoolExpression::Static(true))
                    }
                    nexa_ir::BoolExpression::Dynamic(expr) => match self.fold_expr(*expr) {
                        Expr::Bool(false) => None,
                        Expr::Bool(true) => Some(nexa_ir::BoolExpression::Static(true)),
                        expr => Some(nexa_ir::BoolExpression::Dynamic(Box::new(expr))),
                    },
                }),
                style,
                size,
                shape,
                tint: tint.map(|tint| match tint {
                    nexa_ir::ColorExpression::Dynamic(color) => {
                        nexa_ir::ColorExpression::Dynamic(Box::new(self.fold_expr(*color)))
                    }
                    other => other,
                }),
                glass,
                accessibility_label: accessibility_label
                    .map(|label| Box::new(self.fold_expr(*label))),
                actions: self.fold_actions(actions),
            }),
            Node::If {
                condition,
                then_body,
                else_body,
                transition,
                transition_animation,
            } => {
                let condition = self.fold_expr(condition);
                let then_body = self.fold_nodes(then_body);
                let else_body = else_body.map(|body| self.fold_nodes(body));
                match condition {
                    Expr::Bool(true) => {
                        self.recorder.constant_branch_removed();
                        collapse_nodes(then_body)
                    }
                    Expr::Bool(false) => {
                        self.recorder.constant_branch_removed();
                        collapse_nodes(else_body.unwrap_or_default())
                    }
                    condition => Some(Node::If {
                        condition,
                        then_body,
                        else_body,
                        transition,
                        transition_animation,
                    }),
                }
            }
            Node::NavigationLink {
                destination,
                arguments,
                guard,
                presentation,
                detents,
                transition,
                animation,
                children,
            } => Some(Node::NavigationLink {
                destination,
                arguments: arguments
                    .into_iter()
                    .map(|arg| self.fold_expr(arg))
                    .collect(),
                guard: guard.and_then(|guard| match guard {
                    nexa_ir::BoolExpression::Static(true) => None,
                    nexa_ir::BoolExpression::Static(false) => {
                        Some(nexa_ir::BoolExpression::Static(false))
                    }
                    nexa_ir::BoolExpression::Dynamic(expr) => match self.fold_expr(*expr) {
                        Expr::Bool(true) => None,
                        Expr::Bool(false) => Some(nexa_ir::BoolExpression::Static(false)),
                        expr => Some(nexa_ir::BoolExpression::Dynamic(Box::new(expr))),
                    },
                }),
                presentation,
                detents,
                transition,
                animation,
                children: self.fold_nodes(children),
            }),
            Node::NavigationSplitView {
                detail_visible,
                sidebar,
                detail,
            } => Some(Node::NavigationSplitView {
                detail_visible,
                sidebar: self.fold_nodes(sidebar),
                detail: self.fold_nodes(detail),
            }),
            other => fold_node_children(other, self),
        }
    }

    fn fold_actions(&mut self, actions: Vec<Action>) -> Vec<Action> {
        let mut optimized = Vec::with_capacity(actions.len());
        for action in actions {
            match action {
                Action::If {
                    condition,
                    then_branch,
                    else_branch,
                } => {
                    let condition = self.fold_expr(condition);
                    let then_branch = self.fold_actions(then_branch);
                    let else_branch = else_branch.map(|branch| self.fold_actions(branch));
                    match condition {
                        Expr::Bool(true) => {
                            self.recorder.constant_branch_removed();
                            optimized.extend(then_branch);
                        }
                        Expr::Bool(false) => {
                            self.recorder.constant_branch_removed();
                            optimized.extend(else_branch.unwrap_or_default());
                        }
                        condition => optimized.push(Action::If {
                            condition,
                            then_branch,
                            else_branch,
                        }),
                    }
                }
                other => {
                    if let Some(action) = self.fold_action(other) {
                        optimized.push(action);
                    }
                }
            }
        }
        optimized
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        let folded = fold_expr_children(expr, self);
        fold_expression_rules(folded, self.recorder)
    }
}

/// Shares a `when` body only when all branches retain the same view tree and
/// every difference can be represented as a typed value selection. Run during
/// semantic lowering so the AOT and incremental DevRuntime paths share it.
pub(crate) fn factor_when_node(node: &Node, pure_functions: &HashSet<String>) -> Option<Node> {
    let Node::When {
        value,
        cases,
        else_body,
        transition: None,
        transition_animation: None,
    } = node
    else {
        return None;
    };
    if cases.len() + usize::from(else_body.is_some()) < 2
        || !is_safe_when_selector(value, pure_functions)
    {
        return None;
    }

    let mut references = HashSet::new();
    let mut row_bindings = HashSet::new();
    let mut has_branch_lifecycle = false;
    nexa_ir::walk::walk_ir(
        std::slice::from_ref(node),
        &mut |child| match child {
            Node::OnAppear { .. }
            | Node::OnDisappear { .. }
            | Node::OnFocus { .. }
            | Node::OnBlur { .. }
            | Node::OnActive { .. }
            | Node::OnInactive { .. }
            | Node::OnBackground { .. }
            | Node::NavigationStack { .. }
            | Node::NavigationSplitView { .. }
            | Node::AppBottomBar { .. } => {
                has_branch_lifecycle = true;
            }
            Node::ForEach { item, index, .. } => {
                row_bindings.extend([item.clone(), index.clone()]);
            }
            Node::FastList { plan } => match plan.as_ref() {
                nexa_ir::ListPlan::Count { common, .. } => {
                    row_bindings.insert(common.index.clone());
                }
                nexa_ir::ListPlan::Items { item, common, .. } => {
                    row_bindings.extend([item.clone(), common.index.clone()]);
                }
                nexa_ir::ListPlan::Sections {
                    section,
                    item,
                    common,
                    ..
                } => {
                    row_bindings.extend([section.clone(), item.clone(), common.index.clone()]);
                }
            },
            _ => {}
        },
        &mut |expression| {
            if let Expr::Local(name, _) | Expr::State(name, _) | Expr::AnimatedState(name, _) =
                expression
            {
                references.insert(name.clone());
            }
        },
    );
    // Separate branches can own independent navigation state and lifecycle callbacks.
    if has_branch_lifecycle {
        return None;
    }
    let binding = (0..)
        .map(|index| format!("nexaWhenSelector{index}"))
        .find(|name| !references.contains(name) && !row_bindings.contains(name))?;
    let value_type = expression_type_for_factoring(value)?;
    let local = Expr::Local(binding.clone(), value_type.clone());
    let mut source_bodies = cases
        .iter()
        .map(|case| serde_json::to_value(&case.body).ok())
        .collect::<Option<Vec<_>>>()?;
    if let Some(else_body) = else_body {
        source_bodies.push(serde_json::to_value(else_body).ok()?);
    }
    let case_values = cases
        .iter()
        .map(|case| case.value.clone())
        .collect::<Vec<_>>();
    let (merged, changed) = merge_branch_values(
        &source_bodies,
        &local,
        &case_values,
        else_body.is_some(),
        None,
    )?;
    let children: Vec<Node> = serde_json::from_value(merged).ok()?;
    if children.is_empty() {
        return None;
    }
    Some(Node::SelectionScope {
        binding: changed.then_some(binding),
        selector: value.clone(),
        value_type,
        children,
    })
}

fn merge_branch_values(
    values: &[serde_json::Value],
    selector: &Expr,
    case_values: &[Expr],
    has_else: bool,
    field: Option<&str>,
) -> Option<(serde_json::Value, bool)> {
    let first = values.first()?;
    if values.iter().all(|value| value == first) {
        return Some((first.clone(), false));
    }
    if values.len() != case_values.len() + usize::from(has_else) {
        return None;
    }

    if let Some((results, value_type)) = property_selection_values(values, field) {
        let selection = selection_json(selector, case_values, has_else, results, value_type)?;
        return Some((serde_json::json!({ "Dynamic": selection }), true));
    }

    if let Some(expressions) = values
        .iter()
        .map(|value| serde_json::from_value::<Expr>(value.clone()).ok())
        .collect::<Option<Vec<_>>>()
    {
        let value_type = expression_type_for_factoring(expressions.first()?)?;
        if !is_supported_selection_type(&value_type)
            || expressions.iter().any(|expression| {
                expression_type_for_factoring(expression).as_ref() != Some(&value_type)
            })
        {
            return None;
        }
        return selection_json(selector, case_values, has_else, expressions, value_type)
            .map(|value| (value, true));
    }

    match first {
        serde_json::Value::Array(first_items) => {
            if values.iter().any(|value| {
                value
                    .as_array()
                    .is_none_or(|items| items.len() != first_items.len())
            }) {
                return None;
            }
            let mut merged_items = Vec::with_capacity(first_items.len());
            let mut changed = false;
            for index in 0..first_items.len() {
                let children = values
                    .iter()
                    .map(|value| value.as_array()?.get(index).cloned())
                    .collect::<Option<Vec<_>>>()?;
                let (merged, child_changed) =
                    merge_branch_values(&children, selector, case_values, has_else, None)?;
                merged_items.push(merged);
                changed |= child_changed;
            }
            Some((serde_json::Value::Array(merged_items), changed))
        }
        serde_json::Value::Object(first_fields) => {
            let fields = values
                .iter()
                .map(serde_json::Value::as_object)
                .collect::<Option<Vec<_>>>()?;
            if fields.iter().any(|fields| {
                fields.len() != first_fields.len()
                    || fields.keys().any(|key| !first_fields.contains_key(key))
            }) {
                return None;
            }
            let mut merged_fields = serde_json::Map::new();
            let mut changed = false;
            for key in first_fields.keys() {
                let children = fields
                    .iter()
                    .map(|fields| fields.get(key).cloned())
                    .collect::<Option<Vec<_>>>()?;
                if branch_metadata_key(key) && children.iter().any(|child| child != &children[0]) {
                    return None;
                }
                let (merged, child_changed) =
                    merge_branch_values(&children, selector, case_values, has_else, Some(key))?;
                merged_fields.insert(key.clone(), merged);
                changed |= child_changed;
            }
            Some((serde_json::Value::Object(merged_fields), changed))
        }
        _ => None,
    }
}

// PropertyValue is untagged with respect to T on the wire. Inspect the literal
// payload or the type of the dynamic expression before attempting a merge.
fn property_selection_values(
    values: &[serde_json::Value],
    field: Option<&str>,
) -> Option<(Vec<Expr>, Type)> {
    let literal_type = |value: &serde_json::Value| {
        if value.is_boolean() {
            Some(Type::Bool)
        } else if value.is_f64() {
            Some(Type::Numeric(NumericType::Float64))
        } else if value.is_i64() || value.is_u64() {
            match field? {
                "line_limit" | "long_press_duration_ms" | "max_length" | "z_index" => {
                    Some(Type::Numeric(NumericType::Int32))
                }
                "minimum" | "maximum" => Some(Type::Numeric(NumericType::Int64)),
                _ => None,
            }
        } else if value.is_string() {
            Some(Type::String)
        } else if value.get("Fixed").is_some() {
            Some(Type::Numeric(NumericType::Float64))
        } else if serde_json::from_value::<nexa_ir::ColorValue>(value.clone()).is_ok() {
            Some(Type::String)
        } else {
            None
        }
    };
    let value_type = values.iter().find_map(|value| {
        if let Some(dynamic) = value.get("Dynamic") {
            expression_type_for_factoring(&serde_json::from_value(dynamic.clone()).ok()?)
        } else {
            literal_type(value.get("Static")?)
        }
    })?;
    if !matches!(value_type, Type::Bool | Type::String | Type::Numeric(_)) {
        return None;
    }
    let results = values
        .iter()
        .map(|value| {
            let object = value.as_object()?;
            if object.len() != 1 {
                return None;
            }
            if let Some(dynamic) = object.get("Dynamic") {
                let expression = serde_json::from_value(dynamic.clone()).ok()?;
                return (expression_type_for_factoring(&expression)? == value_type)
                    .then_some(expression);
            }
            let literal = object.get("Static")?;
            match &value_type {
                Type::Bool => literal.as_bool().map(Expr::Bool),
                Type::String => literal
                    .as_str()
                    .map(|value| Expr::String(value.to_owned()))
                    .or_else(|| {
                        color_as_hex_expression(&nexa_ir::ColorExpression::Static(
                            serde_json::from_value(literal.clone()).ok()?,
                        ))
                    }),
                Type::Numeric(ty) => {
                    let number = literal.get("Fixed").unwrap_or(literal).as_number()?;
                    if !matches!(ty, NumericType::Float32 | NumericType::Float64) && number.is_f64()
                    {
                        return None;
                    }
                    Some(Expr::Number {
                        raw: number.to_string(),
                        ty: *ty,
                    })
                }
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()?;
    Some((results, value_type))
}

fn selection_json(
    selector: &Expr,
    case_values: &[Expr],
    has_else: bool,
    results: Vec<Expr>,
    value_type: Type,
) -> Option<serde_json::Value> {
    if results.len() != case_values.len() + usize::from(has_else) {
        return None;
    }
    let else_value = if has_else {
        Some(Box::new(results.last()?.clone()))
    } else {
        None
    };
    let cases = case_values
        .iter()
        .cloned()
        .zip(results.into_iter().take(case_values.len()))
        .map(|(value, result)| SelectionCase {
            value,
            result,
            binding: None,
        })
        .collect();
    serde_json::to_value(Expr::Selection {
        value: Box::new(selector.clone()),
        cases,
        else_value,
        value_type,
    })
    .ok()
}

fn color_as_hex_expression(color: &nexa_ir::ColorExpression) -> Option<Expr> {
    match color {
        nexa_ir::ColorExpression::Dynamic(expression)
            if expression_type_for_factoring(expression).as_ref() == Some(&Type::String) =>
        {
            Some((**expression).clone())
        }
        nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Static(color)) => {
            let alpha = (color.alpha != u8::MAX).then(|| format!("{:02X}", color.alpha));
            Some(Expr::String(format!(
                "#{:02X}{:02X}{:02X}{}",
                color.red,
                color.green,
                color.blue,
                alpha.unwrap_or_default()
            )))
        }
        // Adaptive colors depend on the platform color scheme. A typed dynamic
        // string does not carry that environment, so keep these branches.
        nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Adaptive { .. })
        | nexa_ir::ColorExpression::Dynamic(_) => None,
    }
}

fn expression_type_for_factoring(expression: &Expr) -> Option<Type> {
    Some(match expression {
        Expr::String(_)
        | Expr::AdaptiveColor { .. }
        | Expr::Interpolation(_)
        | Expr::Concat(_, _)
        | Expr::LocalizedText { .. } => Type::String,
        Expr::Bool(_)
        | Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::Not(_)
        | Expr::Binary { .. }
        | Expr::Contains { .. }
        | Expr::FileExists { .. } => Type::Bool,
        Expr::Number { ty, .. }
        | Expr::Add(_, _, ty)
        | Expr::Arithmetic { ty, .. }
        | Expr::Negate { ty, .. } => Type::Numeric(*ty),
        Expr::State(_, ty)
        | Expr::Local(_, ty)
        | Expr::AnimatedState(_, ty)
        | Expr::This(ty)
        | Expr::Null(ty) => ty.clone(),
        Expr::EnumValue { enum_name, .. } | Expr::EnumPayloadValue { enum_name, .. } => {
            Type::Enum(enum_name.clone())
        }
        Expr::PluginEnumConstructor { return_type, .. }
        | Expr::PluginEnumOptionalConstructor { return_type, .. }
        | Expr::Call { return_type, .. }
        | Expr::NativeCall { return_type, .. }
        | Expr::TimeCall { return_type, .. } => return_type.clone(),
        Expr::Conditional { value_type, .. } | Expr::Selection { value_type, .. } => {
            value_type.clone()
        }
        Expr::Member { field_type, .. } => field_type.clone(),
        Expr::Index { element_type, .. } => element_type.clone(),
        Expr::Located { expression, .. } => return expression_type_for_factoring(expression),
        _ => return None,
    })
}

fn is_supported_selection_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::String | Type::Bool | Type::Numeric(_) | Type::Enum(_)
    )
}

fn is_safe_when_selector(expression: &Expr, pure_functions: &HashSet<String>) -> bool {
    expression_type_for_factoring(expression).is_some_and(|ty| is_supported_selection_type(&ty))
        && is_safe_selector_operand(expression, pure_functions)
}

fn is_safe_selector_operand(expression: &Expr, pure_functions: &HashSet<String>) -> bool {
    match expression {
        Expr::State(_, _)
        | Expr::Local(_, _)
        | Expr::String(_)
        | Expr::Bool(_)
        | Expr::Number { .. }
        | Expr::EnumValue { .. } => true,
        Expr::Located { expression, .. } => is_safe_selector_operand(expression, pure_functions),
        Expr::EnumPayloadValue { payload, .. } => is_safe_selector_operand(payload, pure_functions),
        Expr::Member { base, .. } => is_safe_selector_operand(base, pure_functions),
        Expr::Arithmetic { left, right, .. }
        | Expr::Add(left, right, _)
        | Expr::Concat(left, right)
        | Expr::Binary { left, right, .. } => {
            is_safe_selector_operand(left, pure_functions)
                && is_safe_selector_operand(right, pure_functions)
        }
        Expr::Negate { value, .. } | Expr::Not(value) => {
            is_safe_selector_operand(value, pure_functions)
        }
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            is_safe_selector_operand(condition, pure_functions)
                && is_safe_selector_operand(then_value, pure_functions)
                && is_safe_selector_operand(else_value, pure_functions)
        }
        Expr::Call {
            name,
            arguments,
            is_async: false,
            is_throwing: false,
            ..
        } => {
            pure_functions.contains(name)
                && arguments
                    .iter()
                    .all(|argument| is_safe_selector_operand(argument, pure_functions))
        }
        _ => false,
    }
}

fn branch_metadata_key(key: &str) -> bool {
    matches!(
        key,
        "actions"
            | "event_handlers"
            | "double_tap_actions"
            | "long_press_actions"
            | "drag_actions"
            | "pinch_actions"
            | "on_dismiss"
            | "SelectionScope"
            | "When"
            | "collection"
            | "condition"
            | "destination"
            | "transition"
            | "transition_animation"
            | "animation"
            | "on_appear"
            | "on_disappear"
            | "on_active"
            | "on_inactive"
            | "on_background"
            | "on_focus"
            | "on_blur"
            | "refresh"
            | "swipe_actions"
            | "component_ref"
    )
}

/// Normalize typed effects before either AOT or the incremental DevRuntime
/// cache can take ownership of a component body.
pub(crate) fn normalize_view_effects(effects: &mut ViewEffects, target: Target) {
    if !effects.has_modifiers() {
        return;
    }
    let recorder = OptimizationRecorder::default();
    IrOptimizer {
        recorder: &recorder,
    }
    .fold_view_effects(effects);

    // Compose's layers affect redraw isolation even at identity values.
    // Preserve the authored modifier topology there and in portable IR.
    if target != Target::Swift {
        return;
    }
    let is_identity_number = |value: Option<&nexa_ir::NumberExpression>, expected: f32| match value
    {
        Some(nexa_ir::NumberExpression::Static(v)) => *v == expected,
        Some(nexa_ir::NumberExpression::Dynamic(expr)) => {
            is_numeric_value(Some(expr), f64::from(expected))
        }
        None => true,
    };
    if is_identity_number(effects.scale.as_ref(), 1.0)
        && is_identity_number(effects.scale_y.as_ref(), 1.0)
    {
        effects.scale = None;
        effects.scale_y = None;
    }
    if is_identity_number(effects.offset_y.as_ref(), 0.0) {
        effects.offset_y = None;
    }
    if is_identity_number(effects.rotation.as_ref(), 0.0) {
        effects.rotation = None;
    }
    if is_identity_number(effects.blur.as_ref(), 0.0) {
        effects.blur = None;
    }
}

fn is_numeric_value(expression: Option<&Expr>, value: f64) -> bool {
    expression
        .and_then(numeric_constant)
        .and_then(|(raw, ty)| match ty {
            NumericType::Float32 => raw.parse::<f32>().ok().map(f64::from),
            _ => raw.parse::<f64>().ok(),
        })
        == Some(value)
}

fn collapse_nodes(nodes: Vec<Node>) -> Option<Node> {
    match nodes.len() {
        0 => None,
        1 => nodes.into_iter().next(),
        _ => Some(Node::Layout {
            kind: LayoutKind::Column,
            gap: nexa_ir::NumberExpression::Static(0.0),
            style: ViewStyle::default(),
            children: nodes,
        }),
    }
}

/// Whether a layout style contributes nothing of its own.
///
/// A style with an alignment positions its children on the cross axis, and a
/// style with modifiers draws something the layout is responsible for. Folding
/// a layout whose style is neither moves the grandchildren up one level, which
/// is only invisible when the layout they are moving out of was itself
/// invisible.
fn is_plain_style(style: &ViewStyle) -> bool {
    style.alignment.is_none()
        && style.horizontal_arrangement.is_none()
        && style.marquee.is_none()
        && !style.has_modifiers()
}

/// Hoists any child layout that `parent` exactly subsumes.
///
/// `Column { spacing: s, A, Column { spacing: s, B, C }, D }` places B and C
/// at exactly the offsets `Column { spacing: s, A, B, C, D }` does, so the
/// inner column is a view both layout engines measure for nothing. Requiring
/// equal spacings is what makes that identity hold: an inner layout with a
/// different spacing produces non-uniform gaps that no single spacing value
/// reproduces, so those stay nested.
///
/// Both layouts must also be plain. The inner one because its alignment would
/// be lost, and the outer one because its alignment would otherwise start
/// applying to the grandchildren instead of to the layout they are leaving.
fn hoist_nested_layouts(
    children: Vec<Node>,
    kind: LayoutKind,
    spacing: &nexa_ir::NumberExpression,
    style: &ViewStyle,
    recorder: &OptimizationRecorder,
) -> Vec<Node> {
    if !is_plain_style(style) {
        return children;
    }
    let mut hoisted: Vec<Node> = Vec::with_capacity(children.len());
    for child in children {
        match child {
            Node::Layout {
                kind: child_kind,
                gap,
                style,
                children,
            } if child_kind == kind && &gap == spacing && is_plain_style(&style) => {
                recorder.simplified_layout();
                hoisted.extend(children);
            }
            child => hoisted.push(child),
        }
    }
    hoisted
}

fn fold_expression_rules(expression: Expr, recorder: &OptimizationRecorder) -> Expr {
    match expression {
        Expr::Not(value) => match *value {
            Expr::Bool(value) => {
                recorder.constant_fold("not");
                Expr::Bool(!value)
            }
            value => Expr::Not(Box::new(value)),
        },
        Expr::Binary { op, left, right } => match (op, &*left, &*right) {
            (BinaryOp::And, Expr::Bool(false), _) => {
                recorder.constant_fold("binary");
                Expr::Bool(false)
            }
            (BinaryOp::And, Expr::Bool(true), _) => {
                recorder.constant_fold("binary");
                *right
            }
            (BinaryOp::Or, Expr::Bool(true), _) => {
                recorder.constant_fold("binary");
                Expr::Bool(true)
            }
            (BinaryOp::Or, Expr::Bool(false), _) => {
                recorder.constant_fold("binary");
                *right
            }
            _ => match evaluate_binary(op, &left, &right) {
                Some(folded) => {
                    recorder.constant_fold("binary");
                    folded
                }
                None => Expr::Binary { op, left, right },
            },
        },
        Expr::Contains {
            value,
            collection,
            collection_type,
        } => match evaluate_contains(&value, &collection, &collection_type) {
            Some(folded) => {
                recorder.constant_fold("contains");
                folded
            }
            None => Expr::Contains {
                value,
                collection,
                collection_type,
            },
        },
        Expr::Add(left, right, ty) => match fold_numeric_add(&left, &right, ty) {
            Some(folded) => {
                recorder.constant_fold("add");
                folded
            }
            None => Expr::Add(left, right, ty),
        },
        Expr::Concat(left, right) => match (&*left, &*right) {
            (Expr::String(left), Expr::String(right)) => {
                recorder.constant_fold("concat");
                Expr::String(format!("{left}{right}"))
            }
            _ => Expr::Concat(left, right),
        },
        Expr::Arithmetic {
            op,
            left,
            right,
            ty,
        } => match fold_numeric_arithmetic(&left, &right, op, ty) {
            Some(folded) => {
                recorder.constant_fold("arithmetic");
                folded
            }
            None => Expr::Arithmetic {
                op,
                left,
                right,
                ty,
            },
        },
        Expr::Negate { value, ty } => match fold_numeric_negate(&value, ty) {
            Some(folded) => {
                recorder.constant_fold("negate");
                folded
            }
            None => Expr::Negate { value, ty },
        },
        Expr::Coalesce(left, right) => {
            if matches!(*left, Expr::Null(_)) {
                recorder.constant_fold("coalesce");
                *right
            } else {
                Expr::Coalesce(left, right)
            }
        }
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            value_type,
        } => match *condition {
            Expr::Bool(true) => {
                recorder.constant_fold("conditional");
                *then_value
            }
            Expr::Bool(false) => {
                recorder.constant_fold("conditional");
                *else_value
            }
            condition => Expr::Conditional {
                condition: Box::new(condition),
                then_value,
                else_value,
                value_type,
            },
        },
        expression => expression,
    }
}

fn fold_numeric_arithmetic(
    left: &Expr,
    right: &Expr,
    op: ArithmeticOp,
    ty: NumericType,
) -> Option<Expr> {
    let (left_raw, left_ty) = numeric_constant(left)?;
    let (right_raw, right_ty) = numeric_constant(right)?;
    if left_ty != ty || right_ty != ty {
        return None;
    }
    let raw = match ty {
        NumericType::Int8 | NumericType::Int16 | NumericType::Int32 | NumericType::Int64 => {
            let left = left_raw.parse::<i128>().ok()?;
            let right = right_raw.parse::<i128>().ok()?;
            let value = match op {
                ArithmeticOp::Subtract => left - right,
                ArithmeticOp::Multiply => left * right,
                ArithmeticOp::Divide if right != 0 => left / right,
                ArithmeticOp::Remainder if right != 0 => left % right,
                ArithmeticOp::Divide | ArithmeticOp::Remainder => return None,
            };
            wrap_signed(value, numeric_bit_width(ty)?).to_string()
        }
        NumericType::UInt8 | NumericType::UInt16 | NumericType::UInt32 | NumericType::UInt64 => {
            let left = left_raw.parse::<u128>().ok()?;
            let right = right_raw.parse::<u128>().ok()?;
            let value = match op {
                ArithmeticOp::Subtract => left.wrapping_sub(right),
                ArithmeticOp::Multiply => left.wrapping_mul(right),
                ArithmeticOp::Divide if right != 0 => left / right,
                ArithmeticOp::Remainder if right != 0 => left % right,
                ArithmeticOp::Divide | ArithmeticOp::Remainder => return None,
            };
            wrap_unsigned(value, numeric_bit_width(ty)?).to_string()
        }
        NumericType::Float32 => {
            let left = left_raw.parse::<f32>().ok()?;
            let right = right_raw.parse::<f32>().ok()?;
            let value = match op {
                ArithmeticOp::Subtract => left - right,
                ArithmeticOp::Multiply => left * right,
                ArithmeticOp::Divide => left / right,
                ArithmeticOp::Remainder => left % right,
            };
            if !value.is_finite() {
                return None;
            }
            value.to_string()
        }
        NumericType::Float64 => {
            let left = left_raw.parse::<f64>().ok()?;
            let right = right_raw.parse::<f64>().ok()?;
            let value = match op {
                ArithmeticOp::Subtract => left - right,
                ArithmeticOp::Multiply => left * right,
                ArithmeticOp::Divide => left / right,
                ArithmeticOp::Remainder => left % right,
            };
            if !value.is_finite() {
                return None;
            }
            value.to_string()
        }
    };
    if raw.contains('e') || raw.contains('E') {
        return None;
    }
    Some(Expr::Number { raw, ty })
}

fn fold_numeric_negate(value: &Expr, ty: NumericType) -> Option<Expr> {
    let (raw, value_ty) = numeric_constant(value)?;
    if value_ty != ty {
        return None;
    }
    let raw = match ty {
        NumericType::Int8 | NumericType::Int16 | NumericType::Int32 | NumericType::Int64 => {
            let value = raw.parse::<i128>().ok()?.wrapping_neg();
            wrap_signed(value, numeric_bit_width(ty)?).to_string()
        }
        NumericType::UInt8 | NumericType::UInt16 | NumericType::UInt32 | NumericType::UInt64 => {
            let value = raw.parse::<u128>().ok()?.wrapping_neg();
            wrap_unsigned(value, numeric_bit_width(ty)?).to_string()
        }
        NumericType::Float32 => {
            let value = -raw.parse::<f32>().ok()?;
            if !value.is_finite() {
                return None;
            }
            value.to_string()
        }
        NumericType::Float64 => {
            let value = -raw.parse::<f64>().ok()?;
            if !value.is_finite() {
                return None;
            }
            value.to_string()
        }
    };
    if raw.contains('e') || raw.contains('E') {
        return None;
    }
    Some(Expr::Number { raw, ty })
}

fn numeric_constant(expression: &Expr) -> Option<(&str, NumericType)> {
    match expression {
        Expr::Number { raw, ty } => Some((raw, *ty)),
        _ => None,
    }
}

fn numeric_bit_width(ty: NumericType) -> Option<u32> {
    match ty {
        NumericType::Int8 | NumericType::UInt8 => Some(8),
        NumericType::Int16 | NumericType::UInt16 => Some(16),
        NumericType::Int32 | NumericType::UInt32 => Some(32),
        NumericType::Int64 | NumericType::UInt64 => Some(64),
        NumericType::Float32 | NumericType::Float64 => None,
    }
}

fn fold_numeric_add(left: &Expr, right: &Expr, ty: NumericType) -> Option<Expr> {
    let Expr::Number {
        raw: left_raw,
        ty: left_ty,
    } = left
    else {
        return None;
    };
    let Expr::Number {
        raw: right_raw,
        ty: right_ty,
    } = right
    else {
        return None;
    };
    if *left_ty != ty || *right_ty != ty {
        return None;
    }
    let raw = match ty {
        NumericType::Int8 => wrap_signed(
            left_raw.parse::<i128>().ok()? + right_raw.parse::<i128>().ok()?,
            8,
        )
        .to_string(),
        NumericType::Int16 => wrap_signed(
            left_raw.parse::<i128>().ok()? + right_raw.parse::<i128>().ok()?,
            16,
        )
        .to_string(),
        NumericType::Int32 => wrap_signed(
            left_raw.parse::<i128>().ok()? + right_raw.parse::<i128>().ok()?,
            32,
        )
        .to_string(),
        NumericType::Int64 => wrap_signed(
            left_raw.parse::<i128>().ok()? + right_raw.parse::<i128>().ok()?,
            64,
        )
        .to_string(),
        NumericType::UInt8 => wrap_unsigned(
            left_raw.parse::<u128>().ok()? + right_raw.parse::<u128>().ok()?,
            8,
        )
        .to_string(),
        NumericType::UInt16 => wrap_unsigned(
            left_raw.parse::<u128>().ok()? + right_raw.parse::<u128>().ok()?,
            16,
        )
        .to_string(),
        NumericType::UInt32 => wrap_unsigned(
            left_raw.parse::<u128>().ok()? + right_raw.parse::<u128>().ok()?,
            32,
        )
        .to_string(),
        NumericType::UInt64 => wrap_unsigned(
            left_raw.parse::<u128>().ok()? + right_raw.parse::<u128>().ok()?,
            64,
        )
        .to_string(),
        NumericType::Float32 => {
            let value = left_raw.parse::<f32>().ok()? + right_raw.parse::<f32>().ok()?;
            if !value.is_finite() {
                return None;
            }
            value.to_string()
        }
        NumericType::Float64 => {
            let value = left_raw.parse::<f64>().ok()? + right_raw.parse::<f64>().ok()?;
            if !value.is_finite() {
                return None;
            }
            value.to_string()
        }
    };
    if raw.contains('e') || raw.contains('E') {
        return None;
    }
    Some(Expr::Number { raw, ty })
}

fn wrap_signed(value: i128, bits: u32) -> i128 {
    let modulus = 1_i128 << bits;
    let half = 1_i128 << (bits - 1);
    let wrapped = value.rem_euclid(modulus);
    if wrapped >= half {
        wrapped - modulus
    } else {
        wrapped
    }
}

fn wrap_unsigned(value: u128, bits: u32) -> u128 {
    value % (1_u128 << bits)
}

fn evaluate_binary(op: BinaryOp, left: &Expr, right: &Expr) -> Option<Expr> {
    match (op, left, right) {
        (op @ (BinaryOp::Equal | BinaryOp::NotEqual), Expr::String(left), Expr::String(right)) => {
            // Swift String equality recognizes canonically equivalent Unicode,
            // while Kotlin and the Rust optimizer do not. Keep ambiguous
            // comparisons live so folding never changes a target's result.
            if left == right || left.is_ascii() && right.is_ascii() {
                Some(Expr::Bool((left == right) == (op == BinaryOp::Equal)))
            } else {
                None
            }
        }
        (BinaryOp::Equal, Expr::Bool(left), Expr::Bool(right)) => Some(Expr::Bool(left == right)),
        (BinaryOp::NotEqual, Expr::Bool(left), Expr::Bool(right)) => {
            Some(Expr::Bool(left != right))
        }
        (op @ (BinaryOp::Equal | BinaryOp::NotEqual), left, right)
        | (
            op
            @ (BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual),
            left,
            right,
        ) => {
            let (left, right) = numeric_constants(left, right)?;
            let value = match op {
                BinaryOp::Equal => left == right,
                BinaryOp::NotEqual => left != right,
                BinaryOp::Less => left < right,
                BinaryOp::LessEqual => left <= right,
                BinaryOp::Greater => left > right,
                BinaryOp::GreaterEqual => left >= right,
                BinaryOp::And | BinaryOp::Or | BinaryOp::Contains => return None,
            };
            Some(Expr::Bool(value))
        }
        _ => None,
    }
}

fn evaluate_contains(
    value: &Expr,
    collection: &Expr,
    collection_type: &nexa_ir::Type,
) -> Option<Expr> {
    // Both targets evaluate the needle and construct the whole collection
    // before comparing membership. An unknown comparison must not become
    // false, and a known match must not erase later operand evaluation.
    scalar_equal(value, value)?;
    let matches = match (collection_type, collection) {
        (
            nexa_ir::Type::Array(_) | nexa_ir::Type::Set(_),
            Expr::Array(items) | Expr::Set(items),
        ) => items.iter().try_fold(false, |matched, item| {
            let equal = scalar_equal(value, item)?;
            Some(matched || equal)
        })?,
        (nexa_ir::Type::Map(_, _), Expr::Map(entries)) => {
            entries
                .iter()
                .try_fold(false, |matched, (key, entry_value)| {
                    // A map value is not compared by membership, but is still
                    // evaluated when constructing the map. Only elide literals.
                    if !matches!(
                        entry_value,
                        Expr::Bool(_) | Expr::Number { .. } | Expr::String(_) | Expr::Null(_)
                    ) {
                        return None;
                    }
                    let equal = scalar_equal(value, key)?;
                    Some(matched || equal)
                })?
        }
        _ => return None,
    };
    Some(Expr::Bool(matches))
}

fn scalar_equal(left: &Expr, right: &Expr) -> Option<bool> {
    match (left, right) {
        (Expr::String(left), Expr::String(right)) if left.is_ascii() && right.is_ascii() => {
            Some(left == right)
        }
        (Expr::Bool(left), Expr::Bool(right)) => Some(left == right),
        (Expr::Number { ty, .. }, Expr::Number { .. })
            if !matches!(ty, NumericType::Float32 | NumericType::Float64) =>
        {
            numeric_constants(left, right).map(|(left, right)| left == right)
        }
        // The native collections can differ in non-ASCII string comparison
        // and floating equality (for example signed zero). Keep them live.
        _ => None,
    }
}

fn numeric_constants(left: &Expr, right: &Expr) -> Option<(ConstantNumber, ConstantNumber)> {
    let Expr::Number {
        raw: left_raw,
        ty: left_ty,
    } = left
    else {
        return None;
    };
    let Expr::Number {
        raw: right_raw,
        ty: right_ty,
    } = right
    else {
        return None;
    };
    if left_ty != right_ty {
        return None;
    }
    Some((
        ConstantNumber::parse(left_raw, *left_ty)?,
        ConstantNumber::parse(right_raw, *right_ty)?,
    ))
}

#[derive(PartialEq, PartialOrd)]
enum ConstantNumber {
    Signed(i128),
    Unsigned(u128),
    Float(f64),
}

impl ConstantNumber {
    fn parse(raw: &str, ty: NumericType) -> Option<Self> {
        Some(match ty {
            NumericType::Int8 | NumericType::Int16 | NumericType::Int32 | NumericType::Int64 => {
                Self::Signed(raw.parse().ok()?)
            }
            NumericType::UInt8
            | NumericType::UInt16
            | NumericType::UInt32
            | NumericType::UInt64 => Self::Unsigned(raw.parse().ok()?),
            NumericType::Float32 => Self::Float(raw.parse::<f32>().ok()? as f64),
            NumericType::Float64 => Self::Float(raw.parse().ok()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_ir::Alignment;

    #[test]
    fn literal_string_equality_preserves_target_unicode_semantics() {
        let composed = "\u{00e9}";
        let decomposed = "e\u{0301}";
        let source = format!(
            r#"app Comparison {{
                if "{composed}" == "{decomposed}" {{ Text("Equal") }} else {{ Text("Different") }}
                if "{composed}" != "{decomposed}" {{ Text("Different") }} else {{ Text("Equal") }}
            }}"#
        );
        for target in [crate::Target::Swift, crate::Target::Kotlin] {
            let module = crate::compile_for_target(&source, target).expect("comparison compiles");
            let [
                Node::If {
                    condition: equal, ..
                },
                Node::If {
                    condition: unequal, ..
                },
            ] = module.body.as_slice()
            else {
                panic!("different Unicode encodings must remain runtime branches");
            };
            assert!(matches!(
                equal,
                Expr::Binary {
                    op: BinaryOp::Equal,
                    ..
                }
            ));
            assert!(matches!(
                unequal,
                Expr::Binary {
                    op: BinaryOp::NotEqual,
                    ..
                }
            ));
        }

        let ascii_left = Expr::String("Adam".into());
        let ascii_right = Expr::String("Nexa".into());
        let identical_unicode = Expr::String(composed.into());
        assert_eq!(
            evaluate_binary(BinaryOp::NotEqual, &ascii_left, &ascii_right),
            Some(Expr::Bool(true))
        );
        assert_eq!(
            evaluate_binary(BinaryOp::Equal, &identical_unicode, &identical_unicode),
            Some(Expr::Bool(true))
        );
    }

    #[test]
    fn membership_folds_only_if_all_operands_can_be_elided() {
        let int = Type::Numeric(NumericType::Int32);
        let array = Type::Array(Box::new(int.clone()));
        let map = Type::Map(Box::new(int.clone()), Box::new(int.clone()));
        let literal = |value: i32| Expr::Number {
            raw: value.to_string(),
            ty: NumericType::Int32,
        };
        let dynamic = Expr::State("current".into(), int);

        assert_eq!(
            evaluate_contains(
                &literal(1),
                &Expr::Array(vec![literal(1), literal(2)]),
                &array
            ),
            Some(Expr::Bool(true))
        );
        assert_eq!(
            evaluate_contains(
                &literal(3),
                &Expr::Array(vec![literal(1), literal(2)]),
                &array
            ),
            Some(Expr::Bool(false))
        );
        assert_eq!(
            evaluate_contains(&dynamic, &Expr::Array(vec![]), &array),
            None
        );
        assert_eq!(
            evaluate_contains(
                &literal(1),
                &Expr::Array(vec![literal(1), dynamic.clone()]),
                &array
            ),
            None
        );
        assert_eq!(
            evaluate_contains(&literal(1), &Expr::Map(vec![(literal(1), dynamic)]), &map),
            None
        );
    }

    #[test]
    fn animation_action_probe_only_short_circuits_without_with_animation() {
        let plain = crate::compile(
            r#"
app Plain {
    Text("No animation")
}
"#,
        )
        .expect("plain module compiles");
        assert!(!has_with_animation_action(&plain));

        let animated = crate::compile(
            r#"
app Animated {
    state zoom: Float64 = 1.0
    Button("Pulse") {
        withAnimation(Tween(duration: 0.07, easing: Linear)) {
            zoom = 0.5
        }
    }
}
"#,
        )
        .expect("animated module compiles");
        assert!(has_with_animation_action(&animated));
    }

    /// Every layout in a body, depth first, as `(kind, spacing)`.
    ///
    /// A flattening bug is a change in the *shape* of the tree, so these tests
    /// compare shapes rather than whole nodes. The IR deliberately has no
    /// `PartialEq`: structural equality over a whole module is not a question
    /// anything needs to ask, and deriving it would push the requirement down
    /// through every expression and action type.
    fn layout_shape(nodes: &[Node]) -> Vec<(LayoutKind, f32)> {
        let mut shapes = Vec::new();
        for node in nodes {
            match node {
                Node::Layout {
                    kind,
                    gap,
                    children,
                    ..
                } => {
                    shapes.push((
                        *kind,
                        match gap {
                            nexa_ir::NumberExpression::Static(value) => *value,
                            nexa_ir::NumberExpression::Dynamic(_) => f32::NAN,
                        },
                    ));
                    shapes.extend(layout_shape(children));
                }
                Node::ViewInsets { child, .. } => {
                    shapes.extend(layout_shape(std::slice::from_ref(child.as_ref())));
                }
                _ => {}
            }
        }
        shapes
    }

    /// The literal text in a body, in traversal order.
    fn text_under(nodes: &[Node]) -> Vec<String> {
        let mut texts = Vec::new();
        for node in nodes {
            match node {
                Node::Text {
                    value: Expr::String(value),
                    ..
                } => texts.push(value.clone()),
                Node::Layout { children, .. } | Node::Toolbar { children, .. } => {
                    texts.extend(text_under(children))
                }
                Node::ViewInsets { child, .. } => {
                    texts.extend(text_under(std::slice::from_ref(child.as_ref())))
                }
                _ => {}
            }
        }
        texts
    }

    fn text(value: &str) -> Node {
        Node::Text {
            value: Expr::String(value.to_owned()),
            style: Default::default(),
        }
    }

    fn column(gap: f32, children: Vec<Node>) -> Node {
        Node::Layout {
            kind: LayoutKind::Column,
            gap: nexa_ir::NumberExpression::Static(gap),
            style: ViewStyle::default(),
            children,
        }
    }

    /// A column that draws something of its own.
    fn padded_column(gap: f32, padding: f32, children: Vec<Node>) -> Node {
        let child = Node::Layout {
            kind: LayoutKind::Column,
            gap: nexa_ir::NumberExpression::Static(gap),
            style: ViewStyle::default(),
            children,
        };
        let inset = Box::new(Expr::Number {
            raw: padding.to_string(),
            ty: NumericType::Float64,
        });
        Node::ViewInsets {
            padding: Some(nexa_ir::EdgeInsets {
                top: Some(nexa_ir::NumberExpression::Dynamic(inset.clone())),
                bottom: Some(nexa_ir::NumberExpression::Dynamic(inset.clone())),
                leading: Some(nexa_ir::NumberExpression::Dynamic(inset.clone())),
                trailing: Some(nexa_ir::NumberExpression::Dynamic(inset)),
            }),
            margin: None,
            child: Box::new(child),
        }
    }

    fn module_with_body(body: Vec<Node>) -> Module {
        Module {
            widgets: Vec::new(),
            app_name: "FlattenApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body,
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        }
    }

    fn optimized_body(body: Vec<Node>) -> Vec<Node> {
        let mut module = module_with_body(body);
        optimize(&mut module);
        module.body
    }

    #[test]
    fn opt_in_report_records_constant_folds_and_removed_branches() {
        let mut module = module_with_body(vec![
            Node::Text {
                value: Expr::Concat(
                    Box::new(Expr::String("Fast".to_owned())),
                    Box::new(Expr::String("List".to_owned())),
                ),
                style: Default::default(),
            },
            Node::If {
                condition: Expr::Bool(true),
                then_body: vec![text("visible")],
                else_body: Some(vec![text("removed")]),
                transition: None,
                transition_animation: None,
            },
        ]);

        let report = optimize_with_report(&mut module);

        assert_eq!(report.constant_folds.get("concat"), Some(&1));
        assert_eq!(report.constant_branches_removed, 1);
        assert_eq!(text_under(&module.body), ["FastList", "visible"]);
    }

    #[test]
    fn opt_in_report_counts_hoisted_layouts_once() {
        let mut module = module_with_body(vec![column(
            8.0,
            vec![
                text("first"),
                column(8.0, vec![text("second"), text("third")]),
            ],
        )]);

        let report = optimize_with_report(&mut module);

        assert_eq!(report.simplified_layouts, 1);
    }

    #[test]
    fn nested_columns_with_equal_spacing_collapse_into_one_layout() {
        let body = optimized_body(vec![column(
            8.0,
            vec![
                text("a"),
                column(8.0, vec![text("b"), text("c")]),
                text("d"),
            ],
        )]);

        assert_eq!(
            layout_shape(&body),
            vec![(LayoutKind::Column, 8.0)],
            "the inner 8-spaced column is gone"
        );
        assert_eq!(text_under(&body), ["a", "b", "c", "d"]);
    }

    #[test]
    fn a_run_of_three_matching_columns_collapses_in_one_pass() {
        let body = optimized_body(vec![column(
            0.0,
            vec![
                column(0.0, vec![text("a"), text("b")]),
                column(0.0, vec![text("c"), text("d")]),
                column(0.0, vec![text("e"), text("f")]),
            ],
        )]);

        assert!(
            layout_shape(&body).is_empty(),
            "the zero-spaced column the backends would supply replaces all three: {:?}",
            layout_shape(&body)
        );
        assert_eq!(text_under(&body), ["a", "b", "c", "d", "e", "f"]);
    }

    #[test]
    fn differing_gaps_keep_the_nested_layout() {
        // An inner gap of 4 inside an outer gap of 8 produces
        // non-uniform gaps that no single gap value can reproduce.
        let body = optimized_body(vec![column(
            8.0,
            vec![text("a"), column(4.0, vec![text("b"), text("c")])],
        )]);

        assert_eq!(
            layout_shape(&body),
            vec![(LayoutKind::Column, 8.0), (LayoutKind::Column, 4.0)],
            "collapsing these would change the gap between a and b"
        );
    }

    #[test]
    fn a_styled_inner_layout_is_not_merged() {
        // Its padding is drawn by the layout itself, so hoisting its children
        // up would pad each of them separately.
        let body = optimized_body(vec![column(
            0.0,
            vec![
                text("a"),
                padded_column(0.0, 12.0, vec![text("b"), text("c")]),
            ],
        )]);

        assert_eq!(
            layout_shape(&body),
            vec![(LayoutKind::Column, 0.0)],
            "only the padded layout survives"
        );
    }

    #[test]
    fn an_aligned_parent_does_not_take_over_its_childs_children() {
        // The parent's alignment would otherwise start applying to the texts,
        // which the inner layout was previously positioning.
        let mut module = module_with_body(vec![Node::Layout {
            kind: LayoutKind::Column,
            gap: nexa_ir::NumberExpression::Static(0.0),
            style: ViewStyle {
                alignment: Some(Alignment::Center),
                ..ViewStyle::default()
            },
            children: vec![text("a"), column(0.0, vec![text("b"), text("c")])],
        }]);
        optimize(&mut module);

        assert_eq!(
            layout_shape(&module.body),
            vec![(LayoutKind::Column, 0.0), (LayoutKind::Column, 0.0)],
            "the inner column keeps positioning its own children"
        );
    }

    #[test]
    fn an_aligned_inner_layout_does_not_lose_its_alignment() {
        let body = optimized_body(vec![column(
            0.0,
            vec![
                text("a"),
                Node::Layout {
                    kind: LayoutKind::Column,
                    gap: nexa_ir::NumberExpression::Static(0.0),
                    style: ViewStyle {
                        alignment: Some(Alignment::End),
                        ..ViewStyle::default()
                    },
                    children: vec![text("b"), text("c")],
                },
            ],
        )]);

        assert_eq!(
            layout_shape(&body),
            vec![(LayoutKind::Column, 0.0)],
            "the trailing-aligned column must stay, or b and c move"
        );
    }

    #[test]
    fn a_row_never_absorbs_a_column() {
        let body = optimized_body(vec![Node::Layout {
            kind: LayoutKind::Row,
            gap: nexa_ir::NumberExpression::Static(0.0),
            style: ViewStyle::default(),
            children: vec![
                column(0.0, vec![text("a"), text("b")]),
                column(0.0, vec![text("c"), text("d")]),
            ],
        }]);

        assert_eq!(
            layout_shape(&body).len(),
            3,
            "a column positions its children along the other axis"
        );
    }

    #[test]
    fn adjacent_top_level_columns_collapse_into_the_implicit_wrapper() {
        // Both backends wrap a multi-node body in a zero-spaced column, so two
        // top-level zero-spaced columns merge into exactly that wrapper.
        let body = optimized_body(vec![
            column(0.0, vec![text("a"), text("b")]),
            column(0.0, vec![text("c"), text("d")]),
        ]);

        assert!(layout_shape(&body).is_empty(), "{:?}", layout_shape(&body));
        assert_eq!(text_under(&body), ["a", "b", "c", "d"]);
    }
}

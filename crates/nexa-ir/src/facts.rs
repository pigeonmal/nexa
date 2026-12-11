//! Target-neutral module facts computed in a single analysis pass.
//!
//! Backends must derive their feature flags from these facts instead of
//! rescanning the module: one traversal after reachability pruning produces
//! every observation, so dependency pruning stays deterministic across
//! targets. Backends add only target-specific derivations (imports, runtime
//! shapes, dev-mode overrides) on top.
//!
//! `capabilities::analyze` delegates here, so the core API rules have exactly
//! one implementation.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::capabilities::Capabilities;
use crate::walk::{
    actions_contain_task_launch, actions_contain_untracked_task_launch, contains_scrollable,
    walk_action_tree, walk_actions, walk_callback_actions, walk_expression, walk_ir,
};
use crate::{
    AccessibilityRole, AnimationEasing, AnimationSpec, ButtonStyle, ColorValue, Expr, ImageSource,
    KeyboardDismissMode, ListAxis, ListPlan, Module, Node, NumericType, Permission,
    PermissionOpKind, State, SystemIcon, Type, ViewStyle,
};

/// Everything a backend needs to know about a pruned module, computed once.
#[derive(Clone, Debug, Default)]
pub struct ModuleFacts {
    pub capabilities: Capabilities,
    pub used_types: TypeFacts,
    /// A task launch appears in an action, independent of whether app code
    /// stores its handle in state.
    pub uses_task_launch: bool,
    /// A scoped `withAnimation` action appears in generated UI or lifecycle work.
    pub uses_with_animation: bool,
    /// UI scopes that need a Compose coroutine scope for `Task.launch`.
    /// Keeping this scoped avoids allocating a remembered scope in unrelated
    /// screens and components when any part of the module launches a task.
    pub task_launch_scopes: TaskLaunchScopes,
    /// Swift task scopes are only needed for launches without a TaskHandle;
    /// handle-backed launches already have a direct cancellation handle.
    pub untracked_task_launch_scopes: TaskLaunchScopes,
    pub ui: UiFacts,
    pub permissions: PermissionFacts,
    pub component_calls: ComponentCallGraph,
}

/// UI scopes containing a task-launch action.
#[derive(Clone, Debug, Default)]
pub struct TaskLaunchScopes {
    pub app: bool,
    pub screens: BTreeSet<String>,
    pub components: BTreeSet<String>,
}

/// Type shapes observed in state declarations and route parameters.
#[derive(Clone, Debug, Default)]
pub struct TypeFacts {
    pub mutable_int32: bool,
    pub mutable_int64: bool,
    pub mutable_float32: bool,
    pub mutable_float64: bool,
    /// Mutable states outside the scalar and collection sets, excluding
    /// native class instance bindings (which take a separate path).
    pub mutable_generic: bool,
    pub mutable_list: bool,
    pub mutable_set: bool,
    pub mutable_map: bool,
    pub native_class_instance: bool,
    pub task_handle: bool,
    /// A screen route parameter is a `String` (navigation URI support).
    pub string_route_param: bool,
}

/// Permission usage observed anywhere in the module.
#[derive(Clone, Debug, Default)]
pub struct PermissionFacts {
    /// A `status` or `request` query exists.
    pub present: bool,
    /// A `request` query exists.
    pub request: bool,
    pub used: HashSet<Permission>,
    /// Permissions passed to a statically known `Permissions.request` call.
    pub requested: HashSet<Permission>,
    pub dynamic: bool,
    /// A request call uses a runtime value whose permission case is unknown.
    pub dynamic_request: bool,
}

/// Direct component-to-component calls, keyed by caller name in source order.
/// Every declared component has an entry, even with no outgoing calls.
#[derive(Clone, Debug, Default)]
pub struct ComponentCallGraph {
    pub edges: HashMap<String, Vec<String>>,
}

impl ComponentCallGraph {
    /// Every known component that transitively calls a seed: the shared
    /// reachability behind theme and navigation propagation. Unknown names
    /// resolve to no outgoing edges, exactly like a missing map entry.
    pub fn requiring(&self, seeds: &HashSet<String>) -> HashSet<String> {
        fn requires(
            name: &str,
            seeds: &HashSet<String>,
            edges: &HashMap<String, Vec<String>>,
            required: &mut HashSet<String>,
            completed: &mut HashSet<String>,
        ) -> bool {
            if completed.contains(name) {
                return required.contains(name);
            }
            completed.insert(name.to_owned());
            let needs = seeds.contains(name)
                || edges.get(name).is_some_and(|children| {
                    children
                        .iter()
                        .any(|child| requires(child, seeds, edges, required, completed))
                });
            if needs {
                required.insert(name.to_owned());
            }
            needs
        }

        let mut required = HashSet::new();
        let mut completed = HashSet::new();
        let mut universe: Vec<&String> = self.edges.keys().collect();
        universe.sort();
        for name in universe {
            requires(name, seeds, &self.edges, &mut required, &mut completed);
        }
        required
    }
}

/// UI observations that backends need split by scope: the app group (app
/// body plus all screen bodies) versus each named component. Swift gates
/// app-level environment values separately from per-component ones, while
/// Kotlin merges both into global flags and per-component sets.
#[derive(Clone, Debug, Default)]
pub struct ScopeUi {
    pub haptic: bool,
    pub adaptive_background: bool,
    pub adaptive_border: bool,
    pub adaptive_text: bool,
    pub size_class: bool,
    pub window_metrics: bool,
    pub link: bool,
    pub navigation: bool,
    pub navigation_back: bool,
    pub navigation_actions: bool,
    pub keyboard_interactive: bool,
    /// State names (including app-level `module.states`) referenced or mutated
    /// anywhere in this scope.
    pub referenced_states: BTreeSet<String>,
}

/// Target-neutral UI observations shared by every backend.
#[derive(Clone, Debug, Default)]
pub struct UiFacts {
    /// Observations over the app body and all screen bodies.
    pub app: ScopeUi,
    /// Observations per named screen body.
    pub screens: BTreeMap<String, ScopeUi>,
    /// Observations per named component.
    pub components: BTreeMap<String, ScopeUi>,
    /// A status bar is configured on the app or any screen (structural).
    pub status_bar: bool,
    /// An appearance wrapper selects the system, light, or dark color scheme.
    pub appearance: bool,
    pub bottom_bar: BottomBarFacts,
    pub page_pager: bool,
    pub navigation_split_view: bool,
    pub bottom_sheet: BottomSheetFacts,
    pub dialog_present: bool,
    /// A native empty-state presentation is used.
    pub content_unavailable: bool,
    pub refresh: RefreshFacts,
    pub image: ImageFacts,
    /// Native system icons used anywhere in generated UI.
    pub system_icons: BTreeSet<SystemIcon>,
    /// Registered font glyphs are rendered by shared native text primitives.
    pub font_icons: bool,
    /// Codepoints needed by each native icon font resource. None means a
    /// computed glyph index requires the complete font.
    pub icon_font_codepoints: BTreeMap<String, Option<BTreeSet<u32>>>,
    /// Families that can also render arbitrary text and must stay complete.
    pub text_font_families: BTreeSet<String>,
    /// Native linear gradient nodes used anywhere in generated UI.
    pub linear_gradient: bool,
    pub lists: ListFacts,
    pub text: TextFacts,
    pub button: ButtonFacts,
    pub text_input: TextInputFacts,
    pub switch_present: bool,
    pub slider_present: bool,
    pub progress_bar_present: bool,
    /// Android's optional Material 3 wavy progress-bar API is reachable.
    pub progress_bar_android_wave: bool,
    pub progress_ring_present: bool,
    /// Immediate-mode native canvas drawing is used in generated UI.
    pub canvas: bool,
    /// Immediate-mode native canvas draws text captions.
    pub canvas_text: bool,
    /// Immediate-mode native canvas draws bundled asset images/sprites.
    pub canvas_image: bool,
    /// Android's optional Material 3 wavy circular indicator API is reachable.
    pub progress_ring_android_wave: bool,
    pub segmented_control_present: bool,
    pub picker_present: bool,
    pub date_picker_present: bool,
    /// A conditional view requests a native insertion/removal transition.
    pub conditional_transition: bool,
    pub pressable: PressableFacts,
    pub layout: LayoutFacts,
    pub style: StyleFacts,
    pub accessibility: AccessibilityFacts,
    pub keyboard_aware: bool,
    pub navigation_link: bool,
}

impl UiFacts {
    /// Whether generated UI needs the window viewport or safe-area snapshot.
    pub fn observes_window_metrics(&self) -> bool {
        self.app.window_metrics
            || self.screens.values().any(|scope| scope.window_metrics)
            || self.components.values().any(|scope| scope.window_metrics)
            || self.layout.safe_area_inset
            || self.status_bar
            || self.bottom_bar.present
    }
}

#[derive(Clone, Debug, Default)]
pub struct BottomBarFacts {
    pub present: bool,
    pub adaptive_tabs: bool,
    pub search_role: bool,
    pub searchable: bool,
    pub navigation_title: bool,
    pub tab_badge: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BottomSheetFacts {
    pub present: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RefreshFacts {
    pub present: bool,
    /// A refresh wrapper whose children are not scrollable (generic pull to
    /// refresh instead of the native list integration).
    pub scroll_variant: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ImageFacts {
    pub asset: bool,
    pub gif_asset: bool,
    pub placeholder: bool,
    pub shared_element: bool,
}

/// Virtualized-list observations. Axis bits count flat (count- and
/// collection-backed) plans only; sectioned plans always lay out vertically
/// and are reported separately because Swift emits a distinct sectioned
/// runtime while Kotlin folds them into its linear runtime.
#[derive(Clone, Debug, Default)]
pub struct ListFacts {
    pub any: bool,
    /// At least one list uses Nexa's custom virtualized implementation.
    pub virtualized: bool,
    pub sectioned: bool,
    pub vertical: bool,
    pub reverse_layout: bool,
    pub page_snap: bool,
    pub horizontal: bool,
    pub grid: bool,
    pub masonry: bool,
    /// A flat sticky header (sectioned headers are reported separately).
    pub sticky_header: bool,
    pub section_header: bool,
    pub swipe_actions: bool,
    pub reorderable: bool,
    /// Scroll callbacks on non-grid flat lists; grid plans are reported
    /// separately because Kotlin emits distinct linear/grid runtimes.
    pub scroll_events: bool,
    pub scroll_events_grid: bool,
    pub scroll_position: bool,
    pub scroll_position_grid: bool,
    pub end_reached: bool,
    pub end_reached_grid: bool,
    /// An end-reached callback launches work that must be cancelled with its list.
    pub end_reached_task_launch: bool,
    pub item_extent: bool,
    pub refresh_fused: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TextFacts {
    pub present: bool,
    pub reveal: bool,
    pub font_weight: bool,
    pub sp: bool,
    pub line_height: bool,
    pub selectable: bool,
    pub color: bool,
    pub padding: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ButtonFacts {
    pub present: bool,
    pub loading: bool,
    pub bordered: bool,
    pub custom_shape: bool,
    pub glass: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TextInputFacts {
    pub present: bool,
    pub submit: bool,
    pub searchable: bool,
    pub focus: bool,
    pub secure: bool,
    pub capitalization: bool,
    pub autofill: bool,
    pub return_key: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PressableFacts {
    pub present: bool,
    pub fill_max_size: bool,
    pub long_press: bool,
    pub context_menu: bool,
    pub double_tap: bool,
    pub drag: bool,
    /// A drag without a pinch handler uses `detectDragGestures` in Compose.
    pub drag_without_pinch: bool,
    /// A drag that reads velocity and does not share the recognizer with pinch.
    pub drag_velocity_without_pinch: bool,
    /// A drag that reads velocity and shares `detectTransformGestures` with pinch.
    pub drag_velocity_with_pinch: bool,
    pub pinch: bool,
    /// A unified local-coordinate pointer press/move/up/cancel handler.
    pub pointer: bool,
    /// A pressable without long-press actions (native clickable path).
    pub clickable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct LayoutFacts {
    pub form: bool,
    pub scroll_view: bool,
    pub scroll_view_ref: bool,
    pub safe_area_inset: bool,
    pub safe_area_endpoint: bool,
    pub scroll_header: bool,
    pub column: bool,
    pub row: bool,
    /// Stack (overlay) layouts.
    pub box_: bool,
    pub spacing: bool,
    pub spacer: bool,
    pub divider: bool,
    /// A node with more than one child (implies a column container).
    pub multi_child: bool,
}

#[derive(Clone, Debug, Default)]
pub struct StyleFacts {
    pub marquee: bool,
    pub alignment: bool,
    pub padding: bool,
    pub width: bool,
    pub fill_max_width: bool,
    pub height: bool,
    pub screen_height_fraction: bool,
    pub screen_width_fraction: bool,
    pub fill_max_height: bool,
    pub width_in: bool,
    pub height_in: bool,
    pub background: bool,
    pub border: bool,
    pub corner_radius: bool,
    pub opacity: bool,
    pub translation: bool,
    pub scale: bool,
    pub rotation: bool,
    pub shadow: bool,
    pub blur: bool,
    pub clip: bool,
    pub z_index: bool,
    pub animation: bool,
    pub spring: bool,
    pub ease_in: bool,
    pub ease_out: bool,
    pub ease_in_out: bool,
    pub linear: bool,
    pub dp: bool,
    pub modifier: bool,
    pub color: bool,
    pub dynamic_color: bool,
    pub glass: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AccessibilityFacts {
    pub present: bool,
    pub hint: bool,
    /// Roles that need a native role mapping (`Button` or `Image`).
    pub role: bool,
    /// Heading role.
    pub heading: bool,
}

/// Which scope a body walk attributes node observations to.
#[derive(Clone, Copy)]
enum Scope<'a> {
    App,
    Component(&'a str),
}

/// Collects all facts from the complete typed module.
///
/// This deliberately runs after semantic reachability pruning. Unused
/// functions and components therefore cannot pull optional native
/// dependencies into a generated project.
impl ModuleFacts {
    pub fn analyze(module: &Module) -> Self {
        let mut facts = ModuleFacts::default();

        // States across every scope: type shapes plus expression signals from
        // initializers. Size-class signals merge into the app group for app and
        // screen states, and into the owning component otherwise.
        for state in &module.states {
            record_state(state, &mut facts.used_types);
            walk_expression(&state.initial, &mut |expression| {
                observe_expr(
                    expression,
                    &mut facts.capabilities,
                    &mut facts.permissions,
                    &mut facts.ui.app.size_class,
                );
            });
            walk_expression(&state.initial, &mut |expression| {
                observe_icon_expr(expression, &mut facts.ui);
            });
        }
        for screen in &module.screens {
            for state in &screen.states {
                record_state(state, &mut facts.used_types);
                walk_expression(&state.initial, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut facts.ui.app.size_class,
                    );
                });
                walk_expression(&state.initial, &mut |expression| {
                    observe_icon_expr(expression, &mut facts.ui);
                });
            }
            for parameter in &screen.parameters {
                facts.used_types.string_route_param |= matches!(parameter.ty, Type::String);
            }
        }
        for component in &module.components {
            for state in &component.states {
                record_state(state, &mut facts.used_types);
                let size_class = &mut facts
                    .ui
                    .components
                    .entry(component.name.clone())
                    .or_default()
                    .size_class;
                walk_expression(&state.initial, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        size_class,
                    );
                });
                walk_expression(&state.initial, &mut |expression| {
                    observe_icon_expr(expression, &mut facts.ui);
                });
            }
        }

        // Functions and lifecycle actions carry capabilities and permissions but
        // never size-class signals.
        for function in &module.functions {
            for local in &function.locals {
                walk_expression(&local.initial, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut false,
                    );
                });
                walk_expression(&local.initial, &mut |expression| {
                    observe_icon_expr(expression, &mut facts.ui);
                });
            }
            walk_expression(&function.body, &mut |expression| {
                observe_expr(
                    expression,
                    &mut facts.capabilities,
                    &mut facts.permissions,
                    &mut false,
                );
            });
            walk_expression(&function.body, &mut |expression| {
                observe_icon_expr(expression, &mut facts.ui);
            });
            if let Some(actions) = &function.body_actions {
                facts.uses_task_launch |= actions_contain_task_launch(actions);
                facts.uses_with_animation |= actions_contain_with_animation(actions);
                walk_actions(actions, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut false,
                    );
                });
            }
        }
        for actions in module
            .on_appear
            .iter()
            .chain(module.on_disappear.iter())
            .chain(module.on_active.iter())
            .chain(module.on_inactive.iter())
            .chain(module.on_background.iter())
        {
            facts.capabilities.uses_network_connectivity |=
                actions_contain_network_status_subscription(actions);
            let launches_task = actions_contain_task_launch(actions);
            facts.untracked_task_launch_scopes.app |=
                actions_contain_untracked_task_launch(actions);
            facts.uses_task_launch |= launches_task;
            facts.uses_with_animation |= actions_contain_with_animation(actions);
            facts.task_launch_scopes.app |= launches_task;
            walk_actions(actions, &mut |expression| {
                observe_expr(
                    expression,
                    &mut facts.capabilities,
                    &mut facts.permissions,
                    &mut false,
                );
            });
        }
        for task in &module.background_tasks {
            facts.capabilities.uses_network_connectivity |=
                actions_contain_network_status_subscription(&task.actions);
            facts.uses_task_launch |= actions_contain_task_launch(&task.actions);
            facts.uses_with_animation |= actions_contain_with_animation(&task.actions);
            walk_actions(&task.actions, &mut |expression| {
                observe_expr(
                    expression,
                    &mut facts.capabilities,
                    &mut facts.permissions,
                    &mut false,
                );
            });
        }
        for screen in &module.screens {
            for actions in screen
                .on_appear
                .iter()
                .chain(screen.on_disappear.iter())
                .chain(screen.on_focus.iter())
                .chain(screen.on_blur.iter())
            {
                facts.capabilities.uses_network_connectivity |=
                    actions_contain_network_status_subscription(actions);
                let launches_task = actions_contain_task_launch(actions);
                if actions_contain_untracked_task_launch(actions) {
                    facts
                        .untracked_task_launch_scopes
                        .screens
                        .insert(screen.name.clone());
                }
                facts.uses_task_launch |= launches_task;
                facts.uses_with_animation |= actions_contain_with_animation(actions);
                if launches_task {
                    facts.task_launch_scopes.screens.insert(screen.name.clone());
                }
                walk_actions(actions, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut false,
                    );
                });
            }
        }
        for component in &module.components {
            for actions in component
                .on_appear
                .iter()
                .chain(component.on_disappear.iter())
            {
                facts.capabilities.uses_network_connectivity |=
                    actions_contain_network_status_subscription(actions);
                let launches_task = actions_contain_task_launch(actions);
                if actions_contain_untracked_task_launch(actions) {
                    facts
                        .untracked_task_launch_scopes
                        .components
                        .insert(component.name.clone());
                }
                facts.uses_task_launch |= launches_task;
                facts.uses_with_animation |= actions_contain_with_animation(actions);
                if launches_task {
                    facts
                        .task_launch_scopes
                        .components
                        .insert(component.name.clone());
                }
                walk_actions(actions, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut false,
                    );
                });
            }
            for method in &component.ref_methods {
                if let Some(actions) = &method.body_actions {
                    facts.capabilities.uses_network_connectivity |=
                        actions_contain_network_status_subscription(actions);
                    let launches_task = actions_contain_task_launch(actions);
                    if actions_contain_untracked_task_launch(actions) {
                        facts
                            .untracked_task_launch_scopes
                            .components
                            .insert(component.name.clone());
                    }
                    facts.uses_task_launch |= launches_task;
                    facts.uses_with_animation |= actions_contain_with_animation(actions);
                    if launches_task {
                        facts
                            .task_launch_scopes
                            .components
                            .insert(component.name.clone());
                    }
                    walk_actions(actions, &mut |expression| {
                        observe_expr(
                            expression,
                            &mut facts.capabilities,
                            &mut facts.permissions,
                            &mut false,
                        );
                    });
                }
            }
        }

        // Bodies: one walk per scope observes nodes and expressions together.
        {
            let mut size_hit = false;
            let mut window_metrics_hit = false;
            let mut style_geometry_hit = false;
            let mut remote_hit = false;
            walk_callback_actions(&module.body, &mut |actions| {
                facts.capabilities.uses_network_connectivity |=
                    actions_contain_network_status_subscription(actions);
                let launches_task = actions_contain_task_launch(actions);
                facts.untracked_task_launch_scopes.app |=
                    actions_contain_untracked_task_launch(actions);
                facts.uses_task_launch |= launches_task;
                facts.uses_with_animation |= actions_contain_with_animation(actions);
                facts.task_launch_scopes.app |= launches_task;
            });
            walk_ir(
                &module.body,
                &mut |node| {
                    observe_node(
                        node,
                        &mut facts.ui,
                        Scope::App,
                        None,
                        &mut remote_hit,
                        &mut style_geometry_hit,
                    );
                },
                &mut |expression| {
                    observe_geometry_expr(expression, &mut window_metrics_hit);
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut size_hit,
                    );
                },
            );
            facts.ui.app.size_class |= size_hit;
            facts.ui.app.window_metrics |= window_metrics_hit || style_geometry_hit;
            facts.capabilities.uses_remote_image |= remote_hit;
        }
        for screen in &module.screens {
            let mut size_hit = false;
            let mut window_metrics_hit = false;
            let mut style_geometry_hit = false;
            let mut remote_hit = false;
            let mut referenced_states = BTreeSet::new();
            for state in &screen.states {
                walk_expression(&state.initial, &mut |expression| {
                    if let Expr::State(name, _) = expression {
                        referenced_states.insert(name.clone());
                    }
                });
            }
            for actions in screen
                .on_appear
                .iter()
                .chain(screen.on_disappear.iter())
                .chain(screen.on_focus.iter())
                .chain(screen.on_blur.iter())
            {
                collect_action_state_refs(actions, &mut referenced_states);
            }
            if let Some(nav_title) = &screen.navigation_title {
                if let Some(searchable) = &nav_title.searchable {
                    referenced_states.insert(searchable.clone());
                    facts.ui.text_input.present = true;
                    facts.ui.text_input.searchable = true;
                }
                for expr in [
                    nav_title.title.as_ref(),
                    nav_title.subtitle.as_ref(),
                    nav_title.search_prompt.as_ref(),
                    nav_title.back_title.as_ref(),
                    nav_title.hide_back_button.dynamic_expr(),
                ]
                .into_iter()
                .flatten()
                {
                    walk_expression(expr, &mut |expression| {
                        if let Expr::State(name, _) = expression {
                            referenced_states.insert(name.clone());
                        }
                        observe_expr(
                            expression,
                            &mut facts.capabilities,
                            &mut facts.permissions,
                            &mut size_hit,
                        );
                    });
                }
                for color in [nav_title.background.as_ref(), nav_title.tint.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    if let crate::ColorExpression::Dynamic(expr) = color {
                        walk_expression(expr, &mut |expression| {
                            if let Expr::State(name, _) = expression {
                                referenced_states.insert(name.clone());
                            }
                        });
                    }
                }
                for nodes in [&nav_title.custom_content, &nav_title.toolbars] {
                    walk_callback_actions(nodes, &mut |actions| {
                        collect_action_state_refs(actions, &mut referenced_states);
                        facts.capabilities.uses_network_connectivity |=
                            actions_contain_network_status_subscription(actions);
                        let launches_task = actions_contain_task_launch(actions);
                        if actions_contain_untracked_task_launch(actions) {
                            facts
                                .untracked_task_launch_scopes
                                .screens
                                .insert(screen.name.clone());
                        }
                        facts.uses_task_launch |= launches_task;
                        facts.uses_with_animation |= actions_contain_with_animation(actions);
                        if launches_task {
                            facts.task_launch_scopes.screens.insert(screen.name.clone());
                        }
                    });
                    let mut nav_expr_states = BTreeSet::new();
                    walk_ir(
                        nodes,
                        &mut |node| {
                            collect_node_state_refs(node, &mut referenced_states);
                            observe_node(
                                node,
                                &mut facts.ui,
                                Scope::App,
                                None,
                                &mut remote_hit,
                                &mut style_geometry_hit,
                            );
                        },
                        &mut |expression| {
                            if let Expr::State(name, _) = expression {
                                nav_expr_states.insert(name.clone());
                            }
                            observe_geometry_expr(expression, &mut window_metrics_hit);
                            observe_expr(
                                expression,
                                &mut facts.capabilities,
                                &mut facts.permissions,
                                &mut size_hit,
                            );
                        },
                    );
                    referenced_states.extend(nav_expr_states);
                }
            }
            walk_callback_actions(&screen.body, &mut |actions| {
                collect_action_state_refs(actions, &mut referenced_states);
                facts.capabilities.uses_network_connectivity |=
                    actions_contain_network_status_subscription(actions);
                let launches_task = actions_contain_task_launch(actions);
                if actions_contain_untracked_task_launch(actions) {
                    facts
                        .untracked_task_launch_scopes
                        .screens
                        .insert(screen.name.clone());
                }
                facts.uses_task_launch |= launches_task;
                facts.uses_with_animation |= actions_contain_with_animation(actions);
                if launches_task {
                    facts.task_launch_scopes.screens.insert(screen.name.clone());
                }
            });
            let mut expr_states = BTreeSet::new();
            walk_ir(
                &screen.body,
                &mut |node| {
                    collect_node_state_refs(node, &mut referenced_states);
                    observe_node(
                        node,
                        &mut facts.ui,
                        Scope::App,
                        None,
                        &mut remote_hit,
                        &mut style_geometry_hit,
                    );
                },
                &mut |expression| {
                    if let Expr::State(name, _) = expression {
                        expr_states.insert(name.clone());
                    }
                    observe_geometry_expr(expression, &mut window_metrics_hit);
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut size_hit,
                    );
                },
            );
            referenced_states.extend(expr_states);
            facts.ui.app.size_class |= size_hit;
            // Propagate references from module-level computed `let` bindings so
            // any mutable app state read by a referenced `let` is also retained.
            loop {
                let mut added = false;
                for state in &module.states {
                    if !referenced_states.contains(&state.name) {
                        continue;
                    }
                    walk_expression(&state.initial, &mut |expression| {
                        if let Expr::State(dep, _) = expression
                            && referenced_states.insert(dep.clone())
                        {
                            added = true;
                        }
                    });
                }
                if !added {
                    break;
                }
            }
            let screen_ui = facts.ui.screens.entry(screen.name.clone()).or_default();
            screen_ui.size_class |= size_hit;
            screen_ui.window_metrics |= window_metrics_hit || style_geometry_hit;
            screen_ui.referenced_states = referenced_states;
            facts.capabilities.uses_remote_image |= remote_hit;
        }
        for component in &module.components {
            let mut size_hit = false;
            let mut window_metrics_hit = false;
            let mut style_geometry_hit = false;
            let mut remote_hit = false;
            walk_callback_actions(&component.body, &mut |actions| {
                facts.capabilities.uses_network_connectivity |=
                    actions_contain_network_status_subscription(actions);
                let launches_task = actions_contain_task_launch(actions);
                if actions_contain_untracked_task_launch(actions) {
                    facts
                        .untracked_task_launch_scopes
                        .components
                        .insert(component.name.clone());
                }
                facts.uses_task_launch |= launches_task;
                facts.uses_with_animation |= actions_contain_with_animation(actions);
                if launches_task {
                    facts
                        .task_launch_scopes
                        .components
                        .insert(component.name.clone());
                }
            });
            for actions in component
                .on_appear
                .iter()
                .chain(component.on_disappear.iter())
            {
                facts.capabilities.uses_network_connectivity |=
                    actions_contain_network_status_subscription(actions);
                let launches_task = actions_contain_task_launch(actions);
                if actions_contain_untracked_task_launch(actions) {
                    facts
                        .untracked_task_launch_scopes
                        .components
                        .insert(component.name.clone());
                }
                facts.uses_task_launch |= launches_task;
                if launches_task {
                    facts
                        .task_launch_scopes
                        .components
                        .insert(component.name.clone());
                }
            }
            let calls = facts
                .component_calls
                .edges
                .entry(component.name.clone())
                .or_default();
            walk_ir(
                &component.body,
                &mut |node| {
                    observe_node(
                        node,
                        &mut facts.ui,
                        Scope::Component(&component.name),
                        Some(calls),
                        &mut remote_hit,
                        &mut style_geometry_hit,
                    );
                },
                &mut |expression| {
                    observe_geometry_expr(expression, &mut window_metrics_hit);
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut size_hit,
                    );
                },
            );
            for method in &component.ref_methods {
                if let Some(actions) = &method.body_actions {
                    walk_actions(actions, &mut |expression| {
                        observe_geometry_expr(expression, &mut window_metrics_hit);
                        observe_expr(
                            expression,
                            &mut facts.capabilities,
                            &mut facts.permissions,
                            &mut size_hit,
                        );
                    });
                    facts.capabilities.uses_network_connectivity |=
                        actions_contain_network_status_subscription(actions);
                    let launches_task = actions_contain_task_launch(actions);
                    if actions_contain_untracked_task_launch(actions) {
                        facts
                            .untracked_task_launch_scopes
                            .components
                            .insert(component.name.clone());
                    }
                    facts.uses_task_launch |= launches_task;
                    facts.uses_with_animation |= actions_contain_with_animation(actions);
                    if launches_task {
                        facts
                            .task_launch_scopes
                            .components
                            .insert(component.name.clone());
                    }
                }
            }
            if size_hit {
                facts
                    .ui
                    .components
                    .entry(component.name.clone())
                    .or_default()
                    .size_class = true;
            }
            let component_ui = facts
                .ui
                .components
                .entry(component.name.clone())
                .or_default();
            component_ui.window_metrics |= window_metrics_hit || style_geometry_hit;
            facts.capabilities.uses_remote_image |= remote_hit;
        }

        // Widget UI is generated into a separate native target. Do not fold
        // its layout requirements into the app's SwiftUI/Compose feature set,
        // but do collect expression-level facts: localization resources,
        // plugin capabilities, and permissions are module-wide build inputs.
        // Providers and configuration defaults are expressions too, and may
        // contain localized expressions or native capability calls.
        for widget in &module.widgets {
            walk_expression(&widget.entry_provider, &mut |expression| {
                observe_expr(
                    expression,
                    &mut facts.capabilities,
                    &mut facts.permissions,
                    &mut false,
                );
            });
            if let Some(placeholder) = &widget.placeholder_provider {
                walk_expression(placeholder, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut false,
                    );
                });
            }
            if let Some(configuration) = &widget.configuration {
                walk_expression(&configuration.default, &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut false,
                    );
                });
            }
            walk_ir(
                &widget.body,
                &mut |node| record_text_font(node, &mut facts.ui),
                &mut |expression| {
                    observe_expr(
                        expression,
                        &mut facts.capabilities,
                        &mut facts.permissions,
                        &mut false,
                    );
                },
            );
        }

        facts.ui.status_bar = module.status_bar.is_some()
            || module
                .screens
                .iter()
                .any(|screen| screen.status_bar.is_some());
        visit_result_types(module, &mut facts.capabilities);
        facts
    }
}

/// Mutable state type shapes. Mirrors the backend state-kind derivation so
/// every target classifies states identically.
fn record_state(state: &State, types: &mut TypeFacts) {
    if matches!(
        &state.ty,
        Type::Optional(inner) if matches!(inner.as_ref(), Type::TaskHandle)
    ) {
        types.task_handle = true;
    }
    if state.is_native_class_instance_binding() {
        types.native_class_instance = true;
        return;
    }
    if !state.mutable {
        return;
    }
    match state.ty {
        Type::Numeric(NumericType::Int32) => {
            types.mutable_int32 = true;
        }
        Type::Numeric(NumericType::Int64) => {
            types.mutable_int64 = true;
        }
        Type::Numeric(NumericType::Float32) => {
            types.mutable_float32 = true;
        }
        Type::Numeric(NumericType::Float64) => {
            types.mutable_float64 = true;
        }
        Type::Array(_) => {
            types.mutable_list = true;
        }
        Type::Set(_) => {
            types.mutable_set = true;
        }
        Type::Map(_, _) => {
            types.mutable_map = true;
        }
        _ => {
            types.mutable_generic = true;
        }
    }
}

/// Node observations for one scope. Global UI groups accumulate across every
/// scope; scope atoms accumulate per scope; focus names and call edges are
/// collected alongside so no second walk is needed.
#[allow(clippy::too_many_arguments)]
fn observe_node(
    node: &Node,
    ui: &mut UiFacts,
    scope: Scope<'_>,
    calls: Option<&mut Vec<String>>,
    remote_hit: &mut bool,
    style_geometry_hit: &mut bool,
) {
    record_text_font(node, ui);
    fn scope_of<'a>(ui: &'a mut UiFacts, scope: Scope<'_>) -> &'a mut ScopeUi {
        match scope {
            Scope::App => &mut ui.app,
            Scope::Component(name) => ui.components.entry(name.to_owned()).or_default(),
        }
    }
    if node_uses_navigation_actions(node) {
        scope_of(ui, scope).navigation = true;
        scope_of(ui, scope).navigation_actions = true;
    }
    match node {
        Node::ViewInsets {
            padding, margin, ..
        } => {
            ui.style.padding |= padding.is_some() || margin.is_some();
            ui.style.modifier |= padding.is_some() || margin.is_some();
            ui.style.dp |= padding.is_some() || margin.is_some();
        }
        Node::SafeAreaInset { plan, .. } => {
            ui.layout.safe_area_inset = true;
            ui.layout.safe_area_endpoint |= matches!(
                plan.scroll_owner,
                crate::adaptive_layout::ScrollOwnerResolution::Unique(_)
                    | crate::adaptive_layout::ScrollOwnerResolution::RouteHost
            );
            ui.style.modifier = true;
        }
        Node::ScrollHeader { .. } => {
            ui.layout.scroll_header = true;
            ui.style.modifier = true;
        }
        Node::Appearance { .. } => ui.appearance = true,
        Node::SharedTransition { .. } => {
            ui.image.shared_element = true;
            ui.style.modifier = true;
        }
        Node::StatusBar { .. }
        | Node::Direction { .. }
        | Node::OnAppear { .. }
        | Node::OnDisappear { .. }
        | Node::OnFocus { .. }
        | Node::OnBlur { .. }
        | Node::OnActive { .. }
        | Node::NavigationTitle(_)
        | Node::OnInactive { .. }
        | Node::OnBackground { .. } => {}
        Node::Layout {
            kind, gap, style, ..
        } => {
            match kind {
                crate::LayoutKind::Column => ui.layout.column = true,
                crate::LayoutKind::Row => ui.layout.row = true,
                crate::LayoutKind::Stack => ui.layout.box_ = true,
            }
            if match gap {
                crate::NumberExpression::Dynamic(_) => true,
                crate::NumberExpression::Static(value) => *value > 0.0,
            } {
                ui.layout.spacing = true;
            }
            {
                let scope = scope_of(ui, scope);
                scope.adaptive_background |= style.background.as_ref().is_some_and(|color| {
                    matches!(
                        color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                });
                scope.adaptive_border |= style.border_color.as_ref().is_some_and(|color| {
                    matches!(
                        color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                });
                scope.adaptive_background |= style.effects.shadow.as_ref().is_some_and(|shadow| {
                    matches!(
                        &shadow.color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                });
            }
            *style_geometry_hit |= style_uses_screen_fraction(style);
            observe_style(style, &mut ui.style);
        }
        Node::ScrollView {
            style,
            component_ref,
            ..
        } => {
            ui.layout.scroll_view = true;
            ui.layout.scroll_view_ref |= component_ref.is_some();
            {
                let scope = scope_of(ui, scope);
                scope.adaptive_background |= style.background.as_ref().is_some_and(|color| {
                    matches!(
                        color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                });
                scope.adaptive_border |= style.border_color.as_ref().is_some_and(|color| {
                    matches!(
                        color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                });
                scope.adaptive_background |= style.effects.shadow.as_ref().is_some_and(|shadow| {
                    matches!(
                        &shadow.color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                });
            }
            *style_geometry_hit |= style_uses_screen_fraction(style);
            observe_style(style, &mut ui.style);
        }
        Node::Text { style, .. } => {
            ui.text.present = true;
            ui.text.reveal |= style.reveal.is_some();
            ui.text.font_weight |= style.font_weight.is_some();
            ui.text.line_height |= style.line_height.is_some();
            ui.text.sp |= style.font_size.is_some()
                || style.line_height.is_some()
                || style.letter_spacing.is_some();
            ui.text.selectable |= style.selectable;
            ui.text.color |= style.color.is_some();
            ui.style.dynamic_color |= style.color.as_ref().is_some_and(color_is_dynamic);
            ui.style.opacity |= style.opacity.is_some();
            observe_effects(&style.effects, &mut ui.style);
            ui.style.modifier |= style.opacity.is_some() || style.effects.has_modifiers();
            scope_of(ui, scope).adaptive_text |=
                style.color.as_ref().is_some_and(|color| {
                    matches!(
                        color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                }) || style.effects.shadow.as_ref().is_some_and(|shadow| {
                    matches!(
                        &shadow.color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    )
                });
        }
        Node::ContentUnavailable {
            icon,
            title_color,
            description_color,
            icon_tint,
            background,
            ..
        } => {
            ui.content_unavailable = true;
            observe_icon_expr(icon, ui);
            let foreground_colors = [
                title_color.as_ref(),
                description_color.as_ref(),
                icon_tint.as_ref(),
            ];
            ui.style.dynamic_color |= foreground_colors
                .iter()
                .flatten()
                .any(|color| matches!(color, crate::ColorExpression::Dynamic(_)))
                || icon_expr_has_dynamic_color(icon)
                || background
                    .as_ref()
                    .is_some_and(|color| matches!(color, crate::ColorExpression::Dynamic(_)));
            scope_of(ui, scope).adaptive_text |= foreground_colors.iter().flatten().any(|color| {
                matches!(
                    color,
                    crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                )
            });
            scope_of(ui, scope).adaptive_background |= background.as_ref().is_some_and(|color| {
                matches!(
                    color,
                    crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                )
            });
        }
        Node::Spacer { .. } => ui.layout.spacer = true,
        Node::Divider { color, .. } => {
            ui.layout.divider = true;
            ui.style.dynamic_color |= color_is_dynamic(color);
        }
        Node::Shape {
            fill, animation, ..
        } => {
            ui.layout.spacer = true;
            ui.style.width = true;
            ui.style.height = true;
            ui.style.background = true;
            ui.style.color = true;
            ui.style.dp = true;
            ui.style.modifier = true;
            scope_of(ui, scope).adaptive_background |= matches!(
                fill,
                crate::ColorExpression::Static(ColorValue::Adaptive { .. })
            );
            ui.style.dynamic_color |= matches!(fill, crate::ColorExpression::Dynamic(_));
            if let Some(animation) = animation {
                observe_animation(*animation, &mut ui.style);
            }
        }
        Node::Canvas { style, draws, .. } => {
            observe_style(style, &mut ui.style);
            ui.canvas = true;
            let mut adaptive_background = false;
            observe_canvas_draws(draws, ui, &mut adaptive_background);
            scope_of(ui, scope).adaptive_background |= adaptive_background;
        }
        Node::Button {
            icon,
            loading,
            style,
            shape,
            tint,
            glass,
            ..
        } => {
            ui.button.present = true;
            ui.button.loading |= loading.is_some();
            ui.button.bordered |= matches!(style, Some(ButtonStyle::Bordered));
            ui.button.custom_shape |= shape.is_some();
            ui.button.glass |= *glass;
            ui.style.dynamic_color |= matches!(tint, Some(crate::ColorExpression::Dynamic(_)));
            if let Some(icon) = icon {
                observe_icon_expr(icon, ui);
            }
        }
        Node::Form {
            background,
            children,
            ..
        } => {
            ui.layout.form = true;
            ui.style.dynamic_color |= background.as_ref().is_some_and(color_is_dynamic);
            record_child_layout(children, ui);
        }
        Node::FormSection {
            background,
            children,
            ..
        } => {
            ui.style.dynamic_color |= background.as_ref().is_some_and(color_is_dynamic);
            record_child_layout(children, ui);
        }
        Node::TextInput {
            secure,
            capitalization,
            autofill,
            return_key,
            text_color,
            placeholder_color,
            focused,
            component_ref,
            searchable,
            actions,
            ..
        } => {
            ui.text_input.present = true;
            ui.text_input.submit |= !actions.is_empty();
            ui.text_input.searchable |= *searchable;
            if *searchable {
                ui.system_icons
                    .insert(SystemIcon::Shared("search".to_owned()));
            }
            ui.text_input.focus |= focused.is_some() || component_ref.is_some();
            ui.text_input.secure |= *secure;
            ui.text_input.capitalization |= capitalization.is_some();
            ui.text_input.autofill |= autofill.is_some();
            ui.text_input.return_key |= return_key.is_some();
            ui.style.dynamic_color |= [text_color, placeholder_color]
                .into_iter()
                .any(|color| color.as_ref().is_some_and(color_is_dynamic));
        }
        Node::Toolbar { children, .. } => {
            ui.layout.row = true;
            ui.layout.spacing = true;
            ui.style.alignment = true;
            record_child_layout(children, ui);
        }
        Node::Switch { .. } => {
            ui.switch_present = true;
        }
        Node::Slider {
            tint,
            track_color,
            thumb_color,
            ..
        } => {
            ui.slider_present = true;
            ui.style.dynamic_color |= [tint, track_color, thumb_color]
                .into_iter()
                .any(|color| matches!(color, Some(crate::ColorExpression::Dynamic(_))));
        }
        Node::ProgressBar { style, .. } => {
            ui.progress_bar_present = true;
            if let Some(style) = style {
                ui.progress_bar_android_wave |= style.android_wave.is_some();
                ui.style.dynamic_color |= matches!(
                    style.tint.as_ref(),
                    Some(crate::ColorExpression::Dynamic(_))
                ) || matches!(
                    style.track_color.as_ref(),
                    Some(crate::ColorExpression::Dynamic(_))
                );
            }
        }
        Node::ProgressRing { style, .. } => {
            ui.progress_ring_present = true;
            if let Some(style) = style {
                ui.progress_ring_android_wave |= style.android_wave.is_some();
                ui.style.dynamic_color |= matches!(
                    style.tint.as_ref(),
                    Some(crate::ColorExpression::Dynamic(_))
                ) || matches!(
                    style.track_color.as_ref(),
                    Some(crate::ColorExpression::Dynamic(_))
                );
            }
        }
        Node::SegmentedControl {
            tint,
            background,
            text_color,
            selected_text_color,
            border_color,
            ..
        } => {
            ui.segmented_control_present = true;
            let colors = [
                tint.as_ref(),
                background.as_ref(),
                text_color.as_ref(),
                selected_text_color.as_ref(),
                border_color.as_ref(),
            ];
            ui.style.color |= colors.into_iter().any(|color| color.is_some());
            ui.style.dynamic_color |= colors
                .into_iter()
                .flatten()
                .any(|color| matches!(color, crate::ColorExpression::Dynamic(_)));
        }
        Node::Picker {
            icon,
            item_icons,
            tint,
            ..
        } => {
            ui.picker_present = true;
            ui.style.dynamic_color |= matches!(tint, Some(crate::ColorExpression::Dynamic(_)));
            if let Some(icon) = icon {
                observe_icon_expr(icon, ui);
            }
            if let Some(item_icons) = item_icons {
                observe_icon_expr(item_icons, ui);
            }
        }
        Node::PickerDate { props } => {
            ui.date_picker_present = true;
            let colors = [
                props.tint.as_ref(),
                props.text_color.as_ref(),
                props.background_color.as_ref(),
                props.picker_background_color.as_ref(),
                props.border_color.as_ref(),
            ];
            ui.style.dynamic_color |= colors
                .into_iter()
                .flatten()
                .any(|color| matches!(color, crate::ColorExpression::Dynamic(_)));
            scope_of(ui, scope).adaptive_text |= colors.into_iter().flatten().any(|color| {
                matches!(
                    color,
                    crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                )
            });
        }
        Node::Image {
            source,
            placeholder,
            style,
            shared_element,
            ..
        } => {
            ui.image.asset |= matches!(source, ImageSource::Asset(_));
            ui.image.gif_asset |= matches!(
                source,
                ImageSource::Asset(name) if name.to_ascii_lowercase().ends_with(".gif")
            );
            ui.image.shared_element |= shared_element.is_some();
            *remote_hit |= matches!(
                source,
                ImageSource::RemoteUrl(_) | ImageSource::LocalFile(_)
            );
            ui.image.placeholder |= placeholder.is_some();
            observe_style(style, &mut ui.style);
        }
        Node::SystemIcon { icon, tint, .. } => {
            ui.system_icons.insert(icon.clone());
            ui.style.dynamic_color |= matches!(tint, Some(crate::ColorExpression::Dynamic(_)));
        }
        Node::FontIcon {
            font_resource,
            glyph,
            layers,
            tint,
            layer_colors,
            ..
        } => {
            ui.font_icons = true;
            record_icon_font(ui, font_resource, icon_codepoint(glyph), layers);
            ui.style.color |= tint.is_some() || !layer_colors.is_empty();
            ui.style.dynamic_color |= matches!(tint, Some(crate::ColorExpression::Dynamic(_)))
                || layer_colors
                    .iter()
                    .any(|c| matches!(c, crate::ColorExpression::Dynamic(_)));
        }
        Node::Icon { icon } => {
            observe_icon_expr(icon, ui);
        }
        Node::LinearGradient {
            start_color,
            end_color,
            ..
        } => {
            ui.linear_gradient = true;
            ui.style.dynamic_color |= color_is_dynamic(start_color) || color_is_dynamic(end_color);
        }
        Node::Pressable {
            children,
            haptic,
            fill_max_size,
            actions,
            double_tap_actions,
            long_press_actions,
            context_menu,
            drag_parameters,
            drag_actions,
            pinch_parameter,
            pointer_parameters,
            ..
        } => {
            ui.pressable.present = true;
            ui.pressable.fill_max_size |= *fill_max_size;
            scope_of(ui, scope).haptic |= haptic.is_some();
            let long_press = !long_press_actions.is_empty();
            let double_tap = !double_tap_actions.is_empty();
            let has_pointer = pointer_parameters.len() == 5;
            ui.pressable.context_menu |= !context_menu.is_empty();
            ui.pressable.long_press |= long_press;
            ui.pressable.double_tap |= double_tap;
            let has_drag = drag_parameters.len() == 4;
            let has_pinch = pinch_parameter.is_some();
            ui.pressable.drag |= has_drag;
            ui.pressable.drag_without_pinch |= has_drag && !has_pinch;
            if has_drag {
                let reads_velocity = crate::walk::actions_reference_state(
                    drag_actions,
                    &[drag_parameters[2].as_str(), drag_parameters[3].as_str()],
                );
                ui.pressable.drag_velocity_without_pinch |= reads_velocity && !has_pinch;
                ui.pressable.drag_velocity_with_pinch |= reads_velocity && has_pinch;
            }
            ui.pressable.pinch |= has_pinch;
            ui.pressable.pointer |= has_pointer;
            ui.pressable.clickable |=
                !actions.is_empty() && !long_press && !double_tap && context_menu.is_empty();
            record_child_layout(children, ui);
        }
        Node::NavigationLink { children, .. } => {
            ui.navigation_link = true;
            scope_of(ui, scope).navigation = true;
            record_child_layout(children, ui);
        }
        Node::NavigationSplitView {
            sidebar, detail, ..
        } => {
            ui.navigation_split_view = true;
            scope_of(ui, scope).navigation = true;
            record_child_layout(sidebar, ui);
            record_child_layout(detail, ui);
        }
        Node::Link { children, .. } => {
            scope_of(ui, scope).link = true;
            record_child_layout(children, ui);
        }
        Node::Accessibility {
            hint,
            role,
            children,
            ..
        } => {
            ui.accessibility.present = true;
            ui.accessibility.hint |= hint.is_some();
            ui.accessibility.role |=
                matches!(role, AccessibilityRole::Button | AccessibilityRole::Image);
            ui.accessibility.heading |= matches!(role, AccessibilityRole::Header);
            record_child_layout(children, ui);
        }
        Node::KeyboardAware { dismiss, .. } => {
            ui.keyboard_aware = true;
            scope_of(ui, scope).keyboard_interactive |=
                matches!(dismiss, KeyboardDismissMode::Interactive);
        }
        Node::BottomSheet {
            is_presented,
            background_color,
            scrim_color,
            children,
            ..
        } => {
            ui.bottom_sheet.present = true;
            if let Some(state) = is_presented {
                scope_of(ui, scope).referenced_states.insert(state.clone());
            }
            ui.style.dynamic_color |=
                matches!(background_color, Some(crate::ColorExpression::Dynamic(_)))
                    || matches!(scrim_color, Some(crate::ColorExpression::Dynamic(_)));
            record_child_layout(children, ui);
        }
        Node::Dialog { children, .. } => {
            ui.dialog_present = true;
            record_child_layout(children, ui);
        }
        Node::ConfirmationDialog { children, .. } => {
            ui.dialog_present = true;
            record_child_layout(children, ui);
        }
        Node::AppBottomBar {
            tint,
            tabs,
            custom_bar,
            ..
        } => {
            ui.bottom_bar.present = true;
            ui.bottom_bar.adaptive_tabs = true;
            ui.style.dynamic_color |= matches!(tint, Some(crate::ColorExpression::Dynamic(_)));
            for tab in tabs {
                ui.bottom_bar.search_role |= tab.role.as_deref() == Some("search");
                let has_searchable = tab
                    .navigation_title
                    .as_ref()
                    .is_some_and(|nav| nav.searchable.is_some());
                ui.bottom_bar.searchable |= has_searchable;
                ui.bottom_bar.navigation_title |= tab.navigation_title.is_some();
                if has_searchable {
                    ui.text_input.present = true;
                    ui.text_input.searchable = true;
                    ui.text_input.submit = true;
                    ui.text_input.capitalization = true;
                    ui.system_icons
                        .insert(SystemIcon::Shared("search".to_owned()));
                }
                if let Some(icon) = &tab.icon {
                    observe_icon_expr(icon, ui);
                }
                ui.bottom_bar.tab_badge |= tab.badge.is_some();
                record_child_layout(&tab.children, ui);
            }
            if let Some(custom_bar) = custom_bar {
                record_child_layout(custom_bar, ui);
            }
        }
        Node::PagePager { pages, .. } => {
            ui.page_pager = true;
            for page in pages {
                record_child_layout(page, ui);
            }
        }
        Node::RefreshControl { children, .. } => {
            ui.refresh.present = true;
            if !contains_scrollable(children) {
                ui.refresh.scroll_variant = true;
            }
            record_child_layout(children, ui);
        }
        Node::ForEach { children, .. } => {
            record_child_layout(children, ui);
        }
        Node::FastList { plan } => {
            let axis = plan.axis();
            let grid = matches!(
                axis,
                ListAxis::Grid { .. } | ListAxis::AutoGrid { .. } | ListAxis::Masonry { .. }
            );
            ui.lists.any = true;
            ui.lists.virtualized |= !plan.uses_platform_list();
            ui.lists.reverse_layout |= plan.reverse_layout();
            ui.lists.page_snap |= plan.page_snap();
            ui.lists.sectioned |= matches!(plan.as_ref(), ListPlan::Sections { .. });
            match axis {
                ListAxis::Vertical => {
                    if !matches!(plan.as_ref(), ListPlan::Sections { .. }) {
                        ui.lists.vertical = true;
                    }
                }
                ListAxis::Horizontal => ui.lists.horizontal = true,
                ListAxis::Grid { .. } => ui.lists.grid = true,
                ListAxis::AutoGrid { .. } => ui.lists.grid = true,
                ListAxis::Masonry { .. } => {
                    ui.lists.grid = true;
                    ui.lists.masonry = true;
                }
            }
            ui.lists.sticky_header |= plan.sticky_header().is_some();
            ui.lists.section_header |= plan.section_header().is_some();
            ui.lists.swipe_actions |= plan.swipe_actions().is_some();
            ui.lists.reorderable |= plan.on_move().is_some();
            ui.lists.refresh_fused |= plan.refresh().is_some();
            if plan.scroll_position().is_some() {
                ui.lists.scroll_position |= !grid;
                ui.lists.scroll_position_grid |= grid;
            }
            if plan.on_scroll().is_some() || plan.on_scroll_begin_drag().is_some() {
                ui.lists.scroll_events |= !grid;
                ui.lists.scroll_events_grid |= grid;
            }
            if plan.on_end_reached().is_some() {
                ui.lists.end_reached |= !grid;
                ui.lists.end_reached_grid |= grid;
                ui.lists.end_reached_task_launch |= plan
                    .on_end_reached()
                    .is_some_and(actions_contain_task_launch);
            }
            ui.lists.item_extent |= plan.item_extent().is_some();
            record_child_layout(plan.children(), ui);
        }
        Node::If {
            then_body,
            else_body,
            transition,
            ..
        } => {
            ui.conditional_transition |= transition.is_some();
            record_child_layout(then_body, ui);
            if let Some(else_body) = else_body {
                record_child_layout(else_body, ui);
            }
        }
        Node::When { transition, .. } => {
            ui.conditional_transition |= transition.is_some();
        }
        Node::SelectionScope { children, .. } => {
            record_child_layout(children, ui);
        }
        Node::Content | Node::NavigationStack { .. } | Node::NativeComponentCall { .. } => {}
        Node::ComponentCall { name, .. } => {
            if let Some(calls) = calls {
                calls.push(name.clone());
            }
        }
    }
}

fn observe_icon_expr(expr: &Expr, ui: &mut UiFacts) {
    match expr {
        Expr::Icon(spec) => observe_icon_spec(spec, ui),
        Expr::IconWith {
            base,
            color,
            layer_colors,
            ..
        } => {
            observe_icon_expr(base, ui);
            ui.style.color |= color.is_some() || !layer_colors.is_empty();
            ui.style.dynamic_color |= color
                .as_ref()
                .is_some_and(|c| matches!(c, crate::ColorExpression::Dynamic(_)))
                || layer_colors
                    .iter()
                    .any(|c| matches!(c, crate::ColorExpression::Dynamic(_)));
        }
        Expr::Array(elements) => {
            for element in elements {
                observe_icon_expr(element, ui);
            }
        }
        Expr::Conditional {
            then_value,
            else_value,
            ..
        } => {
            observe_icon_expr(then_value, ui);
            observe_icon_expr(else_value, ui);
        }
        _ => {}
    }
}

fn icon_expr_has_dynamic_color(expr: &Expr) -> bool {
    match expr {
        Expr::Icon(spec) => {
            spec.color
                .as_ref()
                .is_some_and(|color| matches!(color, crate::ColorExpression::Dynamic(_)))
                || spec
                    .layer_colors
                    .iter()
                    .any(|color| matches!(color, crate::ColorExpression::Dynamic(_)))
        }
        Expr::IconWith {
            base,
            color,
            layer_colors,
            ..
        } => {
            color
                .as_ref()
                .is_some_and(|c| matches!(c, crate::ColorExpression::Dynamic(_)))
                || layer_colors
                    .iter()
                    .any(|c| matches!(c, crate::ColorExpression::Dynamic(_)))
                || icon_expr_has_dynamic_color(base)
        }
        _ => false,
    }
}

fn observe_icon_spec(icon: &crate::IconSpec, ui: &mut UiFacts) {
    match &icon.source {
        crate::IconSource::System(system) => {
            ui.system_icons.insert(system.clone());
        }
        crate::IconSource::FontGlyph {
            font_resource,
            glyph,
            layers,
            ..
        } => {
            ui.font_icons = true;
            record_icon_font(ui, font_resource, Some(*glyph), layers);
        }
    }
    ui.style.color |= icon.color.is_some();
    ui.style.dynamic_color |= icon
        .color
        .as_ref()
        .is_some_and(|color| matches!(color, crate::ColorExpression::Dynamic(_)));
}

fn record_text_font(node: &Node, ui: &mut UiFacts) {
    let family = match node {
        Node::Text { style, .. } => style.font_family.as_deref(),
        Node::TextInput { font_family, .. } => font_family.as_deref(),
        _ => None,
    };
    if let Some(family) = family {
        ui.text_font_families.insert(family.to_ascii_lowercase());
    }
}

fn observe_canvas_draws(
    draws: &[crate::CanvasDraw],
    ui: &mut UiFacts,
    adaptive_background: &mut bool,
) {
    for draw in draws {
        match draw {
            crate::CanvasDraw::Circle { fill, stroke, .. }
            | crate::CanvasDraw::Rectangle { fill, stroke, .. }
            | crate::CanvasDraw::Path { fill, stroke, .. } => {
                for color in std::iter::once(fill).chain(stroke.iter()) {
                    ui.style.dynamic_color |= color_is_dynamic(color);
                    *adaptive_background |= matches!(
                        color,
                        crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                    );
                }
            }
            crate::CanvasDraw::Line { color, .. } => {
                ui.style.dynamic_color |= color_is_dynamic(color);
                *adaptive_background |= matches!(
                    color,
                    crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                );
            }
            crate::CanvasDraw::Image { asset, .. } => {
                ui.canvas_image = true;
                ui.image.asset = true;
                ui.image.gif_asset |= asset.to_ascii_lowercase().ends_with(".gif");
            }
            crate::CanvasDraw::Text { color, .. } => {
                ui.canvas_text = true;
                ui.style.dynamic_color |= color_is_dynamic(color);
                *adaptive_background |= matches!(
                    color,
                    crate::ColorExpression::Static(ColorValue::Adaptive { .. })
                );
            }
            crate::CanvasDraw::Conditional {
                then_draws,
                else_draws,
                ..
            } => {
                observe_canvas_draws(then_draws, ui, adaptive_background);
                observe_canvas_draws(else_draws, ui, adaptive_background);
            }
            crate::CanvasDraw::ForEach { draws, .. } => {
                observe_canvas_draws(draws, ui, adaptive_background);
            }
        }
    }
}

fn icon_codepoint(expression: &Expr) -> Option<u32> {
    match expression {
        Expr::Number { raw, .. } => raw.parse().ok(),
        Expr::Located { expression, .. } => icon_codepoint(expression),
        _ => None,
    }
}

fn record_icon_font(
    ui: &mut UiFacts,
    resource: &str,
    glyph: Option<u32>,
    layers: &[crate::IconGlyphLayer],
) {
    let entry = ui
        .icon_font_codepoints
        .entry(resource.to_owned())
        .or_insert_with(|| Some(BTreeSet::new()));
    if let Some(glyph) = glyph {
        if let Some(codepoints) = entry.as_mut() {
            codepoints.insert(glyph);
            codepoints.extend(layers.iter().map(|layer| layer.glyph));
        }
    } else {
        *entry = None;
    }
}

fn actions_use_navigation(actions: &[crate::Action]) -> bool {
    let mut found = false;
    crate::walk::walk_action_tree(actions, &mut |action| {
        found |= matches!(
            action,
            crate::Action::NavigationPush { .. }
                | crate::Action::NavigationBack
                | crate::Action::NavigationBackWithResult { .. }
                | crate::Action::NavigationCommand(_)
        );
    });
    found
}

fn node_uses_navigation_actions(node: &Node) -> bool {
    match node {
        Node::OnAppear { actions, .. }
        | Node::OnDisappear { actions }
        | Node::OnActive { actions }
        | Node::OnInactive { actions }
        | Node::OnBackground { actions }
        | Node::Button { actions, .. }
        | Node::RefreshControl { actions, .. } => actions_use_navigation(actions),
        Node::TextInput {
            actions,
            on_focus,
            on_change,
            ..
        } => {
            actions_use_navigation(actions)
                || on_focus.as_deref().is_some_and(actions_use_navigation)
                || on_change
                    .as_ref()
                    .is_some_and(|change| actions_use_navigation(&change.actions))
        }
        Node::Pressable {
            actions,
            double_tap_actions,
            long_press_actions,
            drag_actions,
            pinch_actions,
            pointer_actions,
            ..
        } => [
            actions,
            double_tap_actions,
            long_press_actions,
            drag_actions,
            pinch_actions,
            pointer_actions,
        ]
        .into_iter()
        .any(|actions| actions_use_navigation(actions)),
        Node::BottomSheet { on_dismiss, .. } => actions_use_navigation(on_dismiss),
        Node::FastList { plan } => {
            plan.on_end_reached().is_some_and(actions_use_navigation)
                || plan.on_scroll().is_some_and(actions_use_navigation)
                || plan
                    .on_scroll_begin_drag()
                    .is_some_and(actions_use_navigation)
                || plan
                    .refresh()
                    .is_some_and(|refresh| actions_use_navigation(&refresh.actions))
        }
        Node::NativeComponentCall { event_handlers, .. } => event_handlers
            .iter()
            .any(|handler| actions_use_navigation(&handler.actions)),
        _ => false,
    }
}

/// More than one child implies a column container.
fn record_child_layout(children: &[Node], ui: &mut UiFacts) {
    if children.len() > 1 {
        ui.layout.multi_child = true;
    }
}

/// View-style observations shared by every layout node.
fn is_screen_width_fraction(dim: Option<&crate::DimensionExpression>) -> bool {
    matches!(
        dim.and_then(|d| d.as_static()),
        Some(crate::Dimension::ScreenWidthFraction(_))
    )
}

fn is_screen_height_fraction(dim: Option<&crate::DimensionExpression>) -> bool {
    matches!(
        dim.and_then(|d| d.as_static()),
        Some(crate::Dimension::ScreenHeightFraction(_))
    )
}

fn is_fill_dimension(dim: Option<&crate::DimensionExpression>) -> bool {
    matches!(
        dim.and_then(|d| d.as_static()),
        Some(crate::Dimension::Fill)
    )
}

fn observe_style(style: &ViewStyle, facts: &mut StyleFacts) {
    facts.alignment |= style.alignment.is_some();
    facts.width |= style.width.is_some();
    facts.height |= style.height.is_some();
    facts.screen_width_fraction |= is_screen_width_fraction(style.width.as_ref())
        || is_screen_width_fraction(style.min_width.as_ref())
        || is_screen_width_fraction(style.max_width.as_ref());
    facts.screen_height_fraction |= is_screen_height_fraction(style.height.as_ref())
        || is_screen_height_fraction(style.min_height.as_ref())
        || is_screen_height_fraction(style.max_height.as_ref());
    facts.fill_max_width |= is_fill_dimension(style.width.as_ref());
    facts.fill_max_height |= is_fill_dimension(style.height.as_ref());
    facts.width_in |= style.min_width.is_some() || style.max_width.is_some();
    facts.height_in |= style.min_height.is_some() || style.max_height.is_some();
    facts.background |= style.background.is_some();
    facts.border |= style.border_color.is_some();
    facts.corner_radius |= style.corner_radius.is_some() || style.corner_radius_bottom.is_some();
    facts.corner_radius |= style.border_color.is_some();
    facts.opacity |= style.opacity.is_some();
    observe_effects(&style.effects, facts);
    facts.marquee |= style.marquee.is_some();
    if let Some(animation) = style.animation {
        observe_animation(animation, facts);
    }
    facts.modifier |= style.has_modifiers();
    facts.color |= style.background.is_some() || style.border_color.is_some();
    facts.dynamic_color |= style.background.as_ref().is_some_and(color_is_dynamic)
        || style.border_color.as_ref().is_some_and(color_is_dynamic);
    facts.glass |= style.effects.glass.is_some();
    facts.dp |= style.width.is_some()
        || style.height.is_some()
        || style.min_width.is_some()
        || style.max_width.is_some()
        || style.min_height.is_some()
        || style.max_height.is_some()
        || style.corner_radius.is_some()
        || style.corner_radius_bottom.is_some()
        || style.border_width.is_some()
        || style.effects.blur.is_some()
        || style.effects.shadow.is_some()
        || style.effects.clip_rounded.is_some();
}

fn style_uses_screen_fraction(style: &ViewStyle) -> bool {
    is_screen_width_fraction(style.width.as_ref())
        || is_screen_width_fraction(style.min_width.as_ref())
        || is_screen_width_fraction(style.max_width.as_ref())
        || is_screen_height_fraction(style.height.as_ref())
        || is_screen_height_fraction(style.min_height.as_ref())
        || is_screen_height_fraction(style.max_height.as_ref())
}

fn observe_animation(animation: AnimationSpec, facts: &mut StyleFacts) {
    facts.animation = true;
    match animation {
        AnimationSpec::Spring { .. } => facts.spring = true,
        AnimationSpec::Tween { easing, .. } => match easing {
            AnimationEasing::Linear => facts.linear = true,
            AnimationEasing::EaseIn => facts.ease_in = true,
            AnimationEasing::EaseOut => facts.ease_out = true,
            AnimationEasing::EaseInOut => facts.ease_in_out = true,
            AnimationEasing::CubicBezier { .. } => {}
        },
        AnimationSpec::EaseIn => facts.ease_in = true,
        AnimationSpec::EaseOut => facts.ease_out = true,
        AnimationSpec::EaseInOut => facts.ease_in_out = true,
        AnimationSpec::Linear => facts.linear = true,
    }
}

fn observe_effects(effects: &crate::ViewEffects, facts: &mut StyleFacts) {
    facts.scale |= effects.scale.is_some() || effects.scale_y.is_some();
    facts.translation |= effects.offset_y.is_some();
    facts.rotation |= effects.rotation.is_some();
    facts.shadow |= effects.shadow.is_some();
    facts.blur |= effects.blur.is_some();
    facts.clip |= effects.clip_rounded.is_some();
    facts.z_index |= effects.z_index.is_some();
    facts.corner_radius |= effects.clip_rounded.is_some();
    facts.color |= effects.shadow.is_some();
    facts.dynamic_color |= effects
        .shadow
        .as_ref()
        .is_some_and(|shadow| color_is_dynamic(&shadow.color))
        || effects
            .glass
            .as_ref()
            .and_then(|glass| glass.tint.as_ref())
            .is_some_and(color_is_dynamic);
    facts.glass |= effects.glass.is_some();
    facts.dp |= effects.offset_y.is_some()
        || effects.shadow.is_some()
        || effects.blur.is_some()
        || effects.clip_rounded.is_some();
}

fn color_is_dynamic(color: &crate::ColorExpression) -> bool {
    matches!(color, crate::ColorExpression::Dynamic(_))
}

/// Expression observations: capability signals, permission signals, and
/// size-class signals (merged into the scope by the caller).
fn actions_contain_network_status_subscription(actions: &[crate::Action]) -> bool {
    actions.iter().any(|action| match action {
        crate::Action::NetworkStatusSubscribe { .. } => true,
        crate::Action::NativeEventSubscribe { actions, .. } => {
            actions_contain_network_status_subscription(actions)
        }
        crate::Action::If {
            then_branch,
            else_branch,
            ..
        } => {
            actions_contain_network_status_subscription(then_branch)
                || else_branch
                    .as_deref()
                    .is_some_and(actions_contain_network_status_subscription)
        }
        crate::Action::For { body, .. }
        | crate::Action::ForMap { body, .. }
        | crate::Action::While { body, .. } => actions_contain_network_status_subscription(body),
        crate::Action::TryCatch {
            body,
            error_catches,
            catch_body,
        } => {
            actions_contain_network_status_subscription(body)
                || error_catches
                    .iter()
                    .any(|arm| actions_contain_network_status_subscription(&arm.body))
                || catch_body
                    .as_deref()
                    .is_some_and(actions_contain_network_status_subscription)
        }
        _ => false,
    })
}

fn actions_contain_with_animation(actions: &[crate::Action]) -> bool {
    let mut found = false;
    walk_action_tree(actions, &mut |action| {
        found |= matches!(action, crate::Action::WithAnimation { .. });
    });
    found
}

fn observe_geometry_expr(expression: &Expr, window_metrics: &mut bool) {
    match expression {
        Expr::ScreenWidth | Expr::ScreenHeight | Expr::SystemInset(_) => *window_metrics = true,
        _ => {}
    }
}

fn collect_node_state_refs(node: &Node, out: &mut BTreeSet<String>) {
    match node {
        Node::TextInput { state, .. }
        | Node::Switch { state, .. }
        | Node::Slider { state, .. }
        | Node::SegmentedControl { state, .. }
        | Node::Picker { state, .. } => {
            out.insert(state.clone());
        }
        Node::PagePager {
            state, progress, ..
        } => {
            out.insert(state.clone());
            out.extend(progress.iter().cloned());
        }
        Node::PickerDate { props } => {
            for extra in [
                props.timestamp_state.as_ref(),
                props.start_timestamp_state.as_ref(),
                props.end_timestamp_state.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                out.insert(extra.clone());
            }
        }
        Node::AppBottomBar { state, tabs, .. } => {
            if !state.is_empty() {
                out.insert(state.clone());
            }
            for tab in tabs {
                if let Some(search_state) = tab
                    .navigation_title
                    .as_ref()
                    .and_then(|nav| nav.searchable.as_ref())
                {
                    out.insert(search_state.clone());
                }
            }
        }
        Node::NavigationSplitView { detail_visible, .. } => {
            out.insert(detail_visible.clone());
        }
        Node::BottomSheet {
            is_presented: Some(state),
            ..
        } => {
            out.insert(state.clone());
        }
        Node::FastList { plan } => {
            if let Some(scroll_position) = plan.scroll_position() {
                out.insert(scroll_position.to_owned());
            }
        }
        _ => {}
    }
}

fn collect_action_state_refs(actions: &[crate::Action], out: &mut BTreeSet<String>) {
    walk_action_tree(actions, &mut |action| match action {
        crate::Action::Assign { name, .. } | crate::Action::CollectionMutation { name, .. } => {
            out.insert(name.clone());
        }
        crate::Action::TaskLaunch {
            handle: Some(handle),
            ..
        } => {
            out.insert(handle.clone());
        }
        crate::Action::TaskCancel { handle } => {
            out.insert(handle.clone());
        }
        crate::Action::WithAnimation {
            animated_states, ..
        } => {
            out.extend(animated_states.iter().cloned());
        }
        _ => {}
    });
    walk_actions(actions, &mut |expression| {
        if let Expr::State(name, _) = expression {
            out.insert(name.clone());
        }
    });
}

fn observe_expr(
    expression: &Expr,
    capabilities: &mut Capabilities,
    permissions: &mut PermissionFacts,
    size_hit: &mut bool,
) {
    if matches!(expression, Expr::LocalizedText { .. }) {
        capabilities.uses_localized_strings = true;
    }
    if matches!(expression, Expr::ResultOk { .. } | Expr::ResultErr { .. }) {
        capabilities.uses_result = true;
    }
    if let Expr::NativeCall {
        return_type,
        codecs,
        ..
    } = expression
    {
        capabilities.uses_result |=
            type_uses_result(return_type) || codecs.iter().any(|codec| type_uses_result(&codec.ty));
    }
    // Validated core calls carry the same capability signal as their
    // `NativeCall` spelling; match both so lowering shapes cannot hide
    // platform API usage from capability analysis.
    match expression {
        Expr::NetworkFetch(_) => {
            capabilities.uses_network_api = true;
        }
        Expr::NetworkDownload { .. } => {
            capabilities.uses_network_api = true;
        }
        Expr::FileReadText { .. }
        | Expr::FileReadBytes { .. }
        | Expr::FileWriteText { .. }
        | Expr::FileWriteBytes { .. }
        | Expr::FileDelete { .. } => {
            capabilities.uses_file_api = true;
            capabilities.uses_file_async = true;
        }
        Expr::FileExists { .. } => {
            capabilities.uses_file_api = true;
        }
        Expr::PathJoin { .. } => {
            capabilities.uses_path_api = true;
        }
        Expr::TimeCall { is_async, .. } => {
            capabilities.uses_time = true;
            capabilities.uses_result |= *is_async;
        }
        _ => {}
    }
    if let Expr::NativeCall {
        namespace,
        name,
        codecs,
        ..
    } = expression
    {
        match namespace.as_str() {
            "Network" => match name.as_str() {
                "isOnline" => capabilities.uses_network_connectivity = true,
                _ => capabilities.uses_network_api = true,
            },
            "Path" => capabilities.uses_path_api = true,
            "File" => {
                capabilities.uses_file_api = true;
                capabilities.uses_file_async |= name != "exists";
            }
            "Keyboard" => capabilities.uses_keyboard_api |= name == "dismiss",
            "Number" => capabilities.uses_number_formatting |= name == "formatCurrency",
            "Locale" => {
                capabilities.uses_locale_api = true;
            }
            "AppIcon" => capabilities.uses_app_icon_api |= name == "set",
            "Json" => capabilities.uses_json_api = true,
            "Regex" => capabilities.uses_regex_api = true,
            "Crypto" => capabilities.uses_crypto_api = true,
            "SecureStorage" => capabilities.uses_secure_storage_api = true,
            "Storage" => {
                capabilities.uses_storage_api = true;
                capabilities.uses_json_api |=
                    matches!(name.as_str(), "get" | "set") && !codecs.is_empty();
            }
            "Clipboard" => capabilities.uses_clipboard_api = true,
            "Haptics" => capabilities.uses_haptics_api = true,
            "Screen" => capabilities.uses_screen_orientation_api |= name == "lockOrientation",
            _ => {}
        }
    }
    if matches!(
        expression,
        Expr::NativeCall { namespace, name, .. }
        if namespace == "Permissions" && matches!(name.as_str(), "status" | "request")
    ) || matches!(expression, Expr::PermissionOp { .. })
    {
        permissions.present = true;
    }
    if matches!(
        expression,
        Expr::NativeCall { namespace, name, .. } if namespace == "Permissions" && name == "request"
    ) || matches!(
        expression,
        Expr::PermissionOp {
            op: PermissionOpKind::Request,
            ..
        }
    ) {
        permissions.request = true;
    }
    *size_hit |= matches!(
        expression,
        Expr::IsRegularWidth | Expr::IsCompactWidth | Expr::IsRegularHeight | Expr::IsCompactHeight
    );
    record_permission_usage(expression, permissions);
}

fn record_permission_usage(expression: &Expr, permissions: &mut PermissionFacts) {
    let (op, permission) = match expression {
        Expr::PermissionOp { op, permission } => (op, permission.as_ref()),
        _ => return,
    };
    let permission = match permission {
        Expr::EnumValue {
            enum_name,
            case_name,
            ..
        } if enum_name == "Permission" => match case_name.as_str() {
            "Camera" => Some(Permission::Camera),
            "Microphone" => Some(Permission::Microphone),
            "Photos" => Some(Permission::Photos),
            "Location" => Some(Permission::Location),
            "Notifications" => Some(Permission::Notifications),
            "Contacts" => Some(Permission::Contacts),
            "Calendar" => Some(Permission::Calendar),
            "Bluetooth" => Some(Permission::Bluetooth),
            "Motion" => Some(Permission::Motion),
            _ => None,
        },
        _ => None,
    };
    if let Some(permission) = permission {
        permissions.used.insert(permission);
        if *op == PermissionOpKind::Request {
            permissions.requested.insert(permission);
        }
    } else {
        permissions.dynamic = true;
        if *op == PermissionOpKind::Request {
            permissions.dynamic_request = true;
        }
    }
}

/// Whether a declared type contains `Result` at any depth, including nested
/// collections and nested struct fields.
fn type_uses_result(ty: &Type) -> bool {
    match ty {
        Type::Result(_, _) => true,
        Type::Optional(inner) | Type::Array(inner) | Type::Set(inner) | Type::Signal(inner) => {
            type_uses_result(inner)
        }
        Type::Map(key, value) | Type::Pair(key, value) => {
            type_uses_result(key) || type_uses_result(value)
        }
        Type::Triple(first, second, third) => {
            type_uses_result(first) || type_uses_result(second) || type_uses_result(third)
        }
        Type::Struct { fields, .. } => fields.iter().any(|(_, field)| type_uses_result(field)),
        _ => false,
    }
}

/// Visit every declared type position in the module exactly once. All
/// reachable expressions are already visited exactly once by the expression
/// walks above; result constructors are detected there.
fn visit_result_types(module: &Module, capabilities: &mut Capabilities) {
    for state in &module.states {
        capabilities.uses_result |= type_uses_result(&state.ty);
    }
    for declaration in &module.structs {
        capabilities.uses_result |= declaration
            .fields
            .iter()
            .any(|field| type_uses_result(&field.ty));
    }
    for function in &module.functions {
        capabilities.uses_result |= type_uses_result(&function.return_type);
        capabilities.uses_result |= function
            .parameters
            .iter()
            .any(|parameter| type_uses_result(&parameter.ty));
        capabilities.uses_result |= function
            .locals
            .iter()
            .any(|local| type_uses_result(&local.ty));
    }
    for screen in &module.screens {
        capabilities.uses_result |= screen
            .parameters
            .iter()
            .any(|parameter| type_uses_result(&parameter.ty));
        capabilities.uses_result |= screen
            .states
            .iter()
            .any(|state| type_uses_result(&state.ty));
    }
    for component in &module.components {
        capabilities.uses_result |= component
            .parameters
            .iter()
            .any(|parameter| type_uses_result(&parameter.ty));
        capabilities.uses_result |= component
            .states
            .iter()
            .any(|state| type_uses_result(&state.ty));
    }
}

#[cfg(test)]
mod tests {
    use super::ModuleFacts;
    use crate::{
        Action, BottomBarTab, Expr, ImageScale, ImageSource, LayoutKind, Module, Node, SystemIcon,
        TextStyle, Type, ViewStyle,
    };

    fn empty_module(body: Vec<Node>) -> Module {
        Module {
            widgets: Vec::new(),
            app_name: "FactsTest".to_owned(),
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

    #[test]
    fn explicit_text_line_height_is_a_backend_capability_fact() {
        let module = empty_module(vec![Node::Text {
            value: Expr::String("Two lines".to_owned()),
            style: TextStyle {
                line_height: Some(crate::NumberExpression::Static(22.0)),
                ..TextStyle::default()
            },
        }]);

        assert!(ModuleFacts::analyze(&module).ui.text.line_height);
    }

    #[test]
    fn core_api_signals_match_capability_analysis() {
        let call = |namespace: &str, name: &str| Expr::NativeCall {
            receiver: None,
            namespace: namespace.to_owned(),
            name: name.to_owned(),
            arguments: Vec::new(),
            codecs: Vec::new(),
            return_type: crate::Type::String,
            source_span: None,
            is_async: true,
            is_throwing: false,
        };
        let module = empty_module(vec![Node::Layout {
            kind: LayoutKind::Column,
            gap: crate::NumberExpression::Static(0.0),
            style: ViewStyle::default(),
            children: vec![Node::Button {
                label: Expr::String("Load".to_owned()),
                icon: None,
                loading: None,
                disabled: None,
                style: None,
                size: None,
                shape: None,
                tint: None,
                glass: false,
                accessibility_label: None,
                actions: vec![
                    Action::Expression(call("Network", "fetch")),
                    Action::Expression(call("Path", "documents")),
                    Action::Expression(call("File", "readText")),
                    Action::Expression(call("Number", "formatCurrency")),
                    Action::Expression(call("SecureStorage", "get")),
                ],
            }],
        }]);

        let facts = ModuleFacts::analyze(&module);
        assert!(facts.capabilities.uses_network_api);
        assert!(facts.capabilities.uses_path_api);
        assert!(facts.capabilities.uses_file_api);
        assert!(facts.capabilities.uses_file_async);
        assert!(facts.capabilities.uses_number_formatting);
        assert!(facts.capabilities.uses_secure_storage_api);
        assert!(facts.ui.layout.column);
        assert!(facts.ui.button.present);
    }

    #[test]
    fn task_launches_without_stored_handles_get_an_owning_scope() {
        let module = empty_module(vec![Node::Button {
            label: Expr::String("Release cached media".to_owned()),
            icon: None,
            loading: None,
            disabled: None,
            style: None,
            size: None,
            shape: None,
            tint: None,
            glass: false,
            accessibility_label: None,
            actions: vec![Action::TaskLaunch {
                handle: None,
                executor: crate::TaskExecutor::Main,
                actions: Vec::new(),
            }],
        }]);

        let facts = ModuleFacts::analyze(&module);
        assert!(facts.uses_task_launch);
        assert!(facts.task_launch_scopes.app);
        assert!(facts.untracked_task_launch_scopes.app);
    }

    #[test]
    fn task_launches_with_explicit_handles_get_an_owning_scope() {
        let module = empty_module(vec![Node::Button {
            label: Expr::String("Refresh".to_owned()),
            icon: None,
            loading: None,
            disabled: None,
            style: None,
            size: None,
            shape: None,
            tint: None,
            glass: false,
            accessibility_label: None,
            actions: vec![Action::TaskLaunch {
                handle: Some("refreshTask".to_owned()),
                executor: crate::TaskExecutor::Main,
                actions: Vec::new(),
            }],
        }]);

        let facts = ModuleFacts::analyze(&module);
        assert!(facts.uses_task_launch);
        assert!(facts.task_launch_scopes.app);
        assert!(!facts.untracked_task_launch_scopes.app);
    }

    #[test]
    fn bordered_button_styles_are_reported_for_native_helper_gating() {
        let module = empty_module(vec![Node::Button {
            label: Expr::String("Tomorrow".to_owned()),
            icon: None,
            loading: None,
            disabled: None,
            style: Some(crate::ButtonStyle::Bordered),
            size: None,
            shape: Some(crate::ButtonShape::Capsule),
            tint: None,
            glass: false,
            accessibility_label: None,
            actions: Vec::new(),
        }]);

        let facts = ModuleFacts::analyze(&module);
        assert!(facts.ui.button.present);
        assert!(facts.ui.button.bordered);
    }

    #[test]
    fn bottom_bar_system_symbols_enter_the_shared_icon_fact_set() {
        let module = empty_module(vec![Node::AppBottomBar {
            state: "selectedTab".to_owned(),
            tint: None,
            hide_when_pushed: false,
            reselect_to_root: true,
            minimize_on_scroll: false,
            custom_bar: None,
            tabs: vec![BottomBarTab {
                index: 0,
                label: "Primary".into(),
                comment: None,
                icon: Some(Expr::Icon(Box::new(crate::IconSpec::system(
                    SystemIcon::Shared("inbox".to_owned()),
                )))),
                badge: None,
                role: None,
                navigation_title: None,
                children: Vec::new(),
            }],
        }]);

        let facts = ModuleFacts::analyze(&module);

        assert!(
            facts
                .ui
                .system_icons
                .contains(&SystemIcon::Shared("inbox".to_owned()))
        );
    }

    #[test]
    fn bottom_bar_search_state_enables_search_keyboard_features() {
        let module = empty_module(vec![Node::AppBottomBar {
            state: "selectedTab".to_owned(),
            tint: None,
            hide_when_pushed: false,
            reselect_to_root: true,
            minimize_on_scroll: false,
            custom_bar: None,
            tabs: vec![BottomBarTab {
                index: 4,
                label: "Search".into(),
                comment: None,
                icon: None,
                badge: None,
                role: Some("search".to_owned()),
                navigation_title: Some(crate::NavigationTitleConfig {
                    title: Some(Expr::String("Search".to_owned())),
                    subtitle: None,
                    mode: Some(crate::NavigationTitleMode::Large),
                    alignment: None,
                    searchable: Some("searchQuery".to_owned()),
                    search_prompt: Some(Expr::String("Search tasks...".to_owned())),
                    hide_back_button: false.into(),
                    back_title: None,
                    background: None,
                    tint: None,
                    custom_content: Vec::new(),
                    toolbars: Vec::new(),
                }),
                children: Vec::new(),
            }],
        }]);

        let facts = ModuleFacts::analyze(&module);

        assert!(facts.ui.text_input.present);
        assert!(facts.ui.text_input.searchable);
        assert!(facts.ui.text_input.submit);
        assert!(facts.ui.text_input.capitalization);
    }

    #[test]
    fn scope_atoms_split_app_from_components() {
        let module = empty_module(vec![Node::Pressable {
            disabled: false.into(),
            haptic: Some(crate::HapticStyle::Heavy),
            fill_max_size: false,
            children: Vec::new(),
            actions: Vec::new(),
            double_tap_actions: Vec::new(),
            long_press_duration_ms: 500.into(),
            long_press_actions: Vec::new(),
            context_menu: Vec::new(),
            drag_parameters: Vec::new(),
            drag_actions: Vec::new(),
            pinch_parameter: None,
            pinch_actions: Vec::new(),
            pointer_parameters: Vec::new(),
            pointer_actions: Vec::new(),
        }]);
        let facts = ModuleFacts::analyze(&module);
        assert!(facts.ui.app.haptic);
        assert!(facts.ui.pressable.present);
        assert!(!facts.ui.pressable.long_press);
        assert!(facts.ui.components.is_empty());
    }

    #[test]
    fn sections_count_as_sectioned_not_vertical() {
        use crate::{ListPlan, SectionedListCommon};
        let plan = ListPlan::Sections {
            collection: Expr::Bool(true),
            element_type: Type::Bool,
            section: "section".to_owned(),
            item: "item".to_owned(),
            common: SectionedListCommon {
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                item_extent: None,
                index: "index".to_owned(),
                key: None,
                component_ref: None,
                children: Vec::new(),
                section_header: None,
                swipe_actions: None,
                refresh: None,
                gap: 0.0.into(),
                scroll_enabled: None,
            },
        };
        let module = empty_module(vec![Node::FastList {
            plan: Box::new(plan),
        }]);
        let facts = ModuleFacts::analyze(&module);
        assert!(facts.ui.lists.any);
        assert!(facts.ui.lists.sectioned);
        assert!(!facts.ui.lists.vertical);
        assert!(!facts.ui.lists.horizontal);
        assert!(!facts.ui.lists.grid);
    }

    #[test]
    fn remote_images_request_transport_without_counting_as_network_api_calls() {
        let module = empty_module(vec![Node::Image {
            source: ImageSource::RemoteUrl(Expr::String(
                "https://example.test/image.png".to_owned(),
            )),
            description: "Example image".to_owned(),
            fit: ImageScale::Fit,
            placeholder: None,
            show_loading_indicator: false,
            auto_replay: true,
            style: ViewStyle::default(),
            shared_element: None,
        }]);
        let facts = ModuleFacts::analyze(&module);
        assert!(facts.capabilities.uses_remote_image);
        assert!(facts.capabilities.uses_network_transport());
        assert!(!facts.capabilities.uses_network_api);
        assert!(!facts.ui.image.placeholder);
    }

    #[test]
    fn mutable_states_classify_by_shape() {
        let mut module = empty_module(Vec::new());
        module.states.push(crate::State {
            name: "count".to_owned(),
            ty: Type::Numeric(crate::NumericType::Int32),
            initial: Expr::Bool(true),
            mutable: true,
            derived: false,
        });
        module.states.push(crate::State {
            name: "tags".to_owned(),
            ty: Type::Array(Box::new(Type::String)),
            initial: Expr::Bool(true),
            mutable: true,
            derived: false,
        });
        module.states.push(crate::State {
            name: "fixed".to_owned(),
            ty: Type::Numeric(crate::NumericType::Int64),
            initial: Expr::Bool(true),
            mutable: false,
            derived: false,
        });
        let facts = ModuleFacts::analyze(&module);
        assert!(facts.used_types.mutable_int32);
        assert!(!facts.used_types.mutable_int64);
        assert!(facts.used_types.mutable_list);
        assert!(!facts.used_types.mutable_generic);
        assert!(!facts.used_types.native_class_instance);
    }

    #[test]
    fn permission_queries_record_cases() {
        let module = empty_module(vec![Node::Button {
            label: Expr::String("Go".to_owned()),
            icon: None,
            loading: None,
            disabled: None,
            style: None,
            size: None,
            shape: None,
            tint: None,
            glass: false,
            accessibility_label: None,
            actions: vec![
                Action::Expression(Expr::PermissionOp {
                    op: crate::PermissionOpKind::Request,
                    permission: Box::new(Expr::EnumValue {
                        enum_name: "Permission".to_owned(),
                        case_name: "Camera".to_owned(),
                    }),
                }),
                Action::Expression(Expr::PermissionOp {
                    op: crate::PermissionOpKind::Request,
                    permission: Box::new(Expr::EnumValue {
                        enum_name: "Permission".to_owned(),
                        case_name: "Motion".to_owned(),
                    }),
                }),
            ],
        }]);
        let facts = ModuleFacts::analyze(&module);
        assert!(facts.permissions.present);
        assert!(facts.permissions.request);
        assert!(facts.permissions.used.contains(&crate::Permission::Camera));
        assert!(facts.permissions.used.contains(&crate::Permission::Motion));
        assert!(
            facts
                .permissions
                .requested
                .contains(&crate::Permission::Camera)
        );
        assert!(
            facts
                .permissions
                .requested
                .contains(&crate::Permission::Motion)
        );
        assert!(!facts.permissions.dynamic);
        assert!(!facts.permissions.dynamic_request);
    }

    #[test]
    fn dynamic_permission_requests_are_marked_separately_from_known_cases() {
        let module = empty_module(vec![Node::Button {
            label: Expr::String("Request access".to_owned()),
            icon: None,
            loading: None,
            disabled: None,
            style: None,
            size: None,
            shape: None,
            tint: None,
            glass: false,
            accessibility_label: None,
            actions: vec![Action::Expression(Expr::PermissionOp {
                op: crate::PermissionOpKind::Request,
                permission: Box::new(Expr::Bool(true)),
            })],
        }]);

        let facts = ModuleFacts::analyze(&module);
        assert!(facts.permissions.dynamic);
        assert!(facts.permissions.dynamic_request);
        assert!(facts.permissions.requested.is_empty());
    }

    #[test]
    fn component_calls_are_scoped_without_controlled_input_focus_state() {
        use crate::Component;
        let callee = Component {
            name: "Callee".to_owned(),
            source_file: None,
            parameters: Vec::new(),
            states: Vec::new(),
            ref_methods: Vec::new(),
            body: vec![Node::TextInput {
                state: "query".to_owned(),
                placeholder: String::new(),
                comment: None,
                keyboard: crate::KeyboardType::Text,
                secure: false,
                multiline: false,
                autofill: None,
                return_key: None,
                autocorrect: None,
                capitalization: None,
                focused: Some(crate::Expr::Bool(true)),
                max_length: None,
                font: None,
                font_size: None,
                font_family: None,
                text_color: None,
                placeholder_color: None,
                clearable: false,
                min_lines: None,
                max_lines: None,
                searchable: false,
                actions: Vec::new(),
                on_focus: None,
                on_change: None,
                component_ref: None,
            }],
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
        };
        let caller = Component {
            name: "Caller".to_owned(),
            source_file: None,
            parameters: Vec::new(),
            states: Vec::new(),
            ref_methods: Vec::new(),
            body: vec![Node::ComponentCall {
                name: "Callee".to_owned(),
                arguments: Vec::new(),
                component_ref: None,
                children: None,
            }],
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
        };
        let mut module = empty_module(Vec::new());
        module.components.push(callee);
        module.components.push(caller);
        let facts = ModuleFacts::analyze(&module);
        assert_eq!(
            facts.component_calls.edges.get("Caller"),
            Some(&vec!["Callee".to_owned()])
        );
        assert!(
            facts
                .component_calls
                .requiring(&["Callee".to_owned()].into_iter().collect())
                .contains("Caller")
        );
    }
}

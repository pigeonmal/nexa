use std::collections::{BTreeSet, HashSet};

use nexa_ir::{Module, Permission, facts::ModuleFacts};

#[derive(Default)]
pub(crate) struct Features {
    /// Target-neutral facts from the single analysis pass. Renderers read
    /// UI and capability observations from here instead of re-walking subtrees.
    pub(crate) facts: ModuleFacts,
    pub(crate) font_catalog: nexa_codegen::FontCatalog,
    pub(crate) uses_fast_list: bool,
    pub(crate) uses_vertical_list: bool,
    pub(crate) uses_horizontal_list: bool,
    pub(crate) uses_grid_list: bool,
    pub(crate) uses_masonry_list: bool,
    pub(crate) uses_sectioned_list: bool,
    pub(crate) uses_sticky_header: bool,
    pub(crate) uses_scroll_events: bool,
    pub(crate) uses_link: bool,
    pub(crate) uses_navigation_back: bool,
    components_using_navigation: BTreeSet<String>,
    pub(crate) uses_remote_image: bool,
    pub(crate) uses_shared_elements: bool,
    pub(crate) uses_native_library: bool,
    pub(crate) uses_network_api: bool,
    pub(crate) uses_network_connectivity: bool,
    pub(crate) uses_path_api: bool,
    pub(crate) uses_file_api: bool,
    pub(crate) uses_file_async: bool,
    pub(crate) uses_permissions: bool,
    pub(crate) uses_permission_request: bool,
    pub(crate) for_dev_runtime: bool,
    pub(crate) used_permissions: HashSet<Permission>,
    pub(crate) dynamic_permission: bool,
    pub(crate) uses_haptic: bool,
    pub(crate) uses_drag: bool,
    pub(crate) uses_pinch: bool,
    pub(crate) uses_pointer: bool,
    pub(crate) app_uses_adaptive_color: bool,
    pub(crate) app_uses_size_class: bool,
    pub(crate) uses_widgets: bool,
    pub(crate) uses_safe_area_inset: bool,
    pub(crate) uses_scroll_header: bool,
    components_using_adaptive_color: HashSet<String>,
    components_using_size_class: HashSet<String>,
    components_using_window_metrics: HashSet<String>,
}

impl Features {
    /// Derives backend flags from the shared single-pass analysis. The facts
    /// are computed once here and carried along for renderers that need
    /// per-scope data, so no walks happen anywhere else in the backend.
    pub(crate) fn analyze(module: &Module) -> Self {
        Self::analyze_with_font_catalog(module, nexa_codegen::FontCatalog::default())
    }

    pub(crate) fn analyze_with_font_catalog(
        module: &Module,
        font_catalog: nexa_codegen::FontCatalog,
    ) -> Self {
        let facts = ModuleFacts::analyze(module);
        let mut features = Self {
            font_catalog,
            ..Self::default()
        };
        let capabilities = &facts.capabilities;
        features.uses_remote_image = capabilities.uses_remote_image;
        features.uses_shared_elements = facts.ui.image.shared_element;
        features.uses_network_api = capabilities.uses_network_api;
        features.uses_network_connectivity = capabilities.uses_network_connectivity;
        features.uses_path_api = capabilities.uses_path_api;
        features.uses_file_api = capabilities.uses_file_api;
        features.uses_file_async = capabilities.uses_file_async;
        features.uses_native_library = features.uses_network_transport()
            || features.uses_network_connectivity
            || features.uses_path_api
            || features.uses_file_api;

        let lists = &facts.ui.lists;
        features.uses_fast_list = lists.virtualized;
        features.uses_sectioned_list = lists.sectioned;
        features.uses_vertical_list = lists.vertical;
        features.uses_horizontal_list = lists.horizontal;
        features.uses_grid_list = lists.grid;
        features.uses_masonry_list = lists.masonry;
        features.uses_sticky_header = lists.sticky_header;
        features.uses_scroll_events = lists.scroll_events || lists.scroll_events_grid;

        let ui = &facts.ui;
        features.uses_safe_area_inset = ui.layout.safe_area_inset;
        features.uses_scroll_header = ui.layout.scroll_header;
        features.uses_link = ui.app.link || ui.components.values().any(|scope| scope.link);
        features.uses_navigation_back = ui.app.navigation_back
            || ui.app.navigation_actions
            || ui
                .components
                .values()
                .any(|scope| scope.navigation_back || scope.navigation_actions);
        let direct_navigation: std::collections::HashSet<String> = ui
            .components
            .iter()
            .filter(|(_, scope)| {
                scope.navigation || scope.navigation_actions || scope.navigation_back
            })
            .map(|(name, _)| name.clone())
            .collect();
        features.components_using_navigation = facts
            .component_calls
            .requiring(&direct_navigation)
            .into_iter()
            .collect();
        features.uses_haptic = ui.app.haptic || ui.components.values().any(|scope| scope.haptic);
        features.uses_drag = ui.pressable.drag;
        features.uses_pinch = ui.pressable.pinch;
        features.uses_pointer = ui.pressable.pointer;
        features.app_uses_adaptive_color =
            ui.app.adaptive_background || ui.app.adaptive_border || ui.app.adaptive_text;
        features.app_uses_size_class = ui.app.size_class;
        features.uses_widgets = !module.widgets.is_empty();
        features.components_using_adaptive_color = ui
            .components
            .iter()
            .filter(|(_, scope)| {
                scope.adaptive_background || scope.adaptive_border || scope.adaptive_text
            })
            .map(|(name, _)| name.clone())
            .collect();
        features.components_using_size_class = ui
            .components
            .iter()
            .filter(|(_, scope)| scope.size_class)
            .map(|(name, _)| name.clone())
            .collect();
        features.components_using_window_metrics = ui
            .components
            .iter()
            .filter(|(_, scope)| scope.window_metrics)
            .map(|(name, _)| name.clone())
            .collect();

        features.uses_permissions = facts.permissions.present;
        features.uses_permission_request = facts.permissions.request;
        features.used_permissions = facts.permissions.used.clone();
        features.dynamic_permission = facts.permissions.dynamic;
        features.facts = facts;
        features
    }

    pub(crate) fn uses_network_transport(&self) -> bool {
        self.uses_network_api || self.uses_remote_image
    }

    pub(crate) fn uses_permission(&self, permission: Permission) -> bool {
        self.dynamic_permission || self.used_permissions.contains(&permission)
    }

    pub(crate) fn component_uses_adaptive_color(&self, name: &str) -> bool {
        self.components_using_adaptive_color.contains(name)
    }

    pub(crate) fn component_uses_size_class(&self, name: &str) -> bool {
        self.components_using_size_class.contains(name)
    }

    pub(crate) fn component_uses_window_metrics(&self, name: &str) -> bool {
        self.components_using_window_metrics.contains(name)
    }

    pub(crate) fn component_uses_navigation(&self, name: &str) -> bool {
        self.components_using_navigation.contains(name)
    }
}

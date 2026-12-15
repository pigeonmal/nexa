mod generator;

pub use generator::kotlin_scalar_types;

/// Source files and Android drawable resources generated for Glance widgets.
pub struct WidgetGeneratedSources {
    pub sources: nexa_codegen::GeneratedSources,
    /// Resource paths are relative to `src/main/res`, e.g. `drawable/nexa_icon.xml`.
    pub resources: Vec<nexa_codegen::SourceUnit>,
}

/// A typed widget IR value that cannot be rendered safely by the Kotlin backend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetGenerationError {
    pub widget: String,
    pub message: String,
}

impl std::fmt::Display for WidgetGenerationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "widget `{}`: {}", self.widget, self.message)
    }
}

impl std::error::Error for WidgetGenerationError {}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KotlinProjectFeatures {
    pub uses_network: bool,
    /// Full fetch/download API, distinct from image-only transport.
    pub uses_network_api: bool,
    pub uses_network_connectivity: bool,
    pub uses_remote_image: bool,
    pub uses_gif_asset: bool,
    pub uses_system_icons: bool,
    pub uses_coroutines: bool,
    pub uses_permission_request: bool,
    pub uses_navigation: bool,
    pub uses_bottom_bar: bool,
    pub uses_saveable_state: bool,
    pub uses_expressive_menus: bool,
    pub uses_expressive_motion: bool,
    pub uses_slider: bool,
    pub uses_wavy_progress_bar: bool,
    pub uses_wavy_progress_ring: bool,
    pub uses_compose_animation: bool,
    pub uses_compose_graphics: bool,
    pub uses_lifecycle_events: bool,
    pub uses_background_tasks: bool,
    pub uses_keyboard_aware: bool,
}

pub struct KotlinBackend;

impl nexa_codegen::Backend for KotlinBackend {
    fn name(&self) -> &'static str {
        "kotlin"
    }

    fn file_extension(&self) -> &'static str {
        "kt"
    }

    fn generate(&self, module: &nexa_ir::Module) -> String {
        generator::generate(module)
    }
}

impl KotlinBackend {
    /// Analyze native project requirements without generating source files.
    pub fn analyze_project_features(&self, module: &nexa_ir::Module) -> KotlinProjectFeatures {
        generator::analyze_project_features(module)
    }

    /// Generate Jetpack Glance widget target sources from typed Nexa widget
    /// declarations. Project generation owns manifest/provider registration.
    pub fn generate_widget_units(
        &self,
        module: &nexa_ir::Module,
    ) -> Result<WidgetGeneratedSources, WidgetGenerationError> {
        generator::generate_widget_units(module)
    }

    /// Generate the release host as one concatenated source string.
    pub fn generate_with_project_features(
        &self,
        module: &nexa_ir::Module,
    ) -> (String, KotlinProjectFeatures) {
        let (sources, features) = generator::generate_units_with_project_features(module);
        (join(sources.into_files(&[], "")), features)
    }

    /// Generate the release host as separate compile units.
    ///
    /// The caller owns file assembly, because a host project must place the
    /// `package` declaration and any plugin imports ahead of the import block.
    pub fn generate_units_with_project_features(
        &self,
        module: &nexa_ir::Module,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_units_with_project_features(module)
    }

    /// Generate release units using the project's build-time font catalog.
    pub fn generate_units_with_font_catalog_and_project_features(
        &self,
        module: &nexa_ir::Module,
        font_catalog: nexa_codegen::FontCatalog,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_units_with_font_catalog_and_project_features(module, font_catalog)
    }

    /// Generate AOT units using drawable names guaranteed by the project's
    /// resource staging plan, while keeping native-name lookup for other names.
    pub fn generate_project_units(
        &self,
        module: &nexa_ir::Module,
        font_catalog: nexa_codegen::FontCatalog,
        known_drawables: std::collections::BTreeSet<String>,
        plugin_requires_network: bool,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_project_units(
            module,
            font_catalog,
            known_drawables,
            plugin_requires_network,
        )
    }

    /// Generate release units with Nexa's network runtime for native plugins.
    pub fn generate_units_with_network_and_project_features(
        &self,
        module: &nexa_ir::Module,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_units_with_network_and_project_features(module)
    }

    /// Generate OTA host units including NXAH AOT state exporters. Kotlin
    /// has no conditional compilation, so portable-runtime references are
    /// emitted only through this OTA entry point; pure AOT generation
    /// stays free of VM/OTA artifacts. Callers building OTA hosts (whose
    /// projects already include the portable runtime) should use this in
    /// OTA mode.
    pub fn generate_ota_units_with_project_features(
        &self,
        module: &nexa_ir::Module,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_ota_units_with_project_features(module)
    }

    /// Generate OTA project units with fonts/drawables/network inputs
    /// preserved (see `generate_project_units`).
    pub fn generate_ota_project_units(
        &self,
        module: &nexa_ir::Module,
        font_catalog: nexa_codegen::FontCatalog,
        known_drawables: std::collections::BTreeSet<String>,
        plugin_requires_network: bool,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_ota_project_units(
            module,
            font_catalog,
            known_drawables,
            plugin_requires_network,
        )
    }

    /// Generate release units with plugin networking and project fonts.
    pub fn generate_units_with_network_and_font_catalog_and_project_features(
        &self,
        module: &nexa_ir::Module,
        font_catalog: nexa_codegen::FontCatalog,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_units_with_network_and_font_catalog_and_project_features(
            module,
            font_catalog,
        )
    }

    /// Generate the development host as one concatenated source string.
    pub fn generate_for_dev_with_project_features(
        &self,
        module: &nexa_ir::Module,
    ) -> (String, KotlinProjectFeatures) {
        let (sources, features) = generator::generate_for_dev_units_with_project_features(module);
        (join(sources.into_files(&[], "")), features)
    }

    /// Generate the development host as separate compile units.
    pub fn generate_for_dev_units_with_project_features(
        &self,
        module: &nexa_ir::Module,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_for_dev_units_with_project_features(module)
    }

    /// Generate development units using the project's build-time font catalog.
    pub fn generate_for_dev_units_with_font_catalog_and_project_features(
        &self,
        module: &nexa_ir::Module,
        font_catalog: nexa_codegen::FontCatalog,
    ) -> (nexa_codegen::GeneratedSources, KotlinProjectFeatures) {
        generator::generate_for_dev_units_with_font_catalog_and_project_features(
            module,
            font_catalog,
        )
    }
}

/// Concatenates generated units into a single source string.
fn join(units: Vec<nexa_codegen::SourceUnit>) -> String {
    let mut source = String::new();
    for unit in units {
        source.push_str(&unit.contents);
    }
    source
}

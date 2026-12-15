//! Deterministic native host templates used by `nexa generate`.

use std::{collections::BTreeMap, path::Path};

use nexa_ir::{Widget, WidgetFamily};
use nexa_plugin_idl::manifest::{EntitlementValue, SwiftPackage};
use nexa_syntax::ast::ConfigValue;

use crate::config;

use super::ProjectConfig;
use super::pbxproj::BuildSettings;
use super::pbxproj::{
    PbxIdAllocator, PbxProject, SettingValue, app_extension_product_reference_object,
    build_configuration_object, build_file_object, build_file_object_with_compiler_flags,
    configuration_list_object, embed_app_extensions_phase_object, embed_build_file_object,
    embed_frameworks_phase_object, file_reference_object, frameworks_phase_object, group_object,
    native_target_object, package_build_file_object, package_product_dependency_object,
    product_reference_object, project_object, remote_package_reference_object,
    resources_phase_object, sources_phase_object, target_dependency_object,
    target_dependency_proxy_object,
};
use super::plugin_package::PluginPackage;

pub(super) fn root_readme(app_name: &str, targets: &[&str]) -> String {
    let mut readme = format!(
        "# {app_name}\n\nEdit your `.nx` source and `nexa.config.nx`, then run `nexa dev`. Generated native project files and artifacts live under this directory.\n\n"
    );
    if targets.contains(&"ios") {
        readme.push_str("## iOS\n\nRun `nexa dev --ios` for simulator development and `nexa release --ios` for an archive and exported IPA.\n\n");
    }
    if targets.contains(&"android") {
        readme.push_str("## Android\n\nRun `nexa dev --android` for emulator development and `nexa release --android` for a signed AAB.\n\n");
    }
    readme.push_str("Run `nexa test` to execute `.nx` test blocks and compile generated native projects; use `nexa test --unit-only` to skip native toolchains. Run `nexa doctor` to check the toolchain.\n");
    readme
}

#[allow(dead_code)] // Kept as a simple wrapper for template-focused callers and tests.
pub(super) fn ios_info_plist_with_orientation(
    app_name: &str,
    config: &ProjectConfig,
    plugins: &[PluginPackage],
    dev_runtime: bool,
    supports_screen_orientation: bool,
    background_task_identifiers: &[String],
) -> Result<String, String> {
    ios_info_plist_with_orientation_and_fonts(
        app_name,
        config,
        plugins,
        dev_runtime,
        supports_screen_orientation,
        &[],
        background_task_identifiers,
    )
}

pub(super) fn ios_info_plist_with_orientation_and_fonts(
    app_name: &str,
    config: &ProjectConfig,
    plugins: &[PluginPackage],
    dev_runtime: bool,
    supports_screen_orientation: bool,
    font_files: &[String],
    background_task_identifiers: &[String],
) -> Result<String, String> {
    let mut usage_descriptions = std::collections::BTreeMap::<String, String>::new();
    for (permission, description) in config.permissions() {
        let keys = config::ios_usage_description_keys(*permission);
        for key in keys {
            usage_descriptions.insert((*key).to_owned(), description.clone());
        }
    }
    for plugin in plugins {
        for (key, message) in &plugin.artifacts.ios_usage_descriptions {
            if let Some(existing) = usage_descriptions.get(key)
                && existing != message
            {
                return Err(format!(
                    "plugin `{}` declares `{key}` with a different purpose message than another reachable plugin or app permission",
                    plugin.namespace
                ));
            }
            usage_descriptions.insert(key.clone(), message.clone());
        }
    }
    let mut background_modes = plugins
        .iter()
        .flat_map(|plugin| plugin.artifacts.ios_background_modes.iter())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    if !background_task_identifiers.is_empty() {
        background_modes.insert("fetch".to_owned());
    }
    let background_modes = if background_modes.is_empty() {
        String::new()
    } else {
        let modes = background_modes
            .iter()
            .map(|mode| format!("<string>{}</string>", xml_escape(mode)))
            .collect::<String>();
        format!("<key>UIBackgroundModes</key><array>{modes}</array>")
    };
    let entries = usage_descriptions
        .iter()
        .map(|(key, description)| {
            format!(
                "<key>{}</key><string>{}</string>",
                xml_escape(key),
                xml_escape(description)
            )
        })
        .collect::<String>();
    let background_identifiers = if background_task_identifiers.is_empty() {
        String::new()
    } else {
        let identifiers = background_task_identifiers
            .iter()
            .map(|identifier| format!("<string>{}</string>", xml_escape(identifier)))
            .collect::<String>();
        format!("<key>BGTaskSchedulerPermittedIdentifiers</key><array>{identifiers}</array>")
    };
    let splash = if config.splash_source.is_some() {
        "<key>UILaunchStoryboardName</key><string>LaunchScreen</string>"
    } else {
        // Apps without a custom splash still need a launch-screen declaration.
        // Without one, iOS can use a legacy 320x480 compatibility scene, which
        // letterboxes modern iPhone apps with black bands above and below.
        "<key>UILaunchScreen</key><dict/>"
    };
    let dev_network = if dev_runtime {
        "<key>NSLocalNetworkUsageDescription</key><string>Connect to the local Nexa development server.</string><key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>"
    } else {
        ""
    };
    let app_group_identifier = config
        .ios_app_group_identifier
        .as_deref()
        .map(|identifier| {
            format!(
                "<key>NexaAppGroupIdentifier</key><string>{}</string>",
                xml_escape(identifier)
            )
        })
        .unwrap_or_default();
    let schemes = config
        .deep_links
        .iter()
        .filter_map(|value| value.strip_suffix("://"))
        .map(|scheme| format!("<string>{}</string>", xml_escape(scheme)))
        .collect::<String>();
    let url_types = if schemes.is_empty() {
        String::new()
    } else {
        format!(
            "<key>CFBundleURLTypes</key><array><dict><key>CFBundleURLName</key><string>{}</string><key>CFBundleURLSchemes</key><array>{schemes}</array></dict></array>",
            xml_escape(&config.ios_bundle_identifier)
        )
    };
    // Scene geometry requests can only select orientations declared here.
    let phone_orientations = match config.orientation.as_str() {
        "portrait" | "portrait-phones" => {
            "<key>UISupportedInterfaceOrientations</key><array><string>UIInterfaceOrientationPortrait</string></array>"
        }
        "all" if supports_screen_orientation => {
            "<key>UISupportedInterfaceOrientations</key><array><string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>"
        }
        _ => "",
    };
    let ipad_orientations = match config.orientation.as_str() {
        "portrait" => {
            "<key>UISupportedInterfaceOrientations~ipad</key><array><string>UIInterfaceOrientationPortrait</string></array>"
        }
        "portrait-phones" => {
            "<key>UISupportedInterfaceOrientations~ipad</key><array><string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationPortraitUpsideDown</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>"
        }
        "all" if supports_screen_orientation => {
            "<key>UISupportedInterfaceOrientations~ipad</key><array><string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationPortraitUpsideDown</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>"
        }
        _ => "",
    };
    let interface_orientations = format!("{phone_orientations}{ipad_orientations}");
    let registered_fonts = if font_files.is_empty() {
        String::new()
    } else {
        let entries = font_files
            .iter()
            .map(|font| format!("<string>{}</string>", xml_escape(font)))
            .collect::<String>();
        format!("<key>UIAppFonts</key><array>{entries}</array>")
    };
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>CFBundleDisplayName</key><string>{}</string><key>CFBundleIdentifier</key><string>{}</string><key>CFBundleExecutable</key><string>{app_name}</string><key>CFBundleName</key><string>{app_name}</string><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleShortVersionString</key><string>{}</string><key>CFBundleVersion</key><string>{}</string><key>LSRequiresIPhoneOS</key><true/>{splash}{interface_orientations}{dev_network}{url_types}{registered_fonts}{background_modes}{background_identifiers}{app_group_identifier}{entries}</dict></plist>\n",
        xml_escape(&config.display_name),
        xml_escape(&config.ios_bundle_identifier),
        xml_escape(&config.version),
        config.build_number
    ))
}

pub(super) fn ios_app_source(
    app_name: &str,
    app_root: &str,
    tasks: &[nexa_ir::BackgroundTask],
    plugins: &[PluginPackage],
    has_widgets: bool,
) -> Result<String, String> {
    let app_delegates = plugins
        .iter()
        .filter_map(|plugin| plugin.artifacts.ios_application_delegate.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    let mut source = String::from("import SwiftUI\n");
    if has_widgets {
        source.push_str("import WidgetKit\n");
    }
    if !tasks.is_empty() {
        source.push_str("import BackgroundTasks\n");
    }
    let app_delegate = if app_delegates.len() > 1 {
        source.push_str("import UIKit\n");
        source.push_str("\nprivate final class NexaCompositeApplicationDelegate: NSObject, UIApplicationDelegate {\n");
        source.push_str("    private let delegates: [UIApplicationDelegate] = [\n");
        for delegate in &app_delegates {
            source.push_str(&format!("        {delegate}(),\n"));
        }
        source.push_str(
            "    ]\n\n    override func responds(to aSelector: Selector!) -> Bool {\n        super.responds(to: aSelector) || delegates.contains { $0.responds(to: aSelector) }\n    }\n\n    override func forwardingTarget(for aSelector: Selector!) -> Any? {\n        delegates.first { $0.responds(to: aSelector) } ?? super.forwardingTarget(for: aSelector)\n    }\n}\n",
        );
        Some("NexaCompositeApplicationDelegate")
    } else {
        app_delegates.first().copied()
    };
    source.push_str(&format!("\n@main\nstruct {app_name}App: App {{\n"));
    if has_widgets {
        source.push_str("    @Environment(\\.scenePhase) private var scenePhase\n");
    }
    if let Some(delegate) = app_delegate {
        source.push_str(&format!(
            "    @UIApplicationDelegateAdaptor({delegate}.self) private var nexaApplicationDelegate\n"
        ));
    }
    source.push_str(&format!(
        "    var body: some Scene {{\n        WindowGroup {{\n            {app_root}"
    ));
    if !tasks.is_empty() {
        source.push_str("\n                .task { __nexaScheduleBackgroundTasks() }");
    }
    source.push_str("\n        }");
    if has_widgets {
        source.push_str(
            "\n        .onChange(of: scenePhase) { phase in\n            if phase == .background {\n                WidgetCenter.shared.reloadAllTimelines()\n            }\n        }",
        );
    }
    for task in tasks.iter().enumerate() {
        let (index, task) = task;
        source.push_str(&format!(
            "\n        .backgroundTask(.appRefresh(\"{}\")) {{\n            await __nexaBackgroundTask{index}()\n            __nexaScheduleBackgroundTask(\"{}\", everyMinutes: {})\n        }}",
            task.identifier, task.identifier, task.interval_minutes
        ));
    }
    source.push_str("\n    }\n}\n");
    if !tasks.is_empty() {
        source.push_str("\nprivate func __nexaScheduleBackgroundTasks() {\n");
        for task in tasks {
            source.push_str(&format!(
                "    __nexaScheduleBackgroundTask(\"{}\", everyMinutes: {})\n",
                task.identifier, task.interval_minutes
            ));
        }
        source.push_str(
            "}\n\nprivate func __nexaScheduleBackgroundTask(_ identifier: String, everyMinutes: Int) {\n    let request = BGAppRefreshTaskRequest(identifier: identifier)\n    request.earliestBeginDate = Date(timeIntervalSinceNow: TimeInterval(everyMinutes * 60))\n    do {\n        try BGTaskScheduler.shared.submit(request)\n    } catch {\n        NSLog(\"Nexa background task schedule failed for %@: %@\", identifier, String(describing: error))\n    }\n}\n",
        );
    }
    Ok(source)
}

pub(super) fn ios_widget_info_plist(app_name: &str, config: &ProjectConfig) -> String {
    let group_identifier = config
        .ios_app_group_identifier
        .as_deref()
        .map(|identifier| {
            format!(
                "<key>NexaAppGroupIdentifier</key><string>{}</string>",
                xml_escape(identifier)
            )
        })
        .unwrap_or_default();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>CFBundleDisplayName</key><string>{}</string><key>CFBundleIdentifier</key><string>{}.widgets</string><key>CFBundleExecutable</key><string>$(EXECUTABLE_NAME)</string><key>CFBundleName</key><string>{app_name}</string><key>CFBundlePackageType</key><string>XPC!</string><key>CFBundleInfoDictionaryVersion</key><string>6.0</string><key>CFBundleShortVersionString</key><string>{}</string><key>CFBundleVersion</key><string>{}</string>{group_identifier}<key>NSExtension</key><dict><key>NSExtensionPointIdentifier</key><string>com.apple.widgetkit-extension</string></dict></dict></plist>\n",
        xml_escape(&config.display_name),
        xml_escape(&config.ios_bundle_identifier),
        xml_escape(&config.version),
        config.build_number
    )
}

/// App Groups are optional for widgets that only render values provided by
/// their timeline. When the host configures one, grant that shared-container
/// entitlement to the extension without leaking app-only capabilities.
pub(super) fn ios_widget_entitlements(config: &ProjectConfig) -> String {
    let shared_group = config
        .ios_app_group_identifier
        .as_deref()
        .map(|identifier| {
            format!(
                "<key>com.apple.security.application-groups</key><array><string>{}</string></array>",
                xml_escape(identifier)
            )
        })
        .unwrap_or_default();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>{shared_group}</dict></plist>\n"
    )
}

pub(super) fn ios_privacy_manifest(
    features: nexa_backend_swift::SwiftProjectFeatures,
) -> Option<String> {
    let mut api_types = Vec::new();
    if features.requires_file_timestamp_reason {
        api_types.push(("NSPrivacyAccessedAPICategoryFileTimestamp", "C617.1"));
    }
    if features.requires_user_defaults_reason {
        api_types.push(("NSPrivacyAccessedAPICategoryUserDefaults", "CA92.1"));
    }
    if api_types.is_empty() {
        return None;
    }
    let accessed_apis = api_types
        .into_iter()
        .map(|(api_type, reason)| {
            format!(
                "<dict><key>NSPrivacyAccessedAPIType</key><string>{api_type}</string><key>NSPrivacyAccessedAPITypeReasons</key><array><string>{reason}</string></array></dict>"
            )
        })
        .collect::<String>();
    Some(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>NSPrivacyAccessedAPITypes</key><array>{accessed_apis}</array></dict></plist>\n"
    ))
}

pub(super) fn ios_launch_storyboard() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><document type=\"com.apple.InterfaceBuilder3.CocoaTouch.Storyboard.XIB\" version=\"3.0\" toolsVersion=\"23094\" targetRuntime=\"iOS.CocoaTouch\" useAutolayout=\"YES\" launchScreen=\"YES\" useTraitCollections=\"YES\"><scenes><scene sceneID=\"launch-scene\"><objects><viewController id=\"launch-controller\" sceneMemberID=\"viewController\"><view key=\"view\" contentMode=\"scaleToFill\" id=\"launch-view\"><rect key=\"frame\" x=\"0.0\" y=\"0.0\" width=\"393\" height=\"852\"/><subviews><imageView contentMode=\"scaleAspectFit\" image=\"NexaSplash\" translatesAutoresizingMaskIntoConstraints=\"NO\" id=\"launch-image\"><rect key=\"frame\" x=\"136\" y=\"366\" width=\"120\" height=\"120\"/></imageView></subviews><constraints><constraint firstItem=\"launch-image\" firstAttribute=\"centerX\" secondItem=\"launch-view\" secondAttribute=\"centerX\" id=\"center-x\"/><constraint firstItem=\"launch-image\" firstAttribute=\"centerY\" secondItem=\"launch-view\" secondAttribute=\"centerY\" id=\"center-y\"/><constraint firstItem=\"launch-image\" firstAttribute=\"width\" constant=\"120\" id=\"image-width\"/><constraint firstItem=\"launch-image\" firstAttribute=\"height\" constant=\"120\" id=\"image-height\"/></constraints><color key=\"backgroundColor\" systemColor=\"systemBackgroundColor\"/><viewLayoutGuide key=\"safeArea\" id=\"safe-area\"/></view></viewController><placeholder placeholderIdentifier=\"IBFirstResponder\" id=\"first-responder\" sceneMemberID=\"firstResponder\"/></objects></scene></scenes><resources><image name=\"NexaSplash\"/></resources></document>\n".to_owned()
}

pub(super) fn ios_entitlements(
    config: &ProjectConfig,
    plugins: &[PluginPackage],
) -> Result<Option<String>, String> {
    ios_entitlements_for_environment(config, plugins, None)
}

pub(super) fn ios_release_entitlements(
    config: &ProjectConfig,
    plugins: &[PluginPackage],
) -> Result<Option<String>, String> {
    ios_entitlements_for_environment(config, plugins, Some("production"))
}

fn ios_entitlements_for_environment(
    config: &ProjectConfig,
    plugins: &[PluginPackage],
    aps_environment: Option<&str>,
) -> Result<Option<String>, String> {
    let mut values = std::collections::BTreeMap::<String, EntitlementValue>::new();
    let mut owners = std::collections::HashMap::<String, String>::new();
    for plugin in plugins {
        for (key, value) in &plugin.artifacts.ios_entitlements {
            if let Some(existing) = values.get(key)
                && existing != value
            {
                return Err(format!(
                    "plugins `{}` and `{}` declare conflicting values for iOS entitlement `{key}`",
                    owners.get(key).map(String::as_str).unwrap_or("<unknown>"),
                    plugin.namespace
                ));
            }
            values.entry(key.clone()).or_insert_with(|| value.clone());
            owners
                .entry(key.clone())
                .or_insert_with(|| plugin.namespace.clone());
        }
    }
    for (key, value, namespace) in configured_app_attest_entitlements(config)? {
        if let Some(existing) = values.get(&key)
            && existing != &value
        {
            return Err(format!(
                "plugin `{namespace}` config conflicts with `{}` for iOS entitlement `{key}`",
                owners.get(&key).map(String::as_str).unwrap_or("<unknown>")
            ));
        }
        values.entry(key.clone()).or_insert(value);
        owners.entry(key).or_insert(namespace);
    }
    if let Some(identifier) = &config.ios_app_group_identifier {
        let key = "com.apple.security.application-groups";
        match values.get_mut(key) {
            Some(EntitlementValue::Strings(existing)) => {
                if !existing.contains(identifier) {
                    existing.push(identifier.clone());
                    existing.sort();
                }
            }
            Some(_) => {
                return Err(format!(
                    "iOS appGroupIdentifier conflicts with plugin entitlement `{key}`"
                ));
            }
            None => {
                values.insert(
                    key.to_owned(),
                    EntitlementValue::Strings(vec![identifier.clone()]),
                );
                owners.insert(key.to_owned(), "app config".to_owned());
            }
        }
    }
    if let Some(environment) = aps_environment
        && values.contains_key("aps-environment")
    {
        values.insert(
            "aps-environment".to_owned(),
            EntitlementValue::String(environment.to_owned()),
        );
    }
    let associated_domains = config
        .deep_links
        .iter()
        .filter_map(|value| value.strip_prefix("https://"))
        .map(|host| format!("applinks:{host}"))
        .collect::<Vec<_>>();
    if !associated_domains.is_empty() {
        let key = "com.apple.developer.associated-domains";
        match values.get_mut(key) {
            Some(EntitlementValue::Strings(existing)) => {
                for domain in associated_domains {
                    if !existing.contains(&domain) {
                        existing.push(domain);
                    }
                }
            }
            Some(_) => {
                return Err(format!(
                    "app deepLinks conflict with plugin entitlement `{key}`"
                ));
            }
            None => {
                values.insert(
                    key.to_owned(),
                    EntitlementValue::Strings(associated_domains),
                );
            }
        }
    }
    if values.is_empty() {
        return Ok(None);
    }

    let entries = values
        .iter()
        .map(|(key, value)| {
            let value = match value {
                EntitlementValue::String(value) => {
                    format!("<string>{}</string>", xml_escape(value))
                }
                EntitlementValue::Bool(true) => "<true/>".to_owned(),
                EntitlementValue::Bool(false) => "<false/>".to_owned(),
                EntitlementValue::Strings(values) => format!(
                    "<array>{}</array>",
                    values
                        .iter()
                        .map(|value| format!("<string>{}</string>", xml_escape(value)))
                        .collect::<String>()
                ),
            };
            format!("<key>{}</key>{value}", xml_escape(key))
        })
        .collect::<String>();
    Ok(Some(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>{entries}</dict></plist>\n"
    )))
}

fn configured_app_attest_entitlements(
    config: &ProjectConfig,
) -> Result<Vec<(String, EntitlementValue, String)>, String> {
    let mut entitlements = Vec::new();
    for plugin in config.plugins() {
        let Some(environment_option) = plugin
            .options
            .iter()
            .find(|option| option.name == "iosAppAttestEnvironment")
        else {
            continue;
        };
        let ConfigValue::String(environment) = &environment_option.value else {
            continue;
        };
        if !matches!(environment.as_str(), "development" | "production") {
            return Err(format!(
                "plugin `{}` option `iosAppAttestEnvironment` must be `development` or `production` (found `{environment}`)",
                plugin.namespace
            ));
        }
        let Some(server_option) = plugin
            .options
            .iter()
            .find(|option| option.name == "modelServerConfigJson")
        else {
            continue;
        };
        let ConfigValue::String(server_json) = &server_option.value else {
            continue;
        };
        let root: serde_json::Value = serde_json::from_str(server_json).map_err(|error| {
            format!(
                "plugin `{}` option `modelServerConfigJson` must contain valid JSON: {error}",
                plugin.namespace
            )
        })?;
        let Some(server) = root.get("server") else {
            continue;
        };
        if server.is_null() {
            continue;
        }
        if !server.is_object() {
            return Err(format!(
                "plugin `{}` option `modelServerConfigJson.server` must be an object",
                plugin.namespace
            ));
        }
        entitlements.push((
            "com.apple.developer.devicecheck.appattest-environment".to_owned(),
            EntitlementValue::String(environment.clone()),
            plugin.namespace.clone(),
        ));
    }
    Ok(entitlements)
}

fn merge_swift_packages(plugins: &[PluginPackage]) -> Result<Vec<SwiftPackage>, String> {
    let mut packages: Vec<SwiftPackage> = Vec::new();
    let mut product_owners = std::collections::HashMap::<String, String>::new();
    for plugin in plugins {
        for package in &plugin.artifacts.swift_packages {
            if let Some(existing) = packages.iter_mut().find(|value| value.url == package.url) {
                if existing.requirement != package.requirement {
                    return Err(format!(
                        "Swift package `{}` has conflicting version requirements",
                        package.url
                    ));
                }
                for product in package
                    .products
                    .iter()
                    .chain(package.extension_products.iter())
                {
                    if let Some(owner) = product_owners.get(product)
                        && owner != &package.url
                    {
                        return Err(format!(
                            "Swift package product `{product}` is declared by both `{owner}` and `{}`",
                            package.url
                        ));
                    }
                    product_owners.insert(product.clone(), package.url.clone());
                    if package.products.contains(product) {
                        if !existing.products.contains(product) {
                            existing.products.push(product.clone());
                        }
                    } else if !existing.extension_products.contains(product) {
                        existing.extension_products.push(product.clone());
                    }
                }
            } else {
                for product in package
                    .products
                    .iter()
                    .chain(package.extension_products.iter())
                {
                    if let Some(owner) = product_owners.get(product)
                        && owner != &package.url
                    {
                        return Err(format!(
                            "Swift package product `{product}` is declared by both `{owner}` and `{}`",
                            package.url
                        ));
                    }
                    product_owners.insert(product.clone(), package.url.clone());
                }
                packages.push(package.clone());
            }
        }
    }
    Ok(packages)
}

pub(super) fn minimum_ios_version(
    configured: &str,
    plugins: &[PluginPackage],
) -> Result<String, String> {
    let mut minimum = configured
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("invalid iOS minimum version `{configured}`"))?;
    for version in plugins
        .iter()
        .filter_map(|plugin| plugin.artifacts.ios_min_version.as_deref())
    {
        let parts = version
            .split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| format!("invalid iOS minimum version `{version}`"))?;
        if parts.len() < 2 || parts.len() > 3 {
            return Err(format!("invalid iOS minimum version `{version}`"));
        }
        let width = minimum.len().max(parts.len());
        let greater = (0..width)
            .map(|index| {
                (
                    *parts.get(index).unwrap_or(&0),
                    *minimum.get(index).unwrap_or(&0),
                )
            })
            .find(|(left, right)| left != right)
            .is_some_and(|(left, right)| left > right);
        if greater {
            minimum = parts;
        }
    }
    if plugins.iter().any(super::plugins::plugin_has_cpp_sources) {
        let cpp_interop_minimum = [16, 4];
        let width = minimum.len().max(cpp_interop_minimum.len());
        let greater = (0..width)
            .map(|index| {
                (
                    *cpp_interop_minimum.get(index).unwrap_or(&0),
                    *minimum.get(index).unwrap_or(&0),
                )
            })
            .find(|(required, current)| required != current)
            .is_some_and(|(required, current)| required > current);
        if greater {
            minimum = cpp_interop_minimum.to_vec();
        }
    }
    let mut formatted = minimum.iter().map(u32::to_string).collect::<Vec<_>>();
    while formatted.len() > 2 && formatted.last().is_some_and(|part| part == "0") {
        formatted.pop();
    }
    Ok(formatted.join("."))
}

fn merge_maven_dependencies(plugins: &[PluginPackage]) -> Result<Vec<String>, String> {
    let mut dependencies = Vec::new();
    let mut versions = std::collections::HashMap::<String, String>::new();
    for dependency in plugins
        .iter()
        .flat_map(|plugin| plugin.artifacts.maven_dependencies.iter())
    {
        let parts = dependency.split(':').collect::<Vec<_>>();
        if parts.len() != 3 {
            return Err(format!("invalid Android Maven dependency `{dependency}`"));
        }
        let artifact = format!("{}:{}", parts[0], parts[1]);
        if let Some(version) = versions.get(&artifact) {
            if version != parts[2] {
                return Err(format!(
                    "Android Maven artifact `{artifact}` has conflicting versions `{version}` and `{}`",
                    parts[2]
                ));
            }
            continue;
        }
        versions.insert(artifact, parts[2].to_owned());
        dependencies.push(dependency.clone());
    }
    Ok(dependencies)
}

fn deduplicate_android_dependency_declarations(dependencies: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    dependencies
        .lines()
        .filter(|declaration| seen.insert(*declaration))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Renders `project.pbxproj` in a single pass from typed objects. All PBX
/// identifiers come from one [`PbxIdAllocator`]; see its docs for the key
/// scheme.
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub(super) fn ios_project_file_with_config(
    app_name: &str,
    has_assets: bool,
    has_plugin_resources: bool,
    has_privacy_manifest: bool,
    generated_sources: &[String],
    plugin_sources: &[String],
    cpp_sources: &[String],
    xcframeworks: &[String],
    plugins: &[PluginPackage],
    config: &ProjectConfig,
) -> Result<String, String> {
    ios_project_file_with_localization_config(
        app_name,
        has_assets,
        has_plugin_resources,
        false,
        has_privacy_manifest,
        generated_sources,
        plugin_sources,
        cpp_sources,
        xcframeworks,
        plugins,
        config,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn ios_project_file_with_localization_config(
    app_name: &str,
    has_assets: bool,
    has_plugin_resources: bool,
    has_localization_catalog: bool,
    has_privacy_manifest: bool,
    generated_sources: &[String],
    plugin_sources: &[String],
    cpp_sources: &[String],
    xcframeworks: &[String],
    plugins: &[PluginPackage],
    config: &ProjectConfig,
) -> Result<String, String> {
    ios_project_file_with_localization_config_and_widgets(
        app_name,
        has_assets,
        false,
        has_plugin_resources,
        has_localization_catalog,
        has_privacy_manifest,
        generated_sources,
        plugin_sources,
        cpp_sources,
        xcframeworks,
        plugins,
        config,
        &[],
        false,
        false,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn ios_project_file_with_localization_config_and_widgets(
    app_name: &str,
    has_assets: bool,
    has_fonts: bool,
    has_plugin_resources: bool,
    has_localization_catalog: bool,
    has_privacy_manifest: bool,
    generated_sources: &[String],
    plugin_sources: &[String],
    cpp_sources: &[String],
    xcframeworks: &[String],
    plugins: &[PluginPackage],
    config: &ProjectConfig,
    widget_sources: &[super::NativeWidgetSource],
    has_configurable_widget: bool,
    dev_runtime: bool,
    ota_runtime: bool,
) -> Result<String, String> {
    let packages = merge_swift_packages(plugins)?;
    let frameworks = merge_ios_frameworks(plugins);
    let linker_flags = merge_ios_linker_flags(plugins);
    // Development and OTA hosts share the configured iOS floor (16.0) and
    // the same Combine-based portable observation pipeline; no dev-only
    // deployment-target bump.
    let minimum_version = minimum_ios_version(&config.ios_min_version, plugins)?;
    let widget_minimum_version = if has_configurable_widget
        && minimum_version
            .split('.')
            .next()
            .and_then(|major| major.parse::<u32>().ok())
            .is_some_and(|major| major < 17)
    {
        "17.0".to_owned()
    } else {
        minimum_version.clone()
    };
    let has_widget_extension = !widget_sources.is_empty();
    let mut alloc = PbxIdAllocator::new();
    // Core object identifiers, each derived from a stable logical key.
    let project_id = alloc.id("project")?;
    let main_group_id = alloc.id("group:main")?;
    let app_group_id = alloc.id("group:app")?;
    let products_group_id = alloc.id("group:products")?;
    let app_file_id = alloc.id("file:app")?;
    let generated_root_id = alloc.id("file:generated:NexaGenerated.swift")?;
    let info_id = alloc.id("file:info")?;
    let product_id = alloc.id("file:product")?;
    let app_build_id = alloc.id("build:app")?;
    let generated_root_build_id = alloc.id("build:generated:NexaGenerated.swift")?;
    let target_id = alloc.id("target:main")?;
    let sources_phase_id = alloc.id("phase:sources")?;
    let frameworks_phase_id = alloc.id("phase:frameworks")?;
    let resources_phase_id = alloc.id("phase:resources")?;
    let project_list_id = alloc.id("configList:project")?;
    let target_list_id = alloc.id("configList:target")?;
    let project_release_id = alloc.id("config:project:release")?;
    let project_debug_id = alloc.id("config:project:debug")?;
    let target_release_id = alloc.id("config:target:release")?;
    let target_debug_id = alloc.id("config:target:debug")?;
    let widget_target_id = has_widget_extension
        .then(|| alloc.id("target:widgets"))
        .transpose()?;
    let widget_sources_phase_id = has_widget_extension
        .then(|| alloc.id("phase:widgets:sources"))
        .transpose()?;
    let widget_frameworks_phase_id = has_widget_extension
        .then(|| alloc.id("phase:widgets:frameworks"))
        .transpose()?;
    let widget_resources_phase_id = has_widget_extension
        .then(|| alloc.id("phase:widgets:resources"))
        .transpose()?;
    let embed_widgets_phase_id = has_widget_extension
        .then(|| alloc.id("phase:embed-widgets"))
        .transpose()?;
    let widget_group_id = has_widget_extension
        .then(|| alloc.id("group:widgets"))
        .transpose()?;
    let widget_info_id = has_widget_extension
        .then(|| alloc.id("file:widgets:info"))
        .transpose()?;
    let widget_product_id = has_widget_extension
        .then(|| alloc.id("file:widgets:product"))
        .transpose()?;
    let widget_embed_build_id = has_widget_extension
        .then(|| alloc.id("build:widgets:embed"))
        .transpose()?;
    let widget_localization_build_id = if has_widget_extension && has_localization_catalog {
        Some(alloc.id("build:widgets:localization-catalog")?)
    } else {
        None
    };
    let widget_dependency_proxy_id = has_widget_extension
        .then(|| alloc.id("proxy:widgets"))
        .transpose()?;
    let widget_dependency_id = has_widget_extension
        .then(|| alloc.id("dependency:widgets"))
        .transpose()?;
    let widget_config_list_id = has_widget_extension
        .then(|| alloc.id("configList:widgets"))
        .transpose()?;
    let widget_release_id = has_widget_extension
        .then(|| alloc.id("config:widgets:release"))
        .transpose()?;
    let widget_debug_id = has_widget_extension
        .then(|| alloc.id("config:widgets:debug"))
        .transpose()?;

    // Per-file identifiers keyed by stable logical names. Unlike the previous
    // numeric-range scheme (plugin files at 30+index colliding with generated
    // files at 40+index once 11 plugin files existed), hash-derived keys
    // cannot collide across kinds.
    let mut generated_file_ids = Vec::new();
    let mut generated_build_ids = Vec::new();
    for name in generated_sources.iter().skip(1) {
        generated_file_ids.push(alloc.id(&format!("file:generated:{name}"))?);
        generated_build_ids.push(alloc.id(&format!("build:generated:{name}"))?);
    }
    let mut widget_file_ids = Vec::new();
    let mut widget_build_ids = Vec::new();
    for source in widget_sources {
        widget_file_ids.push(alloc.id(&format!("file:widgets:{}", source.relative_path))?);
        widget_build_ids.push(alloc.id(&format!("build:widgets:{}", source.relative_path))?);
    }
    let mut plugin_file_ids = Vec::new();
    let mut plugin_build_ids = Vec::new();
    for name in plugin_sources {
        plugin_file_ids.push(alloc.id(&format!("file:plugin:{name}"))?);
        plugin_build_ids.push(alloc.id(&format!("build:plugin:{name}"))?);
    }
    let mut cpp_file_ids = Vec::new();
    let mut cpp_build_ids = Vec::new();
    for source in cpp_sources {
        cpp_file_ids.push(alloc.id(&format!("file:cpp:{source}"))?);
        cpp_build_ids.push(alloc.id(&format!("build:cpp:{source}"))?);
    }
    let mut package_reference_ids = Vec::new();
    let mut package_product_ids = Vec::new();
    let mut package_build_ids = Vec::new();
    let mut extension_product_ids = Vec::new();
    let mut extension_product_build_ids = Vec::new();
    for package in &packages {
        package_reference_ids.push(alloc.id(&format!("package:{}", package.url))?);
        for product in &package.products {
            package_product_ids.push(alloc.id(&format!("package:{}:{product}", package.url))?);
            package_build_ids.push(alloc.id(&format!("build:product:{}:{product}", package.url))?);
        }
        if has_widget_extension {
            for product in &package.extension_products {
                extension_product_ids
                    .push(alloc.id(&format!("package-extension:{}:{product}", package.url))?);
                extension_product_build_ids.push(alloc.id(&format!(
                    "build:extension-product:{}:{product}",
                    package.url
                ))?);
            }
        }
    }
    let mut framework_reference_ids = Vec::new();
    let mut framework_build_ids = Vec::new();
    for framework in &frameworks {
        framework_reference_ids.push(alloc.id(&format!("file:framework:{framework}"))?);
        framework_build_ids.push(alloc.id(&format!("build:framework:{framework}"))?);
    }
    let mut xcframework_reference_ids = Vec::new();
    let mut xcframework_link_ids = Vec::new();
    let mut xcframework_embed_ids = Vec::new();
    for path in xcframeworks {
        xcframework_reference_ids.push(alloc.id(&format!("file:xcframework:{path}"))?);
        xcframework_link_ids.push(alloc.id(&format!("link:xcframework:{path}"))?);
        // NexaRuntime is produced as a static XCFramework. Static frameworks
        // belong in the link phase, but embedding them creates an invalid
        // copy phase (there is no runtime framework binary to ship).
        xcframework_embed_ids.push(if path == "NexaRuntime.xcframework" {
            None
        } else {
            Some(alloc.id(&format!("embed:xcframework:{path}"))?)
        });
    }
    let embedded_xcframework_ids = xcframework_embed_ids
        .iter()
        .filter_map(Clone::clone)
        .collect::<Vec<_>>();
    let embed_phase_id = if embedded_xcframework_ids.is_empty() {
        None
    } else {
        Some(alloc.id("phase:embed")?)
    };
    let asset_reference_id = alloc.id("file:assets")?;
    let asset_build_id = alloc.id("build:assets")?;
    let font_reference_id = has_fonts.then(|| alloc.id("file:fonts")).transpose()?;
    let font_build_id = has_fonts.then(|| alloc.id("build:fonts")).transpose()?;
    let resources_reference_id = alloc.id("file:plugin-resources")?;
    let resources_build_id = alloc.id("build:plugin-resources")?;
    let localization_reference_id = if has_localization_catalog {
        Some(alloc.id("file:localization-catalog")?)
    } else {
        None
    };
    let localization_build_id = if has_localization_catalog {
        Some(alloc.id("build:localization-catalog")?)
    } else {
        None
    };
    let privacy_reference_id = if has_privacy_manifest {
        Some(alloc.id("file:privacy-manifest")?)
    } else {
        None
    };
    let privacy_build_id = if has_privacy_manifest {
        Some(alloc.id("build:privacy-manifest")?)
    } else {
        None
    };
    let icon_reference_id = alloc.id("file:icon")?;
    let icon_build_id = alloc.id("build:icon")?;
    let mut alternate_icon_reference_ids = Vec::new();
    let mut alternate_icon_build_ids = Vec::new();
    let mut alternate_icon_names = Vec::new();
    for source in &config.ios_alternate_icons {
        let name = source
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("invalid alternate iOS icon path: {}", source.display()))?;
        alternate_icon_names.push(name.to_owned());
        alternate_icon_reference_ids.push(alloc.id(&format!("file:alternate-icon:{name}"))?);
        alternate_icon_build_ids.push(alloc.id(&format!("build:alternate-icon:{name}"))?);
    }
    let splash_reference_id = alloc.id("file:splash")?;
    let splash_build_id = alloc.id("build:splash")?;

    let has_icon_composer = config
        .ios_icon
        .as_ref()
        .or(config.icon_source.as_ref())
        .is_some_and(|path| {
            path.extension()
                .is_some_and(|extension| extension == "icon")
        });

    let mut pbx = PbxProject::new(project_id.clone());
    let app_file = format!("{app_name}App.swift");

    // App group children, assembled once in a deterministic order.
    let mut app_children = vec![
        app_file_id.clone(),
        generated_root_id.clone(),
        info_id.clone(),
    ];
    if let (Some(widget_group_id), Some(widget_info_id)) = (&widget_group_id, &widget_info_id) {
        app_children.push(widget_group_id.clone());
        app_children.push(widget_info_id.clone());
    }
    if has_assets {
        app_children.push(asset_reference_id.clone());
    }
    if let Some(font_reference_id) = &font_reference_id {
        app_children.push(font_reference_id.clone());
    }
    app_children.extend(generated_file_ids.clone());
    app_children.extend(plugin_file_ids.clone());
    app_children.extend(xcframework_reference_ids.clone());
    app_children.extend(cpp_file_ids.clone());
    app_children.extend(alternate_icon_reference_ids.clone());
    if has_plugin_resources {
        app_children.push(resources_reference_id.clone());
    }
    if let Some(localization_reference_id) = &localization_reference_id {
        app_children.push(localization_reference_id.clone());
    }
    if let Some(privacy_reference_id) = &privacy_reference_id {
        app_children.push(privacy_reference_id.clone());
    }
    let mut main_children = vec![app_group_id.clone(), products_group_id.clone()];
    main_children.extend(framework_reference_ids.clone());

    // Sources phase.
    let mut product_children = vec![product_id.clone()];
    if let Some(widget_product_id) = &widget_product_id {
        product_children.push(widget_product_id.clone());
    }
    let mut source_files = vec![app_build_id.clone(), generated_root_build_id.clone()];
    source_files.extend(generated_build_ids.clone());
    source_files.extend(plugin_build_ids.clone());
    source_files.extend(cpp_build_ids.clone());

    // Frameworks phase: SwiftPM products, system frameworks, XCFramework links.
    let mut frameworks_files = package_build_ids.clone();
    frameworks_files.extend(framework_build_ids.clone());
    frameworks_files.extend(xcframework_link_ids.clone());

    // Resources phase.
    let mut resource_files = Vec::new();
    if has_assets {
        resource_files.push(asset_build_id.clone());
    }
    if let Some(font_build_id) = &font_build_id {
        resource_files.push(font_build_id.clone());
    }
    if has_icon_composer {
        resource_files.push(icon_build_id.clone());
    }
    resource_files.extend(alternate_icon_build_ids.iter().cloned());
    if config.splash_source.is_some() {
        resource_files.push(splash_build_id.clone());
    }
    if has_plugin_resources {
        resource_files.push(resources_build_id.clone());
    }
    if let Some(localization_build_id) = &localization_build_id {
        resource_files.push(localization_build_id.clone());
    }
    if let Some(privacy_build_id) = &privacy_build_id {
        resource_files.push(privacy_build_id.clone());
    }
    let widget_source_files = widget_build_ids.clone();
    let widget_framework_files = extension_product_build_ids.clone();
    let mut widget_resource_files = Vec::new();
    if let Some(widget_localization_build_id) = &widget_localization_build_id {
        widget_resource_files.push(widget_localization_build_id.clone());
    }

    // Target build phases.
    let mut target_phases = vec![
        sources_phase_id.clone(),
        frameworks_phase_id.clone(),
        resources_phase_id.clone(),
    ];
    if let Some(embed_id) = &embed_phase_id {
        target_phases.push(embed_id.clone());
    }
    if let Some(embed_widgets_phase_id) = &embed_widgets_phase_id {
        target_phases.push(embed_widgets_phase_id.clone());
    }

    // Build settings. Every value is typed -- a list stays a list, so
    // `OTHER_LDFLAGS` cannot be flattened into a scalar by accident, and
    // each setting is a map entry rather than a fragment spliced into
    // rendered text. The conditional settings below are therefore ordinary
    // `set` calls, and both target configurations are guaranteed to agree.
    let mut project_release = BuildSettings::new();
    project_release.set("ALWAYS_SEARCH_USER_PATHS", SettingValue::bare("NO"));
    project_release.set("SWIFT_VERSION", SettingValue::bare("6.0"));
    project_release.set("SWIFT_OPTIMIZATION_LEVEL", SettingValue::quoted("-O"));
    project_release.set("SWIFT_COMPILATION_MODE", SettingValue::bare("wholemodule"));
    project_release.set("GCC_OPTIMIZATION_LEVEL", SettingValue::bare("s"));
    project_release.set("DEAD_CODE_STRIPPING", SettingValue::bare("YES"));
    project_release.set(
        "IPHONEOS_DEPLOYMENT_TARGET",
        SettingValue::Scalar(minimum_version.clone()),
    );
    let mut project_debug = BuildSettings::new();
    project_debug.set("ALWAYS_SEARCH_USER_PATHS", SettingValue::bare("NO"));
    project_debug.set("SWIFT_VERSION", SettingValue::bare("6.0"));
    project_debug.set("SWIFT_OPTIMIZATION_LEVEL", SettingValue::quoted("-Onone"));
    project_debug.set(
        "IPHONEOS_DEPLOYMENT_TARGET",
        SettingValue::Scalar(minimum_version.clone()),
    );

    // Settings shared by the target's Release and Debug configurations.
    let mut target_common = BuildSettings::new();
    if (config.ios_icon.is_some() || config.icon_source.is_some()) && !has_icon_composer {
        target_common.set(
            "ASSETCATALOG_COMPILER_APPICON_NAME",
            SettingValue::bare("AppIcon"),
        );
    }
    if !alternate_icon_names.is_empty() {
        target_common.set(
            "ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES",
            SettingValue::quoted_list(&alternate_icon_names),
        );
    }
    // Apps using APNs need configuration-specific entitlement files so
    // development provisioning uses the sandbox and distribution provisioning
    // uses production. Other entitlement users share one generated file.
    let has_aps_environment = plugins.iter().any(|plugin| {
        plugin
            .artifacts
            .ios_entitlements
            .iter()
            .any(|(key, _)| key == "aps-environment")
    });
    let has_code_sign_entitlements = ios_entitlements(config, plugins)?.is_some();
    if has_code_sign_entitlements && !has_aps_environment {
        target_common.set(
            "CODE_SIGN_ENTITLEMENTS",
            SettingValue::Scalar(format!("{app_name}/Nexa.entitlements")),
        );
    }
    if !linker_flags.is_empty() {
        // `$(inherited)` first so a project-level flag set is not discarded.
        let mut flags = vec!["$(inherited)".to_owned()];
        flags.extend(linker_flags.iter().cloned());
        target_common.set("OTHER_LDFLAGS", SettingValue::quoted_list(flags));
    }
    if ota_runtime {
        target_common.set(
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
            SettingValue::quoted_list(["$(inherited)", "NEXA_ENABLE_OTA_STORE"]),
        );
        target_common.set(
            "GCC_PREPROCESSOR_DEFINITIONS",
            SettingValue::quoted_list(["$(inherited)", "NEXA_ENABLE_OTA_STORE=1"]),
        );
        target_common.set(
            "OTHER_SWIFT_FLAGS",
            SettingValue::quoted_list(["$(inherited)", "-Xcc", "-DNEXA_ENABLE_OTA_STORE=1"]),
        );
    }

    let mut target_release = BuildSettings::new();
    target_release.set("ALWAYS_SEARCH_USER_PATHS", SettingValue::bare("NO"));
    target_release.set(
        "PRODUCT_BUNDLE_IDENTIFIER",
        SettingValue::Scalar(config.ios_bundle_identifier.clone()),
    );
    target_release.set("PRODUCT_NAME", SettingValue::bare(app_name));
    target_release.set(
        "INFOPLIST_FILE",
        SettingValue::Scalar(format!("{app_name}/Info.plist")),
    );
    target_release.set(
        "SUPPORTED_PLATFORMS",
        SettingValue::quoted("iphoneos iphonesimulator"),
    );
    if let Some(arch) = &config.ios_arch {
        target_release.set("ARCHS", SettingValue::quoted(&arch.join(" ")));
    }
    target_release.set("SWIFT_VERSION", SettingValue::bare("6.0"));
    target_release.set("SWIFT_OPTIMIZATION_LEVEL", SettingValue::quoted("-O"));
    target_release.set("SWIFT_COMPILATION_MODE", SettingValue::bare("wholemodule"));
    target_release.set("GCC_OPTIMIZATION_LEVEL", SettingValue::bare("s"));
    target_release.set("DEAD_CODE_STRIPPING", SettingValue::bare("YES"));
    target_release.set(
        "IPHONEOS_DEPLOYMENT_TARGET",
        SettingValue::Scalar(minimum_version.clone()),
    );
    target_release.set("TARGETED_DEVICE_FAMILY", SettingValue::quoted("1,2"));
    let mut target_debug = BuildSettings::new();
    target_debug.set("ALWAYS_SEARCH_USER_PATHS", SettingValue::bare("NO"));
    target_debug.set(
        "PRODUCT_BUNDLE_IDENTIFIER",
        SettingValue::Scalar(config.ios_bundle_identifier.clone()),
    );
    target_debug.set("PRODUCT_NAME", SettingValue::bare(app_name));
    target_debug.set(
        "INFOPLIST_FILE",
        SettingValue::Scalar(format!("{app_name}/Info.plist")),
    );
    target_debug.set(
        "SUPPORTED_PLATFORMS",
        SettingValue::quoted("iphoneos iphonesimulator"),
    );
    if let Some(arch) = &config.ios_arch {
        target_debug.set("ARCHS", SettingValue::quoted(&arch.join(" ")));
    }
    target_debug.set("SWIFT_VERSION", SettingValue::bare("6.0"));
    target_debug.set("SWIFT_OPTIMIZATION_LEVEL", SettingValue::quoted("-Onone"));
    target_debug.set(
        "IPHONEOS_DEPLOYMENT_TARGET",
        SettingValue::Scalar(minimum_version.clone()),
    );
    target_debug.set("TARGETED_DEVICE_FAMILY", SettingValue::quoted("1,2"));

    if has_aps_environment {
        target_release.set(
            "CODE_SIGN_ENTITLEMENTS",
            SettingValue::Scalar(format!("{app_name}/Nexa-Release.entitlements")),
        );
        target_debug.set(
            "CODE_SIGN_ENTITLEMENTS",
            SettingValue::Scalar(format!("{app_name}/Nexa.entitlements")),
        );
    }

    // Both target configurations inherit the icon, entitlement, and linker
    // settings from one base, so a Release-only difference is a deliberate
    // `set` above rather than an omission here.
    target_release.merge(&target_common);
    target_debug.merge(&target_common);
    let mut arc_configurations = [
        &mut project_release,
        &mut project_debug,
        &mut target_release,
        &mut target_debug,
    ];
    BuildSettings::apply_to(
        &mut arc_configurations,
        "CLANG_ENABLE_OBJC_ARC",
        SettingValue::bare("YES"),
    );

    if !cpp_sources.is_empty() {
        let mut include_paths = cpp_sources
            .iter()
            .filter_map(|source| Path::new(source).components().next())
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<std::collections::BTreeSet<_>>();
        for (index, plugin) in plugins.iter().enumerate() {
            if !super::plugins::plugin_has_cpp_sources(plugin) {
                continue;
            }
            include_paths.extend(super::plugins::cpp_header_include_roots(plugin, index)?);
        }
        let include_paths = include_paths
            .into_iter()
            .map(|plugin_root| {
                pbx_quote(&format!(
                    "$(PROJECT_DIR)/{app_name}/NexaPluginCpp/{plugin_root}"
                ))
            })
            .collect::<Vec<_>>();
        let cpp_standard = super::plugins::minimum_cpp_standard(plugins);
        let bridging = pbx_quote(&format!(
            "$(PROJECT_DIR)/{app_name}/NexaPluginCpp-Bridging-Header.h"
        ));
        // Render C++ interop settings as typed map entries so every
        // configuration (Debug and Release, project and target) receives them
        // exactly once, rather than as a string patch applied to whichever
        // configuration happened to be built first.
        let mut configurations = [
            &mut project_release,
            &mut project_debug,
            &mut target_release,
            &mut target_debug,
        ];
        BuildSettings::apply_to(
            &mut configurations,
            "CLANG_CXX_LANGUAGE_STANDARD",
            SettingValue::quoted(&format!("c++{cpp_standard}")),
        );
        BuildSettings::apply_to(
            &mut configurations,
            "SWIFT_OBJC_INTEROP_MODE",
            SettingValue::bare("objcxx"),
        );
        BuildSettings::apply_to(
            &mut configurations,
            "SWIFT_OBJC_BRIDGING_HEADER",
            SettingValue::Scalar(bridging.clone()),
        );
        let mut search_paths = vec!["\"$(inherited)\"".to_owned()];
        search_paths.extend(include_paths);
        BuildSettings::apply_to(
            &mut configurations,
            "HEADER_SEARCH_PATHS",
            SettingValue::raw_list(search_paths),
        );
    }

    let widget_build_settings = if has_widget_extension {
        let mut release = BuildSettings::new();
        release.set("ALWAYS_SEARCH_USER_PATHS", SettingValue::bare("NO"));
        release.set(
            "PRODUCT_BUNDLE_IDENTIFIER",
            SettingValue::Scalar(format!("{}.widgets", config.ios_bundle_identifier)),
        );
        release.set(
            "PRODUCT_NAME",
            SettingValue::bare(&format!("{app_name}Widgets")),
        );
        release.set(
            "INFOPLIST_FILE",
            SettingValue::Scalar(format!("{app_name}/NexaWidgets-Info.plist")),
        );
        release.set("GENERATE_INFOPLIST_FILE", SettingValue::bare("NO"));
        release.set("APPLICATION_EXTENSION_API_ONLY", SettingValue::bare("YES"));
        release.set("SKIP_INSTALL", SettingValue::bare("YES"));
        release.set(
            "SUPPORTED_PLATFORMS",
            SettingValue::quoted("iphoneos iphonesimulator"),
        );
        release.set("TARGETED_DEVICE_FAMILY", SettingValue::quoted("1,2"));
        release.set("SWIFT_VERSION", SettingValue::bare("6.0"));
        release.set("SWIFT_OPTIMIZATION_LEVEL", SettingValue::quoted("-O"));
        release.set("SWIFT_COMPILATION_MODE", SettingValue::bare("wholemodule"));
        release.set("GCC_OPTIMIZATION_LEVEL", SettingValue::bare("s"));
        release.set("DEAD_CODE_STRIPPING", SettingValue::bare("YES"));
        release.set(
            "IPHONEOS_DEPLOYMENT_TARGET",
            SettingValue::Scalar(widget_minimum_version.clone()),
        );
        let mut debug = release.clone();
        debug.set("SWIFT_OPTIMIZATION_LEVEL", SettingValue::quoted("-Onone"));
        let entitlements = SettingValue::Scalar(format!("{app_name}/NexaWidgets.entitlements"));
        release.set("CODE_SIGN_ENTITLEMENTS", entitlements.clone());
        debug.set("CODE_SIGN_ENTITLEMENTS", entitlements);
        Some((release, debug))
    } else {
        None
    };

    let mut project_targets = vec![target_id.clone()];
    if let Some(widget_target_id) = &widget_target_id {
        project_targets.push(widget_target_id.clone());
    }

    // Core objects.
    pbx.insert(
        project_id.clone(),
        project_object(
            &project_list_id,
            &main_group_id,
            &products_group_id,
            &project_targets,
            &package_reference_ids,
        ),
    )?;
    pbx.insert(main_group_id, group_object(&main_children, None, None))?;
    pbx.insert(
        app_group_id,
        group_object(&app_children, Some(app_name), None),
    )?;
    if let (Some(widget_group_id), true) = (&widget_group_id, has_widget_extension) {
        pbx.insert(
            widget_group_id.clone(),
            group_object(&widget_file_ids, Some("NexaWidgets"), None),
        )?;
    }
    pbx.insert(
        products_group_id,
        group_object(&product_children, None, Some("Products")),
    )?;
    pbx.insert(
        app_file_id.clone(),
        file_reference_object("sourcecode.swift", &app_file, "\"<group>\"", None),
    )?;
    pbx.insert(
        generated_root_id.clone(),
        file_reference_object(
            "sourcecode.swift",
            "NexaGenerated.swift",
            "\"<group>\"",
            None,
        ),
    )?;
    pbx.insert(
        info_id.clone(),
        file_reference_object("text.plist.xml", "Info.plist", "\"<group>\"", None),
    )?;
    pbx.insert(
        product_id.clone(),
        product_reference_object(&format!("{app_name}.app")),
    )?;
    if let (Some(product_id), Some(info_id)) = (&widget_product_id, &widget_info_id) {
        pbx.insert(
            product_id.clone(),
            app_extension_product_reference_object(&format!("{app_name}Widgets.appex")),
        )?;
        pbx.insert(
            info_id.clone(),
            file_reference_object(
                "text.plist.xml",
                "NexaWidgets-Info.plist",
                "\"<group>\"",
                None,
            ),
        )?;
    }
    pbx.insert(app_build_id, build_file_object(&app_file_id))?;
    pbx.insert(
        generated_root_build_id,
        build_file_object(&generated_root_id),
    )?;
    if has_assets {
        pbx.insert(
            asset_reference_id.clone(),
            file_reference_object(
                "folder.assetcatalog",
                "Assets.xcassets",
                "\"<group>\"",
                None,
            ),
        )?;
        pbx.insert(asset_build_id, build_file_object(&asset_reference_id))?;
    }
    if let (Some(reference_id), Some(build_id)) = (&font_reference_id, &font_build_id) {
        pbx.insert(
            reference_id.clone(),
            file_reference_object("folder", "Fonts", "\"<group>\"", None),
        )?;
        pbx.insert(build_id.clone(), build_file_object(reference_id))?;
    }
    if has_plugin_resources {
        pbx.insert(
            resources_reference_id.clone(),
            file_reference_object("folder", "NexaPluginResources", "\"<group>\"", None),
        )?;
        pbx.insert(
            resources_build_id,
            build_file_object(&resources_reference_id),
        )?;
    }
    if let (Some(reference_id), Some(build_id)) =
        (&localization_reference_id, &localization_build_id)
    {
        pbx.insert(
            reference_id.clone(),
            file_reference_object(
                "text.json.xcstrings",
                "Localizable.xcstrings",
                "\"<group>\"",
                None,
            ),
        )?;
        pbx.insert(build_id.clone(), build_file_object(reference_id))?;
    }
    if let (Some(privacy_reference_id), Some(privacy_build_id)) =
        (&privacy_reference_id, &privacy_build_id)
    {
        pbx.insert(
            privacy_reference_id.clone(),
            file_reference_object(
                "text.plist.xml",
                "PrivacyInfo.xcprivacy",
                "\"<group>\"",
                None,
            ),
        )?;
        pbx.insert(
            privacy_build_id.clone(),
            build_file_object(privacy_reference_id),
        )?;
    }
    if has_icon_composer {
        pbx.insert(
            icon_reference_id.clone(),
            file_reference_object(
                "folder.iconcomposer.icon",
                &format!("{app_name}/AppIcon.icon"),
                "SOURCE_ROOT",
                None,
            ),
        )?;
        pbx.insert(icon_build_id, build_file_object(&icon_reference_id))?;
    }
    for ((name, reference_id), build_id) in alternate_icon_names
        .iter()
        .zip(alternate_icon_reference_ids.iter())
        .zip(alternate_icon_build_ids.iter())
    {
        pbx.insert(
            reference_id.clone(),
            file_reference_object(
                "folder.iconcomposer.icon",
                &format!("{app_name}/{name}.icon"),
                "SOURCE_ROOT",
                None,
            ),
        )?;
        pbx.insert(build_id.clone(), build_file_object(reference_id))?;
    }
    if config.splash_source.is_some() {
        pbx.insert(
            splash_reference_id.clone(),
            file_reference_object(
                "file.storyboard",
                &format!("{app_name}/LaunchScreen.storyboard"),
                "SOURCE_ROOT",
                None,
            ),
        )?;
        pbx.insert(splash_build_id, build_file_object(&splash_reference_id))?;
    }

    // Generated unit file references and build files.
    for (name, file_id, build_id) in generated_sources
        .iter()
        .skip(1)
        .zip(generated_file_ids.iter())
        .zip(generated_build_ids.iter())
        .map(|((name, file_id), build_id)| (name, file_id, build_id))
    {
        pbx.insert(
            file_id.clone(),
            file_reference_object("sourcecode.swift", name, "\"<group>\"", None),
        )?;
        let build_file = if dev_runtime && name.starts_with("NexaPortableDev") {
            build_file_object_with_compiler_flags(file_id, "-O")
        } else {
            build_file_object(file_id)
        };
        pbx.insert(build_id.clone(), build_file)?;
    }
    for (source, file_id, build_id) in widget_sources
        .iter()
        .zip(widget_file_ids.iter())
        .zip(widget_build_ids.iter())
        .map(|((source, file_id), build_id)| (source, file_id, build_id))
    {
        pbx.insert(
            file_id.clone(),
            file_reference_object(
                "sourcecode.swift",
                &source.relative_path,
                "\"<group>\"",
                None,
            ),
        )?;
        pbx.insert(build_id.clone(), build_file_object(file_id))?;
    }
    if let (Some(build_id), Some(reference_id)) =
        (&widget_localization_build_id, &localization_reference_id)
    {
        pbx.insert(build_id.clone(), build_file_object(reference_id))?;
    }
    // Plugin file references and build files.
    for (name, file_id, build_id) in plugin_sources
        .iter()
        .zip(plugin_file_ids.iter())
        .zip(plugin_build_ids.iter())
        .map(|((name, file_id), build_id)| (name, file_id, build_id))
    {
        pbx.insert(
            file_id.clone(),
            file_reference_object(
                "sourcecode.swift",
                &format!("NexaPlugins/{name}"),
                "\"<group>\"",
                None,
            ),
        )?;
        pbx.insert(build_id.clone(), build_file_object(file_id))?;
    }
    // C++ file references and build files. These paths may contain spaces, so
    // they are quoted rather than trusted to be bare tokens.
    for (source, file_id, build_id) in cpp_sources
        .iter()
        .zip(cpp_file_ids.iter())
        .zip(cpp_build_ids.iter())
        .map(|((source, file_id), build_id)| (source, file_id, build_id))
    {
        pbx.insert(
            file_id.clone(),
            file_reference_object(
                if source.ends_with(".mm") {
                    "sourcecode.cpp.objcpp"
                } else {
                    "sourcecode.cpp.cpp"
                },
                &pbx_quote(&format!("NexaPluginCpp/{source}")),
                "\"<group>\"",
                None,
            ),
        )?;
        pbx.insert(build_id.clone(), build_file_object(file_id))?;
    }
    // SwiftPM packages.
    for (package, reference_id) in packages.iter().zip(package_reference_ids.iter()) {
        pbx.insert(
            reference_id.clone(),
            remote_package_reference_object(&package.url, &package.requirement),
        )?;
    }
    {
        let mut product_ids = package_product_ids.iter();
        let mut build_ids = package_build_ids.iter();
        let mut extension_ids = extension_product_ids.iter();
        let mut extension_build_ids = extension_product_build_ids.iter();
        for (package, reference_id) in packages.iter().zip(package_reference_ids.iter()) {
            for product in &package.products {
                let product_id = product_ids.next().cloned().unwrap_or_else(|| {
                    PbxIdAllocator::stable_id(&format!("package:{}:{product}", package.url))
                });
                let build_id = build_ids.next().cloned().unwrap_or_else(|| {
                    PbxIdAllocator::stable_id(&format!("build:product:{}:{product}", package.url))
                });
                pbx.insert(
                    product_id.clone(),
                    package_product_dependency_object(reference_id, product),
                )?;
                pbx.insert(build_id, package_build_file_object(&product_id))?;
            }
            if has_widget_extension {
                for product in &package.extension_products {
                    let product_id = extension_ids.next().cloned().ok_or_else(|| {
                        format!("missing SwiftPM extension product identifier for `{product}`")
                    })?;
                    let build_id = extension_build_ids.next().cloned().ok_or_else(|| {
                        format!("missing SwiftPM extension build identifier for `{product}`")
                    })?;
                    pbx.insert(
                        product_id.clone(),
                        package_product_dependency_object(reference_id, product),
                    )?;
                    pbx.insert(build_id, package_build_file_object(&product_id))?;
                }
            }
        }
    }
    // System frameworks.
    for (framework, file_id, build_id) in frameworks
        .iter()
        .zip(framework_reference_ids.iter())
        .zip(framework_build_ids.iter())
        .map(|((framework, file_id), build_id)| (framework, file_id, build_id))
    {
        pbx.insert(
            file_id.clone(),
            file_reference_object(
                "wrapper.framework",
                &format!("System/Library/Frameworks/{framework}.framework"),
                "SDKROOT",
                Some(&format!("{framework}.framework")),
            ),
        )?;
        pbx.insert(build_id.clone(), build_file_object(file_id))?;
    }
    // XCFrameworks with link and embed build files.
    for (path, file_id, link_id, embed_id) in xcframeworks
        .iter()
        .zip(xcframework_reference_ids.iter())
        .zip(xcframework_link_ids.iter())
        .zip(xcframework_embed_ids.iter())
        .map(|(((path, file_id), link_id), embed_id)| (path, file_id, link_id, embed_id))
    {
        pbx.insert(
            file_id.clone(),
            file_reference_object("wrapper.xcframework", &pbx_quote(path), "\"<group>\"", None),
        )?;
        pbx.insert(link_id.clone(), build_file_object(file_id))?;
        if let Some(embed_id) = embed_id {
            pbx.insert(embed_id.clone(), embed_build_file_object(file_id))?;
        }
    }
    if let Some(embed_id) = &embed_phase_id {
        pbx.insert(
            embed_id.clone(),
            embed_frameworks_phase_object(&embedded_xcframework_ids),
        )?;
    }
    if let (Some(phase_id), Some(product_id), Some(build_id)) = (
        &embed_widgets_phase_id,
        &widget_product_id,
        &widget_embed_build_id,
    ) {
        pbx.insert(build_id.clone(), embed_build_file_object(product_id))?;
        pbx.insert(
            phase_id.clone(),
            embed_app_extensions_phase_object(std::slice::from_ref(build_id)),
        )?;
    }

    // Target and phases.
    let app_dependencies = widget_dependency_id.iter().cloned().collect::<Vec<_>>();
    pbx.insert(
        target_id.clone(),
        native_target_object(
            app_name,
            &target_list_id,
            &target_phases,
            &product_id,
            &package_product_ids,
            "com.apple.product-type.application",
            &app_dependencies,
        ),
    )?;
    pbx.insert(sources_phase_id, sources_phase_object(&source_files))?;
    pbx.insert(
        frameworks_phase_id,
        frameworks_phase_object(&frameworks_files),
    )?;
    pbx.insert(resources_phase_id, resources_phase_object(&resource_files))?;
    if let (
        Some(widget_target_id),
        Some(widget_sources_phase_id),
        Some(widget_frameworks_phase_id),
        Some(widget_resources_phase_id),
        Some(widget_product_id),
        Some(widget_config_list_id),
        Some(widget_release_id),
        Some(widget_debug_id),
        Some((widget_release_settings, widget_debug_settings)),
    ) = (
        &widget_target_id,
        &widget_sources_phase_id,
        &widget_frameworks_phase_id,
        &widget_resources_phase_id,
        &widget_product_id,
        &widget_config_list_id,
        &widget_release_id,
        &widget_debug_id,
        &widget_build_settings,
    ) {
        let widget_name = format!("{app_name}Widgets");
        let widget_phases = vec![
            widget_sources_phase_id.clone(),
            widget_frameworks_phase_id.clone(),
            widget_resources_phase_id.clone(),
        ];
        pbx.insert(
            widget_target_id.clone(),
            native_target_object(
                &widget_name,
                widget_config_list_id,
                &widget_phases,
                widget_product_id,
                &extension_product_ids,
                "com.apple.product-type.app-extension",
                &[],
            ),
        )?;
        pbx.insert(
            widget_sources_phase_id.clone(),
            sources_phase_object(&widget_source_files),
        )?;
        pbx.insert(
            widget_frameworks_phase_id.clone(),
            frameworks_phase_object(&widget_framework_files),
        )?;
        pbx.insert(
            widget_resources_phase_id.clone(),
            resources_phase_object(&widget_resource_files),
        )?;
        pbx.insert(
            widget_config_list_id.clone(),
            configuration_list_object(widget_release_id, widget_debug_id),
        )?;
        pbx.insert(
            widget_release_id.clone(),
            build_configuration_object("Release", widget_release_settings),
        )?;
        pbx.insert(
            widget_debug_id.clone(),
            build_configuration_object("Debug", widget_debug_settings),
        )?;
        if let (Some(proxy_id), Some(dependency_id)) =
            (&widget_dependency_proxy_id, &widget_dependency_id)
        {
            pbx.insert(
                proxy_id.clone(),
                target_dependency_proxy_object(&project_id, widget_target_id, &widget_name),
            )?;
            pbx.insert(
                dependency_id.clone(),
                target_dependency_object(widget_target_id, proxy_id),
            )?;
        }
    }
    pbx.insert(
        project_list_id.clone(),
        configuration_list_object(&project_release_id, &project_debug_id),
    )?;
    pbx.insert(
        target_list_id.clone(),
        configuration_list_object(&target_release_id, &target_debug_id),
    )?;
    pbx.insert(
        project_release_id,
        build_configuration_object("Release", &project_release),
    )?;
    pbx.insert(
        project_debug_id,
        build_configuration_object("Debug", &project_debug),
    )?;
    pbx.insert(
        target_release_id,
        build_configuration_object("Release", &target_release),
    )?;
    pbx.insert(
        target_debug_id,
        build_configuration_object("Debug", &target_debug),
    )?;

    Ok(pbx.render())
}

fn merge_ios_frameworks(plugins: &[PluginPackage]) -> Vec<String> {
    let mut frameworks = Vec::new();
    for framework in plugins
        .iter()
        .flat_map(|plugin| plugin.artifacts.ios_frameworks.iter())
    {
        if !frameworks.contains(framework) {
            frameworks.push(framework.clone());
        }
    }
    frameworks
}

fn merge_ios_linker_flags(plugins: &[PluginPackage]) -> Vec<String> {
    plugins
        .iter()
        .flat_map(|plugin| plugin.artifacts.ios_linker_flags.iter().cloned())
        .collect()
}

fn pbx_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(super) fn ios_scheme(app_name: &str) -> String {
    // The scheme must reference the same typed target identifier emitted into
    // project.pbxproj by `ios_project_file_with_config`.
    let target_id = PbxIdAllocator::stable_id("target:main");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion="2700" version="1.7">
   <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
      <BuildActionEntries>
         <BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES">
            <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{target_id}" BuildableName="{app_name}.app" BlueprintName="{app_name}" ReferencedContainer="container:{app_name}.xcodeproj"/>
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <TestAction buildConfiguration="Debug" shouldUseLaunchSchemeArgsEnv="YES"/>
   <LaunchAction buildConfiguration="Debug" useCustomWorkingDirectory="NO" ignoresPersistentStateOnLaunch="NO" debugDocumentVersioning="YES" debugServiceExtension="internal" allowLocationSimulation="YES">
      <BuildableProductRunnable runnableDebuggingMode="0">
         <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{target_id}" BuildableName="{app_name}.app" BlueprintName="{app_name}" ReferencedContainer="container:{app_name}.xcodeproj"/>
      </BuildableProductRunnable>
   </LaunchAction>
   <ProfileAction buildConfiguration="Release" shouldUseLaunchSchemeArgsEnv="YES" savedToolIdentifier="" useCustomWorkingDirectory="NO" debugDocumentVersioning="YES">
      <BuildableProductRunnable runnableDebuggingMode="0">
         <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{target_id}" BuildableName="{app_name}.app" BlueprintName="{app_name}" ReferencedContainer="container:{app_name}.xcodeproj"/>
      </BuildableProductRunnable>
   </ProfileAction>
   <AnalyzeAction buildConfiguration="Release"/>
   <ArchiveAction buildConfiguration="Release" revealArchiveInOrganizer="YES"/>
</Scheme>
"#
    )
}

pub(super) fn android_settings(app_name: &str, plugins: &[PluginPackage]) -> String {
    let mut repositories: Vec<&str> = Vec::new();
    for repository in plugins
        .iter()
        .flat_map(|plugin| plugin.artifacts.android_maven_repositories.iter())
    {
        if !repositories.contains(&repository.as_str()) {
            repositories.push(repository.as_str());
        }
    }
    let custom_repositories = repositories
        .iter()
        .map(|repository| format!(" maven {{ url = uri(\"{repository}\") }}"))
        .collect::<String>();
    format!(
        "pluginManagement {{ repositories {{ google(); mavenCentral(); gradlePluginPortal() }} }}\ndependencyResolutionManagement {{ repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS); repositories {{ google(); mavenCentral();{custom_repositories} }} }}\nrootProject.name = \"{app_name}\"\ninclude(\":app\")\n"
    )
}
pub(super) fn android_root_gradle() -> String {
    "plugins {\n    id(\"com.android.application\") version \"9.2.1\" apply false\n    id(\"org.jetbrains.kotlin.plugin.compose\") version \"2.4.20\" apply false\n}\n".to_owned()
}
pub(super) fn android_properties() -> String {
    "android.useAndroidX=true\nkotlin.code.style=official\norg.gradle.jvmargs=-Xmx2048m -Dfile.encoding=UTF-8\n".to_owned()
}

pub(super) fn android_gradle_wrapper_properties() -> String {
    "distributionBase=GRADLE_USER_HOME\ndistributionPath=wrapper/dists\ndistributionUrl=https\\://services.gradle.org/distributions/gradle-9.4.1-bin.zip\ndistributionSha256Sum=2ab2958f2a1e51120c326cad6f385153bb11ee93b3c216c5fccebfdfbb7ec6cb\nnetworkTimeout=10000\nvalidateDistributionUrl=true\nzipStoreBase=GRADLE_USER_HOME\nzipStorePath=wrapper/dists\n".to_owned()
}

pub(super) const ANDROID_GRADLE_WRAPPER_JAR: &[u8] =
    include_bytes!("../../resources/gradle-wrapper/gradle-wrapper.jar");
pub(super) const ANDROID_GRADLEW: &str = include_str!("../../resources/gradle-wrapper/gradlew");
pub(super) const ANDROID_GRADLEW_BAT: &str =
    include_str!("../../resources/gradle-wrapper/gradlew.bat");

#[allow(dead_code)]
pub(super) fn android_manifest(
    _app_name: &str,
    package: &str,
    remote: bool,
    network_connectivity: bool,
    config: &ProjectConfig,
    plugins: &[PluginPackage],
) -> Result<String, String> {
    android_manifest_with_widgets(
        package,
        AndroidManifestOptions {
            remote,
            network_connectivity,
            large_heap: false,
        },
        config,
        plugins,
        &[],
    )
}

pub(super) struct AndroidManifestOptions {
    pub(super) remote: bool,
    pub(super) network_connectivity: bool,
    pub(super) large_heap: bool,
}

pub(super) fn android_manifest_with_widgets(
    package: &str,
    options: AndroidManifestOptions,
    config: &ProjectConfig,
    plugins: &[PluginPackage],
    widgets: &[Widget],
) -> Result<String, String> {
    let large_heap_attribute = if options.large_heap {
        " android:largeHeap=\"true\""
    } else {
        ""
    };
    let application_metadata = merged_android_application_metadata(plugins)?;
    let application_metadata_xml = application_metadata
        .iter()
        .map(|(name, value)| {
            format!(
                "        <meta-data android:name=\"{}\" android:value=\"{}\" />\n",
                xml_escape(name),
                xml_escape(value),
            )
        })
        .collect::<String>();
    let optional_native_libraries = plugins
        .iter()
        .flat_map(|plugin| &plugin.artifacts.android_optional_native_libraries)
        .collect::<std::collections::BTreeSet<_>>();
    let optional_native_libraries_xml = optional_native_libraries
        .into_iter()
        .map(|name| {
            format!(
                "        <uses-native-library android:name=\"{}\" android:required=\"false\" />\n",
                xml_escape(name)
            )
        })
        .collect::<String>();
    let mut permissions = std::collections::BTreeSet::new();
    if options.remote {
        permissions.insert("android.permission.INTERNET".to_owned());
    }
    if options.network_connectivity {
        permissions.insert("android.permission.ACCESS_NETWORK_STATE".to_owned());
    }
    for (permission, _) in config.permissions() {
        let names = config::android_permission_names(*permission);
        for name in names {
            permissions.insert((*name).to_owned());
        }
    }
    permissions.extend(
        plugins
            .iter()
            .flat_map(|plugin| plugin.artifacts.android_permissions.iter().cloned()),
    );
    let media_playback_services = plugins
        .iter()
        .filter_map(|plugin| plugin.artifacts.android_media_playback_service.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    if !media_playback_services.is_empty() {
        permissions.insert("android.permission.FOREGROUND_SERVICE".to_owned());
        permissions.insert("android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK".to_owned());
    }
    let declared = permissions
        .iter()
        .map(|name| {
            format!(
                "    <uses-permission android:name=\"{}\" />\n",
                xml_escape(name)
            )
        })
        .collect::<String>();
    let icon_attribute = if config.android_icon.is_some() || config.icon_source.is_some() {
        " android:icon=\"@mipmap/ic_launcher\" android:roundIcon=\"@mipmap/ic_launcher_round\""
    } else {
        ""
    };
    let alternate_launcher_icons = !config.android_alternate_icons.is_empty();
    let launcher_filter = if alternate_launcher_icons {
        String::new()
    } else {
        "            <intent-filter><action android:name=\"android.intent.action.MAIN\"/><category android:name=\"android.intent.category.LAUNCHER\"/></intent-filter>\n".to_owned()
    };
    let mut icon_aliases = String::new();
    if alternate_launcher_icons {
        icon_aliases.push_str(&format!(
            "        <activity-alias android:name=\"{package}.NexaIconDefault\" android:targetActivity=\"{package}.MainActivity\" android:enabled=\"true\" android:exported=\"true\" android:icon=\"@mipmap/ic_launcher\"><intent-filter><action android:name=\"android.intent.action.MAIN\"/><category android:name=\"android.intent.category.LAUNCHER\"/></intent-filter></activity-alias>\n"
        ));
        for source in &config.android_alternate_icons {
            let name = source
                .file_stem()
                .and_then(|name| name.to_str())
                .ok_or_else(|| {
                    format!("invalid alternate Android icon path: {}", source.display())
                })?;
            icon_aliases.push_str(&format!(
                "        <activity-alias android:name=\"{package}.NexaIcon{}\" android:targetActivity=\"{package}.MainActivity\" android:enabled=\"false\" android:exported=\"true\" android:icon=\"@mipmap/{}\"><intent-filter><action android:name=\"android.intent.action.MAIN\"/><category android:name=\"android.intent.category.LAUNCHER\"/></intent-filter></activity-alias>\n",
                xml_escape(name),
                xml_escape(&name.to_ascii_lowercase()),
            ));
        }
    }
    let app_theme = if config.splash_source.is_some() {
        "@style/NexaSplashTheme"
    } else {
        "@style/NexaAppTheme"
    };
    let orientation_policy = if config.orientation == "portrait" {
        "portrait"
    } else {
        "fullUser"
    };
    let orientation_config_changes = if config.orientation == "portrait-phones" {
        "orientation|screenSize|smallestScreenSize|screenLayout"
    } else {
        ""
    };
    let uses_picture_in_picture = plugins
        .iter()
        .any(|plugin| plugin.artifacts.android_picture_in_picture);
    let picture_in_picture_attributes = if uses_picture_in_picture {
        " android:supportsPictureInPicture=\"true\""
    } else {
        ""
    };
    let config_changes = if uses_picture_in_picture || !orientation_config_changes.is_empty() {
        let changes = if uses_picture_in_picture {
            "screenSize|smallestScreenSize|screenLayout|orientation"
        } else {
            orientation_config_changes
        };
        format!(" android:configChanges=\"{changes}\"")
    } else {
        String::new()
    };
    let deep_link_filters = config
        .deep_links
        .iter()
        .map(|value| {
            let (auto_verify, data) = if let Some(host) = value.strip_prefix("https://") {
                (
                    " android:autoVerify=\"true\"",
                    format!("<data android:scheme=\"https\" android:host=\"{}\" />", xml_escape(host)),
                )
            } else {
                let scheme = value.trim_end_matches("://");
                (
                    "",
                    format!("<data android:scheme=\"{}\" />", xml_escape(scheme)),
                )
            };
            format!(
                "            <intent-filter{auto_verify}><action android:name=\"android.intent.action.VIEW\"/><category android:name=\"android.intent.category.DEFAULT\"/><category android:name=\"android.intent.category.BROWSABLE\"/>{data}</intent-filter>\n"
            )
        })
        .collect::<String>();
    let media_playback_service_declarations = media_playback_services
        .iter()
        .map(|service| {
            format!(
                "        <service android:name=\"{}\" android:exported=\"true\" android:foregroundServiceType=\"mediaPlayback\"><intent-filter><action android:name=\"androidx.media3.session.MediaSessionService\" /></intent-filter></service>\n",
                xml_escape(service)
            )
        })
        .collect::<String>();
    let firebase_messaging_services = plugins
        .iter()
        .filter_map(|plugin| {
            plugin
                .artifacts
                .android_firebase_messaging_service
                .as_deref()
        })
        .collect::<std::collections::BTreeSet<_>>();
    if firebase_messaging_services.len() > 1 {
        return Err(format!(
            "multiple plugins declare Android Firebase messaging services: {}",
            firebase_messaging_services
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let firebase_messaging_service_declarations = firebase_messaging_services
        .iter()
        .map(|service| {
            format!(
                "        <service android:name=\"{}\" android:exported=\"false\"><intent-filter><action android:name=\"com.google.firebase.MESSAGING_EVENT\" /></intent-filter></service>\n",
                xml_escape(service)
            )
        })
        .collect::<String>();
    let widget_declarations = widgets
        .iter()
        .enumerate()
        .map(|(index, widget)| {
            let widget_type = nexa_codegen::names::widget_name(&widget.name);
            let receiver = format!("{widget_type}Receiver");
            let configuration_activity = widget.configuration.as_ref().map_or_else(
                String::new,
                |_| {
                    format!(
                        "        <activity android:name=\"{package}.{widget_type}ConfigurationActivity\" android:exported=\"true\"><intent-filter><action android:name=\"android.appwidget.action.APPWIDGET_CONFIGURE\" /></intent-filter></activity>\n"
                    )
                },
            );
            format!(
                "{configuration_activity}        <receiver android:name=\"{package}.{receiver}\" android:exported=\"true\"><intent-filter><action android:name=\"android.appwidget.action.APPWIDGET_UPDATE\" /></intent-filter><meta-data android:name=\"android.appwidget.provider\" android:resource=\"@xml/{}\" /></receiver>\n",
                android_widget_resource_name(index)
            )
        })
        .collect::<String>();
    Ok(format!(
        "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n{declared}    <application android:label=\"{}\"{icon_attribute} android:theme=\"{app_theme}\" android:enableOnBackInvokedCallback=\"true\"{large_heap_attribute}>\n        <meta-data android:name=\"dev.nexa.orientationPolicy\" android:value=\"{}\" />\n        <activity android:name=\"{package}.MainActivity\" android:exported=\"true\" android:screenOrientation=\"{orientation_policy}\"{config_changes}{picture_in_picture_attributes} android:windowSoftInputMode=\"adjustNothing\">\n{launcher_filter}{deep_link_filters}        </activity>\n{icon_aliases}{widget_declarations}{media_playback_service_declarations}{firebase_messaging_service_declarations}{application_metadata_xml}{optional_native_libraries_xml}    </application>\n</manifest>\n",
        xml_escape(&config.display_name),
        xml_escape(&config.orientation),
    ))
}

pub(super) fn android_widget_resource_name(index: usize) -> String {
    format!("nexa_widget_info_{index}")
}

pub(super) fn android_widget_provider_info(widget: &Widget, package: &str) -> String {
    let (min_width, min_height, cells) = widget
        .families
        .iter()
        .map(|family| match family {
            WidgetFamily::Small => (110, 110, 2),
            WidgetFamily::Medium => (250, 110, 2),
            WidgetFamily::Large => (250, 180, 2),
            WidgetFamily::ExtraLarge => (375, 245, 3),
        })
        .min_by_key(|(width, height, _)| width * height)
        .unwrap_or((110, 110, 2));
    let update_millis = widget.refresh_seconds.max(1_800).saturating_mul(1_000);
    let configuration_attributes = if widget.configuration.is_some() {
        let widget_type = nexa_codegen::names::widget_name(&widget.name);
        format!(
            " android:configure=\"{}.{}ConfigurationActivity\" android:widgetFeatures=\"reconfigurable|configuration_optional\"",
            xml_escape(package),
            widget_type
        )
    } else {
        String::new()
    };
    let display_name = nexa_codegen::names::localization_resource_name(
        &nexa_ir::localization::widget_display_name(widget),
    );
    let description = nexa_codegen::names::localization_resource_name(
        &nexa_ir::localization::widget_description(widget),
    );
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<appwidget-provider xmlns:android=\"http://schemas.android.com/apk/res/android\" android:minWidth=\"{min_width}dp\" android:minHeight=\"{min_height}dp\" android:targetCellWidth=\"{cells}\" android:targetCellHeight=\"2\" android:updatePeriodMillis=\"{update_millis}\" android:label=\"@string/{display_name}\" android:description=\"@string/{description}\" android:initialLayout=\"@layout/glance_default_loading_layout\" android:resizeMode=\"horizontal|vertical\" android:widgetCategory=\"home_screen\"{configuration_attributes} />\n"
    )
}

pub(super) fn android_firebase_resources(
    plugins: &[PluginPackage],
    config: &ProjectConfig,
) -> Result<Option<String>, String> {
    let messaging_plugins = plugins
        .iter()
        .filter(|plugin| {
            plugin
                .artifacts
                .android_firebase_messaging_service
                .is_some()
        })
        .collect::<Vec<_>>();
    if messaging_plugins.is_empty() {
        return Ok(None);
    }

    let read_option = |namespace: &str, name: &str| {
        config
            .plugins()
            .find(|plugin| plugin.namespace == namespace)
            .and_then(|plugin| plugin.options.iter().find(|option| option.name == name))
            .and_then(|option| match &option.value {
                nexa_syntax::ast::ConfigValue::String(value) => Some(value.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    let mut firebase_options = Vec::new();
    for plugin in messaging_plugins {
        firebase_options.push((
            read_option(&plugin.namespace, "fcmApiKey"),
            read_option(&plugin.namespace, "fcmApplicationId"),
            read_option(&plugin.namespace, "fcmProjectId"),
            read_option(&plugin.namespace, "fcmSenderId"),
        ));
    }
    let first = firebase_options.first().cloned().unwrap_or_default();
    if firebase_options.iter().any(|options| options != &first) {
        return Err(
            "Android Firebase Messaging plugins have conflicting app options; configure one Firebase project per app"
                .to_owned(),
        );
    }
    let (api_key, application_id, project_id, sender_id) = first;
    if api_key.is_empty()
        || application_id.is_empty()
        || project_id.is_empty()
        || sender_id.is_empty()
    {
        return Ok(None);
    }

    Ok(Some(format!(
        "<resources><string name=\"google_app_id\" translatable=\"false\">{}</string><string name=\"google_api_key\" translatable=\"false\">{}</string><string name=\"project_id\" translatable=\"false\">{}</string><string name=\"gcm_defaultSenderId\" translatable=\"false\">{}</string></resources>\n",
        xml_escape(&application_id),
        xml_escape(&api_key),
        xml_escape(&project_id),
        xml_escape(&sender_id),
    )))
}

fn merged_android_application_metadata(
    plugins: &[PluginPackage],
) -> Result<BTreeMap<String, String>, String> {
    let mut metadata = BTreeMap::new();
    for plugin in plugins {
        for (name, value) in &plugin.artifacts.android_application_metadata {
            if let Some(previous) = metadata.get(name)
                && previous != value
            {
                return Err(format!(
                    "Android application metadata `{name}` has conflicting values from plugins; declare it once or use the same value"
                ));
            }
            metadata.insert(name.clone(), value.clone());
        }
    }
    Ok(metadata)
}

fn android_manifest_placeholder_names(metadata: &BTreeMap<String, String>) -> Vec<String> {
    metadata
        .values()
        .filter_map(|value| {
            value
                .strip_prefix("${")
                .and_then(|value| value.strip_suffix('}'))
                .map(str::to_owned)
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[allow(dead_code)]
pub(super) fn android_app_gradle_with_dev_runtime(
    package: &str,
    features: nexa_backend_kotlin::KotlinProjectFeatures,
    plugins: &[PluginPackage],
    local_aars: &[String],
    config: &ProjectConfig,
    dev_runtime: bool,
) -> Result<String, String> {
    android_app_gradle_with_widgets_and_dev_runtime(
        package,
        features,
        plugins,
        local_aars,
        config,
        dev_runtime,
        false,
        false,
    )
}

pub(super) fn validate_android_feature_minimums(
    features: nexa_backend_kotlin::KotlinProjectFeatures,
    dev_runtime: bool,
    config: &ProjectConfig,
) -> Result<(), String> {
    if (dev_runtime || features.uses_expressive_menus) && config.android_min_sdk < 24 {
        let consumer = if features.uses_expressive_menus {
            "a Picker or context-menu component"
        } else {
            "the Android DevRuntime"
        };
        return Err(format!(
            "Material 3 Expressive menus require minSdk 24 for {consumer}, but `nexa.config.nx` sets android.minSdk to {}. Increase `android.minSdk` to at least 24.",
            config.android_min_sdk
        ));
    }
    if features.uses_background_tasks && config.android_min_sdk < 23 {
        return Err(format!(
            "Android background tasks require minSdk 23 because WorkManager 2.11.2 does not support API levels below 23; increase `android.minSdk` from {} in `nexa.config.nx`.",
            config.android_min_sdk
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn android_app_gradle_with_widgets_and_dev_runtime(
    package: &str,
    features: nexa_backend_kotlin::KotlinProjectFeatures,
    plugins: &[PluginPackage],
    local_aars: &[String],
    config: &ProjectConfig,
    dev_runtime: bool,
    has_widgets: bool,
    ota_runtime: bool,
) -> Result<String, String> {
    validate_android_feature_minimums(features, dev_runtime, config)?;
    let maven_dependencies = merge_maven_dependencies(plugins)?;
    let application_metadata = merged_android_application_metadata(plugins)?;
    let manifest_placeholders = android_manifest_placeholder_names(&application_metadata)
        .iter()
        .map(|name| {
            format!(
                "; manifestPlaceholders[\"{name}\"] = providers.environmentVariable(\"{name}\").orElse(\"\").get()"
            )
        })
        .collect::<String>();
    let plugin_minimums = plugins
        .iter()
        .map(|plugin| (plugin.namespace.as_str(), plugin.artifacts.android_min_sdk))
        .collect::<Vec<_>>();
    config.validate_android_plugin_minimums(&plugin_minimums)?;
    let minimum_sdk = config.android_min_sdk;
    if minimum_sdk == 0 || minimum_sdk > config.android_target_sdk {
        return Err(format!(
            "Android app minSdk {minimum_sdk} must be between 1 and targetSdk ({})",
            config.android_target_sdk
        ));
    }
    let cpp_native_build = if ota_runtime
        || dev_runtime
        || plugins.iter().any(super::plugins::plugin_has_cpp_sources)
    {
        "\n    androidResources { noCompress += listOf(\"tflite\", \"lite\") }\n    externalNativeBuild { cmake { path = file(\"src/main/cpp/CMakeLists.txt\"); version = \"3.22.1\" } }"
    } else {
        ""
    };
    let uses_expressive_material3 = dev_runtime
        || features.uses_expressive_menus
        || features.uses_expressive_motion
        || features.uses_slider
        || features.uses_wavy_progress_bar
        || features.uses_wavy_progress_ring;
    let material3_version = if uses_expressive_material3 {
        "1.5.0-beta01"
    } else {
        "1.5.0-alpha25"
    };
    let mut dependencies = format!(
        "    implementation(platform(\"androidx.compose:compose-bom:2026.09.00\"))\n    implementation(\"androidx.activity:activity-compose:1.13.0\")\n    implementation(\"androidx.compose.ui:ui\")\n    implementation(\"androidx.compose.foundation:foundation\")\n    implementation(\"androidx.compose.material3:material3:{material3_version}\")\n",
    );
    if dev_runtime || ota_runtime {
        dependencies.push_str("    implementation(\"androidx.compose.runtime:runtime\")\n    implementation(\"androidx.lifecycle:lifecycle-runtime-compose:2.11.0\")\n    implementation(\"androidx.navigation:navigation-compose:2.9.8\")\n    implementation(\"org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0\")\n");
    }
    if dev_runtime {
        dependencies.push_str("    implementation(\"androidx.compose.runtime:runtime\")\n");
    }
    if dev_runtime || features.uses_keyboard_aware {
        dependencies.push_str("    implementation(\"androidx.core:core\")\n");
    }
    if dev_runtime || features.uses_navigation {
        dependencies.push_str(
            "    implementation(\"androidx.lifecycle:lifecycle-viewmodel-ktx:2.11.0\")\n",
        );
    }
    if dev_runtime || features.uses_bottom_bar {
        dependencies.push_str(&format!(
            "    implementation(\"androidx.compose.material3:material3-adaptive-navigation-suite:{material3_version}\")\n",
        ));
    }
    if dev_runtime || features.uses_bottom_bar || features.uses_saveable_state {
        dependencies
            .push_str("    implementation(\"androidx.compose.runtime:runtime-saveable\")\n");
    }
    if dev_runtime || features.uses_compose_graphics {
        dependencies.push_str("    implementation(\"androidx.compose.ui:ui-graphics\")\n");
    }
    if dev_runtime || features.uses_compose_animation {
        dependencies.push_str("    implementation(\"androidx.compose.animation:animation\")\n");
    }
    if dev_runtime || features.uses_navigation {
        dependencies
            .push_str("    implementation(\"androidx.navigation:navigation-compose:2.9.8\")\n");
    }
    if dev_runtime || features.uses_lifecycle_events {
        dependencies.push_str(
            "    implementation(\"androidx.lifecycle:lifecycle-runtime-compose:2.11.0\")\n",
        );
    }
    if dev_runtime || features.uses_remote_image || features.uses_gif_asset {
        dependencies.push_str(
            "    implementation(\"io.coil-kt.coil3:coil-compose:3.6.3\")\n    implementation(\"io.coil-kt.coil3:coil-gif:3.6.3\")\n",
        );
    }
    if dev_runtime || features.uses_remote_image {
        dependencies.push_str("    implementation(\"io.coil-kt.coil3:coil-network-core:3.6.3\")\n");
    }
    if dev_runtime || features.uses_system_icons || features.uses_navigation {
        // Navigation emits the automirrored ArrowBack icon, which lives in
        // material-icons-extended (not core); see NexaToolbarRow.
        dependencies.push_str(
            "    implementation(\"androidx.compose.material:material-icons-extended\")\n",
        );
    }
    if has_widgets {
        dependencies.push_str(
            "    implementation(\"androidx.glance:glance-appwidget:1.2.0\")\n    implementation(\"androidx.lifecycle:lifecycle-runtime-ktx:2.11.0\")\n",
        );
    }
    if dev_runtime || features.uses_coroutines || has_widgets {
        dependencies.push_str(
            "    implementation(\"org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0\")\n",
        );
    }
    if features.uses_background_tasks {
        dependencies.push_str("    implementation(\"androidx.work:work-runtime-ktx:2.11.2\")\n");
    }
    if config.splash_source.is_some() {
        dependencies.push_str("    implementation(\"androidx.core:core-splashscreen:1.0.1\")\n");
    }
    if dev_runtime || features.uses_network {
        match config.android_cronet_provider {
            crate::config::AndroidCronetProvider::PlayServices => dependencies.push_str(
                "    implementation(\"com.google.android.gms:play-services-cronet:18.0.1\")\n",
            ),
            crate::config::AndroidCronetProvider::Embedded => dependencies
                .push_str("    implementation(\"org.chromium.net:cronet-embedded:143.7445.0\")\n"),
        }
    }
    if dev_runtime {
        // JVM tests for the side-effect-free DevRuntime patch engine. Android's
        // stub `org.json` throws in unit tests, so the real implementation is
        // supplied on the test classpath.
        dependencies.push_str(
            "    testImplementation(\"junit:junit:4.13.2\")\n    testImplementation(\"org.json:json:20231013\")\n",
        );
    }
    for dependency in maven_dependencies {
        dependencies.push_str(&format!("    implementation(\"{dependency}\")\n"));
    }
    for aar in local_aars {
        dependencies.push_str(&format!("    implementation(files(\"libs/{aar}\"))\n"));
    }
    let dependencies = deduplicate_android_dependency_declarations(&dependencies);
    let configured_abis = config
        .android_arch
        .as_deref()
        .map(crate::config::android_abis_for_arches)
        .transpose()?;
    let abi_filters = if ota_runtime || dev_runtime {
        let abis = configured_abis.unwrap_or_else(|| vec!["arm64-v8a", "x86_64"]);
        if abis
            .iter()
            .any(|abi| !matches!(*abi, "arm64-v8a" | "x86_64"))
        {
            return Err(
                "the Nexa portable runtime currently supports Android arm64-v8a and x86_64 ABIs; update android.arch in nexa.config.nx".to_owned(),
            );
        }
        Some(abis)
    } else {
        configured_abis
    };
    let android_compile_sdk = crate::config::ANDROID_COMPILE_SDK;
    let test_options = if dev_runtime {
        "\n    testOptions { unitTests.isReturnDefaultValues = true }"
    } else {
        ""
    };
    let ndk_config = abi_filters
        .map(|abis| {
            let abi_literals = abis
                .iter()
                .map(|abi| format!("\"{abi}\""))
                .collect::<Vec<_>>()
                .join(", ");
            format!("\n        ndk {{ abiFilters.addAll(listOf({abi_literals})) }}")
        })
        .unwrap_or_default();
    Ok(format!(
        "plugins {{\n    id(\"com.android.application\")\n    id(\"org.jetbrains.kotlin.plugin.compose\")\n}}\n\nandroid {{\n    namespace = \"{package}\"\n    compileSdk = {android_compile_sdk}\n    {}defaultConfig {{ applicationId = \"{}\"; minSdk = {minimum_sdk}; targetSdk = {}; versionCode = {}; versionName = \"{}\"{ndk_config}{manifest_placeholders} }}\n    buildFeatures {{ compose = true }}{cpp_native_build}{test_options}\n    signingConfigs {{\n        create(\"nexaRelease\") {{\n            val keystorePath = System.getenv(\"NEXA_ANDROID_KEYSTORE\")\n            if (!keystorePath.isNullOrBlank()) {{\n                storeFile = file(keystorePath)\n                storePassword = System.getenv(\"NEXA_ANDROID_STORE_PASSWORD\")\n                keyAlias = System.getenv(\"NEXA_ANDROID_KEY_ALIAS\")\n                keyPassword = System.getenv(\"NEXA_ANDROID_KEY_PASSWORD\")\n            }}\n        }}\n    }}\n    compileOptions {{ sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }}\n    buildTypes {{\n        release {{\n            signingConfig = signingConfigs.getByName(\"nexaRelease\")\n            isMinifyEnabled = true\n            isShrinkResources = true\n            proguardFiles(\n                getDefaultProguardFile(\"proguard-android-optimize.txt\"),\n                \"proguard-rules.pro\"\n            )\n        }}\n    }}\n}}\n\nkotlin {{\n    compilerOptions {{\n        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)\n    }}\n}}\n\ndependencyLocking {{\n    lockAllConfigurations()\n}}\n\ndependencies {{\n{dependencies}}}\n",
        if ota_runtime || dev_runtime {
            "    ndkVersion = \"28.2.13676358\"\n"
        } else {
            ""
        },
        config.android_application_id,
        config.android_target_sdk,
        config.build_number,
        config.version,
    ))
}

pub(super) fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

//! Local OTA bundle tooling and content-addressed channel storage.

use ed25519_dalek::{SigningKey, VerifyingKey};
use nexa_compiler::PortableImageResource;
use nexa_ir::{ImageSource, Module, Node};
use nexa_program::{BuiltinNodeKind, Constant, PortableProgram, TypedNodeValue};
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, CapabilityRequirement,
    HostPolicy, Platform, ResourceDigest, RolloutCohort, RuntimeCompatibility, SectionDigest,
    Sha256Digest, StorageMigration, StorageTransition, TrustedBundleKey, UpdateError,
    VerifiedBundle, publish_tuf_bundle_bytes, sign_bundle_manifest, storage_transition,
    verify_bundle, verify_tuf_bundle_target,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const HELP: &str = "Usage:
  nexa ota build (--source <App.nx> | --program <file.nxb>) [--resource n=<file> ...] --signing-key <raw-32-byte-seed> --key-id <id> --release-sequence <n> --platform <ios|android> --channel <name> --host-id <id> --out <file.nxota> [--vm-abi <n>] [--activation next-launch|live] [--rollout-percent <0-100>] [--install-cohort] [--storage-schema-version <u64>] [--storage-migration <none|from:<v>|reset>]
  nexa ota verify (--bundle <file.nxota> | TUF options) --public-key <raw-32-byte-key> [host compatibility options] [--previous <file.nxota>] [--json]
  nexa ota publish --bundle <file.nxota> --public-key <raw-32-byte-key> --channel-dir <dir> [--previous <file.nxota>] [--json] [host compatibility options]
    TUF options: --trusted-root <root.json> --metadata-url <https-or-file-url> --targets-url <https-or-file-url> --datastore <dir> --target <name>
  nexa ota publish --bundle <file.nxota> --public-key <raw-32-byte-key> --channel-dir <dir> [--baseline <file.nxota>] [host compatibility options]
  nexa ota publish --bundle <file.nxota> --public-key <raw-32-byte-key> --tuf-repo <new-dir> --trusted-root <root.json> --targets-key <pem> --snapshot-key <pem> --timestamp-key <pem> --expires-at <RFC3339>
  nexa ota publish --confirm-candidate --channel-dir <dir>
  nexa ota rollback --channel-dir <dir>

ota build compiles the supported portable subset from --source, including referenced static images from assets/images, or accepts an already compiled .nxb with --program. For --program, repeated --resource n=<file> inputs must exactly match the .nxb resource descriptors and their declared byte lengths and SHA-256 digests. --install-cohort requires an explicit --rollout-percent and installed-host --vm-abi. This is a preview for hosts that support manifest schema 2 and exclude the installation cohort seed from device backup. Older hosts reject these bundles. Generated native hosts support only unchanged storage schemas; --storage-migration from:<v> and reset are for custom hosts with a migration executor. Native OTA host compilation is not available. TUF verification requires all five TUF options; repository URLs must use https: (or file: for local fixtures and development), and plain http: is rejected. Local TUF publish verifies the bundle with --public-key, signs metadata with separate PEM role keys authorized by the supplied trusted root, requires an RFC3339 --expires-at and a new repository directory, and writes no remote state. Local channel publish writes an atomic channel index and content-addressed bundles; no remote transport is configured. The first channel publish requires a signed baseline. Confirm a candidate only after an external health check. publish (both forms) and rollback are explicitly local-only filesystem operations; only verify with TUF options fetches over https: (file: is accepted there for local fixtures). Source-image packaging validates PNG/JPEG/WebP magic bytes against the declared asset extension and fails closed on mismatch.";

#[derive(Debug)]
enum OtaError {
    Usage(&'static str),
    UnknownCommand(String),
    UnknownOption(String),
    Missing(String),
    Invalid(&'static str),
    InvalidOption(&'static str, String),
    Io(PathBuf, String),
    Update(UpdateError),
    Compiler(String),
    Channel(&'static str),
}

impl fmt::Display for OtaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(text) | Self::Invalid(text) | Self::Channel(text) => f.write_str(text),
            Self::UnknownCommand(command) => write!(f, "unknown ota command {command}\n\n{HELP}"),
            Self::UnknownOption(option) => write!(f, "unknown OTA option {option}"),
            Self::Missing(option) => write!(f, "{option} is required"),
            Self::InvalidOption(option, value) => write!(f, "invalid value {value} for {option}"),
            Self::Io(path, message) => write!(f, "{}: {message}", path.display()),
            Self::Update(error) => write!(f, "{error}"),
            Self::Compiler(error) => write!(f, "{error}"),
        }
    }
}

impl From<UpdateError> for OtaError {
    fn from(value: UpdateError) -> Self {
        Self::Update(value)
    }
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    match execute(args) {
        Ok(message) => {
            if !message.is_empty() {
                println!("{message}");
            }
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

fn execute(args: &[String]) -> Result<String, OtaError> {
    match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => Ok(HELP.to_owned()),
        Some("build") => build(&args[1..]),
        Some("verify") => verify(&args[1..]),
        Some("publish") => publish(&args[1..]),
        Some("rollback") => rollback(&args[1..]),
        Some(other) => Err(OtaError::UnknownCommand(other.to_owned())),
    }
}

#[derive(Default)]
struct Options {
    values: BTreeMap<String, Vec<String>>,
    flags: BTreeSet<String>,
}

impl Options {
    fn parse(args: &[String], values: &[&str], flags: &[&str]) -> Result<Self, OtaError> {
        let mut result = Self::default();
        let mut index = 0;
        while index < args.len() {
            let option = args[index].as_str();
            if flags.contains(&option) {
                if !result.flags.insert(option.to_owned()) {
                    return Err(OtaError::InvalidOption("flag", option.to_owned()));
                }
                index += 1;
            } else if values.contains(&option) {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| OtaError::Missing(option.to_owned()))?
                    .clone();
                result
                    .values
                    .entry(option.to_owned())
                    .or_default()
                    .push(value);
                index += 1;
            } else {
                return Err(OtaError::UnknownOption(option.to_owned()));
            }
        }
        Ok(result)
    }

    fn one(&self, option: &'static str) -> Result<Option<&str>, OtaError> {
        match self.values.get(option) {
            None => Ok(None),
            Some(values) if values.len() == 1 => Ok(values.first().map(String::as_str)),
            Some(_) => Err(OtaError::InvalidOption(
                option,
                "specified more than once".into(),
            )),
        }
    }

    fn required(&self, option: &'static str) -> Result<&str, OtaError> {
        self.one(option)?
            .ok_or_else(|| OtaError::Missing(option.to_owned()))
    }

    fn path(&self, option: &'static str) -> Result<Option<PathBuf>, OtaError> {
        Ok(self.one(option)?.map(PathBuf::from))
    }

    fn required_path(&self, option: &'static str) -> Result<PathBuf, OtaError> {
        Ok(PathBuf::from(self.required(option)?))
    }

    fn flag(&self, option: &str) -> bool {
        self.flags.contains(option)
    }

    fn repeated(&self, option: &str) -> impl Iterator<Item = &str> {
        self.values
            .get(option)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }
}

fn build(args: &[String]) -> Result<String, OtaError> {
    let args = Options::parse(
        args,
        &[
            "--program",
            "--source",
            "--signing-key",
            "--key-id",
            "--release-sequence",
            "--platform",
            "--channel",
            "--host-id",
            "--out",
            "--vm-abi",
            "--activation",
            "--resource",
            "--rollout-percent",
            "--storage-schema-version",
            "--storage-migration",
        ],
        &["--install-cohort"],
    )?;
    let install_cohort = args.flag("--install-cohort");
    if install_cohort && args.one("--rollout-percent")?.is_none() {
        return Err(OtaError::Missing(
            "--rollout-percent (required with --install-cohort)".to_owned(),
        ));
    }
    if install_cohort && args.one("--vm-abi")?.is_none() {
        return Err(OtaError::Missing(
            "--vm-abi (installed host ABI, required with --install-cohort)".to_owned(),
        ));
    }
    let program_path = args.path("--program")?;
    let source_path = args.path("--source")?;
    let mut source_resources = None;
    let program_bytes = match (program_path, source_path) {
        (Some(_), Some(_)) => {
            return Err(OtaError::Invalid(
                "choose exactly one of --source and --program",
            ));
        }
        (None, None) => return Err(OtaError::Missing("--source or --program".into())),
        (Some(path), None) => read_limited(&path, nexa_program::MAX_PROGRAM_BYTES)?,
        (None, Some(path)) => {
            let source = read_limited(&path, 16 * 1024 * 1024)?;
            let source = std::str::from_utf8(&source)
                .map_err(|_| OtaError::Invalid("source file must be valid UTF-8"))?;
            let module = nexa_compiler::compile(source)
                .map_err(|error| OtaError::Compiler(error.to_string()))?;
            let project_root = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let (image_catalog, payloads) = read_source_image_resources(project_root, &module)?;
            let program = nexa_compiler::lower_portable_with_declarations_and_resources(
                &module,
                &image_catalog,
            )
            .map_err(|error| OtaError::Compiler(error.to_string()))?
            .program;
            source_resources = Some(payloads);
            program
                .encode()
                .map_err(|error| OtaError::Compiler(error.to_string()))?
        }
    };
    let key_path = args.required_path("--signing-key")?;
    let output = args.required_path("--out")?;
    let key_id = args.required("--key-id")?.to_owned();
    let sequence = parse_num::<u64>("--release-sequence", args.required("--release-sequence")?)?;
    let platform = parse_platform(args.required("--platform")?)?;
    let channel = args.required("--channel")?.to_owned();
    let host_id = args.required("--host-id")?.to_owned();
    let activation = match args.one("--activation")?.unwrap_or("next-launch") {
        "next-launch" => ActivationPolicy::NextLaunch,
        "live" => ActivationPolicy::Live,
        value => return Err(OtaError::InvalidOption("--activation", value.to_owned())),
    };
    // Rollout/storage flags are validated fail-closed here, before any
    // manifest is constructed or signed.
    let rollout_percent = match args.one("--rollout-percent")? {
        None => None,
        Some(value) => {
            let percent = parse_num::<u32>("--rollout-percent", value)?;
            if percent > 100 {
                return Err(OtaError::InvalidOption(
                    "--rollout-percent",
                    value.to_owned(),
                ));
            }
            Some(percent as u8)
        }
    };
    let storage_schema_version = match args.one("--storage-schema-version")? {
        None => 0,
        Some(value) => parse_num("--storage-schema-version", value)?,
    };
    let storage_migration = parse_storage_migration(args.one("--storage-migration")?)?;

    let program = PortableProgram::decode(&program_bytes)
        .map_err(|error| OtaError::Update(UpdateError::PortableProgram(error)))?;
    // Both `--source` and imported `--program` reach this preflight.
    // The old tag-9 wire accepts arguments, but installed portable hosts
    // still navigate by template ID and do not deliver them per route.
    for template in &program.templates {
        for node in &template.nodes {
            if node.kind == BuiltinNodeKind::NavigationLink
                && node
                    .arguments
                    .iter()
                    .filter(|value| match value {
                        TypedNodeValue::StyleField { .. } => false,
                        TypedNodeValue::Constant(index) => !matches!(
                            program.types_and_constants.constants.get(*index as usize),
                            Some(Constant::Style(_))
                        ),
                        _ => true,
                    })
                    .nth(1)
                    .is_some()
            {
                return Err(OtaError::Compiler(format!(
                    "portable release cannot deliver NavigationLink destination arguments (template {}, node {}); remove the destination arguments or distribute a native AOT build instead",
                    template.id.0, node.id.0
                )));
            }
        }
    }
    let resources = read_program_resources(&args, &program, source_resources.as_ref())?;
    let render_contract =
        u16::try_from(program.manifest.semantic_contract_version).map_err(|_| {
            OtaError::Invalid("component contract version exceeds the OTA manifest range")
        })?;
    let vm_abi = match args.one("--vm-abi")? {
        Some(value) => parse_num("--vm-abi", value)?,
        None => program.manifest.minimum_runtime_abi,
    };
    if vm_abi < program.manifest.minimum_runtime_abi {
        return Err(OtaError::InvalidOption(
            "--vm-abi",
            format!(
                "{vm_abi} is below the program minimum {}",
                program.manifest.minimum_runtime_abi
            ),
        ));
    }
    let mut capabilities = program
        .capabilities
        .iter()
        .map(|value| CapabilityRequirement {
            id: value.stable_id.clone(),
            abi_version: value.abi_version,
        })
        .collect::<Vec<_>>();
    capabilities.sort_by(|left, right| left.id.cmp(&right.id));
    let sections = program
        .manifest
        .section_digests
        .iter()
        .map(|value| SectionDigest {
            kind: value.kind,
            sha256: Sha256Digest(value.sha256),
        })
        .collect();
    let manifest = BundleManifest {
        schema_version: if install_cohort {
            BundleManifest::INSTALL_COHORT_SCHEMA_VERSION
        } else {
            BundleManifest::SCHEMA_VERSION
        },
        app_id: program.manifest.app_identity,
        platform,
        channel,
        runtime: RuntimeCompatibility {
            host_id,
            platform,
            vm_abi,
            render_contract,
            bytecode_major: nexa_updates::NXB_MAJOR,
            bytecode_minor: nexa_updates::NXB_MINOR,
        },
        release_sequence: sequence,
        activation,
        program: ArtifactDigest {
            size: program_bytes.len() as u64,
            sha256: Sha256Digest::of(&program_bytes),
        },
        sections,
        resources: resources
            .iter()
            .map(|(id, bytes)| ResourceDigest {
                id: id.clone(),
                size: bytes.len() as u64,
                sha256: Sha256Digest::of(bytes),
            })
            .collect(),
        required_capabilities: capabilities,
        rollout_percent,
        storage_schema_version,
        storage_migration,
    };
    // Fail closed on any invalid rollout/storage combination (e.g. a
    // MigratableFrom source not below the declared schema version)
    // before signing or writing output.
    manifest.validate()?;
    let seed = read_key(&key_path)?;
    let signing_key = SigningKey::from_bytes(&seed);
    let public_key = signing_key
        .verifying_key()
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let signed = sign_bundle_manifest(key_id.clone(), manifest, &signing_key)?;
    let artifact = BundleArtifact {
        signed_manifest: signed,
        program_bytes,
        resources,
    }
    .encode()?;
    write_atomic(&output, &artifact, false)?;
    Ok(format!(
        "built signed OTA bundle for release {sequence} at {}\ntrusted key: {key_id}={public_key}",
        output.display()
    ))
}

fn read_program_resources(
    options: &Options,
    program: &PortableProgram,
    source_resources: Option<&BTreeMap<u32, Vec<u8>>>,
) -> Result<BTreeMap<String, Vec<u8>>, OtaError> {
    if program.resources.len() > nexa_updates::MAX_RESOURCE_COUNT {
        return Err(OtaError::Update(UpdateError::Limit("resource count")));
    }
    let mut descriptors = BTreeMap::new();
    let mut declared_total = 0u64;
    for descriptor in &program.resources {
        if descriptors.insert(descriptor.id.0, descriptor).is_some() {
            return Err(OtaError::Invalid(
                "portable program contains duplicate resource descriptors",
            ));
        }
        declared_total = declared_total
            .checked_add(descriptor.byte_length)
            .ok_or(OtaError::Update(UpdateError::Limit("resource byte total")))?;
    }
    if declared_total > nexa_updates::MAX_BUNDLE_RESOURCE_BYTES {
        return Err(OtaError::Update(UpdateError::Limit("resource byte total")));
    }

    let mut inputs = BTreeMap::<u32, PathBuf>::new();
    for value in options.repeated("--resource") {
        let Some((raw_id, raw_path)) = value.split_once('=') else {
            return Err(OtaError::InvalidOption(
                "--resource",
                "expected n=<file>".to_owned(),
            ));
        };
        let id = parse_num::<u32>("--resource", raw_id)?;
        if raw_id != id.to_string() || raw_path.is_empty() {
            return Err(OtaError::InvalidOption(
                "--resource",
                "expected canonical ResourceId n=<file>".to_owned(),
            ));
        }
        if inputs.insert(id, PathBuf::from(raw_path)).is_some() {
            return Err(OtaError::InvalidOption(
                "--resource",
                format!("resource {id} specified more than once"),
            ));
        }
    }
    if source_resources.is_some() && !inputs.is_empty() {
        return Err(OtaError::Invalid(
            "--resource cannot override assets resolved from --source",
        ));
    }
    let supplied_count = source_resources.map_or(inputs.len(), BTreeMap::len);
    let supplied_has_unknown = source_resources.map_or_else(
        || inputs.keys().any(|id| !descriptors.contains_key(id)),
        |resources| resources.keys().any(|id| !descriptors.contains_key(id)),
    );
    if supplied_count != descriptors.len() || supplied_has_unknown {
        return Err(OtaError::Invalid(
            "--resource inputs must exactly match the .nxb resource descriptor set",
        ));
    }

    let mut resources = BTreeMap::new();
    let mut actual_total = 0u64;
    for (id, descriptor) in descriptors {
        if descriptor.byte_length > nexa_updates::MAX_BUNDLE_RESOURCE_BYTES {
            return Err(OtaError::Update(UpdateError::Limit("resource byte total")));
        }
        let bytes = if let Some(resources) = source_resources {
            resources
                .get(&id)
                .cloned()
                .ok_or(OtaError::Invalid("source image resource is missing"))?
        } else {
            let max = usize::try_from(descriptor.byte_length)
                .unwrap_or(usize::MAX)
                .min(nexa_updates::MAX_BUNDLE_RESOURCE_BYTES as usize);
            read_limited(&inputs[&id], max)?
        };
        if bytes.len() as u64 != descriptor.byte_length {
            return Err(OtaError::Invalid(
                "resource byte length differs from .nxb descriptor",
            ));
        }
        if Sha256Digest::of(&bytes).0 != descriptor.sha256 {
            return Err(OtaError::Invalid(
                "resource SHA-256 differs from .nxb descriptor",
            ));
        }
        actual_total = actual_total
            .checked_add(bytes.len() as u64)
            .ok_or(OtaError::Update(UpdateError::Limit("resource byte total")))?;
        if actual_total > nexa_updates::MAX_BUNDLE_RESOURCE_BYTES {
            return Err(OtaError::Update(UpdateError::Limit("resource byte total")));
        }
        resources.insert(format!("resource-{id}"), bytes);
    }
    Ok(resources)
}

#[allow(clippy::type_complexity)]
fn read_source_image_resources(
    project_root: &Path,
    module: &Module,
) -> Result<
    (
        BTreeMap<String, PortableImageResource>,
        BTreeMap<u32, Vec<u8>>,
    ),
    OtaError,
> {
    let mut names = BTreeSet::new();
    let components = module
        .components
        .iter()
        .map(|component| (component.name.as_str(), component.body.as_slice()))
        .collect::<BTreeMap<_, _>>();
    let mut visited_components = BTreeSet::new();
    let mut bodies = vec![module.body.as_slice()];
    for screen in &module.screens {
        bodies.push(&screen.body);
        if let Some(title) = &screen.navigation_title {
            bodies.push(&title.custom_content);
            bodies.push(&title.toolbars);
        }
    }
    // The portable compiler inlines component bodies at call sites and
    // rejects catalog entries it never emits. Follow calls from render roots
    // rather than requiring assets for unused component declarations.
    while let Some(nodes) = bodies.pop() {
        nexa_ir::walk::walk_ir(
            nodes,
            &mut |node| match node {
                Node::Image {
                    source,
                    placeholder,
                    ..
                } => {
                    if let ImageSource::Asset(name) = source {
                        names.insert(name.clone());
                    }
                    if let Some(name) = placeholder {
                        // Named placeholders are real packaged assets; do not
                        // let a signed source build silently emit an empty slot.
                        names.insert(name.clone());
                    }
                }
                Node::ComponentCall { name, .. } => {
                    if let Some((&name, &body)) = components.get_key_value(name.as_str())
                        && visited_components.insert(name)
                    {
                        bodies.push(body);
                    }
                }
                _ => {}
            },
            &mut |_| {},
        );
    }
    if names.len() > nexa_updates::MAX_RESOURCE_COUNT {
        return Err(OtaError::Update(UpdateError::Limit("resource count")));
    }
    let assets_directory = project_root.join("assets");
    if !names.is_empty() {
        require_real_source_image_dir(&assets_directory)?;
    }
    let image_directory = assets_directory.join("images");
    let mut catalog = BTreeMap::new();
    let mut payloads = BTreeMap::new();
    let mut total_bytes = 0u64;
    for name in names {
        let path = find_project_image(&image_directory, &name)?;
        let remaining = (nexa_updates::MAX_BUNDLE_RESOURCE_BYTES - total_bytes) as usize;
        let bytes = read_limited(&path, remaining)?;
        validate_packaged_image_magic(&name, &bytes)?;
        let byte_length = u64::try_from(bytes.len())
            .map_err(|_| OtaError::Update(UpdateError::Limit("resource byte total")))?;
        total_bytes = total_bytes
            .checked_add(byte_length)
            .ok_or(OtaError::Update(UpdateError::Limit("resource byte total")))?;
        if total_bytes > nexa_updates::MAX_BUNDLE_RESOURCE_BYTES {
            return Err(OtaError::Update(UpdateError::Limit("resource byte total")));
        }
        let resource_id = nexa_compiler::portable_image_resource_id(&module.app_name, &name).0;
        catalog.insert(
            name,
            PortableImageResource {
                byte_length,
                sha256: Sha256Digest::of(&bytes).0,
            },
        );
        if payloads.insert(resource_id, bytes).is_some() {
            return Err(OtaError::Compiler(
                "stable ResourceId collision while packaging images".to_owned(),
            ));
        }
    }
    Ok((catalog, payloads))
}

/// Fail closed when packaged image bytes do not carry the magic signature
/// for their declared extension. Only the portable PNG/JPEG/WebP set is
/// accepted, matching the compiler's portable image media types.
fn validate_packaged_image_magic(asset_name: &str, bytes: &[u8]) -> Result<(), OtaError> {
    let extension = asset_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    let matches = match extension.as_deref() {
        Some("png") => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        Some("jpg" | "jpeg") => bytes.starts_with(b"\xff\xd8\xff"),
        Some("webp") => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => {
            return Err(OtaError::Invalid(
                "portable image asset must use a .png, .jpg, .jpeg, or .webp extension",
            ));
        }
    };
    if !matches {
        return Err(OtaError::Invalid(
            "packaged image bytes do not match the declared image type",
        ));
    }
    Ok(())
}

fn require_real_source_image_dir(directory: &Path) -> Result<(), OtaError> {
    let directory_metadata =
        fs::symlink_metadata(directory).map_err(|error| io_error(directory, error))?;
    if !directory_metadata.file_type().is_dir() {
        return Err(OtaError::Compiler(format!(
            "portable image directory must be a real directory: {}",
            directory.display()
        )));
    }
    Ok(())
}

fn find_project_image(directory: &Path, asset_name: &str) -> Result<PathBuf, OtaError> {
    let Some((stem, extension)) = asset_name.rsplit_once('.') else {
        return Err(OtaError::Invalid(
            "portable image asset requires a file extension",
        ));
    };
    require_real_source_image_dir(directory)?;
    let entries = fs::read_dir(directory).map_err(|error| io_error(directory, error))?;
    let mut matches = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(directory, error))?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let candidate_stem = path.file_stem().and_then(|value| value.to_str());
        let candidate_extension = path.extension().and_then(|value| value.to_str());
        if candidate_stem == Some(stem)
            && candidate_extension.is_some_and(|value| value.eq_ignore_ascii_case(extension))
        {
            let metadata = fs::symlink_metadata(&path).map_err(|error| io_error(&path, error))?;
            if !metadata.file_type().is_file() {
                return Err(OtaError::Compiler(format!(
                    "portable image asset must be a regular file: {}",
                    path.display()
                )));
            }
            matches.push(path);
        }
    }
    match matches.as_slice() {
        [path] => Ok(path.clone()),
        [] => Err(OtaError::Compiler(format!(
            "portable image asset `{asset_name}` was not found in {}",
            directory.display()
        ))),
        _ => Err(OtaError::Compiler(format!(
            "portable image asset `{asset_name}` has ambiguous files in {}",
            directory.display()
        ))),
    }
}

fn verify(args: &[String]) -> Result<String, OtaError> {
    let args = Options::parse(args, &verify_options(), &["--json"])?;
    let tuf_options = [
        "--trusted-root",
        "--metadata-url",
        "--targets-url",
        "--datastore",
        "--target",
    ];
    let mut tuf_present = false;
    for option in tuf_options {
        tuf_present |= args.one(option)?.is_some();
    }
    let bundle_present = args.one("--bundle")?.is_some();
    if tuf_present && bundle_present {
        return Err(OtaError::Invalid(
            "--bundle cannot be combined with TUF verification options",
        ));
    }
    let raw = if tuf_present {
        if tuf_options
            .iter()
            .any(|option| args.one(option).is_ok_and(|value| value.is_none()))
        {
            return Err(OtaError::Invalid(
                "TUF verification requires --trusted-root, --metadata-url, --targets-url, --datastore, and --target",
            ));
        }
        let root_path = args.required_path("--trusted-root")?;
        let root = read_limited(&root_path, 1024 * 1024)?;
        let metadata_url = parse_repository_url("--metadata-url", args.one("--metadata-url")?)?;
        let targets_url = parse_repository_url("--targets-url", args.one("--targets-url")?)?;
        let datastore = args.required_path("--datastore")?;
        fs::create_dir_all(&datastore).map_err(|error| io_error(&datastore, error))?;
        let target_name = args
            .one("--target")?
            .ok_or(OtaError::Missing("--target".to_owned()))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| OtaError::Invalid("cannot initialize TUF verification runtime"))?;
        runtime.block_on(verify_tuf_bundle_target(
            &root,
            metadata_url,
            targets_url,
            datastore,
            target_name,
        ))?
    } else {
        let artifact = load_artifact(&args.required_path("--bundle")?)?;
        artifact.encode()?
    };
    let artifact = BundleArtifact::decode(&raw)?;
    let key = read_key(&args.required_path("--public-key")?)?;
    let verified = verify_artifact(&artifact, &key, &args, 0)?;
    let previous = match args.path("--previous")? {
        Some(path) => {
            let previous = load_artifact(&path)?;
            verify_artifact(&previous, &key, &args, 0)?;
            Some(previous)
        }
        None => None,
    };
    let report = build_inspection(&artifact, previous.as_ref())?;
    if args.flag("--json") {
        inspection_json(&report)
    } else {
        Ok(format!(
            "{}\n{}",
            format_verified(&verified),
            format_inspection_text(&report)
        ))
    }
}

fn parse_repository_url(option: &'static str, value: Option<&str>) -> Result<url::Url, OtaError> {
    let value = value.ok_or_else(|| OtaError::Missing(option.to_owned()))?;
    let parsed =
        url::Url::parse(value).map_err(|_| OtaError::InvalidOption(option, value.to_owned()))?;
    if !matches!(parsed.scheme(), "https" | "file") {
        return Err(OtaError::InvalidOption(
            option,
            format!("{value} (use https: or file:; plain http: is forbidden)"),
        ));
    }
    Ok(parsed)
}

fn verify_options() -> Vec<&'static str> {
    vec![
        "--bundle",
        "--trusted-root",
        "--metadata-url",
        "--targets-url",
        "--datastore",
        "--target",
        "--public-key",
        "--host-id",
        "--platform",
        "--app-id",
        "--channel",
        "--vm-abi",
        "--render-contract",
        "--minimum-release-sequence",
        "--allow-capability",
        "--previous",
    ]
}

fn verify_artifact(
    artifact: &BundleArtifact,
    public_key_bytes: &[u8; 32],
    args: &Options,
    minimum_release_sequence: u64,
) -> Result<VerifiedBundle, OtaError> {
    let manifest = &artifact.signed_manifest.manifest;
    let mut runtime = manifest.runtime.clone();
    if let Some(value) = args.one("--host-id")? {
        runtime.host_id = value.to_owned();
    }
    if let Some(value) = args.one("--vm-abi")? {
        runtime.vm_abi = parse_num("--vm-abi", value)?;
    }
    if let Some(value) = args.one("--render-contract")? {
        runtime.render_contract = parse_num("--render-contract", value)?;
    }
    let platform = args
        .one("--platform")?
        .map(parse_platform)
        .transpose()?
        .unwrap_or(manifest.platform);
    let app_id = args.one("--app-id")?.unwrap_or(&manifest.app_id).to_owned();
    let channel = args
        .one("--channel")?
        .unwrap_or(&manifest.channel)
        .to_owned();
    let min_sequence = args
        .one("--minimum-release-sequence")?
        .map(|value| parse_num("--minimum-release-sequence", value))
        .transpose()?
        .unwrap_or(minimum_release_sequence.max(manifest.release_sequence.saturating_sub(1)));
    let mut capabilities = BTreeMap::new();
    for value in args.repeated("--allow-capability") {
        let (id, version) = value
            .rsplit_once('=')
            .ok_or_else(|| OtaError::InvalidOption("--allow-capability", value.to_owned()))?;
        if capabilities
            .insert(id.to_owned(), parse_num("--allow-capability", version)?)
            .is_some()
        {
            return Err(OtaError::InvalidOption(
                "--allow-capability",
                format!("duplicate {id}"),
            ));
        }
    }
    let host = HostPolicy {
        app_id,
        platform,
        channel,
        runtime,
        minimum_release_sequence: min_sequence,
        allowed_capabilities: capabilities,
    };
    let verifying_key = VerifyingKey::from_bytes(public_key_bytes)
        .map_err(|_| OtaError::Invalid("invalid Ed25519 public key"))?;
    let trusted = [TrustedBundleKey {
        id: artifact.signed_manifest.key_id.clone(),
        key: verifying_key,
        valid_from_sequence: 0,
        revoked_at_sequence: None,
    }];
    verify_bundle(
        &artifact.signed_manifest,
        &trusted,
        &host,
        &artifact.program_bytes,
        &artifact.resources,
    )
    .map_err(Into::into)
}

/// Auditable OTA publication inspection summary (§10.5): the diff of a
/// verified candidate against a previous bundle (explicit `--previous`
/// on verify, or the channel's effective previous — last-known-good,
/// else baseline — on publish). Emitted as stable text lines by
/// default, or as one JSON object with `--json`.
#[derive(Debug, Serialize)]
struct InspectionReport {
    release_sequence: u64,
    previous_release_sequence: Option<u64>,
    classification: &'static str,
    templates_added: Vec<u32>,
    templates_removed: Vec<u32>,
    templates_changed: Vec<u32>,
    functions_added: Vec<u32>,
    functions_removed: Vec<u32>,
    functions_changed: Vec<u32>,
    capabilities_added: Vec<String>,
    capabilities_removed: Vec<String>,
    capabilities_changed: Vec<String>,
    storage_schema_version: u64,
    previous_storage_schema_version: Option<u64>,
    storage_migration: String,
    storage_transition: &'static str,
    storage_changed: bool,
    rollout_percent: Option<u8>,
    effective_rollout_percent: u8,
    previous_rollout_percent: Option<u8>,
    rollout_cohort: &'static str,
    previous_rollout_cohort: Option<&'static str>,
    rollout_changed: bool,
}

fn id_diff<T: PartialEq>(
    previous: &[T],
    candidate: &[T],
    key: impl Fn(&T) -> u32,
) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for item in candidate {
        let id = key(item);
        match previous.iter().find(|old| key(old) == id) {
            None => added.push(id),
            Some(old) if old != item => changed.push(id),
            Some(_) => {}
        }
    }
    for item in previous {
        let id = key(item);
        if !candidate.iter().any(|new| key(new) == id) {
            removed.push(id);
        }
    }
    added.sort_unstable();
    removed.sort_unstable();
    changed.sort_unstable();
    (added, removed, changed)
}

fn build_inspection(
    candidate: &BundleArtifact,
    previous: Option<&BundleArtifact>,
) -> Result<InspectionReport, OtaError> {
    let decode = |bytes: &[u8]| -> Result<PortableProgram, OtaError> {
        PortableProgram::decode(bytes)
            .map_err(|error| OtaError::Update(UpdateError::PortableProgram(error)))
    };
    let cand_program = decode(&candidate.program_bytes)?;
    let manifest = &candidate.signed_manifest.manifest;
    let (prev_program, prev_manifest) = match previous {
        Some(previous) => (
            Some(decode(&previous.program_bytes)?),
            Some(&previous.signed_manifest.manifest),
        ),
        None => (None, None),
    };

    let (templates_added, templates_removed, templates_changed) = match &prev_program {
        Some(prev) => id_diff(&prev.templates, &cand_program.templates, |t| t.id.0),
        None => (
            cand_program.templates.iter().map(|t| t.id.0).collect(),
            Vec::new(),
            Vec::new(),
        ),
    };
    let (functions_added, functions_removed, functions_changed) = match &prev_program {
        Some(prev) => id_diff(&prev.functions, &cand_program.functions, |f| f.id.0),
        None => (
            cand_program.functions.iter().map(|f| f.id.0).collect(),
            Vec::new(),
            Vec::new(),
        ),
    };

    let (mut capabilities_added, mut capabilities_removed, mut capabilities_changed) =
        (Vec::new(), Vec::new(), Vec::new());
    if let Some(prev_manifest) = prev_manifest {
        for cap in &manifest.required_capabilities {
            match prev_manifest
                .required_capabilities
                .iter()
                .find(|old| old.id == cap.id)
            {
                None => capabilities_added.push(cap.id.clone()),
                Some(old) if old.abi_version != cap.abi_version => capabilities_changed.push(
                    format!("{}:{}->{}", cap.id, old.abi_version, cap.abi_version),
                ),
                Some(_) => {}
            }
        }
        for old in &prev_manifest.required_capabilities {
            if !manifest
                .required_capabilities
                .iter()
                .any(|cap| cap.id == old.id)
            {
                capabilities_removed.push(old.id.clone());
            }
        }
    } else {
        capabilities_added = manifest
            .required_capabilities
            .iter()
            .map(|cap| cap.id.clone())
            .collect();
    }
    capabilities_added.sort();
    capabilities_removed.sort();
    capabilities_changed.sort();

    let storage_transition_label = match prev_manifest {
        None => "no-previous",
        Some(prev_manifest) => {
            match storage_transition(
                manifest.storage_schema_version,
                manifest.storage_migration,
                prev_manifest.storage_schema_version,
            ) {
                Ok(StorageTransition::Carry) => "carry",
                Ok(StorageTransition::Migratable) => "migratable",
                Ok(StorageTransition::ResetRequired) => "reset-required",
                Err(_) => "rejected-undeclared-change",
            }
        }
    };
    let storage_changed = prev_manifest.is_some_and(|prev| {
        prev.storage_schema_version != manifest.storage_schema_version
            || prev.storage_migration != manifest.storage_migration
    });
    let rollout_cohort = rollout_cohort_label(manifest.rollout_cohort()?);
    let previous_rollout_cohort = prev_manifest
        .map(BundleManifest::rollout_cohort)
        .transpose()?
        .map(rollout_cohort_label);
    let rollout_changed = prev_manifest.is_some_and(|prev| {
        prev.rollout_percent != manifest.rollout_percent
            || previous_rollout_cohort != Some(rollout_cohort)
    });

    let classification = match (previous, prev_manifest) {
        (None, _) => "initial",
        (Some(previous), Some(prev_manifest)) => {
            let identical = previous.program_bytes == candidate.program_bytes
                && prev_manifest.required_capabilities == manifest.required_capabilities
                && prev_manifest.storage_schema_version == manifest.storage_schema_version
                && prev_manifest.storage_migration == manifest.storage_migration
                && !rollout_changed;
            if identical {
                "identical"
            } else if manifest.release_sequence <= prev_manifest.release_sequence {
                "downgrade"
            } else {
                "upgrade"
            }
        }
        (Some(_), None) => unreachable!("previous manifest is present with previous"),
    };

    Ok(InspectionReport {
        release_sequence: manifest.release_sequence,
        previous_release_sequence: prev_manifest.map(|prev| prev.release_sequence),
        classification,
        templates_added,
        templates_removed,
        templates_changed,
        functions_added,
        functions_removed,
        functions_changed,
        capabilities_added,
        capabilities_removed,
        capabilities_changed,
        storage_schema_version: manifest.storage_schema_version,
        previous_storage_schema_version: prev_manifest.map(|prev| prev.storage_schema_version),
        storage_migration: manifest.storage_migration.label(),
        storage_transition: storage_transition_label,
        storage_changed,
        rollout_percent: manifest.rollout_percent,
        effective_rollout_percent: manifest.effective_rollout_percent(),
        previous_rollout_percent: prev_manifest.and_then(|prev| prev.rollout_percent),
        rollout_cohort,
        previous_rollout_cohort,
        rollout_changed,
    })
}

fn join_ids(ids: &[u32]) -> String {
    if ids.is_empty() {
        "-".to_owned()
    } else {
        ids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
    }
}

fn join_names(names: &[String]) -> String {
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn format_inspection_text(report: &InspectionReport) -> String {
    let previous = report
        .previous_release_sequence
        .map_or_else(|| "-".to_owned(), |sequence| sequence.to_string());
    let previous_storage = report
        .previous_storage_schema_version
        .map_or_else(|| "-".to_owned(), |version| version.to_string());
    let rollout = report
        .rollout_percent
        .map_or_else(|| "absent".to_owned(), |percent| percent.to_string());
    let previous_rollout = report
        .previous_rollout_percent
        .map_or_else(|| "-".to_owned(), |percent| percent.to_string());
    format!(
        "inspection release={} previous_release={} classification={}\n\
templates added={} removed={} changed={}\n\
functions added={} removed={} changed={}\n\
capabilities added={} removed={} changed={}\n\
storage version={} previous_version={} migration={} transition={} changed={}\n\
rollout percent={} effective_percent={} previous_percent={} changed={} cohort={} previous_cohort={}",
        report.release_sequence,
        previous,
        report.classification,
        join_ids(&report.templates_added),
        join_ids(&report.templates_removed),
        join_ids(&report.templates_changed),
        join_ids(&report.functions_added),
        join_ids(&report.functions_removed),
        join_ids(&report.functions_changed),
        join_names(&report.capabilities_added),
        join_names(&report.capabilities_removed),
        join_names(&report.capabilities_changed),
        report.storage_schema_version,
        previous_storage,
        report.storage_migration,
        report.storage_transition,
        report.storage_changed,
        rollout,
        report.effective_rollout_percent,
        previous_rollout,
        report.rollout_changed,
        report.rollout_cohort,
        report.previous_rollout_cohort.unwrap_or("-"),
    )
}

fn inspection_json(report: &InspectionReport) -> Result<String, OtaError> {
    serde_json::to_string(report).map_err(|_| OtaError::Channel("cannot encode inspection report"))
}

fn rollout_cohort_label(cohort: RolloutCohort) -> &'static str {
    match cohort {
        RolloutCohort::LegacyHostRelease => "legacy-host-release",
        RolloutCohort::InstallV1 => "install-v1",
    }
}

fn format_verified(value: &VerifiedBundle) -> String {
    let rollout = match value.rollout_percent {
        Some(percent) => percent.to_string(),
        None => "absent(100)".to_owned(),
    };
    format!(
        "verified release {} program {} rollout_percent={} storage_schema_version={} storage_migration={} rollout_cohort={}",
        value.release_sequence,
        hex_digest(value.program_digest),
        rollout,
        value.storage_schema_version,
        value.storage_migration.label(),
        rollout_cohort_label(value.rollout_cohort),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChannelIndex {
    schema_version: u16,
    channel: String,
    baseline: ArtifactRef,
    last_known_good: Option<ArtifactRef>,
    candidate: Option<ArtifactRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(Eq, PartialEq)]
struct ArtifactRef {
    digest: String,
    release_sequence: u64,
}

fn publish(args: &[String]) -> Result<String, OtaError> {
    let mut values = verify_options();
    values.extend([
        "--channel-dir",
        "--baseline",
        "--tuf-repo",
        "--targets-key",
        "--snapshot-key",
        "--timestamp-key",
        "--expires-at",
    ]);
    let args = Options::parse(args, &values, &["--confirm-candidate", "--json"])?;
    if args.one("--tuf-repo")?.is_some() {
        return publish_tuf(&args);
    }
    let tuf_options = [
        "--trusted-root",
        "--metadata-url",
        "--targets-url",
        "--datastore",
        "--target",
        "--targets-key",
        "--snapshot-key",
        "--timestamp-key",
        "--expires-at",
    ];
    let mut has_tuf_options = false;
    for option in tuf_options {
        has_tuf_options |= args.one(option)?.is_some();
    }
    if has_tuf_options {
        return Err(OtaError::Invalid(
            "TUF options require --tuf-repo for local repository publishing",
        ));
    }
    let directory = PathBuf::from(args.required("--channel-dir")?);
    let _lock = ChannelLock::acquire(&directory)?;
    let index_path = directory.join("channel.json");
    if args.flag("--confirm-candidate") {
        if args.values.keys().any(|option| option != "--channel-dir")
            || args.flags.iter().any(|flag| flag != "--confirm-candidate")
        {
            return Err(OtaError::Usage(
                "--confirm-candidate accepts only --channel-dir",
            ));
        }
        let mut index =
            load_index(&index_path)?.ok_or(OtaError::Channel("channel not initialized"))?;
        let candidate = index
            .candidate
            .take()
            .ok_or(OtaError::Channel("no candidate to confirm"))?;
        index.last_known_good = Some(candidate);
        let sequence = index
            .last_known_good
            .as_ref()
            .map_or(0, |value| value.release_sequence);
        save_index(&directory, &index)?;
        return Ok(format!(
            "confirmed release {sequence} as last-known-good after operator health confirmation"
        ));
    }

    let bundle_path = args.required_path("--bundle")?;
    let public = read_key(&args.required_path("--public-key")?)?;
    let bundle_bytes = read_limited(&bundle_path, nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES)?;
    let artifact = BundleArtifact::decode(&bundle_bytes)?;
    let current = load_index(&index_path)?;
    let floor = current.as_ref().map_or(0, |index| {
        index
            .last_known_good
            .as_ref()
            .map_or(index.baseline.release_sequence, |known_good| {
                known_good
                    .release_sequence
                    .max(index.baseline.release_sequence)
            })
    });
    let verified = verify_artifact(&artifact, &public, &args, floor)?;
    // An explicit --previous overrides the channel-implicit diff base;
    // load and verify it before any channel state is written.
    let explicit_previous = match args.path("--previous")? {
        Some(path) => {
            let previous = load_artifact(&path)?;
            verify_artifact(&previous, &public, &args, 0)?;
            Some(previous)
        }
        None => None,
    };
    let candidate = store_bundle(&directory, &bundle_bytes, verified.release_sequence)?;

    let (index, report_previous) = match current {
        Some(mut index) => {
            validate_index(&directory, &index)?;
            if index.channel != artifact.signed_manifest.manifest.channel {
                return Err(OtaError::Channel(
                    "bundle release channel differs from local channel",
                ));
            }
            if index.candidate.is_some() {
                return Err(OtaError::Channel(
                    "a candidate is already staged; confirm or roll it back first",
                ));
            }
            if args.path("--baseline")?.is_some() {
                return Err(OtaError::Channel(
                    "baseline cannot change after initialization",
                ));
            }
            let baseline_artifact = load_ref(&directory, &index.baseline)?;
            validate_artifact_pair(&baseline_artifact, &artifact)?;
            let previous_artifact = match &index.last_known_good {
                Some(known_good) => {
                    let known_good_artifact = load_ref(&directory, known_good)?;
                    validate_artifact_pair(&known_good_artifact, &artifact)?;
                    known_good_artifact
                }
                None => baseline_artifact,
            };
            index.candidate = Some(candidate);
            (index, Some(previous_artifact))
        }
        None => {
            let baseline_path = args
                .path("--baseline")?
                .ok_or_else(|| OtaError::Missing("--baseline on first publish".into()))?;
            let baseline_bytes =
                read_limited(&baseline_path, nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES)?;
            let baseline = BundleArtifact::decode(&baseline_bytes)?;
            let baseline_verified = verify_artifact(&baseline, &public, &args, 0)?;
            validate_artifact_pair(&baseline, &artifact)?;
            if baseline_verified.release_sequence >= verified.release_sequence {
                return Err(OtaError::Channel(
                    "candidate release sequence must exceed baseline",
                ));
            }
            let baseline_ref = store_bundle(
                &directory,
                &baseline_bytes,
                baseline_verified.release_sequence,
            )?;
            (
                ChannelIndex {
                    schema_version: 1,
                    channel: artifact.signed_manifest.manifest.channel.clone(),
                    baseline: baseline_ref,
                    last_known_good: None,
                    candidate: Some(candidate),
                },
                Some(baseline),
            )
        }
    };
    validate_index(&directory, &index)?;
    save_index(&directory, &index)?;
    let report = build_inspection(
        &artifact,
        explicit_previous.as_ref().or(report_previous.as_ref()),
    )?;
    if args.flag("--json") {
        inspection_json(&report)
    } else {
        Ok(format!(
            "staged release {} as local channel candidate\n{}",
            verified.release_sequence,
            format_inspection_text(&report)
        ))
    }
}

fn publish_tuf(args: &Options) -> Result<String, OtaError> {
    let forbidden = [
        "--channel-dir",
        "--baseline",
        "--confirm-candidate",
        "--metadata-url",
        "--targets-url",
        "--datastore",
        "--target",
    ];
    if forbidden
        .iter()
        .any(|option| args.one(option).is_ok_and(|value| value.is_some()) || args.flag(option))
    {
        return Err(OtaError::Invalid(
            "TUF publish options cannot be combined with channel or verify options",
        ));
    }
    let bundle = args.required_path("--bundle")?;
    let public = read_key(&args.required_path("--public-key")?)?;
    let root = args.required_path("--trusted-root")?;
    let repo = PathBuf::from(args.required("--tuf-repo")?);
    let targets = args.required_path("--targets-key")?;
    let snapshot = args.required_path("--snapshot-key")?;
    let timestamp = args.required_path("--timestamp-key")?;
    let expires = args.required("--expires-at")?;
    let bytes = read_limited(&bundle, nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES)?;
    let artifact = BundleArtifact::decode(&bytes)?;
    verify_artifact(&artifact, &public, args, 0)?;
    let previous = match args.path("--previous")? {
        Some(path) => {
            let previous = load_artifact(&path)?;
            verify_artifact(&previous, &public, args, 0)?;
            Some(previous)
        }
        None => None,
    };
    let report = build_inspection(&artifact, previous.as_ref())?;
    let target_name = bundle
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or(OtaError::Invalid("TUF bundle needs a UTF-8 file name"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| OtaError::Invalid("cannot initialize TUF publishing runtime"))?;
    runtime.block_on(publish_tuf_bundle_bytes(
        target_name,
        &bytes,
        root,
        &repo,
        targets,
        snapshot,
        timestamp,
        expires,
    ))?;
    if args.flag("--json") {
        inspection_json(&report)
    } else {
        Ok(format!(
            "published TUF repository at {}\n{}",
            repo.display(),
            format_inspection_text(&report)
        ))
    }
}

fn rollback(args: &[String]) -> Result<String, OtaError> {
    let args = Options::parse(args, &["--channel-dir"], &[])?;
    let directory = PathBuf::from(args.required("--channel-dir")?);
    let _lock = ChannelLock::acquire(&directory)?;
    let index_path = directory.join("channel.json");
    let mut index = load_index(&index_path)?.ok_or(OtaError::Channel("channel not initialized"))?;
    validate_index(&directory, &index)?;
    if let Some(candidate) = index.candidate.take() {
        let fallback = index
            .last_known_good
            .as_ref()
            .unwrap_or(&index.baseline)
            .release_sequence;
        save_index(&directory, &index)?;
        return Ok(format!(
            "rolled back candidate release {}; channel selects release {fallback}",
            candidate.release_sequence
        ));
    }
    if let Some(known_good) = index.last_known_good.take() {
        let baseline = index.baseline.release_sequence;
        save_index(&directory, &index)?;
        return Ok(format!(
            "rolled back last-known-good release {}; channel selects baseline release {baseline}",
            known_good.release_sequence
        ));
    }
    Err(OtaError::Channel("baseline is the only retained position"))
}

fn validate_artifact_pair(
    baseline: &BundleArtifact,
    candidate: &BundleArtifact,
) -> Result<(), OtaError> {
    let left = &baseline.signed_manifest.manifest;
    let right = &candidate.signed_manifest.manifest;
    if left.app_id != right.app_id
        || left.platform != right.platform
        || left.channel != right.channel
        || left.runtime != right.runtime
    {
        return Err(OtaError::Channel(
            "baseline and candidate host compatibility must match",
        ));
    }
    Ok(())
}

fn store_bundle(directory: &Path, bytes: &[u8], sequence: u64) -> Result<ArtifactRef, OtaError> {
    let digest = hex_digest(Sha256Digest::of(bytes));
    let path = directory.join("bundles").join(format!("{digest}.nxota"));
    if path.exists() {
        if read_limited(&path, nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES)? != bytes {
            return Err(OtaError::Channel("content-addressed bundle collision"));
        }
    } else {
        write_atomic(&path, bytes, false)?;
    }
    Ok(ArtifactRef {
        digest,
        release_sequence: sequence,
    })
}

fn load_ref(directory: &Path, reference: &ArtifactRef) -> Result<BundleArtifact, OtaError> {
    if reference.digest.len() != 64
        || !reference
            .digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(OtaError::Channel("invalid content reference"));
    }
    let path = directory
        .join("bundles")
        .join(format!("{}.nxota", reference.digest));
    let bytes = read_limited(&path, nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES)?;
    if hex_digest(Sha256Digest::of(&bytes)) != reference.digest {
        return Err(OtaError::Channel(
            "content-addressed bundle digest mismatch",
        ));
    }
    let artifact = BundleArtifact::decode(&bytes)?;
    if artifact.signed_manifest.manifest.release_sequence != reference.release_sequence {
        return Err(OtaError::Channel(
            "bundle sequence differs from channel index",
        ));
    }
    Ok(artifact)
}

fn validate_index(directory: &Path, index: &ChannelIndex) -> Result<(), OtaError> {
    if index.schema_version != 1 {
        return Err(OtaError::Channel("unsupported channel index version"));
    }
    let baseline = load_ref(directory, &index.baseline)?;
    if baseline.signed_manifest.manifest.channel != index.channel {
        return Err(OtaError::Channel("baseline channel differs from index"));
    }
    let mut previous = index.baseline.release_sequence;
    for reference in [&index.last_known_good, &index.candidate]
        .into_iter()
        .flatten()
    {
        if reference.release_sequence <= previous {
            return Err(OtaError::Channel(
                "retained release sequences are not increasing",
            ));
        }
        let artifact = load_ref(directory, reference)?;
        validate_artifact_pair(&baseline, &artifact)?;
        previous = reference.release_sequence;
    }
    Ok(())
}

fn load_index(path: &Path) -> Result<Option<ChannelIndex>, OtaError> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = read_limited(path, 1024 * 1024)?;
    let index: ChannelIndex = serde_json::from_slice(&bytes)
        .map_err(|_| OtaError::Channel("channel index is malformed"))?;
    if index.schema_version != 1 {
        return Err(OtaError::Channel("unsupported channel index version"));
    }
    Ok(Some(index))
}

fn save_index(directory: &Path, index: &ChannelIndex) -> Result<(), OtaError> {
    validate_index(directory, index)?;
    let bytes = serde_json::to_vec_pretty(index)
        .map_err(|_| OtaError::Channel("cannot encode channel index"))?;
    write_atomic(&directory.join("channel.json"), &bytes, true)
}

struct ChannelLock(PathBuf);

impl ChannelLock {
    fn acquire(directory: &Path) -> Result<Self, OtaError> {
        fs::create_dir_all(directory).map_err(|e| io_error(directory, e))?;
        let path = directory.join(".nexa-ota.lock");
        OpenOptions::new().write(true).create_new(true).open(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                OtaError::Channel("another channel write is active; remove a stale .nexa-ota.lock only after confirming no writer is running")
            } else { io_error(&path, error) }
        })?;
        Ok(Self(path))
    }
}

impl Drop for ChannelLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn write_atomic(path: &Path, bytes: &[u8], replace: bool) -> Result<(), OtaError> {
    let parent = output_parent(path);
    fs::create_dir_all(parent).map_err(|e| io_error(parent, e))?;
    if !replace && path.exists() {
        return Err(OtaError::Channel("output already exists"));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(OtaError::Invalid("invalid output name"))?;
    for _ in 0..32 {
        let temporary = parent.join(format!(
            ".{name}.tmp.{}.{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(io_error(&temporary, error)),
        };
        let result = (|| {
            file.write_all(bytes).map_err(|e| io_error(&temporary, e))?;
            file.sync_all().map_err(|e| io_error(&temporary, e))?;
            drop(file);
            if !replace && path.exists() {
                return Err(OtaError::Channel("output already exists"));
            }
            fs::rename(&temporary, path).map_err(|e| io_error(path, e))?;
            if let Ok(directory) = File::open(parent) {
                directory.sync_all().map_err(|e| io_error(parent, e))?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        return result;
    }
    Err(OtaError::Channel("cannot allocate atomic temporary file"))
}

fn output_parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn load_artifact(path: &Path) -> Result<BundleArtifact, OtaError> {
    BundleArtifact::decode(&read_limited(
        path,
        nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES,
    )?)
    .map_err(Into::into)
}

fn read_key(path: &Path) -> Result<[u8; 32], OtaError> {
    read_limited(path, 32)?
        .try_into()
        .map_err(|_| OtaError::Invalid("key file must contain 32 raw bytes"))
}

fn read_limited(path: &Path, max: usize) -> Result<Vec<u8>, OtaError> {
    let metadata = fs::metadata(path).map_err(|e| io_error(path, e))?;
    if metadata.len() > max as u64 {
        return Err(OtaError::Invalid("input exceeds size limit"));
    }
    let file = File::open(path).map_err(|e| io_error(path, e))?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error(path, e))?;
    if bytes.len() > max {
        return Err(OtaError::Invalid("input exceeds size limit"));
    }
    Ok(bytes)
}

fn io_error(path: &Path, error: std::io::Error) -> OtaError {
    OtaError::Io(path.to_owned(), error.to_string())
}

fn parse_storage_migration(value: Option<&str>) -> Result<StorageMigration, OtaError> {
    match value {
        None | Some("none") => Ok(StorageMigration::SameOrNewerCompatible),
        Some("reset") => Ok(StorageMigration::ResetRequired),
        Some(value) => match value.strip_prefix("from:") {
            Some(raw) if !raw.is_empty() => {
                let from = parse_num::<u64>("--storage-migration", raw).map_err(|_| {
                    OtaError::InvalidOption("--storage-migration", value.to_owned())
                })?;
                Ok(StorageMigration::MigratableFrom(from))
            }
            _ => Err(OtaError::InvalidOption(
                "--storage-migration",
                value.to_owned(),
            )),
        },
    }
}

fn parse_platform(value: &str) -> Result<Platform, OtaError> {
    match value {
        "ios" => Ok(Platform::Ios),
        "android" => Ok(Platform::Android),
        _ => Err(OtaError::InvalidOption("--platform", value.to_owned())),
    }
}

fn parse_num<T: std::str::FromStr>(option: &'static str, value: &str) -> Result<T, OtaError> {
    value
        .parse()
        .map_err(|_| OtaError::InvalidOption(option, value.to_owned()))
}

fn hex_digest(digest: Sha256Digest) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(64);
    for byte in digest.0 {
        result.push(HEX[(byte >> 4) as usize] as char);
        result.push(HEX[(byte & 15) as usize] as char);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_program::{Manifest, ResourceDescriptor, ResourceId, StateSchema, TypesAndConstants};
    use nexa_testkit::TempDir;

    fn portable(directory: &Path) -> PathBuf {
        portable_with_resources(directory, vec![])
    }

    fn portable_with_resources(directory: &Path, resources: Vec<ResourceDescriptor>) -> PathBuf {
        let program = PortableProgram {
            manifest: Manifest {
                app_identity: "dev.nexa.sample".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![],
                constants: vec![],
            },
            state_schema: StateSchema {
                slots: vec![],
                bindings: vec![],
            },
            templates: vec![],
            functions: vec![],
            capabilities: vec![],
            resources,
            source_map: None,
            extensions: vec![],
        };
        let path = directory.join("app.nxb");
        fs::write(&path, program.encode().expect("encode .nxb")).expect("write .nxb");
        path
    }

    fn resource_descriptor(id: u32, bytes: &[u8]) -> ResourceDescriptor {
        ResourceDescriptor {
            id: ResourceId(id),
            media_type: "application/octet-stream".into(),
            byte_length: bytes.len() as u64,
            sha256: Sha256Digest::of(bytes).0,
        }
    }

    fn keys(directory: &Path, seed: u8) -> (PathBuf, PathBuf) {
        let signing = SigningKey::from_bytes(&[seed; 32]);
        let secret = directory.join("secret.key");
        let public = directory.join("public.key");
        fs::write(secret.as_path(), [seed; 32]).expect("write secret");
        fs::write(public.as_path(), signing.verifying_key().to_bytes()).expect("write public");
        (secret, public)
    }

    fn build_args(program: &Path, secret: &Path, output: &Path, sequence: u64) -> Vec<String> {
        let raw = [
            "build".to_owned(),
            "--program".into(),
            program.display().to_string(),
            "--signing-key".into(),
            secret.display().to_string(),
            "--key-id".into(),
            "test-key".into(),
            "--release-sequence".into(),
            sequence.to_string(),
            "--platform".into(),
            "ios".into(),
            "--channel".into(),
            "staging".into(),
            "--host-id".into(),
            "test-host".into(),
            "--out".into(),
            output.display().to_string(),
        ];
        raw.into_iter().collect()
    }

    fn publish_args(bundle: &Path, public: &Path, channel: &Path) -> Vec<String> {
        [
            "publish".to_owned(),
            "--bundle".into(),
            bundle.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
            "--channel-dir".into(),
            channel.display().to_string(),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn source_image_parent_directory_requires_a_directory() {
        let temp = TempDir::new("nexa-source-image-parent");
        let assets = temp.path().join("assets");
        fs::write(&assets, b"not a directory").unwrap();
        assert!(matches!(
            require_real_source_image_dir(&assets),
            Err(OtaError::Compiler(message)) if message.contains("real directory")
        ));
        fs::remove_file(&assets).unwrap();
        fs::create_dir(&assets).unwrap();
        assert!(require_real_source_image_dir(&assets).is_ok());
    }

    #[test]
    fn build_rejects_parameterized_navigation_links_from_source_and_program() {
        let directory = TempDir::new("nexa-ota-route-arguments");
        let source = r#"app RouteArgumentBoundary {
            screen Home { NavigationLink(destination: Detail(7)) { Text("Open") } }
            screen Detail(orderId: Int32) { Text(orderId) }
            NavigationStack(root: Home)
        }"#;
        let source_file = directory.path().join("App.nx");
        fs::write(&source_file, source).expect("write source");
        let program_file = directory.path().join("App.nxb");
        let program = nexa_compiler::compile_portable(source)
            .expect("legacy program can encode a destination argument");
        fs::write(&program_file, program.encode().expect("encode .nxb")).expect("write .nxb");
        let missing_key = directory.path().join("not-present.seed");
        let bundle_file = directory.path().join("release.nxota");

        for (flag, input) in [("--source", &source_file), ("--program", &program_file)] {
            let mut args = build_args(input, &missing_key, &bundle_file, 1);
            args[1] = flag.to_owned();
            let error = execute(&args).expect_err("must not sign a route with dropped arguments");
            assert!(
                error.to_string().contains(
                    "portable release cannot deliver NavigationLink destination arguments"
                ),
                "{flag}: {error}"
            );
            assert!(!bundle_file.exists(), "{flag} wrote a bundle");
        }

        let fixed_source = source.replace("Detail(7)", "Detail").replace(
            "Detail(orderId: Int32) { Text(orderId) }",
            "Detail { Text(\"Details\") }",
        );
        fs::write(&source_file, fixed_source).expect("write argument-free link");
        let (key, _) = keys(directory.path(), 42);
        let mut args = build_args(&source_file, &key, &bundle_file, 1);
        args[1] = "--source".to_owned();
        execute(&args).expect("argument-free links can still be signed");
        assert!(bundle_file.is_file());
    }

    #[test]
    fn build_verify_publish_health_confirmation_and_rollback_are_local() {
        let temp = TempDir::new("nexa-ota-cli-local");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 44);
        let baseline = temp.path().join("baseline.nxota");
        let built = execute(&build_args(&program, &secret, &baseline, 1)).unwrap();
        let public_hex = fs::read(&public)
            .expect("read public key")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert!(built.contains(&format!("trusted key: test-key={public_hex}")));
        let verify = [
            "verify".to_owned(),
            "--bundle".into(),
            baseline.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ];
        assert!(execute(&verify).unwrap().contains("verified release 1"));
        let candidate = temp.path().join("candidate.nxota");
        execute(&build_args(&program, &secret, &candidate, 2)).unwrap();
        let channel = temp.path().join("channel");
        let mut publish = publish_args(&candidate, &public, &channel);
        publish.extend(["--baseline".to_owned(), baseline.display().to_string()]);
        assert!(execute(&publish).unwrap().contains("staged release 2"));
        let index = load_index(&channel.join("channel.json")).unwrap().unwrap();
        assert_eq!(index.baseline.release_sequence, 1);
        assert_eq!(
            index.candidate.as_ref().map(|item| item.release_sequence),
            Some(2)
        );
        let confirm = [
            "publish".to_owned(),
            "--confirm-candidate".into(),
            "--channel-dir".into(),
            channel.display().to_string(),
        ];
        assert!(execute(&confirm).unwrap().contains("confirmed release 2"));
        assert!(
            execute(&[
                "rollback".into(),
                "--channel-dir".into(),
                channel.display().to_string()
            ])
            .unwrap()
            .contains("baseline release 1")
        );
        let index = load_index(&channel.join("channel.json")).unwrap().unwrap();
        assert_eq!(index.last_known_good, None);
        assert_eq!(index.candidate, None);
    }

    #[test]
    fn build_threads_rollout_and_storage_flags_into_signed_manifest_and_verify_prints_them() {
        let temp = TempDir::new("nexa-ota-rollout-storage");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 45);
        let bundle = temp.path().join("rollout.nxota");
        let mut args = build_args(&program, &secret, &bundle, 7);
        args.extend([
            "--rollout-percent".to_owned(),
            "25".to_owned(),
            "--storage-schema-version".to_owned(),
            "5".to_owned(),
            "--storage-migration".to_owned(),
            "from:2".to_owned(),
        ]);
        execute(&args).expect("build with rollout/storage flags");
        let artifact = BundleArtifact::decode(&fs::read(&bundle).expect("read bundle"))
            .expect("bundle decodes");
        let manifest = &artifact.signed_manifest.manifest;
        assert_eq!(manifest.rollout_percent, Some(25));
        assert_eq!(manifest.storage_schema_version, 5);
        assert_eq!(
            manifest.storage_migration,
            nexa_updates::StorageMigration::MigratableFrom(2)
        );

        let verify = execute(&[
            "verify".to_owned(),
            "--bundle".into(),
            bundle.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ])
        .expect("verify succeeds");
        assert!(verify.contains("verified release 7"), "{verify}");
        assert!(verify.contains("rollout_percent=25"), "{verify}");
        assert!(verify.contains("storage_schema_version=5"), "{verify}");
        assert!(verify.contains("storage_migration=from:2"), "{verify}");

        // Reset form round-trips through build and verify as well.
        let reset_bundle = temp.path().join("reset.nxota");
        let mut args = build_args(&program, &secret, &reset_bundle, 8);
        args.extend([
            "--storage-schema-version".to_owned(),
            "9".to_owned(),
            "--storage-migration".to_owned(),
            "reset".to_owned(),
        ]);
        execute(&args).expect("build reset bundle");
        let verify = execute(&[
            "verify".to_owned(),
            "--bundle".into(),
            reset_bundle.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ])
        .expect("verify reset bundle");
        assert!(verify.contains("rollout_percent=absent(100)"), "{verify}");
        assert!(verify.contains("storage_migration=reset"), "{verify}");
    }

    #[test]
    fn install_cohort_is_explicit_and_reported_as_a_signed_policy_change() {
        let temp = TempDir::new("nexa-ota-install-cohort");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 45);
        let baseline = temp.path().join("legacy.nxota");
        let candidate = temp.path().join("install.nxota");

        let legacy = ["--vm-abi", "13", "--rollout-percent", "25"];
        let mut args = build_args(&program, &secret, &baseline, 7);
        args.extend(legacy.map(str::to_owned));
        execute(&args).expect("build legacy cohort");

        for (incomplete, missing) in [
            (["--vm-abi", "13"], "--rollout-percent"),
            (["--rollout-percent", "25"], "--vm-abi"),
        ] {
            let mut args = build_args(&program, &secret, &candidate, 8);
            args.push("--install-cohort".to_owned());
            args.extend(incomplete.map(str::to_owned));
            let error = execute(&args).unwrap_err().to_string();
            assert!(error.contains(missing), "{error}");
            assert!(!candidate.exists());
        }

        let mut args = build_args(&program, &secret, &candidate, 8);
        args.push("--install-cohort".to_owned());
        args.extend(legacy.map(str::to_owned));
        execute(&args).expect("build install cohort");
        let manifest = load_artifact(&candidate).unwrap().signed_manifest.manifest;
        assert_eq!(
            manifest.schema_version,
            BundleManifest::INSTALL_COHORT_SCHEMA_VERSION
        );
        assert_eq!(manifest.runtime.vm_abi, 13);
        assert_eq!(manifest.rollout_cohort().unwrap(), RolloutCohort::InstallV1);

        let json = execute(&verify_args(
            &candidate,
            &public,
            Some(&baseline),
            true,
            &[],
        ))
        .expect("verify install cohort upgrade");
        let report: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(report["classification"], "upgrade");
        assert_eq!(report["rollout_cohort"], "install-v1");
        assert_eq!(report["previous_rollout_cohort"], "legacy-host-release");
        assert_eq!(report["rollout_changed"], true);
    }

    #[test]
    fn build_rejects_invalid_rollout_and_storage_flags_before_signing() {
        let temp = TempDir::new("nexa-ota-rollout-invalid");
        let program = portable(temp.path());
        let (secret, _public) = keys(temp.path(), 46);

        // Percent above 100.
        let out = temp.path().join("bad-percent.nxota");
        let mut args = build_args(&program, &secret, &out, 7);
        args.extend(["--rollout-percent".to_owned(), "101".to_owned()]);
        let error = execute(&args).unwrap_err().to_string();
        assert!(error.contains("--rollout-percent"), "{error}");
        assert!(
            !out.exists(),
            "invalid percent must fail before signing/output"
        );

        // Unparseable and unknown migration forms.
        for (index, value) in [(0usize, "sideways"), (1, "from:"), (2, "from:x")] {
            let out = temp.path().join(format!("bad-migration-{index}.nxota"));
            let mut args = build_args(&program, &secret, &out, 7);
            args.extend(["--storage-migration".to_owned(), value.to_owned()]);
            let error = execute(&args).unwrap_err().to_string();
            assert!(error.contains("--storage-migration"), "{error}");
            assert!(
                !out.exists(),
                "invalid migration must fail before signing/output"
            );
        }

        // Migration source not below the declared candidate version.
        let out = temp.path().join("bad-from.nxota");
        let mut args = build_args(&program, &secret, &out, 7);
        args.extend([
            "--storage-schema-version".to_owned(),
            "2".to_owned(),
            "--storage-migration".to_owned(),
            "from:2".to_owned(),
        ]);
        assert!(execute(&args).is_err());
        assert!(
            !out.exists(),
            "invalid from-version must fail before signing/output"
        );
    }

    #[test]
    fn build_bundles_exact_descriptor_resources_with_verified_digests() {
        let temp = TempDir::new("nexa-ota-resources");
        let first = b"first resource";
        let second = b"second resource";
        let program = portable_with_resources(
            temp.path(),
            vec![
                resource_descriptor(9, second),
                resource_descriptor(4, first),
            ],
        );
        let first_path = temp.path().join("first=payload.bin");
        let second_path = temp.path().join("second.bin");
        fs::write(&first_path, first).expect("write first payload");
        fs::write(&second_path, second).expect("write second payload");
        let (secret, public) = keys(temp.path(), 71);
        let bundle_path = temp.path().join("resources.nxota");
        let mut args = build_args(&program, &secret, &bundle_path, 3);
        args.extend([
            "--resource".into(),
            format!("9={}", second_path.display()),
            "--resource".into(),
            format!("4={}", first_path.display()),
        ]);
        execute(&args).expect("build signed resource bundle");

        let artifact = load_artifact(&bundle_path).expect("decode bundle");
        assert_eq!(artifact.resources.len(), 2);
        assert_eq!(artifact.resources["resource-4"], first);
        assert_eq!(artifact.resources["resource-9"], second);
        assert_eq!(
            artifact
                .signed_manifest
                .manifest
                .resources
                .iter()
                .map(|resource| (resource.id.as_str(), resource.size, resource.sha256))
                .collect::<Vec<_>>(),
            vec![
                ("resource-4", first.len() as u64, Sha256Digest::of(first)),
                ("resource-9", second.len() as u64, Sha256Digest::of(second)),
            ]
        );

        let verify = [
            "verify".to_owned(),
            "--bundle".into(),
            bundle_path.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ];
        assert!(execute(&verify).unwrap().contains("verified release 3"));
    }

    #[test]
    fn build_rejects_resource_set_size_and_digest_mismatches_before_output() {
        let temp = TempDir::new("nexa-ota-resource-rejections");
        let expected = b"expected resource";
        let program = portable_with_resources(temp.path(), vec![resource_descriptor(12, expected)]);
        let (secret, _) = keys(temp.path(), 83);
        let provided = temp.path().join("provided.bin");
        let build = |input: Option<&str>, file_bytes: &[u8], name: &str| {
            fs::write(&provided, file_bytes).expect("write resource input");
            let output = temp.path().join(name);
            let mut args = build_args(&program, &secret, &output, 4);
            if let Some(input) = input {
                args.extend(["--resource".into(), input.to_owned()]);
            }
            let result = execute(&args);
            assert!(
                !output.exists(),
                "invalid resources must fail before signing output"
            );
            result
        };

        assert!(matches!(
            build(None, expected, "missing.nxota"),
            Err(OtaError::Invalid(
                "--resource inputs must exactly match the .nxb resource descriptor set"
            ))
        ));
        let extra = format!("13={}", provided.display());
        assert!(matches!(
            build(Some(&extra), expected, "extra.nxota"),
            Err(OtaError::Invalid(
                "--resource inputs must exactly match the .nxb resource descriptor set"
            ))
        ));
        let duplicate = format!("12={}", provided.display());
        let duplicate_result = {
            fs::write(&provided, expected).expect("write matching payload");
            let output = temp.path().join("duplicate.nxota");
            let mut args = build_args(&program, &secret, &output, 5);
            args.extend([
                "--resource".into(),
                duplicate.clone(),
                "--resource".into(),
                duplicate,
            ]);
            let result = execute(&args);
            assert!(!output.exists());
            result
        };
        assert!(matches!(
            duplicate_result,
            Err(OtaError::InvalidOption("--resource", _))
        ));
        let correct_id = format!("12={}", provided.display());
        assert!(matches!(
            build(Some(&correct_id), b"wrong length", "size.nxota"),
            Err(OtaError::Invalid(
                "resource byte length differs from .nxb descriptor"
            ))
        ));

        let wrong_digest_program = portable_with_resources(
            temp.path(),
            vec![ResourceDescriptor {
                id: ResourceId(12),
                media_type: "application/octet-stream".into(),
                byte_length: expected.len() as u64,
                sha256: Sha256Digest::of(b"different bytes").0,
            }],
        );
        fs::write(&provided, expected).expect("write size-correct payload");
        let output = temp.path().join("digest.nxota");
        let mut args = build_args(&wrong_digest_program, &secret, &output, 6);
        args.extend(["--resource".into(), correct_id]);
        assert!(matches!(
            execute(&args),
            Err(OtaError::Invalid(
                "resource SHA-256 differs from .nxb descriptor"
            ))
        ));
        assert!(!output.exists());
    }

    #[test]
    fn candidate_confirmation_rejects_ignored_compatibility_options() {
        let temp = TempDir::new("nexa-ota-confirm-options");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 52);
        let baseline = temp.path().join("baseline.nxota");
        let candidate = temp.path().join("candidate.nxota");
        execute(&build_args(&program, &secret, &baseline, 1)).unwrap();
        execute(&build_args(&program, &secret, &candidate, 2)).unwrap();
        let channel = temp.path().join("channel");
        let mut publish = publish_args(&candidate, &public, &channel);
        publish.extend(["--baseline".into(), baseline.display().to_string()]);
        execute(&publish).unwrap();

        let error = execute(&[
            "publish".into(),
            "--confirm-candidate".into(),
            "--channel-dir".into(),
            channel.display().to_string(),
            "--channel".into(),
            "other-channel".into(),
        ])
        .unwrap_err();
        assert!(matches!(
            error,
            OtaError::Usage("--confirm-candidate accepts only --channel-dir")
        ));
        let index = load_index(&channel.join("channel.json")).unwrap().unwrap();
        assert_eq!(
            index.candidate.as_ref().map(|value| value.release_sequence),
            Some(2)
        );
    }

    #[test]
    fn verify_accepts_complete_tuf_options_and_rejects_partial_or_mixed_sets() {
        let temp = TempDir::new("nexa-ota-cli-tuf-verify");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexa-updates/tests/data/consistent-snapshots");
        let root = fixture.join("metadata/1.root.json");
        let pubkey = temp.path().join("public.key");
        fs::write(
            &pubkey,
            SigningKey::from_bytes(&[7; 32]).verifying_key().to_bytes(),
        )
        .expect("write public key");
        let metadata_url = url::Url::from_directory_path(fixture.join("metadata")).unwrap();
        let targets_url = url::Url::from_directory_path(fixture.join("targets")).unwrap();
        let tuf_verify = [
            "verify".to_owned(),
            "--trusted-root".into(),
            root.display().to_string(),
            "--metadata-url".into(),
            metadata_url.to_string(),
            "--targets-url".into(),
            targets_url.to_string(),
            "--datastore".into(),
            temp.path().join("tuf-state").display().to_string(),
            "--target".into(),
            "data1.txt".into(),
            "--public-key".into(),
            pubkey.display().to_string(),
        ];
        let error = execute(&tuf_verify).unwrap_err().to_string();
        assert!(error.contains("bundle artifact magic"), "{error}");
        let http_error =
            parse_repository_url("--metadata-url", Some("http://example.test/metadata"))
                .unwrap_err()
                .to_string();
        assert!(http_error.contains("plain http: is forbidden"));
        assert!(
            parse_repository_url("--metadata-url", Some("https://example.test/metadata")).is_ok()
        );

        let partial = [
            "verify".to_owned(),
            "--trusted-root".into(),
            root.display().to_string(),
        ];
        assert!(
            execute(&partial)
                .unwrap_err()
                .to_string()
                .contains("TUF verification requires")
        );

        let mixed = [
            "verify".to_owned(),
            "--bundle".into(),
            "unused".into(),
            "--trusted-root".into(),
            root.display().to_string(),
        ];
        assert!(
            execute(&mixed)
                .unwrap_err()
                .to_string()
                .contains("cannot be combined")
        );
    }

    #[test]
    fn first_publish_requires_baseline_and_candidate_rolls_back_first() {
        let temp = TempDir::new("nexa-ota-cli-rollback");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 45);
        let baseline = temp.path().join("baseline.nxota");
        execute(&build_args(&program, &secret, &baseline, 1)).unwrap();
        let candidate = temp.path().join("candidate.nxota");
        execute(&build_args(&program, &secret, &candidate, 2)).unwrap();
        let channel = temp.path().join("channel");
        assert!(matches!(
            execute(&publish_args(&candidate, &public, &channel)),
            Err(OtaError::Missing(_))
        ));
        let mut publish = publish_args(&candidate, &public, &channel);
        publish.extend(["--baseline".into(), baseline.display().to_string()]);
        execute(&publish).unwrap();
        assert!(
            execute(&[
                "rollback".into(),
                "--channel-dir".into(),
                channel.display().to_string()
            ])
            .unwrap()
            .contains("rolled back candidate release 2")
        );
        let index = load_index(&channel.join("channel.json")).unwrap().unwrap();
        assert_eq!(index.candidate, None);
        assert_eq!(index.baseline.release_sequence, 1);
    }

    #[test]
    fn channel_publish_rejects_tuf_repository_options_without_tuf_repo() {
        let temp = TempDir::new("nexa-ota-cli-tuf-options");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 50);
        let candidate = temp.path().join("candidate.nxota");
        execute(&build_args(&program, &secret, &candidate, 2)).unwrap();
        let channel = temp.path().join("channel");
        let mut args = publish_args(&candidate, &public, &channel);
        args.extend(["--baseline".into(), candidate.display().to_string()]);
        args.extend(["--targets-key".into(), "ignored.pem".into()]);
        assert!(matches!(
            execute(&args),
            Err(OtaError::Invalid(
                "TUF options require --tuf-repo for local repository publishing"
            ))
        ));
        assert!(!channel.exists());
    }

    #[test]
    fn tuf_publish_writes_verifiable_repository_and_rejects_bad_keys_atomically() {
        let temp = TempDir::new("nexa-ota-tuf-publish");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 49);
        let bundle = temp.path().join("release.nxota");
        execute(&build_args(&program, &secret, &bundle, 1)).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tuf-publish");
        let root = fixtures.join("root.json");
        let role_key = fixtures.join("role-key.pem");
        let repo = temp.path().join("repository");
        let args = [
            "publish".into(),
            "--bundle".into(),
            bundle.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
            "--tuf-repo".into(),
            repo.display().to_string(),
            "--trusted-root".into(),
            root.display().to_string(),
            "--targets-key".into(),
            role_key.display().to_string(),
            "--snapshot-key".into(),
            role_key.display().to_string(),
            "--timestamp-key".into(),
            role_key.display().to_string(),
            "--expires-at".into(),
            "2999-01-01T00:00:00Z".into(),
        ];
        assert!(execute(&args).unwrap().contains("published TUF repository"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let metadata = url::Url::from_directory_path(repo.join("metadata")).unwrap();
        let targets = url::Url::from_directory_path(repo.join("targets")).unwrap();
        let datastore = temp.path().join("tuf-state");
        fs::create_dir(&datastore).unwrap();
        let verified = runtime
            .block_on(verify_tuf_bundle_target(
                &fs::read(&root).unwrap(),
                metadata,
                targets,
                datastore,
                "release.nxota",
            ))
            .unwrap();
        assert_eq!(verified, fs::read(&bundle).unwrap());

        let failed_repo = temp.path().join("failed-repository");
        let mut bad = args.to_vec();
        let slot = bad
            .iter()
            .position(|value| value == &role_key.display().to_string())
            .unwrap();
        bad[slot] = temp.path().join("missing-key.pem").display().to_string();
        let repo_arg_slot = bad.iter().position(|value| value == "--tuf-repo").unwrap() + 1;
        bad[repo_arg_slot] = failed_repo.display().to_string();
        assert!(execute(&bad).is_err());
        assert!(!failed_repo.exists());

        let invalid_key = temp.path().join("invalid-key.pem");
        fs::write(&invalid_key, b"not a PEM key").unwrap();
        let invalid_repo = temp.path().join("invalid-key-repository");
        let mut invalid = args.to_vec();
        let repo_arg_slot = invalid
            .iter()
            .position(|value| value == "--tuf-repo")
            .unwrap()
            + 1;
        invalid[repo_arg_slot] = invalid_repo.display().to_string();
        for option in ["--targets-key", "--snapshot-key", "--timestamp-key"] {
            let key_slot = invalid.iter().position(|value| value == option).unwrap() + 1;
            invalid[key_slot] = invalid_key.display().to_string();
        }
        assert!(execute(&invalid).is_err());
        assert!(!invalid_repo.exists());
    }

    #[test]
    fn tuf_publish_can_use_an_already_verified_bundle_snapshot() {
        let temp = TempDir::new("nexa-ota-tuf-snapshot");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 50);
        let bundle = temp.path().join("release.nxota");
        execute(&build_args(&program, &secret, &bundle, 1)).unwrap();
        let snapshot = fs::read(&bundle).unwrap();
        execute(&[
            "verify".into(),
            "--bundle".into(),
            bundle.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ])
        .unwrap();
        fs::remove_file(&bundle).unwrap();

        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tuf-publish");
        let root = fixtures.join("root.json");
        let role_key = fixtures.join("role-key.pem");
        let repo = temp.path().join("repository");
        let datastore = temp.path().join("tuf-state");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(publish_tuf_bundle_bytes(
                "release.nxota",
                &snapshot,
                &root,
                &repo,
                &role_key,
                &role_key,
                &role_key,
                "2999-01-01T00:00:00Z",
            ))
            .unwrap();
        fs::create_dir(&datastore).unwrap();
        let verified = runtime
            .block_on(verify_tuf_bundle_target(
                &fs::read(&root).unwrap(),
                url::Url::from_directory_path(repo.join("metadata")).unwrap(),
                url::Url::from_directory_path(repo.join("targets")).unwrap(),
                datastore,
                "release.nxota",
            ))
            .unwrap();
        assert_eq!(verified, snapshot);
        assert!(!bundle.exists());
        assert!(!repo.join(".verified-target").exists());
    }

    #[test]
    fn source_build_compiles_supported_subset_and_rejects_unsupported_source_without_artifact() {
        let temp = TempDir::new("nexa-ota-cli-source");
        let (secret, public) = keys(temp.path(), 47);
        let source = temp.path().join("App.nx");
        fs::write(
            &source,
            "app Counter { state count: Int32 = 0\n Text(count)\n}",
        )
        .unwrap();
        let output = temp.path().join("source.nxota");
        let mut args = build_args(&source, &secret, &output, 3);
        let source_slot = args.iter().position(|value| value == "--program").unwrap();
        args[source_slot] = "--source".into();
        assert!(execute(&args).unwrap().contains("built signed OTA bundle"));
        let artifact = load_artifact(&output).unwrap();
        let verify = [
            "verify".to_owned(),
            "--bundle".into(),
            output.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ];
        assert!(execute(&verify).unwrap().contains("verified release 3"));
        assert!(artifact.program_bytes.starts_with(b"NXB"));

        fs::write(
            &source,
            "app Unsupported { Image(url: \"https://example.com/a.png\", description: \"a\").sharedElement(id: \"hero\") }",
        )
        .unwrap();
        let rejected = temp.path().join("unsupported.nxota");
        let mut args = build_args(&source, &secret, &rejected, 4);
        let source_slot = args.iter().position(|value| value == "--program").unwrap();
        args[source_slot] = "--source".into();
        let error = execute(&args);
        assert!(
            matches!(error, Err(OtaError::Compiler(_))),
            "unexpected OTA result: {error:?}"
        );
        assert!(!rejected.exists());
    }

    #[test]
    fn source_build_packages_referenced_images_into_the_signed_resource_set() {
        let temp = TempDir::new("nexa-ota-source-image");
        let image_directory = temp.path().join("assets/images");
        fs::create_dir_all(&image_directory).expect("create app image directory");
        let image: &[u8] = b"\x89PNG\r\n\x1a\nportable-image-payload";
        fs::write(image_directory.join("hero.png"), image).expect("write app image");
        let source = temp.path().join("App.nx");
        fs::write(
            &source,
            "app ImageOTA { Image(asset: \"hero.png\", description: \"Hero\", fit: Fill) }",
        )
        .expect("write image app");
        let (secret, public) = keys(temp.path(), 52);
        let output = temp.path().join("image.nxota");
        let mut args = build_args(&source, &secret, &output, 5);
        let source_slot = args.iter().position(|value| value == "--program").unwrap();
        args[source_slot] = "--source".into();
        execute(&args).expect("build signed image OTA bundle");

        let artifact = load_artifact(&output).expect("decode image bundle");
        let program = PortableProgram::decode(&artifact.program_bytes).expect("decode image .nxb");
        assert_eq!(program.manifest.minimum_runtime_abi, 4);
        assert_eq!(program.resources.len(), 1);
        let resource_id = nexa_compiler::portable_image_resource_id("ImageOTA", "hero.png").0;
        assert_eq!(
            artifact.resources[&format!("resource-{resource_id}")],
            image
        );
        assert_eq!(
            program.resources[0].sha256,
            Sha256Digest::of(image).0,
            "portable descriptor and signed payload digest must agree"
        );
        let verify = [
            "verify".to_owned(),
            "--bundle".into(),
            output.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ];
        assert!(execute(&verify).unwrap().contains("verified release 5"));

        fs::remove_file(image_directory.join("hero.png")).expect("remove referenced image");
        let missing = temp.path().join("missing-image.nxota");
        let mut missing_args = build_args(&source, &secret, &missing, 6);
        let source_slot = missing_args
            .iter()
            .position(|value| value == "--program")
            .unwrap();
        missing_args[source_slot] = "--source".into();
        assert!(execute(&missing_args).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn source_build_packages_placeholder_and_reachable_component_images() {
        let temp = TempDir::new("nexa-ota-component-images");
        let image_directory = temp.path().join("assets/images");
        fs::create_dir_all(&image_directory).expect("create app image directory");
        let placeholder = b"\x89PNG\r\n\x1a\nplaceholder";
        let primary = b"\x89PNG\r\n\x1a\nprimary";
        fs::write(image_directory.join("fallback.png"), placeholder).unwrap();
        fs::write(image_directory.join("primary.png"), primary).unwrap();
        let source = temp.path().join("App.nx");
        let app = r#"component Feed() { Card() }
component Card() {
    Column {
        Image(asset: "primary.png", description: "Primary")
        Image(url: "https://example.com/image.png", placeholder: "fallback.png", description: "Remote")
    }
}
component Unused() { Image(asset: "never_loaded.png", description: "Unused") }
app ImageOTA { Feed() }
"#;
        fs::write(&source, app).unwrap();
        let (secret, _) = keys(temp.path(), 52);
        let build = |name| {
            let output = temp.path().join(name);
            let mut args = build_args(&source, &secret, &output, 5);
            let source_slot = args.iter().position(|value| value == "--program").unwrap();
            args[source_slot] = "--source".into();
            (execute(&args), output)
        };
        let (result, output) = build("with-placeholder.nxota");
        result.expect("package both real images");
        let artifact = load_artifact(&output).unwrap();
        let program = PortableProgram::decode(&artifact.program_bytes).unwrap();
        assert_eq!(program.resources.len(), 2);
        assert_eq!(artifact.resources.len(), 2);
        let fallback_id = nexa_compiler::portable_image_resource_id("ImageOTA", "fallback.png");
        let primary_id = nexa_compiler::portable_image_resource_id("ImageOTA", "primary.png");
        for (resource_id, bytes) in [
            (fallback_id, placeholder.as_slice()),
            (primary_id, primary.as_slice()),
        ] {
            let descriptor = program
                .resources
                .iter()
                .find(|descriptor| descriptor.id == resource_id)
                .expect("asset descriptor");
            let key = format!("resource-{}", resource_id.0);
            assert_eq!(descriptor.sha256, Sha256Digest::of(bytes).0);
            assert_eq!(artifact.resources[&key], bytes);
        }
        let nodes = &program.templates[0].nodes;
        let remote = nodes
            .iter()
            .find(|node| {
                node.kind == nexa_program::BuiltinNodeKind::Image && !node.child_slots.is_empty()
            })
            .expect("remote image has a placeholder slot");
        let fallback = nodes
            .iter()
            .find(|node| node.id == remote.child_slots[0][0])
            .expect("placeholder slot resolves");
        assert_eq!(fallback.kind, nexa_program::BuiltinNodeKind::Image);
        let Some(nexa_program::TypedNodeValue::Constant(index)) = fallback.arguments.first() else {
            panic!("placeholder must use its packaged resource key");
        };
        assert_eq!(
            program.types_and_constants.constants[*index as usize],
            nexa_program::Constant::String(format!("resource-{}", fallback_id.0))
        );

        fs::remove_file(image_directory.join("fallback.png")).unwrap();
        let (missing, missing_output) = build("without-placeholder.nxota");
        assert!(
            matches!(missing, Err(OtaError::Compiler(message)) if message.contains("fallback.png"))
        );
        assert!(!missing_output.exists());

        fs::write(image_directory.join("fallback.gif"), b"GIF89a").unwrap();
        fs::write(&source, app.replace("fallback.png", "fallback.gif")).unwrap();
        let (unsupported, unsupported_output) = build("unsupported-placeholder.nxota");
        assert!(matches!(
            unsupported,
            Err(OtaError::Invalid(
                "portable image asset must use a .png, .jpg, .jpeg, or .webp extension"
            ))
        ));
        assert!(!unsupported_output.exists());
    }

    #[test]
    fn bad_program_and_bad_key_are_rejected_without_output() {
        let temp = TempDir::new("nexa-ota-cli-invalid");
        let (secret, _) = keys(temp.path(), 46);
        let bad = temp.path().join("bad.nxb");
        fs::write(&bad, b"not a program").unwrap();
        let output = temp.path().join("bad.nxota");
        assert!(execute(&build_args(&bad, &secret, &output, 1)).is_err());
        assert!(!output.exists());
        let program = portable(temp.path());
        fs::write(&secret, [0u8; 31]).unwrap();
        assert!(execute(&build_args(&program, &secret, &output, 1)).is_err());
        assert!(!output.exists());
    }

    #[test]
    fn relative_output_uses_current_directory_as_parent() {
        assert_eq!(output_parent(Path::new("out.nxota")), Path::new("."));
        assert_eq!(
            output_parent(Path::new("build/out.nxota")),
            Path::new("build")
        );
    }

    #[test]
    fn source_build_rejects_image_bytes_with_mismatched_magic() {
        let temp = TempDir::new("nexa-ota-image-magic");
        let image_directory = temp.path().join("assets/images");
        fs::create_dir_all(&image_directory).expect("create app image directory");
        let (secret, _) = keys(temp.path(), 53);
        let build_source = |asset: &str, output_name: &str| {
            let source = temp.path().join("App.nx");
            fs::write(
                &source,
                format!(
                    "app ImageOTA {{ Image(asset: \"{asset}\", description: \"Hero\", fit: Fill) }}"
                ),
            )
            .expect("write image app");
            let output = temp.path().join(output_name);
            let mut args = build_args(&source, &secret, &output, 7);
            let source_slot = args.iter().position(|value| value == "--program").unwrap();
            args[source_slot] = "--source".into();
            (execute(&args), output)
        };

        // JPEG bytes packaged as .png must fail closed before any output.
        fs::write(
            image_directory.join("hero.png"),
            b"\xff\xd8\xff\xe0jpeg-bytes",
        )
        .expect("write mismatched image");
        let (result, output) = build_source("hero.png", "mismatch.nxota");
        assert!(
            matches!(
                result,
                Err(OtaError::Invalid(
                    "packaged image bytes do not match the declared image type"
                ))
            ),
            "unexpected result: {result:?}"
        );
        assert!(!output.exists());

        // A truncated PNG signature is also a mismatch.
        fs::write(image_directory.join("hero.png"), b"\x89PNG").expect("write truncated image");
        let (result, output) = build_source("hero.png", "truncated.nxota");
        assert!(matches!(
            result,
            Err(OtaError::Invalid(
                "packaged image bytes do not match the declared image type"
            ))
        ));
        assert!(!output.exists());

        // Correct PNG magic is accepted and packaged.
        fs::write(
            image_directory.join("hero.png"),
            b"\x89PNG\r\n\x1a\nreal-png-payload",
        )
        .expect("write png image");
        let (result, output) = build_source("hero.png", "png.nxota");
        assert!(result.is_ok(), "unexpected result: {result:?}");
        assert!(output.exists());

        // PNG bytes packaged as .webp are rejected as well.
        fs::write(
            image_directory.join("hero.webp"),
            b"\x89PNG\r\n\x1a\nnot-webp",
        )
        .expect("write mismatched webp");
        let (result, output) = build_source("hero.webp", "webp-mismatch.nxota");
        assert!(matches!(
            result,
            Err(OtaError::Invalid(
                "packaged image bytes do not match the declared image type"
            ))
        ));
        assert!(!output.exists());
    }

    #[test]
    fn build_tuf_publish_verify_tamper_and_channel_lifecycle_end_to_end() {
        let temp = TempDir::new("nexa-ota-cli-e2e");
        let program = portable(temp.path());
        let (secret, public) = keys(temp.path(), 54);
        let baseline = temp.path().join("baseline.nxota");
        let candidate = temp.path().join("candidate.nxota");
        execute(&build_args(&program, &secret, &baseline, 1)).unwrap();
        execute(&build_args(&program, &secret, &candidate, 2)).unwrap();

        // Local-only channel lifecycle: publish, confirm, roll back.
        let channel = temp.path().join("channel");
        let mut publish = publish_args(&candidate, &public, &channel);
        publish.extend(["--baseline".to_owned(), baseline.display().to_string()]);
        assert!(execute(&publish).unwrap().contains("staged release 2"));
        let confirm = [
            "publish".to_owned(),
            "--confirm-candidate".into(),
            "--channel-dir".into(),
            channel.display().to_string(),
        ];
        assert!(execute(&confirm).unwrap().contains("confirmed release 2"));
        assert!(
            execute(&[
                "rollback".into(),
                "--channel-dir".into(),
                channel.display().to_string()
            ])
            .unwrap()
            .contains("baseline release 1")
        );

        // Local-only TUF publish writes a repository directory; nothing is
        // uploaded. Verification then reads it back through the TUF options
        // (file: URLs, since publish is explicitly local-only; production
        // verification uses https: URLs with the same option set).
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tuf-publish");
        let root = fixtures.join("root.json");
        let role_key = fixtures.join("role-key.pem");
        let repo = temp.path().join("e2e-repository");
        let publish_tuf = [
            "publish".to_owned(),
            "--bundle".into(),
            candidate.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
            "--tuf-repo".into(),
            repo.display().to_string(),
            "--trusted-root".into(),
            root.display().to_string(),
            "--targets-key".into(),
            role_key.display().to_string(),
            "--snapshot-key".into(),
            role_key.display().to_string(),
            "--timestamp-key".into(),
            role_key.display().to_string(),
            "--expires-at".into(),
            "2999-01-01T00:00:00Z".into(),
        ];
        assert!(
            execute(&publish_tuf)
                .unwrap()
                .contains("published TUF repository")
        );

        let tuf_verify = |metadata: url::Url, targets: url::Url, datastore: &Path| {
            execute(&[
                "verify".to_owned(),
                "--trusted-root".into(),
                root.display().to_string(),
                "--metadata-url".into(),
                metadata.to_string(),
                "--targets-url".into(),
                targets.to_string(),
                "--datastore".into(),
                datastore.display().to_string(),
                "--target".into(),
                "candidate.nxota".into(),
                "--public-key".into(),
                public.display().to_string(),
            ])
        };
        let metadata_url = url::Url::from_directory_path(repo.join("metadata")).unwrap();
        let targets_url = url::Url::from_directory_path(repo.join("targets")).unwrap();
        let datastore = temp.path().join("e2e-datastore");
        assert!(
            tuf_verify(metadata_url.clone(), targets_url.clone(), &datastore)
                .unwrap()
                .contains("verified release 2")
        );

        // An https: repository URL is accepted by the CLI parser and fails
        // closed when nothing trustworthy answers on loopback.
        let closed_port = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("bind probe listener")
            .local_addr()
            .expect("probe address")
            .port();
        let https_metadata =
            url::Url::parse(&format!("https://127.0.0.1:{closed_port}/metadata/")).unwrap();
        let https_targets =
            url::Url::parse(&format!("https://127.0.0.1:{closed_port}/targets/")).unwrap();
        assert!(
            tuf_verify(
                https_metadata,
                https_targets,
                &temp.path().join("e2e-datastore-https")
            )
            .is_err()
        );

        // Tampering with the served target bytes breaks the TUF SHA-256
        // digest check and verification fails closed.
        let target_path = fs::read_dir(repo.join("targets"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut tampered = fs::read(&target_path).unwrap();
        tampered[0] ^= 0x80;
        fs::write(&target_path, tampered).unwrap();
        let error = tuf_verify(
            metadata_url,
            targets_url,
            &temp.path().join("e2e-datastore-tampered"),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("TUF verification failed"), "{error}");
    }

    // --- §10.5 inspection report -------------------------------------

    fn portable_variant(
        directory: &Path,
        name: &str,
        capabilities: Vec<nexa_program::CapabilityDescriptor>,
        with_template_and_function: bool,
    ) -> PathBuf {
        use nexa_program::{
            BuiltinNodeKind, Constant, FunctionBody, FunctionId, Instruction, NodeId, RegisterType,
            RenderNode, RenderTemplate, TemplateId, TypeDescriptor, TypeKind, TypedNodeValue,
        };
        let (templates, functions) = if with_template_and_function {
            (
                vec![RenderTemplate {
                    id: TemplateId(3),
                    roots: vec![NodeId(10)],
                    nodes: vec![RenderNode {
                        id: NodeId(10),
                        kind: BuiltinNodeKind::Text,
                        arguments: vec![TypedNodeValue::Constant(0)],
                        child_slots: vec![],
                        bindings: vec![],
                        functions: vec![],
                    }],
                }],
                vec![FunctionBody {
                    id: FunctionId(1),
                    registers: vec![RegisterType::I64],
                    instructions: vec![Instruction::Return { value: None }],
                }],
            )
        } else {
            (vec![], vec![])
        };
        let program = PortableProgram {
            manifest: Manifest {
                app_identity: "dev.nexa.sample".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: nexa_program::TypesAndConstants {
                types: vec![TypeDescriptor {
                    id: 1,
                    kind: TypeKind::I64,
                }],
                constants: vec![Constant::I64(4)],
            },
            state_schema: StateSchema {
                slots: vec![],
                bindings: vec![],
            },
            templates,
            functions,
            capabilities,
            resources: vec![],
            source_map: None,
            extensions: vec![],
        };
        let path = directory.join(name);
        fs::write(&path, program.encode().expect("encode variant .nxb")).expect("write .nxb");
        path
    }

    fn verify_args(
        bundle: &Path,
        public: &Path,
        previous: Option<&Path>,
        json: bool,
        extra: &[String],
    ) -> Vec<String> {
        let mut args = vec![
            "verify".to_owned(),
            "--bundle".into(),
            bundle.display().to_string(),
            "--public-key".into(),
            public.display().to_string(),
        ];
        if let Some(previous) = previous {
            args.extend(["--previous".into(), previous.display().to_string()]);
        }
        if json {
            args.push("--json".into());
        }
        args.extend(extra.iter().cloned());
        args
    }

    #[test]
    fn inspection_reports_upgrade_identical_and_downgrade() {
        let temp = TempDir::new("nexa-ota-inspection-upgrade");
        let (secret, public) = keys(temp.path(), 61);
        let baseline_program = portable(temp.path());
        let candidate_program = portable_variant(temp.path(), "candidate.nxb", vec![], true);
        let baseline = temp.path().join("baseline.nxota");
        let candidate = temp.path().join("candidate.nxota");
        execute(&build_args(&baseline_program, &secret, &baseline, 1)).unwrap();
        execute(&build_args(&candidate_program, &secret, &candidate, 2)).unwrap();

        // Upgrade: candidate adds template 3 and function 1.
        let text = execute(&verify_args(
            &candidate,
            &public,
            Some(&baseline),
            false,
            &[],
        ))
        .expect("verify upgrade");
        assert!(
            text.contains("inspection release=2 previous_release=1 classification=upgrade"),
            "{text}"
        );
        assert!(
            text.contains("templates added=3 removed=- changed=-"),
            "{text}"
        );
        assert!(
            text.contains("functions added=1 removed=- changed=-"),
            "{text}"
        );
        assert!(
            text.contains(
                "storage version=0 previous_version=0 migration=none transition=carry changed=false"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "rollout percent=absent effective_percent=100 previous_percent=- changed=false"
            ),
            "{text}"
        );

        let json_text = execute(&verify_args(
            &candidate,
            &public,
            Some(&baseline),
            true,
            &[],
        ))
        .expect("verify upgrade json");
        let json: serde_json::Value =
            serde_json::from_str(&json_text).expect("inspection json parses");
        assert_eq!(json["classification"], "upgrade");
        assert_eq!(json["templates_added"], serde_json::json!([3]));
        assert_eq!(json["functions_added"], serde_json::json!([1]));
        assert_eq!(json["previous_release_sequence"], 1);
        assert_eq!(json["storage_transition"], "carry");
        assert_eq!(json["storage_changed"], false);

        // Identical: verifying a bundle against itself.
        let identical = execute(&verify_args(
            &candidate,
            &public,
            Some(&candidate),
            false,
            &[],
        ))
        .expect("verify identical");
        assert!(
            identical.contains("classification=identical"),
            "{identical}"
        );
        assert!(
            identical.contains("templates added=- removed=- changed=-"),
            "{identical}"
        );

        // Downgrade: the older bundle verified against the newer one.
        let downgrade = execute(&verify_args(
            &baseline,
            &public,
            Some(&candidate),
            false,
            &[],
        ))
        .expect("verify downgrade");
        assert!(
            downgrade.contains("inspection release=1 previous_release=2 classification=downgrade"),
            "{downgrade}"
        );
        assert!(
            downgrade.contains("templates added=- removed=3 changed=-"),
            "{downgrade}"
        );

        // No previous: classification=initial and added lists carry the
        // candidate's own ids.
        let initial = execute(&verify_args(&candidate, &public, None, false, &[]))
            .expect("verify without previous");
        assert!(initial.contains("classification=initial"), "{initial}");
        assert!(initial.contains("previous_release=-"), "{initial}");
    }

    #[test]
    fn inspection_flags_capability_addition_and_storage_change() {
        let temp = TempDir::new("nexa-ota-inspection-caps-storage");
        let (secret, public) = keys(temp.path(), 62);
        let baseline_program = portable_variant(temp.path(), "base.nxb", vec![], true);
        let candidate_program = portable_variant(
            temp.path(),
            "cand.nxb",
            vec![nexa_program::CapabilityDescriptor {
                id: nexa_program::CapabilityId(1),
                stable_id: "device.gps".into(),
                abi_version: 1,
            }],
            true,
        );
        // Previous declares storage version 2 with no migration.
        let baseline = temp.path().join("baseline.nxota");
        let mut base_args = build_args(&baseline_program, &secret, &baseline, 1);
        base_args.extend(["--storage-schema-version".to_owned(), "2".to_owned()]);
        execute(&base_args).expect("build baseline with storage v2");

        // Candidate adds a capability, migrates storage 2 -> 5, and
        // narrows rollout to 25%.
        let candidate = temp.path().join("candidate.nxota");
        let mut cand_args = build_args(&candidate_program, &secret, &candidate, 2);
        cand_args.extend([
            "--storage-schema-version".to_owned(),
            "5".to_owned(),
            "--storage-migration".to_owned(),
            "from:2".to_owned(),
            "--rollout-percent".to_owned(),
            "25".to_owned(),
        ]);
        execute(&cand_args).expect("build candidate");

        let allow = ["--allow-capability".to_owned(), "device.gps=1".to_owned()];
        let text = execute(&verify_args(
            &candidate,
            &public,
            Some(&baseline),
            false,
            &allow,
        ))
        .expect("verify capability/storage change");
        assert!(
            text.contains("capabilities added=device.gps removed=- changed=-"),
            "{text}"
        );
        assert!(text.contains("storage version=5 previous_version=2 migration=from:2 transition=migratable changed=true"), "{text}");
        assert!(
            text.contains(
                "rollout percent=25 effective_percent=25 previous_percent=- changed=true"
            ),
            "{text}"
        );

        let json_text = execute(&verify_args(
            &candidate,
            &public,
            Some(&baseline),
            true,
            &allow,
        ))
        .expect("verify json");
        let json: serde_json::Value = serde_json::from_str(&json_text).expect("json parses");
        assert_eq!(
            json["capabilities_added"],
            serde_json::json!(["device.gps"])
        );
        assert_eq!(json["storage_schema_version"], 5);
        assert_eq!(json["previous_storage_schema_version"], 2);
        assert_eq!(json["storage_migration"], "from:2");
        assert_eq!(json["storage_transition"], "migratable");
        assert_eq!(json["storage_changed"], true);
        assert_eq!(json["rollout_percent"], 25);
        assert_eq!(json["rollout_changed"], true);
    }

    #[test]
    fn inspection_undeclared_storage_change_is_flagged_rejected() {
        let temp = TempDir::new("nexa-ota-inspection-undeclared");
        let (secret, public) = keys(temp.path(), 63);
        let program = portable(temp.path());
        let baseline = temp.path().join("baseline.nxota");
        execute(&build_args(&program, &secret, &baseline, 1)).unwrap();
        let candidate = temp.path().join("candidate.nxota");
        let mut args = build_args(&program, &secret, &candidate, 2);
        args.extend(["--storage-schema-version".to_owned(), "7".to_owned()]);
        execute(&args).expect("build undeclared storage bump");
        let text = execute(&verify_args(
            &candidate,
            &public,
            Some(&baseline),
            false,
            &[],
        ))
        .expect("verify undeclared storage change");
        assert!(
            text.contains("transition=rejected-undeclared-change"),
            "{text}"
        );
        assert!(text.contains("changed=true"), "{text}");
    }

    #[test]
    fn publish_emits_inspection_against_channel_baseline() {
        let temp = TempDir::new("nexa-ota-inspection-publish");
        let (secret, public) = keys(temp.path(), 64);
        let baseline_program = portable(temp.path());
        let candidate_program = portable_variant(temp.path(), "pub.nxb", vec![], true);
        let baseline = temp.path().join("baseline.nxota");
        let candidate = temp.path().join("candidate.nxota");
        execute(&build_args(&baseline_program, &secret, &baseline, 1)).unwrap();
        execute(&build_args(&candidate_program, &secret, &candidate, 2)).unwrap();
        let channel = temp.path().join("channel");
        let mut publish = publish_args(&candidate, &public, &channel);
        publish.extend(["--baseline".to_owned(), baseline.display().to_string()]);
        let staged = execute(&publish).expect("channel publish");
        assert!(
            staged.contains("staged release 2 as local channel candidate"),
            "{staged}"
        );
        assert!(
            staged.contains("inspection release=2 previous_release=1 classification=upgrade"),
            "{staged}"
        );
        assert!(staged.contains("templates added=3"), "{staged}");
    }
}

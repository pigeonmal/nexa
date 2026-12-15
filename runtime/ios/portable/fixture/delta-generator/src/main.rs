use ed25519_dalek::SigningKey;
use nexa_program::{
    BuiltinNodeKind, Constant, NodeId, PortableProgram, ProgramDelta, RenderNode,
    ResourceDescriptor, ResourceId, TypedNodeValue,
};
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, CapabilityRequirement,
    Platform, RuntimeCompatibility, SectionDigest, Sha256Digest, sign_bundle_manifest,
};
use std::{collections::BTreeMap, env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<_> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "signed-update") {
        args.remove(0);
        let mut args = args.into_iter();
        let program_path = PathBuf::from(args.next().ok_or(
            "usage: delta-fixture signed-update <program.nxb> <output.nxota> <next-launch|live>",
        )?);
        let output_path = PathBuf::from(args.next().ok_or("missing output bundle path")?);
        let activation = match args
            .next()
            .ok_or("missing activation policy")?
            .to_string_lossy()
            .as_ref()
        {
            "next-launch" => ActivationPolicy::NextLaunch,
            "live" => ActivationPolicy::Live,
            _ => return Err("activation must be next-launch or live".into()),
        };
        if args.next().is_some() {
            return Err("unexpected signed-update argument".into());
        }
        let baseline = fs::read(program_path)?;
        let mut decoded = PortableProgram::decode(&baseline)?;
        let image_bytes = decode_fixture_png()?;
        decoded.manifest.minimum_runtime_abi = 4;
        let constants = &mut decoded.types_and_constants.constants;
        let resource_key = u32::try_from(constants.len())?;
        constants.push(Constant::String("resource-7".into()));
        let accessibility = u32::try_from(constants.len())?;
        constants.push(Constant::String("Fixture packaged image".into()));
        let next_node_id = decoded
            .templates
            .iter()
            .flat_map(|template| template.nodes.iter())
            .map(|node| node.id.0)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("fixture node ID space exhausted")?;
        let root = decoded
            .templates
            .first_mut()
            .ok_or("fixture has no render template")?;
        root.roots.push(NodeId(next_node_id));
        root.nodes.push(RenderNode {
            id: NodeId(next_node_id),
            kind: BuiltinNodeKind::Image,
            arguments: vec![
                TypedNodeValue::Constant(resource_key),
                TypedNodeValue::Bool(false),
                TypedNodeValue::Constant(accessibility),
            ],
            child_slots: Vec::new(),
            bindings: Vec::new(),
            functions: Vec::new(),
        });
        decoded.resources.push(ResourceDescriptor {
            id: ResourceId(7),
            media_type: "image/png".into(),
            byte_length: image_bytes.len() as u64,
            sha256: Sha256Digest::of(&image_bytes).0,
        });
        let bytes = decoded.encode()?;
        decoded = PortableProgram::decode(&bytes)?;
        let sections = decoded
            .manifest
            .section_digests
            .iter()
            .map(|section| SectionDigest {
                kind: section.kind,
                sha256: Sha256Digest(section.sha256),
            })
            .collect();
        let manifest = BundleManifest {
            schema_version: BundleManifest::SCHEMA_VERSION,
            app_id: decoded.manifest.app_identity.clone(),
            platform: Platform::Ios,
            channel: "test".into(),
            runtime: RuntimeCompatibility {
                host_id: "ios.test".into(),
                platform: Platform::Ios,
                vm_abi: 6,
                render_contract: 1,
                bytecode_major: nexa_program::FORMAT_MAJOR,
                bytecode_minor: nexa_program::FORMAT_MINOR,
            },
            release_sequence: 2,
            activation,
            program: ArtifactDigest {
                size: bytes.len() as u64,
                sha256: Sha256Digest::of(&bytes),
            },
            sections,
            resources: vec![nexa_updates::ResourceDigest {
                id: "resource-7".into(),
                size: image_bytes.len() as u64,
                sha256: Sha256Digest::of(&image_bytes),
            }],
            required_capabilities: decoded
                .capabilities
                .iter()
                .map(|capability| CapabilityRequirement {
                    id: capability.stable_id.clone(),
                    abi_version: capability.abi_version,
                })
                .collect(),
            rollout_percent: None,
            storage_schema_version: 0,
            storage_migration: nexa_updates::StorageMigration::SameOrNewerCompatible,
        };
        // Public test key derived from a fixed seed; never used by product builds.
        let key = SigningKey::from_bytes(&[7; 32]);
        let artifact = BundleArtifact {
            signed_manifest: sign_bundle_manifest("ios-fixture-key", manifest, &key)?,
            program_bytes: bytes,
            resources: BTreeMap::from([("resource-7".into(), image_bytes)]),
        };
        fs::write(&output_path, artifact.encode()?)?;
        fs::write(
            output_path.with_extension("pub"),
            key.verifying_key().as_bytes(),
        )?;
        return Ok(());
    }
    let mut args = args.into_iter();
    let baseline_path = PathBuf::from(
        args.next()
            .ok_or("usage: delta-fixture <baseline.nxb> <base-revision> <output.nxpd>")?,
    );
    let base_revision = args
        .next()
        .ok_or("missing base revision")?
        .to_string_lossy()
        .parse::<u64>()?;
    let expected_next_revision = base_revision
        .checked_add(1)
        .ok_or("base revision is exhausted")?;
    let output_path = PathBuf::from(args.next().ok_or("missing output path")?);
    if args.next().is_some() {
        return Err("usage: delta-fixture <baseline.nxb> <base-revision> <output.nxpd>".into());
    }

    let baseline = PortableProgram::decode(&fs::read(baseline_path)?)?;
    let replacement_label = baseline
        .types_and_constants
        .constants
        .iter()
        .position(|constant| matches!(constant, Constant::String(value) if value == "Wait 20ms"))
        .ok_or("portable fixture is missing the replacement button label")?;

    let mut candidate = baseline.clone();
    let button = candidate
        .templates
        .iter_mut()
        .flat_map(|template| template.nodes.iter_mut())
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .ok_or("portable fixture is missing a button")?;
    let label_argument = button
        .arguments
        .first_mut()
        .ok_or("portable fixture button has no label argument")?;
    *label_argument = TypedNodeValue::Constant(
        u32::try_from(replacement_label).map_err(|_| "label constant index exceeds u32")?,
    );

    // The fixture baseline has no external declaration registry. Keeping this
    // empty makes the NXPD exercise a real template replacement while leaving
    // the frozen ProgramDeltaV1 declaration contract intact.
    let declarations = BTreeMap::new();
    let delta = ProgramDelta::between(
        &baseline,
        &candidate,
        base_revision,
        &declarations,
        &declarations,
    )?
    .ok_or("portable fixture change is not representable as ProgramDeltaV1")?;
    let encoded = delta.encode()?;
    if !encoded.starts_with(b"NXPD") || delta.next_revision != expected_next_revision {
        return Err("generated portable delta has an invalid frame or sequence".into());
    }
    fs::write(output_path, encoded)?;
    Ok(())
}

fn decode_fixture_png() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    Ok(vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc,
        0xff, 0x1f, 0x00, 0x03, 0x03, 0x02, 0x00, 0xef, 0xbf, 0x27, 0x1f, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ])
}

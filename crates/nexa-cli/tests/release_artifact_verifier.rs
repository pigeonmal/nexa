use std::{path::Path, process::Command};

const FIXTURE_BUILDER: &str = r#"
import plistlib, sys, zipfile
artifact, platform, variant = sys.argv[1:]
with zipfile.ZipFile(artifact, 'w', compression=zipfile.ZIP_STORED) as z:
    if platform == 'android':
        if variant != 'missing_manifest':
            z.writestr('base/manifest/AndroidManifest.xml', b'<manifest/>')
        baseline = b'NXB\0fixture' if variant != 'missing_baseline' else b'not-bytecode'
        z.writestr('base/assets/nexa-baseline.nxb', baseline)
        dex = b'dex\n035\0NexaPortableUpdateStore'
        if variant == 'missing_store': dex = b'dex\n035\0'
        if variant == 'dev_marker': dex += b'NexaDevRuntime'
        z.writestr('base/dex/classes.dex', dex)
        library = b'\x7fELF\x02\x01' + b'nexa_runtime_load_program_at_revision_v1\0nexa_update_store_open_v1'
        if variant == 'missing_abi': library = b'\x7fELF\x02\x01'
        z.writestr('base/lib/arm64-v8a/libnexa_portable_bindings.so', library)
        if variant == 'portable_linkage':
            z.writestr('base/lib/arm64-v8a/libnexa_runtime_ffi.so', b'\x7fELF portable rust runtime')
    elif platform == 'ios':
        app = 'Payload/NexaFixture.app/'
        plist = {'CFBundleExecutable': 'NexaFixture', 'CFBundleIdentifier': 'dev.nexa.fixture'}
        z.writestr(app + 'Info.plist', plistlib.dumps(plist))
        assets = b'NexaBaseline\0NXB\0fixture'
        if variant == 'missing_baseline': assets = b'assets'
        z.writestr(app + 'Assets.car', assets)
        executable = b'\xcf\xfa\xed\xfe' + b'nexa_runtime_load_program_at_revision_v1\0nexa_update_store_open_v1\0NexaUpdateStoreClient'
        if variant == 'missing_abi': executable = b'\xcf\xfa\xed\xfe'
        if variant == 'dev_marker': executable += b'NexaDevRuntime'
        z.writestr(app + 'NexaFixture', executable)
        if variant == 'portable_linkage':
            z.writestr(app + 'Frameworks/NexaRuntime.xcframework/Info.plist', b'nexa_runtime_ static framework')
    else:
        raise ValueError(platform)
"#;

fn fixture(directory: &Path, platform: &str, variant: &str) -> std::path::PathBuf {
    let extension = if platform == "android" { "aab" } else { "ipa" };
    let artifact = directory.join(format!("fixture-{platform}-{variant}.{extension}"));
    let output = Command::new("python3")
        .arg("-c")
        .arg(FIXTURE_BUILDER)
        .arg(&artifact)
        .arg(platform)
        .arg(variant)
        .output()
        .expect("create release package fixture");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    artifact
}

fn scan(mode: &str, artifact: &Path) -> std::process::Output {
    let verifier =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/verify-release-artifacts.py");
    Command::new("python3")
        .arg(verifier)
        .arg("--mode")
        .arg(mode)
        .arg(artifact)
        .output()
        .expect("run release artifact verifier")
}

#[test]
fn ota_gate_accepts_structurally_valid_android_and_ios_packages() {
    let directory = nexa_testkit::TempDir::new("release-artifact-ota-valid");
    for platform in ["android", "ios"] {
        let artifact = fixture(directory.path(), platform, "valid");
        let output = scan("ota", &artifact);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn ota_gate_rejects_missing_baseline_or_runtime_payloads() {
    let directory = nexa_testkit::TempDir::new("release-artifact-ota-missing");
    for (platform, variant) in [
        ("android", "missing_baseline"),
        ("android", "missing_manifest"),
        ("android", "missing_store"),
        ("android", "missing_abi"),
        ("ios", "missing_baseline"),
        ("ios", "missing_abi"),
    ] {
        let artifact = fixture(directory.path(), platform, variant);
        let output = scan("ota", &artifact);
        assert!(
            !output.status.success(),
            "accepted malformed {platform} fixture {variant}"
        );
    }
}

#[test]
fn ota_gate_rejects_dev_runtime_markers_and_aot_gate_still_rejects_ota_payloads() {
    let directory = nexa_testkit::TempDir::new("release-artifact-modes");
    for platform in ["android", "ios"] {
        let with_dev = fixture(directory.path(), platform, "dev_marker");
        assert!(
            !scan("ota", &with_dev).status.success(),
            "accepted {platform} DevRuntime payload"
        );
        let valid_ota = fixture(directory.path(), platform, "valid");
        assert!(
            !scan("aot", &valid_ota).status.success(),
            "pure AOT gate accepted {platform} OTA package"
        );
        let portable_linkage = fixture(directory.path(), platform, "portable_linkage");
        assert!(
            !scan("aot", &portable_linkage).status.success(),
            "pure AOT gate accepted {platform} portable Rust runtime linkage"
        );
    }
}

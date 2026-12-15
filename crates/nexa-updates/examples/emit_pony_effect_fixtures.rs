//! Emits the deterministic Phase 7 pony-effect OTA fixtures used by
//! `scripts/check-ios-updates.sh`:
//! `emit_pony_effect_fixtures <output-dir>` writes `pony-baseline.nxb`
//! (v1), `pony-candidate.nxb` (v2 with image + strings/theme catalog
//! descriptors), `pony.png`, `en.strings.json`, `default.theme.json`,
//! `pony-effect.seed` (32 bytes of 0x09) and `pony-effect.pub` (raw
//! Ed25519 verifying key), and prints the three resource ids as
//! `IMAGE_ID=<n>` / `STRINGS_ID=<n>` / `THEME_ID=<n>` lines for the
//! caller's `nexa ota build --program ... --resource n=<file>` wiring.
//! Construction mirrors `tests/pony_effect_live_ota.rs` exactly.
use std::{collections::BTreeMap, env, fs, path::PathBuf};

use ed25519_dalek::SigningKey;
use nexa_compiler::{
    PortableContentKind, PortableContentResource, PortableImageResource, compile,
    compile_portable_with_declarations, lower_portable_with_declarations_and_all_resources,
    portable_content_resource_id, portable_image_resource_id,
};
use nexa_updates::Sha256Digest;

const APP: &str = "PonyEffect";
const GREETING_KEY: &str = "greeting";
const GREETING_VALUE: &str = "Welcome to the pony show";
const THEME_TOKEN: &str = "color.primary";
const THEME_VALUE: &str = "#ff2d95";
const IMAGE_NAME: &str = "pony.png";
const STRINGS_CATALOG_NAME: &str = "en.strings.json";
const THEME_CATALOG_NAME: &str = "default.theme.json";

const BASELINE_SOURCE: &str = r#"
app PonyEffect {
    state counter: Int32 = 0
    state mode: String = "before"

    screen Home {
        Column {
            Text(counter)
            Text(mode)
        }
    }

    NavigationStack(root: Home)
}
"#;

const CANDIDATE_SOURCE: &str = r#"
fn greetingFor(name: String) -> String {
    return name
}

app PonyEffect {
    state counter: Int32 = 0
    state mode: Int32 = 7
    state greeting: String = "pony"

    screen Home {
        Column {
            Text(counter)
            Text(mode)
            Button("Greet pony") { greeting = greetingFor(greeting) }
            NavigationLink(destination: Details) {
                Text("Details")
            }
        }
    }

    screen Details {
        Column {
            Text("Details screen")
            Text(counter)
            Text(greeting)
            Image(asset: "pony.png", description: "Pony image", fit: Fill)
        }
    }

    NavigationStack(root: Home)
}
"#;

fn patterned_png(seed: u8, len: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..len)
        .map(|index| seed.wrapping_add((index % 251) as u8))
        .collect();
    bytes[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    bytes
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let output_dir = PathBuf::from(
        args.next()
            .ok_or("usage: emit_pony_effect_fixtures <output-dir>")?,
    );
    if args.next().is_some() {
        return Err("unexpected extra argument".into());
    }
    fs::create_dir_all(&output_dir)?;

    let v1 = compile_portable_with_declarations(BASELINE_SOURCE)?;
    fs::write(output_dir.join("pony-baseline.nxb"), v1.program.encode()?)?;

    let image_bytes = patterned_png(0x77, 4096);
    let strings_bytes = format!(
        r#"{{"format":1,"kind":"strings","locale":"en","entries":{{"{GREETING_KEY}":"{GREETING_VALUE}"}}}}"#
    )
    .into_bytes();
    let theme_bytes = format!(
        r##"{{"format":1,"kind":"theme","name":"default","tokens":{{"{THEME_TOKEN}":"{THEME_VALUE}"}}}}"##
    )
    .into_bytes();

    let image_catalog: BTreeMap<String, PortableImageResource> = [(
        IMAGE_NAME.to_owned(),
        PortableImageResource {
            byte_length: image_bytes.len() as u64,
            sha256: Sha256Digest::of(&image_bytes).0,
        },
    )]
    .into_iter()
    .collect();
    let content_catalog: BTreeMap<String, PortableContentResource> = [
        (
            STRINGS_CATALOG_NAME.to_owned(),
            PortableContentResource {
                kind: PortableContentKind::Strings,
                byte_length: strings_bytes.len() as u64,
                sha256: Sha256Digest::of(&strings_bytes).0,
            },
        ),
        (
            THEME_CATALOG_NAME.to_owned(),
            PortableContentResource {
                kind: PortableContentKind::Theme,
                byte_length: theme_bytes.len() as u64,
                sha256: Sha256Digest::of(&theme_bytes).0,
            },
        ),
    ]
    .into_iter()
    .collect();

    let module = compile(CANDIDATE_SOURCE)?;
    let v2 = lower_portable_with_declarations_and_all_resources(
        &module,
        &image_catalog,
        &content_catalog,
    )?;
    fs::write(output_dir.join("pony-candidate.nxb"), v2.program.encode()?)?;
    fs::write(output_dir.join(IMAGE_NAME), &image_bytes)?;
    fs::write(output_dir.join(STRINGS_CATALOG_NAME), &strings_bytes)?;
    fs::write(output_dir.join(THEME_CATALOG_NAME), &theme_bytes)?;

    let signing_key = SigningKey::from_bytes(&[9; 32]);
    fs::write(output_dir.join("pony-effect.seed"), [9u8; 32])?;
    fs::write(
        output_dir.join("pony-effect.pub"),
        signing_key.verifying_key().to_bytes(),
    )?;

    println!("IMAGE_ID={}", portable_image_resource_id(APP, IMAGE_NAME).0);
    println!(
        "STRINGS_ID={}",
        portable_content_resource_id(APP, PortableContentKind::Strings, STRINGS_CATALOG_NAME).0
    );
    println!(
        "THEME_ID={}",
        portable_content_resource_id(APP, PortableContentKind::Theme, THEME_CATALOG_NAME).0
    );
    Ok(())
}

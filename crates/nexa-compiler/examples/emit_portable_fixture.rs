use std::{env, fs, path::PathBuf};

/// Emits a portable fixture program from `.nx` source:
/// `emit_portable_fixture <source.nx> <output.nxb> [output.nxvs] [expected-min-abi]`.
///
/// When an `.nxvs` path is present, also emits the initial NXVS v2 state
/// snapshot (generation 1, revision 0) produced by the verified VM, which is
/// exactly what the Rust FFI hands a native host for a freshly loaded
/// baseline. Native JVM harnesses decode that real snapshot instead of
/// synthesizing state entries.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let source_path = PathBuf::from(args.next().ok_or(
        "usage: emit_portable_fixture <source.nx> <output.nxb> [output.nxvs] [expected-min-abi]",
    )?);
    let output_path = PathBuf::from(args.next().ok_or("missing output .nxb path")?);
    let snapshot_path = args.next().and_then(|value| {
        // `-` skips the optional snapshot while keeping positional ABI simple.
        if value == "-" {
            None
        } else {
            Some(PathBuf::from(value))
        }
    });
    let expected_abi = args.next().map(|value| {
        value
            .to_string_lossy()
            .parse::<u32>()
            .map_err(|error| format!("invalid expected ABI: {error}"))
    });
    let expected_abi = match expected_abi {
        Some(result) => Some(result?),
        None => None,
    };
    if args.next().is_some() {
        return Err("unexpected extra argument".into());
    }

    let source = fs::read_to_string(&source_path)?;
    let program = nexa_compiler::compile_portable(&source)?;
    if let Some(expected) = expected_abi {
        assert_eq!(
            program.manifest.minimum_runtime_abi, expected,
            "fixture minimum runtime ABI"
        );
    }
    let bytes = program.encode()?;
    fs::write(&output_path, &bytes)?;

    if let Some(snapshot_path) = snapshot_path {
        let decoded = nexa_program::PortableProgram::decode(&bytes)?;
        let vm = nexa_vm::VerifiedProgram::verify(decoded.clone(), nexa_vm::VmLimits::default())
            .map_err(|error| format!("fixture program does not verify: {error:?}"))?;
        let state = nexa_vm::VerifiedProgram::initial_state(&decoded);
        let snapshot = nexa_vm::encode_state_snapshot(&state, &vm, 1, 0)?;
        fs::write(&snapshot_path, snapshot)?;
    }
    eprintln!(
        "emit_portable_fixture: wrote {} (minimumRuntimeABI={})",
        output_path.display(),
        program.manifest.minimum_runtime_abi
    );
    Ok(())
}

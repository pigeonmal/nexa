//! Compile a *trusted build-time* baseline into the Rust archive shared by
//! Swift and JNI. No source, symbols or pointers are read from an OTA package.
use nexa_program::{Constant, FunctionBody, Instruction, PortableProgram, RegisterType};
use std::fmt::Write as _;
use std::io::Read;
use std::path::PathBuf;
use std::{env, fs};

mod native_fixture;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=NEXA_NATIVE_BASELINE");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=native_fixture.rs");
    let fixture = native_fixture::program();
    let fixture_bytes = fixture.encode()?;
    let mut source = String::new();
    if let Some(path) = env::var_os("NEXA_NATIVE_BASELINE") {
        let path = PathBuf::from(path);
        if !path.is_absolute() || path.to_str().is_none_or(|s| s.contains(['\n', '\r'])) {
            return Err("NEXA_NATIVE_BASELINE must be an absolute UTF-8 path".into());
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let max = nexa_program::MAX_PROGRAM_BYTES as u64;
        let info = fs::metadata(&path)?;
        if !info.is_file() || info.len() > max {
            return Err(
                "NEXA_NATIVE_BASELINE must be a regular file within the program size limit".into(),
            );
        }
        let file = fs::File::open(&path)?;
        if !file.metadata()?.is_file() {
            return Err("NEXA_NATIVE_BASELINE must be a regular file".into());
        }
        // Decode rejects oversized input even if it grew since the metadata check.
        let mut bytes = Vec::new();
        file.take(max + 1).read_to_end(&mut bytes)?;
        let baseline = PortableProgram::decode(&bytes)?;
        source.push_str(&registry(&baseline));
    } else {
        source.push_str("&[]");
    }
    let out = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(out.join("native_registry.rs"), source)?;
    // Compile an independent, known fixture only in the unit-test binary.
    fs::write(out.join("native_registry_test.rs"), registry(&fixture))?;
    fs::write(out.join("native_fixture.nxb"), fixture_bytes)?;
    Ok(())
}

fn registry(program: &PortableProgram) -> String {
    let metadata = program.native_function_compatibility();
    let mut source = String::from("&[\n");
    // Bound code size in the experimental, explicitly opted-in archive.
    let mut available = 64;
    for body in &program.functions {
        let Some(info) = metadata.get(&body.id) else {
            continue;
        };
        let Some(code) = generate(body, &program.types_and_constants.constants) else {
            continue;
        };
        // Emit only numeric literals and fixed tokens, never user-controlled strings.
        writeln!(source, "nexa_vm::NativeFunction {{ id: nexa_bytecode::FunctionId({}), fingerprint: {:?}, invoke: |args| {{ {code} }} }},", body.id.0, info.fingerprint).expect("String write");
        available -= 1;
        if available == 0 {
            break;
        }
    }
    source.push(']');
    source
}

fn generate(body: &FunctionBody, pool: &[Constant]) -> Option<String> {
    if !body.registers.iter().all(|ty| *ty == RegisterType::I32) {
        return None;
    }
    let (
        Instruction::Return {
            value: Some(result),
        },
        instructions,
    ) = body.instructions.split_last()?
    else {
        return None;
    };
    let n = body.registers.len();
    let mut code = format!(
        "let mut r = [None::<i32>; {n}]; if args.len() > r.len() {{ return None; }}
         for (slot, arg) in r.iter_mut().zip(args) {{ let nexa_vm::Value::I32(x) = arg else {{ return None; }}; *slot = Some(*x); }}\n"
    );
    let mut arithmetic = false;
    for instruction in instructions {
        match *instruction {
            Instruction::Const { dst, value } => {
                let Constant::I32(value) = pool.get(value as usize)? else {
                    return None;
                };
                writeln!(code, "r[{}] = Some({value}_i32);", dst.0).ok()?;
            }
            Instruction::Move { dst, src } => {
                writeln!(code, "r[{}] = Some(r[{}]?);", dst.0, src.0).ok()?;
            }
            Instruction::AddI32 { dst, lhs, rhs }
            | Instruction::SubI32 { dst, lhs, rhs }
            | Instruction::MulI32 { dst, lhs, rhs } => {
                arithmetic = true;
                let op = match instruction {
                    Instruction::AddI32 { .. } => "wrapping_add",
                    Instruction::SubI32 { .. } => "wrapping_sub",
                    _ => "wrapping_mul",
                };
                writeln!(
                    code,
                    "r[{}] = Some(r[{}]?.{op}(r[{}]?));",
                    dst.0, lhs.0, rhs.0
                )
                .ok()?;
            }
            _ => return None,
        }
    }
    writeln!(code, "let value = r[{}]?; #[cfg(test)] crate::NATIVE_TEST_HITS.with(|n| n.set(n.get() + 1)); Some(nexa_vm::Value::I32(value))", result.0).ok()?;
    arithmetic.then_some(code)
}

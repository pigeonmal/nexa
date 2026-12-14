use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: emit_android_portable_fixture <output.nxb>")?;
    let source = include_str!(
        "../../../runtime/android/portable/build-fixture/app/src/androidTest/assets/portable-counter.nx"
    );
    let program = nexa_compiler::compile_portable(source)?;
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    assert_eq!(
        program.templates.len(),
        2,
        "fixture should include two screens"
    );
    let node_kinds = program
        .templates
        .iter()
        .flat_map(|template| template.nodes.iter().map(|node| node.kind))
        .collect::<Vec<_>>();
    assert!(node_kinds.contains(&nexa_program::BuiltinNodeKind::NavigationLink));
    assert!(node_kinds.contains(&nexa_program::BuiltinNodeKind::Button));
    assert!(node_kinds.contains(&nexa_program::BuiltinNodeKind::FastList));
    assert!(
        program
            .capabilities
            .iter()
            .any(|capability| capability.stable_id == "nexa.core.time.sleep")
    );
    let bytes = program.encode()?;
    fs::write(output, bytes)?;
    Ok(())
}

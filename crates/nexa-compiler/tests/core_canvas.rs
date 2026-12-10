use std::fs;

use nexa_codegen::Backend;
use nexa_compiler::{
    Target, compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots,
    compile_file_with_warnings_for_target,
};
use nexa_ir::{CanvasDraw, CanvasPathCommand, Node};
use nexa_testkit::TestProject;

const CANVAS_SOURCE: &str = r##"
app WeeklyActivity {
    state progress: Float64 = 0.65

    body {
        Canvas(width: 300, height: 160, coordinateWidth: 100, coordinateHeight: 60, background: "#F8FAFC") {
            Line(startX: 4, startY: 52, endX: 96, endY: 52, color: "#CBD5E1")
            Rectangle(x: 8, y: 30, width: progress * 72, height: 14, cornerRadius: 7, fill: "#2563EB")
            Path(fill: "#DBEAFE", stroke: "#2563EB", strokeWidth: 2) {
                MoveTo(x: 8, y: 42)
                CubicTo(control1X: 30, control1Y: 8, control2X: 58, control2Y: 54, x: 92, y: 16)
                LineTo(x: 92, y: 48)
                ClosePath()
            }
            Circle(centerX: progress * 100, centerY: 12, radius: 4, fill: "#0F172A")
        }
    }
}
"##;

#[test]
fn canvas_lowers_to_native_draw_commands_on_both_targets() {
    let project = TestProject::new("nexa-canvas-parity");
    let entry = project.join("App.nx");
    fs::write(&entry, CANVAS_SOURCE).expect("write Canvas fixture");

    let swift_module = compile_file_with_warnings_for_target(&entry, Target::Swift)
        .expect("Canvas should compile for SwiftUI")
        .module;
    let [
        Node::Canvas {
            coordinate_width,
            coordinate_height,
            draws,
            style,
        },
    ] = swift_module.body.as_slice()
    else {
        panic!("expected one typed Canvas node: {:?}", swift_module.body);
    };
    assert!(coordinate_width.is_some() && coordinate_height.is_some());
    assert!(style.background.is_some());
    assert!(matches!(draws[0], CanvasDraw::Line { .. }));
    assert!(matches!(draws[1], CanvasDraw::Rectangle { .. }));
    assert!(matches!(
        &draws[2],
        CanvasDraw::Path { commands, .. }
            if matches!(commands.first(), Some(CanvasPathCommand::MoveTo { .. }))
                && matches!(commands.last(), Some(CanvasPathCommand::Close))
    ));
    assert!(matches!(draws[3], CanvasDraw::Circle { .. }));

    let swift = nexa_backend_swift::SwiftBackend.generate(&swift_module);
    let path_build = swift
        .find("let nexaCanvasPath")
        .expect("prebuilt Swift paths");
    let canvas_draw = swift
        .find("Canvas { context, size in")
        .expect("native SwiftUI Canvas");
    assert!(
        path_build < canvas_draw,
        "geometry is prepared before the draw closure: {swift}"
    );
    assert!(swift.contains("path.addLine(to:"));
    assert!(swift.contains("context.fill(nexaCanvasPath"));
    assert!(swift.contains("context.stroke(nexaCanvasPath"));
    assert!(swift.contains("context.scaleBy(x: size.width / max(100"));

    let kotlin_module = compile_file_with_warnings_for_target(&entry, Target::Kotlin)
        .expect("Canvas should compile for Compose")
        .module;
    let (kotlin, _) =
        nexa_backend_kotlin::KotlinBackend.generate_with_project_features(&kotlin_module);
    let remembered_path = kotlin
        .find("androidx.compose.runtime.remember(")
        .expect("cached Compose path");
    let canvas_draw = kotlin
        .find("androidx.compose.foundation.Canvas(")
        .expect("native Compose Canvas");
    assert!(
        remembered_path < canvas_draw,
        "geometry is remembered outside the draw lambda: {kotlin}"
    );
    assert!(kotlin.contains("drawPath(path = nexaCanvasPath"));
    assert!(kotlin.contains("drawCircle(color ="));
    assert!(kotlin.contains("drawRoundRect(color ="));
    assert!(kotlin.contains("withTransform({"));
    assert!(kotlin.contains(".background(Color(0xFFF8FAFC))"));

    let ios_runtime = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
    let ios_canvas = ios_runtime
        .split_once("case NexaDevNodeKind.canvas:")
        .expect("iOS DevRuntime Canvas renderer")
        .1
        .split_once("case NexaDevNodeKind.content:")
        .expect("end of iOS DevRuntime Canvas renderer")
        .0;
    assert!(
        ios_canvas.find("Path(ellipseIn:").unwrap()
            < ios_canvas.find("Canvas { context, size in").unwrap()
    );
    assert!(ios_canvas.contains("optionalNumber(values, \"stroke_width\") ?? 1"));

    let android_runtime = include_str!("../../../runtime/android/NexaDevRenderer.kt");
    let android_canvas = android_runtime
        .split_once("private fun NexaDevRenderCanvasNode(")
        .expect("Android DevRuntime Canvas renderer")
        .1
        .split_once("private fun nexaDevApplyViewStyleModifier(")
        .expect("end of Android DevRuntime Canvas renderer")
        .0;
    assert!(android_canvas.contains("remember(pathCommands)"));
    assert!(
        android_canvas.find("Path().apply").unwrap()
            < android_canvas.find("foundation.Canvas(").unwrap()
    );

    let dev_modules = compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
        &entry,
        &[Target::Swift, Target::Kotlin],
        &Default::default(),
    )
    .expect("Canvas should compile for both DevRuntimes");
    assert_eq!(dev_modules.len(), 2);
    assert!(
        dev_modules
            .iter()
            .all(|compilation| matches!(compilation.module.body.as_slice(), [Node::Canvas { .. }]))
    );
}

#[test]
fn canvas_rejects_mismatched_viewbox_and_invalid_path_order() {
    let project = TestProject::new("nexa-canvas-errors");
    let entry = project.join("App.nx");

    fs::write(
        &entry,
        "app InvalidCanvas { body { Canvas(width: 100, height: 80, coordinateWidth: 20) { Circle(centerX: 4, centerY: 4, radius: 2, fill: \"#000000\") } } }",
    )
    .expect("write mismatched viewbox fixture");
    let error = compile_file_with_warnings_for_target(&entry, Target::Swift)
        .err()
        .expect("a viewbox needs both dimensions");
    assert!(
        error
            .to_string()
            .contains("both `coordinateWidth` and `coordinateHeight`")
    );

    fs::write(
        &entry,
        "app InvalidPath { body { Canvas(width: 100, height: 80) { Path(fill: \"#000000\") { LineTo(x: 10, y: 10) } } } }",
    )
    .expect("write invalid path fixture");
    let error = compile_file_with_warnings_for_target(&entry, Target::Kotlin)
        .err()
        .expect("path segments need an open contour");
    assert!(
        error
            .to_string()
            .contains("Path LineTo requires a preceding MoveTo")
    );

    fs::write(
        &entry,
        "app DrawingOutsideCanvas { body { Circle(centerX: 4, centerY: 4, radius: 2, fill: \"#000000\") } }",
    )
    .expect("write out-of-surface fixture");
    let error = compile_file_with_warnings_for_target(&entry, Target::Swift)
        .err()
        .expect("drawing commands require a Canvas parent");
    assert!(error.to_string().contains("can only be used inside Canvas"));
}

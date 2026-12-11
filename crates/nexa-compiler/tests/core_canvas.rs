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
        "app InvalidCanvas {  Canvas(width: 100, height: 80, coordinateWidth: 20) { Circle(centerX: 4, centerY: 4, radius: 2, fill: \"#000000\") }  }",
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
        "app InvalidPath {  Canvas(width: 100, height: 80) { Path(fill: \"#000000\") { LineTo(x: 10, y: 10) } }  }",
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
        "app DrawingOutsideCanvas {  Circle(centerX: 4, centerY: 4, radius: 2, fill: \"#000000\")  }",
    )
    .expect("write out-of-surface fixture");
    let error = compile_file_with_warnings_for_target(&entry, Target::Swift)
        .err()
        .expect("drawing commands require a Canvas parent");
    assert!(error.to_string().contains("can only be used inside Canvas"));
}

#[test]
fn canvas_supports_image_text_conditionals_loops_and_pointer_gestures() {
    let project = TestProject::new("nexa-canvas-chessboard");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r##"
struct SquareItem {
    x: Float64,
    y: Float64,
    dark: Bool,
    label: String,
    hasPiece: Bool
}

app BoardApp {
    state activeIndex: Int32 = -1
    state pointerPhase: String = ""
    state pointerX: Float64 = 0.0
    state pointerY: Float64 = 0.0
    state squares: Array<SquareItem> = [
        SquareItem(x: 0.0, y: 0.0, dark: false, label: "a8", hasPiece: true),
        SquareItem(x: 40.0, y: 0.0, dark: true, label: "b8", hasPiece: false)
    ]

    Pressable() {
        Canvas(width: 320, height: 320, coordinateWidth: 320, coordinateHeight: 320) {
            ForEach(squares) { sq, idx in
                Rectangle(
                    x: sq.x,
                    y: sq.y,
                    width: 40,
                    height: 40,
                    fill: if sq.dark { "#B58863" } else { "#F0D9B5" }
                )
                if sq.hasPiece {
                    CanvasImage(
                        asset: "pieces_sprite.png",
                        x: sq.x,
                        y: sq.y,
                        width: 40,
                        height: 40,
                        srcX: 0,
                        srcY: 0,
                        srcWidth: 384,
                        srcHeight: 384,
                        opacity: if activeIndex == idx { 0.35 } else { 1.0 }
                    )
                }
                CanvasText(
                    text: sq.label,
                    x: sq.x + 4.0,
                    y: sq.y + 4.0,
                    color: "#222222",
                    fontSize: 10,
                    bold: true
                )
            }
        }
    }.onPointer { phase, x, y, startX, startY ->
        pointerPhase = phase
        pointerX = x - startX
        pointerY = y - startY
    }
}
"##,
    )
    .expect("write Canvas chessboard fixture");

    let swift_compilation = compile_file_with_warnings_for_target(&entry, Target::Swift)
        .expect("extended Canvas + onPointer compiles for Swift");
    assert!(matches!(
        swift_compilation.module.body.as_slice(),
        [Node::Pressable { pointer_parameters, .. }] if pointer_parameters.len() == 5
    ));
    let swift = nexa_backend_swift::SwiftBackend.generate(&swift_compilation.module);
    assert!(swift.contains("NexaPointerGestureView("));
    assert!(swift.contains("NexaCanvasImageCache.cgImage(named: \"pieces_sprite.png\")"));
    assert!(swift.contains("context.draw(Image(decorative:"));
    assert!(swift.contains("context.resolve(Text("));

    let kotlin_compilation = compile_file_with_warnings_for_target(&entry, Target::Kotlin)
        .expect("extended Canvas + onPointer compiles for Kotlin");
    let (kotlin, _) = nexa_backend_kotlin::KotlinBackend
        .generate_with_project_features(&kotlin_compilation.module);
    assert!(kotlin.contains("import androidx.compose.ui.text.drawText"));
    assert!(kotlin.contains("import androidx.compose.ui.text.rememberTextMeasurer"));
    assert!(kotlin.contains("import androidx.compose.foundation.gestures.awaitEachGesture"));
    assert!(kotlin.contains("nexaCanvasBitmap("));
    assert!(kotlin.contains("drawImage("));
    assert!(kotlin.contains("drawText("));

    let dev_modules = compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
        &entry,
        &[Target::Swift, Target::Kotlin],
        &Default::default(),
    )
    .expect("extended Canvas + onPointer compiles for both DevRuntimes");
    assert_eq!(dev_modules.len(), 2);
}

//! Authoritative language catalog for the `.nx` surface vocabulary.
//!
//! This catalog is the single source of truth for built-in component *shape*:
//! argument names and requirements, child-block models, trailing dot-modifier
//! models, documentation keys, and feature tags (`COMPONENT_SCHEMAS`). The
//! parser validates invocations against these schemas and produces a generic
//! syntactic `ComponentInvocation`; semantic lowering converts each
//! invocation into the existing typed IR nodes, so generated code stays fully
//! specialized with no runtime maps or reflection.
//!
//! The IDE vocabulary tables (`COMPONENTS`, `KEYWORDS`, `TYPES`,
//! `DOT_MODIFIERS`) carry the human-facing summaries, snippets, and parse
//! probes. `component_schemas_cover_every_vocabulary_entry` keeps the two
//! tables in lockstep, and the probes guarantee every entry is accepted by
//! the parser — so completions and hover cannot drift from the grammar.
//!
//! Unsupported names must never be added here: `VStack`, `HStack`, `ZStack`
//! (SwiftUI aliases, not `.nx` components), `TextField` (the component is
//! `TextInput`), and `FastSectionedList` (sectioned `FastList` uses the
//! `sections:` source) have no parser production.

/// A UI component accepted by the parser's node dispatch.
pub struct ComponentEntry {
    /// Component name exactly as written in `.nx` source.
    pub name: &'static str,
    /// One-line summary shown in completion detail and hover.
    pub summary: &'static str,
    /// Snippet inserted on completion.
    pub snippet: &'static str,
    /// Full program that must parse; exercised by `catalog_tests`.
    pub probe: &'static str,
}

/// A keyword accepted by the grammar.
pub struct KeywordEntry {
    pub name: &'static str,
    pub kind: KeywordKind,
    pub summary: &'static str,
}

/// Editor-grammar bucket for a keyword.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeywordKind {
    /// Control flow and statement keywords (`if`, `for`, `await`, ...).
    Control,
    /// Declaration keywords (`app`, `state`, `fn`, ...).
    Declaration,
}

/// A builtin type name resolved by semantic analysis.
pub struct TypeEntry {
    pub name: &'static str,
    pub summary: &'static str,
}

/// A dot modifier accepted after a component use.
pub struct DotModifierEntry {
    pub name: &'static str,
    pub summary: &'static str,
    pub snippet: &'static str,
}

pub const COMPONENTS: &[ComponentEntry] = &[
    ComponentEntry {
        name: "Appearance",
        summary: "Selects system, light, or dark appearance for its native content",
        snippet: "Appearance(mode: \"${1:system}\") {\n    $0\n}",
        probe: "app P { state mode: String = \"system\"\n  Appearance(mode: mode) { Text(\"Hello\") }  }",
    },
    ComponentEntry {
        name: "Column",
        summary: "Vertical layout container with configurable gap, padding, margin, and native Marquee motion",
        snippet: "Column(gap: ${1:0}, padding: ${2:16}) {\n    $0\n}",
        probe: "app P {  Column(gap: 8, padding: Insets(top: 16)) { Text(\"a\") }  }",
    },
    ComponentEntry {
        name: "ScrollView",
        summary: "Explicit native scroll container for content that does not fit in its viewport",
        snippet: "ScrollView(axis: ${1|Vertical,Horizontal|}, hideVerticalScrollbar: ${2|true,false|}) {\n    $0\n}",
        probe: "app P {  ScrollView(axis: Vertical, hideVerticalScrollbar: true, width: Fill, height: Fill, padding: Insets(top: 8), margin: Insets(bottom: 12)) { Column(gap: 8) { Text(\"Scrollable content\") } }  }",
    },
    ComponentEntry {
        name: "Row",
        summary: "Horizontal layout container with configurable gap, padding, margin, and native Marquee motion",
        snippet: "Row(gap: ${1:0}, horizontalArrangement: ${2:Start}) {\n    $0\n}",
        probe: "app P {  Row(gap: 8, horizontalArrangement: Center) { Text(\"a\") }  }",
    },
    ComponentEntry {
        name: "Stack",
        summary: "Overlapping layout container",
        snippet: "Stack(height: screenHeightFraction(${1:0.5}), cornerRadiusBottom: ${2:24}) {\n    $0\n}",
        probe: "app P {  Stack(height: screenHeightFraction(0.5), cornerRadiusBottom: 24) { Text(\"a\") }  }",
    },
    ComponentEntry {
        name: "Form",
        summary: "Native settings form with optional background and configurable row dividers",
        snippet: "Form(showDividers: false) {\n    Section(title: \"${1:General}\") {\n        $0\n    }\n}",
        probe: "app P {  Form(showDividers: false, background: \"#FFFFFF\") { Section(title: \"General\", background: \"#F5F5F5\") { Text(\"Setting\") } }  }",
    },
    ComponentEntry {
        name: "Section",
        summary: "A titled or footnoted group with optional background and divider override",
        snippet: "Section(title: \"${1:General}\", showDividers: false) {\n    $0\n}",
        probe: "app P {  Form { Section(title: \"General\", footer: \"Details\", showDividers: false, background: \"#FFFFFF\") { Text(\"Setting\") } }  }",
    },
    ComponentEntry {
        name: "Spacer",
        summary: "Expands along the parent layout axis or creates a fixed gap",
        snippet: "Spacer(height: ${1:16})",
        probe: "app P {  Column { Text(\"a\") Spacer(height: 16) Text(\"b\") }  }",
    },
    ComponentEntry {
        name: "Divider",
        summary: "Separates content with a native divider",
        snippet: "Divider(color: \"#808080\", thickness: 1)",
        probe: "app P {  Column { Text(\"a\") Divider(color: \"#808080\", thickness: 1) Text(\"b\") }  }",
    },
    ComponentEntry {
        name: "Shape",
        summary: "Draws a filled native shape at an explicit size and position",
        snippet: "Shape(shape: Capsule, width: ${1:32}, height: ${2:4}, fill: \"#FFFFFF\")",
        probe: "app P { state expanded: Bool = false  Column { Shape(shape: Capsule, width: expanded ? 32 : 4, height: 4, fill: \"#FFFFFF\", animation: Tween(duration: 0.2, easing: Linear)) Shape(shape: Rounded(8), width: 24, height: 24, fill: \"#FF0000\", offsetX: 12, offsetY: 8) }  }",
    },
    ComponentEntry {
        name: "Canvas",
        summary: "Draws ordered vector primitives with the native SwiftUI or Compose canvas",
        snippet: "Canvas(width: ${1:320}, height: ${2:180}) {\n    Circle(centerX: 48, centerY: 48, radius: 24, fill: \"#4F7DFF\")\n    $0\n}",
        probe: "app P {  Canvas(width: 320, height: 180, coordinateWidth: 320, coordinateHeight: 180, background: \"#FFFFFF\") { Circle(centerX: 40, centerY: 40, radius: 18, fill: \"#4F7DFF\") Rectangle(x: 72, y: 24, width: 80, height: 48, cornerRadius: 8, fill: \"#26A69A\") Line(startX: 8, startY: 88, endX: 180, endY: 120, color: \"#222222\", width: 3) Path(fill: \"#FF7043\") { MoveTo(x: 12, y: 144) LineTo(x: 52, y: 112) QuadraticTo(controlX: 84, controlY: 164, x: 120, y: 132) CubicTo(control1X: 150, control1Y: 104, control2X: 190, control2Y: 166, x: 220, y: 132) ClosePath() } }  }",
    },
    ComponentEntry {
        name: "Circle",
        summary: "Draws a positioned circle inside Canvas",
        snippet: "Circle(centerX: ${1:48}, centerY: ${2:48}, radius: ${3:24}, fill: \"${4:#4F7DFF}\")",
        probe: "app P {  Canvas(width: 160, height: 120) { Circle(centerX: 48, centerY: 48, radius: 24, fill: \"#4F7DFF\", stroke: \"#173A9B\", strokeWidth: 2) }  }",
    },
    ComponentEntry {
        name: "Rectangle",
        summary: "Draws a positioned rectangle or rounded rectangle inside Canvas",
        snippet: "Rectangle(x: ${1:16}, y: ${2:16}, width: ${3:96}, height: ${4:48}, fill: \"${5:#26A69A}\")",
        probe: "app P {  Canvas(width: 160, height: 120) { Rectangle(x: 16, y: 16, width: 96, height: 48, cornerRadius: 8, fill: \"#26A69A\", stroke: \"#155F58\", strokeWidth: 2) }  }",
    },
    ComponentEntry {
        name: "Line",
        summary: "Draws a stroked line segment inside Canvas",
        snippet: "Line(startX: ${1:8}, startY: ${2:8}, endX: ${3:120}, endY: ${4:72}, color: \"${5:#222222}\", width: 2)",
        probe: "app P {  Canvas(width: 160, height: 120) { Line(startX: 8, startY: 8, endX: 120, endY: 72, color: \"#222222\", width: 2) }  }",
    },
    ComponentEntry {
        name: "Path",
        summary: "Draws a filled path assembled from typed line and Bézier commands inside Canvas",
        snippet: "Path(fill: \"${1:#FF7043}\") {\n    MoveTo(x: ${2:0}, y: ${3:0})\n    LineTo(x: ${4:48}, y: ${5:0})\n    LineTo(x: ${6:24}, y: ${7:40})\n    ClosePath()\n}",
        probe: "app P {  Canvas(width: 160, height: 120) { Path(fill: \"#FF7043\", stroke: \"#B63F20\", strokeWidth: 2) { MoveTo(x: 8, y: 8) LineTo(x: 64, y: 8) QuadraticTo(controlX: 96, controlY: 64, x: 64, y: 96) CubicTo(control1X: 48, control1Y: 112, control2X: 16, control2Y: 96, x: 8, y: 64) ClosePath() } }  }",
    },
    ComponentEntry {
        name: "MoveTo",
        summary: "Starts a new Canvas path contour at a point",
        snippet: "MoveTo(x: ${1:0}, y: ${2:0})",
        probe: "app P {  Canvas(width: 40, height: 40) { Path(fill: \"#000000\") { MoveTo(x: 0, y: 0) } }  }",
    },
    ComponentEntry {
        name: "LineTo",
        summary: "Adds a straight segment to the current Canvas path",
        snippet: "LineTo(x: ${1:48}, y: ${2:48})",
        probe: "app P {  Canvas(width: 40, height: 40) { Path(fill: \"#000000\") { MoveTo(x: 0, y: 0) LineTo(x: 48, y: 48) } }  }",
    },
    ComponentEntry {
        name: "QuadraticTo",
        summary: "Adds a quadratic Bézier segment to the current Canvas path",
        snippet: "QuadraticTo(controlX: ${1:32}, controlY: ${2:0}, x: ${3:64}, y: ${4:32})",
        probe: "app P {  Canvas(width: 80, height: 80) { Path(fill: \"#000000\") { MoveTo(x: 0, y: 0) QuadraticTo(controlX: 32, controlY: 0, x: 64, y: 32) } }  }",
    },
    ComponentEntry {
        name: "CubicTo",
        summary: "Adds a cubic Bézier segment to the current Canvas path",
        snippet: "CubicTo(control1X: ${1:16}, control1Y: ${2:0}, control2X: ${3:48}, control2Y: ${4:32}, x: ${5:64}, y: ${6:32})",
        probe: "app P {  Canvas(width: 80, height: 80) { Path(fill: \"#000000\") { MoveTo(x: 0, y: 0) CubicTo(control1X: 16, control1Y: 0, control2X: 48, control2Y: 32, x: 64, y: 32) } }  }",
    },
    ComponentEntry {
        name: "ClosePath",
        summary: "Closes the current Canvas path contour",
        snippet: "ClosePath()",
        probe: "app P {  Canvas(width: 40, height: 40) { Path(fill: \"#000000\") { MoveTo(x: 0, y: 0) LineTo(x: 40, y: 0) ClosePath() } }  }",
    },
    ComponentEntry {
        name: "CanvasImage",
        summary: "Draws a bundled image or sprite sub-rectangle inside Canvas",
        snippet: "CanvasImage(asset: \"${1:sprite.png}\", x: ${2:0}, y: ${3:0}, width: ${4:48}, height: ${5:48})",
        probe: "app P {  Canvas(width: 80, height: 80) { CanvasImage(asset: \"hero.png\", x: 0, y: 0, width: 40, height: 40, srcX: 0, srcY: 0, srcWidth: 64, srcHeight: 64, opacity: 0.9) }  }",
    },
    ComponentEntry {
        name: "CanvasText",
        summary: "Draws positioned text inside Canvas",
        snippet: "CanvasText(text: \"${1:e4}\", x: ${2:16}, y: ${3:16}, color: \"#FFFFFF\")",
        probe: "app P {  Canvas(width: 80, height: 80) { CanvasText(text: \"a\", x: 12, y: 12, color: \"#FFFFFF\", fontSize: 11, bold: true, centered: true) }  }",
    },
    ComponentEntry {
        name: "Text",
        summary: "Displays formatted text",
        snippet: "Text(\"${1:Label}\")",
        probe: "app P { theme { fontFamily Default: \"Gilroy\" fontStyle Headline(size: 18, weight: Bold, family: \"Inter\") }  Text(\"a\", fontStyle: Subheadline, fontDesign: Serif, fontFamily: \"Gilroy\", accessibilityLabel: \"a label\", accessibilityHint: \"more detail\", accessibilityValue: \"Ready\", accessibilityRole: Image)  }",
    },
    ComponentEntry {
        name: "TextReveal",
        summary: "Reveals timed text segments using native text layout and animation",
        snippet: "TextReveal(\"${1:Timed text}\", segments: ${2:segments}, position: ${3:playbackPosition}, isActive: ${4:isActive}, isPlaying: ${5:isPlaying}, revealEnabled: ${6:true}, seekRevision: ${7:seekRevision})",
        probe: "app P {  TextReveal(\"Stay\", segments: [], position: 0.0, isActive: true, isPlaying: true, revealEnabled: true, seekRevision: 0)  }",
    },
    ComponentEntry {
        name: "NumberFlow",
        summary: "Formats a number and rolls each changing digit natively",
        snippet: "NumberFlow(value: ${1:price}, format: ${2:Currency}, currencyCode: \"${3:EUR}\")",
        probe: "app P { state price: Float64 = 42.99  NumberFlow(value: price, format: Currency, currencyCode: \"EUR\", maximumFractionDigits: 2, animation: Spring(response: 0.35, damping: 0.82))  }",
    },
    ComponentEntry {
        name: "ContentUnavailable",
        summary: "Shows a native empty or unavailable content state",
        snippet: "ContentUnavailable(title: \"${1:Nothing here}\", icon: Icons.system.${2:inbox})",
        probe: "app P {  ContentUnavailable(title: \"Nothing here\", icon: Icons.system.inbox, titleColor: \"#222222\", descriptionColor: \"#666666\", iconTint: \"#0088FF\", background: \"#F4F4F8\")  }",
    },
    ComponentEntry {
        name: "Button",
        summary: "Interactive button with click action handler",
        snippet: "Button(\"${1:Title}\") {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n  Button(\"Go\") { n = 1 }  }",
    },
    ComponentEntry {
        name: "TextInput",
        summary: "Text input control bound to mutable state",
        snippet: "TextInput(value: ${1:binding}, placeholder: \"${2:Enter text}\")",
        probe: "app P { state name: String = \"\"\n state focusEntries: Int32 = 0\n let inputRef = ComponentRef<TextInput>()\n  TextInput(value: name, placeholder: \"Name\", searchable: true, fontSize: 16, fontFamily: \"Inter\", textColor: \"#FFFFFF\", placeholderColor: \"#888888\", clearable: true, focused: true, ref: inputRef).onFocus { focusEntries = focusEntries + 1 }\n Button(\"Focus name\") { inputRef.focus() }  }",
    },
    ComponentEntry {
        name: "Switch",
        summary: "Boolean toggle with a label and optional change action",
        snippet: "Switch(value: ${1:flag}, label: \"${2:Label}\").onChange { value ->\n    $0\n}",
        probe: "app P { state flag: Bool = false\n state saved: Bool = false\n  Switch(value: flag, label: \"On\").onChange { value -> saved = value }  }",
    },
    ComponentEntry {
        name: "Slider",
        summary: "Adjusts a Float64 state value within a native, optionally stepped range",
        snippet: "Slider(value: ${1:amount}, min: 0.0, max: 1.0).onChange { value ->\n    $0\n}",
        probe: "app P { state amount: Float64 = 0.5\n state editing: Bool = false\n  Slider(value: amount, min: 0.0, max: 1.0, step: 0.0, tint: \"#CA2828\", trackColor: \"#424242\", thumbColor: \"#FFFFFF\", trackHeight: 3.5, thumbSize: 14, hitSlop: 18).onChange { value -> amount = value }.onEditingChanged { active -> editing = active }  }",
    },
    ComponentEntry {
        name: "ProgressBar",
        summary: "Shows customizable determinate or indeterminate linear progress",
        snippet: "ProgressBar()",
        probe: "app P { state amount: Float64 = 0.5\n  ProgressBar()\n ProgressBar(progress: amount, tint: \"#2563EB\", trackColor: \"#DBEAFE\", thickness: 8, cornerRadius: 4, androidWave: true)  }",
    },
    ComponentEntry {
        name: "ProgressRing",
        summary: "Shows customizable determinate or indeterminate circular progress",
        snippet: "ProgressRing()",
        probe: "app P { state amount: Float64 = 0.5\n state tint: String = \"#2563EB\"\n  ProgressRing()\n ProgressRing(progress: amount, tint: tint, trackColor: \"#DBEAFE\", size: 48, thickness: 5, androidWave: true)  }",
    },
    ComponentEntry {
        name: "SegmentedControl",
        summary: "Selects one string option with customizable color and shape",
        snippet: "SegmentedControl(items: ${1:filters}, selected: ${2:selectedFilter}, tint: \"${3:#FFFFFF}\", background: \"${4:#F2F2F7}\", selectedTextColor: \"${5:#000000}\", textColor: \"${6:#555555}\", height: ${7:36}, cornerRadius: ${8:18})",
        probe: "app P { state filters: Array<String> = [\"All\", \"Open\"]\n state selected: String = \"All\"\n  SegmentedControl(items: filters, selected: selected, tint: \"#FFFFFF\", background: \"#F2F2F7\", selectedTextColor: \"#000000\", textColor: \"#555555\", fontSize: 14, fontWeight: Medium, height: 36, cornerRadius: 18, borderColor: \"#D1D1D6\", borderWidth: 1)  }",
    },
    ComponentEntry {
        name: "Picker",
        summary: "Selects one string option from a native menu",
        snippet: "Picker(items: ${1:options}, selected: ${2:selectedOption}, itemIcons: [Icons.system.calendar, Icons.system.flag_filled], icon: Icons.system.${3:sort}, tint: \"${4:#6750A4}\")",
        probe: "app P { state options: Array<String> = [\"Small\", \"Medium\"]\n state selected: String = \"Medium\"\n  Picker(items: options, selected: selected, itemIcons: [Icons.system.calendar, Icons.system.flag_filled])  }",
    },
    ComponentEntry {
        name: "PickerDate",
        summary: "Selects a date, time, date-time, or date range",
        snippet: "PickerDate(type: ${1:Date}, style: ${2:Graphical}, selection: ${3:Single}, timestamp: ${4:selectedDate}, tint: \"${5:#6750A4}\")",
        probe: "app P { state selected: Int64 = 1792153800000\n state start: Int64 = 1791763200000\n state end: Int64 = 1792454400000\n  PickerDate(type: Date, timestamp: selected, style: Graphical, selection: Single, minimum: start, maximum: end, tint: \"#6750A4\", textColor: \"#111827\", backgroundColor: \"#FFFFFF\", pickerBackgroundColor: \"#F8FAFC\", borderColor: \"#D1D5DB\", borderWidth: 1, cornerRadius: 16, locale: \"en-US\", timeZone: \"UTC\", is24Hour: true, enabled: true, accessibilityLabel: \"Due date\") PickerDate(type: Date, style: Input, timestamp: selected)  }",
    },
    ComponentEntry {
        name: "Image",
        summary: "Displays a native image from an asset, URL, or local file",
        snippet: "Image(url: \"${1:https://example.com/image.png}\", description: \"${2:Image description}\", fit: Fill, width: Fill, height: Fill)",
        probe: "app P {  Image(url: \"https://example.test/logo.png\", description: \"Logo\", showLoadingIndicator: true, width: Fill, height: Fill)  }",
    },
    ComponentEntry {
        name: "Icon",
        summary: "Displays a system icon or a project icon from a named set",
        snippet: "Icon(Icons.system.${1:favorite}, description: \"${2:Like}\", size: ${3:28}, color: \"#FFFFFF\")",
        probe: "app P {  Icon(Icons.system.favorite, description: \"Like\", size: 28, color: \"#FFFFFF\")\n Icon(Icons.Brand.heart, description: \"Activity\", size: 24, color: [\"#10B981\", \"#FFFFFF\"])  }",
    },
    ComponentEntry {
        name: "LinearGradient",
        summary: "Draws a native linear color gradient",
        snippet: "LinearGradient(startColor: \"#CC000000\", endColor: \"#00000000\", direction: TopToBottom, height: 180)",
        probe: "app P {  Stack { LinearGradient(startColor: \"#CC000000\", endColor: \"#00000000\", direction: TopToBottom, height: 180) }  }",
    },
    ComponentEntry {
        name: "Pressable",
        summary: "Pressable region with tap, context-menu, drag, pinch, double-tap, and long-press actions",
        snippet: "Pressable {\n    $0\n}.onTap {\n}",
        probe: "app P { state n: Int32 = 0\n  Pressable() { Text(\"x\") }.onTap { n = 1 }.onLongPress(durationMs: 650) { n = 0 }.contextMenu { Button(\"Edit\") { n = 2 } }.onDoubleTap { n = 2 }.onDrag { x, y, vx, vy -> n = n + 1 }.onPinch { scaleFactor -> n = n + 1 }  }",
    },
    ComponentEntry {
        name: "NavigationStack",
        summary: "Navigation host rooted at a declared screen",
        snippet: "NavigationStack(root: ${1:Home}, transition: ${2|Native,Fade,Slide,Zoom|}, animation: Spring(response: 0.35, damping: 0.82))",
        probe: "app P { screen Home {  Text(\"x\")  }\n  NavigationStack(root: Home, transition: Fade, animation: Tween(duration: 0.28, easing: EaseInOut))  }",
    },
    ComponentEntry {
        name: "NavigationSplitView",
        summary: "Adaptive sidebar and detail navigation",
        snippet: "NavigationSplitView(detailVisible: ${1:showDetail}) {\n    Sidebar {\n        $0\n    }\n    Detail {\n        Text(\"Select an item\")\n    }\n}",
        probe: "app P { state showDetail: Bool = false\n  NavigationSplitView(detailVisible: showDetail) { Sidebar { Text(\"Items\") } Detail { Text(\"Detail\") } }  }",
    },
    ComponentEntry {
        name: "NavigationLink",
        summary: "Navigates to a declared screen destination",
        snippet: "NavigationLink(destination: ${1:Details}, transition: ${2|Native,Fade,Slide,Zoom|}) {\n    $0\n}",
        probe: "app P { screen Details {  Text(\"x\")  }\n  NavigationLink(destination: Details, transition: Zoom) { Text(\"go\") }  }",
    },
    ComponentEntry {
        name: "Link",
        summary: "Opens a URL in the system browser",
        snippet: "Link(url: \"${1:https://example.com}\") {\n    $0\n}",
        probe: "app P {  Link(url: \"https://example.com\") { Text(\"x\") }  }",
    },
    ComponentEntry {
        name: "KeyboardAware",
        summary: "Owns keyboard avoidance, dismissal, a pinned keyboard toolbar, and keyboard transition events",
        snippet: "KeyboardAware(behavior: Avoid, focusedInputOffset: 8) {\n    ScrollView {\n        $0\n    }\n    KeyboardToolbar {\n        Button(\"Done\") { }\n    }\n}.onShow { event -> }",
        probe: "app P { state height: Float64 = 0.0  KeyboardAware(behavior: Avoid, focusedInputOffset: 8) { Text(\"x\") KeyboardToolbar { Text(\"Done\") } }.onShow { event -> height = event.height }.onHide { event -> height = event.height }  }",
    },
    ComponentEntry {
        name: "KeyboardToolbar",
        summary: "Custom content pinned above the software keyboard inside KeyboardAware",
        snippet: "KeyboardToolbar {\n    $0\n}",
        probe: "app P {  KeyboardAware { Text(\"Search\") KeyboardToolbar { Button(\"Done\") { } } }  }",
    },
    ComponentEntry {
        name: "BottomSheet",
        summary: "Native modal sheet controlled through a typed component reference",
        snippet: "BottomSheet(ref: ${1:sheetRef}, detents: [0.5, 1.0]) {\n    $0\n}.onDismiss {\n}",
        probe: "app P { let sheetRef = ComponentRef<BottomSheet>()\n  BottomSheet(ref: sheetRef, contentPadding: 20, detents: [0.5, 1.0]) { Text(\"x\") }  }",
    },
    ComponentEntry {
        name: "Dialog",
        summary: "Native alert with button actions and optional single-line text input",
        snippet: "Dialog(isPresented: ${1:show}, title: \"${2:Title}\", message: \"${3:Message}\") {\n    TextInput(value: ${4:text}, placeholder: \"${5:Enter text}\")\n    Button(\"${6:Save}\") { show = false }\n    Button(\"${7:Cancel}\") { show = false }\n}",
        probe: "app P { state show: Bool = false\n state value: String = \"\"\n  Dialog(isPresented: show, title: \"Title\", message: \"Message\") { TextInput(value: value, placeholder: \"Value\") Button(\"OK\") { show = false } }  }",
    },
    ComponentEntry {
        name: "ConfirmationDialog",
        summary: "Native confirmation dialog bound to a boolean binding",
        snippet: "ConfirmationDialog(isPresented: ${1:show}, title: \"${2:Choose an option}\") {\n    Button(\"${3:Continue}\") { show = false }\n    Button(\"${4:Cancel}\") { show = false }\n}",
        probe: "app P { state show: Bool = false\n  ConfirmationDialog(isPresented: show, title: \"Choose\") { Button(\"OK\") { show = false } }  }",
    },
    ComponentEntry {
        name: "RefreshControl",
        summary: "Pull-to-refresh wrapper with an onRefresh action",
        snippet: "RefreshControl(isRefreshing: ${1:busy}) {\n    $0\n}.onRefresh {\n}",
        probe: "app P { state busy: Bool = false\n  RefreshControl(isRefreshing: busy) { Text(\"x\") }.onRefresh { busy = false }  }",
    },
    ComponentEntry {
        name: "AppBottomBar",
        summary: "Bottom tab bar bound to a selected-tab binding",
        snippet: "AppBottomBar(selected: ${1:selectedTab}) {\n    Tab(index: 0, label: \"${2:Home}\", icon: Icons.system.home) {\n        $0\n    }\n    TabBar {\n        Row(alignment: Center) {\n            Pressable(accessibilityLabel: \"Home tab\", accessibilityRole: Button) {\n                Column(gap: 4, alignment: Center) {\n                    Icon(Icons.system.home, description: \"Home\", size: 20)\n                    Text(\"Home\")\n                }\n            }.onTap { selectedTab = 0 }\n        }\n    }\n}",
        probe: "app P { state tab: Int32 = 0\n  AppBottomBar(selected: tab) { Tab(index: 0, label: \"Home\", icon: Icons.system.home) { Text(\"x\") } TabBar { Text(\"custom\") } }  }",
    },
    ComponentEntry {
        name: "PagePager",
        summary: "Swipeable pages with a native page indicator, bound to a selected-page value",
        snippet: "PagePager(selected: ${1:page}, progress: ${2:pageProgress}) {\n    Tab(index: 0) {\n        $0\n    }\n}",
        probe: "app P { state page: Int32 = 0\n  state pageProgress: Float32 = 0\n  PagePager(selected: page, progress: pageProgress) { Tab(index: 0) { Text(\"x\") } }  }",
    },
    ComponentEntry {
        name: "NavigationTitle",
        summary: "Declares the native screen title, search bar, and nested toolbars",
        snippet: "NavigationTitle(\"${1:Title}\") {\n    Toolbar(placement: Trailing) {\n        $0\n    }\n}",
        probe: "app P { screen S { NavigationTitle(\"Orders\", mode: Large) { Toolbar(placement: Trailing) { Button(\"Add\") { } } } }  NavigationStack(root: S)  }",
    },
    ComponentEntry {
        name: "Toolbar",
        summary: "Places native actions inside NavigationTitle or a Tab",
        snippet: "Toolbar(placement: Trailing) {\n    $0\n}",
        probe: "app P { screen S { NavigationTitle(\"S\") { Toolbar(placement: Trailing) { Button(\"Add\") { } } } }  NavigationStack(root: S)  }",
    },
    ComponentEntry {
        name: "FastList",
        summary: "High-performance virtualized list with configurable dividers and responsive grids",
        snippet: "FastList(${1:items}, hideVerticalScrollbar: true) { ${2:item}, ${3:index} in\n    $0\n}",
        probe: "app P { state enabled: Bool = true\n state dragCount: Int32 = 0\n  FastList(count: 3, scrollEnabled: enabled, showDividers: false) { index in Text(\"x\") }.onScrollBeginDrag { dragCount += 1 }  }",
    },
    ComponentEntry {
        name: "ForEach",
        summary: "Repeats native child views for every item in a typed array",
        snippet: "ForEach(${1:items}) { ${2:item}, ${3:index} in\n    $0\n}",
        probe: "app P { state items: Array<String> = [\"A\"]  Stack { ForEach(items) { item, index in Text(item) } }  }",
    },
    ComponentEntry {
        name: "StatusBar",
        summary: "Status bar style, visibility, and background",
        snippet: "StatusBar(hidden: ${1:false})",
        probe: "app P {  StatusBar(hidden: true)  }",
    },
    ComponentEntry {
        name: "Direction",
        summary: "Layout direction override (LTR or RTL)",
        snippet: "Direction(value: ${1:LTR})",
        probe: "app P {  Direction(value: LTR)  }",
    },
    ComponentEntry {
        name: "onAppear",
        summary: "Lifecycle trigger executed when the view appears",
        snippet: "onAppear {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n  onAppear { n = 1 }  }",
    },
    ComponentEntry {
        name: "onDisappear",
        summary: "Lifecycle trigger executed when the view disappears",
        snippet: "onDisappear {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n  onDisappear { n = 1 }  }",
    },
    ComponentEntry {
        name: "onFocus",
        summary: "Lifecycle trigger executed when a screen becomes the active route",
        snippet: "onFocus {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n screen S { onFocus { n = 1 } Text(\"S\") }\n  NavigationStack(root: S)  }",
    },
    ComponentEntry {
        name: "onBlur",
        summary: "Lifecycle trigger executed when a screen stops being the active route",
        snippet: "onBlur {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n screen S { onBlur { n = 1 } Text(\"S\") }\n  NavigationStack(root: S)  }",
    },
    ComponentEntry {
        name: "onActive",
        summary: "Lifecycle trigger executed when the app becomes active",
        snippet: "onActive {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n  onActive { n = 1 }  }",
    },
    ComponentEntry {
        name: "onInactive",
        summary: "Lifecycle trigger executed when the app becomes inactive",
        snippet: "onInactive {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n  onInactive { n = 1 }  }",
    },
    ComponentEntry {
        name: "onBackground",
        summary: "Lifecycle trigger executed when the app enters the background",
        snippet: "onBackground {\n    $0\n}",
        probe: "app P { state n: Int32 = 0\n  onBackground { n = 1 }  }",
    },
    ComponentEntry {
        name: "Content",
        summary: "Renders a custom component's content slot",
        snippet: "Content()",
        probe: "component C() {  Content()  }\napp P {  Text(\"x\")  }",
    },
];

pub const KEYWORDS: &[KeywordEntry] = &[
    KeywordEntry {
        name: "app",
        kind: KeywordKind::Declaration,
        summary: "Defines the application root",
    },
    KeywordEntry {
        name: "screen",
        kind: KeywordKind::Declaration,
        summary: "Defines an application screen route",
    },
    KeywordEntry {
        name: "component",
        kind: KeywordKind::Declaration,
        summary: "Declares a reusable UI component",
    },
    KeywordEntry {
        name: "state",
        kind: KeywordKind::Declaration,
        summary: "Declares mutable reactive state",
    },
    KeywordEntry {
        name: "let",
        kind: KeywordKind::Declaration,
        summary: "Declares an immutable local binding",
    },
    KeywordEntry {
        name: "derived",
        kind: KeywordKind::Declaration,
        summary: "Declares memoized derived state",
    },
    KeywordEntry {
        name: "fn",
        kind: KeywordKind::Declaration,
        summary: "Declares a function",
    },
    KeywordEntry {
        name: "async",
        kind: KeywordKind::Declaration,
        summary: "Marks a function as asynchronous",
    },
    KeywordEntry {
        name: "await",
        kind: KeywordKind::Control,
        summary: "Awaits an asynchronous operation",
    },
    KeywordEntry {
        name: "enum",
        kind: KeywordKind::Declaration,
        summary: "Declares an enumeration",
    },
    KeywordEntry {
        name: "struct",
        kind: KeywordKind::Declaration,
        summary: "Declares a data structure",
    },
    KeywordEntry {
        name: "plugin",
        kind: KeywordKind::Declaration,
        summary: "Imports a native or pure Nexa plugin",
    },
    KeywordEntry {
        name: "try",
        kind: KeywordKind::Control,
        summary: "Initiates an error recovery block",
    },
    KeywordEntry {
        name: "catch",
        kind: KeywordKind::Control,
        summary: "Catches typed or general errors",
    },
    KeywordEntry {
        name: "case",
        kind: KeywordKind::Control,
        summary: "Pattern matches an error or enum variant",
    },
    KeywordEntry {
        name: "return",
        kind: KeywordKind::Control,
        summary: "Returns from a function",
    },
    KeywordEntry {
        name: "if",
        kind: KeywordKind::Control,
        summary: "Conditional branching",
    },
    KeywordEntry {
        name: "else",
        kind: KeywordKind::Control,
        summary: "Alternative conditional branch",
    },
    KeywordEntry {
        name: "while",
        kind: KeywordKind::Control,
        summary: "Repeats an action while condition is true",
    },
    KeywordEntry {
        name: "for",
        kind: KeywordKind::Control,
        summary: "Iterates over a collection or range",
    },
    KeywordEntry {
        name: "in",
        kind: KeywordKind::Control,
        summary: "Binds loop variables to an iterable",
    },
    KeywordEntry {
        name: "break",
        kind: KeywordKind::Control,
        summary: "Exits the enclosing loop",
    },
    KeywordEntry {
        name: "continue",
        kind: KeywordKind::Control,
        summary: "Skips to the next loop iteration",
    },
];

/// Program exercising every keyword. Parsed by `catalog_tests`; keep in sync
/// with `KEYWORDS` above.
pub const KEYWORD_PROBE: &str = r#"
plugin "./plugins/video" as Video
component Row2(title: String) {
     Text(title)
}
struct Point { x: Int32 }
app Kw {
    screen Home {
         Text("x")
    }
    state n: Int32 = 0
    let limit: Int32 = 3
    derived doubled = n * 2
    enum Level { low, high }
    async fn load() -> Void {
        await Video.prepare()
    }
    fn compute(values: Array<Int32>) -> Int32 {
        let total: Int32 = 0
        for i in 0..<limit {
            if i == 0 {
                continue
            } else {
                total = total + i
            }
        }
        while total > 100 {
            break
        }
        try {
            total = compute(values)
        } catch {
            case Video.Playback.Failed { total = 0 }
            else { total = 1 }
        }
        return total
    }

        Text("x")

}
"#;

pub const TYPES: &[TypeEntry] = &[
    TypeEntry {
        name: "String",
        summary: "UTF-8 string",
    },
    TypeEntry {
        name: "Bool",
        summary: "Boolean value (true or false)",
    },
    TypeEntry {
        name: "Int8",
        summary: "8-bit signed integer",
    },
    TypeEntry {
        name: "Int16",
        summary: "16-bit signed integer",
    },
    TypeEntry {
        name: "Int32",
        summary: "32-bit signed integer",
    },
    TypeEntry {
        name: "Int64",
        summary: "64-bit signed integer",
    },
    TypeEntry {
        name: "UInt8",
        summary: "8-bit unsigned integer",
    },
    TypeEntry {
        name: "UInt16",
        summary: "16-bit unsigned integer",
    },
    TypeEntry {
        name: "UInt32",
        summary: "32-bit unsigned integer",
    },
    TypeEntry {
        name: "UInt64",
        summary: "64-bit unsigned integer",
    },
    TypeEntry {
        name: "Float32",
        summary: "32-bit floating point number",
    },
    TypeEntry {
        name: "Float64",
        summary: "64-bit floating point number",
    },
    TypeEntry {
        name: "Bytes",
        summary: "Binary byte buffer",
    },
    TypeEntry {
        name: "Result",
        summary: "Zero-overhead Result<T, E> error handling type",
    },
    TypeEntry {
        name: "Array",
        summary: "Ordered generic list Array<T>",
    },
    TypeEntry {
        name: "Map",
        summary: "Key-value dictionary Map<K, V>",
    },
    TypeEntry {
        name: "Set",
        summary: "Unique element set Set<T>",
    },
    TypeEntry {
        name: "Regex",
        summary: "Reusable native regular expression",
    },
    TypeEntry {
        name: "RegexMatch",
        summary: "Typed regular-expression match, range, and capture groups",
    },
    TypeEntry {
        name: "Range",
        summary: "Half-open UTF-16 source range returned by RegexMatch",
    },
    TypeEntry {
        name: "Pair",
        summary: "Two-element tuple Pair<A, B>",
    },
    TypeEntry {
        name: "Triple",
        summary: "Three-element tuple Triple<A, B, C>",
    },
    TypeEntry {
        name: "Icon",
        summary: "Typed system or custom icon value (Icons.system.* or Icons.<Set>.*)",
    },
    TypeEntry {
        name: "Void",
        summary: "Empty return type for functions",
    },
    TypeEntry {
        name: "Ok",
        summary: "Constructs a successful Result value: Ok(value)",
    },
    TypeEntry {
        name: "Err",
        summary: "Constructs an error Result value: Err(error)",
    },
];

/// Program exercising every builtin type name in a type position plus the
/// `Ok`/`Err` constructors. Parsed by `catalog_tests`.
pub const TYPE_PROBE: &str = r#"
app T {
    state s: String = ""
    state b: Bool = false
    state i8: Int8 = 0
    state i16: Int16 = 0
    state i32: Int32 = 0
    state i64: Int64 = 0
    state u8: UInt8 = 0
    state u16: UInt16 = 0
    state u32: UInt32 = 0
    state u64: UInt64 = 0
    state f32: Float32 = 0
    state f64: Float64 = 0
    state bytes: Bytes = []
    state list: Array<Int32> = []
    state lookup: Map<String, Int32> = [:]
    state unique: Set<Int32> = []
    state expression: Regex = /order-[0-9]+/i
    state match: RegexMatch? = null
    state range: Range? = null
    state pair: Pair<String, Int32> = Pair("", 0)
    state triple: Triple<String, Int32, Bool> = Triple("", 0, false)
    state icon: Icon = Icons.system.search
    fn load() -> Result<Int32, String> {
        return Ok(1)
    }
    fn fail() -> Result<Int32, String> {
        return Err("nope")
    }
    fn noop() -> Void {
    }

        Text("x")

}
"#;

pub const DOT_MODIFIERS: &[DotModifierEntry] = &[
    DotModifierEntry {
        name: "sharedElement",
        summary: "Match a visual element across screen transitions",
        snippet: "sharedElement(id: \"${1:hero}\")",
    },
    DotModifierEntry {
        name: "sharedContainer",
        summary: "Morph container bounds across screen transitions",
        snippet: "sharedContainer(id: \"${1:card}\")",
    },
    DotModifierEntry {
        name: "onTap",
        summary: "Pressable tap action",
        snippet: "onTap {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onChange",
        summary: "Text input change action",
        snippet: "onChange { text ->\n    $0\n}",
    },
    DotModifierEntry {
        name: "onFocus",
        summary: "Text input focus action",
        snippet: "onFocus {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onEditingChanged",
        summary: "Slider horizontal-drag lifecycle action",
        snippet: "onEditingChanged { editing ->\n    $0\n}",
    },
    DotModifierEntry {
        name: "onLongPress",
        summary: "Pressable long-press action with an optional duration",
        snippet: "onLongPress(durationMs: ${1:500}) {\n    $0\n}",
    },
    DotModifierEntry {
        name: "contextMenu",
        summary: "Native context menu actions for a pressable view",
        snippet: "contextMenu {\n    Button(\"Edit\") {\n        $0\n    }\n}",
    },
    DotModifierEntry {
        name: "onDoubleTap",
        summary: "Pressable double-tap action",
        snippet: "onDoubleTap {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onDrag",
        summary: "Pressable drag callback with translation and velocity values",
        snippet: "onDrag { translationX, translationY, velocityX, velocityY ->\n    $0\n}",
    },
    DotModifierEntry {
        name: "onPinch",
        summary: "Pressable pinch callback with a cumulative scale factor",
        snippet: "onPinch { scaleFactor ->\n    $0\n}",
    },
    DotModifierEntry {
        name: "onPointer",
        summary: "Pressable local-coordinate touch lifecycle callback with phase, position, and start coordinates",
        snippet: "onPointer { phase, x, y, startX, startY ->\n    $0\n}",
    },
    DotModifierEntry {
        name: "onRefresh",
        summary: "RefreshControl pull-to-refresh action (required)",
        snippet: "onRefresh {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onDismiss",
        summary: "BottomSheet action after the sheet is dismissed",
        snippet: "onDismiss {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onEndReached",
        summary: "FastList pagination callback",
        snippet: "onEndReached {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onMove",
        summary: "FastList array-item reorder callback with optional enabled state and source/destination indexes",
        snippet: "onMove(enabled: true) { from, to ->\n    $0\n}",
    },
    DotModifierEntry {
        name: "onScroll",
        summary: "FastList scroll-position callback",
        snippet: "onScroll {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onScrollBeginDrag",
        summary: "FastList callback when the user begins dragging",
        snippet: "onScrollBeginDrag {\n    $0\n}",
    },
    DotModifierEntry {
        name: "stickyHeader",
        summary: "FastList sticky header content",
        snippet: "stickyHeader {\n    $0\n}",
    },
    DotModifierEntry {
        name: "sectionHeader",
        summary: "FastList section header content",
        snippet: "sectionHeader {\n    $0\n}",
    },
    DotModifierEntry {
        name: "swipeActions",
        summary: "Native actions for list rows at either edge",
        snippet: "swipeActions(edge: Trailing, allowsFullSwipe: false) {\n    item, index in\n    Button(\"Delete\", icon: \"trash\", tint: \"#C62828\") {\n        $0\n    }\n}",
    },
    DotModifierEntry {
        name: "safeAreaInset",
        summary: "Attach content to a safe edge and accommodate one unambiguous scroll endpoint",
        snippet: "safeAreaInset(edge: Bottom) {\n    $0\n}",
    },
    DotModifierEntry {
        name: "scrollHeader",
        summary: "Attach a pinned, collapsing, or hide-on-scroll header to one vertical scroll owner",
        snippet: "scrollHeader(behavior: ${1:Pinned}, collapsedHeight: ${2:56}) {\n    $0\n}",
    },
    DotModifierEntry {
        name: "onShow",
        summary: "Runs when the software keyboard starts appearing",
        snippet: "onShow { event ->\n    $0\n}",
    },
    DotModifierEntry {
        name: "onHide",
        summary: "Runs when the software keyboard starts disappearing",
        snippet: "onHide { event ->\n    $0\n}",
    },
];

/// Look up a component entry by its source spelling.
pub fn component(name: &str) -> Option<&'static ComponentEntry> {
    COMPONENTS.iter().find(|entry| entry.name == name)
}

/// Look up a keyword entry by its source spelling.
pub fn keyword(name: &str) -> Option<&'static KeywordEntry> {
    KEYWORDS.iter().find(|entry| entry.name == name)
}

/// Look up a builtin type entry by its source spelling.
pub fn builtin_type(name: &str) -> Option<&'static TypeEntry> {
    TYPES.iter().find(|entry| entry.name == name)
}

/// Look up a trailing dot-modifier entry by its source spelling.
pub fn dot_modifier(name: &str) -> Option<&'static DotModifierEntry> {
    DOT_MODIFIERS.iter().find(|entry| entry.name == name)
}

// ---------------------------------------------------------------------------
// Declarative component schemas.
//
// The tables above describe IDE vocabulary (names, summaries, snippets).
// The schemas below are the single source of truth for component *shape*:
// argument names and requirements, child-block models, trailing dot-modifier
// models, documentation keys, and semantic feature tags. The parser validates
// invocations against these schemas and produces a generic syntactic
// `ComponentInvocation` (see `ast.rs`); semantic lowering converts each
// invocation into the existing typed IR nodes, so generated code stays fully
// specialized with no runtime maps or reflection.
// ---------------------------------------------------------------------------

/// How a component accepts its parenthesized head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParensModel {
    /// No parenthesis group at all; a `(` is a syntax error (`onAppear`).
    None,
    /// `(...)` may be omitted (`Column`, `KeyboardAware`).
    Optional,
    /// `Name(...)` is required (`Text`, `TextInput`, ...).
    Required,
    /// `Name()` with exactly empty parens (`Content`).
    Empty,
}

/// A leading positional expression before any named options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionalModel {
    /// No positional value (`Column(value: ...)` is rejected).
    None,
    /// Exactly one required positional expression (`Text("label", ...)`).
    Single,
    /// Zero or one positional expression (`NavigationTitle("label", ...)`).
    OptionalSingle,
    /// FastList source grammar: a positional collection, `count:`, or
    /// `sections:`, parsed by the dedicated source reader.
    ListSource,
}

/// A named option accepted inside the parenthesis group.
pub struct ArgSchema {
    /// Option name exactly as written in `.nx` source.
    pub name: &'static str,
    /// Whether omitting the option is a compile error.
    pub required: bool,
    /// Exact diagnostics when a required option is missing. Defaults to
    /// `"{Component} requires `{name}`"` when `None`.
    pub required_message: Option<&'static str>,
}

/// A group of options of which exactly one must be present.
pub struct ExclusiveGroup {
    /// Competing option names.
    pub options: &'static [&'static str],
    /// Diagnostics when none is present.
    pub missing_message: &'static str,
    /// Diagnostics when more than one is present.
    pub both_message: &'static str,
}

/// The child block a component accepts after its head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildModel {
    /// No trailing block (`Text`, `Switch`, ...).
    None,
    /// A required `{ ... }` node block (`Column`, `Link`, ...).
    Nodes,
    /// An optional `{ ... }` node block (`NavigationTitle`).
    OptionalNodes,
    /// An optional trailing action block (`Button`, `TextInput`).
    OptionalActions,
    /// A required trailing action block (`onAppear` family).
    RequiredActions,
    /// `AppBottomBar` tab declarations.
    Tabs,
    /// `NavigationSplitView` sidebar and detail blocks.
    SplitPanes,
    /// FastList row bindings plus row body.
    ListRows,
    /// Typed array bindings plus child body for ForEach.
    ForEachRows,
}

/// The payload a trailing dot-modifier accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModifierBody {
    /// A value-only modifier with no trailing block.
    None,
    /// `.onTap { ... }` action statements.
    Actions,
    /// Event parameter bindings followed by action statements.
    EventActions,
    /// `.stickyHeader { ... }` child nodes.
    Nodes,
    /// Child nodes with optional explicit lexical bindings.
    BoundNodes,
}

/// A trailing `.name { ... }` modifier accepted after a component block.
pub struct ModifierSchema {
    /// Modifier name exactly as written in `.nx` source.
    pub name: &'static str,
    /// Named options accepted before the modifier's trailing block.
    pub arguments: &'static [ArgSchema],
    /// Whether the modifier body holds actions or nodes.
    pub body: ModifierBody,
    /// Whether omitting the modifier is a compile error.
    pub required: bool,
}

/// Semantic target for a modifier registered in the shared view-modifier
/// catalog. The parser accepts the modifier at any component invocation;
/// semantic lowering validates scroll-owner-only targets against typed IR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewModifierTarget {
    AnyView,
    ScrollOwner,
}

/// A shared behavioral modifier that can be attached to a rendered view.
pub struct SharedViewModifierSchema {
    pub modifier: ModifierSchema,
    pub target: ViewModifierTarget,
}

/// Primary purpose used to group components in the generated reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureTag {
    Layout,
    Typography,
    Controls,
    Interactivity,
    Navigation,
    Lifecycle,
    Lists,
    Tabs,
    Refresh,
    Theming,
    Accessibility,
    Media,
    Overlays,
    Composition,
}

/// Declarative shape of one built-in component.
pub struct ComponentSchema {
    /// Component name exactly as written in `.nx` source.
    pub name: &'static str,
    /// Generated documentation anchor, e.g. `"components/layout.md#column"`.
    pub doc: &'static str,
    /// Semantic feature families this component belongs to.
    pub features: &'static [FeatureTag],
    /// Parenthesized-head model.
    pub parens: ParensModel,
    /// Leading positional value model.
    pub positional: PositionalModel,
    /// Named options accepted inside the parenthesis group.
    pub arguments: &'static [ArgSchema],
    /// Exactly-one-of option groups.
    pub exclusive: &'static [ExclusiveGroup],
    /// Trailing child-block model.
    pub children: ChildModel,
    /// Trailing dot-modifiers.
    pub modifiers: &'static [ModifierSchema],
    /// Leading keywords accepted before the head (`onAppear async`).
    pub flags: &'static [&'static str],
    /// Diagnostics when a trailing `{ ... }` or bare modifier word follows
    /// the component instead of dot syntax. `None` disables the check.
    pub trailing_message: Option<&'static str>,
}

/// Shared modifiers which are applied to an existing rendered view. Their
/// parser entries are enabled only while typed lowering, both AOT generators,
/// and both DevRuntimes have corresponding implementations.
pub const SHARED_VIEW_MODIFIERS: &[SharedViewModifierSchema] = &[
    SharedViewModifierSchema {
        modifier: ModifierSchema {
            name: "safeAreaInset",
            arguments: &[ArgSchema {
                name: "edge",
                required: true,
                required_message: Some("modifier `.safeAreaInset` requires `edge`"),
            }],
            body: ModifierBody::Nodes,
            required: false,
        },
        target: ViewModifierTarget::AnyView,
    },
    SharedViewModifierSchema {
        modifier: ModifierSchema {
            name: "scrollHeader",
            arguments: &[
                ArgSchema {
                    name: "behavior",
                    required: false,
                    required_message: None,
                },
                ArgSchema {
                    name: "collapsedHeight",
                    required: false,
                    required_message: None,
                },
            ],
            body: ModifierBody::Nodes,
            required: false,
        },
        target: ViewModifierTarget::ScrollOwner,
    },
];

/// Find a modifier declared either by a component or by the shared view
/// catalog. Component declarations take precedence so existing syntax remains
/// stable if a future shared modifier uses the same spelling.
pub fn modifier_schema_for<'a>(
    component_modifiers: &'a [ModifierSchema],
    view_modifiers: &'a [SharedViewModifierSchema],
    name: &str,
) -> Option<&'a ModifierSchema> {
    component_modifiers
        .iter()
        .find(|modifier| modifier.name == name)
        .or_else(|| {
            view_modifiers
                .iter()
                .find(|modifier| modifier.modifier.name == name)
                .map(|modifier| &modifier.modifier)
        })
}

/// Human-facing type/default/behavior documentation for a component argument.
/// Kept beside the parser catalog so the published parameter table can be
/// generated and checked against the accepted language.
pub struct ComponentParameterDoc {
    pub name: &'static str,
    pub type_name: &'static str,
    pub default: &'static str,
    pub behavior: &'static str,
}

/// Complete argument documentation for the native Canvas and its child DSL.
/// Tuples are (component, argument, type, default, behavior).
pub const CANVAS_PARAMETER_DOCS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "Canvas",
        "width",
        "`Dimension`",
        "Required",
        "Native surface width in points on iOS and dp on Android.",
    ),
    (
        "Canvas",
        "height",
        "`Dimension`",
        "Required",
        "Native surface height in points on iOS and dp on Android.",
    ),
    (
        "Canvas",
        "coordinateWidth",
        "`Float64`",
        "Omitted",
        "Logical drawing width; set together with `coordinateHeight` to scale the drawing to the surface.",
    ),
    (
        "Canvas",
        "coordinateHeight",
        "`Float64`",
        "Omitted",
        "Logical drawing height; set together with `coordinateWidth`; each axis scales independently.",
    ),
    (
        "Canvas",
        "background",
        "`Color`",
        "Transparent",
        "Optional surface background; dynamic expressions use a `String` hex color.",
    ),
    (
        "Canvas",
        "padding",
        "`Number` or `Insets`",
        "0 on every edge",
        "Insets the canvas content.",
    ),
    (
        "Canvas",
        "margin",
        "`Number` or `Insets`",
        "0 on every edge",
        "Adds space outside the canvas surface.",
    ),
    (
        "Canvas",
        "accessibilityLabel",
        "`String`",
        "Omitted",
        "Accessible name; required when any other accessibility option is set. Literal labels must not be empty.",
    ),
    (
        "Canvas",
        "accessibilityHint",
        "`String`",
        "Omitted",
        "Optional localized accessibility hint.",
    ),
    (
        "Canvas",
        "accessibilityValue",
        "`String`",
        "Omitted",
        "Optional localized value announced by assistive technology.",
    ),
    (
        "Canvas",
        "accessibilityRole",
        "`None`, `Button`, `Link`, `Header`, or `Image`",
        "`None`",
        "Optional accessibility role override.",
    ),
    (
        "Circle",
        "centerX",
        "`Float64`",
        "Required",
        "Horizontal center coordinate; negative values are allowed.",
    ),
    (
        "Circle",
        "centerY",
        "`Float64`",
        "Required",
        "Vertical center coordinate; negative values are allowed.",
    ),
    (
        "Circle",
        "radius",
        "`Float64`",
        "Required",
        "Circle radius, clamped to zero or greater.",
    ),
    (
        "Circle",
        "fill",
        "`Color`",
        "Required",
        "Interior color; static color or theme token, or a dynamic hex `String` expression.",
    ),
    (
        "Circle",
        "stroke",
        "`Color`",
        "Omitted",
        "Optional outline color.",
    ),
    (
        "Circle",
        "strokeWidth",
        "`Float64`",
        "`1` with `stroke`",
        "Outline width, clamped to zero or greater; ignored without `stroke`.",
    ),
    (
        "Rectangle",
        "x",
        "`Float64`",
        "Required",
        "Left edge coordinate; negative values are allowed.",
    ),
    (
        "Rectangle",
        "y",
        "`Float64`",
        "Required",
        "Top edge coordinate; negative values are allowed.",
    ),
    (
        "Rectangle",
        "width",
        "`Float64`",
        "Required",
        "Rectangle width, clamped to zero or greater.",
    ),
    (
        "Rectangle",
        "height",
        "`Float64`",
        "Required",
        "Rectangle height, clamped to zero or greater.",
    ),
    (
        "Rectangle",
        "cornerRadius",
        "`Float64`",
        "`0`",
        "Rounded corner radius, clamped to zero or greater.",
    ),
    (
        "Rectangle",
        "fill",
        "`Color`",
        "Required",
        "Interior color; static color or theme token, or a dynamic hex `String` expression.",
    ),
    (
        "Rectangle",
        "stroke",
        "`Color`",
        "Omitted",
        "Optional outline color.",
    ),
    (
        "Rectangle",
        "strokeWidth",
        "`Float64`",
        "`1` with `stroke`",
        "Outline width, clamped to zero or greater; ignored without `stroke`.",
    ),
    (
        "Line",
        "startX",
        "`Float64`",
        "Required",
        "Horizontal start coordinate; negative values are allowed.",
    ),
    (
        "Line",
        "startY",
        "`Float64`",
        "Required",
        "Vertical start coordinate; negative values are allowed.",
    ),
    (
        "Line",
        "endX",
        "`Float64`",
        "Required",
        "Horizontal end coordinate; negative values are allowed.",
    ),
    (
        "Line",
        "endY",
        "`Float64`",
        "Required",
        "Vertical end coordinate; negative values are allowed.",
    ),
    (
        "Line",
        "color",
        "`Color`",
        "Required",
        "Stroke color; static color or theme token, or a dynamic hex `String` expression.",
    ),
    (
        "Line",
        "width",
        "`Float64`",
        "`1`",
        "Stroke width, clamped to zero or greater.",
    ),
    (
        "Path",
        "fill",
        "`Color`",
        "Required",
        "Interior color; open contours are implicitly closed for filling.",
    ),
    (
        "Path",
        "stroke",
        "`Color`",
        "Omitted",
        "Optional outline color.",
    ),
    (
        "Path",
        "strokeWidth",
        "`Float64`",
        "`1` with `stroke`",
        "Outline width, clamped to zero or greater; ignored without `stroke`.",
    ),
    (
        "CanvasImage",
        "asset",
        "`String` literal",
        "Required",
        "Bundled image asset filename (supports optional sprite sub-rectangle).",
    ),
    (
        "CanvasImage",
        "x",
        "`Float64`",
        "Required",
        "Horizontal destination origin; negative values are allowed.",
    ),
    (
        "CanvasImage",
        "y",
        "`Float64`",
        "Required",
        "Vertical destination origin; negative values are allowed.",
    ),
    (
        "CanvasImage",
        "width",
        "`Float64`",
        "Required",
        "Destination width in Canvas units, clamped to zero or greater.",
    ),
    (
        "CanvasImage",
        "height",
        "`Float64`",
        "Required",
        "Destination height in Canvas units, clamped to zero or greater.",
    ),
    (
        "CanvasImage",
        "srcX",
        "`Float64`",
        "Omitted",
        "Optional sprite crop origin X in image pixels; requires `srcY`, `srcWidth`, and `srcHeight`.",
    ),
    (
        "CanvasImage",
        "srcY",
        "`Float64`",
        "Omitted",
        "Optional sprite crop origin Y in image pixels; requires `srcX`, `srcWidth`, and `srcHeight`.",
    ),
    (
        "CanvasImage",
        "srcWidth",
        "`Float64`",
        "Omitted",
        "Optional sprite crop width in image pixels; requires `srcX`, `srcY`, and `srcHeight`.",
    ),
    (
        "CanvasImage",
        "srcHeight",
        "`Float64`",
        "Omitted",
        "Optional sprite crop height in image pixels; requires `srcX`, `srcY`, and `srcWidth`.",
    ),
    (
        "CanvasImage",
        "opacity",
        "`Float64`",
        "`1.0`",
        "Image opacity multiplier (`0.0` through `1.0`).",
    ),
    (
        "CanvasText",
        "text",
        "`String`",
        "Required",
        "Text string rendered at the target Canvas coordinates.",
    ),
    (
        "CanvasText",
        "x",
        "`Float64`",
        "Required",
        "Horizontal anchor coordinate; negative values are allowed.",
    ),
    (
        "CanvasText",
        "y",
        "`Float64`",
        "Required",
        "Vertical anchor coordinate; negative values are allowed.",
    ),
    (
        "CanvasText",
        "color",
        "`Color`",
        "Required",
        "Text color; static color or theme token, or a dynamic hex `String` expression.",
    ),
    (
        "CanvasText",
        "fontSize",
        "`Float64`",
        "`12`",
        "Font size in points/sp.",
    ),
    (
        "CanvasText",
        "bold",
        "`Bool`",
        "`false`",
        "Use a bold typeface weight when true.",
    ),
    (
        "CanvasText",
        "centered",
        "`Bool`",
        "`false`",
        "Center the glyph bounds on `(x, y)` instead of top-leading alignment.",
    ),
    (
        "MoveTo",
        "x",
        "`Float64`",
        "Required",
        "Horizontal coordinate for the new contour start.",
    ),
    (
        "MoveTo",
        "y",
        "`Float64`",
        "Required",
        "Vertical coordinate for the new contour start.",
    ),
    (
        "LineTo",
        "x",
        "`Float64`",
        "Required",
        "Horizontal end coordinate for the line segment.",
    ),
    (
        "LineTo",
        "y",
        "`Float64`",
        "Required",
        "Vertical end coordinate for the line segment.",
    ),
    (
        "QuadraticTo",
        "controlX",
        "`Float64`",
        "Required",
        "Horizontal quadratic Bézier control point.",
    ),
    (
        "QuadraticTo",
        "controlY",
        "`Float64`",
        "Required",
        "Vertical quadratic Bézier control point.",
    ),
    (
        "QuadraticTo",
        "x",
        "`Float64`",
        "Required",
        "Horizontal end coordinate for the curve.",
    ),
    (
        "QuadraticTo",
        "y",
        "`Float64`",
        "Required",
        "Vertical end coordinate for the curve.",
    ),
    (
        "CubicTo",
        "control1X",
        "`Float64`",
        "Required",
        "Horizontal first cubic Bézier control point.",
    ),
    (
        "CubicTo",
        "control1Y",
        "`Float64`",
        "Required",
        "Vertical first cubic Bézier control point.",
    ),
    (
        "CubicTo",
        "control2X",
        "`Float64`",
        "Required",
        "Horizontal second cubic Bézier control point.",
    ),
    (
        "CubicTo",
        "control2Y",
        "`Float64`",
        "Required",
        "Vertical second cubic Bézier control point.",
    ),
    (
        "CubicTo",
        "x",
        "`Float64`",
        "Required",
        "Horizontal curve end coordinate.",
    ),
    (
        "CubicTo",
        "y",
        "`Float64`",
        "Required",
        "Vertical curve end coordinate.",
    ),
    (
        "ClosePath",
        "—",
        "—",
        "—",
        "Closes the current contour; another `MoveTo` is required before the next segment.",
    ),
];

pub fn render_canvas_parameter_table() -> String {
    use std::fmt::Write as _;

    let mut out = String::from(
        "| Component | Argument | Type | Default | Behavior |\n|---|---|---|---|---|\n",
    );
    for (component, name, type_name, default, behavior) in CANVAS_PARAMETER_DOCS {
        let _ = writeln!(
            out,
            "| `{component}` | `{name}` | {type_name} | {default} | {behavior} |"
        );
    }
    out.trim_end().to_owned()
}

/// Named arguments of the Row/Column animation preset.
pub const MARQUEE_PARAMETER_DOCS: &[ComponentParameterDoc] = &[
    ComponentParameterDoc {
        name: "edgeFade",
        type_name: "nonnegative finite numeric literal",
        default: "0",
        behavior: "Alpha fade length at each viewport edge in points/dp; clamped to half the viewport; disabled for fitting content or accessibility-stationary motion",
    },
    ComponentParameterDoc {
        name: "speed",
        type_name: "positive finite numeric literal",
        default: "32",
        behavior: "Logical units per second; points on iOS and dp on Android",
    },
    ComponentParameterDoc {
        name: "gap",
        type_name: "nonnegative finite numeric literal",
        default: "24",
        behavior: "Logical distance between repeated renderings; independent of container gap",
    },
    ComponentParameterDoc {
        name: "delay",
        type_name: "nonnegative finite numeric literal",
        default: "1",
        behavior: "Seconds before first motion or after a content/layout restart; not between cycles",
    },
    ComponentParameterDoc {
        name: "playing",
        type_name: "Bool expression",
        default: "true",
        behavior: "Pauses and resumes the current position; lifecycle and accessibility restrictions still apply",
    },
];

pub fn render_marquee_parameter_table() -> String {
    render_parameter_table("Parameter", MARQUEE_PARAMETER_DOCS)
}

pub const TEXT_INPUT_PARAMETER_DOCS: &[ComponentParameterDoc] = &[
    ComponentParameterDoc {
        name: "value",
        type_name: "mutable `String` state",
        default: "Required",
        behavior: "Current text; native edits update the bound state before `.onChange` runs",
    },
    ComponentParameterDoc {
        name: "placeholder",
        type_name: "`String` literal",
        default: "Required",
        behavior: "Shown while the bound value is empty and automatically localized",
    },
    ComponentParameterDoc {
        name: "comment",
        type_name: "`String` literal",
        default: "Omitted",
        behavior: "Translator context for the placeholder",
    },
    ComponentParameterDoc {
        name: "keyboardType",
        type_name: "`Text`, `Number`, `Email`, `Phone`, or `Url`",
        default: "`Text`",
        behavior: "Selects the native keyboard layout",
    },
    ComponentParameterDoc {
        name: "isSecure",
        type_name: "`Bool`",
        default: "`false`",
        behavior: "Masks the entered text and selects secure-entry behavior",
    },
    ComponentParameterDoc {
        name: "autofill",
        type_name: "`Username`, `Password`, or `OneTimeCode`",
        default: "Omitted",
        behavior: "Hints the native autofill service about the expected value",
    },
    ComponentParameterDoc {
        name: "returnKeyType",
        type_name: "`Done`, `Search`, `Send`, or `Next`",
        default: "Native default; `Done` for an action block and `Search` for `searchable`",
        behavior: "Sets the keyboard action; submit actions run before native dismissal",
    },
    ComponentParameterDoc {
        name: "multiline",
        type_name: "`Bool`",
        default: "`false`",
        behavior: "Uses a vertically expanding native text control; submit action blocks are not supported",
    },
    ComponentParameterDoc {
        name: "autocorrect",
        type_name: "`Bool`",
        default: "Platform default",
        behavior: "Enables or disables native spelling correction",
    },
    ComponentParameterDoc {
        name: "capitalization",
        type_name: "`None`, `Sentences`, `Words`, or `Characters`",
        default: "`Sentences`",
        behavior: "Selects automatic capitalization behavior",
    },
    ComponentParameterDoc {
        name: "focused",
        type_name: "`Bool` expression",
        default: "`false`",
        behavior: "Requests keyboard focus once when the native input mounts; changing it later does not control focus",
    },
    ComponentParameterDoc {
        name: "ref",
        type_name: "`ComponentRef<TextInput>`",
        default: "Omitted",
        behavior: "Provides `.focus()` and `.blur()` actions for the mounted input",
    },
    ComponentParameterDoc {
        name: "maxLength",
        type_name: "positive integer literal",
        default: "Unlimited",
        behavior: "Bounds user-perceived Unicode characters accepted from native editing",
    },
    ComponentParameterDoc {
        name: "font",
        type_name: "`Body` or `Title3`",
        default: "Platform default",
        behavior: "Selects a shared native text style",
    },
    ComponentParameterDoc {
        name: "fontSize",
        type_name: "non-negative number or `FontSize` theme token",
        default: "Platform default",
        behavior: "Sets entered-text and placeholder size in points on iOS and `sp` on Android",
    },
    ComponentParameterDoc {
        name: "fontFamily",
        type_name: "font-family `String` or font-family theme token",
        default: "`Theme.Default` when declared, otherwise platform default",
        behavior: "Selects an automatically discovered font family from `assets/fonts/` and resolves its closest packaged face for `fontWeight`",
    },
    ComponentParameterDoc {
        name: "textColor",
        type_name: "hex color `String` or color theme token",
        default: "Platform default",
        behavior: "Sets the entered-text color",
    },
    ComponentParameterDoc {
        name: "placeholderColor",
        type_name: "hex color `String` or color theme token",
        default: "`#8E8E93`",
        behavior: "Sets the placeholder color independently of entered text",
    },
    ComponentParameterDoc {
        name: "clearable",
        type_name: "`Bool`",
        default: "`false`",
        behavior: "Shows an inline clear control on both platforms; clearing updates value and fires onChange",
    },
    ComponentParameterDoc {
        name: "minLines",
        type_name: "positive integer literal",
        default: "1",
        behavior: "Minimum visible line count; requires `multiline: true`",
    },
    ComponentParameterDoc {
        name: "maxLines",
        type_name: "positive integer literal",
        default: "Unlimited",
        behavior: "Maximum explicit input lines and visible line count; rejects edits adding excess line breaks; requires `multiline: true`",
    },
    ComponentParameterDoc {
        name: "searchable",
        type_name: "`Bool`",
        default: "`false`",
        behavior: "Adds a native search icon and uses the Search return-key action; cannot be combined with multiline or submit actions",
    },
];

pub const TEXT_INPUT_EVENT_DOCS: &[ComponentParameterDoc] = &[
    ComponentParameterDoc {
        name: "action block",
        type_name: "actions",
        default: "Omitted",
        behavior: "Runs on submit for a single-line field; defaults the return key to `Done`",
    },
    ComponentParameterDoc {
        name: ".onChange",
        type_name: "one `String` binding and actions",
        default: "Omitted",
        behavior: "Runs after user-driven edits with the new text bound to its parameter; programmatic state changes do not trigger it",
    },
    ComponentParameterDoc {
        name: ".onFocus",
        type_name: "actions",
        default: "Omitted",
        behavior: "Runs when the field gains native focus; does not require a focus state",
    },
];

pub fn render_text_input_parameter_table() -> String {
    render_parameter_table("Parameter", TEXT_INPUT_PARAMETER_DOCS)
}

pub fn render_text_input_event_table() -> String {
    render_parameter_table("Action or modifier", TEXT_INPUT_EVENT_DOCS)
}

fn render_parameter_table(heading: &str, parameters: &[ComponentParameterDoc]) -> String {
    use std::fmt::Write as _;

    let mut out = format!("| {heading} | Type | Default | Behavior |\n|---|---|---|---|\n");
    for parameter in parameters {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            parameter.name, parameter.type_name, parameter.default, parameter.behavior
        );
    }
    out.trim_end().to_owned()
}

pub const SLIDER_PARAMETER_DOCS: &[ComponentParameterDoc] = &[
    ComponentParameterDoc {
        name: "value",
        type_name: "mutable `Float64` state",
        default: "Required",
        behavior: "Current slider value; updated before `.onChange` actions run",
    },
    ComponentParameterDoc {
        name: "min",
        type_name: "`Float64` expression",
        default: "Required",
        behavior: "Lower end of the value range",
    },
    ComponentParameterDoc {
        name: "max",
        type_name: "`Float64` expression",
        default: "Required",
        behavior: "Upper end of the range; must be greater than `min` when rendered",
    },
    ComponentParameterDoc {
        name: "step",
        type_name: "non-negative `Float64` literal",
        default: "Optional; `0.0` (continuous)",
        behavior: "Positive values quantize interaction; omitted or `0.0` keeps continuous native values",
    },
    ComponentParameterDoc {
        name: "showStepIndicators",
        type_name: "`Bool`",
        default: "`true`",
        behavior: "Shows native tick marks on stepped sliders; iOS displays them on iOS 26 and later",
    },
    ComponentParameterDoc {
        name: "tint",
        type_name: "color expression (`String`) or `String` state",
        default: "Platform accent",
        behavior: "Filled portion of the track",
    },
    ComponentParameterDoc {
        name: "trackColor",
        type_name: "color expression (`String`) or `String` state",
        default: "Native platform color",
        behavior: "Retained for source compatibility; native track styling takes precedence",
    },
    ComponentParameterDoc {
        name: "thumbColor",
        type_name: "color expression (`String`) or `String` state",
        default: "Native platform color",
        behavior: "Retained for source compatibility; native thumb styling takes precedence",
    },
    ComponentParameterDoc {
        name: "trackHeight",
        type_name: "positive `Dp` number",
        default: "Native platform size",
        behavior: "Retained for source compatibility; native control sizing takes precedence",
    },
    ComponentParameterDoc {
        name: "thumbSize",
        type_name: "positive `Dp` number",
        default: "Native platform size",
        behavior: "Retained for source compatibility; native control sizing takes precedence",
    },
    ComponentParameterDoc {
        name: "hitSlop",
        type_name: "non-negative `Dp` number",
        default: "Native platform hit area",
        behavior: "Retained for source compatibility; native control hit testing takes precedence",
    },
];

pub const SLIDER_EVENT_DOCS: &[ComponentParameterDoc] = &[
    ComponentParameterDoc {
        name: ".onChange",
        type_name: "one `Float64` binding and actions",
        default: "Omitted",
        behavior: "Runs as the bound value changes; its `Float64` parameter is commonly named `value` and tap and drag input are supported",
    },
    ComponentParameterDoc {
        name: ".onEditingChanged",
        type_name: "one `Bool` binding and actions",
        default: "Omitted",
        behavior: "Runs with `true` when native editing begins and `false` when it ends; its `Bool` parameter is commonly named `editing`",
    },
];

pub fn render_slider_parameter_table() -> String {
    use std::fmt::Write as _;

    let mut out = String::from("| Parameter | Type | Default | Behavior |\n|---|---|---|---|\n");
    for parameter in SLIDER_PARAMETER_DOCS {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            parameter.name, parameter.type_name, parameter.default, parameter.behavior
        );
    }
    out.trim_end().to_owned()
}

pub fn render_slider_event_table() -> String {
    use std::fmt::Write as _;

    let mut out = String::from("| Modifier | Type | Default | Behavior |\n|---|---|---|---|\n");
    for event in SLIDER_EVENT_DOCS {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            event.name, event.type_name, event.default, event.behavior
        );
    }
    out.trim_end().to_owned()
}

pub const SEGMENTED_CONTROL_PARAMETER_DOCS: &[ComponentParameterDoc] = &[
    ComponentParameterDoc {
        name: "items",
        type_name: "`Array<String>`",
        default: "Required",
        behavior: "Labels and values for the equal-width choices",
    },
    ComponentParameterDoc {
        name: "selected",
        type_name: "mutable `String` state",
        default: "Required",
        behavior: "Current choice; updated when a segment is tapped",
    },
    ComponentParameterDoc {
        name: "animation",
        type_name: "`Spring`, `Tween`, or easing preset",
        default: "Platform default",
        behavior: "Selection movement timing",
    },
    ComponentParameterDoc {
        name: "accessibilityLabel",
        type_name: "`String`",
        default: "Automatic",
        behavior: "Optional VoiceOver/TalkBack control name",
    },
    ComponentParameterDoc {
        name: "comment",
        type_name: "`String`",
        default: "`null`",
        behavior: "Translator note for literal choice labels",
    },
    ComponentParameterDoc {
        name: "tint",
        type_name: "color string or `String` state",
        default: "Platform default",
        behavior: "Fill color of the selected segment",
    },
    ComponentParameterDoc {
        name: "background",
        type_name: "color string or `String` state",
        default: "Platform default",
        behavior: "Segment track fill color",
    },
    ComponentParameterDoc {
        name: "selectedTextColor",
        type_name: "color string or `String` state",
        default: "Platform default",
        behavior: "Label color for the selected segment",
    },
    ComponentParameterDoc {
        name: "textColor",
        type_name: "color string or `String` state",
        default: "Platform default",
        behavior: "Label color for unselected segments",
    },
    ComponentParameterDoc {
        name: "fontSize",
        type_name: "non-negative `Sp` number",
        default: "Platform typography",
        behavior: "Label text size; uses the platform unit (points on iOS, sp on Android)",
    },
    ComponentParameterDoc {
        name: "fontWeight",
        type_name: "`Normal`, `Medium`, `Semibold`, or `Bold`",
        default: "Platform typography",
        behavior: "Label text weight",
    },
    ComponentParameterDoc {
        name: "height",
        type_name: "non-negative `Dp` number",
        default: "32 dp when custom styling is used",
        behavior: "Track height; touch area remains at least 48 dp",
    },
    ComponentParameterDoc {
        name: "cornerRadius",
        type_name: "non-negative `Dp` number",
        default: "Half the track height (pill)",
        behavior: "Track and selected-segment corner radius",
    },
    ComponentParameterDoc {
        name: "borderColor",
        type_name: "color string or `String` state",
        default: "No border",
        behavior: "Track outline color",
    },
    ComponentParameterDoc {
        name: "borderWidth",
        type_name: "non-negative `Dp` number",
        default: "1 dp with `borderColor`; otherwise 0 dp",
        behavior: "Track outline width; uses the platform outline color when no color is supplied",
    },
];

pub fn render_segmented_control_parameter_table() -> String {
    use std::fmt::Write as _;

    let mut out = String::from("| Parameter | Type | Default | Behavior |\n|---|---|---|---|\n");
    for parameter in SEGMENTED_CONTROL_PARAMETER_DOCS {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            parameter.name, parameter.type_name, parameter.default, parameter.behavior
        );
    }
    out.trim_end().to_owned()
}

pub const BOTTOM_SHEET_PARAMETER_DOCS: &[ComponentParameterDoc] = &[
    ComponentParameterDoc {
        name: "ref",
        type_name: "`ComponentRef<BottomSheet>`",
        default: "Omitted",
        behavior: "Controls presentation through the typed `present()` and `dismiss()` methods",
    },
    ComponentParameterDoc {
        name: "isPresented",
        type_name: "mutable `Bool` binding",
        default: "Omitted",
        behavior: "Binds sheet visibility directly to a mutable boolean state without requiring a `ComponentRef`",
    },
    ComponentParameterDoc {
        name: "contentSized",
        type_name: "`Bool`",
        default: "`false`",
        behavior: "Fits the sheet to its laid-out content; cannot be combined with `detents` or `initialDetent`",
    },
    ComponentParameterDoc {
        name: "contentPadding",
        type_name: "non-negative `Dp` number",
        default: "0 dp",
        behavior: "Uniform inset around sheet content; explicit child padding adds to it",
    },
    ComponentParameterDoc {
        name: "cornerRadius",
        type_name: "non-negative `Dp` number",
        default: "Platform sheet shape",
        behavior: "Sets the top radius on Android and on all supported iOS versions through SwiftUI or UIKit",
    },
    ComponentParameterDoc {
        name: "detents",
        type_name: "`Array<Float64>` fractions in `(0, 1]`",
        default: "`[0.5, 1.0]`",
        behavior: "Available resting heights as fractions of screen height; at least one unique ascending value is required",
    },
    ComponentParameterDoc {
        name: "initialDetent",
        type_name: "`Float64` fraction in `(0, 1]`",
        default: "First entry in `detents`",
        behavior: "Initial resting height; must match one configured detent",
    },
    ComponentParameterDoc {
        name: "showDragIndicator",
        type_name: "`Bool`",
        default: "`true`",
        behavior: "Shows or hides the platform-native drag indicator",
    },
    ComponentParameterDoc {
        name: "allowsDismissal",
        type_name: "`Bool`",
        default: "`true`",
        behavior: "Allows drag dismissal and outside-tap dismissal for modal sheets; Android Back also obeys `shouldDismissOnBackPress`; `ref.dismiss()` can always close the sheet",
    },
    ComponentParameterDoc {
        name: "allowsBackgroundInteraction",
        type_name: "`Bool`",
        default: "`false`",
        behavior: "Removes the modal barrier and lets taps reach the screen behind the sheet (iOS 16.4+)",
    },
    ComponentParameterDoc {
        name: "shouldDismissOnBackPress",
        type_name: "`Bool`",
        default: "`true`",
        behavior: "On Android, Back dismisses when `allowsDismissal` is also true; otherwise Back is consumed while the sheet stays open",
    },
    ComponentParameterDoc {
        name: "backgroundColor",
        type_name: "color string or `String` state",
        default: "Platform sheet surface",
        behavior: "Overrides the sheet surface color; use `#00000000` for a transparent surface",
    },
    ComponentParameterDoc {
        name: "scrimColor",
        type_name: "color string or `String` state",
        default: "Platform modal scrim",
        behavior: "Overrides the Android modal dim layer; a transparent color does not remove the modal barrier",
    },
];

pub fn render_bottom_sheet_parameter_table() -> String {
    use std::fmt::Write as _;

    let mut out = String::from("| Parameter | Type | Default | Behavior |\n|---|---|---|---|\n");
    for parameter in BOTTOM_SHEET_PARAMETER_DOCS {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            parameter.name, parameter.type_name, parameter.default, parameter.behavior
        );
    }
    out.trim_end().to_owned()
}

/// An optional named option: `name: ...`.
const fn opt(name: &'static str) -> ArgSchema {
    ArgSchema {
        name,
        required: false,
        required_message: None,
    }
}

/// A required named option with the default
/// `"{Component} requires `{name}`"` diagnostic.
const fn req(name: &'static str) -> ArgSchema {
    ArgSchema {
        name,
        required: true,
        required_message: None,
    }
}

/// A required named option with a custom missing-option diagnostic.
const fn req_msg(name: &'static str, message: &'static str) -> ArgSchema {
    ArgSchema {
        name,
        required: true,
        required_message: Some(message),
    }
}

/// Layout style options shared by `Column`, `Row`, and `Stack`.
const LAYOUT_ARGUMENTS: &[ArgSchema] = &[
    opt("gap"),
    opt("margin"),
    opt("alignment"),
    opt("padding"),
    opt("width"),
    opt("height"),
    opt("minWidth"),
    opt("maxWidth"),
    opt("minHeight"),
    opt("maxHeight"),
    opt("background"),
    opt("cornerRadius"),
    opt("cornerRadiusBottom"),
    opt("borderColor"),
    opt("borderWidth"),
    opt("opacity"),
    opt("scale"),
    opt("scaleY"),
    opt("rotation"),
    opt("offsetY"),
    opt("shadow"),
    opt("blur"),
    opt("clip"),
    opt("zIndex"),
    opt("glass"),
    opt("animation"),
];

/// ScrollView owns its viewport but leaves child arrangement to ordinary
/// layout components such as Column and Row.
const SCROLL_VIEW_ARGUMENTS: &[ArgSchema] = &[
    opt("axis"),
    opt("ref"),
    opt("hideHorizontalScrollbar"),
    opt("hideVerticalScrollbar"),
    opt("margin"),
    opt("padding"),
    opt("width"),
    opt("height"),
    opt("minWidth"),
    opt("maxWidth"),
    opt("minHeight"),
    opt("maxHeight"),
    opt("background"),
    opt("cornerRadius"),
    opt("cornerRadiusBottom"),
    opt("borderColor"),
    opt("borderWidth"),
    opt("opacity"),
    opt("scale"),
    opt("scaleY"),
    opt("rotation"),
    opt("offsetY"),
    opt("shadow"),
    opt("blur"),
    opt("clip"),
    opt("zIndex"),
    opt("glass"),
    opt("animation"),
];

/// Row shares the layout styling options but also exposes placement along its
/// horizontal main axis. `alignment` remains the vertical cross-axis option.
const ROW_LAYOUT_ARGUMENTS: &[ArgSchema] = &[
    opt("gap"),
    opt("margin"),
    opt("alignment"),
    opt("horizontalArrangement"),
    opt("padding"),
    opt("width"),
    opt("height"),
    opt("minWidth"),
    opt("maxWidth"),
    opt("minHeight"),
    opt("maxHeight"),
    opt("background"),
    opt("cornerRadius"),
    opt("cornerRadiusBottom"),
    opt("borderColor"),
    opt("borderWidth"),
    opt("opacity"),
    opt("scale"),
    opt("scaleY"),
    opt("rotation"),
    opt("offsetY"),
    opt("shadow"),
    opt("blur"),
    opt("clip"),
    opt("zIndex"),
    opt("glass"),
    opt("animation"),
];

/// Visual layout options accepted by overlapping `Stack` containers.
const STACK_ARGUMENTS: &[ArgSchema] = &[
    opt("alignment"),
    opt("margin"),
    opt("padding"),
    opt("width"),
    opt("height"),
    opt("minWidth"),
    opt("maxWidth"),
    opt("minHeight"),
    opt("maxHeight"),
    opt("background"),
    opt("cornerRadius"),
    opt("cornerRadiusBottom"),
    opt("borderColor"),
    opt("borderWidth"),
    opt("opacity"),
    opt("scale"),
    opt("scaleY"),
    opt("rotation"),
    opt("offsetY"),
    opt("shadow"),
    opt("blur"),
    opt("clip"),
    opt("zIndex"),
    opt("glass"),
    opt("animation"),
];

/// FastList source keys. The dedicated source reader (`list_source_and_args`
/// in `parser.rs`) consumes these words; they are catalogued here so the
/// argument audit and editor vocabulary cannot drift from the grammar.
pub const FASTLIST_SOURCE_KEYS: &[&str] = &["count", "sections"];
/// FastList row-key option, consumed by the same dedicated source reader.
pub const FASTLIST_KEY_OPTION: &str = "key";
/// Current named options for AppBottomBar tab entries.
pub const BOTTOM_BAR_TAB_ARGUMENTS: &[&str] =
    &["index", "label", "comment", "icon", "badge", "role"];

/// Accessibility options shared by visual built-ins, custom component calls,
/// and qualified native plugin components.
pub const ACCESSIBILITY_ARGUMENTS: &[&str] = &[
    "accessibilityLabel",
    "accessibilityHint",
    "accessibilityValue",
    "accessibilityRole",
];

/// Declarative shape of every built-in component, in `COMPONENTS` order.
/// The parser validates invocations against these schemas; semantic lowering
/// converts each validated invocation into the existing typed IR nodes.
pub const COMPONENT_SCHEMAS: &[ComponentSchema] = &[
    ComponentSchema {
        name: "Column",
        doc: "components/layout.md#column",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: LAYOUT_ARGUMENTS,
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[ModifierSchema {
            name: "sharedContainer",
            arguments: &[req("id")],
            body: ModifierBody::None,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "ScrollView",
        doc: "components/layout.md#scrollview",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: SCROLL_VIEW_ARGUMENTS,
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Row",
        doc: "components/layout.md#row",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: ROW_LAYOUT_ARGUMENTS,
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[ModifierSchema {
            name: "sharedContainer",
            arguments: &[req("id")],
            body: ModifierBody::None,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Stack",
        doc: "components/layout.md#stack",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: STACK_ARGUMENTS,
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[ModifierSchema {
            name: "sharedContainer",
            arguments: &[req("id")],
            body: ModifierBody::None,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Form",
        doc: "components/layout.md#form",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: &[
            opt("showDividers"),
            opt("background"),
            opt("hideHorizontalScrollbar"),
            opt("hideVerticalScrollbar"),
        ],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Section",
        doc: "components/layout.md#section",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: &[
            opt("title"),
            opt("footer"),
            opt("comment"),
            opt("showDividers"),
            opt("background"),
        ],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Spacer",
        doc: "components/layout.md#spacer",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[opt("width"), opt("height")],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Divider",
        doc: "components/layout.md#divider",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("color"), req("thickness")],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Shape",
        doc: "components/layout.md#shape",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("shape"),
            req("width"),
            req("height"),
            req("fill"),
            opt("offsetX"),
            opt("offsetY"),
            opt("animation"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[ModifierSchema {
            name: "sharedElement",
            arguments: &[req("id")],
            body: ModifierBody::None,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Canvas",
        doc: "components/layout.md#canvas",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("width"),
            req("height"),
            opt("coordinateWidth"),
            opt("coordinateHeight"),
            opt("background"),
        ],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Circle",
        doc: "components/layout.md#circle",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("centerX"),
            req("centerY"),
            req("radius"),
            req("fill"),
            opt("stroke"),
            opt("strokeWidth"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Rectangle",
        doc: "components/layout.md#rectangle",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("x"),
            req("y"),
            req("width"),
            req("height"),
            opt("cornerRadius"),
            req("fill"),
            opt("stroke"),
            opt("strokeWidth"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Line",
        doc: "components/layout.md#line",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("startX"),
            req("startY"),
            req("endX"),
            req("endY"),
            req("color"),
            opt("width"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Path",
        doc: "components/layout.md#path",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("fill"), opt("stroke"), opt("strokeWidth")],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "MoveTo",
        doc: "components/layout.md#moveto",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("x"), req("y")],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "LineTo",
        doc: "components/layout.md#lineto",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("x"), req("y")],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "QuadraticTo",
        doc: "components/layout.md#quadraticto",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("controlX"), req("controlY"), req("x"), req("y")],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "CubicTo",
        doc: "components/layout.md#cubicto",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("control1X"),
            req("control1Y"),
            req("control2X"),
            req("control2Y"),
            req("x"),
            req("y"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "ClosePath",
        doc: "components/layout.md#closepath",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "CanvasImage",
        doc: "components/layout.md#canvasimage",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("asset"),
            req("x"),
            req("y"),
            req("width"),
            req("height"),
            opt("srcX"),
            opt("srcY"),
            opt("srcWidth"),
            opt("srcHeight"),
            opt("opacity"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "CanvasText",
        doc: "components/layout.md#canvastext",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("text"),
            req("x"),
            req("y"),
            req("color"),
            opt("fontSize"),
            opt("bold"),
            opt("centered"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Text",
        doc: "components/typography.md#text",
        features: &[FeatureTag::Typography],
        parens: ParensModel::Required,
        positional: PositionalModel::Single,
        arguments: &[
            opt("comment"),
            opt("color"),
            opt("alignment"),
            opt("fontSize"),
            opt("fontStyle"),
            opt("fontDesign"),
            opt("fontFamily"),
            opt("fontWeight"),
            opt("padding"),
            opt("opacity"),
            opt("scale"),
            opt("scaleY"),
            opt("rotation"),
            opt("shadow"),
            opt("blur"),
            opt("clip"),
            opt("zIndex"),
            opt("lineLimit"),
            opt("lineHeight"),
            opt("letterSpacing"),
            opt("strikethrough"),
            opt("italic"),
            opt("underline"),
            opt("selectable"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[ModifierSchema {
            name: "sharedElement",
            arguments: &[req("id")],
            body: ModifierBody::None,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "TextReveal",
        doc: "components/typography.md#textreveal",
        features: &[FeatureTag::Typography],
        parens: ParensModel::Required,
        positional: PositionalModel::Single,
        arguments: &[
            req("segments"),
            req("position"),
            req("isActive"),
            req("isPlaying"),
            req("revealEnabled"),
            req("seekRevision"),
            opt("revealOpacity"),
            opt("leadTime"),
            opt("targetOffset"),
            opt("smoothingDuration"),
            opt("comment"),
            opt("color"),
            opt("alignment"),
            opt("fontSize"),
            opt("fontStyle"),
            opt("fontDesign"),
            opt("fontFamily"),
            opt("fontWeight"),
            opt("padding"),
            opt("opacity"),
            opt("scale"),
            opt("scaleY"),
            opt("rotation"),
            opt("shadow"),
            opt("blur"),
            opt("clip"),
            opt("zIndex"),
            opt("lineLimit"),
            opt("lineHeight"),
            opt("letterSpacing"),
            opt("strikethrough"),
            opt("italic"),
            opt("underline"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "NumberFlow",
        doc: "components/typography.md#numberflow",
        features: &[FeatureTag::Typography],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("value"),
            opt("format"),
            opt("currencyCode"),
            opt("minimumFractionDigits"),
            opt("maximumFractionDigits"),
            opt("animation"),
            opt("comment"),
            opt("color"),
            opt("alignment"),
            opt("fontSize"),
            opt("fontStyle"),
            opt("fontDesign"),
            opt("fontFamily"),
            opt("fontWeight"),
            opt("padding"),
            opt("opacity"),
            opt("scale"),
            opt("scaleY"),
            opt("rotation"),
            opt("shadow"),
            opt("blur"),
            opt("clip"),
            opt("zIndex"),
            opt("lineLimit"),
            opt("lineHeight"),
            opt("letterSpacing"),
            opt("strikethrough"),
            opt("italic"),
            opt("underline"),
            opt("selectable"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "ContentUnavailable",
        doc: "components/layout.md#contentunavailable",
        features: &[
            FeatureTag::Layout,
            FeatureTag::Typography,
            FeatureTag::Media,
        ],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("title"),
            req("icon"),
            opt("description"),
            opt("titleColor"),
            opt("descriptionColor"),
            opt("iconTint"),
            opt("background"),
            opt("comment"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Button",
        doc: "components/controls.md#button",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::Single,
        arguments: &[
            opt("comment"),
            opt("icon"),
            opt("loading"),
            opt("disabled"),
            opt("style"),
            opt("size"),
            opt("shape"),
            opt("tint"),
            opt("glass"),
        ],
        exclusive: &[],
        children: ChildModel::OptionalActions,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "TextInput",
        doc: "components/controls.md#textinput",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("value"),
            req("placeholder"),
            opt("comment"),
            opt("keyboardType"),
            opt("isSecure"),
            opt("autofill"),
            opt("returnKeyType"),
            opt("multiline"),
            opt("autocorrect"),
            opt("capitalization"),
            opt("focused"),
            opt("ref"),
            opt("maxLength"),
            opt("font"),
            opt("fontSize"),
            opt("fontFamily"),
            opt("textColor"),
            opt("placeholderColor"),
            opt("clearable"),
            opt("minLines"),
            opt("maxLines"),
            opt("searchable"),
        ],
        exclusive: &[],
        children: ChildModel::OptionalActions,
        modifiers: &[
            ModifierSchema {
                name: "onChange",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
            ModifierSchema {
                name: "onFocus",
                arguments: &[],
                body: ModifierBody::Actions,
                required: false,
            },
        ],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Switch",
        doc: "components/controls.md#switch",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("value"), req("label"), opt("comment")],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[ModifierSchema {
            name: "onChange",
            arguments: &[],
            body: ModifierBody::EventActions,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Slider",
        doc: "components/controls.md#slider",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("value"),
            req("min"),
            req("max"),
            opt("step"),
            opt("showStepIndicators"),
            opt("tint"),
            opt("trackColor"),
            opt("thumbColor"),
            opt("trackHeight"),
            opt("thumbSize"),
            opt("hitSlop"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[
            ModifierSchema {
                name: "onChange",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
            ModifierSchema {
                name: "onEditingChanged",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
        ],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "ProgressBar",
        doc: "components/controls.md#progressbar",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            opt("progress"),
            opt("tint"),
            opt("trackColor"),
            opt("thickness"),
            opt("cornerRadius"),
            opt("androidWave"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "ProgressRing",
        doc: "components/controls.md#progressring",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            opt("progress"),
            opt("tint"),
            opt("trackColor"),
            opt("size"),
            opt("thickness"),
            opt("androidWave"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "SegmentedControl",
        doc: "components/controls.md#segmentedcontrol",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("items"),
            req("selected"),
            opt("animation"),
            opt("comment"),
            opt("tint"),
            opt("background"),
            opt("selectedTextColor"),
            opt("textColor"),
            opt("fontSize"),
            opt("fontWeight"),
            opt("height"),
            opt("cornerRadius"),
            opt("borderColor"),
            opt("borderWidth"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Picker",
        doc: "components/controls.md#picker",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("items"),
            req("selected"),
            opt("itemIcons"),
            opt("icon"),
            opt("label"),
            opt("tint"),
            opt("comment"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "PickerDate",
        doc: "components/controls.md#pickerdate",
        features: &[FeatureTag::Controls],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("type"),
            opt("style"),
            opt("selection"),
            opt("timestamp"),
            opt("startTimestamp"),
            opt("endTimestamp"),
            opt("minimum"),
            opt("maximum"),
            opt("tint"),
            opt("textColor"),
            opt("backgroundColor"),
            opt("pickerBackgroundColor"),
            opt("borderColor"),
            opt("borderWidth"),
            opt("cornerRadius"),
            opt("locale"),
            opt("timeZone"),
            opt("is24Hour"),
            opt("enabled"),
            opt("accessibilityLabel"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Image",
        doc: "components/media.md#image",
        features: &[FeatureTag::Media],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            opt("asset"),
            opt("url"),
            opt("file"),
            opt("description"),
            opt("fit"),
            opt("placeholder"),
            opt("showLoadingIndicator"),
            opt("autoReplay"),
            opt("margin"),
            opt("padding"),
            opt("width"),
            opt("height"),
            opt("minWidth"),
            opt("maxWidth"),
            opt("minHeight"),
            opt("maxHeight"),
            opt("background"),
            opt("cornerRadius"),
            opt("cornerRadiusBottom"),
            opt("borderColor"),
            opt("borderWidth"),
            opt("opacity"),
            opt("scale"),
            opt("scaleY"),
            opt("rotation"),
            opt("offsetY"),
            opt("shadow"),
            opt("blur"),
            opt("clip"),
            opt("zIndex"),
            opt("glass"),
            opt("animation"),
        ],
        exclusive: &[ExclusiveGroup {
            options: &["asset", "url", "file"],
            missing_message: "Image requires exactly one of `asset`, `url`, or `file`",
            both_message: "Image accepts exactly one of `asset`, `url`, or `file`",
        }],
        children: ChildModel::None,
        modifiers: &[ModifierSchema {
            name: "sharedElement",
            arguments: &[req("id")],
            body: ModifierBody::None,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Icon",
        doc: "components/media.md#icon",
        features: &[FeatureTag::Media],
        parens: ParensModel::Required,
        positional: PositionalModel::Single,
        arguments: &[opt("description"), opt("size"), opt("color")],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[ModifierSchema {
            name: "sharedElement",
            arguments: &[req("id")],
            body: ModifierBody::None,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "LinearGradient",
        doc: "components/media.md#lineargradient",
        features: &[FeatureTag::Media],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("startColor"),
            req("endColor"),
            opt("direction"),
            opt("height"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Pressable",
        doc: "components/interactivity.md#pressable",
        features: &[FeatureTag::Interactivity],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[opt("disabled"), opt("haptic"), opt("fillMaxSize")],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[
            ModifierSchema {
                name: "onTap",
                arguments: &[],
                body: ModifierBody::Actions,
                required: true,
            },
            ModifierSchema {
                name: "onLongPress",
                arguments: &[opt("durationMs")],
                body: ModifierBody::Actions,
                required: false,
            },
            ModifierSchema {
                name: "contextMenu",
                arguments: &[],
                body: ModifierBody::Nodes,
                required: false,
            },
            ModifierSchema {
                name: "onDoubleTap",
                arguments: &[],
                body: ModifierBody::Actions,
                required: false,
            },
            ModifierSchema {
                name: "onDrag",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
            ModifierSchema {
                name: "onPinch",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
            ModifierSchema {
                name: "onPointer",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
        ],
        flags: &[],
        trailing_message: Some(
            "Pressable actions must use `.onTap { ... }` or `.onPointer { phase, x, y, startX, startY -> ... }`, with optional `.onLongPress(durationMs: 500) { ... }`, `.contextMenu { ... }`, `.onDoubleTap { ... }`, `.onDrag { x, y, vx, vy -> ... }`, or `.onPinch { scaleFactor -> ... }`",
        ),
    },
    ComponentSchema {
        name: "NavigationStack",
        doc: "components/navigation.md#navigationstack",
        features: &[FeatureTag::Navigation],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req_msg(
                "root",
                "NavigationStack requires a declared screen as `root`",
            ),
            opt("showNavigationBar"),
            opt("titleMode"),
            opt("titleAlignment"),
            opt("transition"),
            opt("animation"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "NavigationSplitView",
        doc: "components/navigation.md#navigationsplitview",
        features: &[FeatureTag::Navigation],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("detailVisible")],
        exclusive: &[],
        children: ChildModel::SplitPanes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "NavigationLink",
        doc: "components/navigation.md#navigationlink",
        features: &[FeatureTag::Navigation],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req_msg(
                "destination",
                "NavigationLink requires a declared screen as `destination`",
            ),
            opt("when"),
            opt("presentation"),
            opt("detents"),
            opt("transition"),
            opt("animation"),
        ],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Link",
        doc: "components/navigation.md#link",
        features: &[FeatureTag::Navigation],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("url")],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "KeyboardAware",
        doc: "components/layout.md#keyboardaware",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: &[
            opt("dismiss"),
            opt("behavior"),
            opt("hideHorizontalScrollbar"),
            opt("hideVerticalScrollbar"),
            opt("focusedInputOffset"),
        ],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[
            ModifierSchema {
                name: "onShow",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
            ModifierSchema {
                name: "onHide",
                arguments: &[],
                body: ModifierBody::EventActions,
                required: false,
            },
        ],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "KeyboardToolbar",
        doc: "components/layout.md#keyboardtoolbar",
        features: &[FeatureTag::Layout],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "BottomSheet",
        doc: "components/overlays.md#bottomsheet",
        features: &[FeatureTag::Overlays],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            opt("ref"),
            opt("isPresented"),
            opt("contentSized"),
            opt("contentPadding"),
            opt("cornerRadius"),
            opt("detents"),
            opt("initialDetent"),
            opt("showDragIndicator"),
            opt("allowsDismissal"),
            opt("allowsBackgroundInteraction"),
            opt("shouldDismissOnBackPress"),
            opt("backgroundColor"),
            opt("scrimColor"),
        ],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[ModifierSchema {
            name: "onDismiss",
            arguments: &[],
            body: ModifierBody::Actions,
            required: false,
        }],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Dialog",
        doc: "components/overlays.md#dialog",
        features: &[FeatureTag::Overlays],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            req("isPresented"),
            req("title"),
            req("message"),
            opt("comment"),
        ],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "ConfirmationDialog",
        doc: "components/overlays.md#confirmationdialog",
        features: &[FeatureTag::Overlays],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("isPresented"), req("title"), opt("comment")],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "RefreshControl",
        doc: "components/refresh.md#refreshcontrol",
        features: &[FeatureTag::Refresh],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("isRefreshing")],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[ModifierSchema {
            name: "onRefresh",
            arguments: &[],
            body: ModifierBody::Actions,
            required: true,
        }],
        flags: &[],
        trailing_message: Some("RefreshControl actions must use `.onRefresh { ... }`"),
    },
    ComponentSchema {
        name: "AppBottomBar",
        doc: "components/tabs.md#appbottombar",
        features: &[FeatureTag::Tabs],
        parens: ParensModel::Optional,
        positional: PositionalModel::None,
        arguments: &[
            opt("selected"),
            opt("tint"),
            opt("hideWhenPushed"),
            opt("reselectToRoot"),
            opt("minimizeOnScroll"),
        ],
        exclusive: &[],
        children: ChildModel::Tabs,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "PagePager",
        doc: "components/navigation.md#pagepager",
        features: &[FeatureTag::Navigation],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("selected"), opt("showIndicator"), opt("progress")],
        exclusive: &[],
        children: ChildModel::Tabs,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "NavigationTitle",
        doc: "components/navigation.md#navigationtitle",
        features: &[FeatureTag::Navigation, FeatureTag::Tabs],
        parens: ParensModel::Optional,
        positional: PositionalModel::OptionalSingle,
        arguments: &[
            opt("comment"),
            opt("subtitle"),
            opt("mode"),
            opt("alignment"),
            opt("searchable"),
            opt("searchPrompt"),
            opt("hideBackButton"),
            opt("backTitle"),
            opt("background"),
            opt("tint"),
        ],
        exclusive: &[],
        children: ChildModel::OptionalNodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Toolbar",
        doc: "components/tabs.md#toolbar",
        features: &[FeatureTag::Tabs],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[opt("placement")],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "FastList",
        doc: "components/lists.md#fastlist",
        features: &[FeatureTag::Lists],
        parens: ParensModel::Required,
        positional: PositionalModel::ListSource,
        arguments: &[
            opt("axis"),
            opt("rowHeight"),
            opt("gap"),
            opt("scrollPosition"),
            opt("scrollEnabled"),
            opt("reverseLayout"),
            opt("pageSnap"),
            opt("showDividers"),
            opt("hideHorizontalScrollbar"),
            opt("hideVerticalScrollbar"),
            opt("ref"),
        ],
        exclusive: &[],
        children: ChildModel::ListRows,
        modifiers: &[
            ModifierSchema {
                name: "onEndReached",
                arguments: &[],
                body: ModifierBody::Actions,
                required: false,
            },
            ModifierSchema {
                name: "onScroll",
                arguments: &[],
                body: ModifierBody::Actions,
                required: false,
            },
            ModifierSchema {
                name: "onScrollBeginDrag",
                arguments: &[],
                body: ModifierBody::Actions,
                required: false,
            },
            ModifierSchema {
                name: "onMove",
                arguments: &[opt("enabled")],
                body: ModifierBody::EventActions,
                required: false,
            },
            ModifierSchema {
                name: "stickyHeader",
                arguments: &[],
                body: ModifierBody::Nodes,
                required: false,
            },
            ModifierSchema {
                name: "sectionHeader",
                arguments: &[],
                body: ModifierBody::Nodes,
                required: false,
            },
            ModifierSchema {
                name: "swipeActions",
                arguments: &[opt("edge"), opt("allowsFullSwipe")],
                body: ModifierBody::BoundNodes,
                required: false,
            },
        ],
        flags: &[],
        trailing_message: Some(
            "FastList modifiers must use dot syntax, for example `.onEndReached { ... }` or `.onMove { from, to -> ... }`",
        ),
    },
    ComponentSchema {
        name: "ForEach",
        doc: "components/composition.md#foreach",
        features: &[FeatureTag::Composition],
        parens: ParensModel::Required,
        positional: PositionalModel::Single,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::ForEachRows,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Appearance",
        doc: "components/theming.md#appearance",
        features: &[FeatureTag::Theming],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req("mode")],
        exclusive: &[],
        children: ChildModel::Nodes,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "StatusBar",
        doc: "components/theming.md#statusbar",
        features: &[FeatureTag::Theming],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[
            opt("style"),
            opt("hidden"),
            opt("background"),
            opt("navigationBarBackground"),
        ],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Direction",
        doc: "components/layout.md#direction",
        features: &[FeatureTag::Layout],
        parens: ParensModel::Required,
        positional: PositionalModel::None,
        arguments: &[req_msg(
            "value",
            "Direction requires `value: LTR` or `value: RTL`",
        )],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "onAppear",
        doc: "components/lifecycle.md#onappear",
        features: &[FeatureTag::Lifecycle],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::RequiredActions,
        modifiers: &[],
        flags: &["async"],
        trailing_message: None,
    },
    ComponentSchema {
        name: "onDisappear",
        doc: "components/lifecycle.md#ondisappear",
        features: &[FeatureTag::Lifecycle],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::RequiredActions,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "onFocus",
        doc: "components/lifecycle.md#onfocus",
        features: &[FeatureTag::Lifecycle],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::RequiredActions,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "onBlur",
        doc: "components/lifecycle.md#onblur",
        features: &[FeatureTag::Lifecycle],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::RequiredActions,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "onActive",
        doc: "components/lifecycle.md#onactive",
        features: &[FeatureTag::Lifecycle],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::RequiredActions,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "onInactive",
        doc: "components/lifecycle.md#oninactive",
        features: &[FeatureTag::Lifecycle],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::RequiredActions,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "onBackground",
        doc: "components/lifecycle.md#onbackground",
        features: &[FeatureTag::Lifecycle],
        parens: ParensModel::None,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::RequiredActions,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
    ComponentSchema {
        name: "Content",
        doc: "components/composition.md#content",
        features: &[FeatureTag::Composition],
        parens: ParensModel::Empty,
        positional: PositionalModel::None,
        arguments: &[],
        exclusive: &[],
        children: ChildModel::None,
        modifiers: &[],
        flags: &[],
        trailing_message: None,
    },
];

/// Look up a component schema by its source spelling.
pub fn component_schema(name: &str) -> Option<&'static ComponentSchema> {
    COMPONENT_SCHEMAS.iter().find(|schema| schema.name == name)
}

/// Whether `name` is a built-in component spelling.
pub fn is_component(name: &str) -> bool {
    component_schema(name).is_some()
}

/// Whether a built-in has a user-visible rendered node that can receive
/// accessibility semantics.
pub fn supports_accessibility_options(schema: &ComponentSchema) -> bool {
    !matches!(
        schema.name,
        "Appearance"
            | "Content"
            | "Direction"
            | "ForEach"
            | "NavigationTitle"
            | "onAppear"
            | "onDisappear"
            | "onFocus"
            | "onBlur"
            | "onActive"
            | "onInactive"
            | "onBackground"
            | "StatusBar"
            | "Circle"
            | "Rectangle"
            | "Line"
            | "Path"
            | "MoveTo"
            | "LineTo"
            | "QuadraticTo"
            | "CubicTo"
            | "ClosePath"
    ) && !matches!(schema.parens, ParensModel::None)
}

/// Names a schema's parenthesis group accepts, for `named_args` validation.
pub fn schema_option_names(schema: &ComponentSchema) -> Vec<&'static str> {
    let mut names: Vec<_> = schema.arguments.iter().map(|arg| arg.name).collect();
    if supports_accessibility_options(schema) {
        for name in ["padding", "margin"] {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.extend(ACCESSIBILITY_ARGUMENTS);
    }
    names
}

/// Missing-option diagnostic for a required argument.
pub fn required_message(schema: &ComponentSchema, arg: &ArgSchema) -> String {
    match arg.required_message {
        Some(message) => message.to_owned(),
        None => format!("{} requires `{}`", schema.name, arg.name),
    }
}

/// Format a backticked modifier list: one, two (`` `a` or `b` ``), or Oxford
/// (`` `a`, `b`, or `c` ``). Reproduces the historical per-component wording.
fn modifier_alternation(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`.{name}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} or {second}"),
        _ => {
            let (last, rest) = quoted.split_last().expect("non-empty modifier list");
            format!("{}, or {last}", rest.join(", "))
        }
    }
}

/// `unknown {Component} modifier `.x`; expected ...` diagnostic.
pub fn unknown_modifier_message(schema: &ComponentSchema, modifier: &str) -> String {
    let mut names = schema
        .modifiers
        .iter()
        .map(|modifier| modifier.name)
        .collect::<Vec<_>>();
    names.extend(
        SHARED_VIEW_MODIFIERS
            .iter()
            .map(|modifier| modifier.modifier.name),
    );
    let expected = modifier_alternation(&names);
    format!(
        "unknown {} modifier `.{modifier}`; expected {expected}",
        schema.name
    )
}

/// `{Component} accepts only one `.x` modifier` diagnostic.
pub fn duplicate_modifier_message(schema: &ComponentSchema, modifier: &str) -> String {
    format!("{} accepts only one `.{modifier}` modifier", schema.name)
}

/// `{Component} requires an `.x { ... }` action block` diagnostic.
pub fn required_modifier_message(schema: &ComponentSchema, modifier: &str) -> String {
    format!(
        "{} requires an `.{modifier} {{ ... }}` action block",
        schema.name
    )
}

// ---------------------------------------------------------------------------
// Generated editor vocabulary and component reference.
//
// The TextMate grammar (`editors/vscode/syntaxes/nexa.tmLanguage.json`) and
// component reference pages (`docs/components/*.md`) are snapshots of this catalog:
// `catalog_tests` asserts the checked-in files match these generators byte
// for byte (run with `NEXA_UPDATE_SNAPSHOTS=1` to rewrite them), so grammar
// highlighting and accepted component syntax cannot drift.
// ---------------------------------------------------------------------------

/// Child-syntax names that are not component invocations but still deserve
/// component highlighting (`AppBottomBar` tab entries).
pub const GRAMMAR_EXTRA_COMPONENTS: &[&str] = &["Tab", "TabBar"];

/// Sorted control-keyword alternation for the grammar `keyword.control` rule.
pub fn grammar_control_keywords() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = KEYWORDS
        .iter()
        .filter(|entry| entry.kind == KeywordKind::Control)
        .map(|entry| entry.name)
        .collect();
    names.sort_unstable();
    names
}

/// Sorted declaration-keyword alternation for the grammar rule.
pub fn grammar_declaration_keywords() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = KEYWORDS
        .iter()
        .filter(|entry| entry.kind == KeywordKind::Declaration)
        .map(|entry| entry.name)
        .collect();
    names.sort_unstable();
    names
}

/// Sorted builtin-type alternation for the grammar `builtin-types` rule.
pub fn grammar_type_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = TYPES.iter().map(|entry| entry.name).collect();
    names.sort_unstable();
    names
}

/// Sorted component alternation for the grammar `ui-components` rule,
/// including child-syntax extras like `Tab`.
pub fn grammar_component_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = COMPONENTS.iter().map(|entry| entry.name).collect();
    names.extend_from_slice(GRAMMAR_EXTRA_COMPONENTS);
    names.sort_unstable();
    names
}

/// Render one grammar `match` alternation: `\b(a|b|c)\b`.
pub fn grammar_alternation(names: &[&str]) -> String {
    format!("\\b({})\\b", names.join("|"))
}

/// Feature tag display name used as a component reference page heading.
fn feature_heading(tag: FeatureTag) -> &'static str {
    match tag {
        FeatureTag::Layout => "Layout",
        FeatureTag::Typography => "Typography",
        FeatureTag::Controls => "Controls",
        FeatureTag::Interactivity => "Interactivity",
        FeatureTag::Navigation => "Navigation",
        FeatureTag::Lifecycle => "Lifecycle",
        FeatureTag::Lists => "Lists",
        FeatureTag::Tabs => "Tabs",
        FeatureTag::Refresh => "Refresh",
        FeatureTag::Theming => "Theming",
        FeatureTag::Accessibility => "Accessibility",
        FeatureTag::Media => "Media",
        FeatureTag::Overlays => "Overlays",
        FeatureTag::Composition => "Composition",
    }
}

/// Stable filename for a component purpose page.
fn feature_file(tag: FeatureTag) -> &'static str {
    match tag {
        FeatureTag::Layout => "layout.md",
        FeatureTag::Typography => "typography.md",
        FeatureTag::Controls => "controls.md",
        FeatureTag::Interactivity => "interactivity.md",
        FeatureTag::Navigation => "navigation.md",
        FeatureTag::Lifecycle => "lifecycle.md",
        FeatureTag::Lists => "lists.md",
        FeatureTag::Tabs => "tabs.md",
        FeatureTag::Refresh => "refresh.md",
        FeatureTag::Theming => "theming.md",
        FeatureTag::Accessibility => "shared.md",
        FeatureTag::Media => "media.md",
        FeatureTag::Overlays => "overlays.md",
        FeatureTag::Composition => "composition.md",
    }
}

fn feature_purpose(tag: FeatureTag) -> &'static str {
    match tag {
        FeatureTag::Layout => "Arrange, size, inset, and draw content.",
        FeatureTag::Typography => "Render and animate text and formatted numbers.",
        FeatureTag::Controls => "Collect values and expose native control state.",
        FeatureTag::Interactivity => "Handle direct user actions and gestures.",
        FeatureTag::Navigation => "Declare destinations, links, and navigation chrome.",
        FeatureTag::Lifecycle => "Run typed actions at app and screen lifecycle events.",
        FeatureTag::Lists => "Render data collections with native virtualization.",
        FeatureTag::Tabs => "Declare tab destinations and tab-bar actions.",
        FeatureTag::Refresh => "Expose native pull-to-refresh behavior.",
        FeatureTag::Theming => "Control system appearance and status-bar presentation.",
        FeatureTag::Accessibility => "Apply shared accessibility semantics.",
        FeatureTag::Media => "Display images, icons, and gradients.",
        FeatureTag::Overlays => "Present dialogs and sheets above app content.",
        FeatureTag::Composition => "Compose reusable components and conditional content.",
    }
}

/// All purpose pages in stable order.
const FEATURE_ORDER: &[FeatureTag] = &[
    FeatureTag::Layout,
    FeatureTag::Typography,
    FeatureTag::Controls,
    FeatureTag::Interactivity,
    FeatureTag::Media,
    FeatureTag::Navigation,
    FeatureTag::Lifecycle,
    FeatureTag::Lists,
    FeatureTag::Tabs,
    FeatureTag::Refresh,
    FeatureTag::Theming,
    FeatureTag::Accessibility,
    FeatureTag::Overlays,
    FeatureTag::Composition,
];

/// Reconstruct the canonical invocation form from a schema.
fn component_signature(schema: &ComponentSchema) -> String {
    let mut head = String::new();
    match schema.positional {
        PositionalModel::None => {}
        PositionalModel::Single if schema.name == "ForEach" => head.push_str("collection"),
        PositionalModel::Single => head.push_str("value, "),
        PositionalModel::OptionalSingle => head.push_str("value?, "),
        PositionalModel::ListSource => head.push_str("collection | count: | sections:, "),
    }
    let options: Vec<String> = schema
        .arguments
        .iter()
        .map(|argument| argument.name)
        .map(|name| {
            if schema
                .arguments
                .iter()
                .any(|arg| arg.required && arg.name == name)
            {
                name.to_owned()
            } else {
                format!("{name}:")
            }
        })
        .collect();
    head.push_str(&options.join(", "));
    let parens_note = match schema.parens {
        ParensModel::None => String::new(),
        ParensModel::Optional => " (parentheses optional)".to_owned(),
        ParensModel::Required => String::new(),
        ParensModel::Empty => String::new(),
    };
    match schema.children {
        ChildModel::None => format!("`{}({head})`{parens_note}", schema.name),
        ChildModel::Nodes => format!("`{}({head}) {{ ... }}`{parens_note}", schema.name),
        ChildModel::OptionalNodes => {
            format!("`{}({head}) {{ ... }}?`{parens_note}", schema.name)
        }
        ChildModel::OptionalActions => {
            format!(
                "`{}({head})`{parens_note} with optional trailing `{{ ... }}` actions",
                schema.name
            )
        }
        ChildModel::RequiredActions => {
            let flags = if schema.flags.is_empty() {
                String::new()
            } else {
                format!("{} ", schema.flags.join(" "))
            };
            format!("`{} {flags}{{ ... }}` actions{parens_note}", schema.name)
        }
        ChildModel::Tabs if schema.name == "AppBottomBar" => format!(
            "`{}(selected:) {{ Tab(..) ... TabBar {{ ... }}? }}`",
            schema.name
        ),
        ChildModel::Tabs => format!("`{}(selected:) {{ Tab(..) ... }}`", schema.name),
        ChildModel::SplitPanes => format!(
            "`{}(detailVisible:) {{ Sidebar {{ ... }} Detail {{ ... }} }}`",
            schema.name
        ),
        ChildModel::ListRows => format!(
            "`{}(collection | count: | sections:, axis:, ...)` with `{{ bindings in ... }}` rows",
            schema.name
        ),
        ChildModel::ForEachRows => format!(
            "`{}(collection) {{ item, index in ... }}` with one native child per array item",
            schema.name
        ),
    }
}

fn children_description(schema: &ComponentSchema) -> &'static str {
    match schema.children {
        ChildModel::None => "none",
        ChildModel::Nodes => "node block",
        ChildModel::OptionalNodes => "optional node block",
        ChildModel::OptionalActions => "optional action block",
        ChildModel::RequiredActions => "action block",
        ChildModel::Tabs if schema.name == "AppBottomBar" => {
            "`Tab` destinations and an optional custom `TabBar` block"
        }
        ChildModel::Tabs => "`Tab` declarations",
        ChildModel::SplitPanes => "`Sidebar` and `Detail` blocks",
        ChildModel::ListRows => "row bindings plus row body",
        ChildModel::ForEachRows => "array item and index bindings plus child body",
    }
}

fn append_component_parameter_docs(out: &mut String, name: &str) {
    use std::fmt::Write as _;

    let canvas = [
        "Canvas",
        "Circle",
        "Rectangle",
        "Line",
        "Path",
        "MoveTo",
        "LineTo",
        "QuadraticTo",
        "CubicTo",
        "ClosePath",
        "CanvasImage",
        "CanvasText",
    ];
    if canvas.contains(&name) {
        let rows: Vec<_> = CANVAS_PARAMETER_DOCS
            .iter()
            .filter(|row| row.0 == name)
            .collect();
        if !rows.is_empty() {
            out.push_str("Parameter types and behavior:\n\n");
            out.push_str("| Argument | Type | Default | Behavior |\n|---|---|---|---|\n");
            for (_, argument, type_name, default, behavior) in rows {
                let _ = writeln!(
                    out,
                    "| `{argument}` | {type_name} | {default} | {behavior} |"
                );
            }
            out.push('\n');
        }
    }
    match name {
        "TextInput" => {
            out.push_str("Parameter types and behavior:\n\n");
            out.push_str(&render_text_input_parameter_table());
            out.push_str("\n\nActions and events:\n\n");
            out.push_str(&render_text_input_event_table());
            out.push_str("\n\n");
        }
        "Slider" => {
            out.push_str("Parameter types and behavior:\n\n");
            out.push_str(&render_slider_parameter_table());
            out.push_str("\n\nEvents:\n\n");
            out.push_str(&render_slider_event_table());
            out.push_str("\n\n");
        }
        "SegmentedControl" => {
            out.push_str("Parameter types and behavior:\n\n");
            out.push_str(&render_segmented_control_parameter_table());
            out.push_str("\n\n");
        }
        "BottomSheet" => {
            out.push_str("Parameter types and behavior:\n\n");
            out.push_str(&render_bottom_sheet_parameter_table());
            out.push_str("\n\n");
        }
        _ => {}
    }
}

fn render_component(schema: &ComponentSchema) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    let entry = COMPONENTS
        .iter()
        .find(|entry| entry.name == schema.name)
        .expect("schema without a vocabulary entry");
    out.push_str(&format!("### `{}`\n\n{}\n\n", schema.name, entry.summary));
    out.push_str(&format!("Syntax: {}\n\n", component_signature(schema)));

    let (required, _optional): (Vec<&ArgSchema>, Vec<&ArgSchema>) =
        schema.arguments.iter().partition(|arg| arg.required);
    if !required.is_empty() {
        out.push_str(&format!(
            "Required options: {}.\n\n",
            required
                .iter()
                .map(|arg| format!("`{}`", arg.name))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let required_names: std::collections::HashSet<_> =
        required.iter().map(|arg| arg.name).collect();
    let optional_names: Vec<_> = schema
        .arguments
        .iter()
        .map(|arg| arg.name)
        .filter(|name| !required_names.contains(name))
        .collect();
    if !optional_names.is_empty() {
        out.push_str(&format!(
            "Optional options: {}.\n\n",
            optional_names
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for group in schema.exclusive {
        out.push_str(&format!(
            "Exactly one of: {}.\n\n",
            group
                .options
                .iter()
                .map(|option| format!("`{option}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if schema.name == "FastList" {
        out.push_str(&format!(
            "Source forms: positional collection, `{}`:, or `sections:`; choose exactly one. Row-key option: `{}`.\n\n",
            FASTLIST_SOURCE_KEYS[0], FASTLIST_KEY_OPTION
        ));
    }
    out.push_str(&format!("Children: {}.\n\n", children_description(schema)));
    if !schema.flags.is_empty() {
        out.push_str(&format!(
            "Leading flags: {}.\n\n",
            schema
                .flags
                .iter()
                .map(|flag| format!("`{flag}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !schema.modifiers.is_empty() {
        out.push_str("Modifiers:\n\n");
        for modifier in schema.modifiers {
            let args = modifier
                .arguments
                .iter()
                .map(|arg| {
                    if arg.required {
                        format!("`{}`", arg.name)
                    } else {
                        format!("`{}:`", arg.name)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let body = match modifier.body {
                ModifierBody::None => "no block",
                ModifierBody::Actions => "action block",
                ModifierBody::EventActions => "event action block",
                ModifierBody::Nodes => "node block",
                ModifierBody::BoundNodes => "node block with optional bindings",
            };
            let requirement = if modifier.required {
                "required"
            } else {
                "optional"
            };
            let _ = writeln!(
                out,
                "- `.{}` ({requirement}; {body}{})",
                modifier.name,
                if args.is_empty() {
                    String::new()
                } else {
                    format!("; arguments: {args}")
                }
            );
        }
        out.push('\n');
    }
    append_component_parameter_docs(&mut out, schema.name);
    out
}

fn render_component_page(tag: FeatureTag) -> String {
    let mut out = format!(
        "# {}\n\n{}\n\n> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.\n> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.\n\n",
        feature_heading(tag),
        feature_purpose(tag)
    );
    let mut schemas: Vec<_> = COMPONENT_SCHEMAS
        .iter()
        .filter(|schema| schema.features.first() == Some(&tag))
        .collect();
    schemas.sort_by_key(|schema| schema.name);
    for schema in schemas {
        out.push_str(&render_component(schema));
    }
    format!("{}\n", out.trim_end())
}

fn render_shared_page() -> String {
    let mut out = String::from(
        "# Shared component behavior\n\n\
        Rules applied across components that support them; component-specific options live on each component's single purpose page.\n\n\
        > Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.\n> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.\n\n\
        ## Shared layout options\n\n\
        `padding` insets content; `margin` adds space outside it. Both default to zero on every edge and accept a number or `Insets(top:, bottom:, leading:, trailing:, horizontal:, vertical:)`. Omitted edges are zero; negative values clamp to zero. Values use points on iOS and dp on Android. `supports_accessibility_options` in the catalog defines which component schemas accept these shared options.\n\n\
        ## Accessibility\n\n\
        Pass accessibility options to a supported visual built-in, custom component, or qualified native plugin component. `accessibilityLabel` is required whenever any accessibility option is present. Labels, hints, and values are typed strings; literal labels and hints must be non-empty. `accessibilityRole` accepts `None`, `Button`, `Link`, `Header`, or `Image`.\n\n\
        Swift emits native accessibility modifiers. Android emits Compose semantics, including hint text and heading semantics for `Header`.\n\n\
        ## Shared view modifiers\n\n\
        These modifiers wrap an existing rendered view and keep layout policy separate from its component type.\n\n",
    );
    for entry in SHARED_VIEW_MODIFIERS {
        let modifier = &entry.modifier;
        let arguments = match modifier.name {
            "safeAreaInset" => "`edge: Top | Bottom | Leading | Trailing` (required)",
            "scrollHeader" => {
                "`behavior: Pinned | Collapse | HideOnScroll = Pinned`, `collapsedHeight: positive numeric literal = 56` for `Collapse`"
            }
            _ => "catalog-defined arguments",
        };
        out.push_str(&format!(
            "### `.{}`\n\nArguments: {arguments}.\n\n",
            modifier.name
        ));
        match modifier.name {
            "safeAreaInset" => out.push_str(
                "Places its node block at the selected safe edge with no additional gap. The node block is measured natively; a uniquely inferred compatible scroll owner receives endpoint accommodation. Without an owner, placement still works.\n\n",
            ),
            "scrollHeader" => out.push_str(
                "Attaches one reusable header to exactly one vertical scroll owner. `Pinned` keeps its measured height, `Collapse` interpolates its height toward `collapsedHeight`, and `HideOnScroll` hides on downward movement and reveals on upward movement.\n\n",
            ),
            _ => out.push_str("Applied through the shared typed view-modifier path.\n\n"),
        }
    }
    format!("{}\n", out.trim_end())
}

/// Render the generated index and one file per component purpose.
///
/// Every component schema is assigned to its first feature tag only. This
/// prevents multi-purpose components from appearing in duplicate catalogs.
pub fn render_component_reference_pages() -> Vec<(String, String)> {
    let mut pages = Vec::new();
    let mut index = String::from(
        "# Component reference\n\n\
        Accepted syntax and its short explanation are generated together from the parser catalog. Each built-in belongs to exactly one purpose page. The catalog owns names and grammar; for value types, defaults, or platform behavior without a generated table, inspect `crates/nexa-compiler/src/semantic/components/` and the relevant backend.\n\n\
        > Source: `crates/nexa-syntax/src/catalog.rs`. Regenerate and validate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.\n\n",
    );
    for tag in FEATURE_ORDER {
        let count = COMPONENT_SCHEMAS
            .iter()
            .filter(|schema| schema.features.first() == Some(tag))
            .count();
        if count == 0 {
            continue;
        }
        let filename = feature_file(*tag);
        let heading = feature_heading(*tag);
        let purpose = feature_purpose(*tag);
        index.push_str(&format!("- [{heading}](./{filename}) — {purpose}\n"));
        pages.push((
            format!("docs/components/{filename}"),
            render_component_page(*tag),
        ));
    }
    index.push_str("\n[Shared behavior](./shared.md) — accessibility and view modifiers.\n");
    pages.insert(0, ("docs/components/README.md".to_owned(), index));
    pages.push(("docs/components/shared.md".to_owned(), render_shared_page()));
    pages
}

# Nexa Component Guide

Nexa UI components compile to SwiftUI on iOS and Jetpack Compose on Android. This guide shows common composition patterns; the [generated syntax audit](syntax-audit.md) is the complete reference for every built-in component, argument, child block, and supported event modifier.

| **Scope**: built-in UI composition | **Targets**: iOS and Android | **Reference**: [generated component syntax](syntax-audit.md) |

## Quick start

```nx
app ProfileCard {
    state notificationsEnabled: Bool = true

    body {
        Column(gap: 12, padding: 16, background: "#F1F5F9", cornerRadius: 12) {
            Row(gap: 10, alignment: Center) {
                Icon(Icons.system.account_circle, description: "Profile", size: 40, color: "#2563EB")
                Column(gap: 3) {
                    Text("Alex Morgan", fontSize: 20, fontWeight: Semibold)
                    Text("Product designer", fontSize: 14, color: "#475569")
                }
                Spacer()
            }
            Switch(value: notificationsEnabled, label: "Project updates")
        }
    }
}
```

## NumberFlow

`NumberFlow` formats a numeric expression with the device locale and rolls each changed digit. SwiftUI and Compose animate only the digits whose glyph changes, while separators and symbols update with the formatted value. A single formatted accessibility value is exposed on both platforms.

```nx
app CartTotal {
    state total: Float64 = 42.99

    body {
        Column(gap: 12, padding: 20) {
            NumberFlow(
                value: total,
                format: Currency,
                currencyCode: "EUR",
                maximumFractionDigits: 2,
                animation: Spring(response: 0.35, damping: 0.82),
                fontSize: 32,
                fontWeight: Bold,
            )
            Button("Add 10 cents") { total = total + 0.1 }
        }
    }
}
```

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `value` | Numeric expression | Required | The number to format and animate. |
| `format` | `Number` \| `Currency` \| `Percent` \| `Compact` | `Number` | Currency uses the platform currency formatter; Percent treats `0.25` as `25%`; Compact uses compact magnitude suffixes. |
| `currencyCode` | Static three-letter string | None | Required only for `format: Currency`, such as `"EUR"` or `"USD"`. |
| `minimumFractionDigits` | Integer from 0 to 20 | Platform formatter default | Minimum displayed fraction digits. |
| `maximumFractionDigits` | Integer from 0 to 20 | Platform formatter default | Maximum fraction digits; cannot be below the minimum. |
| `animation` | Nexa animation specification | `Spring(response: 0.35, damping: 0.82)` | Controls per-digit roll timing. Rising and falling values roll in opposite directions. |

`NumberFlow` also accepts the shared `Text` presentation arguments: `fontSize`, `fontStyle`, `fontDesign`, `fontFamily`, `fontWeight`, `color`, `alignment`, `lineLimit`, `lineHeight`, `letterSpacing`, `strikethrough`, `italic`, `underline`, `selectable`, `opacity`, `scale`, `scaleY`, `rotation`, `shadow`, `blur`, `clip`, `zIndex`, and `comment`.

```nx
Column(gap: 8) {
    NumberFlow(value: completedTasks, format: Number, maximumFractionDigits: 0, fontSize: 28)
    NumberFlow(value: completionRatio, format: Percent, maximumFractionDigits: 1, color: "#15803D")
    NumberFlow(value: cartTotal, format: Currency, currencyCode: "EUR", minimumFractionDigits: 2, maximumFractionDigits: 2)
}
```

Grouping, decimal separators, and currency placement follow the current device locale. Formatter data can vary slightly between OS versions. NumberFlow does not bundle locale data or animate time/countdown strings.

## Custom icons

Add SVGs under `assets/icons/<Set>/` and use `Icon(Icons.Set.name)` wherever an
icon is accepted. Existing TTF and OTF fonts can use a JSON sidecar. See the
[custom icons guide](custom-icons.md) for supported artwork, component slots,
styling, accessibility, live development, and migration.

## Layout and styling

Use `Column` for vertical flow, `Row` for horizontal flow, and `Stack` for overlapping content. Layout and visual options belong in each component's argument list. Nexa does not support SwiftUI-style styling chains such as `.padding()` or `.background()`.

```nx
app ReleaseSummary {
    body {
        Stack(alignment: Center, width: 320, height: 180, background: "#0F172A", cornerRadius: 16) {
            Image(asset: "release_banner.png", description: "Abstract blue release banner", fit: Fill, maxHeight: 180)
            Column(gap: 8, padding: 16, alignment: Center) {
                Text("Version 2.4 is ready", fontSize: 22, fontWeight: Bold, color: "#FFFFFF")
                Text("Includes offline search and faster sync.", fontSize: 14, color: "#E2E8F0")
            }
        }
    }
}
```

The exact layout, typography, accessibility, and visual options are listed for each component in the [syntax audit](syntax-audit.md#layout) and [`crates/nexa-syntax/src/catalog.rs`](../crates/nexa-syntax/src/catalog.rs).

For a branded bottom toolbar, use Nexa's recommended [`AppBottomBar` custom `TabBar` pattern](state-and-navigation.md#recommended-custom-bottom-toolbar). It keeps tab routing in `AppBottomBar` and gives the app full control of the visible toolbar layout. Use `Toolbar` for native actions attached to a screen's top navigation bar; it is a different surface.

Layout defaults are shared by iOS and Android: `Column` aligns its children and text to `Center`, `Row` aligns children vertically to `Center` and starts its horizontal arrangement at `Start`, and `Stack` centers its content. Omitted `padding` adds no inset. Explicit layout parameters replace these defaults.

`width` and `height` set a fixed content size. `minWidth`, `maxWidth`, `minHeight`, and `maxHeight` constrain that size or the content's natural size. A fixed size must fit within any supplied bounds; contradictory values are compile errors. Padding is added outside the content size, so it increases the component's total size.

`blur` softens the complete component, including its background, rounded edges,
and children. It can draw beyond the component’s bounds without changing its
layout size. iOS uses SwiftUI blur; Android uses native RenderEffect on Android
12 and later with transparent, unbounded edges. An explicit `clip` still limits
the final output; Android versions before 12 do not render this blur effect.

For `Row`, `Column`, and `Stack`, `animation` interpolates the container’s
bounds. Its background, border, and rounded surface follow those bounds during
both expansion and collapse. Children update immediately; insertion and removal
transitions are separate from container size animation.

### Shape

Use `Shape` for filled geometry such as a page indicator, badge dot, or divider pill. It emits a concrete native path instead of relying on an empty layout container's background.

```nx
app WelcomeIndicator {
    body {
        Row(gap: 4) {
            Shape(shape: Capsule, width: 28, height: 4, fill: "#FFFFFF")
            Shape(shape: Circle, width: 4, height: 4, fill: "#FFFFFF")
            Shape(shape: Rounded(2), width: 16, height: 4, fill: "#FFFFFF")
        }
    }
}
```

| Option | Type | Required | Default | Behavior |
|---|---|---:|---|---|
| `shape` | `Capsule \| Circle \| Rounded(radius: Float64)` | Yes | — | `Circle` centers a circle within the requested frame. `Capsule` rounds the ends of the full frame. `Rounded` uses a logical-point radius. |
| `width` | `Float64` | Yes | — | Frame width in logical units. Accepts a numeric expression. |
| `height` | `Float64` | Yes | — | Frame height in logical units. Accepts a numeric expression. |
| `fill` | Static `Color` or `String` expression | Yes | — | A color literal or theme token is resolved at compile time. A dynamic expression must have type `String` and return `#RRGGBB` or `#RRGGBBAA`; ternaries and functions returning those hex strings are supported. |
| `offsetX` | `Float64` | No | `0` | Physical horizontal displacement from the parent's start edge. Affects placement without changing the shape's layout size. |
| `offsetY` | `Float64` | No | `0` | Vertical displacement from the parent's top edge. Affects placement without changing the shape's layout size. |
| `animation` | Animation specification | No | No Shape animation | Animates changes to expression-driven dimensions with the authored timing. |

`Shape` has no child block or component-specific dot modifiers. SwiftUI receives a concrete `Capsule`, `Circle`, or `RoundedRectangle`. Compose paints the matching outline inside the measured frame. Without a Shape animation, parent animation behavior follows the native platform.

For a color that changes with state, keep the same native shape and calculate
only its fill:

```nx
app DeliveryStatusDot {
    state isDelivered: Bool = false

    body {
        Shape(
            shape: Circle,
            width: 12,
            height: 12,
            fill: isDelivered ? "#16A34A" : "#D97706"
        )
    }
}
```

### Canvas

Use `Canvas` for charts, diagrams, maps, custom controls, and other vector artwork that should draw through one native surface. Its child commands are typed Nexa components, lowered to SwiftUI `Canvas` and Jetpack Compose `Canvas`; they do not create one native view per shape.

```nx
app WeeklyActivityChart {
    state completion: Float64 = 0.72

    body {
        Canvas(width: 320, height: 184, coordinateWidth: 100, coordinateHeight: 58, background: "#F8FAFC", padding: 16) {
            Line(startX: 4, startY: 48, endX: 96, endY: 48, color: "#CBD5E1")
            Line(startX: 4, startY: 30, endX: 96, endY: 30, color: "#E2E8F0")
            Path(fill: "#DBEAFE", stroke: "#2563EB", strokeWidth: 2) {
                MoveTo(x: 4, y: 38)
                CubicTo(control1X: 22, control1Y: 34, control2X: 28, control2Y: 12, x: 43, y: 20)
                CubicTo(control1X: 58, control1Y: 30, control2X: 70, control2Y: 10, x: 96, y: 14)
                LineTo(x: 96, y: 48)
                LineTo(x: 4, y: 48)
                ClosePath()
            }
            Rectangle(x: 4, y: 52, width: completion * 92, height: 3, cornerRadius: 1.5, fill: "#16A34A")
            Circle(centerX: 4 + completion * 92, centerY: 53.5, radius: 3, fill: "#15803D")
        }
    }
}
```

`width` and `height` size the native surface using the shared `Dimension` rules (points on iOS and dp on Android). Coordinates and widths use floating-point logical units. Without a coordinate size, values are measured directly in those units. When both coordinate dimensions are set, each axis scales independently to the surface bounds, so non-matching aspect ratios stretch the drawing. `background` is optional; the default is transparent.

<!-- nexadoc:begin CANVAS_PARAMETERS -->
| Component | Argument | Type | Default | Behavior |
|---|---|---|---|---|
| `Canvas` | `width` | `Dimension` | Required | Native surface width in points on iOS and dp on Android. |
| `Canvas` | `height` | `Dimension` | Required | Native surface height in points on iOS and dp on Android. |
| `Canvas` | `coordinateWidth` | `Float64` | Omitted | Logical drawing width; set together with `coordinateHeight` to scale the drawing to the surface. |
| `Canvas` | `coordinateHeight` | `Float64` | Omitted | Logical drawing height; set together with `coordinateWidth`; each axis scales independently. |
| `Canvas` | `background` | `Color` | Transparent | Optional surface background; dynamic expressions use a `String` hex color. |
| `Canvas` | `padding` | `Number` or `Insets` | 0 on every edge | Insets the canvas content. |
| `Canvas` | `margin` | `Number` or `Insets` | 0 on every edge | Adds space outside the canvas surface. |
| `Canvas` | `accessibilityLabel` | `String` | Omitted | Accessible name; required when any other accessibility option is set. Literal labels must not be empty. |
| `Canvas` | `accessibilityHint` | `String` | Omitted | Optional localized accessibility hint. |
| `Canvas` | `accessibilityValue` | `String` | Omitted | Optional localized value announced by assistive technology. |
| `Canvas` | `accessibilityRole` | `None`, `Button`, `Link`, `Header`, or `Image` | `None` | Optional accessibility role override. |
| `Circle` | `centerX` | `Float64` | Required | Horizontal center coordinate; negative values are allowed. |
| `Circle` | `centerY` | `Float64` | Required | Vertical center coordinate; negative values are allowed. |
| `Circle` | `radius` | `Float64` | Required | Circle radius, clamped to zero or greater. |
| `Circle` | `fill` | `Color` | Required | Interior color; static color or theme token, or a dynamic hex `String` expression. |
| `Circle` | `stroke` | `Color` | Omitted | Optional outline color. |
| `Circle` | `strokeWidth` | `Float64` | `1` with `stroke` | Outline width, clamped to zero or greater; ignored without `stroke`. |
| `Rectangle` | `x` | `Float64` | Required | Left edge coordinate; negative values are allowed. |
| `Rectangle` | `y` | `Float64` | Required | Top edge coordinate; negative values are allowed. |
| `Rectangle` | `width` | `Float64` | Required | Rectangle width, clamped to zero or greater. |
| `Rectangle` | `height` | `Float64` | Required | Rectangle height, clamped to zero or greater. |
| `Rectangle` | `cornerRadius` | `Float64` | `0` | Rounded corner radius, clamped to zero or greater. |
| `Rectangle` | `fill` | `Color` | Required | Interior color; static color or theme token, or a dynamic hex `String` expression. |
| `Rectangle` | `stroke` | `Color` | Omitted | Optional outline color. |
| `Rectangle` | `strokeWidth` | `Float64` | `1` with `stroke` | Outline width, clamped to zero or greater; ignored without `stroke`. |
| `Line` | `startX` | `Float64` | Required | Horizontal start coordinate; negative values are allowed. |
| `Line` | `startY` | `Float64` | Required | Vertical start coordinate; negative values are allowed. |
| `Line` | `endX` | `Float64` | Required | Horizontal end coordinate; negative values are allowed. |
| `Line` | `endY` | `Float64` | Required | Vertical end coordinate; negative values are allowed. |
| `Line` | `color` | `Color` | Required | Stroke color; static color or theme token, or a dynamic hex `String` expression. |
| `Line` | `width` | `Float64` | `1` | Stroke width, clamped to zero or greater. |
| `Path` | `fill` | `Color` | Required | Interior color; open contours are implicitly closed for filling. |
| `Path` | `stroke` | `Color` | Omitted | Optional outline color. |
| `Path` | `strokeWidth` | `Float64` | `1` with `stroke` | Outline width, clamped to zero or greater; ignored without `stroke`. |
| `MoveTo` | `x` | `Float64` | Required | Horizontal coordinate for the new contour start. |
| `MoveTo` | `y` | `Float64` | Required | Vertical coordinate for the new contour start. |
| `LineTo` | `x` | `Float64` | Required | Horizontal end coordinate for the line segment. |
| `LineTo` | `y` | `Float64` | Required | Vertical end coordinate for the line segment. |
| `QuadraticTo` | `controlX` | `Float64` | Required | Horizontal quadratic Bézier control point. |
| `QuadraticTo` | `controlY` | `Float64` | Required | Vertical quadratic Bézier control point. |
| `QuadraticTo` | `x` | `Float64` | Required | Horizontal end coordinate for the curve. |
| `QuadraticTo` | `y` | `Float64` | Required | Vertical end coordinate for the curve. |
| `CubicTo` | `control1X` | `Float64` | Required | Horizontal first cubic Bézier control point. |
| `CubicTo` | `control1Y` | `Float64` | Required | Vertical first cubic Bézier control point. |
| `CubicTo` | `control2X` | `Float64` | Required | Horizontal second cubic Bézier control point. |
| `CubicTo` | `control2Y` | `Float64` | Required | Vertical second cubic Bézier control point. |
| `CubicTo` | `x` | `Float64` | Required | Horizontal curve end coordinate. |
| `CubicTo` | `y` | `Float64` | Required | Vertical curve end coordinate. |
| `ClosePath` | `—` | — | — | Closes the current contour; another `MoveTo` is required before the next segment. |
<!-- nexadoc:end CANVAS_PARAMETERS -->

`Color` accepts a static color literal or theme color. Dynamic color expressions use a `String` expression that returns `#RGB`, `#RRGGBB`, or `#RRGGBBAA`. All positions, dimensions, and colors can be driven by state or function expressions. Commands draw in source order, so later commands appear over earlier ones. Draw commands have no child blocks or modifiers; only `Path` takes path commands as children. `Canvas` has no Canvas-specific dot modifiers and accepts the shared `.safeAreaInset(edge:) { ... }` modifier.

The compiler lowers every operation to a typed IR command; generated apps do not parse path strings or build per-shape view trees. Compose remembers path geometry by its coordinate expressions, while SwiftUI builds geometry outside the `Canvas` drawing closure. Dynamic values update when their expressions change. Keep geometry in state or expressions and avoid rebuilding large path data every frame to reduce CPU work and temporary allocations. Both platforms paint directly through their native canvas APIs, with no retained bitmap cache or extra UI node per primitive.

### Spacer

`Spacer()` expands along the parent axis in a `Row` or `Column`. The same rule applies when a plain `if` or `when` branch contributes just one spacer. Inside a `Stack`, a dimensionless spacer leaves the overlay at its content size. Give a spacer a fixed `width` or `height` to express a gap without an empty layout container. Dimensions use points on iOS and dp on Android.

```nx
app OnboardingLayout {
    body {
        Column {
            Spacer(height: 234)
            Text("MAZICA", fontSize: 86, fontWeight: Semibold)
            Spacer()
            Text("Discover music picked for you.")
            Spacer(height: 29)
            Button("Continue") { }
        }
    }
}
```

### Divider

`Divider(color: "#8E8E93", thickness: 0.5)` draws a horizontal separator. Both parameters are required. `color` accepts `#RGB`, `#RRGGBB`, `#RRGGBBAA`, or a theme color. `thickness` accepts a nonnegative number or theme spacing token in points on iOS and dp on Android.

In app screens, `thickness: 0` emits no separator, so a plain divider adds no layout spacing. Divider accepts the common `padding`, `margin`, and accessibility parameters. It has no child content or component-specific modifiers.

### Unified dimensions, padding, and margin

`width`, `height`, and their `min`/`max` constraints accept fixed logical units, a percentage of the parent, `Fill`, or the matching app-window fraction function:

```nx
Column(
    width: 280,
    maxWidth: 90%,
    height: screenHeightFraction(0.5),
    padding: Insets(top: 16, horizontal: 20),
    margin: Insets(bottom: 12)
) {
    Text("A panel sized to its parent and viewport")
}
```

A percentage uses the parent's available content size; `screenWidthFraction(0.5)` and `screenHeightFraction(0.5)` use the current app window. The functions also work with the matching `minWidth`, `maxWidth`, `minHeight`, and `maxHeight`. `Fill` and `100%` both fill a finite parent proposal. If the parent is unbounded on that axis, fill and parent percentages preserve intrinsic sizing. Window measurements are shared and update on resize or rotation.

A number passed to `padding` or `margin` applies to all four edges. `Insets(top:, bottom:, leading:, trailing:)` selects edges, while `horizontal:` and `vertical:` set pairs; omitted edges are zero. `leading` and `trailing` follow right-to-left layout. Negative inset values clamp to zero on both platforms. Padding is inside the component; margin is outside it. A layout's `gap` separates its children, and combines additively with each child's margin. The former component-level `spacing` is now `margin`; `safeAreaInset` accepts only an edge:

```nx
Column(gap: 12, padding: 16) {
    Row(gap: 8, margin: Insets(bottom: 4)) {
        Text("A")
        Text("B")
    }
    Spacer(height: 24)
}
```

`Column`, `Row`, and `FastList` use `gap` for child or item separation. `Stack` overlays children and has no child gap. `Spacer()` expands along its parent axis; `Spacer(height: 24)` remains a fixed space.

Set `cornerRadiusBottom` to round both bottom corners while keeping the top corners square. It can be combined with `cornerRadius`; when both are present, `cornerRadiusBottom` overrides the bottom pair. SwiftUI uses an uneven rounded rectangle and Compose uses a four-corner `RoundedCornerShape`.

Use `width: Fill` or `height: Fill` when a view should consume the finite space its parent offers. `100%` is an alias for `Fill`; both preserve intrinsic sizing when that parent axis is unbounded. These forms also work with `minWidth`, `maxWidth`, `minHeight`, and `maxHeight`.

`Row(alignment:)` positions children vertically (`Start`, `Center`, or `End`). Use `horizontalArrangement: Start|Center|End` to place the child group across the available width; it defaults to `Start`. Setting `horizontalArrangement` makes the Row use available width, constrained by any explicit width bounds.

### ScrollView

`Column` and `Row` arrange content without scrolling. Wrap content in `ScrollView` when it must move beyond the visible viewport. The viewport fills the bounded space offered by its parent. If the parent is unbounded along the scroll axis, provide a finite `height` for a vertical scroll view or `width` for a horizontal one.

```nx
app LongArticle {
    let articleScroll = ComponentRef<ScrollView>()

    body {
        Column(gap: 12) {
            Text("Field notes", fontSize: 28, fontWeight: Bold)
            ScrollView(axis: Vertical, ref: articleScroll, height: screenHeightFraction(0.75)) {
                Column(gap: 12) {
                    Text("The walk continues beyond the ridge.")
                    Text("The final observation", margin: Insets(top: 1000))
                }
            }
            Button("Back to the start") { articleScroll.scrollToTop() }
        }
    }
}
```

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `axis` | `Vertical \| Horizontal` | `Vertical` | Scrolls on one axis. Arrange content with a `Column` or `Row` inside the scroll view. |
| `ref` | `ComponentRef<ScrollView>` | Unset | Exposes the typed scrolling methods below. Calls on a detached ref return `ComponentRefError<Void>`. |
| `hideHorizontalScrollbar` | `Bool` | `true` | Hides the horizontal native scroll indicator. Set to `false` to use the platform default when horizontal scrolling is active. |
| `hideVerticalScrollbar` | `Bool` | `true` | Hides the vertical native scroll indicator. Set to `false` to use the platform default when vertical scrolling is active. |
| `width`, `height` | `Dimension` | Parent proposal | Sets the viewport size. Accepts logical units, a parent-relative percentage, `Fill`/`100%`, or the matching window-fraction function. |
| `minWidth`, `maxWidth`, `minHeight`, `maxHeight` | `Dimension` | Unset | Constrains the viewport using the same syntax as `width` and `height`. |
| `padding` | `Number \| Insets` | `0` on every edge | Insets the scroll content. The padding moves with the content and contributes to its scrollable extent. |
| `margin` | `Number \| Insets` | `0` on every edge | Adds space outside the viewport. It does not become content padding. |
| `background` | `Color` | Transparent | Fills the viewport background. A color can be a hex string or a color expression. |
| `cornerRadius` | `Float64` | Unset | Clips the viewport to a rounded rectangle. |
| `cornerRadiusBottom` | `Float64` | Unset | Sets both bottom corner radii; when combined with `cornerRadius`, it overrides only the bottom pair. |
| `borderColor` | `Color` | Unset | Border color. A border is drawn when both `borderColor` and `borderWidth` are supplied. |
| `borderWidth` | `Float64` | Unset | Border thickness in logical units; paired with `borderColor`. |
| `opacity` | `Float64` | `1` | Sets viewport opacity. |
| `scale` | `Float64` | Unset | Applies a uniform visual scale. |
| `scaleY` | `Float64` | Unset | Overrides the vertical scale independently. |
| `rotation` | `Float64` | Unset | Rotates the viewport in degrees. |
| `offsetY` | `Float64` | Unset | Applies a vertical visual offset in logical units. |
| `shadow` | `Shadow(radius:, x:, y:, color:)` | Unset | Draws a shadow behind the viewport. |
| `blur` | `Float64` | Unset | Applies a blur radius in logical units. |
| `clip` | `Rounded(radius)` | Unset | Clips the viewport to a rounded rectangle. |
| `zIndex` | `Int32` | `0` | Controls drawing order relative to siblings. |
| `glass` | `Glass(shape:, tint:)` or a glass shape string | Unset | Applies the shared glass surface treatment. Supported shapes are `circle`, `capsule`, and `rounded(radius)`. |
| `animation` | `AnimationSpec` | Unset | Animates changes to the viewport's measured size. |
| Child block | Nexa nodes | Required | Children are created eagerly. A child's margin remains inside the scroll content extent. |

`ScrollView` hides its indicators by default to preserve Nexa's current behavior. Set the active axis flag to `false` to use the native iOS indicator. Compose currently renders no scrollbar for these scroll modifiers, so the hide flags do not change Android visuals. Native touch gestures and fling behavior are retained. A `ScrollView` creates all children eagerly, so use `FastList` for large collections or repeated data; see [SwiftUI scroll views](https://developer.apple.com/documentation/swiftui/scroll-views) and [Compose scroll modifiers](https://developer.android.com/develop/ui/compose/touch-input/scroll/scroll-modifiers).

The typed ref supports these calls:

| Method | Signature | Behavior |
|---|---|---|
| `scrollToTop` | `(animated: Bool = true) -> Result<Void, ComponentRefError<Void>>` | Moves to the logical start of the selected axis. |
| `scrollToEnd` | `(animated: Bool = true) -> Result<Void, ComponentRefError<Void>>` | Moves to the logical end of the selected axis. |
| `scrollToOffset` | `(offset: Float64, animated: Bool = true) -> Result<Void, ComponentRefError<Void>>` | Moves from the logical start by logical points/dp. The offset is clamped to the scrollable range. |

`safeAreaInset` can reserve its attached content against a compatible `ScrollView`. `KeyboardAware` reuses a nested `ScrollView` rather than creating a second scroll container. `.scrollHeader` accepts only a vertical `ScrollView` owner.

Use `scale` for uniform visual scaling and `scaleY` for an independent vertical transform on `Column`, `Row`, `Stack`, and `Text`. Both accept a `Float64` expression and animate when the state is changed inside `withAnimation`; when both are provided, `scaleY` overrides the vertical part while `scale` controls the horizontal part.

### System bars

Set native system-bar appearance once at the app or screen root. Nexa draws requested backgrounds into the system insets while retaining native status icons.

| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `style` | `Default \| Light \| Dark` | `Default` | Selects status-bar content appearance. `Light` requests light icons and `Dark` requests dark icons. |
| `hidden` | `Bool` | `false` | Shows or hides the status bar. |
| `background` | Hex color | None | Fills the status-bar inset on Android and iOS. |
| `navigationBarBackground` | Hex color | None | Fills the Android navigation-bar inset. iOS ignores this Android-only surface color. |

On iOS 27 and later, `style` is applied to the status bar alone. Earlier iOS versions inherit the system status-bar appearance rather than changing the whole screen's color scheme. Android applies the requested icon appearance without changing the app theme.

```nx
app MazicaShell {
    screen Home { Text("Home") }

    body {
        StatusBar(style: Light, hidden: false, navigationBarBackground: "#000000")
        NavigationStack(root: Home)
    }
}
```

## System insets and edge-attached content

Nexa reads viewport size and visual safe insets once at the app root and shares an immutable, reactive snapshot with components. The root does not pad app content: backgrounds and content can draw edge-to-edge. `SystemInsets.top`, `.bottom`, `.leading`, and `.trailing` read raw logical insets; they never consume or change them. Apply them where controls need protection:

```nx
app AccountSettings {
    body {
        Form(padding: Insets(
            top: 16 + SystemInsets.top,
            bottom: SystemInsets.bottom,
            horizontal: 20
        )) {
            Section(title: "Account") {
                Text("elias@example.com")
            }
        }
    }
}
```

Keep full-bleed artwork outside the padded foreground subtree:

```nx
app StoryViewer {
    body {
        Stack {
            Image(asset: "story_cover.png", description: "Mountain landscape", fit: Fill)
            Column(
                gap: 12,
                padding: Insets(top: SystemInsets.top + 16, leading: 20, trailing: 20),
                margin: Insets(bottom: SystemInsets.bottom + 16),
                alignment: Center
            ) {
                Text("A weekend above the clouds", fontSize: 26, fontWeight: Bold, color: "#FFFFFF")
                Text("Read the field notes", fontSize: 16, color: "#F1F5F9")
            }
        }
        .safeAreaInset(edge: Bottom) {
            Button("Save story") { }
        }
    }
}
```

`safeAreaInset` attaches measured content to one safe edge with no additional gap. When one compatible scroll owner is inside its content, Nexa reserves the attachment in that scroll viewport; without an owner it overlays the body, and with ambiguous ownership it does not select an arbitrary list. The attachment does not change `SystemInsets` values.

An attachment's layout background paints its own bounds. The device's safe area positions the attachment, so its distance from the physical screen edge can vary by device.

| Concern | Contract |
|---|---|
| Window metrics | One root snapshot carries viewport size and visual insets. iOS reads the window safe-area values; Android unions system bars, display cutouts, and waterfall insets and converts pixels to `dp`. Resize, rotation, cutouts, and transient bars update the snapshot. |
| `SystemInsets` | Raw visual insets in logical units. Reading them never pads content and never consumes an edge. Use them in explicit `padding` or `margin` expressions. |
| Keyboard and gestures | IME and gesture regions remain separate from visual insets. `KeyboardAware` defaults to `Stay`; `behavior: Avoid` opts into moving content above the keyboard. |
| Scroll content | `ScrollView`, `FastList`, and `Form` remain edge-to-edge by default. `safeAreaInset` reserves the measured attachment and relevant safe edge for a unique scroll owner; no synthetic row or extra gap is inserted. |
| Insets and direction | Physical left/right values are mapped to logical leading/trailing using the active layout direction. Android overlapping visual inset sources use the maximum value on each edge. |

For a feed, `safeAreaInset` keeps the action clear of the final row while leaving each row's layout untouched:

```nx
app ReadingFeed {
    body {
        FastList(count: 32, gap: 8) { index in
            Column(padding: 12) {
                Text("Field note \(index + 1)", fontSize: 18, fontWeight: Semibold)
                Text("A short update from the expedition.", fontSize: 14, color: "#64748B")
            }
        }
        .safeAreaInset(edge: Bottom) {
            Button("Write a note") { }
        }
    }
}
```

### Adaptive scroll headers

Attach one custom header to a subtree containing exactly one vertical native scroll owner. The modifier can wrap `ScrollView`, `FastList`, or `Form`; it does not replace scrolling or introduce an extra scroll container. If there are zero or multiple compatible owners, the compiler reports the relationship and asks you to place the modifier on the intended owner.

| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `behavior` | `Pinned \| Collapse \| HideOnScroll` | `Pinned` | `Pinned` keeps the measured header height. `Collapse` shrinks it linearly as the owner scrolls through the first 120 logical points/dp. `HideOnScroll` hides after 8 logical points/dp of downward content movement and reveals on upward movement. |
| `collapsedHeight` | `Float64` (points on iOS, dp on Android) | `56` for `Collapse` | The minimum height used by `Collapse`. It must be positive and is valid only with `behavior: Collapse`. |
| Header block | Node block | Required | Ordinary Nexa composition for the header. Use `padding: Insets(top: SystemInsets.top)` in this block when header controls need protection from the status area; reading the inset does not consume it. |

```nx
app Preferences {
    state notificationsEnabled: Bool = true

    body {
        Form {
            Section(title: "Notifications") {
                Switch(value: notificationsEnabled, label: "Daily updates")
            }
        }
        .scrollHeader(behavior: Collapse, collapsedHeight: 56) {
            Column(padding: Insets(top: SystemInsets.top, horizontal: 16), background: "#F8FAFC") {
                Text("Preferences", fontSize: 30, fontWeight: Bold)
            }
        }
    }
}
```

The system `NavigationStack(titleMode: Large)` remains the native choice for standard large titles. Custom header tracking is local to the header: Swift observes the native scroll view offset, Compose observes nested vertical scroll deltas, and neither backend measures list rows. Hide/reveal honors reduced-motion settings on iOS and the system animation scale on Android. Scroll state and list identity remain owned by `FastList` or `Form`.

### KeyboardAware

`KeyboardAware` preserves its existing scroll dismissal behavior and can either stay fixed to the window or avoid the software keyboard. It reuses a nested `ScrollView`, `FastList`, or `Form` as the native scroll owner; when there is no scroll owner, it supplies a vertical scrolling container.

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `dismiss` | `Interactive \| Never` | `Interactive` | Controls whether a drag can dismiss the software keyboard. |
| `behavior` | `Stay \| Avoid` | `Stay` | `Stay` leaves the scope at the window position and allows the IME to cover content. `Avoid` resizes or moves the scope above the IME. |
| `hideHorizontalScrollbar` | `Bool` | `false` | Hides a horizontal native scroll indicator in a nested scroll owner. |
| `hideVerticalScrollbar` | `Bool` | `false` | Hides a vertical native scroll indicator in the reused or supplied scroll owner. |
| `focusedInputOffset` | `Float64` | `0` | Adds logical-unit clearance between the focused input and the nearest keyboard or toolbar obstruction. |

`KeyboardAware` accepts its scrolling content and at most one direct `KeyboardToolbar` child. The toolbar accepts ordinary Nexa content, stays pinned immediately above the software keyboard, and is hidden while the software keyboard is closed. It is rendered outside the scrollable content, so it does not move with a `ScrollView`, `FastList`, `Form`, or supplied scroll container.

The `.onShow` and `.onHide` modifiers each accept one typed `KeyboardEvent` binding. They run once at the beginning of a software-keyboard transition; `height` is the target IME height in logical units (`0` for hide), and `duration` is the native transition duration in seconds. Hardware-keyboard focus changes do not fire either event. Keyboard movement stays native and does not stream per-frame state updates.

| Modifier | Binding | Behavior |
|---|---|---|
| `.onShow { event -> ... }` | `KeyboardEvent` | Runs once when the software keyboard starts appearing. |
| `.onHide { event -> ... }` | `KeyboardEvent` | Runs once when the software keyboard starts disappearing; `event.height` is `0`. |

`KeyboardEvent` exposes `height: Float64` in logical units and `duration: Float64` in seconds.

When `KeyboardAware` creates its own scroll container, these flags control that container. When it reuses a `ScrollView`, `FastList`, or `Form`, set the flags on that scroll owner directly. Android Compose does not draw a scrollbar for its built-in scroll modifiers.

```nx
app MessageComposer {
    state message: String = ""
    state keyboardHeight: Float64 = 0.0

    body {
        KeyboardAware(behavior: Avoid, dismiss: Interactive, focusedInputOffset: 8) {
            Column(gap: 12, padding: 16) {
                Text("Message the expedition team", fontWeight: Semibold)
                TextInput(value: message, placeholder: "Write a message")
            }
            KeyboardToolbar {
                Button("Done") { }
            }
        }
        .onShow { event -> keyboardHeight = event.height }
        .onHide { event -> keyboardHeight = event.height }
    }
}
```

The Android host uses a non-resizing IME policy by default so `Stay` remains anchored to the physical window. `Avoid` applies native IME insets to the `KeyboardAware` scope. Text input focus, keyboard dismissal, accessory placement, and keyboard animation continue to use native platform behavior.

## Input and interaction

Bind controls directly to declared `state`. `TextInput` and `Switch` accept typed `.onChange { ... }` actions when a control change also needs side effects. `Button` action blocks contain app state updates.

### Button

`Button` renders a native action on both platforms. Its optional `accessibilityLabel` is useful for icon-only actions; without it, assistive technology uses the visible label or the platform's native icon description.

On iOS, physical tap activation checks the delivered location against the button's measured bounds and outline. A tap outside that area cannot activate the button through native touch tolerance. This adds no padding or margin; accessibility activation continues through the native button action. AOT and DevRuntime use the same primitive.

A passive touch observer is shared by buttons in each window. It never recognizes or consumes gestures; SwiftUI retains native pressing, release feedback, and activation. Each button provides a non-interactive bounds probe, and pointer movement does not update SwiftUI state.

Regular bordered and prominent buttons with an icon and label use 8 points or dp of horizontal content padding. The gap between the icon and label is 8 points or dp across button sizes.

| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `label` | `String` expression | Required positional value | Visible button text. |
| `comment` | `String` | None | Translator context for the visible label. |
| `icon` | system name `String` or `Icon(...)` value | None | Adds a system or set-named custom icon; unknown set and icon names are compile errors. |
| `loading` | `Bool` expression | `false` | Replaces the label with a native progress indicator and disables activation. |
| `disabled` | `Bool` expression | `false` | Disables activation while retaining the label. |
| `style` | `BorderedProminent`, `Bordered`, `Borderless`, or `Plain` | `BorderedProminent` | Selects the shared button treatment. |
| `size` | `Small`, `Regular`, or `Large` | Native default | Selects the native control size. |
| `shape` | `Capsule`, `Circle`, or `Rounded(radius)` | Shared capsule | Selects the outline shape. |
| `tint` | Color expression (`String`) | Depends on style | Overrides the button tint. Prominent buttons use the shared Nexa accent by default. |
| `glass` | `Bool` | `false` | Enables the native glass treatment where available. |
| `accessibilityLabel` | `String` expression | Native label | Overrides the accessible name, including while the button is loading. |
| action block | Actions | Required | Runs when the enabled button is activated. |

```nx
Button("", icon: Icons.system.add, shape: Circle, accessibilityLabel: "Add task") {
    taskCount = taskCount + 1
}
```

### TextInput

`TextInput` binds directly to mutable `String` state and uses the native text control on each
platform. iOS uses a UIKit text control inside SwiftUI; Android uses Compose BasicTextField. Both AOT
and DevRuntime call the same platform primitive. Static font and color options are typed at compile time. Placeholder strings are
localized automatically. `clearable` adds an inline clear control on both platforms. `focused: true`
requests focus once when the native input mounts; it is not a binding and does not track keyboard or
focus changes. Use a typed `ComponentRef<TextInput>` with `.focus()` and `.blur()` for later actions.
`.onFocus` independently runs when the native field gains focus and does not require a state.

Both platforms use regular-weight input text without inherited letter spacing. Placeholder and
search/clear icons use `#8E8E93`; `placeholderColor` overrides the placeholder independently.
Refs attach only to mounted editors, so temporary layout measurements cannot take focus ownership.

<!-- nexadoc:begin TEXT_INPUT_PARAMETERS -->
| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `value` | mutable `String` state | Required | Current text; native edits update the bound state before `.onChange` runs |
| `placeholder` | `String` literal | Required | Shown while the bound value is empty and automatically localized |
| `comment` | `String` literal | Omitted | Translator context for the placeholder |
| `keyboardType` | `Text`, `Number`, `Email`, `Phone`, or `Url` | `Text` | Selects the native keyboard layout |
| `isSecure` | `Bool` | `false` | Masks the entered text and selects secure-entry behavior |
| `autofill` | `Username`, `Password`, or `OneTimeCode` | Omitted | Hints the native autofill service about the expected value |
| `returnKeyType` | `Done`, `Search`, `Send`, or `Next` | Native default; `Done` for an action block and `Search` for `searchable` | Sets the keyboard action; submit actions run before native dismissal |
| `multiline` | `Bool` | `false` | Uses a vertically expanding native text control; submit action blocks are not supported |
| `autocorrect` | `Bool` | Platform default | Enables or disables native spelling correction |
| `capitalization` | `None`, `Sentences`, `Words`, or `Characters` | `Sentences` | Selects automatic capitalization behavior |
| `focused` | `Bool` expression | `false` | Requests keyboard focus once when the native input mounts; changing it later does not control focus |
| `ref` | `ComponentRef<TextInput>` | Omitted | Provides `.focus()` and `.blur()` actions for the mounted input |
| `maxLength` | positive integer literal | Unlimited | Bounds user-perceived Unicode characters accepted from native editing |
| `font` | `Body` or `Title3` | Platform default | Selects a shared native text style |
| `fontSize` | non-negative number or `FontSize` theme token | Platform default | Sets entered-text and placeholder size in points on iOS and `sp` on Android |
| `fontFamily` | font-family `String` or font-family theme token | `Theme.Default` when declared, otherwise platform default | Selects an automatically discovered font family from `assets/fonts/` and resolves its closest packaged face for `fontWeight` |
| `textColor` | hex color `String` or color theme token | Platform default | Sets the entered-text color |
| `placeholderColor` | hex color `String` or color theme token | `#8E8E93` | Sets the placeholder color independently of entered text |
| `clearable` | `Bool` | `false` | Shows an inline clear control on both platforms; clearing updates value and fires onChange |
| `minLines` | positive integer literal | 1 | Minimum visible line count; requires `multiline: true` |
| `maxLines` | positive integer literal | Unlimited | Maximum explicit input lines and visible line count; rejects edits adding excess line breaks; requires `multiline: true` |
| `searchable` | `Bool` | `false` | Adds a native search icon and uses the Search return-key action; cannot be combined with multiline or submit actions |
<!-- nexadoc:end TEXT_INPUT_PARAMETERS -->

`minLines` reserves visible space. `maxLines` caps both the visible height and the number of
explicit newline-separated input lines. An edit or paste that adds excess line breaks is
rejected without firing `.onChange`. Wrapped text remains scrollable inside the field; resizing
or changing font size does not remove text. CRLF counts as one line break.

`maxLength` counts user-perceived Unicode characters, including combined emoji. Bounded insertions
and pastes preserve the existing text after the cursor. Single-line
inputs convert pasted line breaks to spaces. Limits apply to native edits; programmatic state
assignments remain under app control, and existing over-limit text can be edited down.
Secure fields disable autocorrection and automatic capitalization. Android selects password
IME variants for `Text` and `Number` keyboards. Clear controls reserve a 48-point/dp slot so
showing the icon does not change the input row height.


<!-- nexadoc:begin TEXT_INPUT_EVENTS -->
| Action or modifier | Type | Default | Behavior |
|---|---|---|---|
| `action block` | actions | Omitted | Runs on submit for a single-line field; defaults the return key to `Done` |
| `.onChange` | one `String` binding and actions | Omitted | Runs after user-driven edits with the new text bound to its parameter; programmatic state changes do not trigger it |
| `.onFocus` | actions | Omitted | Runs when the field gains native focus; does not require a focus state |
<!-- nexadoc:end TEXT_INPUT_EVENTS -->

Common accessibility options also apply: `accessibilityLabel` is required when any of
`accessibilityHint`, `accessibilityValue`, or `accessibilityRole` is supplied. Accessibility
strings are localized automatically.

```nx
app SongSearchField {
    state query: String = ""
    state changedText: String = ""
    state focusEntries: Int32 = 0

    let queryInputRef = ComponentRef<TextInput>()
    body {
        Column(gap: 8, padding: 16) {
            TextInput(
                value: query,
                placeholder: "Search songs and artists",
                keyboardType: Text,
                returnKeyType: Search,
                autocorrect: false,
                capitalization: None,
                fontSize: 16,
                textColor: "#FFFFFF",
                placeholderColor: "#9F9F9F",
                clearable: true,
                ref: queryInputRef,
                accessibilityLabel: "Search songs and artists",
            ).onFocus {
                focusEntries = focusEntries + 1
            }.onChange { typed ->
                changedText = typed
            }
            Button("Focus search") {
                queryInputRef.focus()
            }
            Button("Dismiss input focus") {
                queryInputRef.blur()
            }
            Text("Last edit: \(changedText) · focus events \(focusEntries)")
        }
    }
}
```

### Switch

`Switch` binds a Boolean state value to the native toggle on each platform. Its optional
`.onChange` action receives the new value when the user changes the control: SwiftUI uses a
native `Toggle`, and Android uses Material 3 `Switch`. Keep persistence and immediate behavior
changes in this event action; the bound state is updated before the action runs.

| Argument or modifier | Type | Required/default | Behavior |
|---|---|---|---|
| `value` | Mutable `Bool` state | Required | The current toggle value. |
| `label` | `String` expression | Required | Visible and accessible control label. |
| `comment` | `String` | Omitted | Translator context for the label. |
| `.onChange { value -> ... }` | One `Bool` binding and actions | Omitted | Runs after a user changes the toggle, with the new value bound to `value`. |

```nx
app AudioPreferences {
    state skipSilence: Bool = false
    state savedPreference: Bool = false

    body {
        Switch(value: skipSilence, label: "Skip silent passages")
            .onChange { enabled ->
                savedPreference = enabled
            }
        Text("Persisted: \(savedPreference)")
    }
}
```

### Slider

`Slider` binds to mutable `Float64` state and accepts a dynamic range, which lets a
media player bind its position directly to the current track duration. Omit `step`
or set it to `0.0` for a continuous seek bar; a positive step quantizes values.
Nexa uses SwiftUI `Slider` on iOS and Material 3 `Slider` on Android. Both use
native sizing and interaction; `tint` colors the active track. `.onEditingChanged`
follows the native control's editing session. Stepped sliders show tick marks by
default. SwiftUI exposes native tick marks on iOS 26 and later; older iOS versions
still snap to the configured step but do not display marks. Set
`showStepIndicators: false` to hide the marks.
Track/thumb colors and custom dimensions remain accepted for source compatibility,
but native sliders do not apply them consistently across platforms.

<!-- nexadoc:begin SLIDER_PARAMETERS -->
| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `value` | mutable `Float64` state | Required | Current slider value; updated before `.onChange` actions run |
| `min` | `Float64` expression | Required | Lower end of the value range |
| `max` | `Float64` expression | Required | Upper end of the range; must be greater than `min` when rendered |
| `step` | non-negative `Float64` literal | Optional; `0.0` (continuous) | Positive values quantize interaction; omitted or `0.0` keeps continuous native values |
| `showStepIndicators` | `Bool` | `true` | Shows native tick marks on stepped sliders; iOS displays them on iOS 26 and later |
| `tint` | color expression (`String`) or `String` state | Platform accent | Filled portion of the track |
| `trackColor` | color expression (`String`) or `String` state | Native platform color | Retained for source compatibility; native track styling takes precedence |
| `thumbColor` | color expression (`String`) or `String` state | Native platform color | Retained for source compatibility; native thumb styling takes precedence |
| `trackHeight` | positive `Dp` number | Native platform size | Retained for source compatibility; native control sizing takes precedence |
| `thumbSize` | positive `Dp` number | Native platform size | Retained for source compatibility; native control sizing takes precedence |
| `hitSlop` | non-negative `Dp` number | Native platform hit area | Retained for source compatibility; native control hit testing takes precedence |
<!-- nexadoc:end SLIDER_PARAMETERS -->

<!-- nexadoc:begin SLIDER_EVENTS -->
| Modifier | Type | Default | Behavior |
|---|---|---|---|
| `.onChange` | one `Float64` binding and actions | Omitted | Runs as the bound value changes; its `Float64` parameter is commonly named `value` and tap and drag input are supported |
| `.onEditingChanged` | one `Bool` binding and actions | Omitted | Runs with `true` when native editing begins and `false` when it ends; its `Bool` parameter is commonly named `editing` |
<!-- nexadoc:end SLIDER_EVENTS -->

```nx
app EpisodePlayer {
    state position: Float64 = 45.0
    state duration: Float64 = 202.0
    state isSeeking: Bool = false
    state lastSeekRequest: Float64 = 0.0

    body {
        Column(gap: 10, padding: 16, background: "#0F0F0F") {
            Slider(
                value: position,
                min: 0.0,
                max: duration,
                step: 0.0,
                tint: "#CA2828"
            )
                .onChange { seconds ->
                    if !isSeeking {
                        lastSeekRequest = seconds
                    }
                }
                .onEditingChanged { editing ->
                    isSeeking = editing
                    if !editing {
                        lastSeekRequest = position
                    }
                }
            Row(width: Fill) {
                Text(Time.formatDuration(seconds: position), color: "#9F9F9F")
                Spacer()
                Text(Time.formatDuration(seconds: duration), color: "#9F9F9F")
            }
        }
    }
}
```

```nx
app AccountPreferences {
    state email: String = "alex@example.com"
    state marketingEnabled: Bool = false
    state saved: Bool = false

    body {
        Form {
            Section(title: "Contact") {
                TextInput(value: email, placeholder: "Email address", keyboardType: Email)
                Switch(value: marketingEnabled, label: "Product announcements")
                Button("Save preferences", icon: Icons.system.save) {
                    saved = true
                }
                if saved {
                    Text("Preferences saved", color: "#15803D")
                }
            }
        }
    }
}
```

Rows rendered by `Form` use a 56-point minimum on iOS and a 50dp minimum on Android. Row content or explicit padding can make a row taller. Form adds no outer top or bottom content padding by default. Section top margin is zero on iOS 26 and later and Android; earlier iOS versions retain SwiftUI's native section margin because the public section-margin modifier requires iOS 26. Use explicit `Form(padding: Insets(top: ...))` when the first section needs additional top space. Section headings align with row content on both platforms; iOS compensates for the inset-grouped Form's extra four-point heading inset.

Scroll owners keep content padding separate from their viewport. On iOS, Form and the shared scroll adapters use a bounded edge-to-edge viewport; UIKit lists disable automatic system-inset adjustment. Authored padding reaches scroll content once, while margin constrains and clips the viewport. AOT and DevRuntime use the same native adapters.

For `padding: Insets(top: SystemInsets.top)`, initial content starts below the status bar and can scroll behind it. With `margin: Insets(top: SystemInsets.top)`, the initial offset is the same, but the scroll viewport starts below the status bar and clips content at that boundary. `SystemInsets` itself remains the raw window snapshot.

### Form and Section dividers

`Form` and `Section` control automatically rendered row separators with `showDividers`. The option defaults to `true` for existing layouts. A Section value overrides its enclosing Form; an omitted Section value inherits it. These options do not hide an explicit `Divider` child. Form and section backgrounds are transparent by default; set `background` when a filled surface is wanted.

| Component | Parameter | Type | Default | Behavior |
|---|---|---|---|---|
| `Form` | `showDividers` | `Bool` | `true` | Shows separators between direct form rows and rows inside sections. `false` hides those separators for the whole form unless a Section opts back in. |
| `Form` | `background` | `Color?` | `nil` (transparent) | Optional form canvas color, accepted as a hex color string or theme color token. |
| `Form` | `hideHorizontalScrollbar` | `Bool` | `false` | Hides a horizontal native scroll indicator when one is present. |
| `Form` | `hideVerticalScrollbar` | `Bool` | `false` | Hides the native vertical scroll indicator. Omitted or `false` preserves the platform default. |
| `Section` | `showDividers` | `Bool` | Inherits from `Form` (`true` when omitted outside an explicit Form value) | Overrides the enclosing Form setting for rows in this section. |
| `Section` | `background` | `Color?` | `nil` (transparent) | Optional rounded section surface color, accepted as a hex color string or theme color token. |

```nx
app Preferences {
    state remindersEnabled: Bool = true
    state summariesEnabled: Bool = false

    body {
        Form(showDividers: false) {
            Section(title: "Notifications", showDividers: true) {
                Switch(value: remindersEnabled, label: "Reminders")
                Switch(value: summariesEnabled, label: "Daily summary")
            }
        }
    }
}
```

The section above opts back into dividers while other sections remain divider-free.

Event modifiers are reserved for interactions and system triggers. For example, `Pressable` uses `.onTap`, `.onLongPress`, `.onDoubleTap`, `.onDrag`, `.onPinch`, and `.contextMenu` as documented in its syntax-audit entry. Styling remains component arguments.

### ProgressBar

`ProgressBar` renders a linear indicator. Omit `progress` to show the
indeterminate animation; provide a `Float64` value for determinate progress.
Determinate mode uses SwiftUI `ProgressView` on iOS and Material 3
`LinearProgressIndicator` on Android. A custom determinate bar with
`cornerRadius: 0` uses a square track and fill on both platforms and animates
progress changes with a 250 ms linear tween; the animation respects each
platform's reduced-motion setting. Indeterminate mode uses an animated SwiftUI
bar on iOS and the native Material 3 linear indicator on Android. Set
`androidWave` to opt into Android Material 3's native wavy indicator in either
mode; iOS accepts and ignores that Android-specific argument. Determinate values
are clamped to `0...1`; NaN and infinity render as zero.

If an app used the former `android_wave` spelling, rename it to `androidWave`;
the compiler accepts only the camelCase name.

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `progress` | `Float64` | Omitted | Omitted selects the native indeterminate animation. When supplied, values below zero render as zero, values above one render as complete, and non-finite values render as zero. |
| `tint` | `Color` (`String` expression) | Platform native accent | Colors the determinate fill and indeterminate segment. A state string may change the color while the app is running. |
| `trackColor` | `Color` (`String` expression) | Platform native track | Colors the unfilled track in both modes. |
| `thickness` | `Float` (dp/pt) | Platform native thickness | Sets the bar height. Must be finite and non-negative. |
| `cornerRadius` | `Float` (dp/pt) | Platform native shape; half the custom thickness when omitted | Sets the bar and track corner radius in both modes. Must be finite and non-negative. |
| `androidWave` | `Bool` | `false` | Uses Android Material 3's native wavy indicator in determinate or indeterminate mode. iOS accepts the shared argument and ignores it. Android projects using this argument select Material 3 1.5.0-beta01 or later. |
| `accessibilityLabel` | `String` | Omitted | Names the progress indicator for assistive technology. |
| `accessibilityHint` | `String` | Omitted | Adds usage guidance for assistive technology. |
| `accessibilityValue` | `String` | Native progress value | Overrides the announced progress value. |
| `accessibilityRole` | `AccessibilityRole` | Native progress role | Overrides the announced role where supported. |

```nx
app BackupStatus {
    state backupProgress: Float64 = 0.45
    state backupTint: String = "#2563EB"
    state backupTrack: String = "#DBEAFE"

    body {
        Column(gap: 8, padding: 16) {
            Text("Uploading project archive", fontWeight: Semibold)
            ProgressBar()
            ProgressBar(
                progress: backupProgress,
                tint: backupTint,
                trackColor: backupTrack,
                thickness: 8,
                cornerRadius: 4,
                androidWave: true,
                accessibilityLabel: "Backup upload",
                accessibilityValue: "45 percent"
            )
            Text("45% complete", fontSize: 13, color: "#475569")
        }
    }
}
```

### ProgressRing

`ProgressRing` displays determinate or indeterminate progress with a native SwiftUI or Material 3
indicator. Omitting `progress` starts the native indeterminate animation, matching `ProgressBar()`.
The shared `tint`, `trackColor`, `size`, and `thickness` parameters customize its appearance;
omitted dimensions keep the 40-point/dp diameter and 4-point/dp stroke defaults.

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `progress` | `Float64` | Omitted | Omission selects an indeterminate animation. Supplied progress is clamped to `0...1`; non-finite values render as zero. |
| `tint` | `Color` (`String` expression) | Platform native accent | Colors the active arc. A string state can update the tint at runtime. |
| `trackColor` | `Color` (`String` expression) | Tint at 16% opacity | Colors the unfilled track. |
| `size` | `Float` (dp/pt) | `40` | Sets the indicator diameter. Must be finite and non-negative. |
| `thickness` | `Float` (dp/pt) | `4` | Sets the arc and track stroke width. Must be finite and non-negative. |
| `androidWave` | `Bool` | `false` | Uses Android Material 3's native circular wavy indicator. iOS accepts and ignores it. Android projects using this argument select Material 3 1.5.0-beta01 or later. |
| `accessibilityLabel` | `String` | Omitted | Names the progress indicator for assistive technology. |
| `accessibilityHint` | `String` | Omitted | Adds usage guidance for assistive technology. |
| `accessibilityValue` | `String` | Native progress value | Overrides the announced progress value. |
| `accessibilityRole` | `AccessibilityRole` | Native progress role | Overrides the announced role where supported. |

```nx
app UploadStatus {
    state uploadProgress: Float64 = 0.45
    state uploadTint: String = "#2563EB"

    body {
        Column(gap: 12, padding: 16) {
            Text("Uploading project archive", fontWeight: Semibold)
            ProgressRing(
                progress: uploadProgress,
                tint: uploadTint,
                trackColor: "#DBEAFE",
                size: 48,
                thickness: 5,
                accessibilityLabel: "Project archive upload",
                accessibilityValue: "45 percent"
            )
            ProgressRing(androidWave: true)
        }
    }
}
```

## Native child iteration

`ForEach` creates one native child view for every item in a typed array. Use it
when each item needs its own layout position or view identity, including
renderer benchmarks. It eagerly mounts every item; it does not virtualize or
draw into a canvas.

```nx
ForEach(orders) { order, index in
    Text("\(index + 1). \(order.title)")
}
```

| Part | Type | Required/default | Behavior |
|---|---|---|---|
| Collection | `Array<T>` | Required | The current array determines how many native children are mounted. |
| `item` binding | `T` | Required | Exposes the current element to the child block. |
| `index` binding | `Int32` | Required | Exposes the element's current array index. Native identity follows this index; append and remove from the end when existing view identity must remain stable. |
| Child block | One or more Nexa nodes | Required | Each item renders its own child views. iOS uses SwiftUI `ForEach`; Android uses individual Compose children. |
| Modifiers | None | — | `ForEach` has no event modifiers. |

## Repeated data

`FastList` is the virtualized list component. Pass exactly one data source
(`collection`, `count:`, or `sections:`) and an explicit binding block.

Add a row key when collection rows can move, be inserted, or be removed.
Without `key`, row identity follows position and the compiler warns. Use
`key: .id` for records and `key: .self` for values with unique scalar identity.

The compiler checks the number and type of row bindings. When `rowHeight` is
set, row content is vertically centered within that height on both platforms.
When omitted, rows grow to fit their content and have a shared minimum height
of 52 pt/dp.

For ordinary `FastList` variants, omitted or `false` preserves the platform
default. Page-snapping lists keep their existing hidden vertical indicator by
default; set `hideVerticalScrollbar: false` to use the native iOS default.
Setting either flag to `true` hides that native indicator. Android's built-in
Compose scroll modifiers do not draw scrollbars, so there is no visible
indicator to hide there.

| Parameter | Type | Required/default | Behavior |
|---|---|---|---|
| Data source | `Array<T>`, `count: Int32`, or `sections: Array<Array<T>>` | Exactly one source | Positional arrays and named `count:` or `sections:` sources are supported. |
| `key` | Statically known scalar item property | Omitted | Recommended for collection rows whose order or membership can change; without it, identity follows the row position. Use `.self` for unique scalar rows or a stable item property such as `.id`. |
| `axis` | `Vertical`, `Horizontal`, `Grid(Int32)`, `AutoGrid(Int32)`, or `Masonry(Int32)` | `Vertical` | `Grid(columns)` fixes the column count. `AutoGrid(minCellWidth)` fits columns to available width. `Masonry(columns)` places variable-height items into the currently shortest column. Both numeric arguments must be positive integer literals. Masonry is a flat vertical list and cannot use `rowHeight`, `reverseLayout`, `pageSnap`, sticky headers, or swipe actions. |
| `rowHeight` | `Float64` | Content-sized, with a 52 pt/dp minimum | Optional fixed row height; for horizontal lists it sets item height while item width comes from row content, and for grids it is the cell height. Row content is vertically centered within the fixed height. Without it, content can grow rows beyond the shared minimum. Must be greater than zero. |
| `gap` | `Float64` | `0` | Gap between adjacent items. Applies along the list axis, or to both rows and columns for `Grid`, `AutoGrid`, and `Masonry`; `pageSnap` requires zero gap. |
| `scrollPosition` | Mutable `Int32` state | Omitted | Binds and reports the leading unobscured source row index for flat lists. The leading edge is the bottom in a reversed list, where row zero starts. Rows behind a sticky header do not count as visible. |
| `scrollEnabled` | `Bool` expression | Platform default | Enables or disables user-driven scrolling for flat, sectioned, and adaptive-grid lists; supports reactive state. |
| `reverseLayout` | `Bool` | `false` | Reverses a flat vertical list; cannot be combined with sections, sticky headers, or page snapping. |
| `pageSnap` | `Bool` | `false` | Pages a flat vertical list by viewport height; omit `rowHeight`. |
| `showDividers` | `Bool` | `true` | Shows automatically rendered separators between rows in vertical flat and sectioned lists. Set to `false` to hide them. Horizontal lists, grids, and page-snapping lists do not draw row separators. |
| `hideHorizontalScrollbar` | `Bool` | `false` | Hides the native horizontal scroll indicator when present. Use it with `axis: Horizontal`. |
| `hideVerticalScrollbar` | `Bool` | `false` (`true` when `pageSnap: true`) | Hides the native vertical scroll indicator when present, including for vertical, page-snapping, grid, adaptive-grid, masonry, and sectioned lists. |
| `ref` | `ComponentRef<FastList>` | Omitted | Attaches a typed imperative handle for the current list instance. Calls made while it is detached return the typed not-attached failure. |
| `accessibilityLabel` | `String` | Omitted | Accessible label for the list. |

| Modifier | Arguments and body | Behavior |
|---|---|---|
| `.onEndReached { ... }` | Actions | Runs once when the final data row becomes visible; it can run again after the item count changes. |
| `.onScroll { ... }` | Actions | Runs once per observed change of the leading unobscured data row. The initial viewport and indexes skipped by a jump or fast fling do not emit separate callbacks. |
| `.onScrollBeginDrag { ... }` | Actions | Runs once when the user begins dragging a forward vertical flat list. Programmatic scrolling does not emit it; sectioned, reversed, horizontal, and page-snapping lists are not supported. |
| `.onMove(enabled:) { from, to -> ... }` | Optional `Bool` (`true`); event actions | Reorders array-backed vertical and masonry lists. Vertical lists use the native platform list surface. Masonry requires stable item keys for reliable identity; as a dragged card passes another card, the callback moves it in the backing array and the native staggered layout animates the other cards into place. Each crossed position is one move event; releasing completes the current order without applying another move. Android starts vertical reordering with a long press and drag. Reordering and swipe actions can be enabled together. |
| `.stickyHeader { ... }` | Nodes | Adds a header to a flat vertical list. |
| `.sectionHeader { section -> ... }` | Nodes | Renders a header for each `sections:` group. |
| `.swipeActions(edge:, allowsFullSwipe:) { [rowBindings in] ... }` | `edge: Leading \| Trailing` (`Trailing`); `allowsFullSwipe: Bool` (`false`); optional explicitly declared FastList row bindings; one or more `Button` nodes | Adds swipe actions to each row, including while reordering is enabled. Row values such as `item` and `index` are available only when explicitly declared in the action block, using the same names as the FastList row closure (for example, `{ item, index in ... }`). Without a binding header, only outer values are in scope. Touching another row closes the open actions. Label, icon, tint, loading, and disabled state customize each action. iOS uses SwiftUI’s native swipe button appearance. |

Use `AutoGrid` for responsive media galleries so the same source adapts to phones, tablets, and resizable windows:

```nx
FastList(videos, key: .id, axis: AutoGrid(168), rowHeight: 240) { video, index in
    Image(url: video.coverUrl, description: "Video thumbnail", fit: Fill, maxHeight: 240)
}
```

Use `Masonry` when cards have different heights:

```nx
FastList(count: 40, axis: Masonry(2), gap: 12) { index in
    Column(padding: 12, background: "#E8F0FF", cornerRadius: 12) {
        Text("Card \(index)", fontWeight: Semibold)
        if index % 3 == 0 {
            Text("Additional details make this card taller than its neighbors.")
        }
    }
}
```

Use `ComponentRef<FastList>()` when an action needs to scroll a list. The handle
stays the same across updates and is attached only while that list instance is
mounted:

```nx
struct OrderSummary {
    id: Int32,
    itemName: String,
    status: String,
}

app OrderQueue {
    let queueRef = ComponentRef<FastList>()
    state orders: Array<OrderSummary> = [
        OrderSummary(701, "Travel mug", "Packing"),
        OrderSummary(702, "Notebook set", "Ready")
    ]

    body {
        Column(gap: 8) {
            Button("Show the last order") {
                queueRef.scrollToIndex(
                    index: orders.count - 1,
                    animated: true,
                    viewPosition: 0.5
                )
            }
            Button("Return to the first order") {
                queueRef.scrollToTop()
            }
            FastList(orders, key: .id, ref: queueRef) { order, index in
                Row(gap: 8) {
                    Text("\(index + 1). \(order.itemName)")
                    Spacer()
                    Text(order.status)
                }
            }
        }
    }
}
```

`scrollToIndex` takes an optional `animated: Bool = true` and
`viewPosition: Float64 = 0.0`. Position `0.0` places the row at the viewport
start, `0.5` centers it, and `1.0` places it at the end. Values are clamped to
that range. `scrollToTop`, `scrollToEnd`, and `scrollToOffset(offset:)` also
take `animated: Bool = true`.

Each method returns a `Result`. It succeeds while the list is mounted; if the
list is not attached, it returns `ComponentRefError.notAttached`.

```nx
queueRef.scrollToIndex(index: 20) // animated, at the viewport start
queueRef.scrollToIndex(index: 20, viewPosition: 0.5) // center the row
queueRef.scrollToIndex(index: 20, animated: false, viewPosition: 1.0) // jump to the end
queueRef.scrollToEnd(animated: false)
queueRef.scrollToOffset(offset: 240.0, animated: true)
```

```nx
struct OrderLine {
    id: Int32,
    itemName: String,
    quantity: Int32,
    status: String,
}

app OrderHistory {
    state orders: Array<OrderLine> = [
        OrderLine(101, "Travel mug", 2, "Shipped"),
        OrderLine(102, "Notebook set", 1, "Processing")
    ]

    body {
        FastList(orders, key: .id) { order, index in
            Row(gap: 12, padding: 12, background: "#F8FAFC", cornerRadius: 8) {
                Text("\(index + 1). \(order.itemName)", fontWeight: Semibold)
                Text("Qty \(order.quantity)", color: "#475569")
                Spacer()
                Text(order.status, fontSize: 12, color: "#1D4ED8")
            }
        }
    }
}
```

## Reusable components and typed refs

A reusable `.nx` component can expose a typed API by declaring methods inside
its component body. Create a matching `ComponentRef` and pass it with `ref:`.
Methods can be synchronous or `async`. A method that propagates a plugin error
declares that error type after `throws`; its ref call returns a typed `Result`.
Calls made while the component is unmounted report `notAttached`.

Async and failure support follows the component's declared API:

| Ref target | Async methods | Typed method failures | Notes |
|---|---|---|---|
| Built-in `FastList` | Its current scroll commands are synchronous | Only `notAttached` | Scrolling is an immediate command; the API has no other failure case. |
| Reusable `.nx` component | Yes | Yes, with `Result<T, AppError>` using a local enum, or `throws Namespace.ErrorType` for a plugin error | The method body can await async work. A returned `Result` failure becomes the ref call's typed failure. |
| Native plugin component | Yes | Yes, from the component's `.nxid` method signature | The Swift and Kotlin implementations attach the method to the component's ref. |

So the sync-only behavior applies to the built-in `FastList` scroll commands;
reusable and native plugin component methods support async calls and typed
failures.

Use an app enum when the reusable component owns its failure cases. The ref
call keeps those cases in its `Result` and adds `notAttached` to the same typed
failure channel:

```nx
enum ProfileLoadError { offline, notCached }

component ProfileStatus() {
    async fn loadName() -> Result<String, ProfileLoadError> {
        return Err(ProfileLoadError.offline)
    }

    body { Text("Profile") }
}

app ProfileScreen {
    let profileRef = ComponentRef<ProfileStatus>()

    body {
        ProfileStatus(ref: profileRef)
        OnAppear async {
            let result: Result<String, ComponentRefError<ProfileLoadError>> =
                await profileRef.loadName()
        }
    }
}
```

```nx
component QuantityStepper() {
    state quantity: Int32 = 1

    fn add(amount: Int32) -> Void {
        quantity = quantity + amount
    }

    body {
        Text("Quantity: \(quantity)")
    }
}

app Cart {
    let stepperRef = ComponentRef<QuantityStepper>()

    body {
        Column {
            QuantityStepper(ref: stepperRef)
            Button("Add two") {
                stepperRef.add(amount: 2)
            }
        }
    }
}
```

The handle keeps the same identity across updates. A component without declared
ref methods cannot be used as `ComponentRef<T>` or receive `ref:`. Each method
uses the types in its declaration and returns
`Result<Return, ComponentRefError<Failure>>`. A normal non-throwing method uses
`Void` for `Failure`. A method returning `Result<Value, AppError>` exposes
`Result<Value, ComponentRefError<AppError>>`; its success or failure is passed
through directly. A `throws Namespace.ErrorType` method uses that plugin error
as `Failure`. Choose one failure style for each method instead of combining
`throws` and `Result`.

```nx
plugin "plugins/video" as Video

component PlayerControls(player: Video.Player) {
    async fn currentSource() -> String throws Video.PlayerFailure {
        return await player.currentSource()
    }

    fn seek(position: Float64) -> Void throws Video.PlayerFailure {
        player.seek(position: position)
    }

    body { Text("Playback controls") }
}

app LessonPlayback {
    let player = Video.Player("lesson-player")
    let controlsRef = ComponentRef<PlayerControls>()

    body {
        PlayerControls(player: player, ref: controlsRef)
        OnAppear async {
            let source: Result<String, ComponentRefError<Video.PlayerFailure>> =
                await controlsRef.currentSource()
        }
        Button("Seek to the preview") {
            let result: Result<Void, ComponentRefError<Video.PlayerFailure>> =
                controlsRef.seek(position: 30.0)
        }
    }
}
```

`await` is required when calling an async ref method. The result keeps the
plugin's declared error type, so callers can handle not-attached and plugin
failures without a platform-specific exception API.

## Navigation and modal content

See the [Navigation Guide](navigation.md) for a beginner-friendly explanation of every navigation parameter, including presentation styles and sheet detents.

Declare destinations as `screen` blocks and select the root with `NavigationStack(root: ...)`. A `NavigationLink` is a declarative link in the view tree; `Navigation.push(...)` and `Navigation.back()` are imperative actions that work in foreground action blocks, including button, lifecycle, list, and plugin event actions. App links configured with `deepLinks` route incoming URLs by screen slug and scalar arguments in the path or named query parameters; use `Link(url: ...)` to open an external URL.

Pass route arguments positionally in the destination's declaration order. The
compiler checks the destination and each argument type. A screen declared in
the same `.nx` file is available directly. A screen declared in another source
file is available after importing that file relative to the importing source.

`NavigationLink` and `Navigation.push` accept the same optional `transition`
and `animation` settings. They apply only to `presentation: Card`; `Sheet` and
`FullScreen` keep their native presentation and dismissal motion. See the
[navigation motion guide](navigation.md#choose-a-screen-transition) for
presets, overrides, Back behavior, and shared matches.

The `.sharedElement(id:)` modifier is supported by `Image`, `Text`,
`TextReveal`, `Icon`, and `Shape`. `.sharedContainer(id:)` is supported by
`Row`, `Column`, and `Stack`. Matching IDs must be unique within the navigation
stack; missing or ambiguous matches fall back to the selected route transition.

`NavigationStack` uses the platform's native inline title by default: SwiftUI's centered inline title on iOS and Material 3's centered top app bar on Android. Set `titleAlignment: Leading` to place the title beside Back; set `Center` to keep the centered layout. Set `titleMode: Large` for SwiftUI's large title and Material 3's expanding large top app bar. Set `showNavigationBar: false` when screens draw a custom header and back control; pushed screens then use the full content area without an extra native bar.

| Parameter | Type | Required/default | Behavior |
|---|---|---|---|
| `root` | Declared screen | Required | Screen shown at the root of the stack. |
| `showNavigationBar` | `Bool` | `true` | Shows native navigation chrome on pushed screens. Set `false` when each screen supplies its own header and back control. |
| `titleMode` | `Inline` or `Large` | `Inline` | Inline keeps the title in the back-control row. Large expands and collapses with scroll on both platforms. |
| `titleAlignment` | `Automatic`, `Leading`, or `Center` | `Automatic` | Inline title placement. Automatic uses each platform's native centered title. Leading is an explicit layout beside the back button. Large titles keep their native leading alignment. |
| `transition` | `Native`, `Fade`, `Slide`, or `Zoom` | Omitted | Default motion for `Card` pushes from this stack. Omitted preserves native platform behavior. A link or push can override it. |
| `animation` | `Spring(...)` or `Tween(...)` | Omitted | Native timing for pushes and reversed pops. A route can override it. |

```nx
app SupportCenter {
    screen HelpHome {
        Column(gap: 12, padding: 16) {
            Text("Support", fontSize: 24, fontWeight: Bold)
            NavigationLink(destination: ContactSupport) {
                Text("Contact support")
            }
            Button("Open order details") {
                Navigation.push(OrderDetail(101))
            }
        }
    }

    screen ContactSupport {
        Column(gap: 12, padding: 16) {
            Text("We're here to help")
            Link(url: "https://support.example.com") {
                Text("Open help center")
            }
            Button("Close this screen") {
                Navigation.back()
            }
        }
    }

    screen OrderDetail(orderID: Int32) {
        Column(gap: 8, padding: 16) {
            Text("Order \(orderID)", fontSize: 22, fontWeight: Bold)
            Button("Back to support") { Navigation.back() }
        }
    }

    body {
        NavigationStack(root: HelpHome)
    }
}
```

For a destination stored in `screens/OrderDetail.nx`, add this at the top of
`App.nx`: `import "screens/OrderDetail.nx"`. Then push it with
`Navigation.push(OrderDetail(orderID))`, using a value whose type matches the
screen parameter. No import is needed for a screen in the current file.

### BottomSheet

`BottomSheet` uses SwiftUI `.sheet` on iOS and a Compose sheet on Android. Use
fractional `detents` for fixed resting heights, or set `contentSized: true` to
fit the sheet to its measured child content. These modes are exclusive. Drag a
fractional sheet to change its height; a content-sized sheet follows its content
height and can still be dismissed by dragging. The child block uses Nexa
`Column` defaults on both platforms: children are centered horizontally and
start at the top of the available content area immediately after the native drag
indicator. The sheet adds no content inset by default. Set `contentPadding` to
add a uniform inset; padding on child layouts adds to it.
Set `cornerRadius` to override the top corner radius on both platforms. iOS
uses SwiftUI's presentation radius on iOS 16.4+ and the UIKit sheet controller
on earlier supported iOS versions. Omit it to preserve each platform's native
sheet shape.
A `NavigationStack` may be the sheet's direct child; its pushed destinations stay
inside the sheet. Back returns to the sheet's previous screen and dismisses the
sheet only when its root is active.

<!-- nexadoc:begin BOTTOM_SHEET_PARAMETERS -->
| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `ref` | `ComponentRef<BottomSheet>` | Omitted | Controls presentation through the typed `present()` and `dismiss()` methods |
| `isPresented` | mutable `Bool` binding | Omitted | Binds sheet visibility directly to a mutable boolean state without requiring a `ComponentRef` |
| `contentSized` | `Bool` | `false` | Fits the sheet to its laid-out content; cannot be combined with `detents` or `initialDetent` |
| `contentPadding` | non-negative `Dp` number | 0 dp | Uniform inset around sheet content; explicit child padding adds to it |
| `cornerRadius` | non-negative `Dp` number | Platform sheet shape | Sets the top radius on Android and on all supported iOS versions through SwiftUI or UIKit |
| `detents` | `Array<Float64>` fractions in `(0, 1]` | `[0.5, 1.0]` | Available resting heights as fractions of screen height; at least one unique ascending value is required |
| `initialDetent` | `Float64` fraction in `(0, 1]` | First entry in `detents` | Initial resting height; must match one configured detent |
| `showDragIndicator` | `Bool` | `true` | Shows or hides the platform-native drag indicator |
| `allowsDismissal` | `Bool` | `true` | Allows drag dismissal and outside-tap dismissal for modal sheets; Android Back also obeys `shouldDismissOnBackPress`; `ref.dismiss()` can always close the sheet |
| `allowsBackgroundInteraction` | `Bool` | `false` | Removes the modal barrier and lets taps reach the screen behind the sheet (iOS 16.4+) |
| `shouldDismissOnBackPress` | `Bool` | `true` | On Android, Back dismisses when `allowsDismissal` is also true; otherwise Back is consumed while the sheet stays open |
| `backgroundColor` | color string or `String` state | Platform sheet surface | Overrides the sheet surface color; use `#00000000` for a transparent surface |
| `scrimColor` | color string or `String` state | Platform modal scrim | Overrides the Android modal dim layer; a transparent color does not remove the modal barrier |
<!-- nexadoc:end BOTTOM_SHEET_PARAMETERS -->

A single ascending fractional list defines every resting height. For example,
`detents: [0.25, 0.5, 0.85]` allows 25%, 50%, and 85% heights. `initialDetent`
must match one entry in that list. `allowsDismissal: false` disables drag-to-dismiss;
`ref.dismiss()` can still close the sheet. `shouldDismissOnBackPress:
false` consumes Android Back while keeping the sheet open. `allowsBackgroundInteraction:
true` makes the sheet non-modal: taps outside its surface reach the screen behind
it and do not close the sheet. On iOS 16.4 or later this uses SwiftUI background
interaction; on Android the sheet is presented as a native Compose overlay rather
than a modal dialog.

Create one `ComponentRef<BottomSheet>` for each sheet. Call `present()` and
`dismiss()` from any action context, including buttons, lifecycle actions, and
custom component methods. These calls return
`Result<Void, ComponentRefError<Void>>`; a call made while the sheet is not
attached returns `notAttached`. A native drag or Back dismissal does not require
an extra state update.

To stack a sub-sheet above an open sheet, declare the second `BottomSheet`
inside the first sheet's child content and give it its own reference. Calling
`present()` on the child keeps the parent open underneath. Calling `dismiss()`
on the child reveals the same parent sheet and preserves its state. This nested declaration uses SwiftUI's
native sheet presenter on iOS and a second Material 3 modal sheet on Android.

```nx
let taskSheetRef = ComponentRef<BottomSheet>()
let taskActionsSheetRef = ComponentRef<BottomSheet>()

BottomSheet(ref: taskSheetRef, detents: [0.5, 1.0]) {
    Column(gap: 12, padding: 16) {
        Text("Task details")
        Button("More actions") { taskActionsSheetRef.present() }
        BottomSheet(ref: taskActionsSheetRef, detents: [0.5]) {
            Column(gap: 12, padding: 16) {
                Text("Task actions")
                Button("Return to task") { taskActionsSheetRef.dismiss() }
            }
        }
    }
}
```

For an edit or details sheet, compose a header from ordinary Nexa layout and
buttons. A Save action can update state while leaving the sheet open; a close
button calls `dismiss()` so the platform dismissal animation runs.

```nx
screen DeliveryAddressEditor {
    let editorSheetRef = ComponentRef<BottomSheet>()
    state addressSaved: Bool = false

    body {
        Column(gap: 12, padding: 16) {
            Button("Edit delivery address") {
                editorSheetRef.present()
            }
            BottomSheet(ref: editorSheetRef, detents: [0.5, 1.0]) {
                Column(gap: 12, padding: 20, alignment: Start) {
                    Row(gap: 12) {
                        Text("Edit delivery address", fontSize: 20, fontWeight: Semibold)
                        Spacer()
                        Button("Save", icon: Icons.system.save, style: Borderless) {
                            addressSaved = true
                        }
                        Button("Close", icon: Icons.system.close, style: Plain) {
                            editorSheetRef.dismiss()
                        }
                    }
                    Text(addressSaved ? "Address saved" : "Unsaved changes")
                }
            }
        }
    }
}
```

Detents are fractions of the available height on both platforms. Custom values
use the same sheet surface, drag indicator, dismissal, and keyboard handling as
the default half and full heights.

`backgroundColor` colors the sheet surface; `scrimColor` colors the modal layer
behind it. Leave `backgroundColor` omitted to keep the native sheet surface.
`allowsBackgroundInteraction: true` removes the modal barrier completely so
underlying controls remain tappable without dismissing the sheet. Set
`shouldDismissOnBackPress: false` to keep Android Back from dismissing it. Android
applies custom scrim colors in modal mode. SwiftUI owns its native modal scrim
and has no public custom tint; use `allowsBackgroundInteraction` to remove its
dimming and allow taps through.

```nx
screen TaskEditor {
    let editorSheetRef = ComponentRef<BottomSheet>()
    state editorSurface: String = "#F1F5F9"
    state note: String = ""
    state didDismissEditor: Bool = false

    body {
        Column(gap: 12, padding: 16) {
            Button("Edit task") {
                editorSheetRef.present()
            }
            BottomSheet(
                ref: editorSheetRef,
                detents: [0.3, 0.55, 0.9],
                initialDetent: 0.55,
                showDragIndicator: true,
                allowsDismissal: true,
                backgroundColor: editorSurface
            ) {
                Column(gap: 12, padding: 20) {
                    Text("Edit task", fontSize: 20, fontWeight: Semibold)
                    Text("Update the task details and add an optional note.")
                    TextInput(value: note, placeholder: "Note", accessibilityLabel: "Task note")
                    Button("Done") {
                        editorSheetRef.dismiss()
                    }
                }
            }.onDismiss {
                didDismissEditor = true
            }
            Text(didDismissEditor ? "Editor dismissed" : "Editor is ready")
        }
    }
}
```

## Complete component reference

The compiler schema is the source of truth. The [syntax audit](syntax-audit.md) enumerates every current component and its accepted argument names, required values, child blocks, and event modifiers. Read it alongside the [language guide](language-guide.md); do not infer `.nx` syntax from SwiftUI or Compose APIs.

### Image

`Image` displays one asset, HTTPS URL, or local file. URL and file images render
blank while loading and after a failed request by default on both platforms.
Pass `showLoadingIndicator: true` to opt into a small native loading indicator.
An explicit URL `placeholder` is shown while loading and after failure; it takes
precedence over the loading indicator.

| Parameter | Type | Required/default | Behavior |
|---|---|---|---|
| `asset` | `String` | Exactly one of `asset`, `url`, or `file` | Bundled image filename with extension (`png`, `jpg`, `jpeg`, `webp`, or `gif`) in `assets/images/`. |
| `url` | `String` or `Signal<String>` | Exactly one of `asset`, `url`, or `file` | Absolute HTTPS image URL (including animated `.gif`). |
| `file` | `String` or `Signal<String>` | Exactly one of `asset`, `url`, or `file` | Local `file://` URL (including animated `.gif`). |
| `description` | `String` | `""` | Accessible image description. |
| `fit` | `Fit` or `Fill` | `Fit` | Preserve the full image or crop it to fill. |
| `placeholder` | `String` | Omitted | URL-only bundled image filename with extension (e.g. `"product_image.png"`) shown during loading and on failure. |
| `showLoadingIndicator` | `Bool` | `false` | URL/file-only; shows a small native indicator while loading when no placeholder is supplied. |
| `autoReplay` | `Bool` | `true` | Controls whether animated GIFs loop continuously (`true`) or play once and stop on the last frame (`false`). |
| `width`, `height`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight` | `Dimension` | Omitted | Uniform layout sizing (numbers, `Fill`, fractions, or theme tokens). |
| `background`, `cornerRadius`, `cornerRadiusBottom`, `borderColor`, `borderWidth`, `clip`, `opacity`, `scale`, `scaleY`, `rotation`, `offsetY`, `shadow`, `blur`, `zIndex`, `animation` | `ViewStyle` | Omitted | Uniform surface, rounded clipping (`cornerRadius` auto-clips `Image`), and visual effects. |
| `.sharedElement(id:)` | `String` | Omitted | Joins the image to a matching shared-element transition. |

```nx
Image(
    url: "https://cdn.example.com/products/summer-jacket.png",
    description: "Navy summer jacket",
    placeholder: "product_image.png",
    maxHeight: 260
)
```

### Marquee container animation

`Row(animation: Marquee(...))` scrolls overflowing display content horizontally; `Column(animation: Marquee(...))` scrolls it vertically. Both use the same typed preset and native implementation in AOT and DevRuntime. Add `edgeFade: 16` inside `Marquee(...)` for transparent fades at the viewport ends; the default is `0`. See [Marquee container motion](animations.md#marquee-container-motion) for all parameters, viewport behavior, lifecycle, accessibility, and restrictions.

### Text

`Text` renders with SwiftUI on iOS and Compose Material 3 `Text` on Android. `fontStyle` selects a semantic role: with its standard size, SwiftUI uses the matching native text style and Dynamic Type, while Compose uses Nexa's shared role size and weight in scalable `sp` units. Declare `fontStyle` theme tokens to configure a role's size, weight, and font family across the app. Omitted properties keep that role's standard metric. A role family overrides `fontFamily Default`; a component's explicit `fontFamily`, `fontSize`, or `fontWeight` overrides the matching theme value. A custom theme size follows explicit `fontSize` behavior: the iOS system font uses a fixed point size, and Compose uses scalable `sp`; a configured custom font family on iOS remains scaled relative to the semantic role.

```nx
app TaskTypography {
    theme {
        fontStyle Headline(size: 21, weight: Bold, family: "Inter")
        fontStyle Caption(size: 13)
    }
    body {
        Text("Renew team insurance", fontStyle: Headline)
        Text("Due tomorrow · 09:00", fontStyle: Caption)
        Text("Compact note", fontStyle: Caption, fontSize: 11)
    }
}
```

The supported theme roles are `LargeTitle`, `Title`, `Title2`, `Title3`, `Headline`, `Subheadline`, `Body`, `Callout`, `Footnote`, `Caption`, and `Caption2`. `size` is a non-negative numeric value in logical text units (points on iOS and `sp` on Android); `weight` is `Normal`, `Medium`, `Semibold`, or `Bold`; `family` is a static font family name discovered or configured from `assets/fonts/`. A font style token must specify at least one of these options. Text with that `fontStyle` uses the role's family automatically.

| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `value` | `String` expression | Required | Text content. Newlines are preserved on both targets. |
| `comment` | `String` | None | Translator context for localized text. |
| `color` | Color expression | Platform text color | Sets the text foreground color. |
| `alignment` | `Leading`, `Center`, `Trailing` | Inherited column text alignment | Aligns lines within the text's measured width. |
| `fontSize` | Dimension | Platform body size | Uses points on iOS and `sp` on Android. Overrides the semantic style's size. |
| `fontStyle` | `LargeTitle`, `Title`, `Title2`, `Title3`, `Headline`, `Subheadline`, `Body`, `Callout`, `Footnote`, `Caption`, `Caption2` | None | Applies the matching semantic role and its theme size, weight, or font-family override. |
| `fontDesign` | `Default`, `Serif`, `Rounded`, `Monospaced` | Platform default design | Selects the system font design. Ignored when `fontFamily` is supplied. |
| `fontFamily` | Font-family `String` or `Theme` font-family token | Role-specific theme family, then `Theme.Default`, then platform default | Explicitly selects a discovered or configured family from `assets/fonts/`. Nexa matches the requested `fontWeight` to the closest packaged face on both platforms. |
| `fontWeight` | `Normal`, `Medium`, `Semibold`, `Bold` | Semantic style weight, otherwise `Normal` | Explicit weight overrides the weight associated with `fontStyle`. |
| `padding` | Dimension | None | Adds equal padding around the text. |
| `opacity` | `Float` from `0` to `1` | `1` | Applies alpha to the rendered text. |
| `scale` | `Float64` expression | `1` | Scales the text view uniformly; a state expression can be changed inside `withAnimation` for native transform animation. |
| `rotation` | `Float` degrees | `0` | Rotates the text view. |
| `shadow` | `Shadow(radius, x, y, color)` | None | Draws a shadow behind glyphs using the blur radius and offsets. |
| `blur` | Dimension | None | Blurs the rendered text. |
| `clip` | `Rounded(radius)` | None | Clips the text view to a rounded rectangle. |
| `zIndex` | `Int32` | `0` | Controls drawing order relative to overlapping siblings. |
| `lineLimit` | Positive integer | Unlimited | Limits visible lines and truncates overflow with an ellipsis. |
| `lineHeight` | Dimension | Native line height | Sets the total line box height. |
| `letterSpacing` | Signed dimension | `0` | Adds or removes tracking between characters; negative values bring glyphs closer together. |
| `strikethrough` | `Bool` | `false` | Draws a line through the text. |
| `italic` | `Bool` | `false` | Uses the italic font face. |
| `underline` | `Bool` | `false` | Underlines the text. |
| `selectable` | `Bool` | `false` | Enables native text selection and copy actions. |
| `accessibilityLabel` | `String` | Text value | Overrides the accessibility label. |
| `accessibilityHint` | `String` | None | Supplies an accessibility hint. |
| `accessibilityValue` | `String` | None | Supplies an accessibility value. |
| `accessibilityRole` | Accessibility role | Text role | Overrides the accessibility role. |

Put `.ttf` or `.otf` files directly in `assets/fonts/`. Nexa reads each file's family, style weight, PostScript name, and Android resource name during project generation, so ordinary text refers to the family: `fontFamily: "Inter", fontWeight: Semibold`. Add faces with any filenames; their font metadata drives the family and weight selection. Each requested weight uses the exact packaged face when available and a deterministic closest-weight fallback otherwise. Both AOT backends emit the selected iOS PostScript name or Android `R.font` resource at build time.

Use `assets.fonts` in `nexa.config.nx` when a font family needs a source-level alias or explicit weight mapping. Paths are relative to the project root and must point to files directly inside `assets/fonts/`.

```nexa
config {
    assets {
        fonts {
            "Brand Display" {
                normal: "assets/fonts/brand-regular.otf",
                semibold: "assets/fonts/brand-demi.otf"
            }
        }
    }
}
```

Then use the alias in text or a theme token: `Text("Weekly report", fontFamily: "Brand Display", fontWeight: Semibold)`. The optional config mapping is useful when the embedded metadata does not use the family name you want in `.nx` or when a face should be explicitly assigned to a shared weight.

All numeric dimensions use the app's shared logical units: points on iOS and `dp`/`sp` on Android as appropriate. `fontDesign` (`Default`, `Serif`, `Rounded`, or `Monospaced`) selects the system font family while keeping the design choice aligned across targets.

Use `italic`, `underline`, and `strikethrough` for inline emphasis. They are independent Boolean parameters and can be combined; the same combinations work in app text and widgets on iOS and Android.

```nx
app TaskTypographyPreview {
    theme {
        fontStyle Headline(size: 19, weight: Semibold, family: "Inter")
        fontStyle Caption(size: 12, weight: Medium)
    }
    body {
        Column(gap: 3) {
            Text("Renew team insurance", fontStyle: Subheadline)
            Text("Tomorrow · 09:00", fontStyle: Caption, color: "#8E8E93")
        }
    }
}
```

### TextReveal

`TextReveal` is the reusable timed-text counterpart to `Text`. It measures the same wrapped text used for drawing, divides timed segments across visual lines, and reveals the active segment with native line clipping. AOT and DevRuntime call the same Compose and TextKit primitives. `segments` is a statically typed array of any app-declared struct that contains the timing fields below; no plugin or Nexa-specific lyric model is required.

```nx
struct TranscriptCue {
    text: String,
    startTimeSeconds: Float64,
    endTimeSeconds: Float64,
    hasTrailingSpace: Bool?,
}

app AudioTranscript {
    state cues: Array<TranscriptCue> = [
        TranscriptCue(text: "Turn", startTimeSeconds: 4.2, endTimeSeconds: 4.5, hasTrailingSpace: true),
        TranscriptCue(text: "left", startTimeSeconds: 4.6, endTimeSeconds: 5.0, hasTrailingSpace: false),
    ]
    state position: Float64 = 4.2
    state isActive: Bool = true
    state isPlaying: Bool = false
    state revealEnabled: Bool = true
    state seekRevision: Int32 = 0

    body {
        TextReveal(
            "Turn left after the bridge",
            segments: cues,
            position: position,
            isActive: isActive,
            isPlaying: isPlaying,
            revealEnabled: revealEnabled,
            seekRevision: seekRevision,
            fontSize: 20,
            fontWeight: Semibold,
            color: "#FFFFFF",
            lineHeight: 27,
        )
    }
}
```

| Parameter | Type | Required/default | Behavior |
|---|---|---|---|
| First positional text | `String` expression | Required | Complete text shown by the component. It should contain the same words and spaces as `segments` in the same order. |
| `segments` | `Array<Struct>` | Required | Each element must provide `text: String`, `startTimeSeconds: Float64`, and `endTimeSeconds: Float64`. Optional `hasTrailingSpace: Bool?` defaults to `true`; it contributes one text unit when Nexa assigns segments to wrapped lines. |
| `position` | `Float64` | Required | Current playback or timeline position in seconds. |
| `isActive` | `Bool` | Required | Whether this row is selected for highlighting. When false, only the dimmed base text is drawn. |
| `isPlaying` | `Bool` | Required | Whether playback is advancing. When false, the reveal follows `position` immediately without a smoothing clock. |
| `revealEnabled` | `Bool` | Required | Whether to reveal progressively by word. When false on an active row, the entire text is highlighted. |
| `seekRevision` | Integer | Required | Increment after an explicit seek. Nexa snaps to the earlier of `position` and the first segment start time. |
| `revealOpacity` | `Float64` literal from `0` to `1` | `0.38` | Opacity of the dim base text. The reveal overlay uses `color` at full opacity. |
| `leadTime` | Non-negative numeric literal in seconds | `0.3` | Initial lead after a row becomes active during playback. |
| `targetOffset` | Non-negative numeric literal in seconds | `0.56` | Position offset targeted when smoothing each playback sample. |
| `smoothingDuration` | Non-negative numeric literal in seconds | `0.25` | Linear native animation duration used to settle to a playback sample. |
| `comment` | `String` | None | Translator context for static text, following `Text` localization rules. |
| `color` | Color expression | Platform text color | Foreground color for the revealed text. |
| `alignment` | `Leading`, `Center`, `Trailing` | Inherited column text alignment | Aligns each wrapped line. Leading and trailing follow layout direction. |
| `fontSize` | Dimension | Platform body size | Uses points on iOS and `sp` on Android. |
| `fontStyle` | Semantic text style | None | Uses the same semantic style names and default weights as `Text`. |
| `fontDesign` | `Default`, `Serif`, `Rounded`, `Monospaced` | Platform default | Selects the system font design when no registered `fontFamily` is supplied. |
| `fontFamily` | Font-family or theme font-family token | Theme default or platform default | Uses the closest packaged face from the discovered or configured font family. |
| `fontWeight` | `Normal`, `Medium`, `Semibold`, `Bold` | Semantic style weight, otherwise `Normal` | Selects the requested native font weight. |
| `padding` | Dimension | None | Adds equal padding around the measured text. |
| `opacity` | `Float` from `0` to `1` | `1` | Applies alpha to both base text and reveal overlay. |
| `scale` | `Float64` expression | `1` | Scales the complete text component. |
| `scaleY` | `Float64` expression | `scale` | Overrides vertical scale independently. |
| `rotation` | `Float` degrees | `0` | Rotates the complete text component. |
| `shadow` | `Shadow(radius, x, y, color)` | None | Draws the same glyph shadow in both text layers. |
| `blur` | Dimension | None | Blurs the complete text component. |
| `clip` | `Rounded(radius)` | None | Clips the component to a rounded rectangle. |
| `zIndex` | `Int32` | `0` | Controls drawing order among overlapping siblings. |
| `lineLimit` | Positive integer | Unlimited | Limits visible lines and truncates overflow with an ellipsis. |
| `lineHeight` | Dimension | Native line height | Sets the total line box height. |
| `letterSpacing` | Signed dimension | `0` | Adds or removes tracking between glyphs. |
| `strikethrough` | `Bool` | `false` | Draws a line through both text layers. |
| `italic` | `Bool` | `false` | Uses the italic face where available. |
| `underline` | `Bool` | `false` | Underlines both text layers. |

Set `hasTrailingSpace` to `false` for a segment that has no following space, usually the last word or a word followed directly by punctuation. It helps Nexa map timed segments onto wrapped lines; it does not insert or remove characters from `value`.

The three state parameters have separate jobs:

| State | `isActive` | `isPlaying` | `revealEnabled` | Result |
|---|---:|---:|---:|---|
| Inactive row | `false` | Any | Any | Dim text only; no reveal clock. |
| Playing reveal | `true` | `true` | `true` | Progressive reveal follows playback with smoothing. |
| Paused reveal | `true` | `false` | `true` | Progressive reveal uses the exact `position`; no clock. |
| Fully highlighted | `true` | Any | `false` | Entire text is highlighted. |

The component measures line wrapping with the selected font and width, then caches line and segment timing ranges. Android reads the `TextLayoutResult`; iOS lays out with TextKit and rebuilds its line map only when text, segment timing, or layout changes. A native frame clock runs only for an active, enabled row while playing and settling. The clock stops after smoothing completes, on pause, when the row leaves the screen, or when timed reveal is disabled. RTL rows reveal from the logical leading edge.

### ContentUnavailable

`ContentUnavailable` presents an empty or unavailable state using the platform's native visual treatment: SwiftUI `ContentUnavailableView` on iOS and a centered Material 3 empty state on Android. The supporting description is optional; omitting it removes the detail text and its spacing. Optional color parameters customize each visual part independently; omitted colors keep the native platform defaults.

| Parameter | Type | Required/default | Behavior |
|---|---|---|---|
| `title` | `String` expression | Required | Main empty-state heading. |
| `icon` | system name `String` or `Icon(...)` value | Required | Icon displayed with the empty-state title; custom names are resolved in the selected set. |
| `description` | `String` expression | Omitted | Optional supporting copy below the title. |
| `titleColor` | Color expression (`String`) | Native default | Optional title color. Accepts a hex color, theme color, or dynamic string expression. |
| `descriptionColor` | Color expression (`String`) | Native default | Optional supporting description color. |
| `iconTint` | Color expression (`String`) | Native default | Optional icon tint. |
| `background` | Color expression (`String`) | Transparent/native default | Optional color behind the whole empty state. |
| `comment` | `String` | None | Translator context applied to the title and description. |
| `accessibilityLabel` | `String` | Native default | Overrides the component's accessibility label. |
| `accessibilityHint` | `String` | None | Adds an accessibility hint. |
| `accessibilityValue` | `String` | None | Adds an accessibility value. |
| `accessibilityRole` | Accessibility role | Native default | Overrides the accessibility role. |

```nx
ContentUnavailable(title: "No reminders", icon: Icons.system.calendar)
ContentUnavailable(
    title: "No saved tasks",
    icon: Icons.system.inbox,
    description: "Saved tasks will appear here.",
    titleColor: "#111111",
    descriptionColor: "#666666",
    iconTint: "#007AFF",
    background: "#F2F2F7"
)
```

### Selection and date controls

For shared springs, timed easing, and animated conditional content, see the
[animation guide](animations.md). iOS uses one native `UISegmentedControl` for
both default and customized cases, so selection, accessibility, and native
interaction share one implementation. Omitted style parameters retain the
system appearance, including iOS 26 glass. Explicit `tint`, `background`, and
text-color parameters map to UIKit's native selected-segment, control-background, and
title-attribute properties. UIKit keeps the native selected capsule and applies its
iOS 26 track material when drawing a custom background, so the displayed track may
blend with the system material. Selection, touch input, and accessibility remain in
the same native control.
Android uses Nexa's existing custom Compose renderer with Material 3 colors and
motion for both default and styled controls. A selected-pill `tint`, track
background, label colors or typography, size, radius, and borders use Nexa's
native control styling APIs on iOS. Android keeps its existing Material 3
implementation.

`SegmentedControl(items:, selected:, animation:)` binds a string selection to
equal-width choices. `animation` is optional: when omitted, iOS keeps its native
segmented-control motion and Android uses the Material 3 segmented button's native
selection feedback. Pass a shared `Spring`, `Tween`, or easing preset to customize
the animated indicator on both platforms. Android uses Compose Animation Core with
Material 3 Expressive spring tokens (`dampingRatio = 0.8`, `stiffness = 380`) so the
custom animated renderer remains available to API 23 apps. Tweens accept a start
delay and custom cubic Bézier curve; the indicator uses Compose's native spring or
finite animation spec, without a per-frame interpreter.

<!-- nexadoc:begin SEGMENTED_CONTROL_PARAMETERS -->
| Parameter | Type | Default | Behavior |
|---|---|---|---|
| `items` | `Array<String>` | Required | Labels and values for the equal-width choices |
| `selected` | mutable `String` state | Required | Current choice; updated when a segment is tapped |
| `animation` | `Spring`, `Tween`, or easing preset | Platform default | Selection movement timing |
| `accessibilityLabel` | `String` | Automatic | Optional VoiceOver/TalkBack control name |
| `comment` | `String` | `null` | Translator note for literal choice labels |
| `tint` | color string or `String` state | Platform default | Fill color of the selected segment |
| `background` | color string or `String` state | Platform default | Segment track fill color |
| `selectedTextColor` | color string or `String` state | Platform default | Label color for the selected segment |
| `textColor` | color string or `String` state | Platform default | Label color for unselected segments |
| `fontSize` | non-negative `Sp` number | Platform typography | Label text size; uses the platform unit (points on iOS, sp on Android) |
| `fontWeight` | `Normal`, `Medium`, `Semibold`, or `Bold` | Platform typography | Label text weight |
| `height` | non-negative `Dp` number | 32 dp when custom styling is used | Track height; touch area remains at least 48 dp |
| `cornerRadius` | non-negative `Dp` number | Half the track height (pill) | Track and selected-segment corner radius |
| `borderColor` | color string or `String` state | No border | Track outline color |
| `borderWidth` | non-negative `Dp` number | 1 dp with `borderColor`; otherwise 0 dp | Track outline width; uses the platform outline color when no color is supplied |
<!-- nexadoc:end SEGMENTED_CONTROL_PARAMETERS -->

`comment` annotates string literals supplied directly in `items`. When choices
come from a state or another dynamic array, localize each source string where
it is declared with `Locale.localized(...)`; a component-level note cannot
infer the contents of a dynamic array.

```nx
SegmentedControl(
    items: ranges,
    selected: selectedRange,
    animation: Spring(response: 0.35, damping: 0.82),
    tint: "#FFFFFF",
    background: "#E9EAF0",
    selectedTextColor: "#17171A",
    textColor: "#68686F",
    height: 36,
    cornerRadius: 18,
    borderColor: "#D2D3DA",
    borderWidth: 1
)
```

Use a custom timed curve when a design calls for specific motion:

```nx
SegmentedControl(
    items: ranges,
    selected: selectedRange,
    animation: Tween(
        duration: 0.32,
        delay: 0.04,
        easing: CubicBezier(x1: 0.2, y1: 0.0, x2: 0.2, y2: 1.0)
    )
)
```

An empty `items` array renders no control and reserves no layout height. A single
item renders as one selectable segment. If `selected` is not present in
`items`, no segment is highlighted; the control keeps the supplied value until
the user chooses an item.

`Picker` binds a `String` state to native selection UI on both platforms. Use
`icon` for an icon-only picker and pass `tint` when its selected icon should
reflect the current value, such as a task priority. Android presents an
anchored Material 3 Expressive menu; iOS uses a native menu.
The icon-only trigger centers its icon in a minimum 48-point or 48dp target.
When a text label is present, it stays visible while the menu is open and uses
the platform's primary text color. `tint` colors the selected value and picker
control independently.

`itemIcons` optionally supplies system names, custom `Icon(...)` values, or a
mix of both. Entries map by index to `items`; an option without a matching
entry has no leading icon. The compiler resolves the set and glyph before code
generation, so custom names never fall back to a system icon.

Picker labels and choices, along with SegmentedControl choices, use Nexa's
generated localization catalogs. Literal strings are extracted automatically.
When choices are stored in a state array, localize each choice where it is
declared with `Locale.localized(...)`; initialize the selected state with the
same localized value because the choice strings are also the bound values.
The `comment` parameter supplies translator context when choices are literal
strings in the component call.

`PickerDate(type: Date)`, `PickerDate(type: Time)`, and
`PickerDate(type: DateTime)` each render only the picker. Add `Text(...)`
separately when a label is needed. The shared API covers single values and date
ranges, five presentation styles, optional bounds, locale, time zone, and native
picker colors. A picker manages its own value unless a mutable `Int64` timestamp
state is bound. Timestamps and bounds use milliseconds since the Unix epoch. For
`Date` and `Range`, `minimum` and `maximum` constrain whole calendar days in the
selected `timeZone`, or the device's time zone when omitted. For `Time`, exact
bounds are intersected with the currently selected local day. For `DateTime`,
exact bounds are rounded inward to the nearest selectable minute on both
platforms.

| Argument | Type | Default | Nullable | Behavior |
|---|---|---:|:---:|---|
| `type` | `Date`, `Time`, or `DateTime` | Required | No | Chooses calendar date, time, or date plus time. |
| `timestamp` | Mutable `Int64` state, epoch milliseconds | Current date and time | Yes | Binds one selected date/time and writes changes back. Keep it unset for a component-owned value. It cannot be combined with `selection: Range`. |
| `style` | `Automatic`, `Graphical`, `Compact`, `Input`, or `Wheel` | `Graphical` | No | Chooses the picker presentation. For single values, `Automatic` follows SwiftUI's native automatic choice (compact in the standard iOS view); Android mirrors its soft filled capsule trigger and opens a Material 3 dialog. `Graphical` keeps the calendar inline. `Compact` explicitly requests SwiftUI's native compact control on iOS and a Material 3 dialog on Android, using the same filled single-value trigger. A compact range uses an outlined capsule button that opens one native calendar in an iOS sheet or an Android Material 3 dialog; both require explicit confirmation, and dismissal cancels edits. `Input` maps to SwiftUI's native compact picker on iOS because SwiftUI has no field date-picker style there; Android uses editable Material 3 date/time fields inline. For ranges, `Automatic` and `Graphical` keep one calendar inline; `Compact` and `Input` open it in a sheet/dialog. `Wheel` uses the native wheel on iOS and Material 3 input controls on Android, which has no wheel picker. |
| `selection` | `Single` or `Range` | `Single` | No | `Range` selects a date interval and requires `type: Date`; bind both endpoints with `startTimestamp` and `endTimestamp`, or leave both unbound for local selection. |
| `startTimestamp` | Mutable `Int64` state, epoch milliseconds | No bound start | Yes | Start of a selected date range. Requires `selection: Range` and `endTimestamp`. |
| `endTimestamp` | Mutable `Int64` state, epoch milliseconds | No bound end | Yes | End of a selected date range. Requires `selection: Range` and `startTimestamp`. |
| `minimum` | `Int64` expression, epoch milliseconds | No lower bound | Yes | Earliest selectable calendar day for `Date` and `Range`; for `Time` it is intersected with the selected local day; for `DateTime` it is rounded up to a selectable minute. |
| `maximum` | `Int64` expression, epoch milliseconds | No upper bound | Yes | Latest selectable calendar day for `Date` and `Range`; for `Time` it is intersected with the selected local day; for `DateTime` it is rounded down to a selectable minute. |
| `tint` | `Color` | Platform native accent | Yes | Colors the selected date/time and picker accent. |
| `textColor` | `Color` | Platform native text color | Yes | Colors calendar, date-entry, and time-entry text. The native iOS compact control keeps its system text color. |
| `backgroundColor` | `Color` | Transparent | Yes | Colors the picker container behind the native control. |
| `pickerBackgroundColor` | `Color` | Platform native picker surface | Yes | Colors the native calendar or time-control surface, including the Android compact dialog. |
| `borderColor` | `Color` | No border | Yes | Draws a border around the picker container when `borderWidth` is greater than zero. |
| `borderWidth` | `Float` (dp/pt) | `0` | Yes | Border thickness. A positive value is required for the border to render. |
| `cornerRadius` | `Float` (dp/pt) | `0` | Yes | Rounds the picker container and its custom surfaces. |
| `locale` | `String` (BCP 47) | Device locale | Yes | Sets date order, date/time formatting, localized picker text, calendar conventions, and first weekday where supported. Examples: `"en-GB"`, `"fr-FR"`. |
| `timeZone` | `String` (IANA identifier) | Device time zone | Yes | Sets the civil time zone used to display timestamps, edit date/time fields, and interpret calendar-day bounds. Examples: `"Europe/Paris"`, `"America/Los_Angeles"`. |
| `is24Hour` | `Bool` | Locale/device preference | Yes | Overrides the hour cycle for `Time` and `DateTime`. If omitted, an explicit `locale` supplies its 12/24-hour cycle; without an explicit locale, the device's clock preference is used. |
| `enabled` | `Bool` | `true` | Yes | Disables interaction while keeping the picker visible. |
| `accessibilityLabel` | `String` | Type-based native label | Yes | Names the picker for assistive technology. Range pickers expose start and end controls using this label; compact range buttons also announce the formatted interval as their value. |

PickerDate does not add a separate label. Single-date and time selection use
SwiftUI `DatePicker` on iOS and Material 3 `DatePicker`,
`TimePicker`, or editable time fields on Android. The default presentation is
inline. For a single value, SwiftUI's native `Automatic` style chooses its
compact control in the standard app layout, and Android mirrors its soft filled
capsule trigger and opens a Material 3 dialog. `Compact` explicitly requests
the same presentation. For ranges, SwiftUI's native one-month `MultiDatePicker`
appears inline for `Automatic` and `Graphical`; `Compact` and `Input` open it in
a native sheet. Android uses a Material 3-styled, single-month range calendar
inline or in a compact dialog, matching iOS's one-month view while keeping
Android's native typography, colors, and touch behavior. Both range dialogs
keep selections as drafts until the user confirms; Cancel, Back, and outside
dismissal discard them. The Android dialog sizes its calendar to the available
screen width and reserves room for its actions, keeping all seven columns and
the confirmation controls reachable. `Input` maps to the closest native input
presentation, and Android maps `Wheel` to Material 3 input because Compose
Material 3 has no wheel picker.

A range without bound endpoint states keeps its selection locally. Date ranges
represent calendar days. `locale` controls date order and localized text while
`timeZone` controls how epoch timestamps map to displayed dates and times. See
the [SwiftUI DatePicker reference](https://developer.apple.com/documentation/swiftui/datepicker)
and the [Compose Material 3 date picker guide](https://developer.android.com/develop/ui/compose/components/datepickers)
for native control behavior. AndroidX's
[Material 3 DatePicker source](https://github.com/androidx/androidx/blob/androidx-main/compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/DatePicker.kt)
defines the dialog and calendar's native sizing and selection layout.

All color parameters accept ordinary `String` expressions, including state, so
an app can change the picker appearance while it is on screen. Both locale and
time-zone values accept ordinary `String` expressions as well, so an app can
switch regional settings while the picker is visible. Invalid locale or
time-zone identifiers fall back to the device setting. Compact iOS presentation
is owned by SwiftUI; Android's compact dialogs provide explicit actions and
discard unconfirmed edits when dismissed.
`is24Hour` accepts a Boolean expression, including state, so a time picker can
switch between 12-hour and 24-hour display without changing the locale.

```nx
app PriorityControl {
    state priorities: Array<String> = [
        Locale.localized("None"),
        Locale.localized("High"),
        Locale.localized("Normal"),
        Locale.localized("Low")
    ]
    state priority: String = Locale.localized("Normal")
    state priorityTint: String = "#FFCC00"
    state dueAt: Int64 = 1791446400000
    state rangeStart: Int64 = 1791244800000
    state rangeEnd: Int64 = 1791590400000
    state pickerLocale: String = "fr-FR"
    state pickerTimeZone: String = "America/Los_Angeles"

    body {
        Column(gap: 12, padding: 16) {
            Picker(items: priorities, selected: priority, icon: Icons.system.flag_filled, tint: priorityTint)
            Picker(items: priorities, selected: priority, itemIcons: [Icons.system.calendar, Icons.system.flag_filled, Icons.system.edit, Icons.system.flag])
            PickerDate(type: Date)
            PickerDate(type: Time)
            PickerDate(timestamp: dueAt, type: DateTime, style: Compact)
            PickerDate(timestamp: dueAt, type: DateTime, locale: pickerLocale, timeZone: pickerTimeZone)
            PickerDate(timestamp: dueAt, type: Date, style: Graphical, minimum: 1788134400000, maximum: 1796083200000, pickerBackgroundColor: "#EFF6FF")
            PickerDate(timestamp: dueAt, type: Date, style: Input, locale: "fr-FR")
            PickerDate(type: Date, selection: Range, startTimestamp: rangeStart, endTimestamp: rangeEnd, tint: "#6750A4", pickerBackgroundColor: "#F5F3FF")
            PickerDate(timestamp: dueAt, type: Time, tint: "#6750A4", textColor: "#1D4ED8", backgroundColor: "#E8EDF5")
        }
    }
}
```

# Layout

Arrange, size, inset, and draw content.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `Canvas`

Draws ordered vector primitives with the native SwiftUI or Compose canvas

Syntax: `Canvas(width, height, coordinateWidth:, coordinateHeight:, background:) { ... }`

Required options: `width`, `height`.

Optional options: `coordinateWidth`, `coordinateHeight`, `background`.

Children: node block.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `width` | `Dimension` | Required | Native surface width in points on iOS and dp on Android. |
| `height` | `Dimension` | Required | Native surface height in points on iOS and dp on Android. |
| `coordinateWidth` | `Float64` | Omitted | Logical drawing width; set together with `coordinateHeight` to scale the drawing to the surface. |
| `coordinateHeight` | `Float64` | Omitted | Logical drawing height; set together with `coordinateWidth`; each axis scales independently. |
| `background` | `Color` | Transparent | Optional surface background; dynamic expressions use a `String` hex color. |
| `padding` | `Number` or `Insets` | 0 on every edge | Insets the canvas content. |
| `margin` | `Number` or `Insets` | 0 on every edge | Adds space outside the canvas surface. |
| `accessibilityLabel` | `String` | Omitted | Accessible name; required when any other accessibility option is set. Literal labels must not be empty. |
| `accessibilityHint` | `String` | Omitted | Optional localized accessibility hint. |
| `accessibilityValue` | `String` | Omitted | Optional localized value announced by assistive technology. |
| `accessibilityRole` | `None`, `Button`, `Link`, `Header`, or `Image` | `None` | Optional accessibility role override. |

### `CanvasImage`

Draws a bundled image or sprite sub-rectangle inside Canvas

Syntax: `CanvasImage(asset, x, y, width, height, srcX:, srcY:, srcWidth:, srcHeight:, opacity:)`

Required options: `asset`, `x`, `y`, `width`, `height`.

Optional options: `srcX`, `srcY`, `srcWidth`, `srcHeight`, `opacity`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `asset` | `String` literal | Required | Bundled image asset filename (supports optional sprite sub-rectangle). |
| `x` | `Float64` | Required | Horizontal destination origin; negative values are allowed. |
| `y` | `Float64` | Required | Vertical destination origin; negative values are allowed. |
| `width` | `Float64` | Required | Destination width in Canvas units, clamped to zero or greater. |
| `height` | `Float64` | Required | Destination height in Canvas units, clamped to zero or greater. |
| `srcX` | `Float64` | Omitted | Optional sprite crop origin X in image pixels; requires `srcY`, `srcWidth`, and `srcHeight`. |
| `srcY` | `Float64` | Omitted | Optional sprite crop origin Y in image pixels; requires `srcX`, `srcWidth`, and `srcHeight`. |
| `srcWidth` | `Float64` | Omitted | Optional sprite crop width in image pixels; requires `srcX`, `srcY`, and `srcHeight`. |
| `srcHeight` | `Float64` | Omitted | Optional sprite crop height in image pixels; requires `srcX`, `srcY`, and `srcWidth`. |
| `opacity` | `Float64` | `1.0` | Image opacity multiplier (`0.0` through `1.0`). |

### `CanvasText`

Draws positioned text inside Canvas

Syntax: `CanvasText(text, x, y, color, fontSize:, bold:, centered:)`

Required options: `text`, `x`, `y`, `color`.

Optional options: `fontSize`, `bold`, `centered`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `text` | `String` | Required | Text string rendered at the target Canvas coordinates. |
| `x` | `Float64` | Required | Horizontal anchor coordinate; negative values are allowed. |
| `y` | `Float64` | Required | Vertical anchor coordinate; negative values are allowed. |
| `color` | `Color` | Required | Text color; static color or theme token, or a dynamic hex `String` expression. |
| `fontSize` | `Float64` | `12` | Font size in points/sp. |
| `bold` | `Bool` | `false` | Use a bold typeface weight when true. |
| `centered` | `Bool` | `false` | Center the glyph bounds on `(x, y)` instead of top-leading alignment. |

### `Circle`

Draws a positioned circle inside Canvas

Syntax: `Circle(centerX, centerY, radius, fill, stroke:, strokeWidth:)`

Required options: `centerX`, `centerY`, `radius`, `fill`.

Optional options: `stroke`, `strokeWidth`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `centerX` | `Float64` | Required | Horizontal center coordinate; negative values are allowed. |
| `centerY` | `Float64` | Required | Vertical center coordinate; negative values are allowed. |
| `radius` | `Float64` | Required | Circle radius, clamped to zero or greater. |
| `fill` | `Color` | Required | Interior color; static color or theme token, or a dynamic hex `String` expression. |
| `stroke` | `Color` | Omitted | Optional outline color. |
| `strokeWidth` | `Float64` | `1` with `stroke` | Outline width, clamped to zero or greater; ignored without `stroke`. |

### `ClosePath`

Closes the current Canvas path contour

Syntax: `ClosePath()` (parentheses optional)

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `—` | — | — | Closes the current contour; another `MoveTo` is required before the next segment. |

### `Column`

Vertical layout container with configurable gap, padding, margin, and native Marquee motion

Syntax: `Column(gap:, margin:, alignment:, padding:, width:, height:, minWidth:, maxWidth:, minHeight:, maxHeight:, background:, cornerRadius:, cornerRadiusBottom:, borderColor:, borderWidth:, opacity:, scale:, scaleY:, rotation:, offsetY:, shadow:, blur:, clip:, zIndex:, glass:, animation:) { ... }` (parentheses optional)

Optional options: `gap`, `margin`, `alignment`, `padding`, `width`, `height`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight`, `background`, `cornerRadius`, `cornerRadiusBottom`, `borderColor`, `borderWidth`, `opacity`, `scale`, `scaleY`, `rotation`, `offsetY`, `shadow`, `blur`, `clip`, `zIndex`, `glass`, `animation`.

Children: node block.

Modifiers:

- `.sharedContainer` (optional; no block; arguments: `id`)

### `ContentUnavailable`

Shows a native empty or unavailable content state

Syntax: `ContentUnavailable(title, icon, description:, titleColor:, descriptionColor:, iconTint:, background:, comment:)`

Required options: `title`, `icon`.

Optional options: `description`, `titleColor`, `descriptionColor`, `iconTint`, `background`, `comment`.

Children: none.

### `CubicTo`

Adds a cubic Bézier segment to the current Canvas path

Syntax: `CubicTo(control1X, control1Y, control2X, control2Y, x, y)`

Required options: `control1X`, `control1Y`, `control2X`, `control2Y`, `x`, `y`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `control1X` | `Float64` | Required | Horizontal first cubic Bézier control point. |
| `control1Y` | `Float64` | Required | Vertical first cubic Bézier control point. |
| `control2X` | `Float64` | Required | Horizontal second cubic Bézier control point. |
| `control2Y` | `Float64` | Required | Vertical second cubic Bézier control point. |
| `x` | `Float64` | Required | Horizontal curve end coordinate. |
| `y` | `Float64` | Required | Vertical curve end coordinate. |

### `Direction`

Layout direction override (LTR or RTL)

Syntax: `Direction(value)`

Required options: `value`.

Children: none.

### `Divider`

Separates content with a native divider

Syntax: `Divider(color, thickness)`

Required options: `color`, `thickness`.

Children: none.

### `Form`

Native settings form with optional background and configurable row dividers

Syntax: `Form(showDividers:, background:, hideHorizontalScrollbar:, hideVerticalScrollbar:) { ... }` (parentheses optional)

Optional options: `showDividers`, `background`, `hideHorizontalScrollbar`, `hideVerticalScrollbar`.

Children: node block.

### `KeyboardAware`

Owns keyboard avoidance, dismissal, a pinned keyboard toolbar, and keyboard transition events

Syntax: `KeyboardAware(dismiss:, behavior:, hideHorizontalScrollbar:, hideVerticalScrollbar:, focusedInputOffset:) { ... }` (parentheses optional)

Optional options: `dismiss`, `behavior`, `hideHorizontalScrollbar`, `hideVerticalScrollbar`, `focusedInputOffset`.

Children: node block.

Modifiers:

- `.onShow` (optional; event action block)
- `.onHide` (optional; event action block)

### `KeyboardToolbar`

Custom content pinned above the software keyboard inside KeyboardAware

Syntax: `KeyboardToolbar() { ... }`

Children: node block.

### `Line`

Draws a stroked line segment inside Canvas

Syntax: `Line(startX, startY, endX, endY, color, width:)`

Required options: `startX`, `startY`, `endX`, `endY`, `color`.

Optional options: `width`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `startX` | `Float64` | Required | Horizontal start coordinate; negative values are allowed. |
| `startY` | `Float64` | Required | Vertical start coordinate; negative values are allowed. |
| `endX` | `Float64` | Required | Horizontal end coordinate; negative values are allowed. |
| `endY` | `Float64` | Required | Vertical end coordinate; negative values are allowed. |
| `color` | `Color` | Required | Stroke color; static color or theme token, or a dynamic hex `String` expression. |
| `width` | `Float64` | `1` | Stroke width, clamped to zero or greater. |

### `LineTo`

Adds a straight segment to the current Canvas path

Syntax: `LineTo(x, y)`

Required options: `x`, `y`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `x` | `Float64` | Required | Horizontal end coordinate for the line segment. |
| `y` | `Float64` | Required | Vertical end coordinate for the line segment. |

### `MoveTo`

Starts a new Canvas path contour at a point

Syntax: `MoveTo(x, y)`

Required options: `x`, `y`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `x` | `Float64` | Required | Horizontal coordinate for the new contour start. |
| `y` | `Float64` | Required | Vertical coordinate for the new contour start. |

### `Path`

Draws a filled path assembled from typed line and Bézier commands inside Canvas

Syntax: `Path(fill, stroke:, strokeWidth:) { ... }`

Required options: `fill`.

Optional options: `stroke`, `strokeWidth`.

Children: node block.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `fill` | `Color` | Required | Interior color; open contours are implicitly closed for filling. |
| `stroke` | `Color` | Omitted | Optional outline color. |
| `strokeWidth` | `Float64` | `1` with `stroke` | Outline width, clamped to zero or greater; ignored without `stroke`. |

### `QuadraticTo`

Adds a quadratic Bézier segment to the current Canvas path

Syntax: `QuadraticTo(controlX, controlY, x, y)`

Required options: `controlX`, `controlY`, `x`, `y`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `controlX` | `Float64` | Required | Horizontal quadratic Bézier control point. |
| `controlY` | `Float64` | Required | Vertical quadratic Bézier control point. |
| `x` | `Float64` | Required | Horizontal end coordinate for the curve. |
| `y` | `Float64` | Required | Vertical end coordinate for the curve. |

### `Rectangle`

Draws a positioned rectangle or rounded rectangle inside Canvas

Syntax: `Rectangle(x, y, width, height, cornerRadius:, fill, stroke:, strokeWidth:)`

Required options: `x`, `y`, `width`, `height`, `fill`.

Optional options: `cornerRadius`, `stroke`, `strokeWidth`.

Children: none.

Parameter types and behavior:

| Argument | Type | Default | Behavior |
|---|---|---|---|
| `x` | `Float64` | Required | Left edge coordinate; negative values are allowed. |
| `y` | `Float64` | Required | Top edge coordinate; negative values are allowed. |
| `width` | `Float64` | Required | Rectangle width, clamped to zero or greater. |
| `height` | `Float64` | Required | Rectangle height, clamped to zero or greater. |
| `cornerRadius` | `Float64` | `0` | Rounded corner radius, clamped to zero or greater. |
| `fill` | `Color` | Required | Interior color; static color or theme token, or a dynamic hex `String` expression. |
| `stroke` | `Color` | Omitted | Optional outline color. |
| `strokeWidth` | `Float64` | `1` with `stroke` | Outline width, clamped to zero or greater; ignored without `stroke`. |

### `Row`

Horizontal layout container with configurable gap, padding, margin, and native Marquee motion

Syntax: `Row(gap:, margin:, alignment:, horizontalArrangement:, padding:, width:, height:, minWidth:, maxWidth:, minHeight:, maxHeight:, background:, cornerRadius:, cornerRadiusBottom:, borderColor:, borderWidth:, opacity:, scale:, scaleY:, rotation:, offsetY:, shadow:, blur:, clip:, zIndex:, glass:, animation:) { ... }` (parentheses optional)

Optional options: `gap`, `margin`, `alignment`, `horizontalArrangement`, `padding`, `width`, `height`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight`, `background`, `cornerRadius`, `cornerRadiusBottom`, `borderColor`, `borderWidth`, `opacity`, `scale`, `scaleY`, `rotation`, `offsetY`, `shadow`, `blur`, `clip`, `zIndex`, `glass`, `animation`.

Children: node block.

Modifiers:

- `.sharedContainer` (optional; no block; arguments: `id`)

### `ScrollView`

Explicit native scroll container for content that does not fit in its viewport

Syntax: `ScrollView(axis:, ref:, hideHorizontalScrollbar:, hideVerticalScrollbar:, margin:, padding:, width:, height:, minWidth:, maxWidth:, minHeight:, maxHeight:, background:, cornerRadius:, cornerRadiusBottom:, borderColor:, borderWidth:, opacity:, scale:, scaleY:, rotation:, offsetY:, shadow:, blur:, clip:, zIndex:, glass:, animation:) { ... }` (parentheses optional)

Optional options: `axis`, `ref`, `hideHorizontalScrollbar`, `hideVerticalScrollbar`, `margin`, `padding`, `width`, `height`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight`, `background`, `cornerRadius`, `cornerRadiusBottom`, `borderColor`, `borderWidth`, `opacity`, `scale`, `scaleY`, `rotation`, `offsetY`, `shadow`, `blur`, `clip`, `zIndex`, `glass`, `animation`.

Children: node block.

### `Section`

A titled or footnoted group with optional background and divider override

Syntax: `Section(title:, footer:, comment:, showDividers:, background:) { ... }` (parentheses optional)

Optional options: `title`, `footer`, `comment`, `showDividers`, `background`.

Children: node block.

### `Shape`

Draws a filled native shape at an explicit size and position

Syntax: `Shape(shape, width, height, fill, offsetX:, offsetY:, animation:)`

Required options: `shape`, `width`, `height`, `fill`.

Optional options: `offsetX`, `offsetY`, `animation`.

Children: none.

Modifiers:

- `.sharedElement` (optional; no block; arguments: `id`)

### `Spacer`

Expands along the parent layout axis or creates a fixed gap

Syntax: `Spacer(width:, height:)`

Optional options: `width`, `height`.

Children: none.

### `Stack`

Overlapping layout container

Syntax: `Stack(alignment:, margin:, padding:, width:, height:, minWidth:, maxWidth:, minHeight:, maxHeight:, background:, cornerRadius:, cornerRadiusBottom:, borderColor:, borderWidth:, opacity:, scale:, scaleY:, rotation:, offsetY:, shadow:, blur:, clip:, zIndex:, glass:, animation:) { ... }` (parentheses optional)

Optional options: `alignment`, `margin`, `padding`, `width`, `height`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight`, `background`, `cornerRadius`, `cornerRadiusBottom`, `borderColor`, `borderWidth`, `opacity`, `scale`, `scaleY`, `rotation`, `offsetY`, `shadow`, `blur`, `clip`, `zIndex`, `glass`, `animation`.

Children: node block.

Modifiers:

- `.sharedContainer` (optional; no block; arguments: `id`)

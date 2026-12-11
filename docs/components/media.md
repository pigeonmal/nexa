# Media

Display images, icons, and gradients.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `Icon`

Displays a system icon or a project icon from a named set

Syntax: `Icon(value, description:, size:, color:)`

Optional options: `description`, `size`, `color`.

Children: none.

Modifiers:

- `.sharedElement` (optional; no block; arguments: `id`)

### `Image`

Displays a native image from an asset, URL, or local file

Syntax: `Image(asset:, url:, file:, description:, fit:, placeholder:, showLoadingIndicator:, autoReplay:, margin:, padding:, width:, height:, minWidth:, maxWidth:, minHeight:, maxHeight:, background:, cornerRadius:, cornerRadiusBottom:, borderColor:, borderWidth:, opacity:, scale:, scaleY:, rotation:, offsetY:, shadow:, blur:, clip:, zIndex:, glass:, animation:)`

Optional options: `asset`, `url`, `file`, `description`, `fit`, `placeholder`, `showLoadingIndicator`, `autoReplay`, `margin`, `padding`, `width`, `height`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight`, `background`, `cornerRadius`, `cornerRadiusBottom`, `borderColor`, `borderWidth`, `opacity`, `scale`, `scaleY`, `rotation`, `offsetY`, `shadow`, `blur`, `clip`, `zIndex`, `glass`, `animation`.

Exactly one of: `asset`, `url`, `file`.

Children: none.

Modifiers:

- `.sharedElement` (optional; no block; arguments: `id`)

### `LinearGradient`

Draws a native linear color gradient

Syntax: `LinearGradient(startColor, endColor, direction:, height:)`

Required options: `startColor`, `endColor`.

Optional options: `direction`, `height`.

Children: none.

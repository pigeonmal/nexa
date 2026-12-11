# Typography

Render and animate text and formatted numbers.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `NumberFlow`

Formats a number and rolls each changing digit natively

Syntax: `NumberFlow(value, format:, currencyCode:, minimumFractionDigits:, maximumFractionDigits:, animation:, comment:, color:, alignment:, fontSize:, fontStyle:, fontDesign:, fontFamily:, fontWeight:, padding:, opacity:, scale:, scaleY:, rotation:, shadow:, blur:, clip:, zIndex:, lineLimit:, lineHeight:, letterSpacing:, strikethrough:, italic:, underline:, selectable:)`

Required options: `value`.

Optional options: `format`, `currencyCode`, `minimumFractionDigits`, `maximumFractionDigits`, `animation`, `comment`, `color`, `alignment`, `fontSize`, `fontStyle`, `fontDesign`, `fontFamily`, `fontWeight`, `padding`, `opacity`, `scale`, `scaleY`, `rotation`, `shadow`, `blur`, `clip`, `zIndex`, `lineLimit`, `lineHeight`, `letterSpacing`, `strikethrough`, `italic`, `underline`, `selectable`.

Children: none.

### `Text`

Displays formatted text

Syntax: `Text(value, comment:, color:, alignment:, fontSize:, fontStyle:, fontDesign:, fontFamily:, fontWeight:, padding:, opacity:, scale:, scaleY:, rotation:, shadow:, blur:, clip:, zIndex:, lineLimit:, lineHeight:, letterSpacing:, strikethrough:, italic:, underline:, selectable:)`

Optional options: `comment`, `color`, `alignment`, `fontSize`, `fontStyle`, `fontDesign`, `fontFamily`, `fontWeight`, `padding`, `opacity`, `scale`, `scaleY`, `rotation`, `shadow`, `blur`, `clip`, `zIndex`, `lineLimit`, `lineHeight`, `letterSpacing`, `strikethrough`, `italic`, `underline`, `selectable`.

Children: none.

Modifiers:

- `.sharedElement` (optional; no block; arguments: `id`)

### `TextReveal`

Reveals timed text segments using native text layout and animation

Syntax: `TextReveal(value, segments, position, isActive, isPlaying, revealEnabled, seekRevision, revealOpacity:, leadTime:, targetOffset:, smoothingDuration:, comment:, color:, alignment:, fontSize:, fontStyle:, fontDesign:, fontFamily:, fontWeight:, padding:, opacity:, scale:, scaleY:, rotation:, shadow:, blur:, clip:, zIndex:, lineLimit:, lineHeight:, letterSpacing:, strikethrough:, italic:, underline:)`

Required options: `segments`, `position`, `isActive`, `isPlaying`, `revealEnabled`, `seekRevision`.

Optional options: `revealOpacity`, `leadTime`, `targetOffset`, `smoothingDuration`, `comment`, `color`, `alignment`, `fontSize`, `fontStyle`, `fontDesign`, `fontFamily`, `fontWeight`, `padding`, `opacity`, `scale`, `scaleY`, `rotation`, `shadow`, `blur`, `clip`, `zIndex`, `lineLimit`, `lineHeight`, `letterSpacing`, `strikethrough`, `italic`, `underline`.

Children: none.

# Controls

Collect values and expose native control state.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `Button`

Interactive button with click action handler

Syntax: `Button(value, comment:, icon:, loading:, disabled:, style:, size:, shape:, tint:, glass:)` with optional trailing `{ ... }` actions

Optional options: `comment`, `icon`, `loading`, `disabled`, `style`, `size`, `shape`, `tint`, `glass`.

Children: optional action block.

### `Picker`

Selects one string option from a native menu

Syntax: `Picker(items, selected, itemIcons:, icon:, label:, tint:, comment:)`

Required options: `items`, `selected`.

Optional options: `itemIcons`, `icon`, `label`, `tint`, `comment`.

Children: none.

### `PickerDate`

Selects a date, time, date-time, or date range

Syntax: `PickerDate(type, style:, selection:, timestamp:, startTimestamp:, endTimestamp:, minimum:, maximum:, tint:, textColor:, backgroundColor:, pickerBackgroundColor:, borderColor:, borderWidth:, cornerRadius:, locale:, timeZone:, is24Hour:, enabled:, accessibilityLabel:)`

Required options: `type`.

Optional options: `style`, `selection`, `timestamp`, `startTimestamp`, `endTimestamp`, `minimum`, `maximum`, `tint`, `textColor`, `backgroundColor`, `pickerBackgroundColor`, `borderColor`, `borderWidth`, `cornerRadius`, `locale`, `timeZone`, `is24Hour`, `enabled`, `accessibilityLabel`.

Children: none.

### `ProgressBar`

Shows customizable determinate or indeterminate linear progress

Syntax: `ProgressBar(progress:, tint:, trackColor:, thickness:, cornerRadius:, androidWave:)`

Optional options: `progress`, `tint`, `trackColor`, `thickness`, `cornerRadius`, `androidWave`.

Children: none.

### `ProgressRing`

Shows customizable determinate or indeterminate circular progress

Syntax: `ProgressRing(progress:, tint:, trackColor:, size:, thickness:, androidWave:)`

Optional options: `progress`, `tint`, `trackColor`, `size`, `thickness`, `androidWave`.

Children: none.

### `SegmentedControl`

Selects one string option with customizable color and shape

Syntax: `SegmentedControl(items, selected, animation:, comment:, tint:, background:, selectedTextColor:, textColor:, fontSize:, fontWeight:, height:, cornerRadius:, borderColor:, borderWidth:)`

Required options: `items`, `selected`.

Optional options: `animation`, `comment`, `tint`, `background`, `selectedTextColor`, `textColor`, `fontSize`, `fontWeight`, `height`, `cornerRadius`, `borderColor`, `borderWidth`.

Children: none.

Parameter types and behavior:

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

### `Slider`

Adjusts a Float64 state value within a native, optionally stepped range

Syntax: `Slider(value, min, max, step:, showStepIndicators:, tint:, trackColor:, thumbColor:, trackHeight:, thumbSize:, hitSlop:)`

Required options: `value`, `min`, `max`.

Optional options: `step`, `showStepIndicators`, `tint`, `trackColor`, `thumbColor`, `trackHeight`, `thumbSize`, `hitSlop`.

Children: none.

Modifiers:

- `.onChange` (optional; event action block)
- `.onEditingChanged` (optional; event action block)

Parameter types and behavior:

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

Events:

| Modifier | Type | Default | Behavior |
|---|---|---|---|
| `.onChange` | one `Float64` binding and actions | Omitted | Runs as the bound value changes; its `Float64` parameter is commonly named `value` and tap and drag input are supported |
| `.onEditingChanged` | one `Bool` binding and actions | Omitted | Runs with `true` when native editing begins and `false` when it ends; its `Bool` parameter is commonly named `editing` |

### `Switch`

Boolean toggle with a label and optional change action

Syntax: `Switch(value, label, comment:)`

Required options: `value`, `label`.

Optional options: `comment`.

Children: none.

Modifiers:

- `.onChange` (optional; event action block)

### `TextInput`

Text input control bound to mutable state

Syntax: `TextInput(value, placeholder, comment:, keyboardType:, isSecure:, autofill:, returnKeyType:, multiline:, autocorrect:, capitalization:, focused:, ref:, maxLength:, font:, fontSize:, fontFamily:, textColor:, placeholderColor:, clearable:, minLines:, maxLines:, searchable:)` with optional trailing `{ ... }` actions

Required options: `value`, `placeholder`.

Optional options: `comment`, `keyboardType`, `isSecure`, `autofill`, `returnKeyType`, `multiline`, `autocorrect`, `capitalization`, `focused`, `ref`, `maxLength`, `font`, `fontSize`, `fontFamily`, `textColor`, `placeholderColor`, `clearable`, `minLines`, `maxLines`, `searchable`.

Children: optional action block.

Modifiers:

- `.onChange` (optional; event action block)
- `.onFocus` (optional; action block)

Parameter types and behavior:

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

Actions and events:

| Action or modifier | Type | Default | Behavior |
|---|---|---|---|
| `action block` | actions | Omitted | Runs on submit for a single-line field; defaults the return key to `Done` |
| `.onChange` | one `String` binding and actions | Omitted | Runs after user-driven edits with the new text bound to its parameter; programmatic state changes do not trigger it |
| `.onFocus` | actions | Omitted | Runs when the field gains native focus; does not require a focus state |

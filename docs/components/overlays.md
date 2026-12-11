# Overlays

Present dialogs and sheets above app content.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `BottomSheet`

Native modal sheet controlled through a typed component reference

Syntax: `BottomSheet(ref:, isPresented:, contentSized:, contentPadding:, cornerRadius:, detents:, initialDetent:, showDragIndicator:, allowsDismissal:, allowsBackgroundInteraction:, shouldDismissOnBackPress:, backgroundColor:, scrimColor:) { ... }`

Optional options: `ref`, `isPresented`, `contentSized`, `contentPadding`, `cornerRadius`, `detents`, `initialDetent`, `showDragIndicator`, `allowsDismissal`, `allowsBackgroundInteraction`, `shouldDismissOnBackPress`, `backgroundColor`, `scrimColor`.

Children: node block.

Modifiers:

- `.onDismiss` (optional; action block)

Parameter types and behavior:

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

### `ConfirmationDialog`

Native confirmation dialog bound to a boolean binding

Syntax: `ConfirmationDialog(isPresented, title, comment:) { ... }`

Required options: `isPresented`, `title`.

Optional options: `comment`.

Children: node block.

### `Dialog`

Native alert with button actions and optional single-line text input

Syntax: `Dialog(isPresented, title, message, comment:) { ... }`

Required options: `isPresented`, `title`, `message`.

Optional options: `comment`.

Children: node block.

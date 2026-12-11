# Interactivity

Handle direct user actions and gestures.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `Pressable`

Pressable region with tap, context-menu, drag, pinch, double-tap, and long-press actions

Syntax: `Pressable(disabled:, haptic:, fillMaxSize:) { ... }`

Optional options: `disabled`, `haptic`, `fillMaxSize`.

Children: node block.

Modifiers:

- `.onTap` (required; action block)
- `.onLongPress` (optional; action block; arguments: `durationMs:`)
- `.contextMenu` (optional; node block)
- `.onDoubleTap` (optional; action block)
- `.onDrag` (optional; event action block)
- `.onPinch` (optional; event action block)
- `.onPointer` (optional; event action block)

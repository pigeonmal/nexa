# Theming

Control system appearance and status-bar presentation.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `Appearance`

Selects system, light, or dark appearance for its native content

Syntax: `Appearance(mode) { ... }`

Required options: `mode`.

Children: node block.

### `StatusBar`

Status bar style, visibility, and background

Syntax: `StatusBar(style:, hidden:, background:, navigationBarBackground:)`

Optional options: `style`, `hidden`, `background`, `navigationBarBackground`.

Children: none.

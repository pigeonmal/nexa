# Lifecycle

Run typed actions at app and screen lifecycle events.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `onActive`

Lifecycle trigger executed when the app becomes active

Syntax: `onActive { ... }` actions

Children: action block.

### `onAppear`

Lifecycle trigger executed when the view appears

Syntax: `onAppear async { ... }` actions

Children: action block.

Leading flags: `async`.

### `onBackground`

Lifecycle trigger executed when the app enters the background

Syntax: `onBackground { ... }` actions

Children: action block.

### `onBlur`

Lifecycle trigger executed when a screen stops being the active route

Syntax: `onBlur { ... }` actions

Children: action block.

### `onDisappear`

Lifecycle trigger executed when the view disappears

Syntax: `onDisappear { ... }` actions

Children: action block.

### `onFocus`

Lifecycle trigger executed when a screen becomes the active route

Syntax: `onFocus { ... }` actions

Children: action block.

### `onInactive`

Lifecycle trigger executed when the app becomes inactive

Syntax: `onInactive { ... }` actions

Children: action block.

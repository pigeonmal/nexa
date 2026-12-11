# Tabs

Declare tab destinations and tab-bar actions.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `AppBottomBar`

Bottom tab bar bound to a selected-tab binding

Syntax: `AppBottomBar(selected:) { Tab(..) ... TabBar { ... }? }`

Optional options: `selected`, `tint`, `hideWhenPushed`, `reselectToRoot`, `minimizeOnScroll`.

Children: `Tab` destinations and an optional custom `TabBar` block.

### `Toolbar`

Places native actions inside NavigationTitle or a Tab

Syntax: `Toolbar(placement:) { ... }`

Optional options: `placement`.

Children: node block.

# Refresh

Expose native pull-to-refresh behavior.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `RefreshControl`

Pull-to-refresh wrapper with an onRefresh action

Syntax: `RefreshControl(isRefreshing) { ... }`

Required options: `isRefreshing`.

Children: node block.

Modifiers:

- `.onRefresh` (required; action block)

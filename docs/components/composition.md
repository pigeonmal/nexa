# Composition

Compose reusable components and conditional content.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `Content`

Renders a custom component's content slot

Syntax: `Content()`

Children: none.

### `ForEach`

Repeats native child views for every item in a typed array

Syntax: `ForEach(collection) { item, index in ... }` with one native child per array item

Children: array item and index bindings plus child body.

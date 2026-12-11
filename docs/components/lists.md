# Lists

Render data collections with native virtualization.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `FastList`

High-performance virtualized list with configurable dividers and responsive grids

Syntax: `FastList(collection | count: | sections:, axis:, ...)` with `{ bindings in ... }` rows

Optional options: `axis`, `rowHeight`, `gap`, `scrollPosition`, `scrollEnabled`, `reverseLayout`, `pageSnap`, `showDividers`, `hideHorizontalScrollbar`, `hideVerticalScrollbar`, `ref`.

Source forms: positional collection, `count`:, or `sections:`; choose exactly one. Row-key option: `key`.

Children: row bindings plus row body.

Modifiers:

- `.onEndReached` (optional; action block)
- `.onScroll` (optional; action block)
- `.onScrollBeginDrag` (optional; action block)
- `.onMove` (optional; event action block; arguments: `enabled:`)
- `.stickyHeader` (optional; node block)
- `.sectionHeader` (optional; node block)
- `.swipeActions` (optional; node block with optional bindings; arguments: `edge:`, `allowsFullSwipe:`)

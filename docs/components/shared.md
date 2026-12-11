# Shared component behavior

Rules applied across components that support them; component-specific options live on each component's single purpose page.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

## Shared layout options

`padding` insets content; `margin` adds space outside it. Both default to zero on every edge and accept a number or `Insets(top:, bottom:, leading:, trailing:, horizontal:, vertical:)`. Omitted edges are zero; negative values clamp to zero. Values use points on iOS and dp on Android. `supports_accessibility_options` in the catalog defines which component schemas accept these shared options.

## Accessibility

Pass accessibility options to a supported visual built-in, custom component, or qualified native plugin component. `accessibilityLabel` is required whenever any accessibility option is present. Labels, hints, and values are typed strings; literal labels and hints must be non-empty. `accessibilityRole` accepts `None`, `Button`, `Link`, `Header`, or `Image`.

Swift emits native accessibility modifiers. Android emits Compose semantics, including hint text and heading semantics for `Header`.

## Shared view modifiers

These modifiers wrap an existing rendered view and keep layout policy separate from its component type.

### `.safeAreaInset`

Arguments: `edge: Top | Bottom | Leading | Trailing` (required).

Places its node block at the selected safe edge with no additional gap. The node block is measured natively; a uniquely inferred compatible scroll owner receives endpoint accommodation. Without an owner, placement still works.

### `.scrollHeader`

Arguments: `behavior: Pinned | Collapse | HideOnScroll = Pinned`, `collapsedHeight: positive numeric literal = 56` for `Collapse`.

Attaches one reusable header to exactly one vertical scroll owner. `Pinned` keeps its measured height, `Collapse` interpolates its height toward `collapsedHeight`, and `HideOnScroll` hides on downward movement and reveals on upward movement.

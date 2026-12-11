# Component reference

Accepted syntax and its short explanation are generated together from the parser catalog. Each built-in belongs to exactly one purpose page. The catalog owns names and grammar; for value types, defaults, or platform behavior without a generated table, inspect `crates/nexa-compiler/src/semantic/components/` and the relevant backend.

> Source: `crates/nexa-syntax/src/catalog.rs`. Regenerate and validate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

- [Layout](./layout.md) — Arrange, size, inset, and draw content.
- [Typography](./typography.md) — Render and animate text and formatted numbers.
- [Controls](./controls.md) — Collect values and expose native control state.
- [Interactivity](./interactivity.md) — Handle direct user actions and gestures.
- [Media](./media.md) — Display images, icons, and gradients.
- [Navigation](./navigation.md) — Declare destinations, links, and navigation chrome.
- [Lifecycle](./lifecycle.md) — Run typed actions at app and screen lifecycle events.
- [Lists](./lists.md) — Render data collections with native virtualization.
- [Tabs](./tabs.md) — Declare tab destinations and tab-bar actions.
- [Refresh](./refresh.md) — Expose native pull-to-refresh behavior.
- [Theming](./theming.md) — Control system appearance and status-bar presentation.
- [Overlays](./overlays.md) — Present dialogs and sheets above app content.
- [Composition](./composition.md) — Compose reusable components and conditional content.

[Shared behavior](./shared.md) — accessibility and view modifiers.

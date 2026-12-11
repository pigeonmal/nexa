# Navigation

Declare destinations, links, and navigation chrome.

> Generated from `crates/nexa-syntax/src/catalog.rs`. Do not edit by hand.
> Regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax --test catalog_tests`.

### `Link`

Opens a URL in the system browser

Syntax: `Link(url) { ... }`

Required options: `url`.

Children: node block.

### `NavigationLink`

Navigates to a declared screen destination

Syntax: `NavigationLink(destination, when:, presentation:, detents:, transition:, animation:) { ... }`

Required options: `destination`.

Optional options: `when`, `presentation`, `detents`, `transition`, `animation`.

Children: node block.

### `NavigationSplitView`

Adaptive sidebar and detail navigation

Syntax: `NavigationSplitView(detailVisible:) { Sidebar { ... } Detail { ... } }`

Required options: `detailVisible`.

Children: `Sidebar` and `Detail` blocks.

### `NavigationStack`

Navigation host rooted at a declared screen

Syntax: `NavigationStack(root, showNavigationBar:, titleMode:, titleAlignment:, transition:, animation:)`

Required options: `root`.

Optional options: `showNavigationBar`, `titleMode`, `titleAlignment`, `transition`, `animation`.

Children: none.

### `NavigationTitle`

Declares the native screen title, search bar, and nested toolbars

Syntax: `NavigationTitle(value?, comment:, subtitle:, mode:, alignment:, searchable:, searchPrompt:, hideBackButton:, backTitle:, background:, tint:) { ... }?` (parentheses optional)

Optional options: `comment`, `subtitle`, `mode`, `alignment`, `searchable`, `searchPrompt`, `hideBackButton`, `backTitle`, `background`, `tint`.

Children: optional node block.

### `PagePager`

Swipeable pages with a native page indicator, bound to a selected-page value

Syntax: `PagePager(selected:) { Tab(..) ... }`

Required options: `selected`.

Optional options: `showIndicator`, `progress`.

Children: `Tab` declarations.

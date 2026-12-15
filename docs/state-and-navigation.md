# State and Navigation Semantics

Nexa state is declared with `state` and checked at compile time. This reference covers state scopes, lifecycle, route syntax, and navigation behavior across SwiftUI and Jetpack Compose.

| **Scope**: state, screens, and navigation | **Targets**: iOS and Android | **Reactive data**: `Signal<T>` |

## State and detail-route example

```nx
struct Product {
    id: Int32,
    name: String,
    priceLabel: String,
}

app Storefront {
    state cartCount: Int32 = 0
    state products: Array<Product> = [
        Product(1, "Wireless headphones", "$149.00"),
        Product(2, "Travel charger", "$39.00")
    ]

    screen ProductList {
        Column(gap: 12, padding: 16) {
            Text("Featured products", fontSize: 24, fontWeight: Bold)
            Text("Cart items: \(cartCount)", color: "#475569")
            FastList(products, key: .id) { product, index in
                NavigationLink(destination: ProductDetail(product.id)) {
                    Row(gap: 12, padding: 12, background: "#F1F5F9", cornerRadius: 8) {
                        Text("\(index + 1). \(product.name)", fontWeight: Semibold)
                        Spacer()
                        Text(product.priceLabel, color: "#1D4ED8")
                    }
                }
            }
        }
    }

    screen ProductDetail(productID: Int32) {
        Column(gap: 12, padding: 20) {
            Text("Product #\(productID)", fontSize: 24, fontWeight: Bold)
            Button("Add to cart", icon: Icons.system.shopping_cart) {
                cartCount = cartCount + 1
            }
            Button("Back to products") {
                Navigation.back()
            }
        }
    }

    NavigationStack(root: ProductList)
}
```

The root and destination names, route argument count, and argument types are checked by the compiler. Screen route arguments are declared in the screen signature and passed positionally in `NavigationLink(destination: ScreenName(value))`. Import screens from other files by relative path.

Each `NavigationStack` owns a route path and root identity. Multiple stacks in separate tabs keep independent histories, and `Navigation.push` / `Navigation.back()` act on the nearest stack that contains the calling screen. Android stores destination state on its `NavBackStackEntry`, so popping a child reveals the previous screen with its state intact. iOS stores typed route values in the stack path and uses the native interactive pop gesture, including when the navigation bar is hidden. SwiftUI navigation does not use the type-erased `NavigationPath`.

## State scope

| Declaration | Typical use | Native lifetime |
|---|---|---|
| `state` in `app` | Cart count, selected tab, app-wide preferences | App view lifetime |
| `state` in `screen` | Search text, form draft, screen-local selection | Destination lifetime |
| `state` in `component` | Reusable control state | Component instance lifetime |
| `Signal<T>` from a typed plugin API | Live external data, such as a SQLite query | Managed by the generated native signal binding |

`state` is mutable and causes the owning native view to update. `let` is immutable. Value structs have immutable fields, so update an item by mapping to a replacement value rather than assigning to a row field.

## Tabs

Each `Tab` declares a non-negative, unique `Int32` index, a label, and a shared system icon. The tab body owns its content.

```nx
app ShopTabs {
    state selectedTab: Int32 = 0
    state cartCount: Int32 = 2

    AppBottomBar(selected: selectedTab) {
        Tab(index: 0, label: "Home", icon: Icons.system.home) {
            NavigationTitle("Home", mode: Inline)
            Column(gap: 8, padding: 16) {
                Text("New this week", fontSize: 22, fontWeight: Bold)
                Text("Browse the latest products.")
            }
        }
        Tab(index: 1, label: "Cart", icon: Icons.system.shopping_cart, badge: "2") {
            NavigationTitle("Your cart", mode: Inline)
            Text("Your cart contains \(cartCount) items.")
        }
    }
}
```

On iOS this maps to SwiftUI `TabView`. Android uses Material 3 adaptive navigation, switching between a bottom bar and wider navigation layouts where supported. Accepted tab syntax is listed in the generated [tabs reference](components/tabs.md).

### Recommended custom bottom toolbar

When the product design needs a branded bottom toolbar, use `AppBottomBar` with one trailing `TabBar` block. This is Nexa's recommended custom-tab pattern: `Tab` declares each destination and its navigation state, while `TabBar` owns the visible toolbar. Build its icons, labels, press targets, active states, mini-player, and other persistent controls with ordinary Nexa components. A `Column` can stack a mini-player or secondary action row above the tab controls.

When porting an existing custom tab shell, keep the responsibilities mapped like this:

| Existing tab-shell responsibility | Nexa implementation |
|---|---|
| Tab destination and retained navigation stack | One `Tab` child per destination, declaring its index, label, icon, and destination body. |
| Selected tab / navigation index | One app-scoped mutable state passed to `AppBottomBar(selected:)` and updated by custom tab presses. |
| Branded tab visuals and hit targets | The trailing `TabBar` block, composed from `Row`, `Column`, `Pressable`, `Icon`, `Text`, or app components. |
| Persistent controls above the tabs, such as a mini-player | Place them in the same `TabBar` block, usually above the tab-control row in a `Column`. |

Use `Toolbar` for native navigation-bar actions at the top of a destination. It does not replace `TabBar`: a custom bottom toolbar belongs in `AppBottomBar` so Nexa keeps destination routing and the app's tab presentation together.

The custom `TabBar` extends to the screen edges. Use explicit padding such as
`padding: Insets(bottom: SystemInsets.bottom)` to keep controls clear of the system gesture area.

The custom `TabBar` is a presentation slot; `Tab` metadata does not create or populate its visible controls. Bind each custom tab press to the same app-scoped selected-tab state passed to `AppBottomBar`, so navigation and the custom active state stay synchronized across destinations:

```nx
app BrandedTabs {
    state selectedTab: Int32 = 0

    AppBottomBar(selected: selectedTab) {
        Tab(index: 0, label: "Home", icon: Icons.system.home) {
            Column(gap: 8, padding: 16) {
                Text("Your latest updates", fontSize: 22, fontWeight: Bold)
                Text("Browse the latest products.")
            }
        }
        Tab(index: 1, label: "Profile", icon: Icons.system.person) {
            Column(gap: 8, padding: 16) {
                Text("Alex Morgan", fontSize: 22, fontWeight: Bold)
                Text("Account preferences and saved addresses.")
            }
        }

        TabBar {
            Row(gap: 24, alignment: Center, padding: 12, background: "#09090B") {
                Pressable(accessibilityLabel: "Home tab", accessibilityRole: Button) {
                    Column(gap: 4, alignment: Center) {
                        Icon(
                            Icons.system.home,
                            description: "Home",
                            size: 20,
                            color: selectedTab == 0 ? "#E11D48" : "#A1A1AA"
                        )
                        Text(
                            "Home",
                            color: selectedTab == 0 ? "#E11D48" : "#A1A1AA"
                        )
                    }
                }.onTap { selectedTab = 0 }
                Pressable(accessibilityLabel: "Profile tab", accessibilityRole: Button) {
                    Column(gap: 4, alignment: Center) {
                        Icon(
                            Icons.system.person,
                            description: "Profile",
                            size: 20,
                            color: selectedTab == 1 ? "#E11D48" : "#A1A1AA"
                        )
                        Text(
                            "Profile",
                            color: selectedTab == 1 ? "#E11D48" : "#A1A1AA"
                        )
                    }
                }.onTap { selectedTab = 1 }
            }
        }
    }
}
```

Nexa hides the native tab-bar chrome only when this block is present. `AppBottomBar` still switches between the declared tab destinations and retains their tab state; the custom block owns only the bar’s presentation and its controls. With the app-level selection binding, pushing another declared screen keeps the selected index; the pushed screen appears above the tab shell, and returning reveals the same selected tab.

## Adaptive master-detail

`NavigationSplitView` requires one `Sidebar` and one `Detail` child block, and a boolean `detailVisible` binding.

```nx
app Inventory {
    state showDetail: Bool = false

    NavigationSplitView(detailVisible: showDetail) {
        Sidebar {
            Column(gap: 8, padding: 16) {
                Text("Inventory")
                Button("Open low stock") { showDetail = true }
            }
        }
        Detail {
            Column(gap: 8, padding: 20) {
                Text("Low stock items", fontSize: 22, fontWeight: Bold)
                Text("Reorder ceramic travel mugs.")
            }
        }
    }
}
```

## External links and modal content

`Link(url: ...)` opens a URL through the platform handler. Incoming links use the `deepLinks` app configuration and a screen slug. Scalar screen arguments can follow the slug as path segments in declaration order, or use query parameters named after the screen arguments. Path values take precedence over query values. For example, both `https://links.example.com/product-details/42/2` and `https://links.example.com/product-details?id=42&page=2` open `ProductDetails(id: "42", page: 2)`. Invalid argument values and extra path segments are ignored.

`Dialog` and `ConfirmationDialog` use mutable boolean state. `BottomSheet` uses
a typed component reference so presentation is an explicit action.

```nx
app AccountHelp {
    let helpSheetRef = ComponentRef<BottomSheet>()

    Column(gap: 12, padding: 16) {
        Button("Help options") { helpSheetRef.present() }
        Link(url: "https://support.example.com/account") {
            Text("Visit account help")
        }
        BottomSheet(ref: helpSheetRef, detents: [0.5, 1.0]) {
            Column(gap: 12, padding: 16) {
                Text("Account help")
                Text("Need help signing in?")
                Button("Close") { helpSheetRef.dismiss() }
            }
        }
    }
}
```

<a id="4-lifecycle-hooks"></a>

## Lifecycle actions

Screen lifecycle actions describe two different things:

| Action | Runs when | Typical use |
|---|---|---|
| `onAppear` | The screen enters the platform's visible/composed view lifecycle. It runs again if the screen leaves and later reappears. | Start a screen-specific load or reset transient view state. |
| `onDisappear` | The screen leaves that view lifecycle, including when another screen covers it or it is popped. This does not promise the route or its state was destroyed. | Stop view-scoped work or record that the view was left. |
| `onFocus` | The route becomes the active route: on initial activation, push, pop back to it, or tab/presentation changes. | Start work only while the user is on this route, such as polling or active-route tracking. |
| `onBlur` | The route stops being the active route, such as when another route is pushed or presented. It can blur while the route remains on the back stack. | Pause active-route work and save route-specific progress. |

For example, pushing a detail route blurs the previous route. The previous screen may also receive `onDisappear` while covered. Popping the detail route blurs it and focuses the revealed route; that route's `onAppear`/`onDisappear` depend on the platform's view lifecycle and are independent of the focus transition. `onFocus` and `onBlur` track route navigation, not app foreground/background; use the app-level `onActive`, `onInactive`, or `onBackground` actions for those events. An asynchronous `onAppear async` can call an app-local `async fn` or an asynchronous typed plugin/API call with `await`.

```nx
app Welcome {
    state visits: Int32 = 0

    screen Home {
        onAppear {
            visits = visits + 1
        }
        Column(gap: 8, padding: 16) {
            Text("Welcome back")
            Text("Screen visits: \(visits)")
        }
    }

    NavigationStack(root: Home)
}
```

See [`plugins.md`](plugins.md) for plugin-backed reactive signals and [`language-guide.md`](language-guide.md) for state, types, and collection updates.

## Route syntax and presentation

### `NavigationStack`: the screen host

`NavigationStack` belongs at the top level of the app block, or at the root of a tab in `AppBottomBar`. It keeps a route history: opening a destination adds a route; going back removes the active route and reveals the previous one.

Its parameters are:

- `root` — required. The declared screen to show first. Pass any required route arguments in the screen's declaration order.
- `showNavigationBar` — `Bool`, default `true`. Shows or hides the native navigation bar on pushed screens. Set it to `false` when each screen draws its own header and Back control.
- `titleMode` — `Inline` or `Large`, default `Inline`. `Inline` keeps the title in the top navigation row. `Large` uses a large title that can collapse as content scrolls.
- `titleAlignment` — `Automatic`, `Leading`, or `Center`, default `Automatic`. Controls inline title placement. `Automatic` follows the platform's standard placement; `Leading` places the title beside Back; `Center` centers it. Large titles use leading alignment.
- `transition` — `Native`, `Fade`, `Slide`, or `Zoom`. Sets the default motion for `Card` pushes from this stack. Omitted preserves each platform's native navigation animation.
- `animation` — optional `Spring(...)` or `Tween(...)` timing applied to pushes and their reversed pops. A route can override this timing independently of the transition preset.

`NavigationStack` also accepts the shared `padding`, `margin`, `accessibilityLabel`, `accessibilityHint`, `accessibilityValue`, and `accessibilityRole` parameters. Omitted padding and margin add no inset. The generated [navigation reference](components/navigation.md#navigationstack) lists the accepted signature.

When `showNavigationBar` is `false`, the native bar, title, and its toolbar actions are hidden. Use your own Nexa layout for the title and Back control in that case.

### Set a title on each screen

Put `NavigationTitle` inside a screen to configure its native navigation title. Its first argument is an optional title string. You can omit it when you only need a search field or toolbar.

```nx
NavigationTitle("Orders", mode: Inline)
```

`NavigationTitle` accepts these options:

- `comment: String` — a translator note for the title. It requires a positional title string and must be a string literal.
- `subtitle: String` — secondary text associated with the title.
- `mode: Inline | Large` — overrides the stack's title size for this screen.
- `alignment: Automatic | Leading | Center` — overrides the stack's title alignment for this screen.
- `searchable: String state` — binds the native search field to a mutable `String` state variable. Typing updates that state, so the screen can filter its content.
- `searchPrompt: String` — placeholder text in that search field. Use it only together with `searchable`.
- `hideBackButton: Bool` — hides the visible native Back button. Use this when the screen provides its own way to go back.
- `backTitle: String` — custom text for the Back control on platforms that show a text label.
- `background: Color` — background color for the native title/navigation bar area.
- `tint: Color` — accent color for navigation-bar controls such as Back and toolbar actions.

For example, declare search text as mutable screen state, then bind it to the title's search field:

```nx
screen Orders {
    state searchText: String = ""

    NavigationTitle(
        "Orders",
        comment: "Title for the customer's order list",
        subtitle: "Shipping and payment updates",
        mode: Inline,
        alignment: Automatic,
        searchable: searchText,
        searchPrompt: "Search orders",
        hideBackButton: false,
        backTitle: "Back",
        background: "#101820",
        tint: "#F43F5E"
    )
}
```

If an option is omitted, Nexa uses the stack setting or the platform default. The `NavigationTitle` syntax is listed in the generated [navigation reference](components/navigation.md#navigationtitle).

#### Add actions to the navigation bar

Place `Toolbar` inside `NavigationTitle` to put actions in the native top bar. `placement` is `Leading` or `Trailing`; it defaults to `Trailing`.

```nx
NavigationTitle("Orders") {
    Toolbar(placement: Trailing) {
        Button("Help") {
            Navigation.push(ShippingHelp)
        }
    }
}
```

Toolbar actions are ordinary Nexa components. `Toolbar` is for the top navigation bar; it is not the bottom tab bar. See the generated [tab and toolbar reference](components/tabs.md#toolbar).

`Toolbar` also accepts `padding`, `margin`, `accessibilityLabel`, `accessibilityHint`, `accessibilityValue`, and `accessibilityRole`, like other visual components.

### Open a screen with `NavigationLink`

Use `NavigationLink` when a visible piece of content should open a screen when tapped. The child block is the link's visible content. A text-only link that pushes a screen from a `Form` row gets a trailing chevron on iOS and Android. A custom card, toolbar link, or link that opens a modal uses its own label.

```nx
NavigationLink(destination: OrderDetails(orderID)) {
    Text("View order details")
}
```

It accepts:

- `destination` — required. A declared screen, with route arguments passed positionally if needed.
- `when: Bool` — optional condition for whether the link is enabled. When false, the link cannot be activated; its child content remains visible.
- `presentation: Card | Sheet | FullScreen` — optional way to present the destination. It defaults to `Card`.
- `detents: Array<Float64>` — optional sheet heights. This is valid only with `presentation: Sheet`.
- `transition: NavigationTransition` — optional `Native`, `Fade`, `Slide`, or `Zoom` override for this `Card` destination.
- `animation: Spring(...) | Tween(...)` — optional timing override for this `Card` destination.
- Shared `padding`, `margin`, and accessibility parameters: `accessibilityLabel`, `accessibilityHint`, `accessibilityValue`, and `accessibilityRole`.

#### What `presentation` means

`presentation` chooses how the destination appears. It does not choose the push animation.

- `Card` — opens the destination as the next route in the current navigation stack. This is the default; “Card” is the API value's name, not a request for a card-shaped screen.
- `Sheet` — opens the destination in a modal sheet that sits over the current screen. On iOS Nexa uses the system sheet; on Android it uses a Compose modal sheet.
- `FullScreen` — opens the destination as a full-screen modal. It does not accept `detents`.

#### What `detents` means

A detent is a resting height where a sheet can stop. Each number is a fraction of the available screen height: `0.5` means half height and `1.0` means full height.

```nx
NavigationLink(
    destination: DeliveryOptions,
    presentation: Sheet,
    detents: [0.5, 1.0]
) {
    Text("Choose delivery")
}
```

Detents must be greater than `0`, at most `1.0`, unique, and written from smallest to largest. For example, `[0.25, 0.5, 0.85]` gives the sheet three resting heights. `detents` is only valid for a sheet; Nexa reports a compile error if you combine it with `Card` or `FullScreen`.

If you omit `detents`, the native sheet uses its platform default size. Those defaults can differ between iOS and Android. Specify detents when you want predictable sheet heights across both platforms.

### Choose a screen transition

Use the same transition presets on `NavigationStack`, `NavigationLink`, and
`Navigation.push`. A link or push can override the stack's preset and timing;
when an option is omitted on the route, Nexa uses the stack value. If both are
omitted, the platform's native navigation motion is preserved.

| Preset | Motion | Typical use |
|---|---|---|
| `Native` | Platform's normal push and pop | Keep the standard iOS or Android motion, including when a stack sets another default. |
| `Fade` | Screen content fades in and out | Quiet changes between similar destinations. |
| `Slide` | New content moves in from the trailing edge; Back reverses direction | Hierarchical flows such as a list and its detail. |
| `Zoom` | Scales and fades; when a unique shared source matches, it grows from that source | Opening a card or image into a focused detail screen. |

`transition` and `animation` apply to `presentation: Card`. `Sheet` and
`FullScreen` keep their native presentation and dismissal motion. Back buttons,
`Navigation.back()`, system Back, and platform back gestures reverse the
selected route motion automatically. `Spring(response:..., damping:...)` and
`Tween(duration:..., easing:...)` use native animation engines; animation
frames do not run through Nexa.

```nx
app NotesNavigationMotion {
    screen Notes {
        NavigationLink(
            destination: NoteDetail,
            transition: Zoom,
            animation: Spring(response: 0.35, damping: 0.82)
        ) {
            Text("Weekly plan")
        }
    }

    screen NoteDetail {
        Text("Plan the next release and share progress with the team.")
    }

     NavigationStack(root: Notes, transition: Fade)
}
```

### Match content between screens

`.sharedElement(id:)` marks one visual element whose identity stays the same,
such as an image, title, icon, or shape. It is supported on `Image`, `Text`,
`TextReveal`, `Icon`, and `Shape`. Use the same ID on the source and destination
screen.

`.sharedContainer(id:)` marks matching bounds around content that changes shape
or composition, such as a compact note row expanding into a detail layout. It is
supported on `Row`, `Column`, and `Stack`. Use a unique ID for each matching
pair within the same navigation stack.

```nx
app NotesSharedMotion {
    screen Notes {
        NavigationLink(destination: NoteDetail, transition: Zoom) {
            Row {
                Image(url: "https://cdn.example.com/weekly-plan.png", description: "Weekly plan cover")
                    .sharedElement(id: "note-cover")
                Text("Weekly plan")
            }
            .sharedContainer(id: "note-card")
        }
    }

    screen NoteDetail {
        Column {
            Image(url: "https://cdn.example.com/weekly-plan.png", description: "Weekly plan cover")
                .sharedElement(id: "note-cover")
            Text("Plan the next release and share progress with the team.")
        }
        .sharedContainer(id: "note-card")
    }

     NavigationStack(root: Notes)
}
```

Pair each source with a destination marker of the same kind and ID. Missing
or ambiguous pairs fall back to the route transition.

- **iOS 18 and later** uses one SwiftUI zoom source per link. A unique
  container anchors the zoom when present. Otherwise, a single matching
  element can anchor it. The entire destination zooms from those source
  bounds and returns to them on Back. SwiftUI supplies the interactive timing.
- **iOS 16 and 17** use the route's fallback when source-based zoom is unavailable.
- **Android** uses Compose shared elements and shared bounds. Multiple
  unambiguous pairs can animate independently within the same navigation stack.

### Open a screen from an action

Use `Navigation.push` inside a button, lifecycle action, or another supported action block. It accepts a typed screen destination and the same optional `presentation` and `detents` options as `NavigationLink`.

```nx
Button("Track package") {
    Navigation.push(Tracking(orderID))
}

Button("Show delivery options") {
    Navigation.push(
        DeliveryOptions,
        presentation: Sheet,
        detents: [0.5, 1.0]
    )
}
```

The `Card` presentation adds a screen to the stack. `Navigation.back()` removes the current route. When a screen is popped, the previous screen becomes active again. A screen's local state stays with its route while that route remains on the stack; app-level state is owned by the app and can be shared by multiple screens.

### Other navigation actions

These actions operate on the navigation stack that contains the current screen:

- `Navigation.back()` — pop the current screen. It does nothing at the root.
- `Navigation.pop(count)` — pop `count` screens; `Navigation.pop()` is equivalent to going back once. `count` is an `Int32`.
- `Navigation.popToRoot()` — return directly to the root screen.
- `Navigation.popTo(ScreenName)` — return to the most recent instance of that screen in the stack. Pass its screen name, not route arguments.
- `Navigation.replace(ScreenName(arguments...))` — replace the current route with a different screen.
- `Navigation.reset(ScreenName(arguments...))` — clear the current stack and make the named screen the new active route.
- `Navigation.canGoBack()` — return a `Bool` indicating whether the stack can go back.
- `Navigation.selectTab(index)` — select a tab by its `Int32` index in the active `AppBottomBar`.

`Navigation.pushForResult(ScreenName(arguments...))` is an asynchronous action for opening a screen that returns a value. The destination declares its return type after the screen name, and closes with `Navigation.back(result: value)`. Callers must use `await`.

```nx
app AddressPickerExample {
    state selectedAddress: String = "No address selected"

    screen Checkout {
        onAppear async {
            let picked = await Navigation.pushForResult(AddressPicker)
            if picked != null {
                selectedAddress = picked ?? ""
            }
        }
        Text("Selected: \(selectedAddress)")
    }

    screen AddressPicker -> String {
        Button("Use home address") {
            Navigation.back(result: "18 Rue de Rivoli, Paris")
        }
        Button("Cancel") {
            Navigation.back()
        }
    }

    NavigationStack(root: Checkout)
}
```

The returned type must match the type after `->`. Calling `Navigation.back(result: ...)` also requires the current screen to declare a return type. Cancel with ordinary `Navigation.back()` when there is no value to return.

### Choose the right navigation pattern

- Use `NavigationStack` for a normal screen flow such as orders → order details.
- Use `NavigationLink` for a link visible in the screen layout; use `Navigation.push` for navigation triggered by an action or event.
- Use `presentation: Sheet` for a temporary task or choice that should appear over the current screen. Set explicit detents when its height matters.
- Use `AppBottomBar` for top-level destinations that behave like tabs. Each tab can keep its own navigation history. See [Tabs](#tabs) for native and custom tab bars.
- Use `NavigationSplitView` for a sidebar and a detail area on layouts that can show both. It requires `detailVisible`, a mutable `Bool` state binding, plus one `Sidebar` and one `Detail` child block. It also accepts `padding`, `margin`, `accessibilityLabel`, `accessibilityHint`, `accessibilityValue`, and `accessibilityRole`.
- Use `Link(url: ...)` for an external web address. It does not navigate to a Nexa screen.

### Native behavior and practical limits

Nexa checks screen names and route argument types at compile time, then generates native navigation destinations: SwiftUI `NavigationStack` on iOS and a Compose `NavHost` on Android. Back navigation uses the platform's navigation state, so returning to a route preserves its state while it remains on the stack. No JavaScript navigation engine or runtime screen-name reflection is used in the AOT app.

Navigation actions run from UI action blocks and update native navigation state on the UI thread. Put network or database work in asynchronous code instead of blocking the UI before a push.

Route transitions are native UI animations: SwiftUI on iOS and Compose Navigation on Android. Reduce Motion on iOS and the Android system animation scale are respected. `Transition` values for conditional view changes remain a separate API from `NavigationTransition` presets.

Use the [generated component reference](components/README.md) for accepted component names and argument spellings. State scopes, tabs, and lifecycle behavior are covered above.

## Framework contract and code map

- The current typed graph and `NavigationCommand` definitions are in [`nexa-ir/src/navigation.rs`](../crates/nexa-ir/src/navigation.rs). Treat the Rust types and tests as authoritative; do not copy their schemas into this document.
- Semantic lowering: [`semantic/components/navigation.rs`](../crates/nexa-compiler/src/semantic/components/navigation.rs). AOT adapters: [`Swift navigation generator`](../crates/nexa-backend-swift/src/generator/components/navigation.rs) and [`Kotlin navigation generator`](../crates/nexa-backend-kotlin/src/generator/components/navigation.rs).
- Portable host adapters: [`iOS`](../runtime/ios/portable/NexaPortableRuntimeSession.swift) and [`Android`](../runtime/android/portable/NexaPortableRuntimeSession.kt). Keep AOT and portable command behavior aligned on each platform.
- Navigation transition coverage: [`navigation_semantics.rs`](../crates/nexa-compiler/tests/navigation_semantics.rs) and [`portable_runtime_actions.rs`](../crates/nexa-compiler/tests/portable_runtime_actions.rs). Update the relevant coverage when changing route or command behavior.

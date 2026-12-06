![Platforms](https://img.shields.io/badge/platforms-iOS%20%7C%20Android-brightgreen) | **Audience:** Nexa beginners | **Scope:** screens, routes, titles, and navigation actions

# Navigation in Nexa

Nexa navigation connects typed `.nx` screens and compiles them to native iOS and Android navigation. This guide explains how to open a screen, pass data to it, choose a stack or modal presentation, configure its title, and return.

## Quick start: open an order screen

Save this as the app's `App.nx` file. `Orders` is the first screen; tapping the link opens `OrderDetails` with the order ID. The Back button returns to the previous screen.

```nx
app StoreOrders {
    state selectedOrderID: Int32 = 1042

    screen Orders {
        NavigationTitle("Orders", mode: Inline)
        Column(gap: 12, padding: 16) {
            Text("Recent orders", fontSize: 22, fontWeight: Bold)
            NavigationLink(destination: OrderDetails(selectedOrderID)) {
                Text("View order #\(selectedOrderID)")
            }
        }
    }

    screen OrderDetails(orderID: Int32) {
        NavigationTitle("Order details", subtitle: "Order #\(orderID)")
        Column(gap: 12, padding: 16) {
            Text("Your package is being prepared.")
            Button("Back to orders") {
                Navigation.back()
            }
        }
    }

    body {
        NavigationStack(root: Orders)
    }
}
```

## The basic idea

An app declares screens with `screen`. A `NavigationStack` names the first screen. A `NavigationLink` or a navigation action opens another declared screen.

```text
NavigationStack(root: Orders)
        │
        ├── Orders
        │     └── NavigationLink → OrderDetails(orderID)
        └── Back returns to Orders
```

The compiler checks that the destination exists and that every route argument has the right type. Declare arguments in the screen signature, then pass them positionally in the same order. For example, `screen OrderDetails(orderID: Int32)` is opened as `OrderDetails(1042)`. Screens in another source file must be imported by that file's relative path.

## `NavigationStack`: the screen host

`NavigationStack` belongs in the app's `body`, or at the root of a tab in `AppBottomBar`. It keeps a route history: opening a destination adds a route; going back removes the active route and reveals the previous one.

Its parameters are:

- `root` — required. The declared screen to show first. Pass any required route arguments in the screen's declaration order.
- `showNavigationBar` — `Bool`, default `true`. Shows or hides the native navigation bar on pushed screens. Set it to `false` when each screen draws its own header and Back control.
- `titleMode` — `Inline` or `Large`, default `Inline`. `Inline` keeps the title in the top navigation row. `Large` uses a large title that can collapse as content scrolls.
- `titleAlignment` — `Automatic`, `Leading`, or `Center`, default `Automatic`. Controls inline title placement. `Automatic` follows the platform's standard placement; `Leading` places the title beside Back; `Center` centers it. Large titles use leading alignment.
- `transition` — `Native`, `Fade`, `Slide`, or `Zoom`. Sets the default motion for `Card` pushes from this stack. Omitted preserves each platform's native navigation animation.
- `animation` — optional `Spring(...)` or `Tween(...)` timing applied to pushes and their reversed pops. A route can override this timing independently of the transition preset.

`NavigationStack` also accepts the shared `padding`, `margin`, `accessibilityLabel`, `accessibilityHint`, `accessibilityValue`, and `accessibilityRole` parameters. Omitted padding and margin add no inset. The [generated syntax audit](syntax-audit.md#navigationstack) lists the accepted signature.

When `showNavigationBar` is `false`, the native bar, title, and its toolbar actions are hidden. Use your own Nexa layout for the title and Back control in that case.

## Set a title on each screen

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

If an option is omitted, Nexa uses the stack setting or the platform default. The `NavigationTitle` syntax is listed in the [syntax audit](syntax-audit.md#navigationtitle).

### Add actions to the navigation bar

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

Toolbar actions are ordinary Nexa components. `Toolbar` is for the top navigation bar; it is not the bottom tab bar. See the [Toolbar reference](syntax-audit.md#toolbar).

`Toolbar` also accepts `padding`, `margin`, `accessibilityLabel`, `accessibilityHint`, `accessibilityValue`, and `accessibilityRole`, like other visual components.

## Open a screen with `NavigationLink`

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

### What `presentation` means

`presentation` chooses how the destination appears. It does not choose the push animation.

- `Card` — opens the destination as the next route in the current navigation stack. This is the default; “Card” is the API value's name, not a request for a card-shaped screen.
- `Sheet` — opens the destination in a modal sheet that sits over the current screen. On iOS Nexa uses the system sheet; on Android it uses a Compose modal sheet.
- `FullScreen` — opens the destination as a full-screen modal. It does not accept `detents`.

### What `detents` means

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

## Choose a screen transition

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

    body { NavigationStack(root: Notes, transition: Fade) }
}
```

## Match content between screens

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

    body { NavigationStack(root: Notes) }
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

## Open a screen from an action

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

## Other navigation actions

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
        OnAppear async {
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

    body {
        NavigationStack(root: Checkout)
    }
}
```

The returned type must match the type after `->`. Calling `Navigation.back(result: ...)` also requires the current screen to declare a return type. Cancel with ordinary `Navigation.back()` when there is no value to return.

## Choose the right navigation pattern

- Use `NavigationStack` for a normal screen flow such as orders → order details.
- Use `NavigationLink` for a link visible in the screen layout; use `Navigation.push` for navigation triggered by an action or event.
- Use `presentation: Sheet` for a temporary task or choice that should appear over the current screen. Set explicit detents when its height matters.
- Use `AppBottomBar` for top-level destinations that behave like tabs. Each tab can keep its own navigation history. See [State and Navigation](state-and-navigation.md#tabs) for native and custom tab bars.
- Use `NavigationSplitView` for a sidebar and a detail area on layouts that can show both. It requires `detailVisible`, a mutable `Bool` state binding, plus one `Sidebar` and one `Detail` child block. It also accepts `padding`, `margin`, `accessibilityLabel`, `accessibilityHint`, `accessibilityValue`, and `accessibilityRole`.
- Use `Link(url: ...)` for an external web address. It does not navigate to a Nexa screen.

## Native behavior and practical limits

Nexa checks screen names and route argument types at compile time, then generates native navigation destinations: SwiftUI `NavigationStack` on iOS and a Compose `NavHost` on Android. Back navigation uses the platform's navigation state, so returning to a route preserves its state while it remains on the stack. No JavaScript navigation engine or runtime screen-name reflection is used in the AOT app.

Navigation actions run from UI action blocks and update native navigation state on the UI thread. Put network or database work in asynchronous code instead of blocking the UI before a push.

Route transitions are native UI animations: SwiftUI on iOS and Compose Navigation on Android. Reduce Motion on iOS and the Android system animation scale are respected. `Transition` values for conditional view changes remain a separate API from `NavigationTransition` presets.

For all accepted component names and argument spellings, see the [generated syntax audit](syntax-audit.md). For the underlying navigation and screen-state concepts, see [State and Navigation](state-and-navigation.md).

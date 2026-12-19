# ADR 0002: Language Design Decisions & Open Questions (`.nx`)

- **Status:** Partially Decided (do NOT generate final EBNF spec until open items are confirmed)
- **Date:** 2026-12-19

## Decided by Project Owner

1. **Core Design Principle: Explicit over Implicit**
   - Prefer explicit contracts, labels, types at boundaries, and control-flow markers over hidden conversions, implicit propagation, or magic variables.
   - Guides every open syntax decision below.

2. **Typing & Nullability (Option 2A + `T?`)**
   - Strict static typing with strong local type inference.
   - Explicit types at boundaries (`pub` signatures, component parameters, `.nxp` plugin schemas).
   - Explicit nullability: `T?` is distinct from `T`, mapping cleanly to Swift optionals and Kotlin null-safety without boxing.

3. **Reactivity (Option 3A — statically resolved `state` / `derived`)**
   - No virtual DOM and no `setState`.
   - Glitch-free multi-dependency `derived`:
     1. Dirty bitmask (`dirtyFlags` integer generated at compile time; no immediate recompute on write).
     2. Static topological sort in `nexa-hir` (cycles rejected at compile time) generating a single `flushDirty()` pass.
     3. Synchronous batching: `flushDirty()` runs once at the end of an event handler before frame commit.

4. **Event Handlers (Direct postfix chaining, no spaces, no brackets)**
   - CamelCase chained methods directly on the UI node (or after `}` on containers):
     ```nx
     Button("+{step}", style: primaryBtn)
         .onClick { count += step }
         .onLongPress(10000) { count = 0 }

     Column(style: card) {
         Text("{title}: {count}", size: 18)
     }
     .onLongPress { showMenu = true }
     ```
   - Duration argument in milliseconds (`10000` -> `10.0` s on iOS `UILongPressGestureRecognizer`, custom cancellable timer in `runtime/android`).
   - Avoid long chains of visual modifiers; keep visual layout/appearance in props or named `style` blocks.

5. **Async Syntax (Postfix `f().await` / `f().await?`)**
   - Postfix `.await` chains cleanly left-to-right with error propagation (`f().await?`) and avoids prefix/postfix precedence confusion.

6. **Error Handling (`Result<T, E>` optional — NOT mandatory everywhere)**
   - Infallible functions and pure helpers return `T` directly (no artificial `Result<T, Never>` wrapping).
   - Expected/recoverable failures (network, I/O, parsing, fallible plugin calls) return `Result<T, E>` with explicit `?` propagation.
   - Unrecoverable programmer bugs / broken invariants use `panic` / `assert`, wired to the runtime crash guard and OTA rollback.
   - Lowering target: flat `(tag, payload)` return representation in Swift, Kotlin, and `nexa-vm` (avoids JVM/ART exception stack-trace capture and VM unwinding tables).

7. **Binary Size Default**
   - `ota = false` (pure AOT) by default; `ota = true` (lightweight `nexa-vm` + `nexa-ota`) opt-in.

## Still Open (Confirm Before Writing Formal EBNF Spec)

Applying the **explicit over implicit** principle, confirm exact surface forms:

- **Parameter passing rule (uniform across primitives & user components):**
  - Mandatory explicit labels everywhere (`Text(text: "Hi", size: 18)`), Swift author-declared `_` opt-out, or caller-chosen positional-before-named (Kotlin model).
- **Exact visual styling block syntax:**
  - Inline named props vs. explicit reusable `style name { ... }` blocks (and whether `Text("...", size: 18)` shorthand stays permitted).
- **Final event vocabulary:**
  - `.onClick` vs. `.onTap` / `.onPress` as canonical default name.

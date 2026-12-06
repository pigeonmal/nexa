# Nexa VS Code Extension

**VS Code:** 1.82+ · **Language:** `.nx` · **License:** MPL-2.0 · **Extension:** 0.2.0

Build native iOS and Android apps with Nexa (`.nx`) in Visual Studio Code. The platform package includes the Nexa CLI and language server, so editor support does not need a separate Rust toolchain.

## 10-second Quick Start

```bash
code --install-extension nexa-lang.nexa-vscode
```

## Features

- **Language editing**: TextMate syntax highlighting, parser and compiler diagnostics, semantic highlighting, context-aware completions, hover documentation, signature help, document symbols, go to definition, find references, quick fixes, and source formatting.
- **Project workflow**: Create a project, check it, format the active document, audit a source file, inspect toolchains, and build, test, or release iOS, Android, or both targets from the Command Palette.
- **Dev workflow**: Start Nexa Dev, hot reload (`r`), hot restart (`Shift+R`), rebuild and relaunch (`b`), switch connected devices (`d`), toggle runtime tracing (`t`), clear logs (`l`), toggle performance metrics (`p`), or stop the session. A status bar control follows the active workspace.
- **Native plugin workflow**: Create a plugin package, check a package or `.nxid` file, and generate Swift, Kotlin, or C++ bindings.
- **Snippets**: `nexa-app`, `nexa-config`, `nexa-component`, `nexa-screen`, `nexa-struct`, `nexa-fn`, `nexa-plugin`, `nexa-import`, `nexa-icon`, and `nexa-button`.
- **Multi-root workspaces**: Commands use the active project folder, and prompt for a folder when more than one workspace is open.
- **Output and errors**: Language-server messages appear in **View → Output → Nexa Language Server**. CLI command output appears in **View → Output → Nexa**. LSP tracing is controlled by `nexaLsp.trace.server`.

## Commands

Open the Command Palette and search for `Nexa:`. All contributed commands are listed here:

- `nexa.createProject` — Create a project in a selected parent folder.
- `nexa.checkProject` — Run `nexa check --json` for a workspace.
- `nexa.formatDocument` — Format the active `.nx` document through the language server.
- `nexa.auditFile` — Audit the active source file for a selected target.
- `nexa.doctor` — Check the native toolchains and SDKs.
- `nexa.build` — Build the selected native target or both targets.
- `nexa.test` — Run native tests for the selected target or both targets.
- `nexa.release` — Create a release build for the selected target or both targets.
- `nexa.dev.start` — Start the Nexa Dev session for a workspace.
- `nexa.dev.reload` — Apply source changes to the running app.
- `nexa.dev.hotRestart` — Restart the running app while retaining the host.
- `nexa.dev.rebuild` — Rebuild and relaunch the native app.
- `nexa.dev.cycleDevice` — Switch to another connected device.
- `nexa.dev.toggleTrace` — Toggle runtime trace events.
- `nexa.dev.clearLogs` — Clear the Dev session logs.
- `nexa.dev.performanceOverlay` — Toggle live performance metrics.
- `nexa.dev.stop` — Stop the Nexa Dev session.
- `nexa.plugin.new` — Create a native plugin package.
- `nexa.plugin.check` — Validate a plugin package or `.nxid` contract.
- `nexa.plugin.generate` — Generate Swift, Kotlin, or C++ plugin bindings.

Dev shortcuts (when a Nexa Dev session is active):

- Hot reload: `Ctrl+Alt+R` / `Cmd+Option+R`.
- Hot restart: `Ctrl+Alt+Shift+R` / `Cmd+Option+Shift+R`.
- Rebuild and relaunch: `Ctrl+Alt+B` / `Cmd+Option+B`.
- Toggle performance metrics: `Ctrl+Alt+P` / `Cmd+Option+P`.
- Switch connected device: `Ctrl+Alt+D` / `Cmd+Option+D`.
- Toggle runtime trace: `Ctrl+Alt+T` / `Cmd+Option+T`.
- Clear Dev logs: `Ctrl+Alt+L` / `Cmd+Option+L`.

## Installation and settings

Install **Nexa Language Support** from the Visual Studio Marketplace, or use **Extensions → … → Install from VSIX…** with a platform package. Platform packages include matching `nexa` and `nexa-lsp` binaries. Building and launching native apps also requires the platform toolchains: Xcode for iOS and Android SDK/Gradle for Android.

- `nexa.cli.path` (`string`, default `""`): Optional path to a Nexa CLI. The bundled CLI is used when available; otherwise `nexa` is resolved from `PATH`.
- `nexa.lsp.serverPath` (`string`, default `""`): Optional language-server path. The bundled server is used when available; otherwise `nexa-lsp` is resolved from `PATH`. Changing this setting restarts the server.
- `nexaLsp.trace.server` (`off | messages | verbose`, default `off`): Trace language-server protocol messages.
- `nexa.defaultPlatform` (`all | ios | android`, default `all`): Preselected native target for project commands. Commands still ask for a target.

## Development and packaging

```bash
cd editors/vscode
npm install
npm run compile
npm run package:extension
```

Packaging builds the CLI and language server for the current OS and CPU architecture, then creates a platform VSIX in this directory. Run it on each platform you intend to distribute.

To run the extension from source, open `editors/vscode` in VS Code and press `F5` to start an Extension Development Host. Open `nexa.config.nx` or any `.nx` file to activate Nexa language support.

import { spawn } from "child_process";
import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from "vscode-languageclient/node";

let client: LanguageClient | undefined;
let output: vscode.OutputChannel | undefined;
let cliOutput: vscode.OutputChannel | undefined;
let devStatus: vscode.StatusBarItem | undefined;
let extensionRoot = "";
const devTerminals = new Map<string, vscode.Terminal>();

export function activate(context: vscode.ExtensionContext): void {
  extensionRoot = context.extensionPath;
  output = vscode.window.createOutputChannel("Nexa Language Server");
  cliOutput = vscode.window.createOutputChannel("Nexa");
  devStatus = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 80);
  context.subscriptions.push(output, cliOutput, devStatus);

  const watcher = vscode.workspace.createFileSystemWatcher("**/*.nx");
  context.subscriptions.push(watcher);
  client = createLanguageClient(context, watcher, output);
  context.subscriptions.push(client);
  void startLanguageClient(client, output);

  context.subscriptions.push(
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (!event.affectsConfiguration("nexa.lsp.serverPath")) return;
      void restartLanguageClient(context, watcher, output!);
    }),
    vscode.window.onDidCloseTerminal((terminal) => {
      for (const [folder, running] of devTerminals) {
        if (running === terminal) devTerminals.delete(folder);
      }
      updateDevContext();
    }),
    vscode.window.onDidChangeActiveTextEditor(updateDevContext),
    vscode.workspace.onDidChangeWorkspaceFolders(updateDevContext),
    vscode.commands.registerCommand("nexa.createProject", createProject),
    vscode.commands.registerCommand("nexa.checkProject", checkProject),
    vscode.commands.registerCommand("nexa.formatDocument", formatDocument),
    vscode.commands.registerCommand("nexa.auditFile", auditCurrentFile),
    vscode.commands.registerCommand("nexa.doctor", runDoctor),
    vscode.commands.registerCommand("nexa.build", () => runNativeCommand("build")),
    vscode.commands.registerCommand("nexa.test", () => runNativeCommand("test")),
    vscode.commands.registerCommand("nexa.release", () => runNativeCommand("release")),
    vscode.commands.registerCommand("nexa.dev.start", startDev),
    vscode.commands.registerCommand("nexa.dev.reload", () => sendDevShortcut("r")),
    vscode.commands.registerCommand("nexa.dev.hotRestart", () => sendDevShortcut("R")),
    vscode.commands.registerCommand("nexa.dev.rebuild", () => sendDevShortcut("b")),
    vscode.commands.registerCommand("nexa.dev.cycleDevice", () => sendDevShortcut("d")),
    vscode.commands.registerCommand("nexa.dev.toggleTrace", () => sendDevShortcut("t")),
    vscode.commands.registerCommand("nexa.dev.clearLogs", () => sendDevShortcut("l")),
    vscode.commands.registerCommand("nexa.dev.performanceOverlay", () => sendDevShortcut("p")),
    vscode.commands.registerCommand("nexa.dev.stop", stopDev),
    vscode.commands.registerCommand("nexa.plugin.new", createPlugin),
    vscode.commands.registerCommand("nexa.plugin.check", checkPlugin),
    vscode.commands.registerCommand("nexa.plugin.generate", generatePlugin)
  );
  updateDevContext();
}

export async function deactivate(): Promise<void> {
  for (const terminal of devTerminals.values()) terminal.dispose();
  devTerminals.clear();
  await client?.stop();
  client = undefined;
}

function createLanguageClient(
  context: vscode.ExtensionContext,
  watcher: vscode.FileSystemWatcher,
  outputChannel: vscode.OutputChannel
): LanguageClient {
  const serverPath = resolveServerPath(context);
  const serverOptions: ServerOptions = {
    run: { command: serverPath, transport: TransportKind.stdio },
    debug: { command: serverPath, transport: TransportKind.stdio },
  };
  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ language: "nexa" }],
    synchronize: { fileEvents: watcher },
    traceOutputChannel: outputChannel,
    outputChannel,
  };
  return new LanguageClient("nexaLsp", "Nexa Language Server", serverOptions, clientOptions);
}

async function startLanguageClient(
  languageClient: LanguageClient,
  outputChannel: vscode.OutputChannel
): Promise<void> {
  try {
    await languageClient.start();
    outputChannel.appendLine("Nexa language server started.");
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    outputChannel.appendLine(`Failed to start Nexa language server: ${detail}`);
    outputChannel.show(true);
    void vscode.window.showErrorMessage(
      `Nexa language server failed to start: ${detail}. See the Nexa Language Server output for details.`
    );
  }
}

async function restartLanguageClient(
  context: vscode.ExtensionContext,
  watcher: vscode.FileSystemWatcher,
  outputChannel: vscode.OutputChannel
): Promise<void> {
  const previous = client;
  client = undefined;
  if (previous) await previous.stop();
  const next = createLanguageClient(context, watcher, outputChannel);
  client = next;
  await startLanguageClient(next, outputChannel);
}

async function createProject(): Promise<void> {
  const parent = await vscode.window.showOpenDialog({
    canSelectFiles: false,
    canSelectFolders: true,
    canSelectMany: false,
    openLabel: "Choose Project Location",
    title: "Create a Nexa project",
  });
  if (!parent?.[0]) return;
  const name = await vscode.window.showInputBox({
    title: "Create a Nexa project",
    prompt: "Use a project name containing letters, numbers, and underscores.",
    placeHolder: "TravelPlanner",
    validateInput: (value) =>
      /^[A-Za-z][A-Za-z0-9_]*$/.test(value.trim()) ? undefined : "Enter a valid Nexa project name.",
  });
  if (!name) return;

  const root = path.join(parent[0].fsPath, name.trim());
  if (fs.existsSync(root)) {
    void vscode.window.showErrorMessage(`The destination already exists: ${root}`);
    return;
  }
  const result = await runCli(parent[0].fsPath, ["create", name.trim(), "--directory", root], "Creating Nexa project");
  if (result !== 0) return;
  const choice = await vscode.window.showInformationMessage(`Created ${name.trim()}.`, "Open Project");
  if (choice === "Open Project") {
    await vscode.commands.executeCommand("vscode.openFolder", vscode.Uri.file(root), false);
  }
}

async function checkProject(): Promise<void> {
  const folder = await chooseWorkspaceFolder();
  if (!folder) return;
  const result = await runCli(folder.uri.fsPath, ["check", "--json"], "Checking Nexa project");
  if (result === 0) {
    void vscode.window.showInformationMessage(`Nexa check passed for ${folder.name}.`);
  } else {
    void vscode.window.showErrorMessage(`Nexa check failed for ${folder.name}. See the Nexa output channel for details.`);
  }
}

async function formatDocument(): Promise<void> {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.languageId !== "nexa") {
    void vscode.window.showInformationMessage("Open a Nexa document to format it.");
    return;
  }
  await vscode.commands.executeCommand("editor.action.formatDocument");
}

async function auditCurrentFile(): Promise<void> {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.languageId !== "nexa" || editor.document.isUntitled) {
    void vscode.window.showInformationMessage("Open and save a Nexa source file before auditing it.");
    return;
  }
  if (path.basename(editor.document.uri.fsPath) === "nexa.config.nx") {
    void vscode.window.showInformationMessage("Choose an app or screen source file to audit.");
    return;
  }
  const folder = vscode.workspace.getWorkspaceFolder(editor.document.uri) ?? (await chooseWorkspaceFolder());
  if (!folder) return;
  const platform = await choosePlatform();
  if (!platform) return;
  await runCli(folder.uri.fsPath, ["audit", editor.document.uri.fsPath, "--target", platform], "Auditing Nexa source");
}

async function runDoctor(): Promise<void> {
  const folder = await chooseWorkspaceFolder();
  if (!folder) return;
  await runCli(folder.uri.fsPath, ["doctor"], "Checking Nexa toolchains");
}

async function runNativeCommand(command: "build" | "test" | "release"): Promise<void> {
  const folder = await chooseWorkspaceFolder();
  if (!folder) return;
  const platform = await choosePlatform();
  if (!platform) return;
  const args = platform === "all" ? [] : [`--${platform}`];
  launchCliTerminal(folder, [command, ...args]);
}

async function startDev(): Promise<void> {
  const folder = await chooseWorkspaceFolder();
  if (!folder) return;
  const existing = devTerminals.get(folder.uri.toString());
  if (existing) {
    existing.show();
    return;
  }
  if (!fs.existsSync(path.join(folder.uri.fsPath, "nexa.config.nx"))) {
    void vscode.window.showErrorMessage(`No nexa.config.nx was found in ${folder.name}.`);
    return;
  }
  const platform = await choosePlatform();
  if (!platform) return;
  const terminal = launchCliTerminal(folder, ["dev", ...(platform === "all" ? [] : [`--${platform}`])], "Nexa Dev");
  devTerminals.set(folder.uri.toString(), terminal);
  updateDevContext();
}

function stopDev(): void {
  const folder = activeWorkspaceFolder();
  const terminal = folder ? devTerminals.get(folder.uri.toString()) : activeDevTerminal();
  if (!terminal) {
    void vscode.window.showInformationMessage("There is no Nexa Dev session for this workspace.");
    return;
  }
  for (const [key, value] of devTerminals) {
    if (value === terminal) devTerminals.delete(key);
  }
  terminal.dispose();
  updateDevContext();
}

async function createPlugin(): Promise<void> {
  const folder = await chooseWorkspaceFolder();
  if (!folder) return;
  const id = await vscode.window.showInputBox({
    title: "Create Nexa plugin package",
    prompt: "Enter a reverse-domain plugin ID.",
    placeHolder: "dev.example.weather",
    validateInput: (value) => /^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)+$/.test(value.trim())
      ? undefined
      : "Use a reverse-domain ID such as dev.example.weather.",
  });
  if (!id) return;
  const outputFolder = await vscode.window.showOpenDialog({
    canSelectFiles: false,
    canSelectFolders: true,
    canSelectMany: false,
    openLabel: "Choose Plugin Output Location",
  });
  if (!outputFolder?.[0]) return;
  launchCliTerminal(folder, ["plugin", "new", id.trim(), "--out", path.join(outputFolder[0].fsPath, id.trim().split(".").at(-1)!) ]);
}

async function checkPlugin(): Promise<void> {
  const folder = await chooseWorkspaceFolder();
  if (!folder) return;
  const selected = await vscode.window.showOpenDialog({
    canSelectFiles: true,
    canSelectFolders: true,
    canSelectMany: false,
    openLabel: "Check Plugin",
    filters: { "Nexa plugin": ["nxid"] },
  });
  if (!selected?.[0]) return;
  launchCliTerminal(folder, ["plugin", "check", selected[0].fsPath]);
}

async function generatePlugin(): Promise<void> {
  const folder = await chooseWorkspaceFolder();
  if (!folder) return;
  const selected = await vscode.window.showOpenDialog({
    canSelectFiles: true,
    canSelectFolders: true,
    canSelectMany: false,
    openLabel: "Select Plugin Package or IDL",
    filters: { "Nexa plugin": ["nxid"] },
  });
  if (!selected?.[0]) return;
  const target = await vscode.window.showQuickPick(
    [
      { label: "Swift", value: "swift" },
      { label: "Kotlin", value: "kotlin" },
      { label: "C++", value: "cpp" },
    ],
    { title: "Select plugin binding target" }
  );
  if (!target) return;
  const outputFolder = await vscode.window.showOpenDialog({
    canSelectFiles: false,
    canSelectFolders: true,
    canSelectMany: false,
    openLabel: "Choose Generated Output Location",
  });
  if (!outputFolder?.[0]) return;
  launchCliTerminal(folder, [
    "plugin",
    "generate",
    selected[0].fsPath,
    "--target",
    target.value,
    "--out",
    outputFolder[0].fsPath,
  ]);
}

async function chooseWorkspaceFolder(): Promise<vscode.WorkspaceFolder | undefined> {
  const folders = vscode.workspace.workspaceFolders ?? [];
  if (folders.length === 0) {
    void vscode.window.showErrorMessage("Open a Nexa project folder first.");
    return undefined;
  }
  if (folders.length === 1) return folders[0];
  const active = activeWorkspaceFolder();
  const selected = await vscode.window.showQuickPick(
    folders.map((folder) => ({
      label: folder.name,
      description: `${folder.uri.fsPath}${folder === active ? " · Active editor" : ""}`,
      folder,
    })),
    { title: "Choose a Nexa workspace" }
  );
  return selected?.folder;
}

async function choosePlatform(): Promise<string | undefined> {
  const configured = vscode.workspace.getConfiguration("nexa").get<string>("defaultPlatform", "all");
  const options = [
    { label: "iOS and Android", description: "Build or run both native targets", value: "all" },
    { label: "iOS", value: "ios" },
    { label: "Android", value: "android" },
  ];
  const preferred = options.find((option) => option.value === configured);
  const orderedOptions = preferred
    ? [preferred, ...options.filter((option) => option !== preferred)]
    : options;
  const selected = await vscode.window.showQuickPick(
    orderedOptions,
    { title: "Choose native target", placeHolder: `Select a platform (default: ${preferred?.label ?? "iOS and Android"})` }
  );
  return selected?.value;
}

function launchCliTerminal(
  folder: vscode.WorkspaceFolder,
  args: string[],
  prefix = "Nexa"
): vscode.Terminal {
  const terminal = vscode.window.createTerminal({
    name: `${prefix}: ${folder.name}`,
    cwd: folder.uri.fsPath,
  });
  terminal.show();
  const cliPath = resolveCliPath();
  terminal.sendText([cliPath, ...args].map(shellQuote).join(" "), true);
  return terminal;
}

async function runCli(cwd: string, args: string[], title: string): Promise<number> {
  const channel = cliOutput;
  if (!channel) return Promise.resolve(1);
  const cliPath = resolveCliPath();
  channel.clear();
  channel.appendLine(`$ ${[cliPath, ...args].join(" ")}`);
  channel.appendLine("");
  channel.show(true);

  return await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Notification, title, cancellable: true },
    (progress, token) => new Promise<number>((resolve) => {
      const child = spawn(cliPath, args, { cwd, windowsHide: true });
      let settled = false;
      const finish = (code: number): void => {
        if (settled) return;
        settled = true;
        channel.appendLine("");
        channel.appendLine(code === 0 ? "Nexa command completed successfully." : `Nexa command exited with code ${code}.`);
        resolve(code);
      };
      token.onCancellationRequested(() => {
        progress.report({ message: "Stopping Nexa command…" });
        child.kill("SIGTERM");
      });
      child.stdout.on("data", (data: Buffer) => channel.append(data.toString()));
      child.stderr.on("data", (data: Buffer) => channel.append(data.toString()));
      child.on("error", (error) => {
        channel.appendLine(`Could not start Nexa: ${error.message}`);
        finish(1);
      });
      child.on("close", (code) => finish(code ?? 1));
    })
  );
}

function resolveCliPath(): string {
  const suffix = process.platform === "win32" ? ".exe" : "";
  const configuredPath = vscode.workspace.getConfiguration("nexa.cli").get<string>("path")?.trim();
  const packagedPath = extensionRoot
    ? path.join(extensionRoot, "bin", `${process.platform}-${process.arch}`, `nexa${suffix}`)
    : undefined;
  return configuredPath || (packagedPath && fs.existsSync(packagedPath) ? packagedPath : "nexa");
}

function resolveServerPath(context: vscode.ExtensionContext): string {
  const suffix = process.platform === "win32" ? ".exe" : "";
  const bundledPath = context.asAbsolutePath(
    path.join("bin", `${process.platform}-${process.arch}`, `nexa-lsp${suffix}`)
  );
  const configuredPath = vscode.workspace.getConfiguration("nexa.lsp").get<string>("serverPath")?.trim();
  return configuredPath || (fs.existsSync(bundledPath) ? bundledPath : "nexa-lsp");
}

function activeWorkspaceFolder(): vscode.WorkspaceFolder | undefined {
  const document = vscode.window.activeTextEditor?.document;
  return document
    ? vscode.workspace.getWorkspaceFolder(document.uri)
    : vscode.workspace.workspaceFolders?.[0];
}

function activeDevTerminal(): vscode.Terminal | undefined {
  const folder = activeWorkspaceFolder();
  if (folder) {
    return devTerminals.get(folder.uri.toString());
  }
  return devTerminals.values().next().value as vscode.Terminal | undefined;
}

function sendDevShortcut(shortcut: string): void {
  const terminal = activeDevTerminal();
  if (!terminal) {
    void vscode.window.showInformationMessage("Start Nexa Dev in a workspace folder before using dev shortcuts.");
    return;
  }
  terminal.show();
  terminal.sendText(shortcut, false);
}

function updateDevContext(): void {
  const folder = activeWorkspaceFolder();
  const isRunning = folder ? devTerminals.has(folder.uri.toString()) : false;
  void vscode.commands.executeCommand("setContext", "nexa.dev.running", isRunning);
  if (!devStatus) return;
  if (!folder || !fs.existsSync(path.join(folder.uri.fsPath, "nexa.config.nx"))) {
    devStatus.hide();
    return;
  }
  devStatus.text = isRunning ? "$(debug-stop) Nexa Dev" : "$(play) Nexa Dev";
  devStatus.tooltip = isRunning ? `Stop Nexa Dev in ${folder.name}` : `Start Nexa Dev in ${folder.name}`;
  devStatus.command = isRunning ? "nexa.dev.stop" : "nexa.dev.start";
  devStatus.show();
}

function shellQuote(value: string): string {
  if (process.platform === "win32") return `"${value.replaceAll('"', '\\"')}"`;
  return `'${value.replaceAll("'", "'\\''")}'`;
}

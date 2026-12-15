#!/usr/bin/env python3
"""Full-feature portable reload project (Phase 8 Wave 2, Track 2B).

Same measurement markers/shape as tests/portable-large-project.py
(Probe.nx: "Text N" / "Property N"; ProbeFunction.nx: "Function N";
100 load screens, ~10k nodes, 5 warmup + 50 measured via
portable-frame-latency.py token-matched mechanics), but generation
additionally exercises the Wave-1 portable constructs:

- custom components with local (and screen-local) state, inlined
  per instance (ProbeLabel, ProbeCounter, 1000 load-row components)
- styled nodes via Constant::Style (padding/background/cornerRadius
  on layout, fontSize/fontWeight/color on Text)
- string concatenation (ConcatString in actions and in probeValue)
  and interpolation ("Hello, \\(greeting)!") in Text
- Wave-2 additions (ABI 8): FastList over a collection
  (FastList(names) { item, index in ... }), a Bool `when` UI branch
  (enum `when` still fails portable lowering — probed 2026-12-15:
  "optimizer-factored conditional (SelectionScope) cannot lower"),
  and interpolated localized text (Text with comment: and
  Locale.localized("Hello, \\(greeting)!"))

Verify portability before benchmarking with `nexa ota build`
(success = no portable-subset fallback). Markers must stay literal:
"Text 0" renders exactly, "Property 0" is a ProbeLabel prop rendered
exactly by Text(label), probeValue() returns "Function N" + "!".

Usage: portable-full-feature-project.py <project-dir>
"""

import sys
from pathlib import Path

PNG_1X1 = bytes.fromhex(
    "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c489"
    "0000000a49444154789c6360000000020001e221bc330000000049454e44ae426082"
)


def generate(project):
    sources = project / "sources"
    sources.mkdir(exist_ok=True)
    assets = project / "assets" / "images"
    assets.mkdir(parents=True, exist_ok=True)
    (assets / "bench_pixel.png").write_bytes(PNG_1X1)
    (project / "Probe.nx").write_text(
        'import "ProbeFunction.nx"\n'
        # Custom component with local state + styled layout + a prop
        # rendered exactly (Text(label)) and a concat-built sibling.
        "component ProbeLabel(label: String) {\n"
        "    state localCount: Int32 = 0\n"
        '    Column(gap: 8, padding: 12, background: "#E8F0FF", cornerRadius: 12) {\n'
        '        Text(label, fontSize: 17, fontWeight: Bold, color: "#102040")\n'
        '        Text("Local " + "label")\n'
        "        Text(localCount)\n"
        '        Button("Bump") { localCount = localCount + 1 }\n'
        "    }\n"
        "}\n"
        # Custom component with only local state (per-instance slots).
        "component ProbeCounter() {\n"
        "    state counter: Int32 = 0\n"
        '    Column(gap: 6, padding: 10, background: "#FFF3E0", cornerRadius: 10) {\n'
        '        Text("Counter", fontSize: 15, fontWeight: Semibold, color: "#402010")\n'
        "        Text(counter)\n"
        '        Button("Increment") { counter = counter + 1 }\n'
        "    }\n"
        "}\n"
        "screen Probe {\n"
        "    state screenCount: Int32 = 7\n"
        '    Column(gap: 12, padding: 16, background: "#F2F2F7", cornerRadius: 16) {\n'
        '        Text("Text 0", fontSize: 20, fontWeight: Bold, color: flag ? "#BB2244" : "#2555DD")\n'
        '        ProbeLabel(label: "Property 0")\n'
        "        ProbeCounter()\n"
        '        Text("Hello, \\(greeting)!", fontSize: 16, color: "#003300")\n'
        '        Text("Welcome, \\(greeting)!", comment: "Greeting shown at the top of the screen")\n'
        '        Text(Locale.localized("Hello, \\(greeting)!"))\n'
        "        when flag {\n"
        '            true: { Text("Flag on") }\n'
        '            false: { Text("Flag off") }\n'
        "        }\n"
        '        NavigationLink(destination: Rows) { Text("Rows") }\n'
        '        Text(label, color: "#122440")\n'
        '        Button("Go") { selected = names.first(); label = probeValue() }\n'
        '        Button("Join") { label = greeting + ", " + "world" }\n'
        "        Text(count)\n"
        "        Text(screenCount)\n"
        '        Button("ScreenBump") { screenCount = screenCount + 1 }\n'
        '        Button("Toggle flag") { flag = !flag }\n'
        '        NavigationLink(destination: LoadMenu) { Text("Open load") }\n'
        "    }\n"
        "}\n"
    )
    with (project / "Probe.nx").open("a") as probe:
        probe.write("""
screen Rows {
    Column {
        Text(label)
        FastList(names) {
            item, index in
            Button("Pick") {
                Task.launch(executor: TaskExecutor.Main) {
                    try { await Time.sleep(milliseconds: 1) } catch { }
                    label = item; count = index
                }
            }
        }
        FastList(sections: groups) {
            item, index, section in
            Button("Select") {
                Task.launch(executor: TaskExecutor.Main) {
                    try { await Time.sleep(milliseconds: 1) } catch { }
                    label = item; count = index + section
                }
            }
        }.sectionHeader { Text("Group") }
    }
}
""")
    (project / "ProbeFunction.nx").write_text(
        "fn probeValue() -> String {\n"
        '    let base: String = "Function 0"\n'
        '    return base + "!"\n'
        "}\n"
    )
    imports = ['import "Probe.nx"']
    menu = []
    for group in range(100):
        name = f"Load{group:03}"
        route_imports = []
        calls = []
        for offset in range(10):
            component = f"Bench{group:03}_{offset}"
            route_imports.append(f'import "{component}.nx"')
            calls.append(f"        {component}()")
            body = "\n".join(
                f'        Text("{component} item {index}")' for index in range(10)
            )
            (sources / f"{component}.nx").write_text(
                f"component {component}() {{\n"
                f'    Column(gap: 2, padding: 3, background: "#FFFFFF", cornerRadius: 4) {{\n'
                f"{body}\n"
                "    }\n"
                "}\n"
            )
        (sources / f"{name}.nx").write_text(
            "\n".join(route_imports)
            + f"\nscreen {name} {{\n"
            + '    Column(gap: 2, padding: 4, background: "#F9F9F9") {\n'
            + "\n".join(calls)
            + "\n    }\n}\n"
        )
        imports.append(f'import "sources/{name}.nx"')
        menu.append(f'        NavigationLink(destination: {name}) {{ Text("{name}") }}')
    (project / "App.nx").write_text(
        "\n".join(imports)
        + "\nscreen LoadMenu {\n    Column(gap: 2) {\n"
        + "\n".join(menu)
        + "\n    }\n}\n"
        + "app ReloadBenchmark {\n"
        + "    state count: Int32 = 0\n"
        + '    state label: String = "Function 0"\n'
        + '    state greeting: String = "Hello"\n'
        + '    state groups: Array<Array<String>> = [["one"], ["two"]]\n'
        + "    state selected: String? = null\n"
        + "    state flag: Bool = true\n"
        + '    state names: Array<String> = ["ada", "grace", "linus"]\n'
        + "    NavigationStack(root: Probe)\n"
        + "}\n"
    )


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: portable-full-feature-project.py <project-dir>")
    generate(Path(sys.argv[1]))


if __name__ == "__main__":
    main()

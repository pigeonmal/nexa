#!/usr/bin/env python3
"""Generate the pure-portable large reload project (Phase 8 bench variant).

Same shape and measurement markers as tests/hot-reload-frame-latency.py
(Probe.nx carries "Text N" / "Property N"; ProbeFunction.nx carries
"Function N"), but ONLY constructs in the current portable compiler slice:
no custom component declarations, no render-position function calls, no
screen-local state (app-level state only), static asset images via
Image(asset:). The "function" edit mutates a top-level fn invoked from a
Button action that assigns app state rendered by Text; the wrapper taps
that button before the post-case visible-text assertion.

Usage: portable-large-project.py <project-dir>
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
        'screen Probe {\n'
        '    Column(gap: 12) {\n'
        '        Text("Text 0")\n'
        '        Button("Property 0") { count = count + 1 }\n'
        '        Text(label)\n'
        '        Button("Go") { label = probeValue() }\n'
        '        Text(count)\n'
        # NOTE: no Image(asset:) node here. Dev portable lowering passes an
        # empty resource catalog (crates/nexa-cli/src/project.rs,
        # lower_portable_with_declarations), so any asset image makes the
        # baseline unavailable and forces Dev IR (Phase 8 Track 3 finding).
        # Image rendering on the portable path is proven via OTA instead.
        '        NavigationLink(destination: LoadMenu) { Text("Open load") }\n'
        '    }\n'
        '}\n'
    )
    (project / "ProbeFunction.nx").write_text(
        'fn probeValue() -> String { return "Function 0" }\n'
    )
    imports = ['import "Probe.nx"']
    menu = []
    for group in range(100):
        name = f"Load{group:03}"
        # 100 builtin Text nodes inline per load screen: the same ~10k-node
        # type graph as the component-based original, builtins only.
        body = "\n".join(
            f'        Text("Load{group:03} item {index}")' for index in range(100)
        )
        (sources / f"{name}.nx").write_text(
            f"screen {name} {{\n    Column(gap: 2) {{\n{body}\n    }}\n}}\n"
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
        + "    NavigationStack(root: Probe)\n"
        + "}\n"
    )


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: portable-large-project.py <project-dir>")
    generate(Path(sys.argv[1]))


if __name__ == "__main__":
    main()

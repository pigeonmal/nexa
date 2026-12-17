#!/usr/bin/env python3
"""LiveProof project for generated-host Live OTA device verification
(Phase 8D Wave 2, Track 2B).

Writes, into <project-dir>:
- App.nx            baseline v1 (embedded host program): Home with
                    counter + mode ("before") + Increment.
- candidate.nx      candidate v2 source for `nexa ota build --source`:
                    Home gains a Details route, greeting state and
                    interpolated localized text; Details shows the
                    preserved counter, localized greeting, a literal
                    #FF2D95 (pony theme value) block and real
                    PNG/JPEG/WebP images; `mode` is retyped
                    String -> Int32 (7) as in the pony fixtures so a
                    mounted candidate is unmistakable.
- assets/images/{fmt_red.png,fmt_green.jpg,fmt_blue.webp}
                    real 120x120 fixtures (same embedded base64 as
                    tests/image-formats-project.py).
- signing.seed      copy of the pony-effect seed from the emitted
                    fixtures dir; its .pub must be registered in the
                    host config trustedKeys by the caller.

Usage: live-ota-project.py <project-dir> <pony-fixtures-dir>
App name LiveProof; bundle ids come from the caller's nexa.config.nx.
"""

import base64
import importlib.util
import shutil
import sys
from pathlib import Path

_here = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location(
    "image_formats_project", _here / "image-formats-project.py"
)
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)
IMAGES = _mod.IMAGES

BASELINE = '''app LiveProof {
    state counter: Int32 = 0
    state mode: String = "before"

    Column(gap: 12) {
        Text("LiveProof baseline")
        Text(counter)
        Text(mode)
        Button("Increment") { counter = counter + 1 }
    }
}
'''

CANDIDATE = r'''app LiveProof {
    state counter: Int32 = 0
    state mode: Int32 = 7
    state greeting: String = "pony"

    screen Home {
        Column(gap: 12) {
            Text("LiveProof candidate")
            Text(counter)
            Text(mode)
            Text(Locale.localized("Hello, \(greeting)!"))
            Button("Increment") { counter = counter + 1 }
            NavigationLink(destination: Details) {
                Row(gap: 8) {
                    Text("Details", fontSize: 20)
                }
            }
        }
    }

    screen Details {
        Column(gap: 12, padding: 16, background: "#FF2D95") {
            Text("Details screen")
            Text(counter)
            Text(greeting)
            Text(Locale.localized("Hello, \(greeting)!"))
            Row(gap: 8) {
                Image(asset: "fmt_red.png", description: "PNG red", fit: Fill, width: 100, height: 100)
                Image(asset: "fmt_green.jpg", description: "JPEG green", fit: Fill, width: 100, height: 100)
                Image(asset: "fmt_blue.webp", description: "WebP blue", fit: Fill, width: 100, height: 100)
            }
            Text("PNG JPEG WebP")
        }
    }

    NavigationStack(root: Home)
}
'''


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: live-ota-project.py <project-dir> <pony-fixtures-dir>")
    project = Path(sys.argv[1])
    fixtures = Path(sys.argv[2])
    images = project / "assets" / "images"
    images.mkdir(parents=True, exist_ok=True)
    for name, encoded in IMAGES.items():
        (images / name).write_bytes(base64.b64decode(encoded))
    # The shared fmt_red.png fixture is truncated (265 bytes; PIL
    # verify fails and AAPT2 rejects it) — replace with a valid
    # 120x120 solid-red PNG built chunk-by-chunk.
    import struct
    import zlib

    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return (
            struct.pack(">I", len(data))
            + body
            + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)
        )

    width = height = 120
    row = b"\x00" + bytes((255, 0, 0)) * width
    png = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(row * height))
        + chunk(b"IEND", b"")
    )
    (images / "fmt_red.png").write_bytes(png)
    (project / "App.nx").write_text(BASELINE)
    (project / "candidate.nx").write_text(CANDIDATE)
    shutil.copyfile(fixtures / "pony-effect.seed", project / "signing.seed")
    print(f"pub={ (fixtures / 'pony-effect.pub').read_bytes().hex() }")


if __name__ == "__main__":
    main()

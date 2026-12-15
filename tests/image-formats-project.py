#!/usr/bin/env python3
"""Generate a PNG+JPEG+WebP side-by-side Image project (Wave 2 Track 2B).

Writes App.nx (app state + async sleep helper exercised from a
Button) plus assets/images/{fmt_red.png,fmt_green.jpg,fmt_blue.webp}
(120x120 solid red/green/blue with a white centre square, embedded
base64 so no imaging dependency is needed). App name is
ImageFormatsProof; bundle ids come from the scaffolded
nexa.config.nx when run after `nexa create`.
"""

import base64
import sys
from pathlib import Path

IMAGES = {
    "fmt_red.png": "iVBORw0KGgoAAAANSUhEUgAAAHgAAAB4CAIAAAC2BqGFAAABM0lEQVR4nO3dsQ2AMBAEQRtRBwT03xEEdEIVXhHMFPCWVpd73scxWG8L3kDojkVHhI4IHRE6InRE6IjQEaEjQkeEjggdEToidEToiNARoSNCR4SOCB0ROiJ0ROiI0BGhI0JHhI4IHRE6InRE6IjQEaEjQkeEjggdEToidEToiNARoSNCR4SOCB0ROiJ0ROiI0BGhI0JHhI4IHRE6InRE6IjQEaEjQkeEjggdEToidEToiNARoSNCR4SOCB0ROiJ0ROiI0BGhI0JHhI4IHRF6ND56dQYhp+kvGwAAAABJRU5ErkJggg==",
    "fmt_green.jpg": "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/2wBDAQkJCQwLDBgNDRgyIRwhMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjL/wAARCAB4AHgDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwCWiiivmz89CiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKK0dF0W5128e1tXiR1jMhMpIGAQOwPrTjFydkXCEpyUYq7ZnUV13/Cu9X/5+LH/vt/8A4mj/AIV3q/8Az8WP/fb/APxNa/Vqv8p1f2fiv5GcjRXXf8K71f8A5+LH/vt//iawta0W50K8S1unid2jEgMRJGCSO4HpUzo1IK8kZ1cJXpR5pxaRnUUUVmcwUUUUAFFFFABRRRQAUUUUAFdd8O/+Rgn/AOvVv/Q0rka674d/8jBP/wBerf8AoaVthv4sTty//eoep6ZRRRXvH2oV5n8RP+Rgg/69V/8AQ3r0yvM/iJ/yMEH/AF6r/wChvXJjf4R5Wcf7q/VHI0UUV4x8kFFFFABRRRQAUUUUAFFFFABXXfDv/kYJ/wDr1b/0NK5GtHRdaudCvHurVIndozGRKCRgkHsR6VpRmoVFJnThKsaVeM5bJntNFeZ/8LE1f/n3sf8Avh//AIqj/hYmr/8APvY/98P/APFV6v12kfSf2xhe7+49MrzP4if8jBB/16r/AOhvR/wsTV/+fex/74f/AOKrC1rWrnXbxLq6SJHWMRgRAgYBJ7k+tc+JxNOpT5YnDmOY0K9Dkhe9zOooorzjwAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKAP//Z",
    "fmt_blue.webp": "UklGRvoAAABXRUJQVlA4IO4AAABQCgCdASp4AHgAPm02mEikIyKhJJ44AIANiWdu3V/Ffn+A0AH4AYLVICWAMy6Cb5YkBICQEgGXAWSpTfrfjpHaYXOV6jhewpR4pER+zYwjRt96Wa/LEgJAR+AAAP7wHE/2Dv6Dv6Dv9Uz+FW4Yhk6AAJv/fvyKvejaOWe3r93ZZd/Isuj5+1GoYWgT1NQoP0hq0j38764g9HEyqU2TdJoBP+4lljURqKiANYkyoVEA7pIAx5qLfTp37Y0kXo5yVQZfhTtcxLtRZwBUUycTrBXsG54G6QM/Wt5BdjUmjpFhTzXZyXkeBHAsAAAAAAAA",
}

APP = '''async fn napStatus() -> String {
    try {
        await Time.sleep(milliseconds: 300)
    } catch {
    }
    return "awake"
}

app ImageFormatsProof {
    state count: Int32 = 0
    state status: String = "idle"
    screen Main {
        onAppear async {
            try {
                status = await napStatus()
            } catch {
                status = "error"
            }
        }
        Column(gap: 12) {
            Text("Image formats")
            Row(gap: 8) {
                Image(asset: "fmt_red.png", description: "PNG red", fit: Fill, width: 100, height: 100)
                Image(asset: "fmt_green.jpg", description: "JPEG green", fit: Fill, width: 100, height: 100)
                Image(asset: "fmt_blue.webp", description: "WebP blue", fit: Fill, width: 100, height: 100)
            }
            Text("PNG JPEG WebP")
            Text(status)
            Text(count)
            Button("Increment") { count = count + 1 }
            NavigationLink(destination: Detail) { Text("Open detail") }
        }
    }
    screen Detail {
        Column(gap: 12) {
            Text("Detail screen")
            Text(count)
            Button("DetailIncrement") { count = count + 1 }
        }
    }
    NavigationStack(root: Main)
}
'''


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: image-formats-project.py <project-dir>")
    project = Path(sys.argv[1])
    images = project / "assets" / "images"
    images.mkdir(parents=True, exist_ok=True)
    for name, encoded in IMAGES.items():
        (images / name).write_bytes(base64.b64decode(encoded))
    (project / "App.nx").write_text(APP)


if __name__ == "__main__":
    main()

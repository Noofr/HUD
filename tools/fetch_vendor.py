"""Downloads the dashboard's libraries once into ui/vendor/, so the HUD never needs the internet at run time.

    python tools/fetch_vendor.py

esm.sh serves each library as small ES-module files that import each other by absolute path ("/react@18.3.1/...").
This follows those imports, saves every file under ui/vendor/esm/, and rewrites the paths to "/vendor/esm/...".
A new library also needs its licence in ui/vendor/LICENSES.txt.
"""
import json
import re
import sys
import urllib.request
from pathlib import Path

VENDOR = Path(__file__).resolve().parents[1] / "ui" / "vendor"
ESM = "https://esm.sh"
ENTRIES = {   # file the page imports -> esm.sh address
    "react.mjs": "/react@18.3.1",
    "react-dom-client.mjs": "/react-dom@18.3.1/client",
    "paper-shaders.mjs": "/@paper-design/shaders-react@0.0.84?deps=react@18.3.1,react-dom@18.3.1",
}
SPEC = re.compile(r'''(\bfrom\s*|\bimport\s*\(?\s*)(["'])(/[^"']+)\2''')


def get(url: str) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 Chrome/130 claude-hud-vendor"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read()


def local_name(path: str) -> str:
    name = re.sub(r"[?&=,^]", "_", path.lstrip("/"))
    return name if name.endswith((".mjs", ".js")) else name + ".mjs"


def crawl():
    seen, queue, total = {}, [], 0

    def rewrite(text: str) -> str:
        def swap(m):
            path = m.group(3)
            if path not in seen:
                seen[path] = local_name(path); queue.append(path)
            return f'{m.group(1)}{m.group(2)}/vendor/esm/{seen[path]}{m.group(2)}'
        return SPEC.sub(swap, text)

    for name, path in ENTRIES.items():
        (VENDOR / "esm").mkdir(parents=True, exist_ok=True)
        (VENDOR / "esm" / name).write_text(rewrite(get(ESM + path).decode("utf-8")), encoding="utf-8")
    while queue:
        path = queue.pop()
        out = VENDOR / "esm" / seen[path]
        out.parent.mkdir(parents=True, exist_ok=True)
        text = rewrite(get(ESM + path).decode("utf-8"))
        out.write_text(text, encoding="utf-8"); total += len(text)
        print(f"  {len(text):>9,}  {path[:90]}")
    return len(seen), total


def main():
    files, size = crawl()
    (VENDOR / "manifest.json").write_text(json.dumps({
        "react": "18.3.1", "react-dom": "18.3.1", "@paper-design/shaders-react": "0.0.84"}, indent=2), encoding="utf-8")
    print(f"{files} module files, {size / 1e6:.1f} MB")


if __name__ == "__main__":
    sys.exit(main())

"""Publish an immutable, content-addressed shell from the WASM build."""
from hashlib import sha256
import gzip
import json
from pathlib import Path
import shutil
import sys

source = Path(sys.argv[1])
public = Path("../../frontend/public")
out = Path("dist")
# Keep the cascade deterministic and local editor copies out of the bundle.
css = [Path(name) for name in (
    "base.css", "account.css", "collections.css", "downloads.css", "errors.css", "library.css",
    "listen.css", "offline.css", "player.css", "settings.css", "subscriptions.css",
    "glass.css",
)]
(source / "app.css").write_text("\n".join(p.read_text() for p in css))
digest = sha256()
for path in [Path("index.html"), Path("error.svg"), *sorted(source.iterdir()), *sorted(public.iterdir())]:
    if path.is_file():
        digest.update(path.name.encode())
        digest.update(sha256(path.read_bytes()).digest())
version = digest.hexdigest()[:20]
assets = out / "assets" / version
assets.mkdir(parents=True, exist_ok=True)
for path in source.iterdir():
    if path.is_file():
        shutil.copyfile(path, assets / path.name)
        if path.suffix in (".wasm", ".js", ".css"):
            (assets / (path.name + ".gz")).write_bytes(gzip.compress(path.read_bytes(), compresslevel=6, mtime=0))
for path in public.iterdir():
    if path.suffix in (".png", ".svg", ".webmanifest"):
        shutil.copyfile(path, out / path.name)
manifest = ["/", "/offline", "/logo-mark.png", "/favicon.svg"]
manifest.extend("/" + str(p.relative_to(out)) for p in sorted(assets.iterdir()) if p.is_file() and p.suffix != ".gz")
(out / "offline-shell.json").write_text(json.dumps(dict(version=version, assets=manifest)))
(out / "offline-sw.js").write_text((public / "offline-sw.js").read_text().replace("__YTMDL_SHELL_VERSION__",version))
index = Path("index.html").read_text().replace("VERSION", version)
(out / "index.tmp").write_text(index.replace("ERROR_ART", Path("error.svg").read_text()))
(out / "index.tmp").replace(out / "index.html")
print(f"Built {out.resolve()} ({version})")

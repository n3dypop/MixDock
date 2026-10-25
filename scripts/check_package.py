"""Check the actual release ZIP, including private compiler paths inside binaries."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import zipfile

REQUIRED = {
    "mixdock.exe", "mixdock-vst-worker.exe", "README.md", "LICENSE", "NOTICE", "BUILD.json",
    "THIRD-PARTY-NOTICES.txt", "THIRD-PARTY-SOURCES.json",
    "assets/fonts/Inter-OFL.txt", "assets/fonts/NotoSansJP-OFL.txt", "assets/licenses/MPL-2.0.txt",
    "docs/usage.md", "docs/releasing.md",
}


def check(archive):
    checksum = Path(str(archive) + ".sha256").read_text(encoding="ascii").split()[0]
    if hashlib.sha256(archive.read_bytes()).hexdigest() != checksum:
        raise ValueError("Archive checksum mismatch")
    with zipfile.ZipFile(archive) as z:
        files = {}
        for entry in z.infolist():
            if entry.is_dir():
                continue
            path = PurePosixPath(entry.filename.replace("\\", "/"))
            if path.is_absolute() or ".." in path.parts or len(path.parts) < 2:
                raise ValueError("Unexpected archive path")
            relative = PurePosixPath(*path.parts[1:]).as_posix()
            if relative not in REQUIRED or relative in files:
                raise ValueError(f"Unexpected or duplicate archive entry: {relative}")
            files[relative] = z.read(entry)
        if set(files) != REQUIRED:
            raise ValueError(f"Missing archive entries: {sorted(REQUIRED - set(files))}")
        private = re.compile(r"(?i)[A-Z]:[\\/](?:Users|Documents and Settings)[\\/]")
        for name, data in files.items():
            if name.endswith(".exe"):
                if not data.startswith(b"MZ"):
                    raise ValueError(f"Not a Windows executable: {name}")
                strings = [data.decode("latin-1"), data.decode("utf-16-le", errors="ignore"),
                           data[1:].decode("utf-16-le", errors="ignore")]
                if any(private.search(text) for text in strings):
                    raise ValueError(f"Private compiler path embedded in {name}; rebuild with path remapping")
            else:
                text = data.decode("utf-8-sig")
                if private.search(text):
                    raise ValueError(f"Private path in {name}")
        build = json.loads(files["BUILD.json"].decode("utf-8-sig"))
        if build["target"] != "x86_64-pc-windows-msvc" or build["vendor_binaries_included"]:
            raise ValueError("Unexpected build manifest")
        sources = json.loads(files["THIRD-PARTY-SOURCES.json"])
        mpl = [p for p in sources["packages"] if p["license"] == "MPL-2.0"]
        if not mpl or not all(p["source"].startswith("https://static.crates.io/crates/")
                              and len(p["sha256"]) == 64 for p in mpl):
            raise ValueError("MPL source availability records are incomplete")
    print(f"Release archive checks passed: {len(files)} files; checksums, notices and binary paths checked")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    check(parser.parse_args().archive)

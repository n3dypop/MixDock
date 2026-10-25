"""Generate release notices from the locked Windows dependency graph; no network I/O.

Run after cargo build/fetch. Missing license text or an unreviewed license fails
the release rather than silently producing an incomplete attribution file.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
REVIEWED = {
    "MIT OR Apache-2.0", "0BSD OR MIT OR Apache-2.0", "Apache-2.0 OR MIT",
    "MIT/Apache-2.0", "Zlib OR Apache-2.0 OR MIT", "Unlicense OR MIT", "MIT",
    "BSL-1.0", "Apache-2.0", "MIT OR Apache-2.0 OR Zlib", "Apache-2.0 AND MIT",
    "(Apache-2.0 OR MIT) AND BSD-3-Clause",
    "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0", "Zlib", "ISC",
    "MIT OR Zlib OR Apache-2.0", "BSD-3-Clause OR Apache-2.0", "Apache-2.0/MIT",
    "Apache-2.0 OR GPL-2.0-only", "MPL-2.0",
    "(MIT OR Apache-2.0) AND Unicode-3.0", "MIT AND BSD-3-Clause AND ISC",
    "BSD-2-Clause OR Apache-2.0 OR MIT",
}


def run(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True, encoding="utf-8")


def generate(target, output):
    metadata = json.loads(run("cargo", "metadata", "--locked", "--offline",
                              "--filter-platform", target, "--format-version", "1"))
    reachable = {node["id"] for node in metadata["resolve"]["nodes"]}
    checksums = {(p["name"], p["version"]): p.get("checksum") for p in
                 tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]}
    overrides = json.loads((ROOT / "assets/licenses/overrides.json").read_text(encoding="utf-8"))
    sections = ["MixDock third-party notices\n\n"
                "Includes the locked target graph and build-time dependencies. For OR\n"
                "expressions, distribution uses MIT, Apache-2.0, BSD or Zlib where offered;\n"
                "the GPL alternative in option-ext is not selected. AND terms all apply.\n"
                "Dependencies are unmodified. Source archives and their SHA-256 checksums\n"
                "are listed in THIRD-PARTY-SOURCES.json. In particular, recipients can\n"
                "obtain the exact MPL-covered Symphonia source at those URLs.\n"]
    sources = []
    for p in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
        if p["id"] not in reachable or not p["source"]:
            continue
        if not p["source"].startswith("registry+"):
            raise ValueError(f"Review non-registry source: {p['name']}")
        if p["license"] not in REVIEWED:
            raise ValueError(f"Review license: {p['name']} {p['license']}")
        directory = Path(p["manifest_path"]).parent
        texts = []
        for path in sorted(directory.rglob("*")):
            if path.is_file() and path.name.lower().startswith(
                    ("license", "licence", "copying", "notice", "copyright")):
                texts.append((path.relative_to(directory).as_posix(),
                              path.read_text(encoding="utf-8-sig")))
        key = f"{p['name']}@{p['version']}"
        for extra in overrides.get(key, []):
            path = ROOT / "assets/licenses" / extra["file"]
            text = path.read_text(encoding="utf-8")
            if hashlib.sha256(path.read_bytes()).hexdigest() != extra["sha256"]:
                raise ValueError(f"Changed reviewed license: {path.name}")
            texts.append((extra["source"], text))
        # Font licenses in this crate use historical filenames, not LICENSE*.
        if p["name"] == "epaint_default_fonts":
            for path in sorted((directory / "fonts").glob("*.txt")):
                texts.append((f"fonts/{path.name}", path.read_text(encoding="utf-8")))
        if p["name"] == "vst-audio-worker-sys":
            header = (directory / "src/vst2.rs").read_text(encoding="utf-8").split("#![", 1)[0]
            if "BSD-3-Clause" not in header or "Redistribution" not in header:
                raise ValueError("Review VST2 ABI attribution")
            texts.append(("src/vst2.rs license header", header))
        if not texts:
            raise ValueError(f"Missing license text: {key}")
        checksum = checksums.get((p["name"], p["version"]))
        if not checksum:
            raise ValueError(f"Missing locked checksum: {key}")
        sources.append({"name": p["name"], "version": p["version"], "license": p["license"],
                        "source": f"https://static.crates.io/crates/{p['name']}/{p['name']}-{p['version']}.crate",
                        "sha256": checksum})
        sections.append(f"\n{'=' * 72}\n{key}\nLicense: {p['license']}\n"
                        f"Source: {sources[-1]['source']}\n")
        for name, text in texts:
            sections.append(f"\n--- {name} ---\n{text.rstrip()}\n")
    sysroot = Path(run("rustc", "--print", "sysroot").strip())
    rust_licenses = sysroot / "share/doc/rust/licenses"
    if not rust_licenses.is_dir():
        raise ValueError("Rust toolchain license directory is missing")
    sections.append(f"\n{'=' * 72}\nRust standard library / compiler support\n{run('rustc', '--version')}")
    for path in sorted(rust_licenses.iterdir()):
        if path.is_file():
            sections.append(f"\n--- {path.name} ---\n{path.read_text(encoding='utf-8')}\n")
    output.mkdir(parents=True, exist_ok=True)
    (output / "THIRD-PARTY-NOTICES.txt").write_text("".join(sections), encoding="utf-8")
    (output / "THIRD-PARTY-SOURCES.json").write_text(
        json.dumps({"target": target, "packages": sources}, indent=2) + "\n", encoding="utf-8")
    print(f"Notices generated for {len(sources)} locked packages ({target})")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", default="x86_64-pc-windows-msvc")
    parser.add_argument("--output", type=Path, default=ROOT / "target/legal")
    args = parser.parse_args()
    generate(args.target, args.output)

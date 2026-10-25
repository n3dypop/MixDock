# Building and releasing

Only Windows x64 is currently supported. Build with Rust 1.99 or newer, the
Windows MSVC C++ build tools, PowerShell and Python 3.11 or newer.

## Local build

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
cargo fetch --locked --target x86_64-pc-windows-msvc
./scripts/package.ps1
```

The package script builds both executables for `x86_64-pc-windows-msvc` and
writes a ZIP and SHA-256 checksum to `dist`. It includes usage documents,
LICENSE/NOTICE, font/MPL notices, full dependency notices, source archive links
and a build manifest. Dependency versions are locked by Cargo.lock.

Use `-OutputDirectory` for another destination and `-Python` for an explicit
Python executable. An existing ZIP is never overwritten. `-SkipBuild` packages
already-built target-specific release files and is not used by CI. Custom
compiler flags use CARGO_ENCODED_RUSTFLAGS so path-remapping flags can be added
without losing them. Packages are unsigned and contain no Yamaha binaries or
user plugins.

## GitHub Actions

Pushes, pull requests and manual CI runs check formatting, Clippy and unit tests,
then build and upload the Windows ZIP and checksum as a 14-day artifact. Hardware
tests remain opt-in. No Yamaha installation or real keyboard/audio I/O is needed.

To release, update the workspace version in Cargo.toml, commit the changes, and
push the matching version tag, such as `v0.1.0`. The Release workflow can also
be run manually with an existing tag. It verifies the version and tagged
revision, builds that source, and creates a draft release with both files.
Review its contents and notes, then publish the draft in GitHub. An existing
release is not overwritten automatically.

Official actions are pinned to commit hashes. Only the release job receives
write permission; no personal token is required. The build matrix identifies
runner, platform and target explicitly. Add another platform only after its
native backend and packaging are implemented.

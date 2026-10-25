# MixDock

MixDock is a Windows app for Yamaha ZG01 controls, VST2/VST3 hosting and
shortcut-triggered sound playback. It supports Japanese and English and
includes gain, noise gate, compressor, limiter, three-band EQ and polarity
filters without requiring plugins.

## Install

1. Download the Windows x64 ZIP from this repository's Releases page.
2. Extract it and keep `mixdock.exe` and `mixdock-vst-worker.exe` together.
3. Run `mixdock.exe`. If Windows reports a missing C++ runtime, install the
   Microsoft Visual C++ x64 runtime.

Windows 10 or later (x64) is required. For ZG01 management, install Yamaha
TOOLS for ZG 2.0.0 separately, including ZG Controller 2.0.0.32,
MemAPI_ZG01.dll 2.0.0.21 and Yamaha Steinberg USB Driver 2.1.6. Other DLL
versions are rejected. VST plugins are optional and supplied by the user.
Releases are currently unsigned.

## Use

- **Audio & VST:** choose input/output devices, add filters and start the route.
  Hard bypass skips every filter. Enable device sharing to use the same output
  for the audio route and soundboard.
- **ZG01:** select the supported DLL, inspect it and connect. Edits preview
  immediately; Save accepts them and Revert restores the previous values.
- **Soundboard:** add a file, choose an output and assign a shortcut. An optional
  push-to-talk key stays held during playback. Enable shortcuts explicitly.

See the [user guide](docs/usage.md) for controls and limitations. Change the
interface language in the header; fonts work offline.

## Build

Use Rust 1.99 or newer with Windows MSVC C++ build tools:

```powershell
cargo build --locked --release --workspace
```

Both executables are written to `target/release`. For portable ZIP packaging
and GitHub Actions, see [building and releasing](docs/releasing.md).

## License

MixDock is licensed under [MIT](LICENSE). Third-party notices are in [NOTICE](NOTICE)
and included with release packages. Yamaha software and plugins are not bundled.
MixDock is independent of Yamaha and Steinberg.

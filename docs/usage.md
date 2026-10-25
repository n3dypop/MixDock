# User guide

## Audio routing

1. On Audio & VST, select the capture and render devices.
2. Select a sample rate and processing block size. Smaller blocks can reduce
   buffering but require more processing capacity.
3. Add built-in filters or browse to VST2/VST3 plugins. Enable, reorder or remove
   slots to set the processing chain.
4. Choose a route mode and select Start route. Stop the route before changing
   its devices, processing mode or filter settings; edits apply on the next start.

| Mode | Behavior |
| --- | --- |
| Hard bypass | Copies audio directly without calling filters or plugin workers |
| Compensated bypass | Bypasses processing while keeping the filtered route's delay |
| Filtered | Processes enabled built-in and VST slots in order |

Exclusive WASAPI is the default. Enable device sharing before starting the
route to allow soundboard or other playback on the same output. Shared mode
uses Windows mixing and at least a 20 ms buffer. It can add latency. Actual
round-trip latency depends on the devices, drivers and processing chain.
Route and filter telemetry helps identify processing delays and bottlenecks.

### Built-in filters

Built-in filters need no plugin files. The initial chain is empty. Enter exact
values in numeric fields or use the sliders; changing a value requires a route
restart to take effect.

| Filter | Defaults | Controls |
| --- | --- | --- |
| Gain | 0 dB | −30 to +30 dB |
| Noise gate | Open −26 dB, close −32 dB; attack 25, hold 200, release 150 ms | Thresholds −96 to 0 dB; close ≤ open; times 0–10000 ms |
| Compressor | −18 dB, 10:1, attack 6 ms, release 60 ms, output 0 dB | Threshold −60 to 0 dB; ratio 1–32; attack 1–500 ms; release 1–1000 ms; output ±32 dB |
| Limiter | −6 dB, release 60 ms | Threshold −60 to 0 dB; release 1–1000 ms; sample-peak limiting without lookahead |
| 3-band EQ | All 0 dB | Each ±20 dB; 200 Hz low shelf, 1 kHz bell, 5 kHz high shelf |
| Invert polarity | Enabled when added | Inverts all channels |

The limiter is not a true-peak limiter. Final output is limited to ±1.
Plugins run native code in separate workers; use plugins you trust.

## ZG01 controls

Install the supported Yamaha software listed in README, then select its
MemAPI_ZG01.dll on the ZG01 page. Inspect the DLL and select Connect. Connect
only one ZG01 and use one MixDock editing session at a time. Catalogue browsing
works without hardware; live editing requires an actual device reply.

| Category | Controls |
| --- | --- |
| Mic settings | Input, gate, compressor, four-band EQ, limiter |
| Mic effects | Assignments, voice changer, radio/tremolo, reverb, tone, SE, echo |
| Game effects | Assignments, 3D chat, surround, focus, ten-band EQ |
| Headphone monitor | Monitor mix and four-band EQ |
| Streaming mixer | Mic, voice, game and output/preview levels |
| Device | HDMI and LED brightness |
| Advanced | Internal/legacy fields, state and backups; some may not support live editing |

Search by Japanese/English labels, vendor identifier or numeric ID. Select a
parameter to read its current value. Use its switch, fader, slider or numeric
field to edit it. Faders also support arrow keys, Page Up/Down and Home/End.
Values use the displayed raw range; do not assume dB/Hz when no unit is shown.
Reset selects the catalogue default. Offline controls edit local drafts only.

Connected edits preview immediately and remain provisional:

- **Save changes** verifies the pending values and accepts them as the next
  editing baseline. Wait for current operations to finish before saving.
- **Revert changes** restores the values from before the unsaved edits.
- Disconnect, reload and normal exit restore unsaved changes. After an
  interrupted exit, reconnect the same device to restore them. Unplugged
  hardware cannot be restored until it is connected again.
- If a change cannot be confirmed, use Retry or Revert before saving.

Mic effects have two banks and game effects have three. The bank selector
chooses which bank to edit, rather than activating its effect button.
Save confirms edits in MixDock; it does not control the firmware's own
nonvolatile-storage timing or guarantee recovery during a power failure.
Recovery records are stored under `%LOCALAPPDATA%/MixDock`.

## Soundboard

1. Add a sound, choose a WAV (PCM), MP3, FLAC or OGG/Vorbis file and select an
   output device. Mono/stereo files at 8–384 kHz are supported; decoded audio is
   limited to 256 MiB.
2. Set volume and a shortcut using a letter, digit, Space or F1–F24 except F12,
   optionally with Ctrl/Alt/Shift. Duplicate or unavailable shortcuts are reported.
3. Optionally choose a different non-modifier push-to-talk key and lead/tail
   delays. Set the same PTT key in the game.
4. Test with Play, then enable global shortcuts. Save sounds to keep the settings.

PTT is pressed after decoding and opening the device, held through playback
and buffer draining, then released after the tail delay. Stop, replacement,
errors and normal shutdown release keys pressed by MixDock. Starting another
sound stops the previous sound first. Avoid manually sharing the PTT key during
playback. Some games or permission differences reject synthesized key input.

Choose an output that actually feeds the game's VC capture path. Playing only
to headphones does not inject sound into its microphone. Enable shared mode
in the audio route when both features use the same output; an exclusive route
can prevent other streams from opening it.

Shortcut registrations start disabled and are disabled again when settings
change. Saved file paths, outputs, volume, shortcuts and PTT timings are stored
in `%LOCALAPPDATA%/MixDock/soundboard.json`; playback and registrations are not
restored automatically.

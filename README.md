# yabridge-wine-fix

[![Build packages](https://github.com/cp1975-byte/yabridge-wine-fix/actions/workflows/release.yml/badge.svg)](https://github.com/cp1975-byte/yabridge-wine-fix/actions/workflows/release.yml)

**Unofficial fork** of [yabridge](https://github.com/robbert-vdh/yabridge) by
Robbert van der Helm. It fixes plugin windows on **Wine 9.22 and newer**
(Wine 10, 11 and 12), and ships **WinVST Bridge**, a graphical app to set up
your Windows plugins. It comes as ready-to-install `.deb`, `.rpm` and Arch
packages.

> [!NOTE]
> This is not the official yabridge project. For the original, its issue
> tracker and its Discord, go to <https://github.com/robbert-vdh/yabridge>.
> Please report problems with this fork here, not upstream.

## What's new

| Version | Changes |
|---|---|
| **5.1.1-4** | WinVST Bridge explains how to keep **drum machine and sequencer displays in time with the sound** in REAPER, and can add a "REAPER (low latency)" launcher. See [Plugin displays in time with the sound](#plugin-displays-in-time-with-the-sound-reaper). |
| **5.1.1-3** | Plugins you resize by **dragging a corner of their editor** (Roland Cloud TR-707, TR-808 and others) can be resized again. Tested in REAPER 7 with the TR-707 VST3 on Wine 12.0-rc3 Staging: from 400×233 to 896×521 and back. |
| **5.1.1-2** | The VST3 size check no longer snaps the editor back when the host resizes it. VST3 plugins that resize their own window now get the host to follow. Plugins repaint after being shown or resized, so no more black areas. |
| **5.1.1-1** | First release: plugin windows work on Wine 9.22 and newer (mouse clicks in the right place, menus where they belong, no blank editors after reopening), WinVST Bridge app, `.deb`, `.rpm` and Arch packages. |

The full list is in [`CHANGELOG.md`](CHANGELOG.md).

## What is fixed

Since Wine 9.22, Wine manages windows more strictly. Older yabridge builds then
show offset mouse clicks, menus and tooltips in the wrong place, black or
wrongly sized editors, and blank editors after closing and reopening a plugin.
The fix is in `src/wine-host/editor.cpp`, the part of yabridge that acts as a
small window manager for the embedded plugin window:

| Problem | Fix |
|---|---|
| Wine was told the **DAW window's size** (or 0×0), not the plugin's | Send the Wine window's own size |
| Only one surrounding window was watched for moves, so after moving the DAW, **clicks were offset** and **menus opened in the old place** | Watch every ancestor window up to the window manager frame, and always send the absolute position |
| Wine's resize requests got **no reply** (ICCCM 4.1.5), so Wine believed it was at screen position 0,0 | Answer every request with a synthetic `ConfigureNotify` |
| Hidden windows were never marked **Withdrawn**, so reopened editors could stay blank | Set `WM_STATE` to Withdrawn on unmap |
| Position was not re-checked when the mouse entered the editor | Re-check (deduplicated) on `EnterNotify` |
| 16-bit unsigned pointer maths broke with windows dragged past the top/left edge | Signed 32-bit maths |
| `_NET_ACTIVE_WINDOW` was read without a length check | Check it |
| Plugins resized by **dragging a corner** (Roland Cloud TR-707, TR-808…) jumped back to their old size, because Wine sent `WM_MOUSELEAVE` while the plugin still held the mouse | Hold `WM_MOUSELEAVE` back while the plugin has the mouse captured, like Windows |
| The VST3 size check **snapped the editor back** whenever the host resized it, so plugins couldn't be resized | Only correct sizes right after yabridge's own resize, and rate-limit it |
| A VST3 plugin that resized its own window stayed **cut off**, because the host never heard about it | Ask the host to resize the editor |
| Parts of an editor stayed **black** after a resize | Ask the plugin to repaint after showing or resizing |

The full diff is in [`patches/wine-editor-fix.patch`](patches/wine-editor-fix.patch).
Notes on how each value was derived are in [`docs/wine-fix-notes.md`](docs/wine-fix-notes.md).

## Install

Install Wine first (WineHQ `winehq-stable` or `winehq-staging`, or your
distro's `wine`). Then download the package for your distro from the
[Releases](https://github.com/cp1975-byte/yabridge-wine-fix/releases) page:

| Distro | Package | Command |
|---|---|---|
| Ubuntu, Linux Mint, Debian, Pop!_OS | `.deb` | `sudo apt install ./yabridge-wine-fix_*_amd64.deb` |
| Fedora, openSUSE, Nobara | `.rpm` | `sudo dnf install ./yabridge-wine-fix-*.x86_64.rpm` |
| Arch, Manjaro, EndeavourOS | `.pkg.tar.zst` | `sudo pacman -U yabridge-wine-fix-*-x86_64.pkg.tar.zst` |
| Anything else | `.tar.gz` | unpack, then copy the `yabridge` folder to `~/.local/share/yabridge` |

> [!IMPORTANT]
> Update by installing the newest package over the old one. The package's
> files in `/usr/bin` are used before any copy in `~/.local/share/yabridge`,
> so an older package hides a newer manual install.

The package replaces any other yabridge package. It installs `yabridge-host.exe`,
`yabridgectl` and `winvst-bridge` to `/usr/bin`, and the yabridge libraries to
`/usr/lib`.

## Use

1. Install your Windows plugin with Wine as usual: `wine PluginInstaller.exe`.
2. Open **WinVST Bridge** from your app menu.
3. On the **Plugins** tab, press **Scan everything** to find every plugin in
   your Wine prefix, then **Add folder(s) to the list**.
4. Press **Set up plugins**.
5. Point your DAW at `~/.vst/yabridge` (VST2), `~/.vst3/yabridge` (VST3) and
   `~/.clap/yabridge` (CLAP), then rescan plugins in the DAW.

`yabridgectl` works exactly as described in the
[upstream yabridge README](https://github.com/robbert-vdh/yabridge#readme), and
both tools share the same settings file.

## Plugin displays in time with the sound (REAPER)

Step lights, playheads and meters in plugins like the Roland Cloud TR-808 are
drawn from the audio the plugin is processing. With REAPER's defaults on
PipeWire, the TR-808's step light ran **310 ms ahead** of the sound and skipped
about 1 step in 5. yabridge isn't the cause (the plugin repaints every 50 ms).
Two REAPER settings are:

1. **Anticipative FX processing** computes plugins ahead of time. Right-click
   the track > *Track performance options* > *Prevent anticipative FX*, or turn
   off *Anticipative FX processing* in *Preferences > Audio > Buffering*.
2. **Audio latency**: through PipeWire's PulseAudio layer REAPER got about
   150 ms of latency and handled audio only about 12 times per second. Start
   REAPER with `PULSE_LATENCY_MSEC=15` (WinVST Bridge > *Settings* can add a
   *REAPER (low latency)* launcher to your app menu).

With both: about **30 ms**, and **no skipped steps** (measured, 118 of 118
steps).

## WinVST Bridge

A small Rust ([egui](https://github.com/emilk/egui)) app in [`winvst-bridge/`](winvst-bridge):

- **Plugins** – manage plugin folders, scan the whole Wine C: drive, set up and
  prune plugins (the same rules as `yabridgectl sync`).
- **Fix for new Wine** – shows your Wine version, whether the installed yabridge
  has the window fix, and can apply the fix to a yabridge source tree and build it.
- **Per-plugin options** – edit `yabridge.toml` compatibility options.
- **Settings** – yabridge location, VST2 location, ignored paths, and a Wine self-test.

## Building from source

Build dependencies and steps are the same as
[upstream](https://github.com/robbert-vdh/yabridge#building), plus:

```shell
meson setup build --buildtype=release --cross-file=cross-wine.conf --unity=on --unity-size=1000
ninja -C build
cargo build --release                                       # yabridgectl
cargo build --release --manifest-path winvst-bridge/Cargo.toml  # WinVST Bridge
VERSION=5.1.1 RELEASE=1 nfpm pkg -f packaging/nfpm.yaml -p deb -t dist/
```

Build dependencies on Ubuntu/Mint: `meson ninja-build g++ pkg-config libxcb1-dev
libdbus-1-dev wine-stable-dev` (or `wine-staging-dev`).

## License and credits

yabridge is © 2020-2026 Robbert van der Helm and contributors, licensed under the
[GNU GPL v3 or later](COPYING). This fork and WinVST Bridge use the same license.
If yabridge is useful to you, consider supporting the original author:
<https://liberapay.com/robbert-vdh>.

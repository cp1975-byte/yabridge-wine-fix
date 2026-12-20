# Notes on the Wine 9.22+ editor fix

Line numbers refer to the **original** yabridge `master` sources this fork
started from (before the patch). Rows marked "Fix" describe the new behaviour.

## A. Why plugin GUIs misbehave on current Wine (Wine 9.22, 10.x, 11.x)

The Wine host embeds the plugin's Win32 window into the DAW's X11 window and has
to *pretend to be a window manager* for it (`src/wine-host/editor.cpp`).
Modern Wine tracks window state much more strictly (it waits for the WM's
answers), so every place where yabridge's "fake window manager" is incomplete
shows up as a GUI bug:

| # | Problem in the original code | Where | Symptom | Fix |
|---|---|---|---|---|
| 1 | The synthetic `ConfigureNotify` sent to Wine carries the **parent window's size** (`parent_window_config_.width/height`), and **0x0** when only the host window had sent an event so far | editor.cpp:615-650 | Wine resizes the plugin window to the wrong size; JUCE/VSTGUI layout and clipping break, black areas | send the Wine window's **own** geometry (`xcb_get_geometry(wine_window_)`) |
| 2 | Position is assembled from relative/synthetic pieces of host + parent events; only `host_window_` (found by `WM_WINDOW_ROLE`, else the direct parent) is watched for moves | editor.cpp:576-634, 1049-1084 | after moving the DAW window, **clicks land offset** and **menus/tooltips open in the old place** | listen to **every ancestor** up to the WM frame and always send the absolute position from `xcb_translate_coordinates(wine_window_ → root)` |
| 3 | `ConfigureRequest` is answered by moving the window but **no synthetic `ConfigureNotify`** follows (ICCCM 4.1.5); Wine then only gets the server's real event with relative `0,0` coordinates | editor.cpp:660-676 | Wine believes its window is at screen 0,0 after every resize | answer each request with a synthetic event |
| 4 | `WM_STATE` is set to Normal on map but **never to Withdrawn on unmap** | editor.cpp:684-701 | hiding/reshowing an editor (Ardour, Bitwig, REAPER FX chain) leaves a blank or dead GUI | `UnmapNotify` → `WM_STATE = 0` |
| 5 | Comment says coordinates are refreshed when the mouse enters, the code never does it | editor.cpp:557-561, 710-742 | stale offsets in hosts/XWayland that don't report moves | refresh (deduplicated) on `EnterNotify` |
| 6 | Pointer math in `uint16_t` | editor.cpp:1003-1006 | focus handling breaks with the window dragged off the top/left of the screen | `int32_t` |
| 7 | `_NET_ACTIVE_WINDOW` value read without checking its length | editor.cpp:1042-1043 | possible garbage read / crash when no window is active | length check |

The changes are marked `WINE-FIX` in `src/wine-host/editor.{h,cpp}`
and collected in `patches/wine-editor-fix.patch` (applies with
`patch -p1` to the archive's source; dry-run verified).

Built and smoke-tested with Wine 12.0-rc2 (staging) on Linux Mint 22.3:
`yabridge-host.exe` starts and prints its usage line. Reports from real
plugin/DAW combinations are welcome in the issue tracker.

## B. Values and rules from the source (used by the app)

| Rule / value | Value | Source |
|---|---|---|
| ConfigureNotify sent to Wine: size | Wine window's own geometry (fix; original used parent size) | editor.cpp:621-622 |
| Ancestor event mask (fix) | StructureNotify | editor.cpp:57 (host mask reused) |
| Wrapper event mask (fix) | SubstructureRedirect, StructureNotify, **SubstructureNotify**, KeyPress, KeyRelease | editor.cpp:79-81 |
| WM_STATE normal / withdrawn | 1 / 0 | editor.cpp:111, ICCCM |
| Idle timer id | 1337 | editor.cpp:51 |
| Default editor frame rate | 60 Hz | README compat table `frame_rate` |
| Process DPI awareness | SYSTEM_AWARE | host.cpp:95 |
| Wayland disabled for host | `WAYLAND_DISPLAY` removed | plugin/utils.cpp:81, yabridgectl util.rs |
| VST2 entry points | `VSTPluginMain`, `main` | yabridgectl files.rs:579 |
| VST3 entry point | `GetPluginFactory` | files.rs:580 |
| CLAP entry point | `clap_entry` | files.rs:582 |
| Config file | `$XDG_CONFIG_HOME/yabridgectl/config.toml` | config.rs:33-36 |
| Config keys | `yabridge_home`, `plugin_dirs`, `vst2_location` (`centralized`/`inline`), `no_verify`, `blacklist`, `last_known_config` | config.rs:71-97 |
| VST2 home | `$LXVST_PATH` or `$VST_PATH` first entry + `/yabridge`, else `~/.vst/yabridge` | config.rs:366-375 |
| VST3 home | `$VST3_PATH` first entry + `/yabridge`, else `~/.vst3/yabridge` | config.rs:381-388 |
| CLAP home | `$CLAP_PATH` first entry + `/yabridge`, else `~/.clap/yabridge` | config.rs:394-401 |
| Chainloader names | `libyabridge-chainloader-{vst2,vst3,clap}.so` | config.rs:39-43 |
| Host names | `yabridge-host.exe`, `yabridge-host-32.exe` (+ `.so`) | config.rs:45-49 |
| Library search dirs | /usr/lib, /usr/lib/x86_64-linux-gnu, /usr/lib64, /usr/local/lib, /usr/local/lib/x86_64-linux-gnu, /usr/local/lib64, `~/.local/share/yabridge` | config.rs:228-240 |
| VST2 centralized sync | copy chainloader → `<home>/<subdir>/<name>.so`, symlink `.dll` next to it | actions.rs:399-447 |
| VST2 inline sync | copy chainloader → `<plugin>.so` | actions.rs:448-464 |
| VST3 sync | merged bundle `<home>/<subdir>/<Name>.vst3/Contents/x86_64-linux/<Name>.so` (i386-linux for 32-bit chainloader) + symlink Windows module into `Contents/x86_64-win` or `x86-win`, symlink `Resources`, rewrite `moduleinfo.json` | actions.rs:471-592, files.rs:255-322 |
| CLAP sync | copy chainloader → `<name>.clap`, symlink Windows file → `<name>.clap-win` | actions.rs:593-651 |
| Skip unchanged copies | hash of file content equal → not copied (unless force) | actions.rs:870-918 |
| UID byte-order rewrite | swap bytes [0..4] reversed, [4,5] swapped, [6,7] swapped | vst3_moduleinfo.rs:113-129 |
| Orphans | unknown `.dll/.so` in VST2 home, `.clap/.clap-win/.so` in CLAP home, unknown bundles/files in VST3 home; removed with prune, empty parents removed | actions.rs:690-828 |
| Scan warning threshold | 100 000 files | files.rs:525 |
| Wine check | run `yabridge-host.exe`, success if stderr has a line starting `Usage: yabridge-` | util.rs:38, 365-484 |
| Wine breakage | Wine ≥ 9.22 breaks yabridge 5.1.1 and older | README.md:596, CHANGELOG |
| Compat options | `group`, `disable_pipes`, `editor_disable_host_scaling`, `editor_force_dnd`, `frame_rate`, `hide_daw`, `vst3_prefer_32bit` | README.md:351-359, configuration.h |
| Removed options | `editor_xembed`, `editor_coordinate_hack` | CHANGELOG |
| Build | `meson setup build --buildtype=release --cross-file=cross-wine.conf --unity=on --unity-size=1000` then `ninja -C build` | README.md:865-868 |


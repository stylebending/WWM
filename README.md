# Windows Workspace Manager (WWM)

A lightweight tiling window manager for **Windows 11 native virtual
desktops**. It drives the virtual desktops Windows already has
and tiles windows into a master + stack layout.

## Requirements

- Windows 11 24H2 build 26100.2605 or newer (25H2 recommended), x64.

## Install

Download and extract `wwm.exe` (and optionally `wwm.toml`) from releases and copy it to wherever you like.
That's it, no other files are needed.

Run `wwm.exe` (double-click or from a terminal).

## Run at startup

1. Press `Win+R`, type `shell:startup`, and press Enter (this opens the
   Startup folder).
2. Drop a shortcut to `wwm.exe` into that folder.

It will start automatically when you log in. Keep `wwm.toml` next to the
executable (or anywhere above it) so the config is found. If you later need
WWM to manage elevated windows, use Task Scheduler with "Run with highest
privileges" instead of the Startup folder.

## Build (optional)

```bat
cd native\wwm
cargo build --release
```

The executable is `native\wwm\target\release\wwm.exe` (~500 KB).

## Keybindings (defaults)

| Shortcut | Action |
|---|---|
| `Win+1..9`, `Win+0` | Switch to workspace 1..10 (creates it if missing) |
| `Win+Shift+1..9`, `Win+Shift+0` | Move the focused window to a workspace (creates it if missing) |
| `Win+H` / `Win+J` / `Win+K` / `Win+L` | Focus previous / down / up / next tile |
| `Win+Shift+H/J/K/L` | Reorder the focused tile |
| `Win+Ctrl+H/J/K/L` | Snap the focused tile to an edge (left/up = master, right/down = bottom of stack) |
| `Win+Alt+L` | Lock the workstation (~2s) |
| `Win+[` / `Win+]` | Decrease / increase the master column ratio |
| `Win+Shift+Space` | Toggle the focused window floating/tiled |
| `Win+Space` | Show the workspace overlay |
| `Win+Q` | Close the focused window |
| `Win+F` | Toggle maximize/restore |
| `Win+B` / `Win+E` / `Win+T` / `Win+N` | Launch Brave / Explorer / Terminal / Notepad |
| `Win+Ctrl+Esc` | Quit |

> **Note:** `Win+L` (focus next tile) is **opt-in**. By default Windows still
> locks on `Win+L` and on laptop-lid close. Setting
> `disable_lock_workstation = true` (see Configuration) frees `Win+L` for WWM,
> but **disables locking entirely** — closing the laptop lid will no longer
> lock the machine (shutdown and everything else are unaffected). With the
> toggle on, `Win+Alt+L` locks with a ~2 second delay (see Notes).

All keybindings are configurable (see below).

## Configuration

`wwm.toml` beside the executable (or anywhere within 6 levels above it). All
sections are optional; missing entries use the defaults baked into the binary.

```toml
[tiling]
master_ratio = 0.5          # master column width fraction (default; Win+[ / Win+] adjust it live)
master_side = "left"       # master column side: "left" (default) or "right"
tile_interval_ms = 250      # tiler poll interval
min_tile_width = 160
min_tile_height = 120
gap = 0                     # px gap around/between tiled windows
default_mode = "tile"       # "tile" (default) or "float"

[float]
process_names = ["ApplicationFrameHost.exe", "..."]

[overlay]
duration_ms = 1100

[system]
# Default: false — Windows locks normally (Win+L and laptop-lid close).
# WARNING: setting this to true disables locking entirely to free Win+L for
# WWM's "focus right" binding. Your machine will NOT lock anymore — e.g.
# closing the laptop lid will NOT lock it. This only affects locking, not
# shutting down or anything else. The key is admin-only, so a change pops a
# one-time UAC prompt.
disable_lock_workstation = false

[keybinds]
"win+1" = "switch 1"
"win+h" = "focus left"
"win+alt+l" = "lock"
"win+b" = "run brave.exe"
```

Keybind actions: `switch N`, `move N`, `focus <dir>`, `reorder <dir>`,
`snap <dir>`, `ratio <delta>` (nudges the master ratio by a fraction, e.g.
`ratio -0.05`), `float`, `overlay`, `close`, `maximize`, `lock`, `quit`, and
`run <command>` (a PATH executable, an App Paths entry such as
`brave.exe`, or a full path).

## Tiling behaviour

- New windows are tiled by default; set `[tiling] default_mode = "float"` to
  make them float by default (`Win+Shift+Space` still toggles either way).
- **One window** on a monitor is maximized when `gap = 0`; with a gap it is
  inset from the work area by that many pixels.
- **Two or more** split into a master column plus a stack, using the monitor
  work area (a visible taskbar is never overlapped). The master column sits on
  the configured `master_side` (left by default); its width is `master_ratio`
  of the work area, adjustable at runtime with `Win+[` / `Win+]`. The ratio is
  remembered per desktop + monitor for the session. The divider is resized
  with `Win+[` / `Win+]` only — it cannot be dragged with the mouse.
- Each window's own minimum size (reported via `WM_GETMINMAXINFO`) is
  respected, so an app that can't shrink further stops at its natural minimum
  instead of being overlapped by its neighbour.
- `gap` controls both the outer margin and the gap between tiles (0 = gapless).
- Empty non-current workspaces are deleted automatically; the current
  workspace is kept so you can still launch a window into it.
- Genuine borderless-fullscreen apps (`WS_POPUP` without `WS_CAPTION`) and
  floating windows are left alone.
- Each monitor gets an independent layout.
- Tiling and focus run on a worker thread; the hotkey thread only performs the
  desktop switch, so switching stays instant.

## Notes

- Windows reserves `Win+L` for locking. Set
  `[system] disable_lock_workstation = true` to free it for WWM's `focus
  right` binding; set it back to `false` to restore Windows' lock. **Warning:
  while it's `true`, Windows will not lock your machine at all** — for
  example, closing the laptop lid will not lock it. This affects locking
  only; shutting down and everything else still work normally. The policy key
  is admin-only, so changing it either way asks for a one-time UAC elevation.
  Quitting WWM always restores Windows locking (the policy is reset to
  enabled); if locking had been disabled, that reset also asks for a one-time
  UAC prompt.
- **Locking is delayed (~2 seconds).** Freeing `Win+L` requires the
  `DisableLockWorkstation` policy, which also disables Windows' instant
  `LockWorkStation()` API. WWM's `lock` action (`Win+Alt+L`) therefore uses a
  session disconnect instead, which is slower (~2s). This is the inherent
  tradeoff of keeping the vim-style `Win+L` (focus right) binding.
- **The cursor can be invisible after unlocking.** Because the lock is a
  session disconnect, Windows sometimes leaves the mouse cursor hidden after
  you log back in. If that happens, press `Ctrl+Alt+Del`, wiggle the mouse,
  then press `Esc` to dismiss the screen — the cursor reappears. This is a
  known Windows quirk of session-disconnect locks.
- `wwm.toml` is hot-reloaded: save the file and changes (keybinds, tiling
  settings, and the `disable_lock_workstation` toggle) apply within about a
  second without restarting WWM.
- Virtual-desktop access uses the [`winvd`](https://crates.io/crates/winvd)
  crate (MIT), compiled into the executable.
- Focus uses the undocumented `IApplicationView::SetFocus` COM interface
  directly, with a `SetForegroundWindow` fallback.
- If an application runs elevated, run WWM at the same integrity level.

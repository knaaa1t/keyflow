# Keyflow

Keyflow is an experimental Windows hotkey and automation manager written in Rust. It registers global keyboard shortcuts, launches configured targets, and runs small `.kfs` automation scripts.

> **Status:** early development. Keyflow currently has no tray icon, configuration reload, or single-instance protection. The `minimize_to_tray` and `logging` settings are reserved and do not currently enable those features. The app runs without a main window; stop it from Task Manager when needed. Closing the command prompt only closes that window. Reopen it with the configured `command_palette_hotkey`.

## Features

- Global shortcuts registered with the Windows `RegisterHotKey` API.
- A small console-style alias prompt (default: `Alt+Ctrl+Space`).
- Launch `.lnk` shortcuts, executables, documents, and `.kfs` scripts.
- Open HTTP/HTTPS links in the default browser.
- Sequential scripts with delays, window/input waits, and UI Automation.
- Optional Windows startup registration for the current user.

## Requirements

- Windows 10 or later.
- Rust stable and Cargo (Rust 1.85 or newer).
- A configured Windows shortcut or script for each target you want to launch.

## Build and run

In PowerShell, from the project directory:

```powershell
Copy-Item config\config.example.toml config\config.toml
cargo test
cargo run
```

For an optimized build:

```powershell
cargo build --release
```

The executable is written to `target\release\keyflow.exe`.

## Configuration

Edit `config\config.toml`. The example file is safe to commit; the local config is ignored by Git.

```toml
[settings]
start_with_windows = false
minimize_to_tray = true
logging = false
command_palette_hotkey = "alt+ctrl+space"

[hotkeys]
"alt+ctrl+1" = "open-site"
"alt+ctrl+2" = "open_tg"

[commands]
site = "open-site"
tg = "open_tg"
```

Targets without a path are resolved by name: Keyflow looks for `shortcuts\<name>.lnk`, `shortcuts\<name>.exe`, then `scripts\<name>.kfs`. Relative paths can also be used. Put your own Windows shortcuts in `shortcuts\`; `.lnk` files are intentionally excluded from Git because they often contain machine-specific paths.

### Start with Windows

Set `start_with_windows = true` to register Keyflow in the current user's Windows Run key. The startup entry launches the running Keyflow executable hidden, with the project directory as its working directory; Cargo does not need to be available in `PATH`. Keep the project directory and executable at the same location. Set it back to `false` and start Keyflow once to remove the entry.

## Script language

Scripts are UTF-8 `.kfs` files in `scripts\`. Commands are uppercase; blank lines and lines beginning with `#` are ignored. Quoted arguments support `\"`, `\\`, `\n`, `\r`, and `\t`.

| Command | Description |
| --- | --- |
| `OPEN "path"` | Open a file, shortcut, or executable. |
| `OPEN_URL "https://example.com"` | Open an HTTP or HTTPS URL in the default browser. |
| `WAIT 1000` | Wait the requested number of milliseconds. |
| `WAIT_WINDOW "Window title"` | Wait for a visible window with the exact title. |
| `WAIT_INPUT` | Wait for a supported UI Automation input control in the verified window. |
| `TYPE "text"` | Enter text through a verified writable UI Automation control. |
| `KEY enter` | Send a supported key after verifying the target window and control focus. |
| `RUN "child.kfs"` | Run another script from `scripts\`. |
| `EXIT` | Stop the current script. |

Example:

```text
OPEN_URL "https://example.com"
WAIT 500
```

`WAIT_WINDOW`, `WAIT_INPUT`, `TYPE`, and `KEY` depend on the target application's UI Automation support. Keyflow refuses input when it cannot verify the target. Still, test automation scripts carefully before relying on them.

## Safety notes

- Configuration values are treated as targets, not shell commands.
- Scripts are parsed as the documented command set; arbitrary shell commands are not supported.
- Keep your own `.lnk` files and machine-specific configuration out of public commits.
- Only run scripts and shortcuts that you trust.

## Development

```powershell
cargo fmt --all -- --check
cargo test
cargo check
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines. The project is distributed under the MIT license; see [LICENSE](LICENSE).

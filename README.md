# radb

`radb` wraps ADB transport details into named device contexts and gives you a shim shell workflow:

- Empty environment: `radb`
- Alias environment: `radb <alias>`
- First-time setup: `radb setup`

## Setup

Run:

```bash
radb setup
```

`radb setup` will:

1. Discover `adb` from `PATH`
2. Create a versioned config file at:
   - macOS: `~/Library/Application Support/radb/radb.toml`
   - Linux: `${XDG_CONFIG_HOME:-~/.config}/radb/radb.toml`
   - Windows: `%APPDATA%\radb\radb.toml`
3. Launch TUI with `General`, `Profiles`, and `Discovery` views

If `radb.toml` is missing, `radb` and `radb <alias>` will stop and ask you to run `radb setup`.

## Interactive Modes

`radb` uses different interactive hosts by platform:

- macOS/Linux: shim shell (`bash` or `zsh`)
- Windows: built-in `radb` REPL

### Unix Shim (macOS/Linux)

- `radb` starts an empty shim shell and shows prompt prefix `(radb)`.
- `radb <alias>` activates the alias and shows `(radb:<alias>)`.
- In shell, run `chdev <alias>` to switch alias in the same shell session.
- In shell, run `chdev --clear` to return to `(radb)` without leaving the current shell.
- Run `deactivate` to leave the shell and cleanup runtime resources.
- In shell, each alias is also a command entrypoint: `<alias> <adb-args...>` (for example `8676_android shell`).

Alias command entrypoints are generated when a `radb` shell starts. If `radb.toml` changes in another
terminal, reopen `radb` shell to refresh the alias command list.

### Windows REPL

- `radb` starts an empty REPL and shows `(radb)`.
- `radb <alias>` starts REPL with the alias already active and shows `(radb:<alias>)`.
- `chdev <alias>` and `chdev --clear` work the same as Unix shim behavior.
- `deactivate` exits REPL and releases runtime resources.
- Alias one-shot commands work directly in REPL: `<alias> <adb-args...>`.

Windows REPL currently supports:

- Operators: `|`, `&&`
- Built-ins: `ls`, `cat`, `grep`, `pwd`, `echo`, `clear`

The REPL intentionally targets a minimal log-processing workflow and is not a full POSIX shell implementation.

## Alias Environment Behavior

In alias shell:

- `adb` commands without explicit target get `-s <resolved_target>` injected automatically.
- Explicit target options (`-s`, `-d`, `-e`, `-t`) are preserved as-is.
- `adb devices` and `adb devices -l` are filtered to only show the active target.

For direct alias commands (for example `8676_android shell`), `radb` resolves transport for that one call,
applies the same target injection and `devices` filtering behavior, then releases runtime ownership after the command exits.

## Alias Naming Rules

Aliases are command-safe names:

- Allowed characters: ASCII letters, digits, `_`, `-`
- Spaces and other special characters are rejected
- Reserved names are rejected: `adb`, `radb`, `chdev`, `deactivate`, and `__internal*`
- Alias command names are case-insensitive for conflict checks (for example `box_debug` conflicts with `Box_Debug`)

## Profile Types

`radb.toml` supports:

1. `usb`: persistent USB serial
2. `tcp-direct`: persistent `host:port`
3. `tcp-forward`: persistent upstream + `remote_port` (no persisted random localhost port)

Example:

```toml
version = 1
adb_path = "/opt/homebrew/bin/adb"
default_shell = "zsh"

[profiles.test_dev_1]
kind = "usb"
serial = "R3CT30XXXX"

[profiles.lab_wifi]
kind = "tcp-direct"
host = "192.168.10.23"
port = 5555

[profiles.box_debug]
kind = "tcp-forward"
remote_port = 5555

[profiles.box_debug.via]
kind = "usb"
serial = "R3CT30XXXX"
```

## Forward Profile Lifecycle

When a `tcp-forward` alias is activated:

1. Resolve and connect upstream if needed.
2. Resolve a stable runtime key from `via + remote_port`.
3. Reuse an existing healthy registry runtime (`127.0.0.1:<local>`) when available.
4. If the registry runtime target is `offline`, run `adb disconnect 127.0.0.1:<local>` first, then attempt reconnect.
5. If no reusable registry runtime exists, scan live `adb devices` + `adb forward --list` for matching external localhost targets:
   - If a healthy matching target exists, adopt it into runtime registry with `origin=external`.
   - If only an `offline` matching external target exists, run single-target `adb disconnect 127.0.0.1:<local>` and rebuild managed runtime.
6. Only when reuse/adoption/recovery fails, allocate a new local port and create:
   - `adb -s <upstream> forward tcp:<local> tcp:<remote_port>`
   - `adb connect 127.0.0.1:<local>`
7. Use the shared `127.0.0.1:<local>` as active target.

`tcp-forward` runtime state is stored outside `radb.toml` under user runtime data
(for example macOS `~/Library/Application Support/radb/runtime/forwards`).

On alias switch or shell exit, `radb` now performs owner/release cleanup:

- Current shell owner is released from the shared runtime.
- For `origin=managed`, `adb disconnect 127.0.0.1:<local>` and
  `adb -s <upstream> forward --remove tcp:<local>`
  run only when the current shell is the last live owner.
- For `origin=external`, `radb` only clears owner/registry state and does not remove external forward entries.

# Changelog

## Unreleased

- **The TUI updates live.** Changes from other devices show up within a
  second instead of at the next once-a-minute sync. The server answers a
  new `GET /wait` request as soon as something changes; older servers keep
  working, at the old pace.
- **`td service install --system` catches a stale reinstall.** Run from
  the copy in `/usr/local/bin` (as `sudo td` finds it), it used to quietly
  "update" the service to the version it already had. It now says so and
  gives the command for the new binary. The printed update command and the
  README now use `sudo ~/.cargo/bin/td`.

## 0.2.1

- **`td config show`** prints the current settings in plain words,
  secrets included, and the exact `td init --url … --token …` command for
  setting up another device. `--system` reads `/etc/todont/config.toml`.
- `td init --server` now suggests `td service install` to start the
  server, instead of the old `deploy/` unit file.
- If the config is readable only by root, `td` now says to rerun it with
  sudo.

## 0.2.0

- **Version checks.** Every sync now carries both sides' todont version
  and a sync protocol number:
  - If the protocols don't match, the server refuses before changing
    anything, and `td` says which side to update.
  - If the versions differ but can still sync, `td sync`, `td init` and
    the TUI mention it.
  - 0.1.0 clients and servers keep working.
- **`td service install` / `uninstall`.** Runs `td serve` as a systemd
  user service.
- **`--system` for always-on machines** such as a Raspberry Pi:
  - `td service install --system` copies `td` to `/usr/local/bin` and runs
    it as a locked-down system service that starts at boot.
  - `td init --server --system` writes the matching config at
    `/etc/todont/config.toml`.
- **Docs.** The README covers running as a service, updating, and reaching
  the server from other devices.

## 0.1.0

First release:
- CLI and TUI with natural-language due dates;
- an add/edit form;
- offline-first sync through `td serve`;
- ntfy reminders and nags, with per-task settings;
- `td init` for first-time setup.

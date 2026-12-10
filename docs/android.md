# Android app

Status: in progress, on the `android` branch. This file holds the plan,
the agreed requirements, and a log of every decision made along the way.

## Requirements

Agreed 2026-12-09:

- **Features:** the same as the CLI, with a touch UI:
  - add, edit, done/undo, delete
  - title, free-text due date ("fri 5pm"), remind, nag
  - show/hide done tasks
- **Sync is optional.** Like `td` with no config, the app works on its own;
  sync is set up in settings.
- **Small, efficient and simple.** Styling is sketched together with the
  user before any of it is built.
- **Reminders:**
  - high priority, and they break through Do Not Disturb
  - sticky: if swiped away, the reminder comes straight back, so only
    **Done** stops it
  - tapping it opens the task; there's no snooze
- **Nags** re-alert the same notification ("Overdue by 30m"). They're high
  priority but respect Do Not Disturb.
- **Notification color and icon:** one global setting for each.
- **Device:** a personal build for one Samsung Galaxy A52 on Android 14,
  installed over USB.

## Architecture

- **Shared Rust core.** `todont-core` (task store, due parsing, alerts,
  sync protocol, scheduling) is compiled into a small JNI library. The
  CLI and the app run the same logic.
- **Kotlin UI with plain platform Views.** No Compose, AppCompat or other
  AndroidX libraries. Target APK size: about 1–1.5 MB.
- **Notifications come from the phone itself.** It schedules exact local
  alarms from its synced copy of the tasks, so reminders fire on time
  even offline.
- **"Sync now" tickle.** When tasks change, `td serve` sends a content-free
  push over UnifiedPush, with the ntfy app as the distributor. The phone
  syncs and reschedules. A periodic background sync is the fallback.
- **The server's ntfy notifier stays.** It's optional, as it is today.

## Phases

0. **Split the Rust code** into a library crate and the `td` binary, with
   no behavior change.
1. **Core additions:**
   - HTTP-free sync (`prepare` / `finish`)
   - shared reminder/nag scheduling
   - local notification history
   - server defaults sent in `SyncResponse`
2. **Server:** push-endpoint registration and the "sync now" tickle.
3. **JNI bridge and a working, unstyled app:** list, form, settings, and a
   `todont://setup` link for onboarding.
4. **Notifications:** channels, sticky reminders, nags, color/icon,
   reboot restore, and Samsung battery guidance. This ports the tested
   code from `~/Programming/note-to-self`.
5. **Background sync:** the UnifiedPush tickle and a periodic job.
6. **Styling,** sketched together first.
7. **Docs and release.**

## Decision log

Decisions made while building, beyond the requirements above.

### Phase 0: workspace split

- **Layout.** The repo root stays the `todont` package (the `td` binary)
  and is also the workspace root. The shared code is in `todont-core/`.
  Keeping the binary at the root means `cargo install --git …` and
  `cargo install --path .` work as before.
- **What moved.**
  - Modules: `alerts`, `core`, `db`, `due`, `proto`.
  - SQL: the client's `sql/*.sql` files.
  - Not moved: `sync.rs` keeps its HTTP client (ureq) in the binary for
    now. Phase 1 separates the protocol logic from the transport.
- **Lockstep versions.** Both crates share one version through
  `[workspace.package]`, and `td` depends on exactly `=0.2.1`. The sync
  protocol's `VERSION` comes from `todont-core`'s package version, so the
  two must never drift apart.
- **Publishing.** From now on, `todont-core` has to be published to
  crates.io before `todont`. `cargo publish --workspace` does both, in
  order.
- **Test helpers.** `App::open_in_memory` and `App::add` used to be
  `#[cfg(test)]`. That attribute doesn't reach another crate's tests, so
  they're now ordinary public functions. Both are harmless: an in-memory
  database, and a shorthand for `create`.
- **Main module imports.** `main.rs` brings the moved modules back in with
  `use todont_core::{alerts, core, due, proto}`, so every existing
  `crate::core::…` path in the binary keeps working unchanged.

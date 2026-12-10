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

### Phase 1: core additions

**Sync without HTTP** (`todont-core/src/sync.rs`)

- **Three steps.** `start` builds the request: a JSON body plus the
  protocol and version headers. The frontend POSTs it. `finish` reads the
  status, headers and body, then applies the result.
  - There's no transport callback. Calling from Rust back into Kotlin
    over JNI is clumsy, and Kotlin can simply call `start`, make the
    request, then call `finish`.
- **Retries stay with the frontend.** When the server turns out to be a
  different one, `finish` resets sync progress and returns `Step::Again`;
  the frontend calls `start` again.
  - This can't loop: the reset deletes the stored server id, so the retry
    is accepted.
- **Error wording stays in the frontends.** The core returns facts only:
  `SyncError`, plus `Stats::version_skew()` for version differences. Each
  frontend words them itself.
  - `td` keeps its exact messages ("update this device: cargo install
    todont").
  - The app will say "update the app" instead.
  - In `td`, `version_note()` moved to a small `VersionNote` trait, so the
    call sites didn't change.
- **New error variant `BadReply`.** It covers a reply that isn't valid
  JSON. Before, ureq reported this as an HTTP error.
- **New dependency.** `serde_json` is now a dependency of the core.

**Shared reminder/nag rules** (`todont-core/src/schedule.rs`)

- **One source of truth.** `Alerts::next(defaults)` returns when the next
  notification is due, and whether it's a reminder or a nag.
  `Alerts::due_now` is defined in terms of `next`, so the phone's alarm
  time and the decision to notify can never disagree.
- **Server unchanged.** The server's notifier keeps its SQL prefilter
  (`due_tasks.sql`) and now calls `due_now` for the decision. Its
  existing tests pass unchanged, and a live `td serve` run against a fake
  local ntfy endpoint sent the expected reminder.
- **Nags never come early.** When a reminder fires well before the due
  time (e.g. 1 day early with 30-minute nags), the first nag comes at the
  due time. That's how the server already behaved; it's now an explicit
  rule with a test.
- **Defaults.** `Defaults::default()` matches the server's `[ntfy]`
  defaults: remind at the due time, nag every 120 minutes.

**Local notification history and server defaults**

- **Migration 3.** The client database gets its own `notified` table,
  mirroring the server's. It isn't synced, so each device keeps its own
  history.
  - `td` never writes to it. Only the app does.
  - Tested by upgrading a copy of a real version-2 database.
- **App API.**
  - `notifications_due(now)`: what to show now.
  - `record_notified(task, now)`: call after showing one.
  - `next_notification_at()`: when to set the single alarm.
  - `notifications_showing()`: what should be on screen.
- **No "showing" state is stored.** A notification should be showing
  exactly when its task is open and was notified about for its *current*
  due time. After a sync, the app compares that list with what Android is
  showing and cancels the rest. That covers tasks completed, deleted or
  rescheduled on another device.
- **Defaults travel with sync.** `SyncResponse` gained an optional
  `defaults` field (`lead_minutes`/`nag_minutes`), filled from the
  server's `[ntfy]` section.
  - No protocol bump: older clients ignore the field. A real todont 0.1.0
    client was checked against the new server.
  - The client stores the values in `meta`.
  - Without a server, the app sets its own defaults (`App::set_defaults`).
    A server that sends defaults wins at the next sync, so the phone and
    the server agree on what "default" means.
  - A server without `[ntfy]` sends none, and the phone keeps the last
    values it had.
- **Avoiding duplicate reminders.** Keep `[ntfy]` on the server, since it
  carries the defaults, and unsubscribe the ntfy *app* from the reminder
  topic. The ntfy app stays installed as the UnifiedPush distributor for
  the "sync now" push.

### Phase 2: the server's "sync now" push

- **Registration happens in the sync request.** The request carries an
  optional `push` field with the device's UnifiedPush endpoint. There's no
  separate endpoint to call.
  - The core reads it from local `meta` (`App::set_push_endpoint`), so the
    app sets it once.
  - Older servers ignore the field, so there's no protocol bump.
- **Who gets pushed.** When a sync actually changes something on the
  server (a newer version of a task lands), every registered endpoint
  except the sender's gets a POST.
  - The body is just `sync` and it's sent with `TTL: 86400`; the content
    is ignored.
  - A sync that changes nothing pushes nothing.
  - `td` clients send no endpoint, but their changes still push the phone.
- **No encryption.** The message carries no task data and has no deadline,
  so the Web Push encryption UnifiedPush recommends isn't needed. Going
  through public ntfy.sh in the clear reveals nothing except that a sync
  happened.
- **Sent in the background.** Pushes go out from a thread, so they never
  delay the sync reply.
  - A failed push is simply not retried; the next change, or the phone's
    periodic sync, catches it up.
- **Cleanup.**
  - A 404 or 410 reply means the app unregistered (the UnifiedPush
    convention), so the server forgets that endpoint.
  - Endpoints that haven't synced in 30 days are dropped.
- **Validation.** Since the server POSTs to a URL a client gave it, it only
  accepts `http(s)://` URLs up to 2 KB. Only clients holding the sync
  token can register one.
- **Server migration 3** adds the `push` table. Tested on a copy of a real
  version-2 server database.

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

### Phase 3: JNI bridge and a working, unstyled app

**Layout**

- `android/jni/` is the bridge crate (`todont-android`, a workspace member
  with `publish = false`). It builds `libtodont.so`.
- `android/` is the Gradle project; the app is `com.daniel.todont`. It
  uses the same toolchain as Note to Self: AGP 9.5.1 with its built-in
  Kotlin, Gradle 9.6, compileSdk 37, minSdk 29.

**The bridge**

- **One JNI function.** `Core.call(json) -> json`, and Rust dispatches on
  an `op` field. Adding an operation needs no JNI glue, and the logic
  (`bridge.rs`) is plain Rust with host-side tests.
- **Uses `jni` 0.21.1,** not 0.22. 0.22 reworked the API, and this bridge
  only needs one string-in, string-out function.
- **Remind and Nag travel as their raw stored numbers** (`null` =
  default). The pickers get their presets and labels from the core
  (`choices`), so the app and the TUI offer the same options.
- **Wording lives in the bridge.** Sync errors and version notes say
  "update the app" instead of `td`'s "cargo install todont".
  Notification text matches the ntfy notifier's ("Overdue by 2h (due
  today 17:00)").
- **The edit form gets an exact date.** It's pre-filled with
  `YYYY-MM-DD HH:MM` (field `due_edit`), as the TUI's form is, not the
  display text. The display text doesn't parse back: an overdue
  "Oct 12 09:00" would become next year's.
- **Time zone from the phone.** The app passes `TimeZone.getDefault().id`
  at open, and again on every resume, in case you travel.
  - Verified on the emulator: switching it to Asia/Tokyo shifted due
    times correctly. jiff reads Android's own time-zone database, so it
    bundles none.

**Size**

- **Release APK: 892 KB.** That's 837 KB of compressed native library plus
  29 KB of app code.
- **Size-first Rust profile** (`[profile.android]`): `opt-level = "z"`,
  LTO, one codegen unit, and `panic = "abort"`. Unwinding can't cross
  into the JVM anyway.
- **Unused SQLite features left out.** FTS3/5, R-tree, dbstat, stat4,
  column metadata, extension loading, soundex, deprecated APIs, shared
  cache, the progress callback and the authorizer. The Gradle task sets
  this through `LIBSQLITE3_FLAGS`; it took the library from 1.9 MB to
  1.58 MB.
  - All core tests pass with these flags.
  - `SQLITE_DQS=0` also turns double-quoted string literals into errors.
    todont's SQL doesn't use them.
- **The library is stored compressed** (`useLegacyPackaging`) and
  extracted at install. That's about half the download size, for 1.6 MB
  on disk.
- **CPU architectures.** Release builds are arm64 only, for the phone.
  Debug builds add x86_64 for the emulator.
- **Build wiring.** Gradle builds the Rust library by running
  `cargo ndk` (tasks `cargoDebug` / `cargoRelease`). `./gradlew
  installDebug` does everything.
- **Signing.** Release builds are signed with the debug key, like Note to
  Self: a personal build.

**Behavior**

- **Sync** works like `td`: on opening the app, after every change, and on
  the Sync button. A failed sync shows its reason, and unsynced tasks show
  ○ until the next sync succeeds.
- **Plain `http://` is allowed** (`usesCleartextTraffic`), because the
  README supports a home-network `http://` server. Settings warns when
  the address isn't encrypted, using the README's wording.
- **Only delete asks for confirmation.** Completing a task doesn't ask,
  since the checkbox undoes it. The TUI confirms both because a single
  key does it there.
- **Setup link.** `td config show` now also prints
  `todont://setup?url=…&token=…` (percent-encoded). Opening it on the
  phone fills in Settings. It's only printed when there's an address other
  devices can reach, matching the `td init` line above it.
- **Not tested on the A52 yet.** Tested on the Android 17 emulator: add
  (with the live due preview), a bad date, edit (the due date is kept
  exactly), done, delete, show done, offline, a setup link on a fresh
  install, and syncing with `td` both ways.

### Phase 4: notifications

**Ported from Note to Self** (tested on the phone there), rewritten for
the platform `Notification.Builder` so there's still no AndroidX.

- **Sticky reminders.** `ongoing`, plus a delete intent that re-posts the
  reminder at once when it's swiped away. Only **Done** clears it;
  tapping it opens the task.
- **DND channel only once access is granted.** A DND-bypassing channel
  created *before* access is granted silently loses the bypass for good.
  So reminders use `reminders` until access is granted, and then
  `reminders_dnd`.
- **One group per task,** so Android 14 doesn't bundle them.
  - Android 17 (the emulator) stacks them anyway, as it did for Note to
    Self.
- **Exact alarms.** `USE_EXACT_ALARM`, plus `SCHEDULE_EXACT_ALARM` for
  Android 12, and `setExactAndAllowWhileIdle`.
- **Silent re-posts.** Re-posting after a swipe, reboot or look change is
  silent. The platform builder has no `setSilent`, so the app does what
  AndroidX does: the notification only alerts for a group summary, which
  never comes.

**Design**

- **No notification state in the app.** `Notify.refresh` asks the core
  what's due (`notifications_due`) and what should be showing
  (`showing`), then:
  - shows what's due and records it;
  - cancels whatever else is on screen (done, deleted or rescheduled,
    maybe on another device);
  - re-posts what should be showing but isn't;
  - sets **one** exact alarm for `next_alarm`.
- **When it runs.** After every sync, edit, done or delete; on opening
  the app; on the alarm; and on boot, app update, clock change and time
  zone change. An alarm time that has already passed fires at once, so a
  task added already due shows its reminder right away.
- **Two channels.** Reminders are high importance and break through DND.
  Nags are high importance, respect DND, and re-post over the same
  notification (same id), so each task has one entry in the shade.
- **Wording differs from ntfy on purpose.** A phone notification stays on
  screen, so a reminder names the due time ("Due today 17:00") instead of
  counting down ("Due in 3m" goes stale; seen on the emulator).
  - Overdue notifications say "Overdue by 2h (due today 17:00)", as of
    that post. Each nag re-posts with fresh text.
  - A nag is always worded as overdue. The ntfy wording said "Due now"
    for a nag within 5 minutes of the due time.
  - Known nit: re-painting a showing notification (e.g. after changing
    the look) words it as of that moment, with the 5-minute grace. Right
    after a nag, that can turn "Overdue by 4m" back into "Due today
    21:20" until the next nag.
- **The look is one global icon and color** (Note to Self's 16 icons and
  10 colors), chosen in Settings. Changing it re-paints what's showing.
  - The default is a red bell, provisionally; that's for the styling
    session.
- **Permissions and settings.** The app asks for notification permission
  on first launch. Settings shows whether notifications are on and
  whether reminders break through DND, with buttons for:
  - notification permission;
  - DND access;
  - the app's battery page, for Samsung (set it to Unrestricted);
  - a test reminder.

**Tested on the emulator (Android 17):**

- a reminder 5 minutes before due posted at once on the DND channel
  (`mBypassDnd=true`);
- a swipe-away (logged as a user cancel, reason 2) was re-posted at once;
- under priority DND, the reminder was not intercepted, while the nag was
  (`mIntercept=true`);
- a 1-minute nag re-alerted the same notification on time;
- Done completed the task, which reached `td` on the laptop;
- a task completed in `td` disappeared from the phone after a sync;
- after an app update and after a reboot, the sticky reminder came back
  without opening the app;
- changing the color and icon re-painted it.

The release APK is now 920 KB.

### Phase 5: background sync

**Instant sync through UnifiedPush** (Settings → Instant sync → Set up).

- **Connector written by hand** (`Push.kt`, ~150 lines) against spec
  AND_3.1.0. The official connector library pulls in AndroidX, and the
  app has none.
  - Linking uses the distributor's `unifiedpush://link` screen; the
    result's `pi` names the distributor. If a distributor has no link
    screen and is the only one installed, the app uses it directly.
  - The app proves its identity both ways the spec allows: it shares its
    identity with the broadcast on Android 14+, and sends a `pi` extra on
    older versions.
  - It ignores broadcasts with an unknown token, and acknowledges
    messages that carry an `id`.
  - On UNREGISTERED or REGISTRATION_FAILED it forgets the token, and a
    new one is made next time, as the spec requires.
  - It exposes the `RAISE_TO_FOREGROUND` service, which only needs to
    bind. The distributor binds it before delivering, so the app may
    start and sync from the background.
  - After an app update it registers again.
- **Push messages aren't Web Push encrypted,** though the spec says they
  must be. They carry only the word `sync`, and the app never reads them;
  any message just means "sync now". Encryption would protect nothing,
  and would need key handling on both ends. ntfy accepts plain POSTs to
  `?up=1` endpoints and delivers them.
- **The distributor's server is whatever the ntfy app uses,** ntfy.sh by
  default. The endpoint is a random topic, and what crosses it is
  `sync`. The user can point the ntfy app at their own server.
- **Turning it off** unregisters and clears the endpoint on the phone.
  The sync server keeps the old endpoint until it goes unseen for 30
  days (ntfy answers 200 for a topic nobody listens to), so it may keep
  POSTing `sync` there until then. This is harmless, and it keeps the
  protocol unchanged.
- **Settings shows whether it's on.** It listens for the endpoint, which
  arrives by broadcast, possibly after the screen has resumed.

**Fallback: a periodic job.** A `JobScheduler` job syncs every 30 minutes
while there's a network. It persists across reboots and needs
`ACCESS_NETWORK_STATE`, a normal permission; without it, scheduling
crashed the app on launch, which the emulator caught. The job does
nothing when no server is set.

**Tested on the emulator** with ntfy 1.25.2 from F-Droid (signature
checked) and ntfy.sh:

- Linking showed ntfy's link screen, and ntfy registered the app
  ("Package name retrieved with shared identity") and returned an
  endpoint.
- A task added in `td` was pushed and delivered about 0.1 s later; the
  phone synced it.
- With the app's process killed, completing a task in `td` started the
  app through the push, and it synced.
- A forced run of the job synced.
- Turning instant sync off reached ntfy (UNREGISTER, then UNREGISTERED),
  and the phone cleared its token and endpoint.

The release APK is 928 KB. It's arm64 only, so the emulator ran debug
builds; the release build is for the phone.

### Phase 6: styling

**Sketched with the user first.** The canvas is at
https://claude.ai/artifact/Tf9AwNVKQnJ2zakK2wJch6. It went through three
first directions (paper, terminal, color block), then three terminal
variants, and the user picked the original "B · Terminal". Their
choices:

- **Dark only.** White monospace text (#E8E6E3) on near-black (#121212).
  No light theme and no following the system setting.
- **Tasks look like `td ls`:** the id, then `[ ]` or `[x]`, then the
  title, with the due date and remind/nag on a dimmer line below.
- **Buttons are plain words** ("add", "settings", "save"). The TUI's key
  letters (`a add`) were tried and dropped.
- **No swipe-to-done,** to avoid accidental swipes, the same reason
  reminders are sticky. Done is a tap on `[ ]`; tapping the title edits.
- **Adding opens its own screen** from a full-width "add" button. There
  is no add box on the list.
- **The app icon is `[x]`.** It's drawn with strokes, not a font, inside
  the adaptive icon's safe zone, and also used as the themed
  (monochrome) icon.
- **Notifications keep the system font.** Android draws them, and the
  app doesn't change that.

**Decisions made while building it:**

- **Overdue tasks are amber** (#F9A825): the `[ ]` and the detail line,
  which reads "today 09:00 · 6h 31m late". The core now sends `late` (the
  `due::span` of how overdue an open task is) with each task. Amber
  stays fixed and doesn't follow the notification color; the user
  approved the mockups with it.
- **The header's sync status replaces the per-task ✓/○ marks:**
  "● synced", "⠋ syncing", "○ 2 to send" or "! not synced" (in amber;
  tapping it shows the error and retries). It's hidden with no server.
  Tapping it syncs, so there's no Sync button.
- **"show done (n)" / "hide done"** is a word at the end of the list,
  hidden when nothing is done.
- **Remind and nag are rows of options** (`Choices`, a ~70-line wrapping
  layout, since the platform has none without AndroidX). Labels drop
  words the heading already says: "15m before" → "15m", "every 1h" →
  "1h". A value set from `td` that isn't a preset shows as "custom (N)".
  The edit screen spells out what "default" means right now.
- **Delete asks in place** ("delete this task?" with delete / keep)
  instead of a dialog.
- **The title field takes focus when the screen opens.** Without it,
  "cancel" got focus and a keyboard space tapped it. The emulator test
  caught this.
- **Settings' checks are `[x]` / `[ ]` lines.** A missing one is amber
  and tapping it fixes it. A new check, "battery unrestricted", uses
  `isIgnoringBatteryOptimizations`, which is what Samsung's
  "Unrestricted" sets.
- **Color and icon are swatch and tile grids** with a preview of a
  reminder, replacing the dropdowns. Picking re-paints what's showing.
- **Fonts and size.** Only the system's `monospace`; no bundled font, so
  no added size. The release APK is 941 KB (was 928 KB).
- **Known, not fixed:** after an app update or a reboot, restoring the
  sticky reminders can briefly show a heads-up banner (silent) for the
  system's automatic notification group. Seen on Android 17; to check
  on the A52.

**Tested on the emulator:**

- add, with the keyboard up and save visible;
- edit, with the due date kept exactly;
- delete, including the confirm step;
- `[ ]` → done → `[x]` → reopened, each reaching `td` on the laptop;
- "show done";
- the overdue line;
- picking a color and icon, which re-painted the shade;
- the battery check, which correctly shows the emulator as not exempt.

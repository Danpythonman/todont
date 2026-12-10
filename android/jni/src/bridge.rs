//! The app's whole interface to todont-core: one JSON request in, one JSON
//! reply out. Kept apart from the JNI glue so it can be tested on the host.
//!
//! A request is `{"op": "...", ...args}`. A reply is `{"ok": value}` or
//! `{"err": "message"}`, plus `"field"` naming the form field at fault
//! (`title`, `due`) when there is one.
//!
//! Times are unix seconds. Remind and nag settings travel as their raw
//! stored numbers (see `alerts`), `null` meaning "default".

use jiff::{Timestamp, Zoned, tz::TimeZone};
use serde::Deserialize;
use serde_json::{Value, json};
use todont_core::alerts::{Nag, Remind};
use todont_core::core::{App, Edit, NewTask, Task};
use todont_core::due;
use todont_core::schedule::{Defaults, Kind};
use todont_core::sync::{self, Reply, Step, SyncError, VersionSkew};

/// Everything the app has open.
pub struct State {
    app: Option<App>,
    tz: TimeZone,
    /// The sync request sent and not yet answered.
    pending: Option<sync::Request>,
}

impl Default for State {
    fn default() -> Self {
        State {
            app: None,
            tz: TimeZone::UTC,
            pending: None,
        }
    }
}

/// A failed request: a message for the user, and maybe the field at fault.
struct Fail {
    msg: String,
    field: Option<&'static str>,
}

impl<E: std::fmt::Display> From<E> for Fail {
    fn from(e: E) -> Self {
        Fail {
            msg: e.to_string(),
            field: None,
        }
    }
}

fn fail_in(field: &'static str, e: impl std::fmt::Display) -> Fail {
    Fail {
        msg: e.to_string(),
        field: Some(field),
    }
}

type Res = Result<Value, Fail>;

/// Handles one request.
pub fn handle(state: &mut State, request: &str) -> String {
    let reply = match serde_json::from_str::<Value>(request) {
        Ok(req) => dispatch(state, req),
        Err(e) => Err(Fail::from(format!("bad request: {e}"))),
    };
    match reply {
        Ok(v) => json!({ "ok": v }),
        Err(f) => json!({ "err": f.msg, "field": f.field }),
    }
    .to_string()
}

fn args<T: for<'de> Deserialize<'de>>(req: Value) -> Result<T, Fail> {
    serde_json::from_value(req)
        .map_err(|e| format!("bad arguments: {e}").into())
}

#[derive(Deserialize)]
struct Open {
    path: String,
    /// IANA zone name from the phone, e.g. "America/Toronto".
    tz: String,
}

#[derive(Deserialize)]
struct Id {
    id: i64,
}

#[derive(Deserialize)]
struct Fields {
    #[serde(default)]
    id: Option<i64>,
    title: String,
    /// Free text, e.g. "fri 5pm"; empty for no due date.
    due: String,
    remind: Option<i64>,
    nag: Option<i64>,
}

fn dispatch(state: &mut State, req: Value) -> Res {
    let op = req["op"].as_str().unwrap_or_default().to_owned();
    match op.as_str() {
        "open" => {
            let a: Open = args(req)?;
            state.tz = TimeZone::get(&a.tz).unwrap_or(TimeZone::UTC);
            state.app = Some(App::open(a.path.as_ref())?);
            Ok(Value::Null)
        }
        "tz" => {
            #[derive(Deserialize)]
            struct Tz {
                tz: String,
            }
            let a: Tz = args(req)?;
            state.tz = TimeZone::get(&a.tz)?;
            Ok(Value::Null)
        }
        "parse_due" => {
            #[derive(Deserialize)]
            struct Text {
                text: String,
            }
            let a: Text = args(req)?;
            let now = state.now();
            let ts =
                due::parse(&a.text, &now).map_err(|e| fail_in("due", e))?;
            Ok(
                json!({ "due": ts.as_second(), "text": due::describe(ts, &now) }),
            )
        }
        "choices" => Ok(choices()),
        _ => {
            // Everything else needs the database.
            let now = state.now();
            let app = state.app.as_mut().ok_or("database not open")?;
            with_app(app, &mut state.pending, &now, &op, req)
        }
    }
}

impl State {
    fn now(&self) -> Zoned {
        Timestamp::now().to_zoned(self.tz.clone())
    }
}

fn with_app(
    app: &mut App,
    pending: &mut Option<sync::Request>,
    now: &Zoned,
    op: &str,
    req: Value,
) -> Res {
    match op {
        "tasks" => {
            #[derive(Deserialize)]
            struct All {
                all: bool,
            }
            let a: All = args(req)?;
            let tasks = app.tasks(a.all)?;
            Ok(tasks.iter().map(|t| task(t, now)).collect())
        }
        "get" => {
            let a: Id = args(req)?;
            Ok(task(&app.get(a.id)?, now))
        }
        "save" => {
            let a: Fields = args(req)?;
            let due = match a.due.trim() {
                "" => None,
                text => Some(
                    due::parse(text, now).map_err(|e| fail_in("due", e))?,
                ),
            };
            let (remind, nag) =
                (Remind::from_raw(a.remind), Nag::from_raw(a.nag));
            let saved = match a.id {
                None => app.create(NewTask {
                    title: &a.title,
                    due,
                    remind,
                    nag,
                }),
                Some(id) => app.edit(
                    id,
                    Edit {
                        title: Some(a.title.clone()),
                        due: Some(due),
                        remind: Some(remind),
                        nag: Some(nag),
                    },
                ),
            };
            let saved = saved.map_err(|e| match e {
                todont_core::core::CoreError::EmptyTitle => {
                    fail_in("title", e)
                }
                e => e.into(),
            })?;
            Ok(task(&saved, now))
        }
        "done" => {
            #[derive(Deserialize)]
            struct Done {
                id: i64,
                done: bool,
            }
            let a: Done = args(req)?;
            Ok(task(&app.set_done(a.id, a.done)?, now))
        }
        "remove" => {
            let a: Id = args(req)?;
            Ok(task(&app.remove(a.id)?, now))
        }
        "defaults" => {
            let d = app.defaults()?;
            Ok(json!({ "lead": d.lead_minutes, "nag": d.nag_minutes }))
        }
        "set_defaults" => {
            #[derive(Deserialize)]
            struct D {
                lead: u32,
                nag: u32,
            }
            let a: D = args(req)?;
            app.set_defaults(Defaults {
                lead_minutes: a.lead,
                nag_minutes: a.nag,
            })?;
            Ok(Value::Null)
        }
        "set_push" => {
            #[derive(Deserialize)]
            struct P {
                endpoint: Option<String>,
            }
            let a: P = args(req)?;
            app.set_push_endpoint(a.endpoint.as_deref())?;
            Ok(Value::Null)
        }
        "sync_start" => {
            let r = sync::start(app)?;
            let headers: Vec<_> = r.headers().into_iter().collect();
            let out = json!({ "body": r.body, "headers": headers });
            *pending = Some(r);
            Ok(out)
        }
        "sync_finish" => {
            #[derive(Deserialize)]
            struct F {
                status: u16,
                protocol: Option<String>,
                version: Option<String>,
                body: String,
            }
            let a: F = args(req)?;
            let r = pending.take().ok_or("no sync in progress")?;
            let reply = Reply {
                status: a.status,
                protocol: a.protocol.as_deref(),
                version: a.version.as_deref(),
                body: a.body.as_bytes(),
            };
            match sync::finish(app, r, reply).map_err(sync_error)? {
                Step::Again => Ok(json!({ "again": true })),
                Step::Done(s) => {
                    let note = s.version_skew().map(|v| match v {
                        VersionSkew::ServerNewer { server } => format!(
                            "The server runs todont {server}; this app is \
                             older. Update the app."
                        ),
                        VersionSkew::ServerOlder { server } => format!(
                            "The server runs todont {server}, older than this \
                             app. Update the server."
                        ),
                    });
                    Ok(
                        json!({ "pushed": s.pushed, "pulled": s.pulled, "note": note }),
                    )
                }
            }
        }
        "notifications_due" => {
            let at = now.timestamp().as_second();
            let due = app.notifications_due(at)?;
            Ok(due
                .iter()
                .map(|d| notification(&d.task, Some(d.kind), now))
                .collect())
        }
        "record_notified" => {
            let a: Id = args(req)?;
            let t = app.get(a.id)?;
            app.record_notified(&t, now.timestamp().as_second())?;
            Ok(Value::Null)
        }
        "showing" => Ok(app
            .notifications_showing()?
            .iter()
            .map(|t| notification(t, None, now))
            .collect()),
        "next_alarm" => Ok(json!(app.next_notification_at()?)),
        _ => Err(format!("unknown op {op:?}").into()),
    }
}

fn sync_error(e: SyncError) -> Fail {
    match e {
        SyncError::Unauthorized => {
            "The server rejected the sync token.".into()
        }
        SyncError::Incompatible {
            server_version,
            server_protocol,
            ours,
        } => {
            let fix = if server_protocol > ours {
                "update the app"
            } else {
                "update the server"
            };
            format!(
                "The server runs todont {server_version} (sync protocol \
                 {server_protocol}) but this app speaks protocol {ours}; {fix}."
            )
            .into()
        }
        e => e.into(),
    }
}

/// A task as the app shows it.
fn task(t: &Task, now: &Zoned) -> Value {
    json!({
        "id": t.id,
        "title": t.title,
        "done": t.done,
        "due": t.due,
        "due_text": due_text(t, now),
        "due_edit": due_edit(t, now),
        "late": late(t, now),
        "remind": t.remind.to_raw(),
        "nag": t.nag.to_raw(),
        "remind_label": t.remind.label(),
        "nag_label": t.nag.label(),
        "synced": !t.dirty,
    })
}

fn due_text(t: &Task, now: &Zoned) -> Option<String> {
    let due = Timestamp::from_second(t.due?).ok()?;
    Some(due::describe(due, now))
}

/// How overdue an open task is ("5h 26m"), for the list; None if it isn't.
fn late(t: &Task, now: &Zoned) -> Option<String> {
    let by = now.timestamp().as_second() - t.due?;
    (!t.done && by > 0).then(|| due::span(by))
}

/// The due date for the edit form, in a format that parses back exactly
/// (as the TUI's form does). The display text wouldn't: an overdue
/// "Oct 12" reads back as next year's.
fn due_edit(t: &Task, now: &Zoned) -> Option<String> {
    let due = Timestamp::from_second(t.due?).ok()?;
    Some(
        due.to_zoned(now.time_zone().clone())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

/// A notification's wording. Unlike an ntfy push, a phone notification
/// stays on screen, so a reminder names the due time instead of counting
/// down to it ("Due in 3m" would soon be wrong). Overdue ones say by how
/// much, as of this post; each nag posts again with fresh text.
fn notification(t: &Task, kind: Option<Kind>, now: &Zoned) -> Value {
    let due = t.due.unwrap_or_default();
    let when = due_text(t, now).unwrap_or_default();
    let late = now.timestamp().as_second() - due;
    // Within this of the due time, a reminder isn't "overdue" yet (as the
    // server's notifier has it).
    const GRACE: i64 = 5 * 60;
    let text = if late > GRACE || (kind == Some(Kind::Nag) && late > 0) {
        format!("Overdue by {} (due {when})", due::span(late))
    } else {
        format!("Due {when}")
    };
    json!({
        "id": t.id,
        "title": t.title,
        "due": due,
        "text": text,
        "nag": kind == Some(Kind::Nag),
    })
}

/// The Remind and Nag choices for the form's pickers.
fn choices() -> Value {
    let remind: Vec<_> = Remind::PRESETS
        .iter()
        .map(|r| json!({ "raw": r.to_raw(), "label": r.label() }))
        .collect();
    let nag: Vec<_> = Nag::PRESETS
        .iter()
        .map(|n| json!({ "raw": n.to_raw(), "label": n.label() }))
        .collect();
    json!({ "remind": remind, "nag": nag })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(state: &mut State, req: Value) -> Value {
        serde_json::from_str(&handle(state, &req.to_string())).unwrap()
    }

    fn opened() -> (State, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "todont-bridge-{}-{}",
            std::process::id(),
            Timestamp::now().as_nanosecond()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let mut s = State::default();
        let r = call(
            &mut s,
            json!({"op": "open", "path": path, "tz": "America/Toronto"}),
        );
        assert_eq!(r, json!({"ok": null}));
        (s, dir)
    }

    #[test]
    fn add_list_edit_done_remove() {
        let (mut s, dir) = opened();
        let r = call(
            &mut s,
            json!({"op": "save", "title": " milk ", "due": "tomorrow 5pm",
                   "remind": 15, "nag": null}),
        );
        let t = &r["ok"];
        assert_eq!(t["title"], "milk");
        assert_eq!(t["due_text"], "tomorrow 17:00");
        assert_eq!(t["remind_label"], "15m before");
        assert_eq!(t["late"], Value::Null);
        // The edit form's text reads back as the same time.
        let back =
            call(&mut s, json!({"op": "parse_due", "text": t["due_edit"]}));
        assert_eq!(back["ok"]["due"], t["due"]);
        let id = t["id"].as_i64().unwrap();

        let r = call(
            &mut s,
            json!({"op": "save", "id": id, "title": "oat milk", "due": "",
                   "remind": null, "nag": 0}),
        );
        assert_eq!(r["ok"]["due"], Value::Null);
        assert_eq!(r["ok"]["nag_label"], "off");

        call(&mut s, json!({"op": "done", "id": id, "done": true}));
        let r = call(&mut s, json!({"op": "tasks", "all": false}));
        assert_eq!(r["ok"], json!([]));
        let r = call(&mut s, json!({"op": "tasks", "all": true}));
        assert_eq!(r["ok"][0]["done"], true);
        call(&mut s, json!({"op": "remove", "id": id}));
        let r = call(&mut s, json!({"op": "tasks", "all": true}));
        assert_eq!(r["ok"], json!([]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overdue_tasks_say_how_late() {
        let (mut s, dir) = opened();
        let r = call(
            &mut s,
            json!({"op": "save", "title": "old", "due": "2020-01-01 09:00",
                   "remind": null, "nag": null}),
        );
        let late = r["ok"]["late"].as_str().unwrap();
        assert!(late.ends_with('d') || late.contains("d "), "{late}");
        let id = r["ok"]["id"].as_i64().unwrap();
        let r = call(&mut s, json!({"op": "done", "id": id, "done": true}));
        assert_eq!(r["ok"]["late"], Value::Null);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn errors_name_the_field() {
        let (mut s, dir) = opened();
        let r = call(
            &mut s,
            json!({"op": "save", "title": "x", "due": "9/30",
                   "remind": null, "nag": null}),
        );
        assert_eq!(r["field"], "due");
        let r = call(
            &mut s,
            json!({"op": "save", "title": "  ", "due": "",
                   "remind": null, "nag": null}),
        );
        assert_eq!(r["field"], "title");
        let r = call(&mut s, json!({"op": "nope"}));
        assert!(r["err"].as_str().unwrap().contains("unknown op"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn needs_open_database() {
        let mut s = State::default();
        let r = call(&mut s, json!({"op": "tasks", "all": true}));
        assert_eq!(r["err"], "database not open");
        // Parsing works without one.
        let r = call(&mut s, json!({"op": "parse_due", "text": "+1h"}));
        assert!(r["ok"]["due"].is_i64());
    }

    #[test]
    fn notifications_flow() {
        let (mut s, dir) = opened();
        // Overdue already, so a reminder is due right away.
        let r = call(
            &mut s,
            json!({"op": "save", "title": "late", "due": "+1m",
                   "remind": 60, "nag": null}),
        );
        let id = r["ok"]["id"].clone();
        let alarm = call(&mut s, json!({"op": "next_alarm"}))["ok"].clone();
        assert!(alarm.as_i64().unwrap() <= Timestamp::now().as_second());

        let due =
            call(&mut s, json!({"op": "notifications_due"}))["ok"].clone();
        assert_eq!(due[0]["id"], id);
        assert_eq!(due[0]["nag"], false);
        // Names the due time ("Due today 21:21"), never counts down.
        let text = due[0]["text"].as_str().unwrap();
        assert!(text.starts_with("Due ") && !text.contains(" in "), "{text}");
        call(&mut s, json!({"op": "record_notified", "id": id}));
        let showing = call(&mut s, json!({"op": "showing"}))["ok"].clone();
        assert_eq!(showing[0]["id"], id);
        let due =
            call(&mut s, json!({"op": "notifications_due"}))["ok"].clone();
        assert_eq!(due, json!([]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sync_round_trip_without_http() {
        let (mut s, dir) = opened();
        call(
            &mut s,
            json!({"op": "save", "title": "x", "due": "", "remind": null, "nag": null}),
        );
        let r = call(&mut s, json!({"op": "sync_start"}))["ok"].clone();
        let sent: Value =
            serde_json::from_str(r["body"].as_str().unwrap()).unwrap();
        assert_eq!(sent["changes"].as_array().unwrap().len(), 1);
        assert_eq!(r["headers"][0][0], "todont-protocol");

        let body = json!({"server_id": "s", "cursor": 1, "changes": [],
                          "defaults": {"lead_minutes": 5, "nag_minutes": 30}});
        let r = call(
            &mut s,
            json!({"op": "sync_finish", "status": 200, "protocol": "1",
                   "version": todont_core::proto::VERSION, "body": body.to_string()}),
        );
        assert_eq!(r["ok"]["pushed"], 1);
        assert_eq!(r["ok"]["note"], Value::Null);
        let d = call(&mut s, json!({"op": "defaults"}))["ok"].clone();
        assert_eq!(d, json!({"lead": 5, "nag": 30}));

        let r = call(&mut s, json!({"op": "sync_start"}));
        assert!(r["ok"].is_object());
        let r = call(
            &mut s,
            json!({"op": "sync_finish", "status": 401, "protocol": null,
                   "version": null, "body": ""}),
        );
        assert!(r["err"].as_str().unwrap().contains("token"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

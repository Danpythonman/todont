//! `td serve`: the sync hub every device talks to, and the home of the ntfy
//! notifier (the one process that's always on).

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::{Connection, params};
use tokio::sync::watch;

use crate::config::Config;
use crate::{notify, push};
use todont_core::schedule::Defaults;

use crate::proto::{self, Change, SyncRequest, SyncResponse, WaitReply};

const MIGRATIONS: &[&str] = &[
    include_str!("sql/server/schema.sql"),
    include_str!("sql/server/migrate_2.sql"),
    include_str!("sql/server/migrate_3.sql"),
];
const UPSERT_TASK: &str = include_str!("sql/server/upsert_task.sql");
const CHANGES_SINCE: &str = include_str!("sql/server/changes_since.sql");

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error(transparent)]
    Config(#[from] crate::config::ConfigError),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("timezone {name:?}: {source}")]
    Tz {
        name: String,
        #[source]
        source: jiff::Error,
    },
}

pub fn open_db(path: &std::path::Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        // Let SQLite report the real error if this fails.
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // The notifier thread has its own connection to the same file.
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    init(conn)
}

#[cfg(test)]
pub fn open_db_in_memory() -> rusqlite::Result<Connection> {
    init(Connection::open_in_memory()?)
}

fn init(mut conn: Connection) -> rusqlite::Result<Connection> {
    let version: usize =
        conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i + 1)?;
        tx.commit()?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES ('server_id', ?1)",
        params![uuid::Uuid::new_v4().to_string()],
    )?;
    Ok(conn)
}

/// Applies a client's changes and returns what it's missing. One
/// transaction, so concurrent clients see consistent cursors.
#[cfg(test)]
pub fn apply(
    conn: &mut Connection,
    req: &SyncRequest,
) -> rusqlite::Result<SyncResponse> {
    Ok(apply_and_register(conn, req, 0)?.0)
}

/// [`apply`], plus push bookkeeping for a sync at `now` (unix seconds):
/// also returns the endpoints to poke because something changed.
fn apply_and_register(
    conn: &mut Connection,
    req: &SyncRequest,
    now: i64,
) -> rusqlite::Result<(SyncResponse, Vec<String>)> {
    let tx = conn.transaction()?;
    let start: i64 =
        tx.query_row("SELECT COALESCE(MAX(seq), 0) FROM task", [], |r| {
            r.get(0)
        })?;
    let mut seq = start;
    {
        let mut upsert = tx.prepare_cached(UPSERT_TASK)?;
        for c in &req.changes {
            let n = upsert.execute(params![
                c.uuid,
                c.title,
                c.done,
                c.due,
                c.created,
                c.updated,
                c.deleted,
                c.remind,
                c.nag,
                seq + 1
            ])?;
            seq += n as i64;
        }
    }
    let changes = tx
        .prepare_cached(CHANGES_SINCE)?
        .query_map(params![req.cursor], Change::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let server_id = tx.query_row(
        "SELECT value FROM meta WHERE key = 'server_id'",
        [],
        |r| r.get(0),
    )?;
    let targets = push::register(&tx, req.push.as_deref(), seq > start, now)?;
    tx.commit()?;
    let resp = SyncResponse {
        server_id,
        cursor: seq,
        changes,
        defaults: None,
    };
    Ok((resp, targets))
}

pub struct Shared {
    conn: Mutex<Connection>,
    token: String,
    /// Sent with every sync, for clients that notify on their own.
    defaults: Option<Defaults>,
    /// The newest cursor, watched by `GET /wait`.
    latest: watch::Sender<i64>,
    /// Set on shutdown, so waiting requests end instead of holding the
    /// graceful shutdown up for [`proto::WAIT_SECONDS`].
    stopping: watch::Sender<bool>,
}

impl Shared {
    pub fn new(
        conn: Connection,
        token: String,
        defaults: Option<Defaults>,
    ) -> Arc<Self> {
        let latest = conn
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM task", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        Arc::new(Shared {
            conn: Mutex::new(conn),
            token,
            defaults,
            latest: watch::Sender::new(latest),
            stopping: watch::Sender::new(false),
        })
    }

    /// Wakes `GET /wait` requests that are behind `cursor`.
    fn advance(&self, cursor: i64) {
        self.latest.send_if_modified(|latest| {
            let newer = cursor > *latest;
            if newer {
                *latest = cursor;
            }
            newer
        });
    }

    /// Ends every waiting request now.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }
}

pub fn router(state: Arc<Shared>) -> Router {
    Router::new()
        .route("/sync", post(sync))
        .route("/wait", get(wait))
        // Layers run outermost-last: authenticate, then check versions.
        .route_layer(middleware::from_fn(versions))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth))
        // Unauthenticated, for uptime checks.
        .route("/health", get(|| async { "ok" }))
        .with_state(state)
}

/// The router as todont 0.1.0 had it: no version checks or headers.
#[cfg(test)]
pub fn router_like_0_1_0(state: Arc<Shared>) -> Router {
    Router::new()
        .route("/sync", post(sync))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth))
        .with_state(state)
}

async fn auth(
    State(state): State<Arc<Shared>>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    match given {
        Some(t) if constant_time_eq(t.as_bytes(), state.token.as_bytes()) => {
            Ok(next.run(req).await)
        }
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

/// Refuses clients speaking a different sync protocol, before they can
/// change anything, and labels every reply with this server's versions.
async fn versions(req: Request, next: Next) -> Response {
    // Owned copies, read up front: a borrow of `req` can't be held across
    // the await (the body isn't Sync, so the future wouldn't be Send).
    let (theirs, their_version) = {
        let header = |name| {
            req.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let protocol = header(proto::PROTOCOL_HEADER);
        (
            proto::parse_protocol(protocol.as_deref()),
            header(proto::VERSION_HEADER),
        )
    };
    let mut resp = if theirs == proto::PROTOCOL {
        next.run(req).await
    } else {
        let version = their_version.unwrap_or_else(|| "0.1.0".into());
        eprintln!(
            "sync: refused todont {version} (sync protocol {theirs}); \
             this server is {} (protocol {})",
            proto::VERSION,
            proto::PROTOCOL
        );
        let body = proto::Incompatible {
            server_version: proto::VERSION.into(),
            server_protocol: proto::PROTOCOL,
        };
        (StatusCode::UPGRADE_REQUIRED, Json(body)).into_response()
    };
    let headers = resp.headers_mut();
    headers.insert(proto::PROTOCOL_HEADER, HeaderValue::from(proto::PROTOCOL));
    headers.insert(
        proto::VERSION_HEADER,
        HeaderValue::from_static(proto::VERSION),
    );
    resp
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn sync(
    State(state): State<Arc<Shared>>,
    Json(req): Json<SyncRequest>,
) -> Result<Json<SyncResponse>, StatusCode> {
    let pushed = req.changes.len();
    let shared = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
        let now = jiff::Timestamp::now().as_second();
        let (mut resp, targets) = apply_and_register(&mut conn, &req, now)?;
        resp.defaults = state.defaults;
        drop(conn);
        if !targets.is_empty() {
            spawn_pushes(state, targets);
        }
        Ok::<_, rusqlite::Error>(resp)
    })
    .await;
    match result {
        Ok(Ok(resp)) => {
            shared.advance(resp.cursor);
            if pushed > 0 || !resp.changes.is_empty() {
                eprintln!(
                    "sync: {pushed} in, {} out, cursor {}",
                    resp.changes.len(),
                    resp.cursor
                );
            }
            Ok(Json(resp))
        }
        Ok(Err(e)) => {
            eprintln!("sync failed: {e}");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
        Err(e) => {
            eprintln!("sync task panicked: {e}");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

#[derive(serde::Deserialize)]
struct WaitQuery {
    cursor: i64,
}

/// Answers once the server's cursor is past the client's, or after
/// [`proto::WAIT_SECONDS`] either way, with the cursor as it stands.
async fn wait(
    State(state): State<Arc<Shared>>,
    Query(q): Query<WaitQuery>,
) -> Json<WaitReply> {
    let mut latest = state.latest.subscribe();
    let mut stopping = state.stopping.subscribe();
    let limit = std::time::Duration::from_secs(proto::WAIT_SECONDS);
    tokio::select! {
        _ = latest.wait_for(|&c| c > q.cursor) => {}
        _ = stopping.wait_for(|&s| s) => {}
        _ = tokio::time::sleep(limit) => {}
    }
    let cursor = *latest.borrow();
    Json(WaitReply { cursor })
}

/// Sends "sync now" to `targets` in the background, so the sync reply
/// isn't held up, and forgets devices that unregistered.
fn spawn_pushes(state: Arc<Shared>, targets: Vec<String>) {
    std::thread::spawn(move || {
        let agent = push::agent();
        for endpoint in targets {
            match push::send(&agent, &endpoint) {
                push::Outcome::Sent => {}
                push::Outcome::Gone => {
                    eprintln!("push: {endpoint} unregistered; forgetting it");
                    let conn =
                        state.conn.lock().unwrap_or_else(|e| e.into_inner());
                    if let Err(e) = push::forget(&conn, &endpoint) {
                        eprintln!("push: {e}");
                    }
                }
                push::Outcome::Failed(e) => {
                    eprintln!("push: {endpoint}: {e}")
                }
            }
        }
    });
}

/// Runs the server until SIGINT/SIGTERM.
pub fn run(config: &Config) -> Result<(), ServerError> {
    let sc = config.server()?;
    let conn = open_db(&sc.db)?;
    let defaults = config.ntfy.as_ref().map(|n| Defaults {
        lead_minutes: n.lead_minutes,
        nag_minutes: n.nag_minutes,
    });
    let state = Shared::new(conn, sc.token.clone(), defaults);
    let stopper = state.clone();

    match &config.ntfy {
        Some(ntfy) => {
            let tz = match &sc.timezone {
                Some(name) => {
                    jiff::tz::TimeZone::get(name).map_err(|source| {
                        ServerError::Tz {
                            name: name.clone(),
                            source,
                        }
                    })?
                }
                None => jiff::tz::TimeZone::system(),
            };
            eprintln!(
                "notifying {}/{} (lead {}m, nag every {}m)",
                ntfy.url.trim_end_matches('/'),
                ntfy.topic,
                ntfy.lead_minutes,
                ntfy.nag_minutes
            );
            notify::spawn(open_db(&sc.db)?, ntfy.clone(), tz);
        }
        None => eprintln!("no [ntfy] section; notifications off"),
    }

    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind(&sc.listen).await?;
        eprintln!("todont server listening on {}", listener.local_addr()?);
        axum::serve(listener, router(state))
            .with_graceful_shutdown(async move {
                shutdown_signal().await;
                stopper.stop();
            })
            .await
    })?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        // systemd stops services with SIGTERM.
        let mut term =
            signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
    eprintln!("shutting down");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(uuid: &str, title: &str, updated: i64) -> Change {
        Change {
            uuid: uuid.into(),
            title: title.into(),
            done: false,
            due: None,
            created: 0,
            updated,
            deleted: false,
            remind: None,
            nag: None,
        }
    }

    fn push(
        conn: &mut Connection,
        cursor: i64,
        c: Vec<Change>,
    ) -> SyncResponse {
        apply(
            conn,
            &SyncRequest {
                cursor,
                changes: c,
                push: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn older_writes_are_ignored_and_dont_bump_cursor() {
        let mut conn = open_db_in_memory().unwrap();
        let r = push(&mut conn, 0, vec![change("a", "new", 10)]);
        assert_eq!(r.cursor, 1);
        let r = push(&mut conn, 1, vec![change("a", "old", 5)]);
        assert_eq!(r.cursor, 1);
        assert!(r.changes.is_empty());
        let r = push(&mut conn, 0, vec![]);
        assert_eq!(r.changes[0].title, "new");
    }

    #[test]
    fn server_id_is_stable() {
        let mut conn = open_db_in_memory().unwrap();
        let a = push(&mut conn, 0, vec![]).server_id;
        let b = push(&mut conn, 0, vec![]).server_id;
        assert_eq!(a, b);
    }

    #[test]
    fn stopping_ends_waits_at_once() {
        let state =
            Shared::new(open_db_in_memory().unwrap(), "t".into(), None);
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let waiting = tokio::spawn(wait(
                State(state.clone()),
                Query(WaitQuery { cursor: 0 }),
            ));
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(!waiting.is_finished());
            state.stop();
            let done = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                waiting,
            )
            .await;
            assert_eq!(done.unwrap().unwrap().0.cursor, 0);
        });
    }
}

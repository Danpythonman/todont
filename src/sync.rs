//! Sync client: pushes local changes to the server and pulls everyone
//! else's. Blocking, with a short timeout so an offline laptop never hangs.
//!
//! The protocol itself lives in `todont_core::sync`; this module is the
//! HTTP transport (ureq) and the CLI's wording of the results.

use std::time::Duration;

use todont_core::sync::{self as core_sync, Reply, Step, VersionSkew};

use crate::config::SyncConfig;
use crate::core::{App, CoreError};
use crate::proto::{PROTOCOL, PROTOCOL_HEADER, VERSION, VERSION_HEADER};

pub use todont_core::sync::Stats;

pub const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("server rejected the sync token")]
    Unauthorized,
    #[error("{}", incompatible(.server_version, *.server_protocol, *.ours))]
    Incompatible {
        server_version: String,
        server_protocol: u32,
        ours: u32,
    },
    #[error("sync server replied with HTTP {0}")]
    Status(u16),
    #[error("can't reach sync server: {0}")]
    Http(#[from] ureq::Error),
    #[error("sync server sent an unreadable reply: {0}")]
    BadReply(serde_json::Error),
    #[error(transparent)]
    Core(#[from] CoreError),
}

impl From<core_sync::SyncError> for SyncError {
    fn from(e: core_sync::SyncError) -> Self {
        use core_sync::SyncError as E;
        match e {
            E::Unauthorized => SyncError::Unauthorized,
            E::Incompatible {
                server_version,
                server_protocol,
                ours,
            } => SyncError::Incompatible {
                server_version,
                server_protocol,
                ours,
            },
            E::Status(code) => SyncError::Status(code),
            E::BadReply(e) => SyncError::BadReply(e),
            E::Core(e) => SyncError::Core(e),
        }
    }
}

/// Says which side needs updating.
fn incompatible(
    server_version: &str,
    server_protocol: u32,
    ours: u32,
) -> String {
    let fix = if server_protocol > ours {
        "update this device: cargo install todont"
    } else {
        "update the server: cargo install todont, then restart td serve"
    };
    format!(
        "the server runs todont {server_version} (sync protocol \
         {server_protocol}) but this td is {VERSION} (protocol {ours}); {fix}"
    )
}

/// The CLI's wording of [`Stats::version_skew`].
pub trait VersionNote {
    /// A note for the user when this device and the server run different
    /// (but compatible) versions.
    fn version_note(&self) -> Option<String>;
}

impl VersionNote for Stats {
    fn version_note(&self) -> Option<String> {
        Some(match self.version_skew()? {
            VersionSkew::ServerNewer { server } => format!(
                "the server runs todont {server}, this td is {VERSION}; \
                 update with: cargo install todont"
            ),
            VersionSkew::ServerOlder { server } => format!(
                "this td is {VERSION} but the server runs todont {server}; \
                 update the server too"
            ),
        })
    }
}

/// What [`wait`] learned about the server's cursor.
#[derive(Debug, PartialEq, Eq)]
pub enum Waited {
    /// The server's cursor: past the one asked about if something
    /// changed, otherwise the same (or lower, if the server was replaced).
    Cursor(i64),
    /// The server predates `GET /wait` (todont 0.2.1 and older).
    Unsupported,
}

/// Blocks until the server's cursor moves past `cursor`, or for at most
/// [`WAIT_SECONDS`](crate::proto::WAIT_SECONDS).
pub fn wait(cfg: &SyncConfig, cursor: i64) -> Result<Waited, SyncError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(
            Duration::from_secs(crate::proto::WAIT_SECONDS) + TIMEOUT * 2,
        ))
        .http_status_as_error(false)
        .build()
        .into();
    let url = format!("{}/wait", cfg.server.trim_end_matches('/'));
    let mut resp = agent
        .get(&url)
        .query("cursor", cursor.to_string())
        .header("Authorization", &format!("Bearer {}", cfg.token))
        .header(PROTOCOL_HEADER, PROTOCOL.to_string())
        .header(VERSION_HEADER, VERSION)
        .call()?;
    match resp.status().as_u16() {
        200 => {}
        // No such route: an older server.
        404 | 405 => return Ok(Waited::Unsupported),
        401 => return Err(SyncError::Unauthorized),
        code => return Err(SyncError::Status(code)),
    }
    let body = resp.body_mut().read_to_vec()?;
    let reply: crate::proto::WaitReply =
        serde_json::from_slice(&body).map_err(SyncError::BadReply)?;
    Ok(Waited::Cursor(reply.cursor))
}

pub fn sync(app: &mut App, cfg: &SyncConfig) -> Result<Stats, SyncError> {
    sync_as(app, cfg, PROTOCOL)
}

/// [`sync`], claiming to speak `protocol`; tests use it to impersonate
/// other versions.
fn sync_as(
    app: &mut App,
    cfg: &SyncConfig,
    protocol: u32,
) -> Result<Stats, SyncError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // Error replies carry bodies we want to read (426).
        .http_status_as_error(false)
        .build()
        .into();
    let url = format!("{}/sync", cfg.server.trim_end_matches('/'));

    loop {
        let req = core_sync::start_as(app, protocol)?;
        let mut post = agent
            .post(&url)
            .header("Authorization", &format!("Bearer {}", cfg.token))
            .header("Content-Type", "application/json");
        for (name, value) in req.headers() {
            post = post.header(name, &value);
        }
        let mut resp = post.send(req.body.as_bytes())?;
        let header = |name| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let protocol_header = header(PROTOCOL_HEADER);
        let version_header = header(VERSION_HEADER);
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_vec()?;
        let reply = Reply {
            status,
            protocol: protocol_header.as_deref(),
            version: version_header.as_deref(),
            body: &body,
        };
        match core_sync::finish(app, req, reply)? {
            Step::Done(stats) => return Ok(stats),
            // A different server: progress was reset, so push everything.
            Step::Again => continue,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;
    use crate::core::Edit;
    use todont_core::schedule::Defaults;

    use crate::proto::SyncRequest;
    use crate::server;

    const TOKEN: &str = "test-token";
    const DEFAULTS: Defaults = Defaults {
        lead_minutes: 10,
        nag_minutes: 45,
    };

    /// Starts a server on a random port with an in-memory database.
    fn start_server() -> SocketAddr {
        start_with(server::router)
    }

    /// Like [`start_server`], but with a given router, e.g. one that
    /// behaves like todont 0.1.0.
    fn start_with(
        router: fn(std::sync::Arc<server::Shared>) -> axum::Router,
    ) -> SocketAddr {
        let conn = server::open_db_in_memory().unwrap();
        let state = server::Shared::new(conn, TOKEN.into(), Some(DEFAULTS));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .unwrap();
                tx.send(listener.local_addr().unwrap()).unwrap();
                axum::serve(listener, router(state)).await.unwrap();
            });
        });
        rx.recv().unwrap()
    }

    fn cfg(addr: SocketAddr) -> SyncConfig {
        SyncConfig {
            server: format!("http://{addr}/"),
            token: TOKEN.into(),
        }
    }

    fn titles(app: &App) -> Vec<String> {
        app.tasks(true)
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect()
    }

    #[test]
    fn two_devices_converge() {
        let cfg = cfg(start_server());
        let mut laptop = App::open_in_memory().unwrap();
        let mut desktop = App::open_in_memory().unwrap();

        let milk = laptop.add("milk", None).unwrap();
        laptop.add("eggs", None).unwrap();
        let s = sync(&mut laptop, &cfg).unwrap();
        assert_eq!((s.pushed, s.pulled), (2, 0));
        assert_eq!(s.server_version.as_deref(), Some(VERSION));
        assert_eq!(s.version_note(), None);

        let s = sync(&mut desktop, &cfg).unwrap();
        assert_eq!((s.pushed, s.pulled), (0, 2));
        let mut t = titles(&desktop);
        t.sort();
        assert_eq!(t, ["eggs", "milk"]);

        // Desktop completes milk; laptop deletes eggs.
        let d_milk = desktop
            .tasks(true)
            .unwrap()
            .into_iter()
            .find(|t| t.uuid == milk.uuid)
            .unwrap();
        desktop.set_done(d_milk.id, true).unwrap();
        let eggs = laptop.tasks(true).unwrap();
        let eggs = eggs.iter().find(|t| t.title == "eggs").unwrap();
        laptop.remove(eggs.id).unwrap();

        sync(&mut desktop, &cfg).unwrap();
        sync(&mut laptop, &cfg).unwrap();
        sync(&mut desktop, &cfg).unwrap();

        for app in [&laptop, &desktop] {
            let tasks = app.tasks(true).unwrap();
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].uuid, milk.uuid);
            assert!(tasks[0].done);
        }
        // Nothing left to push anywhere.
        assert!(laptop.pending_changes().unwrap().is_empty());
        assert!(desktop.pending_changes().unwrap().is_empty());
    }

    #[test]
    fn server_defaults_reach_clients() {
        let cfg = cfg(start_server());
        let mut app = App::open_in_memory().unwrap();
        assert_eq!(app.defaults().unwrap(), Defaults::default());
        sync(&mut app, &cfg).unwrap();
        assert_eq!(app.defaults().unwrap(), DEFAULTS);
    }

    /// Starts a fake UnifiedPush endpoint. Each POST sends its path down
    /// the returned channel; `/gone` answers 410 like an unregistered app.
    fn start_push_receiver() -> (SocketAddr, std::sync::mpsc::Receiver<String>)
    {
        use axum::http::{StatusCode, Uri};
        let (hits_tx, hits) = std::sync::mpsc::channel();
        let (addr_tx, addr_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async move {
                let app = axum::Router::new().fallback(move |uri: Uri| {
                    let hits_tx = hits_tx.clone();
                    async move {
                        let path = uri.path().to_string();
                        let gone = path == "/gone";
                        hits_tx.send(path).unwrap();
                        if gone {
                            StatusCode::GONE
                        } else {
                            StatusCode::OK
                        }
                    }
                });
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .unwrap();
                addr_tx.send(listener.local_addr().unwrap()).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        (addr_rx.recv().unwrap(), hits)
    }

    #[test]
    fn changes_push_other_devices() {
        let cfg = cfg(start_server());
        let (push_addr, hits) = start_push_receiver();
        let endpoint = |name: &str| format!("http://{push_addr}/{name}");
        let wait = Duration::from_secs(3);

        let mut phone = App::open_in_memory().unwrap();
        phone.set_push_endpoint(Some(&endpoint("phone"))).unwrap();
        let mut gone = App::open_in_memory().unwrap();
        gone.set_push_endpoint(Some(&endpoint("gone"))).unwrap();
        let mut laptop = App::open_in_memory().unwrap();
        sync(&mut phone, &cfg).unwrap();
        sync(&mut gone, &cfg).unwrap();
        assert!(hits.try_recv().is_err(), "nothing changed yet");

        // The laptop's change pokes both phones, but not the laptop.
        laptop.add("milk", None).unwrap();
        sync(&mut laptop, &cfg).unwrap();
        let mut got = [
            hits.recv_timeout(wait).unwrap(),
            hits.recv_timeout(wait).unwrap(),
        ];
        got.sort();
        assert_eq!(got, ["/gone", "/phone"]);

        // A sync with no changes pokes no one, and the phone's own change
        // doesn't poke the phone.
        sync(&mut laptop, &cfg).unwrap();
        phone.add("eggs", None).unwrap();
        sync(&mut phone, &cfg).unwrap();
        let quiet = Duration::from_millis(300);
        let got: Vec<_> =
            std::iter::from_fn(|| hits.recv_timeout(quiet).ok()).collect();
        assert!(got.iter().all(|p| p == "/gone"), "{got:?}");

        // "gone" answered 410, so the server forgets it (in the
        // background): soon, changes reach the phone only.
        for i in 0.. {
            assert!(i < 50, "the 410 endpoint was never forgotten");
            laptop.add("tea", None).unwrap();
            sync(&mut laptop, &cfg).unwrap();
            let got: Vec<_> =
                std::iter::from_fn(|| hits.recv_timeout(quiet).ok()).collect();
            if got == ["/phone"] {
                break;
            }
        }
    }

    #[test]
    fn newer_edit_wins() {
        let cfg = cfg(start_server());
        let mut a = App::open_in_memory().unwrap();
        let mut b = App::open_in_memory().unwrap();
        let t = a.add("original", None).unwrap();
        sync(&mut a, &cfg).unwrap();
        sync(&mut b, &cfg).unwrap();
        let bt = b.tasks(true).unwrap()[0].id;

        let edit = |s: &str| Edit {
            title: Some(s.into()),
            ..Default::default()
        };
        a.edit(t.id, edit("from a")).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        b.edit(bt, edit("from b")).unwrap();

        // b's edit is newer, so it wins even though a syncs last.
        sync(&mut b, &cfg).unwrap();
        sync(&mut a, &cfg).unwrap();
        sync(&mut b, &cfg).unwrap();
        assert_eq!(titles(&a), ["from b"]);
        assert_eq!(titles(&b), ["from b"]);
    }

    #[test]
    fn replaced_server_gets_everything_again() {
        let mut app = App::open_in_memory().unwrap();
        app.add("keep me", None).unwrap();
        sync(&mut app, &cfg(start_server())).unwrap();

        // A brand-new server (e.g. its database was lost).
        let fresh = cfg(start_server());
        let s = sync(&mut app, &fresh).unwrap();
        assert_eq!(s.pushed, 1);
        let mut other = App::open_in_memory().unwrap();
        sync(&mut other, &fresh).unwrap();
        assert_eq!(titles(&other), ["keep me"]);
    }

    #[test]
    fn bad_token_is_reported() {
        let addr = start_server();
        let bad = SyncConfig {
            token: "nope".into(),
            ..cfg(addr)
        };
        let mut app = App::open_in_memory().unwrap();
        assert!(matches!(sync(&mut app, &bad), Err(SyncError::Unauthorized)));
    }

    #[test]
    fn mismatched_protocols_are_refused_before_any_change() {
        let cfg = cfg(start_server());
        let mut app = App::open_in_memory().unwrap();
        app.add("from the future", None).unwrap();

        let err = sync_as(&mut app, &cfg, PROTOCOL + 1).unwrap_err();
        assert!(
            matches!(err, SyncError::Incompatible { server_protocol, .. }
                if server_protocol == PROTOCOL),
            "{err}"
        );
        assert!(err.to_string().contains("update the server"), "{err}");
        // Nothing reached the server, and nothing was marked pushed.
        let mut other = App::open_in_memory().unwrap();
        assert_eq!(sync(&mut other, &cfg).unwrap().pulled, 0);
        assert_eq!(app.pending_changes().unwrap().len(), 1);

        let err = sync_as(&mut app, &cfg, PROTOCOL - 1).unwrap_err();
        assert!(err.to_string().contains("update this device"), "{err}");
    }

    #[test]
    fn a_0_1_0_client_without_headers_still_syncs() {
        let addr = start_server();
        let resp = ureq::post(&format!("http://{addr}/sync"))
            .header("Authorization", &format!("Bearer {TOKEN}"))
            .send_json(SyncRequest {
                cursor: 0,
                changes: vec![],
                push: None,
            })
            .unwrap();
        let protocol = resp.headers().get(PROTOCOL_HEADER).unwrap();
        assert_eq!(protocol.to_str().unwrap(), PROTOCOL.to_string());
    }

    #[test]
    fn a_0_1_0_server_without_headers() {
        let cfg = cfg(start_with(server::router_like_0_1_0));
        let mut app = App::open_in_memory().unwrap();
        // Same protocol: works, and the missing version reads as 0.1.0.
        let stats = sync(&mut app, &cfg).unwrap();
        assert_eq!(stats.server_version, None);
        // A newer protocol can't be refused by that server, so the client
        // notices from the reply instead.
        let err = sync_as(&mut app, &cfg, PROTOCOL + 1).unwrap_err();
        assert!(err.to_string().contains("todont 0.1.0"), "{err}");
    }

    #[test]
    fn version_notes() {
        let stats = |v: &str| Stats {
            server_version: Some(v.into()),
            ..Default::default()
        };
        assert_eq!(stats(VERSION).version_note(), None);
        let newer = stats("999.0.0").version_note().unwrap();
        assert!(newer.contains("cargo install todont"), "{newer}");
        let older = stats("0.0.1").version_note().unwrap();
        assert!(older.contains("update the server"), "{older}");
    }

    #[test]
    fn wait_returns_once_another_device_changes_something() {
        let cfg = cfg(start_server());
        let mut laptop = App::open_in_memory().unwrap();
        let mut phone = App::open_in_memory().unwrap();
        laptop.add("milk", None).unwrap();
        sync(&mut laptop, &cfg).unwrap();
        let (_, cursor) = laptop.sync_state().unwrap();

        // Behind already: answers at once.
        assert_eq!(wait(&cfg, 0).unwrap(), Waited::Cursor(cursor));

        // Up to date: holds until the phone syncs a change.
        let waiting = {
            let cfg = cfg.clone();
            std::thread::spawn(move || {
                let started = std::time::Instant::now();
                (wait(&cfg, cursor).unwrap(), started.elapsed())
            })
        };
        std::thread::sleep(Duration::from_millis(300));
        sync(&mut phone, &cfg).unwrap(); // Nothing new: no wake-up.
        std::thread::sleep(Duration::from_millis(300));
        assert!(!waiting.is_finished());
        phone.add("eggs", None).unwrap();
        sync(&mut phone, &cfg).unwrap();
        let (got, took) = waiting.join().unwrap();
        assert_eq!(got, Waited::Cursor(cursor + 1));
        assert!(took < Duration::from_secs(5), "{took:?}");
    }

    #[test]
    fn wait_on_an_older_server_is_unsupported() {
        let cfg = cfg(start_with(server::router_like_0_1_0));
        assert_eq!(wait(&cfg, 0).unwrap(), Waited::Unsupported);
    }

    #[test]
    fn wait_needs_the_token() {
        let mut cfg = cfg(start_server());
        cfg.token = "wrong".into();
        assert!(matches!(wait(&cfg, 0), Err(SyncError::Unauthorized)));
    }
}

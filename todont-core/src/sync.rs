//! The client side of `POST /sync`, without the HTTP.
//!
//! Each frontend brings its own transport (ureq in `td`, the platform's
//! HTTP client on Android) and drives the exchange like this:
//!
//! 1. [`start`] gives the request: a JSON body and two headers.
//! 2. The frontend POSTs it to `<server>/sync`, with
//!    `Authorization: Bearer <token>`.
//! 3. [`finish`] reads the reply and applies it. It returns [`Step::Again`]
//!    when the server turns out to be a different one (restored, wiped or
//!    moved). Sync progress has been reset by then, so the frontend starts
//!    over once.
//!
//! Like the rest of the core, nothing here produces text for the user:
//! errors and [`VersionSkew`] carry the facts, and frontends word them.

use crate::core::{App, CoreError};
use crate::proto::{
    self, Change, Incompatible, PROTOCOL, PROTOCOL_HEADER, SyncRequest,
    SyncResponse, VERSION, VERSION_HEADER,
};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("server rejected the sync token")]
    Unauthorized,
    /// The two sides speak different sync protocols. `ours` is what this
    /// client spoke.
    #[error(
        "server speaks sync protocol {server_protocol} (todont \
         {server_version}), this client speaks {ours}"
    )]
    Incompatible {
        server_version: String,
        server_protocol: u32,
        ours: u32,
    },
    #[error("sync server replied with HTTP {0}")]
    Status(u16),
    #[error("sync server sent an unreadable reply: {0}")]
    BadReply(#[from] serde_json::Error),
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// One sync request, from [`start`] until it's handed to [`finish`].
#[derive(Debug)]
pub struct Request {
    /// JSON body to POST.
    pub body: String,
    protocol: u32,
    changes: Vec<Change>,
    known_server: Option<String>,
}

impl Request {
    /// Headers to send besides `Authorization` and `Content-Type`.
    pub fn headers(&self) -> [(&'static str, String); 2] {
        [
            (PROTOCOL_HEADER, self.protocol.to_string()),
            (VERSION_HEADER, VERSION.to_string()),
        ]
    }
}

/// What came back from the server.
#[derive(Debug, Clone, Copy)]
pub struct Reply<'a> {
    pub status: u16,
    /// The `todont-protocol` header, if any.
    pub protocol: Option<&'a str>,
    /// The `todont-version` header, if any.
    pub version: Option<&'a str>,
    pub body: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Done(Stats),
    /// A different server than last time: progress was reset, so call
    /// [`start`] and send again.
    Again,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub pushed: usize,
    pub pulled: usize,
    /// The server's todont version; `None` for 0.1.0, which didn't say.
    pub server_version: Option<String>,
}

/// Which side runs the newer (but still compatible) todont.
#[derive(Debug, PartialEq, Eq)]
pub enum VersionSkew {
    /// The server is newer; this client should update.
    ServerNewer { server: String },
    /// The server is older; it should update.
    ServerOlder { server: String },
}

impl Stats {
    pub fn version_skew(&self) -> Option<VersionSkew> {
        let server = self.server_version.as_deref().unwrap_or("0.1.0");
        if proto::is_newer(server, VERSION) {
            Some(VersionSkew::ServerNewer {
                server: server.into(),
            })
        } else if proto::is_newer(VERSION, server) {
            Some(VersionSkew::ServerOlder {
                server: server.into(),
            })
        } else {
            None
        }
    }
}

/// Builds the request for this device's pending changes.
pub fn start(app: &App) -> Result<Request, CoreError> {
    start_as(app, PROTOCOL)
}

/// [`start`], claiming to speak `protocol`; tests use it to impersonate
/// other versions.
pub fn start_as(app: &App, protocol: u32) -> Result<Request, CoreError> {
    let (known_server, cursor) = app.sync_state()?;
    let changes = app.pending_changes()?;
    let body = serde_json::to_string(&SyncRequest {
        cursor,
        changes: changes.clone(),
        push: app.push_endpoint()?,
    })
    .expect("a SyncRequest always serializes");
    Ok(Request {
        body,
        protocol,
        changes,
        known_server,
    })
}

/// Reads the server's reply to `req` and, if it's good, applies it.
pub fn finish(
    app: &mut App,
    req: Request,
    reply: Reply,
) -> Result<Step, SyncError> {
    let server_protocol = proto::parse_protocol(reply.protocol);
    let server_version = reply.version.map(str::to_owned);
    match reply.status {
        200..=299 => {}
        401 => return Err(SyncError::Unauthorized),
        426 => {
            let body: Incompatible = serde_json::from_slice(reply.body)?;
            return Err(SyncError::Incompatible {
                server_version: body.server_version,
                server_protocol: body.server_protocol,
                ours: req.protocol,
            });
        }
        code => return Err(SyncError::Status(code)),
    }
    // A 0.1.0 server doesn't check versions, so check its reply here. (It
    // has already applied our changes by now; later servers refuse first.)
    if server_protocol != req.protocol {
        return Err(SyncError::Incompatible {
            server_version: server_version.unwrap_or_else(|| "0.1.0".into()),
            server_protocol,
            ours: req.protocol,
        });
    }
    let body: SyncResponse = serde_json::from_slice(reply.body)?;

    if req.known_server.is_some_and(|id| id != body.server_id) {
        // A different server database: our cursor means nothing there, so
        // start over and push everything. After the reset there's no known
        // id, so the retry can't land here again.
        app.reset_sync()?;
        return Ok(Step::Again);
    }
    let pulled = app.apply_sync(&req.changes, &body)?;
    Ok(Step::Done(Stats {
        pushed: req.changes.len(),
        pulled,
        server_version,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok_reply(resp: &SyncResponse) -> Vec<u8> {
        serde_json::to_vec(resp).unwrap()
    }

    fn reply(status: u16, body: &[u8]) -> Reply<'_> {
        Reply {
            status,
            protocol: Some("1"),
            version: Some(VERSION),
            body,
        }
    }

    fn response(server_id: &str) -> SyncResponse {
        SyncResponse {
            server_id: server_id.into(),
            cursor: 7,
            changes: vec![],
            defaults: None,
        }
    }

    #[test]
    fn request_carries_pending_changes_and_headers() {
        let mut app = App::open_in_memory().unwrap();
        app.add("milk", None).unwrap();
        let req = start(&app).unwrap();
        let sent: SyncRequest = serde_json::from_str(&req.body).unwrap();
        assert_eq!((sent.cursor, sent.changes.len()), (0, 1));
        let headers = req.headers();
        assert_eq!(headers[0], (PROTOCOL_HEADER, PROTOCOL.to_string()));
        assert_eq!(headers[1], (VERSION_HEADER, VERSION.to_string()));
    }

    #[test]
    fn good_reply_is_applied() {
        let mut app = App::open_in_memory().unwrap();
        app.add("milk", None).unwrap();
        let req = start(&app).unwrap();
        let body = ok_reply(&response("s1"));
        let step = finish(&mut app, req, reply(200, &body)).unwrap();
        assert_eq!(
            step,
            Step::Done(Stats {
                pushed: 1,
                pulled: 0,
                server_version: Some(VERSION.into()),
            })
        );
        assert!(app.pending_changes().unwrap().is_empty());
        assert_eq!(app.sync_state().unwrap(), (Some("s1".into()), 7));
    }

    #[test]
    fn errors_change_nothing() {
        let mut app = App::open_in_memory().unwrap();
        app.add("milk", None).unwrap();
        let incompatible = serde_json::to_vec(&Incompatible {
            server_version: "9.0.0".into(),
            server_protocol: 9,
        })
        .unwrap();
        for (status, body) in
            [(401, &b""[..]), (426, &incompatible), (500, b"oops")]
        {
            let req = start(&app).unwrap();
            let err = finish(&mut app, req, reply(status, body)).unwrap_err();
            match status {
                401 => assert!(matches!(err, SyncError::Unauthorized)),
                426 => assert!(matches!(
                    err,
                    SyncError::Incompatible {
                        server_protocol: 9,
                        ours: PROTOCOL,
                        ..
                    }
                )),
                _ => assert!(matches!(err, SyncError::Status(500))),
            }
            assert_eq!(app.pending_changes().unwrap().len(), 1);
        }
    }

    #[test]
    fn a_reply_in_another_protocol_is_refused() {
        let mut app = App::open_in_memory().unwrap();
        let req = start_as(&app, PROTOCOL + 1).unwrap();
        let body = ok_reply(&response("s1"));
        let r = Reply {
            protocol: None,
            version: None,
            ..reply(200, &body)
        };
        let err = finish(&mut app, req, r).unwrap_err();
        assert!(matches!(
            err,
            SyncError::Incompatible { ref server_version, .. }
                if server_version == "0.1.0"
        ));
    }

    #[test]
    fn a_different_server_means_again() {
        let mut app = App::open_in_memory().unwrap();
        app.add("milk", None).unwrap();
        let body = ok_reply(&response("s1"));
        let req = start(&app).unwrap();
        finish(&mut app, req, reply(200, &body)).unwrap();

        let body = ok_reply(&response("s2"));
        let req = start(&app).unwrap();
        let step = finish(&mut app, req, reply(200, &body)).unwrap();
        assert_eq!(step, Step::Again);
        // Everything is queued again, and the retry is accepted.
        assert_eq!(app.pending_changes().unwrap().len(), 1);
        let req = start(&app).unwrap();
        let step = finish(&mut app, req, reply(200, &body)).unwrap();
        assert!(matches!(step, Step::Done(Stats { pushed: 1, .. })));
    }

    #[test]
    fn garbled_reply_is_an_error() {
        let mut app = App::open_in_memory().unwrap();
        let req = start(&app).unwrap();
        let err = finish(&mut app, req, reply(200, b"<html>")).unwrap_err();
        assert!(matches!(err, SyncError::BadReply(_)));
    }

    #[test]
    fn version_skew() {
        let stats = |v: Option<&str>| Stats {
            server_version: v.map(Into::into),
            ..Default::default()
        };
        assert_eq!(stats(Some(VERSION)).version_skew(), None);
        assert!(matches!(
            stats(Some("999.0.0")).version_skew(),
            Some(VersionSkew::ServerNewer { .. })
        ));
        // No header: a 0.1.0 server.
        assert_eq!(
            stats(None).version_skew(),
            Some(VersionSkew::ServerOlder {
                server: "0.1.0".into()
            })
        );
    }
}

//! "Sync now" pushes: when a sync changes something, the server pokes every
//! other device that registered a UnifiedPush endpoint, so phones pick up
//! changes in seconds instead of at their next periodic sync.
//!
//! The push carries no task data: it only means "sync now". That makes it
//! safe to send in the clear through a public distributor such as ntfy.sh,
//! and a lost or late push costs nothing but a slower sync.

use std::time::Duration;

use rusqlite::{Connection, params};

/// Endpoints not seen in a sync for this long are forgotten.
const FORGET_AFTER_SECS: i64 = 30 * 24 * 3_600;

const MAX_ENDPOINT_LEN: usize = 2_048;

/// What the device receives. Its content is ignored.
const MESSAGE: &[u8] = b"sync";

/// Records that `endpoint`'s device synced at `now`, forgets endpoints
/// that stopped syncing long ago, and returns whom to poke about this
/// sync: nobody if nothing changed, else every other device.
pub fn register(
    conn: &Connection,
    endpoint: Option<&str>,
    changed: bool,
    now: i64,
) -> rusqlite::Result<Vec<String>> {
    let endpoint = endpoint.filter(|e| {
        let ok = valid(e);
        if !ok {
            eprintln!("push: ignoring invalid endpoint {e:?}");
        }
        ok
    });
    if let Some(e) = endpoint {
        conn.execute(
            "INSERT INTO push (endpoint, seen) VALUES (?1, ?2) \
             ON CONFLICT (endpoint) DO UPDATE SET seen = excluded.seen",
            params![e, now],
        )?;
    }
    conn.execute(
        "DELETE FROM push WHERE seen < ?1",
        params![now - FORGET_AFTER_SECS],
    )?;
    if !changed {
        return Ok(Vec::new());
    }
    let mut stmt =
        conn.prepare_cached("SELECT endpoint FROM push ORDER BY endpoint")?;
    let all = stmt.query_map([], |r| r.get::<_, String>(0))?;
    all.filter(|e| !matches!(e, Ok(e) if Some(e.as_str()) == endpoint))
        .collect()
}

/// Only plain web URLs: the endpoint comes from a client, and the server
/// will POST to it.
fn valid(endpoint: &str) -> bool {
    endpoint.len() <= MAX_ENDPOINT_LEN
        && (endpoint.starts_with("https://")
            || endpoint.starts_with("http://"))
}

pub fn forget(conn: &Connection, endpoint: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM push WHERE endpoint = ?1", params![endpoint])?;
    Ok(())
}

/// What happened to one push.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// The device unregistered (404 or 410, per UnifiedPush): forget it.
    Gone,
    /// Anything else; it will be retried with the next change.
    Failed(String),
}

/// POSTs the "sync now" message to `endpoint`.
pub fn send(agent: &ureq::Agent, endpoint: &str) -> Outcome {
    match agent.post(endpoint).header("TTL", "86400").send(MESSAGE) {
        Ok(r) => match r.status().as_u16() {
            200..=299 => Outcome::Sent,
            404 | 410 => Outcome::Gone,
            code => Outcome::Failed(format!("HTTP {code}")),
        },
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        crate::server::open_db_in_memory().unwrap()
    }

    #[test]
    fn everyone_but_the_sender_hears_about_changes() {
        let conn = db();
        let (a, b) = ("https://push.example/a", "https://push.example/b");
        assert!(register(&conn, Some(a), true, 100).unwrap().is_empty());
        assert_eq!(register(&conn, Some(b), true, 100).unwrap(), [a]);
        assert_eq!(register(&conn, Some(a), true, 100).unwrap(), [b]);
        // No change, no pushes.
        assert!(register(&conn, Some(a), false, 100).unwrap().is_empty());
        // A device without push (e.g. td) still pokes the others.
        assert_eq!(register(&conn, None, true, 100).unwrap(), [a, b]);
    }

    #[test]
    fn stale_and_invalid_endpoints_are_dropped() {
        let conn = db();
        register(&conn, Some("https://push.example/old"), false, 0).unwrap();
        register(&conn, Some("file:///etc/passwd"), false, 0).unwrap();
        let later = FORGET_AFTER_SECS + 1;
        let fresh = "https://push.example/new";
        register(&conn, Some(fresh), false, later).unwrap();
        assert_eq!(register(&conn, None, true, later).unwrap(), [fresh]);
        forget(&conn, fresh).unwrap();
        assert!(register(&conn, None, true, later).unwrap().is_empty());
    }
}

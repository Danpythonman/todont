//! `td config show`: prints the current config in plain words, plus the
//! exact `td init` command for setting up another device.

use crate::config::Config;

/// A URL other machines might reach a server listening on `listen` at, or
/// None if it only listens on loopback.
pub fn lan_url(listen: &str) -> Option<String> {
    let loopback = ["127.", "[::1]", "localhost:"]
        .iter()
        .any(|p| listen.starts_with(p));
    if loopback {
        return None;
    }
    let port = listen.rsplit(':').next().unwrap_or("8787");
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .unwrap_or_else(|_| "this-host".into());
    Some(format!("http://{host}:{port}"))
}

fn is_local(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    ["127.", "[::1]", "localhost"]
        .iter()
        .any(|p| rest.starts_with(p))
}

/// The link that fills in the Android app's sync settings.
pub fn setup_link(url: &str, token: &str) -> String {
    format!(
        "todont://setup?url={}&token={}",
        percent_encode(url),
        percent_encode(token)
    )
}

/// Encodes everything but RFC 3986's unreserved characters.
fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn row(out: &mut String, label: &str, value: &str) {
    out.push_str(&format!("  {label:<13} {value}\n"));
}

/// The whole report. Secrets are printed in full: that's the point.
pub fn show(config: &Config) -> String {
    let mut out = format!("{}\n", config.path.display());
    if config.sync.is_none()
        && config.server.is_none()
        && config.ntfy.is_none()
    {
        out.push_str(
            "\nNothing configured yet. Run `td init` on a device, or \
             `td init --server` on the server.\n",
        );
        return out;
    }

    if let Some(s) = &config.server {
        out.push_str("\nServer (td serve)\n");
        row(&mut out, "listens on", &s.listen);
        row(&mut out, "sync token", &s.token);
        row(&mut out, "database", &s.db.display().to_string());
        row(
            &mut out,
            "time zone",
            s.timezone.as_deref().unwrap_or("system default"),
        );
    }

    if let Some(n) = &config.ntfy {
        out.push_str("\nNotifications (ntfy)\n");
        row(&mut out, "topic", &n.topic);
        let subscribe = format!("{}/{}", n.url.trim_end_matches('/'), n.topic);
        row(&mut out, "subscribe to", &subscribe);
        if let Some(token) = &n.token {
            row(&mut out, "access token", token);
        }
        let remind = match n.lead_minutes {
            0 => "at the due time".to_string(),
            m => format!("{m}m before the due time"),
        };
        row(&mut out, "reminders", &remind);
        let nag = match n.nag_minutes {
            0 => "off".to_string(),
            m => format!("every {m}m while overdue"),
        };
        row(&mut out, "nags", &nag);
    }

    if let Some(s) = &config.sync {
        out.push_str("\nThis device syncs with\n");
        row(&mut out, "server", &s.server);
        row(&mut out, "token", &s.token);
    }

    // Other devices need the server's public URL and its token. A client
    // config knows the URL it uses, unless it's the server talking to
    // itself on loopback.
    let token = config
        .server
        .as_ref()
        .map(|s| &s.token)
        .or(config.sync.as_ref().map(|s| &s.token));
    if let Some(token) = token {
        let url = config
            .sync
            .as_ref()
            .map(|s| s.server.clone())
            .filter(|u| !is_local(u))
            .or_else(|| {
                config.server.as_ref().and_then(|s| lan_url(&s.listen))
            });
        out.push_str("\nTo set up another device:\n");
        match url {
            Some(url) => {
                out.push_str(&format!(
                    "  td init --url {url} --token {token}\n\n\
                     On the Android app, open this link (e.g. send it to \
                     yourself):\n  {}\n",
                    setup_link(&url, token)
                ));
            }
            None => out.push_str(&format!(
                "  td init --url https://<your-url> --token {token}\n  \
                 (use the address other devices reach this server at, \
                 e.g. a tunnel or Tailscale URL)\n"
            )),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Config {
        let mut c: Config = toml::from_str(text).unwrap();
        c.path = "/etc/todont/config.toml".into();
        c
    }

    const SERVER: &str = r#"
        [server]
        listen = "127.0.0.1:8787"
        db = "/var/lib/todont/server.db"
        token = "servertoken"

        [ntfy]
        topic = "todont-abc"
        nag_minutes = 0
    "#;

    #[test]
    fn server_shows_token_topic_and_placeholder_url() {
        let out = show(&parse(SERVER));
        assert!(out.contains("sync token    servertoken"), "{out}");
        assert!(out.contains("subscribe to  https://ntfy.sh/todont-abc"));
        assert!(out.contains("nags          off"));
        assert!(
            out.contains(
                "td init --url https://<your-url> --token servertoken"
            )
        );
    }

    #[test]
    fn server_that_is_also_a_client_ignores_its_loopback_url() {
        let text = format!(
            "{SERVER}\n[sync]\nserver = \"http://127.0.0.1:8787\"\n\
             token = \"servertoken\"\n"
        );
        let out = show(&parse(&text));
        assert!(out.contains("https://<your-url>"), "{out}");
    }

    #[test]
    fn client_repeats_its_own_url() {
        let out = show(&parse(
            "[sync]\nserver = \"https://todo.example.net\"\ntoken = \"t\"\n",
        ));
        assert!(
            out.contains("td init --url https://todo.example.net --token t"),
            "{out}"
        );
        assert!(!out.contains("Server (td serve)"));
    }

    #[test]
    fn empty_config_says_how_to_start() {
        let out = show(&parse(""));
        assert!(out.contains("Nothing configured yet"));
        assert!(!out.contains("td init --url"));
    }

    #[test]
    fn setup_link_is_encoded() {
        assert_eq!(
            setup_link("https://todo.example.net:8443/x", "a+b/c=d"),
            "todont://setup?url=https%3A%2F%2Ftodo.example.net%3A8443%2Fx\
             &token=a%2Bb%2Fc%3Dd"
        );
    }
}

//! WebDAV/CalDAV HTTP requests (PROPFIND, REPORT, GET, PUT, DELETE).

use base64::Engine;
use std::{sync::OnceLock, time::Duration};

pub enum Cred {
    Basic { user: String, password: String },
    Bearer(String),
}

/// Account credentials and the domains of its provider: the `Authorization`
/// header is sent only to those domains (and their subdomains), never to the
/// website of the email's domain, to redirects or to hrefs on other hosts.
pub struct Auth {
    pub cred: Cred,
    pub sites: Vec<String>,
}

impl Auth {
    pub fn allows(&self, host: &str) -> bool {
        let h = host.trim_end_matches('.').to_ascii_lowercase();
        self.sites.iter().any(|s| h == *s || h.strip_suffix(s.as_str()).is_some_and(|rest| rest.ends_with('.')))
    }

    fn header(&self) -> String {
        match &self.cred {
            Cred::Basic { user, password } => {
                format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}")))
            }
            Cred::Bearer(t) => format!("Bearer {t}"),
        }
    }
}

/// "Site" of a host: last two labels, three for domains like `co.uk`,
/// `com.br` (an approximation without the Public Suffix List, on the safe side:
/// when in doubt the site is narrower, not wider).
pub fn site_of(host: &str) -> String {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = h.split('.').filter(|l| !l.is_empty()).collect();
    let n = labels.len();
    if n <= 2 {
        return h;
    }
    let sld = labels[n - 2];
    let short_sld = labels[n - 1].len() == 2 && matches!(sld, "co" | "com" | "net" | "org" | "gov" | "edu" | "ac" | "or" | "ne" | "go");
    labels[n - if short_sld { 3 } else { 2 }..].join(".")
}

pub struct Resp {
    pub status: u16,
    pub etag: Option<String>,
    /// Final URL, after any redirect (to resolve relative hrefs)
    pub url: String,
    pub body: String,
}

impl Resp {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Dedicated agent: redirects followed by hand (see `request`), WebDAV methods allowed.
fn agent() -> &'static ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
            .http_status_as_error(false)
            .max_redirects(0)
            .allow_non_standard_methods(true)
            .timeout_global(Some(Duration::from_secs(40)))
            .user_agent("Yatagarasu")
            .build()
            .into()
    })
}

pub fn join(base: &str, href: &str) -> String {
    url::Url::parse(base).and_then(|b| b.join(href)).map(|u| u.to_string()).unwrap_or_else(|_| href.to_string())
}

/// One request, following up to 5 redirects with the same method and body
/// (ureq would turn PROPFIND/REPORT into GET).
pub fn request(auth: &Auth, method: &str, url: &str, headers: &[(&str, &str)], body: Option<&str>) -> Result<Resp, String> {
    let mut url = url.to_string();
    for _ in 0..5 {
        let parsed = url::Url::parse(&url).map_err(|_| tr!("Invalid calendar address: {0}", url))?;
        if parsed.scheme() != "https" {
            return Err(tr!("The calendar server must use https"));
        }
        let host = parsed.host_str().unwrap_or("server").to_string();
        let trusted = auth.allows(&host);
        let mut b = ureq::http::Request::builder().method(method).uri(url.as_str());
        if trusted {
            b = b.header("Authorization", auth.header());
        }
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let net = |e: ureq::Error| format!("{host}: {e}");
        let mut resp = match body {
            Some(text) => agent().run(b.body(text.to_string()).map_err(|e| e.to_string())?).map_err(net)?,
            None => agent().run(b.body(()).map_err(|e| e.to_string())?).map_err(net)?,
        };
        let status = resp.status().as_u16();
        let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        if matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(loc) = header("location")
        {
            url = join(&url, &loc);
            continue;
        }
        let etag = header("etag");
        let body = resp
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| format!("{host}: {e}"))?;
        if status == 401 {
            return Err(if trusted {
                tr!("{0}: credentials rejected by the calendar server", host)
            } else {
                tr!("{0} asks for credentials but is not a server of the mail provider: not sent", host)
            });
        }
        return Ok(Resp { status, etag, url, body });
    }
    Err(tr!("Too many redirects from the calendar server"))
}

pub fn propfind(auth: &Auth, url: &str, depth: &str, body: &str) -> Result<Resp, String> {
    request(auth, "PROPFIND", url, &[("Depth", depth), ("Content-Type", "application/xml; charset=utf-8")], Some(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_only_for_provider_sites() {
        let a = Auth { cred: Cred::Bearer("t".into()), sites: vec!["icloud.com".into()] };
        assert!(a.allows("caldav.icloud.com"));
        assert!(a.allows("p42-caldav.icloud.com."));
        assert!(a.allows("icloud.com"));
        assert!(!a.allows("evilicloud.com"));
        assert!(!a.allows("icloud.com.evil.test"));
        assert_eq!(site_of("imap.mail.me.com"), "me.com");
        assert_eq!(site_of("mail.example.co.uk"), "example.co.uk");
        assert_eq!(site_of("imap.fastmail.com"), "fastmail.com");
        assert_eq!(site_of("localhost"), "localhost");
    }
}

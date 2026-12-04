//! Composition (RFC 5322, with attachments) and sending over SMTP with lettre.

use crate::config::{Account, Security};
use crate::mail::Creds;
use lettre::{
    message::{header::ContentType, Attachment, Mailbox, MultiPart, SinglePart},
    transport::smtp::authentication::{Credentials, Mechanism},
    Message, SmtpTransport, Transport,
};
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outgoing {
    pub account: String,
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    /// `AttachState` tokens
    #[serde(default)]
    pub attachments: Vec<String>,
    /// draft on the server to delete after sending (or to replace when saving)
    pub draft_uid: Option<u32>,
    pub draft_folder: Option<String>,
}

fn parse_mailbox(s: &str) -> Result<Mailbox, String> {
    s.trim()
        .parse::<Mailbox>()
        .map_err(|e| tr!("Invalid address “{0}”: {1}", s, e))
}

/// New Message-ID, on the sender's domain.
pub fn new_message_id(account: &Account) -> String {
    let mut b = [0u8; 12];
    let _ = getrandom::fill(&mut b);
    let rand: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let domain = account.email.rsplit('@').next().filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')).unwrap_or("yatagarasu.local");
    format!("<{rand}.yatagarasu@{domain}>")
}

/// Builds the message. `draft` = true allows empty recipients.
pub fn build(
    account: &Account,
    out: &Outgoing,
    files: Vec<(String, String, Vec<u8>)>,
    message_id: &str,
    draft: bool,
) -> Result<Message, String> {
    let from = Mailbox::new(
        (!account.name.is_empty()).then(|| account.name.clone()),
        account.email.parse().map_err(|e: lettre::address::AddressError| tr!("Invalid sender: {0}", e))?,
    );
    let mut b = Message::builder().from(from).subject(&out.subject).message_id(Some(message_id.to_string()));
    let mut rcpt = 0;
    for to in out.to.iter().filter(|s| !s.trim().is_empty()) {
        b = b.to(parse_mailbox(to)?);
        rcpt += 1;
    }
    for cc in out.cc.iter().filter(|s| !s.trim().is_empty()) {
        b = b.cc(parse_mailbox(cc)?);
        rcpt += 1;
    }
    for bcc in out.bcc.iter().filter(|s| !s.trim().is_empty()) {
        b = b.bcc(parse_mailbox(bcc)?);
        rcpt += 1;
    }
    if rcpt == 0 {
        if !draft {
            return Err(tr!("Add at least one recipient"));
        }
        // draft without recipients: lettre still wants a valid envelope
        let me: lettre::Address = account.email.parse().map_err(|e: lettre::address::AddressError| tr!("Invalid sender: {0}", e))?;
        b = b.envelope(lettre::address::Envelope::new(Some(me.clone()), vec![me]).map_err(|e| e.to_string())?);
    }
    if let Some(id) = &out.in_reply_to {
        b = b.in_reply_to(id.clone());
    }
    if !out.references.is_empty() {
        b = b.references(out.references.join(" "));
    }
    let text = SinglePart::builder().header(ContentType::TEXT_PLAIN).body(out.body.clone());
    let email = if files.is_empty() {
        b.singlepart(text)
    } else {
        let mut mp = MultiPart::mixed().singlepart(text);
        for (name, mime, data) in files {
            let ct = ContentType::parse(&mime).unwrap_or(ContentType::parse("application/octet-stream").unwrap());
            mp = mp.singlepart(Attachment::new(name).body(data, ct));
        }
        b.multipart(mp)
    };
    let email = email.map_err(|e| e.to_string())?;
    // The server side of a draft must not see Bcc in the headers: lettre
    // removes them from `formatted()`, so a reopened draft loses them (documented).
    Ok(email)
}

/// Sends the message. With `keep_raw` it also returns the RFC 5322 form for the
/// copy in "Sent"; without it, it is not generated (up to ~33 MB saved with large
/// attachments, for servers that store the copy themselves).
pub fn send(account: &Account, creds: &Creds, email: &Message, keep_raw: bool) -> Result<Option<Vec<u8>>, String> {
    let builder = match account.smtp_security {
        Security::Tls => SmtpTransport::relay(&account.smtp_host),
        Security::Starttls => SmtpTransport::starttls_relay(&account.smtp_host),
    }
    .map_err(|e| e.to_string())?;
    let (secret, mechanisms) = match creds {
        Creds::Password(p) => (p.clone(), vec![Mechanism::Plain, Mechanism::Login]),
        Creds::Bearer(t) => (t.clone(), vec![Mechanism::Xoauth2]),
    };
    let mailer = builder
        .port(account.smtp_port)
        .timeout(Some(Duration::from_secs(60)))
        .credentials(Credentials::new(account.username.clone(), secret))
        .authentication(mechanisms)
        .build();
    mailer.send(email).map_err(|e| {
        if matches!(creds, Creds::Bearer(_)) {
            crate::oauth::invalidate(&account.id);
        }
        let auth_failed = matches!(creds, Creds::Password(_)) && {
            let t = e.to_string();
            t.contains("535") || t.contains("534") || t.to_ascii_lowercase().contains("authentication")
        };
        let hint = if auth_failed { crate::mail::password_hint(&account.smtp_host) } else { "" };
        tr!("Sending failed: {0}{1}", e, hint)
    })?;
    Ok(keep_raw.then(|| email.formatted()))
}

/// Large providers already save a copy of the sent message themselves.
pub fn server_saves_sent(account: &Account) -> bool {
    let h = account.smtp_host.to_lowercase();
    ["gmail.com", "googlemail.com", "office365.com", "outlook.com", "icloud.com", "me.com"]
        .iter()
        .any(|d| h.ends_with(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out() -> Outgoing {
        Outgoing {
            account: "a".into(),
            to: vec!["Bob <bob@example.test>".into()],
            cc: vec![],
            bcc: vec!["hidden@example.test".into()],
            subject: "Test".into(),
            body: "hello".into(),
            in_reply_to: None,
            references: vec![],
            attachments: vec![],
            draft_uid: None,
            draft_folder: None,
        }
    }

    #[test]
    fn attachments_and_headers() {
        let acc = Account { email: "me@example.test".into(), name: "Me".into(), ..Default::default() };
        let id = new_message_id(&acc);
        assert!(id.ends_with("@example.test>"));
        let m = build(&acc, &out(), vec![("a.pdf".into(), "application/pdf".into(), b"%PDF-1".to_vec())], &id, false).unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(raw.contains("multipart/mixed"));
        assert!(raw.contains("filename=\"a.pdf\""));
        assert!(raw.contains(&format!("Message-ID: {id}")));
        assert!(!raw.contains("hidden@"), "Bcc in the headers");
        let mut empty = out();
        empty.to.clear();
        empty.bcc.clear();
        assert!(build(&acc, &empty, vec![], &id, false).is_err());
        assert!(build(&acc, &empty, vec![], &id, true).is_ok());
    }
}

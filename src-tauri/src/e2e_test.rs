//! End-to-end tests against a real IMAP/SMTP server (e.g. GreenMail).
//! IMAP: Dovecot on localhost:4993 (TLS) and :4143 (STARTTLS), password "pass".
//! SMTP: GreenMail on localhost:3465, password "pass".
//! Run with: YATA_E2E=1 SSL_CERT_FILE=ca.pem cargo test e2e -- --ignored --nocapture
//! Without GreenMail the message is only built, not sent
//! (`YATA_E2E_SMTP=1` to send it); XOAUTH2 only with `YATA_E2E_OAUTH=1`
//! (Dovecot with an OAuth2 passdb via introspection).

use crate::{config::{Account, Security}, mail::{self, Creds}, smtp};

fn account() -> Account {
    Account {
        name: "Mario Rossi".into(),
        email: "mario@localhost".into(),
        username: "mario".into(),
        imap_host: "localhost".into(),
        imap_port: 4993,
        imap_security: Security::Tls,
        smtp_host: "localhost".into(),
        smtp_port: 3465,
        smtp_security: Security::Tls,
        id: "e2e".into(),
        ..Default::default()
    }
}

const HTML_MAIL: &str = "From: Luisa Bianchi <luisa@example.com>\r\nTo: mario@localhost\r\nSubject: =?UTF-8?Q?Caf=C3=A9_meeting?=\r\nMessage-ID: <abc123@example.com>\r\nDate: Wed, 25 Nov 2026 10:00:00 +0100\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"MIX\"\r\n\r\n--MIX\r\nContent-Type: multipart/related; boundary=\"REL\"\r\n\r\n--REL\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<p>Hi Mario, see you on Thursday at 3 pm?</p><img src=3D\"cid:logo@x\"><img src=3D\"https://tracker.example/p.gif\">\r\n--REL\r\nContent-Type: image/png\r\nContent-ID: <logo@x>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n--REL--\r\n--MIX\r\nContent-Type: application/pdf; name=\"agenda.pdf\"\r\nContent-Disposition: attachment; filename=\"agenda.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--MIX--\r\n";

#[test]
#[ignore]
fn e2e() {
    if std::env::var("YATA_E2E").is_err() {
        return;
    }
    let mut acc = account();
    // empty mailbox on every run (with XOAUTH2 the user of the test token is needed)
    if std::env::var("YATA_E2E_OAUTH").is_err() {
        acc.username = format!("e2e{}", std::process::id());
    }
    // SMTP sending
    let pw = Creds::Password("pass".into());
    let out = smtp::Outgoing {
        account: "e2e".into(),
        attachments: vec![],
        draft_uid: None,
        draft_folder: None,
        to: vec!["mario@localhost".into()],
        cc: vec![],
        bcc: vec![],
        subject: "Test from Yatagarasu ☕".into(),
        body: "Hello!\nThis is a test.".into(),
        in_reply_to: Some("<abc123@example.com>".into()),
        references: vec!["<abc123@example.com>".into()],
    };
    let id = smtp::new_message_id(&acc);
    let files = vec![("note.txt".to_string(), "text/plain".to_string(), b"outgoing attachment".to_vec())];
    let email = smtp::build(&acc, &out, files, &id, false).expect("build");
    let raw = if std::env::var("YATA_E2E_SMTP").is_ok() {
        // without keep_raw no copy for "Sent" is generated
        assert!(smtp::send(&acc, &pw, &email, false).expect("smtp").is_none());
        smtp::send(&acc, &pw, &email, true).expect("smtp").expect("RFC 5322 copy")
    } else {
        email.formatted()
    };
    assert!(!raw.is_empty());
    let cache = crate::cache::Cache::memory();
    let roles = mail::Roles::default();

    // STARTTLS
    let mut st = acc.clone();
    st.imap_port = 4143;
    st.imap_security = Security::Starttls;
    mail::connect(&st, &pw).expect("imap starttls").logout().ok();

    let mut s = mail::Imap::new(mail::connect(&acc, &pw).expect("imap connect"));
    s.append("INBOX", HTML_MAIL.as_bytes()).finish().expect("append");
    s.append("INBOX", &raw).finish().expect("append plain");

    println!("capabilities: {:?}", s.caps);
    assert!(s.caps.condstore, "Dovecot supports CONDSTORE: ENABLE succeeded");
    let folders = mail::list_folders(&mut s).expect("folders");
    println!("folders: {:?}", folders.iter().map(|f| (&f.path, &f.role, f.unread)).collect::<Vec<_>>());
    assert!(folders.iter().any(|f| f.role.as_deref() == Some("inbox")));
    assert!(folders.iter().any(|f| f.role.as_deref() == Some("trash")));
    // LIST-STATUS and the classic method give the same folders and the same unread counts in the inbox
    let caps = s.caps;
    s.caps.list_status = false;
    let classic = mail::list_folders(&mut s).expect("classic folders");
    s.caps = caps;
    assert_eq!(
        folders.iter().map(|f| &f.path).collect::<Vec<_>>(),
        classic.iter().map(|f| &f.path).collect::<Vec<_>>()
    );
    let inbox_unread = |v: &[mail::Folder]| v.iter().find(|f| f.role.as_deref() == Some("inbox")).unwrap().unread;
    assert_eq!(inbox_unread(&folders), inbox_unread(&classic));
    assert_eq!(inbox_unread(&folders), 2, "two new unread messages");
    assert_eq!(mail::folder_unread(&mut s, "INBOX").unwrap(), 2);

    let page = mail::list_messages(&mut s, "INBOX", 0, 50).expect("list");
    for m in &page.messages {
        println!("· [{}] {} — {:?} — «{}» att={}", m.uid, m.subject, m.from.as_ref().map(|c| &c.address), m.preview, m.has_attachments);
    }
    assert!(page.messages.len() >= 2);
    let html = page.messages.iter().find(|m| m.subject.contains("Café meeting")).expect("html mail");
    if html.preview.is_empty() { println!("(server without partial FETCH: previews disabled)"); }
    assert!(html.has_attachments);

    let full = mail::get_message(&mut s, "INBOX", html.uid).expect("get");
    let h = full.html.clone().unwrap();
    // inline images arrive only once, separately (no amplification)
    assert!(h.contains("cid:logo@x"), "cid reference lost: {h}");
    assert_eq!(full.inline.len(), 1);
    assert_eq!(full.inline[0].cid, "logo@x");
    // the inline image bytes arrive separately, not as Base64 in the message
    let (raw_html, _, _) = mail::download(&mut s, "INBOX", html.uid).unwrap();
    let (_, inline) = mail::parse_full_with_inline(&raw_html, "INBOX", html.uid, false, false).unwrap();
    assert_eq!(inline[0].bytes, b"\x89PNG\r\n\x1a\n");
    assert_eq!(full.inline[0].size, 8);
    assert_eq!(full.attachments.len(), 1, "{:?}", full.attachments.iter().map(|a| &a.name).collect::<Vec<_>>());
    assert_eq!(full.attachments[0].name, "agenda.pdf");
    assert_eq!(full.message_id.as_deref(), Some("abc123@example.com"));
    println!("text: {}", full.text);

    let plain = page.messages.iter().find(|m| m.subject.contains("Test from")).expect("plain mail");
    let pf = mail::get_message(&mut s, "INBOX", plain.uid).expect("get plain");
    assert!(pf.text.contains("This is a test"));
    assert!(pf.references.iter().any(|r| r.contains("abc123")));
    assert_eq!(pf.in_reply_to.as_deref(), Some("abc123@example.com"));
    // outgoing attachment arrived and reusable for forwarding
    let (raw_plain, _, _) = mail::download(&mut s, "INBOX", plain.uid).unwrap();
    let parts = mail::attachment_parts(&raw_plain).expect("parts");
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].0, "note.txt");
    assert_eq!(parts[0].2, b"outgoing attachment");

    // conversation: the reply and the original find each other
    let ctx = mail::ThreadCtx { roles: &roles, cache: &cache, account: "e2e" };
    let th = mail::thread(&mut s, &ctx, "INBOX", None, &["abc123@example.com".to_string()]).expect("thread");
    assert!(th.len() >= 2, "conversation: {:?}", th.iter().map(|m| &m.subject).collect::<Vec<_>>());
    // the summaries downloaded for the conversation stay in the cache, with the references:
    // next time the conversation is found without network, starting from any of them
    assert!(cache.summary("e2e", "INBOX", html.uid).is_some());
    let local = cache.thread("e2e", &["<abc123@example.com>".to_string()]);
    assert_eq!(local.len(), 2, "local conversation: {:?}", local.iter().map(|m| &m.subject).collect::<Vec<_>>());
    // and local search finds them immediately
    assert_eq!(cache.search("e2e", "INBOX", "meeting", 10).len(), 1);

    // drafts: save, replace, the old one disappears
    let mut d = smtp::Outgoing { to: vec![], bcc: vec![], subject: "Draft 1".into(), body: "first version".into(), in_reply_to: None, references: vec![], ..out };
    let id1 = smtp::new_message_id(&acc);
    let raw1 = smtp::build(&acc, &d, vec![], &id1, true).unwrap().formatted();
    let (dfolder, uid1) = mail::save_draft(&mut s, &raw1, &id1, None, &roles).expect("draft");
    let uid1 = uid1.expect("draft uid");
    d.subject = "Draft 2".into();
    let id2 = smtp::new_message_id(&acc);
    let raw2 = smtp::build(&acc, &d, vec![], &id2, true).unwrap().formatted();
    // Drafts folder already known (from the folder cache): no LIST
    let known = mail::Roles::from_folders(&folders);
    assert_eq!(known.drafts.as_deref(), Some(dfolder.as_str()));
    let (_, uid2) = mail::save_draft(&mut s, &raw2, &id2, Some(uid1), &known).expect("draft 2");
    let drafts = mail::list_messages(&mut s, &dfolder, 0, 10).unwrap();
    assert_eq!(drafts.total, 1, "the previous draft should have been deleted");
    assert_eq!(drafts.messages[0].uid, uid2.unwrap());
    assert!(mail::get_message(&mut s, &dfolder, uid2.unwrap()).unwrap().draft);

    mail::set_flag(&mut s, "INBOX", plain.uid, "flagged", true).expect("flag");
    let page = mail::list_messages(&mut s, "INBOX", 0, 50).unwrap();
    assert!(page.messages.iter().find(|m| m.uid == plain.uid).unwrap().flagged);
    assert!(page.messages.iter().find(|m| m.uid == html.uid).unwrap().seen);

    let found = mail::search(&mut s, &cache, "e2e", "INBOX", "meeting").expect("search");
    assert_eq!(found.messages.len(), 1);
    // the text of the message is found only by the server
    let body = mail::search(&mut s, &cache, "e2e", "INBOX", "This is a test").expect("text search");
    assert_eq!(body.messages.len(), 1);

    let path = mail::save_attachment(&raw_html, full.attachments[0].index).expect("save att");
    assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4\n");
    std::fs::remove_file(path).ok();

    mail::append_sent(&mut s, &raw, &roles).expect("append sent");
    assert_eq!(mail::list_messages(&mut s, "Sent", 0, 10).unwrap().total, 1);

    mail::move_message(&mut s, "INBOX", plain.uid, "Trash").expect("move");
    assert_eq!(mail::list_messages(&mut s, "Trash", 0, 10).unwrap().total, 1);
    // XOAUTH2: valid token accepted (Dovecot checks it with introspection), fake token rejected
    if std::env::var("YATA_E2E_OAUTH").is_ok() {
        mail::connect(&acc, &Creds::Bearer("tok-mario".into())).expect("xoauth2").logout().ok();
        assert!(mail::connect(&acc, &Creds::Bearer("tok-fake".into())).is_err());
    }

    // real-time mail
    crate::idle::tests::idle_wakes_on_new_mail(&acc, &pw);
    println!("OK end-to-end");
}

/// A slow operation on the background connection (a server search that takes
/// seconds) must not block the click connection. Needs `XDG_CONFIG_HOME`
/// pointing to a test folder (containing "yata-e2e").
#[test]
#[ignore]
fn e2e_lanes_do_not_block() {
    use crate::config::{self, AppConfig};
    use mail::Lane;
    use std::{sync::Arc, time::{Duration, Instant}};
    if std::env::var("YATA_E2E").is_err() {
        return;
    }
    let dir = std::env::var("XDG_CONFIG_HOME").unwrap_or_default();
    assert!(dir.contains("yata-e2e"), "set XDG_CONFIG_HOME to a test folder");
    let mut acc = account();
    acc.fallback_password = Some("pass".into());
    config::save(&AppConfig { accounts: vec![acc], ..Default::default() }).unwrap();

    let st = Arc::new(mail::ImapState::default());
    let bg = {
        let st = st.clone();
        std::thread::spawn(move || {
            st.with_lane("e2e", Lane::Background, |s| {
                s.noop().map_err(|e| e.to_string())?;
                std::thread::sleep(Duration::from_secs(4));
                Ok(())
            })
        })
    };
    std::thread::sleep(Duration::from_millis(500));
    let t = Instant::now();
    let folders = st.with_lane("e2e", Lane::Ui, mail::list_folders).expect("folders");
    let waited = t.elapsed();
    println!("folders: {} in {waited:?} while the background is busy", folders.len());
    assert!(waited < Duration::from_secs(2), "clicks waited for the background: {waited:?}");
    bg.join().unwrap().expect("background");
    // reused sessions: they pass the check NOOP
    let t = Instant::now();
    st.with_lane("e2e", Lane::Ui, mail::list_folders).expect("ui reuse");
    st.with_lane("e2e", Lane::Background, mail::list_folders).expect("bg reuse");
    println!("reuse: {:?}", t.elapsed());
    // idle sessions closed, and reopened by themselves at the next operation
    std::thread::sleep(Duration::from_millis(50));
    st.close_idle(Duration::from_millis(10));
    st.close_lane("e2e", Lane::Ui);
    st.with_lane("e2e", Lane::Ui, mail::list_folders).expect("after closing");
}

/// Incremental sync with the cache: new messages, flags changed on the
/// server, deleted messages, prefetch of the bodies.
#[test]
#[ignore]
fn e2e_cache_sync() {
    use crate::cache::Cache;
    if std::env::var("YATA_E2E").is_err() {
        return;
    }
    let mut acc = account();
    acc.username = format!("cache{}", std::process::id()); // empty mailbox on every run
    let mut s = mail::Imap::new(mail::connect(&acc, &Creds::Password("pass".into())).expect("login"));
    let cache = Cache::memory();
    let mail_n = |n: u32| format!("From: a@example.com\r\nTo: b@example.com\r\nSubject: number {n}\r\nMessage-ID: <n{n}@x>\r\nDate: Wed, 25 Nov 2026 10:0{n}:00 +0100\r\n\r\nmessage body {n}\r\n");
    for n in 1..=3 {
        s.append("INBOX", mail_n(n).as_bytes()).finish().unwrap();
    }
    let p = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 50).unwrap();
    assert_eq!((p.total, p.messages.len()), (3, 3));
    assert_eq!(p.messages[0].subject, "number 3");
    assert!(p.messages.iter().all(|m| m.size > 0));
    assert_eq!(cache.page("e2e", "INBOX", 0, 50).unwrap().messages.len(), 3, "saved in the cache");

    // CONDSTORE: nothing changed on the server → the window comes from the cache,
    // without FETCH. It shows from a flag changed only in the cache, which stays as it is.
    let uid3 = p.messages[0].uid;
    cache.set_flag("e2e", "INBOX", uid3, "seen", true);
    let p = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 50).unwrap();
    assert!(p.messages[0].seen, "answer from the cache: no FETCH");
    assert_eq!(p.messages.len(), 3);
    cache.set_flag("e2e", "INBOX", uid3, "seen", false);

    // flag changed by another client: CHANGEDSINCE brings only that one
    let mut other = mail::Imap::new(mail::connect(&acc, &Creds::Password("pass".into())).expect("login 2"));
    mail::set_flag(&mut other, "INBOX", uid3, "flagged", true).unwrap();
    let p = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 50).unwrap();
    assert!(p.messages.iter().find(|m| m.uid == uid3).unwrap().flagged, "flag changed elsewhere");
    assert!(!p.messages[0].seen);
    // smaller window already covered, and contiguous continuation (scroll)
    assert_eq!(mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 2).unwrap().messages.len(), 2);
    let more = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 2, 2).unwrap();
    assert_eq!(more.messages.len(), 1);

    // flag changed by another client and a new message
    let uid1 = p.messages.iter().find(|m| m.subject == "number 1").unwrap().uid;
    other.select("INBOX").unwrap();
    other.uid_store(uid1.to_string(), "+FLAGS.SILENT (\\Seen)").unwrap();
    s.append("INBOX", mail_n(4).as_bytes()).finish().unwrap();
    let p = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 50).unwrap();
    assert_eq!(p.messages.len(), 4);
    assert!(p.messages.iter().find(|m| m.uid == uid1).unwrap().seen, "flag updated");
    assert!(cache.summary("e2e", "INBOX", uid1).unwrap().seen);

    // deleted by another client
    mail::delete_uid(&mut other, "INBOX", uid1).unwrap();
    let _ = other.logout();
    let p = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 50).unwrap();
    assert_eq!((p.total, p.messages.len()), (3, 3));
    assert!(cache.summary("e2e", "INBOX", uid1).is_none(), "removed from the cache");

    // prefetch: bodies in the cache, messages still unread
    let uids: Vec<u32> = p.messages.iter().map(|m| m.uid).collect();
    assert_eq!(mail::prefetch(&mut s, &cache, "e2e", "INBOX", &uids).unwrap(), 3);
    assert!(cache.missing_bodies("e2e", "INBOX", &uids).is_empty());
    let raw = cache.body("e2e", "INBOX", uids[0]).unwrap();
    let full = mail::parse_full(&raw, "INBOX", uids[0], false, false).unwrap();
    assert!(full.text.contains("message body"));
    let p = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 50).unwrap();
    assert!(p.messages.iter().all(|m| !m.seen), "BODY.PEEK does not mark as read");
    // after EXAMINE (prefetch) the folder goes back to read-write for flags
    mail::prefetch(&mut s, &cache, "e2e", "INBOX", &uids[..1]).unwrap();
    mail::set_flag(&mut s, "INBOX", uids[0], "seen", true).expect("STORE after EXAMINE");
    mail::set_flag(&mut s, "INBOX", uids[1], "seen", true).expect("STORE without a new SELECT");
    // moved by us: cache updated immediately, the sync afterwards is consistent
    mail::move_message(&mut s, "INBOX", uids[0], "Trash").unwrap();
    cache.remove("e2e", "INBOX", uids[0]);
    let p = mail::sync_page(&mut s, &cache, "e2e", "INBOX", 0, 50).unwrap();
    assert_eq!((p.total, p.messages.len()), (2, 2));
    assert!(p.messages.iter().find(|m| m.uid == uids[1]).unwrap().seen);
    let _ = s.logout();
}

/// Multi-selection: flags and moves on many UIDs, with non-contiguous sets and
/// more UIDs than one command carries.
#[test]
#[ignore]
fn e2e_bulk() {
    if std::env::var("YATA_E2E").is_err() {
        return;
    }
    let mut acc = account();
    acc.username = format!("bulk{}", std::process::id()); // empty mailbox on every run
    let mut s = mail::Imap::new(mail::connect(&acc, &Creds::Password("pass".into())).expect("login"));
    let _ = s.create("Projects");
    let _ = s.create("Trash");
    let n = 620; // over one chunk of UIDs
    for i in 0..n {
        let m = format!("From: a@example.com\r\nTo: b@example.com\r\nSubject: bulk {i}\r\nMessage-ID: <bulk{i}@x>\r\n\r\nbody {i}\r\n");
        s.append("INBOX", m.as_bytes()).finish().unwrap();
    }
    s.select("INBOX").unwrap();
    let mut uids: Vec<u32> = s.uid_search("ALL").unwrap().into_iter().collect();
    uids.sort_unstable();
    assert_eq!(uids.len(), n);
    let count = |s: &mut mail::Imap, folder: &str, q: &str| {
        s.select(folder).unwrap();
        s.uid_search(q).unwrap().len()
    };

    // every other message: scattered UIDs, two chunks
    let odd: Vec<u32> = uids.iter().copied().step_by(2).collect();
    mail::set_flags(&mut s, "INBOX", &odd, "seen", true).expect("bulk seen");
    assert_eq!(count(&mut s, "INBOX", "SEEN"), odd.len());
    mail::set_flags(&mut s, "INBOX", &uids, "flagged", true).expect("bulk flag");
    assert_eq!(count(&mut s, "INBOX", "FLAGGED"), n);
    mail::set_flags(&mut s, "INBOX", &odd, "flagged", false).expect("bulk unflag");
    assert_eq!(count(&mut s, "INBOX", "FLAGGED"), n - odd.len());
    assert!(mail::set_flags(&mut s, "INBOX", &odd, "deleted", true).is_err(), "only known flags");
    mail::set_flags(&mut s, "INBOX", &[], "seen", true).expect("nothing to do");

    // move: scattered over two chunks, then a contiguous range into a folder
    mail::move_messages(&mut s, "INBOX", &odd, "Trash").expect("bulk move");
    assert_eq!(count(&mut s, "INBOX", "ALL"), n - odd.len());
    assert_eq!(count(&mut s, "Trash", "ALL"), odd.len());
    assert_eq!(count(&mut s, "Trash", "SEEN"), odd.len(), "flags travel with the messages");
    let rest: Vec<u32> = uids.iter().copied().skip(1).step_by(2).take(5).collect();
    mail::move_messages(&mut s, "INBOX", &rest, "Projects").expect("move to folder");
    assert_eq!(count(&mut s, "Projects", "ALL"), 5);
    assert!(mail::move_messages(&mut s, "INBOX", &rest, "Bad\r\nA1 DELETE INBOX").is_err(), "target validated");
    assert_eq!(count(&mut s, "INBOX", "ALL"), n - odd.len() - 5);

    // undo: back by Message-ID; an older copy already there stays
    let roles = mail::Roles::default();
    s.append("Trash", b"Message-ID: <bulk1@x>\r\nSubject: older copy\r\n\r\nold\r\n").finish().unwrap();
    let inbox = count(&mut s, "INBOX", "ALL");
    // uids[1], [3], [5]… up to [9] went to Projects: back they come
    let ids: Vec<String> = [1, 3, 5, 7, 9].iter().map(|i| format!("bulk{i}@x")).collect();
    let (gone, found) = mail::undo_move(&mut s, "Projects", "INBOX", &ids, &roles).expect("undo");
    assert_eq!((gone.len(), found), (5, 5));
    assert_eq!(count(&mut s, "Projects", "ALL"), 0);
    assert_eq!(count(&mut s, "INBOX", "ALL"), inbox + 5);
    // of two copies in the Trash, the one that arrived last
    let last = *s.uid_search("HEADER Message-ID \"<bulk1@x>\"").unwrap().iter().max().unwrap();
    mail::move_messages(&mut s, "INBOX", &[last], "Trash").unwrap();
    assert_eq!(mail::undo_move(&mut s, "Trash", "INBOX", &["bulk1@x".into()], &roles).unwrap().1, 1);
    assert_eq!(count(&mut s, "Trash", "SUBJECT \"older copy\""), 1);
    assert_eq!(mail::undo_move(&mut s, "Trash", "INBOX", &["gone@x".into()], &roles).unwrap().1, 0);
    assert!(mail::undo_move(&mut s, "Trash", "INBOX", &["a@x\r\nA1 LOGOUT".into()], &roles).is_err(), "ids validated");
    let _ = s.logout();
}

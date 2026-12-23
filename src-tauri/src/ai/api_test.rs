//! The services are played by a small server on this computer: no test uses the
//! network, a key or the user's configuration.

use super::*;
use std::{
    io::Write,
    net::TcpListener,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
};

type Seen = Arc<Mutex<Vec<String>>>;

/// Answers each request with what `answer` says of it: status and body. Gives
/// the address and the requests received.
fn server(answer: impl Fn(&str) -> (u16, String) + Send + 'static) -> (String, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", l.local_addr().unwrap());
    let seen: Seen = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in l.incoming().flatten() {
            let mut r = BufReader::new(conn);
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            r.read_exact(&mut body).unwrap();
            let request = format!("{head}\n{}", String::from_utf8_lossy(&body));
            let (status, text) = answer(&request);
            log.lock().unwrap().push(request);
            let _ = write!(r.get_mut(), "HTTP/1.1 {status} X\r\nLocation: https://evil.test/\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}", text.len());
        }
    });
    (base, seen)
}

fn to(kind: &str, base: &str) -> Target {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = format!("test-{}", N.fetch_add(1, Ordering::Relaxed));
    Target { id, name: "My AI".into(), adapter: adapters::find(kind).unwrap(), base: base.into(), key: "SECRET-KEY".into(), model: "m1".into() }
}

fn ask(t: &Target) -> (Result<(), Failure>, String) {
    let mut out = String::new();
    let r = t.generate("hello", Duration::from_secs(5), &mut |s| {
        out.push_str(&s);
        true
    });
    (r, out)
}

const CHAT: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"there\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
const LIST: &str = r#"{"data":[{"id":"m1"},{"id":"m2"}]}"#;

#[test]
fn every_service_answers_in_its_own_way() {
    for (kind, path, key, answer) in [
        ("anthropic", "POST /v1/messages ", "x-api-key: SECRET-KEY", "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi there\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n"),
        ("openai", "POST /v1/chat/completions ", "authorization: Bearer SECRET-KEY", CHAT),
        ("gemini", "POST /v1/models/m1:streamGenerateContent?alt=sse ", "x-goog-api-key: SECRET-KEY", "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hi there\"}]},\"finishReason\":\"STOP\"}]}\r\n\r\n"),
        ("compatible", "POST /v1/chat/completions ", "authorization: Bearer SECRET-KEY", CHAT),
        // one that does not stream
        ("compatible", "POST /v1/chat/completions ", "authorization: Bearer SECRET-KEY", "{\n\"choices\":[{\"message\":{\"content\":\"Hi there\"},\"finish_reason\":\"stop\"}]}"),
    ] {
        let (base, seen) = server(move |_| (200, answer.into()));
        let (r, out) = ask(&to(kind, &base));
        assert!(r.is_ok(), "{kind}: {r:?}");
        assert_eq!(out, "Hi there", "{kind}");
        let seen = seen.lock().unwrap();
        assert!(seen[0].starts_with(path), "{kind}: {}", seen[0]);
        assert!(seen[0].to_lowercase().contains(&key.to_lowercase()), "{kind}: {}", seen[0]);
        assert!(seen[0].contains("hello"));
    }
}

#[test]
fn errors_are_told_apart_and_never_show_the_key() {
    for (kind, status, body, reason) in [
        ("anthropic", 401, r#"{"error":{"type":"authentication_error","message":"invalid x-api-key SECRET-KEY"}}"#, Reason::Auth),
        ("anthropic", 404, r#"{"error":{"type":"not_found_error","message":"model: m1"}}"#, Reason::Model),
        ("anthropic", 529, r#"{"error":{"type":"overloaded_error","message":"Overloaded"}}"#, Reason::Unreachable),
        ("anthropic", 400, r#"{"error":{"type":"invalid_request_error","message":"too long SECRET-KEY"}}"#, Reason::Rejected),
        ("openai", 404, r#"{"error":{"code":"model_not_found","message":"no"}}"#, Reason::Model),
        ("openai", 429, r#"{"error":{"code":"insufficient_quota","message":"no credit"}}"#, Reason::Limit),
        // Gemini says 400 for a wrong key, sometimes in a list
        ("gemini", 400, r#"[{"error":{"status":"INVALID_ARGUMENT","message":"API key not valid","details":[{"reason":"API_KEY_INVALID"}]}}]"#, Reason::Auth),
        ("compatible", 404, "<html>not here</html>", Reason::Endpoint),
        ("compatible", 404, r#"{"error":"model 'm1' not found"}"#, Reason::Model),
        ("compatible", 200, "<html>a home page</html>", Reason::Endpoint),
        ("compatible", 502, "", Reason::Unreachable),
        // in the middle of a streamed answer
        ("anthropic", 200, "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"x\"}}\n\n", Reason::Unreachable),
    ] {
        let (base, _) = server(move |_| (status, body.into()));
        let e = ask(&to(kind, &base)).0.unwrap_err();
        assert_eq!(e.reason, reason, "{kind} {status} {body}");
        assert!(!format!("{e:?}").contains("SECRET-KEY"), "{e:?}");
    }
}

#[test]
fn a_redirect_is_not_followed() {
    let (base, seen) = server(|_| (307, String::new()));
    assert_eq!(ask(&to("compatible", &base)).0.unwrap_err().reason, Reason::Endpoint);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn an_answer_that_is_not_whole_is_an_error() {
    let part = r#"data: {"choices":[{"delta":{"content":"Hal"}}]}"#;
    for (rest, reason) in [("", Reason::Unreachable), (r#"data: {"choices":[{"delta":{},"finish_reason":"length"}]}"#, Reason::Rejected)] {
        let (base, _) = server(move |_| (200, format!("{part}\n\n{rest}\n\n")));
        let (r, out) = ask(&to("compatible", &base));
        assert_eq!((r.unwrap_err().reason, out.as_str()), (reason, "Hal"));
    }
    let (base, _) = server(|_| (200, "data: [DONE]\n\n".into()));
    assert_eq!(ask(&to("compatible", &base)).0.unwrap_err().reason, Reason::Rejected);
}

#[test]
fn a_check_costs_nothing_if_the_list_of_models_is_enough() {
    let (base, seen) = server(|_| (200, LIST.into()));
    for kind in ["anthropic", "openai", "compatible"] {
        assert!(to(kind, &base).check().is_ok());
    }
    assert!(seen.lock().unwrap().iter().all(|r| r.starts_with("GET /v1/models")));
}

#[test]
fn a_check_says_what_is_wrong() {
    let not_there = |r: &str| if r.starts_with("GET") { (200, LIST.into()) } else { (404, r#"{"error":{"code":"model_not_found"}}"#.into()) };
    let (base, _) = server(not_there);
    assert_eq!(Target { model: "gone".into(), ..to("openai", &base) }.check().unwrap_err().reason, Reason::Model);
    let (base, _) = server(|_| (401, String::new()));
    assert_eq!(to("openai", &base).check().unwrap_err().reason, Reason::Auth);
    // without a list of models, the model is asked
    let (base, _) = server(|r| if r.starts_with("GET") { (404, String::new()) } else { (200, CHAT.into()) });
    assert!(to("compatible", &base).check().is_ok());
    // nobody there
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    assert_eq!(to("compatible", &format!("http://{gone}/v1")).check().unwrap_err().reason, Reason::Unreachable);
}

/// Some services show the list of models to anyone: a key refused by a real
/// request must not become good again because of the list.
#[test]
fn a_failed_request_is_cleared_only_by_a_real_one() {
    let good = Arc::new(AtomicBool::new(false));
    let now = good.clone();
    let (base, _) = server(move |r| match r.starts_with("GET") {
        true => (200, LIST.into()),
        false if now.load(Ordering::Relaxed) => (200, CHAT.into()),
        false => (401, String::new()),
    });
    let t = to("compatible", &base);
    assert!(t.check().is_ok());
    let _ = t.note(ask(&t).0, true);
    // a check of the list that was already on its way
    assert_eq!(t.note(Ok(()), false).unwrap_err().reason, Reason::Auth);
    assert_eq!(t.check().unwrap_err().reason, Reason::Auth);
    good.store(true, Ordering::Relaxed);
    assert!(t.check().is_ok());
    // another key starts from the beginning
    assert!(Target { key: "OTHER".into(), ..t }.check().is_ok());
}

#[test]
fn addresses() {
    for (typed, base) in [
        ("https://openrouter.ai/api/v1/", "https://openrouter.ai/api/v1"),
        (" https://x.test/v1/chat/completions ", "https://x.test/v1"),
        ("http://localhost:11434/v1", "http://localhost:11434/v1"),
        ("http://127.0.0.1:1234/v1", "http://127.0.0.1:1234/v1"),
        ("http://[::1]:1234/v1", "http://[::1]:1234/v1"),
    ] {
        assert_eq!(base_address(typed).as_deref(), Ok(base));
    }
    for bad in ["", "x.test/v1", "http://x.test/v1", "http://192.168.1.2/v1", "http://localhost.evil.test/v1", "ftp://x.test", "file:///etc/passwd", "https://u:p@x.test/v1", "https://x.test/v1?key=1"] {
        assert!(base_address(bad).is_err(), "{bad}");
    }
}

#[test]
fn nothing_is_asked_before_the_settings_are_complete() {
    let p = |kind: &str, endpoint: &str, model: &str| AiProvider { id: "t-incomplete".into(), kind: kind.into(), endpoint: endpoint.into(), model: model.into(), ..Default::default() };
    let key = || Some("K".to_string());
    for (p, key, problem) in [
        (p("openai", "", "m"), None, "The API key is missing"),
        (p("openai", "", ""), key(), "No model chosen"),
        (p("compatible", "", "m"), None, "The address of the service is missing"),
        (p("compatible", "nonsense", "m"), None, "The address is not valid"),
    ] {
        let (now, asked) = (status(&p, key.clone()), check(&p, key));
        assert_eq!((now.state, asked.state), (Readiness::Incomplete, Readiness::Incomplete));
        assert!(now.problem.unwrap().contains(problem) && asked.problem.unwrap().contains(problem));
    }
    // complete, but a key that was typed is not a key that works
    assert_eq!(status(&p("openai", "", "m"), key()).state, Readiness::Checking);
    // a server on this computer may need no key
    assert_eq!(status(&p("compatible", "http://localhost:1/v1", "m"), None).state, Readiness::Checking);
}

#[tokio::test]
async fn a_request_streams_and_is_remembered() {
    let (base, _) = server(|r| if r.contains("Bearer good") { (200, CHAT.into()) } else { (401, String::new()) });
    let p = AiProvider { id: "t-run".into(), name: "x".into(), kind: "compatible".into(), endpoint: base, model: "m1".into(), ..Default::default() };
    let out = Arc::new(Mutex::new(String::new()));
    let sink = out.clone();
    let emit: Emit = Arc::new(move |t, _| sink.lock().unwrap().push_str(&t));
    let (_tx, rx) = oneshot::channel();
    run(emit.clone(), &p, |_| Some("good".into()), "hi", rx, Duration::from_secs(5)).await.unwrap();
    assert_eq!(*out.lock().unwrap(), "Hi there");
    assert_eq!(status(&p, Some("good".into())).state, Readiness::Available);
    // what is known is about that key
    assert_eq!(status(&p, Some("bad".into())).state, Readiness::Checking);
    let (_tx, rx) = oneshot::channel();
    assert_eq!(run(emit, &p, |_| Some("bad".into()), "hi", rx, Duration::from_secs(5)).await.unwrap_err().reason, Reason::Auth);
}

#[tokio::test]
async fn a_request_can_be_stopped() {
    let (base, _) = server(|_| {
        std::thread::sleep(Duration::from_secs(3));
        (200, CHAT.into())
    });
    let p = AiProvider { id: "t-stop".into(), kind: "compatible".into(), endpoint: base, model: "m1".into(), ..Default::default() };
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _ = tx.send(());
    });
    let started = Instant::now();
    let e = run(Arc::new(|_, _| ()), &p, |_| None, "hi", rx, Duration::from_secs(10)).await.unwrap_err();
    assert_eq!(e.message, "Cancelled");
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// `cargo test real_services -- --ignored`: address, TLS and errors of the real
/// services, with a key that is not one. No email, no credit.
#[test]
#[ignore]
fn real_services_refuse_a_wrong_key() {
    for kind in ["anthropic", "openai", "gemini"] {
        let t = Target { key: "not-a-key".into(), ..to(kind, adapters::find(kind).unwrap().address().unwrap()) };
        assert_eq!(t.models().unwrap_err().reason, Reason::Auth, "{kind}: list");
        assert_eq!(ask(&t).0.unwrap_err().reason, Reason::Auth, "{kind}: request");
    }
}

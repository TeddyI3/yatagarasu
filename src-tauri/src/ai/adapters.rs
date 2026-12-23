//! What is different from one AI service to another: address, headers, shape of
//! the requests and of the answers. Everything else (network, streaming, errors,
//! connection checks) is in `api.rs` and is the same for all.
//!
//! To add a service: implement `Adapter` and add it to `ADAPTERS`. The settings,
//! the assistant and the storage of the key need no change.

use serde_json::{json, Value};

/// How an answer ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Complete,
    /// the length limit was reached
    Cut,
    /// the model, or a filter of the service, declined
    Refused,
}

/// What one message of the service adds to the answer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub end: Option<End>,
}

pub trait Adapter: Sync {
    /// Written in the configuration: never change it.
    fn kind(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn note(&self) -> String;
    /// The only address of the service; `None` if the user gives it.
    fn address(&self) -> Option<&'static str>;
    fn needs_key(&self) -> bool {
        true
    }
    /// Page where the user creates a key.
    fn key_page(&self) -> Option<&'static str> {
        None
    }
    fn headers(&self, key: &str) -> Vec<(&'static str, String)>;
    fn models_path(&self) -> &'static str;
    /// Models that can write text, out of the answer of `models_path`.
    fn models(&self, list: &Value) -> Vec<String>;
    /// Path and body of a request, streamed if the service can.
    fn request(&self, model: &str, prompt: &str) -> (String, Value);
    /// Reads a streamed event or, from a service that does not stream, the whole answer.
    fn read(&self, message: &Value) -> Piece;
}

pub const ADAPTERS: &[&dyn Adapter] = &[&Anthropic, &OpenAi, &Gemini, &Compatible];

pub fn find(kind: &str) -> Option<&'static dyn Adapter> {
    ADAPTERS.iter().copied().find(|a| a.kind() == kind)
}

fn text<'a>(v: &'a Value, pointer: &str) -> &'a str {
    v.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

struct Anthropic;

impl Adapter for Anthropic {
    fn kind(&self) -> &'static str {
        "anthropic"
    }
    fn name(&self) -> &'static str {
        "Anthropic"
    }
    fn note(&self) -> String {
        tr!("Claude models, with an API key")
    }
    fn address(&self) -> Option<&'static str> {
        Some("https://api.anthropic.com/v1")
    }
    fn key_page(&self) -> Option<&'static str> {
        Some("https://platform.claude.com/settings/keys")
    }
    fn headers(&self, key: &str) -> Vec<(&'static str, String)> {
        vec![("x-api-key", key.into()), ("anthropic-version", "2026-10-21".into())]
    }
    fn models_path(&self) -> &'static str {
        "/models?limit=1000"
    }
    fn models(&self, v: &Value) -> Vec<String> {
        // retired models stay in the list, but no longer answer
        list(v, "/data").filter(|m| text(m, "/lifecycle") != "retired").map(|m| text(m, "/id").to_string()).collect()
    }
    fn request(&self, model: &str, prompt: &str) -> (String, Value) {
        // the limit is required, and includes what the model thinks before it writes
        let body = json!({ "model": model, "max_tokens": 20_000, "stream": true, "messages": [{ "role": "user", "content": prompt }] });
        ("/messages".into(), body)
    }
    fn read(&self, v: &Value) -> Piece {
        let whole = text(v, "/type") == "message";
        let stop = text(v, if whole { "/stop_reason" } else { "/delta/stop_reason" });
        Piece {
            text: if whole {
                list(v, "/content").filter(|b| text(b, "/type") == "text").map(|b| text(b, "/text")).collect()
            } else if text(v, "/delta/type") == "text_delta" {
                text(v, "/delta/text").into()
            } else {
                String::new()
            },
            end: match stop {
                "" => None,
                "max_tokens" | "model_context_window_exceeded" => Some(End::Cut),
                "refusal" => Some(End::Refused),
                _ => Some(End::Complete),
            },
        }
    }
}

/// "Chat completions", as OpenAI and the many services that copy it speak it.
fn read_chat(v: &Value) -> Piece {
    let streamed = text(v, "/choices/0/delta/content");
    Piece {
        text: if streamed.is_empty() { text(v, "/choices/0/message/content") } else { streamed }.into(),
        end: match text(v, "/choices/0/finish_reason") {
            "" => None,
            "length" => Some(End::Cut),
            "content_filter" => Some(End::Refused),
            _ => Some(End::Complete),
        },
    }
}

struct OpenAi;

impl Adapter for OpenAi {
    fn kind(&self) -> &'static str {
        "openai"
    }
    fn name(&self) -> &'static str {
        "OpenAI"
    }
    fn note(&self) -> String {
        tr!("GPT models, with an API key")
    }
    fn address(&self) -> Option<&'static str> {
        Some("https://api.openai.com/v1")
    }
    fn key_page(&self) -> Option<&'static str> {
        Some("https://platform.openai.com/api-keys")
    }
    fn headers(&self, key: &str) -> Vec<(&'static str, String)> {
        vec![("Authorization", format!("Bearer {key}"))]
    }
    fn models_path(&self) -> &'static str {
        "/models"
    }
    fn models(&self, v: &Value) -> Vec<String> {
        // the list has no field that tells what a model does: its name does
        const NOT_TEXT: &[&str] = &["embedding", "tts", "whisper", "dall-e", "image", "moderation", "realtime", "transcribe", "audio", "sora"];
        let mut found: Vec<_> = list(v, "/data")
            .map(|m| (m["created"].as_i64().unwrap_or(0), text(m, "/id")))
            .filter(|(_, id)| !NOT_TEXT.iter().any(|n| id.contains(n)))
            .collect();
        found.sort_by_key(|(created, _)| std::cmp::Reverse(*created));
        found.into_iter().map(|(_, id)| id.to_string()).collect()
    }
    fn request(&self, model: &str, prompt: &str) -> (String, Value) {
        // store: the emails are not to be kept among the account's saved answers
        let body = json!({ "model": model, "stream": true, "store": false, "messages": [{ "role": "user", "content": prompt }] });
        ("/chat/completions".into(), body)
    }
    fn read(&self, v: &Value) -> Piece {
        read_chat(v)
    }
}

struct Gemini;

impl Adapter for Gemini {
    fn kind(&self) -> &'static str {
        "gemini"
    }
    fn name(&self) -> &'static str {
        "Google Gemini"
    }
    fn note(&self) -> String {
        tr!("Gemini models, with an API key")
    }
    fn address(&self) -> Option<&'static str> {
        Some("https://generativelanguage.googleapis.com/v1beta")
    }
    fn key_page(&self) -> Option<&'static str> {
        Some("https://aistudio.google.com/apikey")
    }
    fn headers(&self, key: &str) -> Vec<(&'static str, String)> {
        // not in the address, where it would end up in logs
        vec![("x-goog-api-key", key.into())]
    }
    fn models_path(&self) -> &'static str {
        "/models?pageSize=1000"
    }
    fn models(&self, v: &Value) -> Vec<String> {
        list(v, "/models")
            .filter(|m| list(m, "/supportedGenerationMethods").any(|g| g == "generateContent"))
            .map(|m| text(m, "/name").trim_start_matches("models/").to_string())
            .collect()
    }
    fn request(&self, model: &str, prompt: &str) -> (String, Value) {
        // the model is part of the address: nothing in it may change the rest
        let model: String = url::form_urlencoded::byte_serialize(model.trim_start_matches("models/").as_bytes()).collect();
        let body = json!({ "contents": [{ "role": "user", "parts": [{ "text": prompt }] }] });
        (format!("/models/{model}:streamGenerateContent?alt=sse"), body)
    }
    fn read(&self, v: &Value) -> Piece {
        let blocked = !text(v, "/promptFeedback/blockReason").is_empty();
        Piece {
            // parts marked "thought" are the reasoning, not the answer
            text: list(v, "/candidates/0/content/parts").filter(|p| p["thought"] != true).map(|p| text(p, "/text")).collect(),
            end: match text(v, "/candidates/0/finishReason") {
                _ if blocked => Some(End::Refused),
                "" => None,
                "STOP" => Some(End::Complete),
                "MAX_TOKENS" => Some(End::Cut),
                _ => Some(End::Refused),
            },
        }
    }
}

/// Any service with OpenAI's "chat completions": OpenRouter, Mistral, Groq…, or
/// a server on this computer (Ollama, LM Studio, llama.cpp).
struct Compatible;

impl Adapter for Compatible {
    fn kind(&self) -> &'static str {
        "compatible"
    }
    fn name(&self) -> &'static str {
        "OpenAI-compatible"
    }
    fn note(&self) -> String {
        tr!("Any service or local server that speaks like OpenAI: OpenRouter, Mistral, LM Studio, Ollama…")
    }
    fn address(&self) -> Option<&'static str> {
        None
    }
    fn needs_key(&self) -> bool {
        false
    }
    fn headers(&self, key: &str) -> Vec<(&'static str, String)> {
        if key.is_empty() { vec![] } else { OpenAi.headers(key) }
    }
    fn models_path(&self) -> &'static str {
        "/models"
    }
    fn models(&self, v: &Value) -> Vec<String> {
        list(v, "/data").map(|m| text(m, "/id").to_string()).collect()
    }
    fn request(&self, model: &str, prompt: &str) -> (String, Value) {
        // only the fields that every copy knows
        let body = json!({ "model": model, "stream": true, "messages": [{ "role": "user", "content": prompt }] });
        ("/chat/completions".into(), body)
    }
    fn read(&self, v: &Value) -> Piece {
        read_chat(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(text: &str, end: Option<End>) -> Piece {
        Piece { text: text.into(), end }
    }

    #[test]
    fn kinds_are_unique_and_never_the_one_of_a_command() {
        let mut kinds: Vec<_> = ADAPTERS.iter().map(|a| a.kind()).collect();
        assert!(!kinds.contains(&"command"));
        kinds.sort();
        kinds.dedup();
        assert_eq!(kinds.len(), ADAPTERS.len());
    }

    #[test]
    fn anthropic_streamed_whole_and_ended() {
        let a = find("anthropic").unwrap();
        assert_eq!(a.read(&json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}})), piece("Hi", None));
        assert_eq!(a.read(&json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hmm"}})), piece("", None));
        assert_eq!(a.read(&json!({"type":"message_start","message":{"stop_reason":null}})), piece("", None));
        for (stop, end) in [("end_turn", End::Complete), ("max_tokens", End::Cut), ("refusal", End::Refused)] {
            assert_eq!(a.read(&json!({"type":"message_delta","delta":{"stop_reason":stop}})), piece("", Some(end)));
        }
        let whole = json!({"type":"message","stop_reason":"end_turn","content":[{"type":"thinking","thinking":"x"},{"type":"text","text":"Hi"}]});
        assert_eq!(a.read(&whole), piece("Hi", Some(End::Complete)));
        // refused by this version of the API
        let (_, body) = a.request("m", "p");
        assert!(body.get("temperature").is_none());
        assert_eq!(a.models(&json!({"data":[{"id":"new","lifecycle":"active"},{"id":"old","lifecycle":"retired"},{"id":"unsaid"}]})), ["new", "unsaid"]);
    }

    #[test]
    fn chat_completions_streamed_whole_and_ended() {
        for kind in ["openai", "compatible"] {
            let a = find(kind).unwrap();
            assert_eq!(a.read(&json!({"choices":[{"delta":{"content":"Hi"},"finish_reason":null}]})), piece("Hi", None));
            assert_eq!(a.read(&json!({"choices":[{"delta":{},"finish_reason":"length"}]})), piece("", Some(End::Cut)));
            assert_eq!(a.read(&json!({"choices":[]})), piece("", None));
            assert_eq!(a.read(&json!({"choices":[{"message":{"content":"Hi"},"finish_reason":"stop"}]})), piece("Hi", Some(End::Complete)));
        }
        let models = json!({"data":[{"id":"gpt-a","created":1},{"id":"text-embedding-3","created":9},{"id":"gpt-b","created":5}]});
        assert_eq!(find("openai").unwrap().models(&models), ["gpt-b", "gpt-a"]);
        assert_eq!(find("compatible").unwrap().models(&models).len(), 3);
        assert_eq!(find("openai").unwrap().request("m", "p").1["store"], false);
    }

    #[test]
    fn gemini_leaves_out_thoughts_and_keeps_the_key_out_of_the_address() {
        let a = find("gemini").unwrap();
        let v = json!({"candidates":[{"content":{"parts":[{"text":"why","thought":true},{"text":"Hi"}]},"finishReason":"STOP"}]});
        assert_eq!(a.read(&v), piece("Hi", Some(End::Complete)));
        assert_eq!(a.read(&json!({"promptFeedback":{"blockReason":"SAFETY"}})), piece("", Some(End::Refused)));
        assert_eq!(a.read(&json!({"candidates":[{"finishReason":"PROHIBITED_CONTENT"}]})), piece("", Some(End::Refused)));
        assert_eq!(a.headers("k")[0], ("x-goog-api-key", "k".to_string()));
        assert_eq!(a.request("models/x/../y?z", "p").0, "/models/x%2F..%2Fy%3Fz:streamGenerateContent?alt=sse");
        let models = json!({"models":[{"name":"models/g","supportedGenerationMethods":["generateContent"]},{"name":"models/e","supportedGenerationMethods":["embedContent"]}]});
        assert_eq!(a.models(&models), ["g"]);
    }
}

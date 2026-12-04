//! Translations. Strings are written in English in the code; the Italian catalog
//! (`src/lib/i18n/it.json`, shared with the UI) is keyed by the English text.
//! The language comes from the environment, like the rest of the desktop:
//! `LC_ALL`, then `LC_MESSAGES`, then `LANG`.

use std::{collections::HashMap, sync::OnceLock};

const IT: &str = include_str!("../../src/lib/i18n/it.json");

fn system_lang() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn catalog() -> Option<&'static HashMap<String, String>> {
    static CATALOG: OnceLock<Option<HashMap<String, String>>> = OnceLock::new();
    CATALOG
        // tests always run in English, whatever the machine's language
        .get_or_init(|| (!cfg!(test) && system_lang().starts_with("it")).then(|| serde_json::from_str(IT).unwrap_or_default()))
        .as_ref()
}

/// "it" or "en".
pub fn lang() -> &'static str {
    if catalog().is_some() { "it" } else { "en" }
}

/// Translation of an English string (the string itself if there is none).
pub fn t(text: &'static str) -> &'static str {
    catalog().and_then(|c| c.get(text)).map_or(text, String::as_str)
}

/// Fills the positional placeholders `{0}`, `{1}`… of a translated template.
pub fn fill(template: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}').and_then(|end| after[..end].parse::<usize>().ok().map(|i| (i, end))) {
            Some((i, end)) if i < args.len() => {
                out.push_str(&args[i]);
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `tr!("Folder {0} not found", name)`: translated, then filled. Returns a `String`.
#[macro_export]
macro_rules! tr {
    ($text:literal) => {
        $crate::i18n::t($text).to_string()
    };
    ($text:literal, $($arg:expr),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::t($text), &[$(::std::string::ToString::to_string(&$arg)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn placeholders_are_filled_in_any_order() {
        assert_eq!(fill("{1} of {0}", &["a".into(), "b".into()]), "b of a");
        assert_eq!(fill("{x} {9} {", &["a".into()]), "{x} {9} {");
    }

    /// Literal strings passed to t()/tn()/tr!() in Rust, TypeScript and Svelte.
    fn used_strings() -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let call = regex_lite::Regex::new(r#"(?:\btr!\(|\bt\(|\btn\()\s*"((?:[^"\\]|\\.)*)"(?:\s*,\s*"((?:[^"\\]|\\.)*)")?"#).unwrap();
        let mut out = Vec::new();
        let mut stack = vec![root.join("src"), root.join("src-tauri/src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !matches!(ext, "rs" | "ts" | "svelte") || p.ends_with("i18n.rs") || p.parent().is_some_and(|d| d.ends_with("i18n")) {
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                for c in call.captures_iter(&src) {
                    let unescape = |s: &str| s.replace("\\\"", "\"").replace("\\n", "\n").replace("\\\\", "\\");
                    let at = p.strip_prefix(root).unwrap().display().to_string();
                    out.push((unescape(&c[1]), at.clone()));
                    // tn("one", "other", n): the second literal is the plural form
                    if let Some(other) = c.get(2)
                        && c[0].starts_with("tn(")
                    {
                        out.push((unescape(other.as_str()), at));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn every_string_has_an_italian_translation() {
        let it: HashMap<String, String> = serde_json::from_str(IT).unwrap();
        let missing: Vec<_> = used_strings().into_iter().filter(|(s, _)| !it.contains_key(s)).collect();
        assert!(missing.is_empty(), "untranslated strings:\n{}", missing.iter().map(|(s, f)| format!("  {f}: {s:?}")).collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn translations_keep_their_placeholders() {
        let it: HashMap<String, String> = serde_json::from_str(IT).unwrap();
        let ph = regex_lite::Regex::new(r"\{\d+\}").unwrap();
        for (en, tr) in &it {
            let mut a: Vec<_> = ph.find_iter(en).map(|m| m.as_str()).collect();
            let mut b: Vec<_> = ph.find_iter(tr).map(|m| m.as_str()).collect();
            a.sort();
            b.sort();
            assert_eq!(a, b, "placeholders differ: {en:?} → {tr:?}");
        }
    }
}

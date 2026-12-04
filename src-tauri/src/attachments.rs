//! Outgoing attachments.
//!
//! The webview never passes file paths: files only come from the native dialog
//! or from drag and drop (window events, on the Rust side) and are registered
//! here with an opaque token. This way a hypothetical XSS cannot attach and
//! send arbitrary files from the disk.

use serde::Serialize;
use std::{collections::HashMap, path::PathBuf, sync::Mutex};

/// Limit per message: almost every server refuses more than 25 MB.
pub const MAX_TOTAL: u64 = 25 * 1024 * 1024;

#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    /// shared: `resolve` only clones the pointer while holding the lock
    Bytes(std::sync::Arc<[u8]>),
}

#[derive(Clone)]
pub struct Item {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub source: Source,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRef {
    pub token: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

#[derive(Default)]
pub struct AttachState {
    items: Mutex<HashMap<String, Item>>,
}

fn token() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn mime_for(name: &str) -> String {
    mime_guess::from_path(name).first_or_octet_stream().essence_str().to_string()
}

impl AttachState {
    fn insert(&self, item: Item) -> AttachmentRef {
        let t = token();
        let r = AttachmentRef { token: t.clone(), name: item.name.clone(), mime: item.mime.clone(), size: item.size };
        self.items.lock().unwrap().insert(t, item);
        r
    }

    /// Registers files chosen by the user (dialog or drag and drop). Folders and
    /// special files are ignored.
    pub fn add_files(&self, paths: impl IntoIterator<Item = PathBuf>) -> Vec<AttachmentRef> {
        paths
            .into_iter()
            .filter_map(|p| {
                let meta = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
                let name = crate::mail::safe_filename(&p.file_name()?.to_string_lossy());
                Some(self.insert(Item { mime: mime_for(&name), name, size: meta.len(), source: Source::File(p) }))
            })
            .collect()
    }

    pub fn add_bytes(&self, name: &str, mime: &str, data: Vec<u8>) -> AttachmentRef {
        let name = crate::mail::safe_filename(name);
        self.insert(Item { name, mime: mime.to_string(), size: data.len() as u64, source: Source::Bytes(data.into()) })
    }

    pub fn remove(&self, token: &str) {
        self.items.lock().unwrap().remove(token);
    }

    /// Content of the given attachments, with a check on the total size.
    pub fn resolve(&self, tokens: &[String]) -> Result<Vec<(String, String, Vec<u8>)>, String> {
        let items: Vec<Item> = {
            let map = self.items.lock().unwrap();
            tokens
                .iter()
                .map(|t| map.get(t).cloned().ok_or_else(|| tr!("Attachment no longer available: add it again")))
                .collect::<Result<_, _>>()?
        };
        let total: u64 = items.iter().map(|i| i.size).sum();
        if total > MAX_TOTAL {
            return Err(tr!("Attachments too large ({0} MB, maximum 25 MB)", total / (1024 * 1024)));
        }
        items
            .into_iter()
            .map(|i| {
                let data = match i.source {
                    Source::Bytes(b) => b.to_vec(),
                    Source::File(p) => std::fs::read(&p).map_err(|e| tr!("Could not read {0}: {1}", i.name, e))?,
                };
                Ok((i.name, i.mime, data))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_registered_tokens_resolve() {
        let st = AttachState::default();
        let r = st.add_bytes("../x\u{202E}fdp.exe", "application/pdf", b"%PDF".to_vec());
        assert_eq!(r.name, "_xfdp.exe");
        assert!(st.resolve(&["/etc/passwd".into()]).is_err());
        let got = st.resolve(std::slice::from_ref(&r.token)).unwrap();
        assert_eq!(got[0].2, b"%PDF");
        // folders cannot be attached
        assert!(st.add_files([std::env::temp_dir()]).is_empty());
    }
}

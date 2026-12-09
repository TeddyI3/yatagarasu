//! Exporting messages: the original message as `.eml` (RFC 5322, opens in any
//! mail program) and PDF. Paths always come from a dialog shown here, never
//! from the page, so the webview cannot write files of its choice.

use crate::{i18n, mail, Res};
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

/// A message to export (multi-selection).
#[derive(serde::Deserialize)]
pub struct MsgRef {
    pub account: String,
    pub folder: String,
    pub uid: u32,
}

/// Most messages exported at once.
const MAX_EXPORT: usize = 1000;

/// `~/Downloads` (or the Italian `~/Scaricati`), otherwise home.
pub fn downloads_dir() -> Res<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or_else(|| tr!("HOME is not set"))?);
    Ok([home.join("Downloads"), home.join("Scaricati")].into_iter().find(|d| d.is_dir()).unwrap_or(home))
}

/// File name for a message: "2026-12-09 Subject.eml".
pub fn file_name(subject: &str, date: Option<i64>, ext: &str) -> String {
    let subject = subject.trim();
    let subject = if subject.is_empty() { i18n::t("message") } else { subject };
    let day = date
        .and_then(|d| jiff::Timestamp::from_second(d).ok())
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d ").to_string())
        .unwrap_or_default();
    // the safe name keeps the extension: cut the subject before adding it
    let stem: String = mail::safe_filename(&format!("{day}{subject}")).chars().take(120).collect();
    format!("{}.{ext}", stem.trim_end_matches(['.', ' ']))
}

/// Subject and date of a raw message, for its file name.
fn name_of(raw: &[u8], ext: &str) -> String {
    let msg = mail_parser::MessageParser::default().parse_headers(raw);
    let subject = msg.as_ref().and_then(|m| m.subject()).unwrap_or("");
    let date = msg.as_ref().and_then(|m| m.date()).map(|d| d.to_timestamp());
    file_name(subject, date, ext)
}

/// Adds the extension if the user removed it in the dialog.
fn with_ext(path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        path
    } else {
        let mut s = path.into_os_string();
        s.push(format!(".{ext}"));
        PathBuf::from(s)
    }
}

/// Save dialog in Downloads; None if cancelled.
fn ask_path(app: &AppHandle, title: &str, name: &str, filter: &str, ext: &str) -> Res<Option<PathBuf>> {
    let file = app
        .dialog()
        .file()
        .set_title(title)
        .set_directory(downloads_dir()?)
        .set_file_name(name)
        .add_filter(filter, &[ext])
        .blocking_save_file();
    Ok(match file {
        Some(f) => Some(with_ext(f.into_path().map_err(|e| e.to_string())?, ext)),
        None => None,
    })
}

fn write_file(path: &Path, bytes: &[u8]) -> Res<()> {
    std::fs::File::create(path).and_then(|mut f| f.write_all(bytes)).map_err(|e| e.to_string())
}

/// Writes in `dir` without overwriting: "name.eml", "name (2).eml", …
fn write_new(dir: &Path, name: &str, bytes: &[u8]) -> Res<()> {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    for n in 1..10_000 {
        let candidate = if n == 1 { name.to_string() } else { format!("{stem} ({n}).{ext}") };
        // create_new: never overwrite (nor follow a link created in the meantime)
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&candidate)) {
            Ok(mut f) => return f.write_all(bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(tr!("Too many files named “{0}”", name))
}

/// The original message as `.eml`. Returns the path, None if cancelled.
#[tauri::command]
pub async fn export_eml(app: AppHandle, account: String, folder: String, uid: u32) -> Res<Option<String>> {
    crate::blocking(move || {
        let raw = crate::raw_message(&app, &account, &folder, uid)?;
        let Some(path) = ask_path(&app, i18n::t("Save message"), &name_of(&raw, "eml"), i18n::t("Email message"), "eml")? else {
            return Ok(None);
        };
        write_file(&path, &raw)?;
        let _ = crate::desktop::reveal(&path);
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
}

/// Several messages as `.eml` files in a folder chosen by the user. Returns
/// the folder and how many were written, None if cancelled.
#[tauri::command]
pub async fn export_eml_many(app: AppHandle, items: Vec<MsgRef>) -> Res<Option<(String, usize)>> {
    if items.len() > MAX_EXPORT {
        return Err(tr!("Too many messages selected (at most {0})", MAX_EXPORT));
    }
    crate::blocking(move || {
        let dir = app
            .dialog()
            .file()
            .set_title(i18n::t("Folder for the messages"))
            .set_directory(downloads_dir()?)
            .blocking_pick_folder();
        let Some(dir) = dir else { return Ok(None) };
        let dir = dir.into_path().map_err(|e| e.to_string())?;
        for m in &items {
            let raw = crate::raw_message(&app, &m.account, &m.folder, m.uid)?;
            write_new(&dir, &name_of(&raw, "eml"), &raw)?;
        }
        let _ = crate::desktop::reveal(&dir);
        Ok(Some((dir.to_string_lossy().into_owned(), items.len())))
    })
    .await
}

/// Prints the page to PDF with WebKitGTK, without the print dialog. The page
/// has already prepared the messages to print (`#print-root`, shown only in
/// `@media print`). Returns the path, None if cancelled.
#[tauri::command]
pub async fn export_pdf(app: AppHandle, window: tauri::WebviewWindow, name: String) -> Res<Option<String>> {
    let name = with_ext(PathBuf::from(mail::safe_filename(&name)), "pdf").to_string_lossy().into_owned();
    let app2 = app.clone();
    let path = tokio::task::spawn_blocking(move || ask_path(&app2, i18n::t("Export as PDF"), &name, "PDF", "pdf"))
        .await
        .map_err(|e| e.to_string())??;
    let Some(path) = path else { return Ok(None) };
    print_pdf(&window, &path).await?;
    let _ = crate::desktop::reveal(&path);
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[cfg(target_os = "linux")]
async fn print_pdf(window: &tauri::WebviewWindow, path: &Path) -> Res<()> {
    use std::sync::{Arc, Mutex};
    let uri = tauri::Url::from_file_path(path).map_err(|_| tr!("Invalid path"))?.to_string();
    let (tx, rx) = tokio::sync::oneshot::channel::<Res<()>>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    window
        .with_webview(move |wv| {
            print_webview(&wv.inner(), &uri, move |r| {
                if let Some(tx) = tx.lock().unwrap_or_else(|p| p.into_inner()).take() {
                    let _ = tx.send(r);
                }
            })
        })
        .map_err(|e| e.to_string())?;
    match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
        Ok(Ok(r)) => r,
        _ => Err(tr!("The PDF was not created")),
    }
}

/// Prints the page of `wv` to the PDF file `uri` (GTK main thread). `done` is
/// called once, with the result.
#[cfg(target_os = "linux")]
fn print_webview(wv: &webkit2gtk::WebView, uri: &str, done: impl Fn(Res<()>) + Clone + 'static) {
    use webkit2gtk::PrintOperationExt;
    let op = webkit2gtk::PrintOperation::new(wv);
    let settings = gtk::PrintSettings::new();
    // GTK's file printer has a translated name ("Stampa su file" in Italian):
    // with the English one the print fails with "Printer not found"
    settings.set_printer(&gtk::glib::dgettext(Some("gtk30"), "Print to File"));
    settings.set(gtk::PRINT_SETTINGS_OUTPUT_FILE_FORMAT, Some("pdf"));
    settings.set(gtk::PRINT_SETTINGS_OUTPUT_URI, Some(uri));
    op.set_print_settings(&settings);
    // "failed" comes before "finished": the caller keeps the first answer
    let on_fail = done.clone();
    op.connect_failed(move |_, e| on_fail(Err(e.to_string())));
    op.connect_finished(move |_| done(Ok(())));
    op.print();
}

#[cfg(not(target_os = "linux"))]
async fn print_pdf(_window: &tauri::WebviewWindow, _path: &Path) -> Res<()> {
    Err(tr!("PDF export is not available on this system"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe_and_dated() {
        let n = file_name("Re: invoice 2041 / March?", Some(1_796_820_000), "eml");
        assert!(n.ends_with(" Re_ invoice 2041 _ March_.eml"), "{n}");
        assert!(n.starts_with("2026-12-"), "{n}");
        assert!(!n.contains('/'));
        assert_eq!(file_name("  ", None, "pdf"), "message.pdf");
        assert_eq!(file_name("../../.bashrc", None, "eml"), "_.._.bashrc.eml");
        assert!(file_name(&"x".repeat(500), None, "pdf").chars().count() <= 124);
        assert_eq!(with_ext(PathBuf::from("/tmp/a"), "pdf"), PathBuf::from("/tmp/a.pdf"));
        assert_eq!(with_ext(PathBuf::from("/tmp/a.PDF"), "pdf"), PathBuf::from("/tmp/a.PDF"));
    }

    /// Real WebKitGTK print to PDF (needs a display, e.g. xvfb-run):
    /// YATA_GTK_TEST=1 xvfb-run cargo test print_to_pdf -- --ignored
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn print_to_pdf() {
        use gtk::prelude::*;
        use std::cell::RefCell;
        use std::rc::Rc;
        use webkit2gtk::{LoadEvent, WebViewExt};
        if std::env::var("YATA_GTK_TEST").is_err() {
            return;
        }
        gtk::init().unwrap();
        let out = std::env::temp_dir().join(format!("yata-print-{}.pdf", std::process::id()));
        let uri = tauri::Url::from_file_path(&out).unwrap().to_string();
        let win = gtk::OffscreenWindow::new();
        let wv = webkit2gtk::WebView::new();
        win.add(&wv);
        win.set_default_size(900, 700);
        win.show_all();
        let paras: String = (0..300).map(|i| format!("<p>Point {i}</p>")).collect();
        let result: Rc<RefCell<Option<Res<()>>>> = Rc::default();
        let r2 = result.clone();
        wv.connect_load_changed(move |wv, ev| {
            if ev != LoadEvent::Finished {
                return;
            }
            let r3 = r2.clone();
            print_webview(wv, &uri, move |r| {
                r3.borrow_mut().get_or_insert(r);
                gtk::main_quit();
            });
        });
        wv.load_html(&format!("<!doctype html><style>#app{{display:none}}</style><div id=app>CHROME</div><h1>Title</h1>{paras}<p>END</p>"), None);
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(30), gtk::main_quit);
        gtk::main();
        assert_eq!(result.borrow().clone(), Some(Ok(())), "printed");
        let pdf = std::fs::read(&out).expect("PDF written");
        assert!(pdf.starts_with(b"%PDF"), "a PDF file");
        println!("PRINTED {} bytes, printer {:?}", pdf.len(), gtk::glib::dgettext(Some("gtk30"), "Print to File"));
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn existing_files_are_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("yata-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_new(&dir, "a.eml", b"one").unwrap();
        write_new(&dir, "a.eml", b"two").unwrap();
        assert_eq!(std::fs::read(dir.join("a.eml")).unwrap(), b"one");
        assert_eq!(std::fs::read(dir.join("a (2).eml")).unwrap(), b"two");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

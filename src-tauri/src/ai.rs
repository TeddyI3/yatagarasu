//! AI providers: the assistant gives a prompt and gets text back, whatever is behind.
//!
//! A provider is either a service reached with a key (`ai/api.rs`, one adapter
//! for each in `ai/adapters.rs`) or a command line, local or remote (this file).
//!
//! For a command, the prompt is written to stdin, or
//! substituted for the `{prompt}` placeholder if present. Output on stdout is
//! forwarded to the UI in pieces through the `ai://chunk` and `ai://done` events.
//! The command never goes through a shell: no interpolation or injection.
//! On Linux it runs isolated with bubblewrap (see `sandbox.rs`).

mod adapters;
pub mod api;

use crate::config::AiProvider;
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Emitter};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::oneshot,
};

type SharedStdin = std::sync::Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>;

struct Job {
    cancel: oneshot::Sender<()>,
    /// only for interactive tests: answers for the sign-in (codes, confirmations)
    stdin: Option<SharedStdin>,
}

#[derive(Default)]
pub struct AiState {
    running: Mutex<HashMap<String, Job>>,
}

#[derive(Serialize, Clone)]
struct Chunk<'a> {
    id: &'a str,
    text: String,
    /// text from stderr (only in interactive tests)
    err: bool,
}

#[derive(Serialize, Clone)]
struct Done<'a> {
    id: &'a str,
    ok: bool,
    error: Option<String>,
    /// technical text, for who wants to look into it
    detail: Option<String>,
}

/// Why a provider did not answer, the same for all of them.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// the key was not accepted
    Auth,
    /// the address is not the one of an AI service
    Endpoint,
    Model,
    /// no connection, or the service has a problem
    Unreachable,
    /// too many requests, or no credit
    Limit,
    /// this request only: too long, declined, cut
    Rejected,
    Other,
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub reason: Reason,
    /// for the user
    pub message: String,
    pub detail: Option<String>,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { reason: Reason::Other, message, detail: None }
    }
}

const TIMEOUT: Duration = Duration::from_secs(600);

/// Known CLIs, in order of preference for the first setup.
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub program: &'static str,
    pub command: &'static str,
    pub note: &'static str,
    /// no tools: receives text only
    pub text_only: bool,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "claude",
        name: "Claude Code",
        program: "claude",
        command: r#"claude -p --tools "" --strict-mcp-config --disable-slash-commands --no-session-persistence"#,
        note: "Anthropic · tools and MCP disabled",
        text_only: true,
    },
    Preset {
        id: "codex",
        name: "Codex",
        program: "codex",
        command: "codex exec --ephemeral --skip-git-repo-check --sandbox read-only --color never -",
        note: "OpenAI · agentic, uses the sign-in of “codex login”",
        text_only: false,
    },
    Preset {
        id: "antigravity",
        name: "Antigravity",
        program: "agy",
        command: "agy --disable-slash-commands -p {prompt}",
        note: "Google · agentic · on first use press Test and sign in with the browser",
        text_only: false,
    },
    Preset {
        id: "gemini",
        name: "Gemini CLI",
        program: "gemini",
        command: "gemini",
        note: "Google · agentic, has its own tools",
        text_only: false,
    },
    Preset {
        id: "opencode",
        name: "OpenCode",
        program: "opencode",
        command: "opencode run {prompt_file}",
        note: "Agentic, any model · prompt from a file",
        text_only: false,
    },
    Preset { id: "ollama", name: "Ollama", program: "ollama", command: "ollama run llama3.2", note: "Local model, text only", text_only: true },
    Preset { id: "llm", name: "llm", program: "llm", command: "llm", note: "Any model, text only", text_only: true },
    Preset { id: "aichat", name: "aichat", program: "aichat", command: "aichat", note: "Multi-provider, text only", text_only: true },
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub command: &'static str,
    pub note: &'static str,
    pub text_only: bool,
    pub installed: bool,
}

pub fn installed(program: &str) -> bool {
    crate::sandbox::resolve_program(program, &augmented_path()).is_some()
}

pub fn presets() -> Vec<PresetInfo> {
    PRESETS
        .iter()
        .map(|p| PresetInfo {
            id: p.id,
            name: p.name,
            command: p.command,
            note: crate::i18n::t(p.note),
            text_only: p.text_only,
            installed: installed(p.program),
        })
        .collect()
}

/// What a provider can do now, told without running it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Readiness {
    Available,
    /// to put right in the settings: no command, or a folder that is not there
    Incomplete,
    /// the settings are fine: the program or the isolation is missing, or the
    /// service does not answer
    Unavailable,
    /// a service not asked yet: `api::check` tells
    Checking,
}

#[derive(Serialize)]
pub struct ProviderStatus {
    pub id: String,
    pub state: Readiness,
    /// for a service that does not work
    pub reason: Option<Reason>,
    /// what is wrong, for the user (`None` if available)
    pub problem: Option<String>,
}

pub fn status(p: &AiProvider) -> ProviderStatus {
    if !p.is_command() {
        return api::status(p, crate::config::ai_key(&p.id));
    }
    let (state, problem) = match check(p) {
        Ok(()) => (Readiness::Available, None),
        Err((state, problem)) => (state, Some(problem)),
    };
    ProviderStatus { id: p.id.clone(), state, reason: None, problem }
}

/// The checks of `build_command_opts`, in the same order. Nothing is started
/// and no folder is created.
fn check(p: &AiProvider) -> Result<(), (Readiness, String)> {
    use Readiness::{Incomplete, Unavailable};
    let argv = shell_words::split(&p.command).map_err(|e| (Incomplete, tr!("Invalid command: {0}", e)))?;
    let program = argv.first().filter(|p| !p.is_empty()).ok_or_else(|| (Incomplete, tr!("Empty command")))?;
    let isolated = p.sandbox && cfg!(target_os = "linux");
    if isolated && !crate::sandbox::available() {
        return Err((Unavailable, no_bubblewrap()));
    }
    // on Windows the search follows other rules (PATHEXT): not judged here
    if !cfg!(windows) && !installed(program) {
        return Err((Unavailable, tr!("Program “{0}” not found", program)));
    }
    if isolated {
        crate::sandbox::check_allowed(&p.allow).map_err(|e| (Incomplete, e))?;
    }
    Ok(())
}

fn no_bubblewrap() -> String {
    tr!("Isolation requested but bubblewrap is not available: install the “bubblewrap” package or turn off isolation for this provider in the settings")
}

/// Preset commands of earlier versions, updated automatically: they saved the
/// conversation (and so the text of the emails) to disk.
const LEGACY_COMMANDS: &[(&str, &str)] = &[
    (r#"claude -p --tools "" --strict-mcp-config --disable-slash-commands"#, "claude"),
    ("codex exec --skip-git-repo-check --sandbox read-only -", "codex"),
    ("codex exec --skip-git-repo-check --sandbox read-only --color never -", "codex"),
];

/// Updates the providers still on a preset command of an earlier version.
pub fn upgrade_legacy(providers: &mut [AiProvider]) -> bool {
    let mut changed = false;
    for p in providers.iter_mut() {
        if let Some((_, id)) = LEGACY_COMMANDS.iter().find(|(c, _)| p.command.trim() == *c)
            && let Some(preset) = PRESETS.iter().find(|x| x.id == *id)
        {
            p.command = preset.command.into();
            changed = true;
        }
    }
    changed
}

pub fn provider_from(p: &Preset) -> AiProvider {
    AiProvider { id: p.id.into(), name: p.name.into(), command: p.command.into(), sandbox: true, ..Default::default() }
}

/// Provider of the first setup: Claude (without tools) if present, otherwise
/// the first installed CLI. Agentic CLIs only if they can run isolated
/// (AUD-003). None if no known CLI is installed.
pub fn default_provider() -> Option<AiProvider> {
    let isolated = crate::sandbox::available();
    PRESETS.iter().find(|p| (p.text_only || isolated) && installed(p.program)).map(provider_from)
}

/// The preset of the only provider, if it is still exactly as the first launch
/// added it: the user never configured AI (issue #4).
fn auto_default(providers: &[AiProvider]) -> Option<&'static Preset> {
    let [p] = providers else { return None };
    let preset = PRESETS.iter().find(|pr| pr.id == p.id)?;
    let auto = provider_from(preset);
    (p.name == auto.name && p.command == auto.command && p.sandbox && p.allow.is_empty()).then_some(preset)
}

/// Earlier versions put Claude Code in the configuration at first launch even
/// when it was not installed. A provider still exactly as it was added
/// automatically, whose program is missing, is removed.
pub fn drop_unused_default(providers: &mut Vec<AiProvider>, default: &mut Option<String>) -> bool {
    let Some(preset) = auto_default(providers) else { return false };
    if installed(preset.program) {
        return false;
    }
    providers.clear();
    *default = None;
    true
}

/// Graphical apps often start with a reduced PATH: we add the folders where
/// CLIs usually live (npm, cargo, bun, pipx, brew…).
/// PATH with the folders where CLIs are usually installed, computed once
/// (before, on every "installed" check and every run).
fn augmented_path() -> String {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(compute_path).clone()
}

fn compute_path() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut parts: Vec<String> = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    for extra in [
        format!("{home}/.local/bin"),
        format!("{home}/.cargo/bin"),
        format!("{home}/.bun/bin"),
        format!("{home}/.npm-global/bin"),
        format!("{home}/.volta/bin"),
        format!("{home}/.deno/bin"),
        format!("{home}/go/bin"),
        "/usr/local/bin".into(),
        "/opt/homebrew/bin".into(),
        "/usr/bin".into(),
        "/bin".into(),
    ] {
        if !parts.contains(&extra) {
            parts.push(extra);
        }
    }
    parts.join(":")
}

/// Limit for `{prompt}` as an argument: on Linux a single argument cannot
/// exceed 128 KB and the command line is readable in /proc (AUD-009).
const MAX_ARG_PROMPT: usize = 100 * 1024;

/// Private working directory for a single run: random name, 0700
/// permissions, owner verified, deleted at the end (AUD-001).
pub struct Workdir(PathBuf);

impl Workdir {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Workdir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn private_base() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("yatagarasu-ai");
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(&base).map_err(|e| tr!("AI working directory: {0}", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = std::fs::symlink_metadata(&base).map_err(|e| e.to_string())?;
        // Who am I? A freshly created file belongs to the current effective
        // user. Asked only once; the check below still runs on every use.
        static ME: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        let me = match ME.get() {
            Some(me) => *me,
            None => {
                let probe = base.join(format!(".owner-{}", random_suffix()));
                let me = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&probe)
                    .and_then(|f| f.metadata())
                    .map(|m| m.uid());
                let _ = std::fs::remove_file(&probe);
                let me = me.map_err(|e| tr!("AI working directory not usable: {0}", e))?;
                *ME.get_or_init(|| me)
            }
        };
        if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != me {
            return Err(tr!("{0} does not belong to the current user: refusing to use it", base.display()));
        }
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(base)
}

fn random_suffix() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.write_u32(std::process::id());
    format!("{:016x}", h.finish())
}

pub fn new_workdir() -> Result<Workdir, String> {
    let base = private_base()?;
    for _ in 0..8 {
        let dir = base.join(format!("run-{}", random_suffix()));
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        match b.create(&dir) {
            Ok(()) => return Ok(Workdir(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(tr!("AI working directory: {0}", e)),
        }
    }
    Err(tr!("Cannot create an AI working directory"))
}

fn write_private(path: &Path, data: &str) -> Result<(), String> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).and_then(|mut f| f.write_all(data.as_bytes())).map_err(|e| e.to_string())
}

/// How to run the CLI: isolated with bubblewrap (default) or directly.
#[derive(Clone, Copy)]
pub enum Isolation<'a> {
    None,
    /// extra folders accessible read-write
    Sandbox(&'a [String]),
}

/// Builds the process. Placeholders: `{prompt}` (argument), `{prompt_file}`
/// (path of a private file with the prompt); without placeholders the prompt goes to stdin.
#[cfg(test)]
pub fn build_command(command_line: &str, prompt: &str, iso: Isolation<'_>) -> Result<(Command, bool, Workdir), String> {
    build_command_opts(command_line, prompt, iso, false)
}

/// Like `build_command`; with `tty` (interactive tests, isolated Linux, prompt
/// not on stdin) the CLI gets a virtual terminal: some (Antigravity) ask for
/// the sign-in code only if stdin is a terminal.
pub fn build_command_opts(
    command_line: &str,
    prompt: &str,
    iso: Isolation<'_>,
    tty: bool,
) -> Result<(Command, bool, Workdir), String> {
    let argv = shell_words::split(command_line).map_err(|e| tr!("Invalid command: {0}", e))?;
    let (program, args) = argv.split_first().ok_or_else(|| tr!("Empty command"))?;
    let workdir = new_workdir()?;
    let uses_arg = args.iter().any(|a| a.contains("{prompt}"));
    let uses_file = args.iter().any(|a| a.contains("{prompt_file}"));
    if uses_arg && prompt.len() > MAX_ARG_PROMPT {
        return Err(tr!(
            "The prompt ({0} KB) is too long to be passed as an argument: use {prompt_file} or stdin",
            prompt.len() / 1024
        ));
    }
    let prompt_file = workdir.path().join("prompt.txt");
    if uses_file {
        write_private(&prompt_file, prompt)?;
    }
    let file_str = prompt_file.to_string_lossy().into_owned();
    let args: Vec<String> = args
        .iter()
        .map(|a| a.replace("{prompt_file}", &file_str).replace("{prompt}", prompt))
        .collect();
    let via_stdin = !uses_arg && !uses_file;

    let path = augmented_path();
    let mut cmd = match iso {
        Isolation::Sandbox(extra) if cfg!(target_os = "linux") => {
            let bw = crate::sandbox::bwrap().ok_or_else(no_bubblewrap)?;
            let plan = crate::sandbox::plan(program, &path, extra)?;
            crate::sandbox::wrap(bw, &plan, &args, workdir.path(), &path, tty && !via_stdin)
        }
        _ => {
            let mut c = Command::new(program);
            c.args(&args).env("PATH", &path).env("NO_COLOR", "1").env("TERM", "dumb");
            c
        }
    };
    cmd.current_dir(workdir.path())
        .stdin(if via_stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    Ok((cmd, via_stdin, workdir))
}

/// Emits the valid UTF-8 text, keeping aside any truncated bytes.
fn drain_utf8(pending: &mut Vec<u8>) -> String {
    match std::str::from_utf8(pending) {
        Ok(s) => {
            let s = s.to_string();
            pending.clear();
            s
        }
        Err(e) => {
            let valid = e.valid_up_to();
            let s = String::from_utf8_lossy(&pending[..valid]).into_owned();
            // invalid bytes (not just truncated): drop them
            let keep_from = if e.error_len().is_some() { valid + 1 } else { valid };
            pending.drain(..keep_from.min(pending.len()));
            s
        }
    }
}

/// Interactive test: stderr is shown live and, if the prompt does not go
/// through stdin, stdin stays open to complete the CLI's sign-in
/// (e.g. pasting the authorization code).
pub struct Interactive<'a> {
    pub app: &'a AiState,
    pub id: &'a str,
}

/// Output destination: `(text, from_stderr)`.
type Emit = std::sync::Arc<dyn Fn(String, bool) + Send + Sync>;

async fn execute(
    emit: Emit,
    provider: &AiProvider,
    prompt: &str,
    cancel: oneshot::Receiver<()>,
    interactive: Option<Interactive<'_>>,
) -> Result<(), Failure> {
    let command_line = provider.command.as_str();
    let iso = if provider.sandbox { Isolation::Sandbox(&provider.allow) } else { Isolation::None };
    let (mut cmd, via_stdin, _workdir) = build_command_opts(command_line, prompt, iso, interactive.is_some())?;
    let live_stdin = interactive.is_some() && !via_stdin;
    if live_stdin {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| tr!("Cannot start “{0}”: {1}", command_line, e))?;

    if let (true, Some(it)) = (live_stdin, &interactive) {
        let stdin = child.stdin.take().ok_or_else(|| tr!("stdin not available"))?;
        if let Some(job) = it.app.running.lock().unwrap().get_mut(it.id) {
            job.stdin = Some(std::sync::Arc::new(tokio::sync::Mutex::new(stdin)));
        }
    }

    if via_stdin {
        let mut stdin = child.stdin.take().ok_or_else(|| tr!("stdin not available"))?;
        let p = prompt.to_string();
        tokio::spawn(async move {
            let _ = stdin.write_all(p.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }

    let mut stderr = child.stderr.take().ok_or_else(|| tr!("stderr not available"))?;
    let live_err = interactive.is_some();
    let emit_err = emit.clone();
    let err_task = tokio::spawn(async move {
        // the error message only needs the last lines: 8 KB cap
        const KEEP: usize = 8 * 1024;
        let mut all = Vec::new();
        let mut buf = [0u8; 4096];
        let mut pending = Vec::new();
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            if !live_err {
                all.extend_from_slice(&buf[..n]);
                if all.len() > 2 * KEEP {
                    all.drain(..all.len() - KEEP);
                }
            }
            if live_err {
                pending.extend_from_slice(&buf[..n]);
                let text = drain_utf8(&mut pending);
                if !text.is_empty() {
                    emit_err(text, true);
                }
            }
        }
        if live_err {
            // already shown live
            return String::new();
        }
        String::from_utf8_lossy(&all).into_owned()
    });

    let mut stdout = child.stdout.take().ok_or_else(|| tr!("stdout not available"))?;
    let reader = async {
        // One IPC event every ~30 ms instead of one per read (fast models
        // produce 50–150 per second): same smoothness, much less work for the
        // webview. The first text goes out immediately, and if the model
        // pauses a timer flushes the buffer anyway.
        const FLUSH: std::time::Duration = std::time::Duration::from_millis(30);
        let mut buf = [0u8; 4096];
        let mut pending = Vec::new();
        let mut out = String::new();
        let mut last: Option<std::time::Instant> = None;
        let flush = |out: &mut String, last: &mut Option<std::time::Instant>| {
            if !out.is_empty() {
                emit(std::mem::take(out), false);
                *last = Some(std::time::Instant::now());
            }
        };
        loop {
            let read = match (out.is_empty(), last) {
                (false, Some(t)) => {
                    // `read` is cancel-safe: if the timer fires nothing is lost
                    match tokio::time::timeout(FLUSH.saturating_sub(t.elapsed()), stdout.read(&mut buf)).await {
                        Ok(r) => r,
                        Err(_) => {
                            flush(&mut out, &mut last);
                            continue;
                        }
                    }
                }
                _ => stdout.read(&mut buf).await,
            };
            let n = read.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            pending.extend_from_slice(&buf[..n]);
            out.push_str(&drain_utf8(&mut pending));
            if last.is_none_or(|t| t.elapsed() >= FLUSH) || out.len() >= 4096 {
                flush(&mut out, &mut last);
            }
        }
        flush(&mut out, &mut last);
        child.wait().await.map_err(|e| e.to_string())
    };

    let status = tokio::select! {
        r = reader => r?,
        _ = cancel => return Err(tr!("Cancelled").into()),
        _ = tokio::time::sleep(TIMEOUT) => return Err(tr!("Timed out (10 minutes)").into()),
    };

    if !status.success() {
        let stderr = err_task.await.unwrap_or_default();
        let tail: String = stderr.trim().chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(Failure {
            reason: Reason::Other,
            message: tr!("{0} stopped with an error (code {1})", provider.name, status.code().map(|c| c.to_string()).unwrap_or("?".into())),
            detail: (!tail.is_empty()).then_some(tail),
        });
    }
    Ok(())
}

impl AiState {
    pub async fn run(&self, app: AppHandle, id: String, provider: AiProvider, prompt: String, interactive: bool) {
        let (tx, rx) = oneshot::channel();
        self.running.lock().unwrap().insert(id.clone(), Job { cancel: tx, stdin: None });
        let it = interactive.then_some(Interactive { app: self, id: &id });
        let (app2, id2) = (app.clone(), id.clone());
        let emit: Emit = std::sync::Arc::new(move |text, err| {
            let _ = app2.emit("ai://chunk", Chunk { id: &id2, text, err });
        });
        let result = if provider.is_command() {
            execute(emit, &provider, &prompt, rx, it).await
        } else {
            api::run(emit, &provider, crate::config::ai_key, &prompt, rx, TIMEOUT).await
        };
        self.running.lock().unwrap().remove(&id);
        let _ = app.emit(
            "ai://done",
            match result {
                Ok(()) => Done { id: &id, ok: true, error: None, detail: None },
                Err(e) => Done { id: &id, ok: false, error: Some(e.message), detail: e.detail },
            },
        );
    }

    pub fn cancel(&self, id: &str) {
        if let Some(job) = self.running.lock().unwrap().remove(id) {
            let _ = job.cancel.send(());
        }
    }

    /// Sends a line to the stdin of a running interactive test.
    pub async fn input(&self, id: &str, text: &str) -> Result<(), String> {
        let stdin = self
            .running
            .lock()
            .unwrap()
            .get(id)
            .and_then(|j| j.stdin.clone())
            .ok_or_else(|| tr!("This command does not accept answers"))?;
        let mut line = text.replace(['\r', '\n'], "");
        line.push('\n');
        let mut w = stdin.lock().await;
        w.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
        w.flush().await.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_split_is_preserved() {
        let s = "café ☕".as_bytes();
        let mut pending = s[..4].to_vec(); // splits the "é"
        let mut out = drain_utf8(&mut pending);
        pending.extend_from_slice(&s[4..]);
        out.push_str(&drain_utf8(&mut pending));
        assert_eq!(out, "café ☕");
    }

    #[test]
    fn placeholder_is_single_argument() {
        let (cmd, stdin, _w) = build_command("echo --x {prompt}", "a b; rm -rf ~", Isolation::None).unwrap();
        assert!(!stdin);
        let args: Vec<_> = cmd.as_std().get_args().collect();
        assert_eq!(args, ["--x", "a b; rm -rf ~"]);
    }

    #[test]
    fn workdir_is_private_and_removed() {
        let (cmd, _, w) = build_command("cat {prompt_file}", "hello", Isolation::None).unwrap();
        let dir = w.path().to_path_buf();
        assert_eq!(cmd.as_std().get_current_dir(), Some(dir.as_path()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
            let f = dir.join("prompt.txt");
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::read_to_string(f).unwrap(), "hello");
        }
        assert!(!dir.starts_with("/tmp/yatagarasu-ai"));
        drop(w);
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn sandboxed_command_reads_prompt_file_only() {
        if !crate::sandbox::available() {
            return;
        }
        let none: [String; 0] = [];
        let (mut cmd, stdin, _w) =
            build_command("sh -c 'cat \"$0\"; ls -A ~ | wc -l' {prompt_file}", "hello", Isolation::Sandbox(&none)).unwrap();
        assert!(!stdin);
        let out = cmd.output().await.unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "hello0\n");
    }

    /// Streaming groups the reads: many fast writes become few events, but the
    /// text arrives whole and what comes after a pause does not wait for the
    /// process to end.
    #[tokio::test]
    async fn streaming_is_coalesced() {
        let wd = new_workdir().unwrap();
        let script = wd.path().join("fast-cli");
        std::fs::write(
            &script,
            "#!/bin/sh\ni=0\nwhile [ $i -lt 300 ]; do printf x; i=$((i+1)); done\nsleep 0.3\nprintf END\nsleep 0.5\n",
        )
        .unwrap();
        // run through sh, never executed itself: executing a file just written
        // fails with "Text file busy" when another test forks meanwhile
        let provider = AiProvider { id: "x".into(), name: "x".into(), command: format!("sh {}", script.display()), sandbox: false, ..Default::default() };
        let started = std::time::Instant::now();
        let out = std::sync::Arc::new(Mutex::new(Vec::<(String, std::time::Duration)>::new()));
        let sink = out.clone();
        let emit: Emit = std::sync::Arc::new(move |t, _| sink.lock().unwrap().push((t, started.elapsed())));
        let (_tx, rx) = oneshot::channel();
        execute(emit, &provider, "ping", rx, None).await.unwrap();
        let chunks = out.lock().unwrap();
        let text: String = chunks.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(text, format!("{}END", "x".repeat(300)));
        assert!(chunks.len() < 20, "too many events: {}", chunks.len());
        // "END" arrives during the final pause, not when the process closes
        let end = chunks.iter().find(|(t, _)| t.contains("END")).unwrap().1;
        let total = started.elapsed();
        assert!(total - end > std::time::Duration::from_millis(300), "END at {end:?} of {total:?}");
    }

    /// The interactive test shows stderr live and accepts the answer (e.g. a
    /// sign-in code) on stdin; normal requests do not.
    #[tokio::test]
    async fn interactive_test_streams_stderr_and_accepts_input() {
        let wd = new_workdir().unwrap();
        let script = wd.path().join("fake-cli");
        std::fs::write(&script, "#!/bin/sh\necho 'Visit https://accounts.example/auth?x=1' >&2\nread code\necho \"OK $code $1\"\n").unwrap();
        // run through sh, never executed itself: executing a file just written
        // fails with "Text file busy" when another test forks meanwhile
        let provider = AiProvider {
            id: "x".into(),
            name: "x".into(),
            command: format!("sh {} {{prompt}}", script.display()),
            sandbox: false,
            ..Default::default()
        };
        let state = AiState::default();
        let (tx, rx) = oneshot::channel();
        state.running.lock().unwrap().insert("t".into(), Job { cancel: tx, stdin: None });
        let out = std::sync::Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
        let sink = out.clone();
        let emit: Emit = std::sync::Arc::new(move |t, e| sink.lock().unwrap().push((t, e)));
        let run = execute(emit, &provider, "ping", rx, Some(Interactive { app: &state, id: "t" }));
        let driver = async {
            for _ in 0..250 {
                if out.lock().unwrap().iter().any(|(t, e)| *e && t.contains("https://accounts.example")) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            state.input("t", "CODE\n123").await.unwrap();
        };
        let (r, ()) = tokio::join!(run, driver);
        r.unwrap();
        let stdout: String = out.lock().unwrap().iter().filter(|(_, e)| !e).map(|(t, _)| t.as_str()).collect();
        // line breaks removed: a single line reaches the CLI
        assert_eq!(stdout.trim(), "OK CODE123 ping");

        // normal request: no stdin, no live stderr
        let (tx, rx) = oneshot::channel();
        state.running.lock().unwrap().insert("n".into(), Job { cancel: tx, stdin: None });
        let quiet = std::sync::Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
        let sink = quiet.clone();
        let emit: Emit = std::sync::Arc::new(move |t, e| sink.lock().unwrap().push((t, e)));
        assert!(state.input("n", "x").await.is_err());
        execute(emit, &provider, "ping", rx, None).await.unwrap();
        assert!(quiet.lock().unwrap().iter().all(|(_, e)| !e));
    }

    #[test]
    fn status_says_what_is_missing() {
        let of = |command: &str, sandbox: bool, allow: &[&str]| {
            let s = status(&AiProvider { id: "x".into(), name: "x".into(), command: command.into(), sandbox, allow: allow.iter().map(|a| a.to_string()).collect(), ..Default::default() });
            (s.state, s.problem.unwrap_or_default())
        };
        assert_eq!(of("sh -c true", false, &[]), (Readiness::Available, String::new()));
        for nothing in ["", "   ", "\"\" -p", "tool \"not closed"] {
            let (state, problem) = of(nothing, false, &[]);
            assert_eq!(state, Readiness::Incomplete, "{nothing}");
            assert!(!problem.is_empty(), "{nothing}");
        }
        for gone in ["yata-no-such-program -p", "/usr/bin/yata-no-such-program", "/usr/bin"] {
            let (state, problem) = of(gone, false, &[]);
            assert_eq!(state, Readiness::Unavailable, "{gone}");
            assert!(problem.contains(gone.split(' ').next().unwrap()), "{problem}");
        }
        if crate::sandbox::available() {
            assert_eq!(of("sh", true, &["/usr/share"]).0, Readiness::Available);
            let (state, problem) = of("sh", true, &["/yata/no/such/folder"]);
            assert_eq!(state, Readiness::Incomplete);
            assert!(problem.contains("/yata/no/such/folder"), "{problem}");
            // a folder that is not used does not matter
            assert_eq!(of("sh", false, &["/yata/no/such/folder"]).0, Readiness::Available);
        }
    }

    /// The status and the start agree: what is called available can be built,
    /// and the rest fails for the reason given.
    #[test]
    fn status_and_start_agree() {
        if !crate::sandbox::available() {
            return;
        }
        for (command, allow) in [("sh -c true", vec![]), ("", vec![]), ("yata-no-such-program", vec![]), ("sh", vec!["/yata/no/such/folder".to_string()])] {
            let p = AiProvider { id: "x".into(), name: "x".into(), command: command.into(), sandbox: true, allow, ..Default::default() };
            let built = build_command(&p.command, "hi", Isolation::Sandbox(&p.allow));
            assert_eq!(status(&p).problem, built.err(), "{command}");
        }
    }

    #[test]
    fn auto_default_is_only_the_untouched_preset() {
        let auto = provider_from(&PRESETS[0]);
        assert!(auto_default(std::slice::from_ref(&auto)).is_some());
        let mut renamed = auto.clone();
        renamed.name = "Mine".into();
        assert!(auto_default(&[renamed]).is_none());
        assert!(auto_default(&[auto.clone(), provider_from(&PRESETS[1])]).is_none());
        assert!(auto_default(&[]).is_none());
    }

    #[test]
    fn only_untouched_missing_defaults_are_dropped() {
        // edited by the user: kept even if the program is missing
        let mut edited = provider_from(&PRESETS[0]);
        edited.command.push_str(" --model x");
        let mut v = vec![edited];
        let mut d = Some(v[0].id.clone());
        assert!(!drop_unused_default(&mut v, &mut d));
        assert_eq!(v.len(), 1);
        // a preset whose program is certainly missing, untouched: dropped
        let mut gone = provider_from(&PRESETS[0]);
        gone.id = "no-such".into();
        let mut v = vec![gone];
        assert!(!drop_unused_default(&mut v, &mut d), "unknown ids are never touched");
    }

    #[test]
    fn legacy_presets_stop_saving_sessions() {
        let mut v = vec![
            AiProvider { id: "a".into(), name: "a".into(), command: r#"claude -p --tools "" --strict-mcp-config --disable-slash-commands"#.into(), sandbox: true, ..Default::default() },
            AiProvider { id: "b".into(), name: "b".into(), command: "codex exec --skip-git-repo-check --sandbox read-only -".into(), sandbox: true, ..Default::default() },
            AiProvider { id: "c".into(), name: "c".into(), command: "claude -p --model x".into(), sandbox: true, ..Default::default() },
        ];
        assert!(upgrade_legacy(&mut v));
        assert!(v[0].command.ends_with("--no-session-persistence"));
        assert!(v[1].command.contains("--ephemeral"));
        assert_eq!(v[2].command, "claude -p --model x");
        assert!(!upgrade_legacy(&mut v));
    }

    #[test]
    fn long_prompt_as_argument_is_refused() {
        let err = build_command("tool {prompt}", &"x".repeat(200_000), Isolation::None).err().unwrap();
        assert!(err.contains("prompt_file"));
        assert!(build_command("tool", &"x".repeat(200_000), Isolation::None).is_ok());
    }
}

#[cfg(test)]
mod real_cli {
    use super::*;

    /// `YATA_REAL_AI=1 cargo test real_cli -- --ignored`: tests the isolated
    /// Claude preset against the installed CLI (uses one request).
    #[tokio::test]
    #[ignore]
    async fn claude_preset_in_sandbox() {
        if std::env::var_os("YATA_REAL_AI").is_none() {
            return;
        }
        let p = provider_from(&PRESETS[0]);
        let (mut cmd, stdin, _w) = build_command(&p.command, "", Isolation::Sandbox(&p.allow)).unwrap();
        assert!(stdin);
        let mut child = cmd.spawn().unwrap();
        let mut si = child.stdin.take().unwrap();
        si.write_all(b"Reply with the word OK only").await.unwrap();
        drop(si);
        let out = child.wait_with_output().await.unwrap();
        let s = String::from_utf8_lossy(&out.stdout);
        eprintln!("stdout: {s}\nstderr: {}", String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success());
        assert!(s.contains("OK"));
    }

    /// `YATA_REAL_AI_CMD='codex exec …' cargo test real_cli::any -- --ignored --nocapture`:
    /// tests any command, isolated (uses one request).
    #[tokio::test]
    #[ignore]
    async fn any_command_in_sandbox() {
        let Ok(command) = std::env::var("YATA_REAL_AI_CMD") else { return };
        let (mut cmd, stdin, _w) =
            build_command(&command, "Reply with the word OK only", Isolation::Sandbox(&[])).unwrap();
        let mut child = cmd.spawn().unwrap();
        if stdin {
            let mut si = child.stdin.take().unwrap();
            si.write_all(b"Reply with the word OK only").await.unwrap();
            drop(si);
        }
        let out = tokio::time::timeout(std::time::Duration::from_secs(180), child.wait_with_output()).await.unwrap().unwrap();
        let s = String::from_utf8_lossy(&out.stdout);
        eprintln!("status: {}\nstdout: {s}\nstderr: {}", out.status, String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success());
        assert!(s.contains("OK"));
    }

    /// `YATA_REAL_AGY=1 cargo test real_cli::agy -- --ignored --nocapture`:
    /// Antigravity's interactive test reaches the code prompt and forwards it
    /// (a fake code is rejected by Google).
    #[tokio::test]
    #[ignore]
    async fn agy_login_prompt_in_sandbox() {
        if std::env::var_os("YATA_REAL_AGY").is_none() {
            return;
        }
        let provider = provider_from(PRESETS.iter().find(|p| p.program == "agy").unwrap());
        let state = AiState::default();
        let (tx, rx) = oneshot::channel();
        state.running.lock().unwrap().insert("t".into(), Job { cancel: tx, stdin: None });
        let out = std::sync::Arc::new(Mutex::new(String::new()));
        let sink = out.clone();
        let emit: Emit = std::sync::Arc::new(move |t, _| sink.lock().unwrap().push_str(&t));
        let run = execute(emit, &provider, "Reply with the word OK only: OK", rx, Some(Interactive { app: &state, id: "t" }));
        let driver = async {
            for _ in 0..600 {
                if out.lock().unwrap().contains("paste the authorization code") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            state.input("t", "fake-code").await.unwrap();
        };
        let (r, ()) = tokio::join!(run, driver);
        let o = out.lock().unwrap().clone();
        eprintln!("result: {r:?}\n{}", o.lines().filter(|l| !l.contains("client_id")).collect::<Vec<_>>().join("\n"));
        assert!(o.contains("Malformed auth code") || o.contains("invalid_grant"), "{o}");
    }
}

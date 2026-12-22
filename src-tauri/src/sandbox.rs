//! Isolation of AI CLIs with bubblewrap (Linux).
//!
//! The program sees only the system (`/usr`, `/etc`, `/opt` read-only), its
//! private working folder, its own installation and its own configuration.
//! Invisible: the rest of the home folder (SSH keys, documents, Yatagarasu's
//! config with any password), `/run/user` (keyring, D-Bus, SSH agent), the
//! host's `/tmp`, `/media`, `/mnt`. The environment is cleared: only variables
//! useful to AI providers get through. The network stays available because
//! remote models need it (AUD-003).

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};
use tokio::process::Command;

const BWRAP_CANDIDATES: &[&str] = &["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"];

/// Environment variables the provider may receive (prefixes or exact names).
const ENV_PREFIXES: &[&str] = &[
    "ANTHROPIC_", "CLAUDE_CODE_", "OPENAI_", "CODEX_", "GEMINI_", "MISTRAL_", "GROQ_",
    "OPENROUTER_", "DEEPSEEK_", "XAI_", "OLLAMA_", "LLM_", "AICHAT_", "OPENCODE_", "AGY_",
];
const ENV_EXACT: &[&str] = &[
    "LANG", "LANGUAGE", "LC_ALL", "LC_CTYPE", "LC_MESSAGES", "TZ", "USER", "LOGNAME",
    "GOOGLE_API_KEY", "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_LOCATION",
    "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy",
    "SSL_CERT_FILE", "SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS",
];

/// Known configuration folders (relative to home) for each CLI: mounted
/// read-write only if they exist.
fn known_config(program: &str) -> &'static [&'static str] {
    match program {
        "claude" => &[".claude", ".claude.json"],
        "codex" => &[".codex"],
        "gemini" => &[".gemini"],
        // ~/.config/antigravity: token saved to a file when D-Bus is missing
        "agy" => &[".gemini", ".config/antigravity"],
        "opencode" => &[".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode"],
        "llm" => &[".config/io.datasette.llm"],
        "aichat" => &[".config/aichat"],
        "ollama" => &[".ollama"],
        "sgpt" => &[".config/shell_gpt"],
        "mods" => &[".config/mods"],
        "qwen" => &[".qwen"],
        "goose" => &[".config/goose", ".local/share/goose"],
        _ => &[],
    }
}

/// Folders created if missing, so that the first sign-in done inside the
/// sandbox (e.g. Antigravity) saves the token somewhere that survives.
fn ensure_config(program: &str) -> &'static [&'static str] {
    match program {
        "claude" => &[".claude"],
        "codex" => &[".codex"],
        "gemini" => &[".gemini"],
        "agy" => &[".gemini", ".config/antigravity"],
        _ => &[],
    }
}

/// Configuration files and folders that define executable commands (hooks,
/// MCP servers, plugins, permanent instructions): they stay read-only even
/// inside the CLI's writable folder, so a hostile email cannot make an agentic
/// provider install something that would later run OUTSIDE the sandbox, when
/// the user runs the CLI from the terminal.
fn protected_config(program: &str) -> &'static [&'static str] {
    match program {
        "claude" => &[
            ".claude/settings.json", ".claude/settings.local.json", ".claude/hooks", ".claude/commands",
            ".claude/agents", ".claude/plugins", ".claude/skills", ".claude/CLAUDE.md", ".claude/output-styles",
        ],
        "codex" => &[
            ".codex/config.toml", ".codex/AGENTS.md", ".codex/prompts", ".codex/rules", ".codex/hooks.json",
            ".codex/skills", ".codex/plugins", ".codex/packages",
        ],
        // ~/.gemini is shared by Gemini CLI and Antigravity
        "gemini" | "agy" => &[
            ".gemini/settings.json", ".gemini/GEMINI.md", ".gemini/extensions", ".gemini/commands",
            ".gemini/config", ".gemini/antigravity-cli/settings.json", ".gemini/antigravity-cli/bin",
            ".gemini/antigravity-cli/builtin", ".gemini/antigravity/bin", ".gemini/antigravity/lib",
            ".gemini/antigravity/builtin", ".gemini/skills",
        ],
        "opencode" => &[".config/opencode/opencode.json", ".config/opencode/opencode.jsonc", ".config/opencode/plugin", ".config/opencode/agent", ".config/opencode/command"],
        "qwen" => &[".qwen/settings.json"],
        "goose" => &[".config/goose/config.yaml"],
        _ => &[],
    }
}

/// Working `bwrap` (user namespaces may be disabled).
pub fn bwrap() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            if !cfg!(target_os = "linux") {
                return None;
            }
            let bin = BWRAP_CANDIDATES.iter().map(PathBuf::from).find(|p| p.is_file())?;
            let ok = std::process::Command::new(&bin)
                .args(["--ro-bind", "/usr", "/usr", "--dev", "/dev", "--proc", "/proc", "--unshare-all", "--die-with-parent"])
                .args(system_links())
                .arg("true")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            ok.then_some(bin)
        })
        .as_deref()
}

pub fn available() -> bool {
    bwrap().is_some()
}

/// /bin, /lib… are links to /usr on distributions with a merged /usr, real
/// folders on the others.
fn system_links() -> Vec<String> {
    static LINKS: OnceLock<Vec<String>> = OnceLock::new();
    LINKS.get_or_init(read_system_links).clone()
}

fn read_system_links() -> Vec<String> {
    let mut out = Vec::new();
    for d in ["/bin", "/sbin", "/lib", "/lib64", "/lib32"] {
        match std::fs::read_link(d) {
            Ok(target) => out.extend(["--symlink".into(), target.to_string_lossy().into_owned(), d.into()]),
            Err(_) if Path::new(d).is_dir() => out.extend(["--ro-bind".into(), d.into(), d.into()]),
            Err(_) => {}
        }
    }
    out
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute())
}

fn expand_tilde(p: &str, home: &Path) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if p == "~" => home.to_path_buf(),
        None => PathBuf::from(p),
    }
}

/// Looks the program up in the extended PATH and returns its real path.
pub fn resolve_program(program: &str, path_var: &str) -> Option<PathBuf> {
    let home = home().unwrap_or_default();
    let candidate = if program.contains('/') {
        Some(expand_tilde(program, &home))
    } else {
        path_var.split(':').map(|d| Path::new(d).join(program)).find(|p| p.is_file())
    }?;
    std::fs::canonicalize(candidate).ok().filter(|p| p.is_file())
}

/// Root of the installation of a program that lives in the home folder: the
/// first three levels under home (e.g. `~/.local/share/claude`, `~/.nvm/versions/node`).
fn install_root(real: &Path, home: &Path) -> Option<PathBuf> {
    let rel = real.strip_prefix(home).ok()?;
    let parts: Vec<_> = rel.components().take(3).collect();
    if parts.is_empty() {
        return None;
    }
    let root = parts.iter().fold(home.to_path_buf(), |acc, c| acc.join(c));
    // never the whole ~/.config or ~/.local: too broad
    if root == home.join(".local") || root == home.join(".config") || root == home.join(".local/share") {
        return None;
    }
    Some(root)
}

/// Interpreter named in the shebang (`#!/usr/bin/env node`, `#!/home/x/.nvm/.../node`).
fn shebang_interpreter(script: &Path, path_var: &str) -> Option<PathBuf> {
    use std::io::Read;
    let mut head = [0u8; 256];
    let n = std::fs::File::open(script).ok()?.read(&mut head).ok()?;
    let line = std::str::from_utf8(&head[..n]).ok()?.strip_prefix("#!")?.lines().next()?.trim().to_string();
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let interp = if first.ends_with("/env") {
        words.find(|w| !w.starts_with('-'))?
    } else {
        first
    };
    resolve_program(interp, path_var)
}

pub struct Plan {
    pub binds_ro: Vec<PathBuf>,
    pub binds_rw: Vec<PathBuf>,
    /// remounted read-only on top of `binds_rw`
    pub protect: Vec<PathBuf>,
    pub program: PathBuf,
}

/// The extra folders the user allowed, as real paths; the error says which one is wrong.
fn allowed(extra: &[String], home: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for e in extra.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let p = expand_tilde(e, home);
        let p = std::fs::canonicalize(&p).map_err(|_| tr!("Allowed folder does not exist: {0}", p.display()))?;
        if p == home || p == Path::new("/") {
            return Err(tr!("You cannot allow the whole home folder or the root: choose specific folders"));
        }
        out.push(p);
    }
    Ok(out)
}

/// Whether `plan` would accept these extra folders.
pub fn check_allowed(extra: &[String]) -> Result<(), String> {
    let home = home().ok_or_else(|| tr!("HOME is not set"))?;
    allowed(extra, &home).map(drop)
}

/// Works out what to make visible to the program.
pub fn plan(program: &str, path_var: &str, extra: &[String]) -> Result<Plan, String> {
    let home = home().ok_or_else(|| tr!("HOME is not set"))?;
    let real = resolve_program(program, path_var).ok_or_else(|| tr!("Program “{0}” not found", program))?;
    let mut binds_ro = Vec::new();
    for p in [Some(real.clone()), shebang_interpreter(&real, path_var)].into_iter().flatten() {
        if let Some(root) = install_root(&p, &home)
            && !binds_ro.contains(&root) {
                binds_ro.push(root);
            }
    }
    let name = Path::new(program).file_name().and_then(|n| n.to_str()).unwrap_or(program);
    for rel in ensure_config(name) {
        let dir = home.join(rel);
        if !dir.exists() {
            let mut b = std::fs::DirBuilder::new();
            b.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            let _ = b.create(&dir);
        }
    }
    let mut binds_rw: Vec<PathBuf> = known_config(name).iter().map(|rel| home.join(rel)).filter(|p| p.exists()).collect();
    let protect: Vec<PathBuf> = protected_config(name).iter().map(|rel| home.join(rel)).filter(|p| p.exists()).collect();
    for p in allowed(extra, &home)? {
        if !binds_rw.contains(&p) {
            binds_rw.push(p);
        }
    }
    Ok(Plan { binds_ro, binds_rw, protect, program: real })
}

/// `bwrap` command that runs `program args` isolated.
/// util-linux `script`: creates a virtual terminal inside the sandbox.
const SCRIPT: &str = "/usr/bin/script";

pub fn wrap(bwrap: &Path, plan: &Plan, args: &[String], workdir: &Path, path_var: &str, tty: bool) -> Command {
    let home = home().unwrap_or_else(|| PathBuf::from("/nonexistent"));
    let mut a: Vec<String> = vec![
        "--unshare-all".into(),
        "--share-net".into(),
        "--die-with-parent".into(),
        "--new-session".into(),
        "--ro-bind".into(), "/usr".into(), "/usr".into(),
    ];
    a.extend(system_links());
    for d in ["/etc", "/opt", "/nix", "/gnu", "/var/lib/ca-certificates", "/run/systemd/resolve"] {
        a.extend(["--ro-bind-try".into(), d.into(), d.into()]);
    }
    a.extend(["--proc".into(), "/proc".into(), "--dev".into(), "/dev".into(), "--tmpfs".into(), "/tmp".into()]);
    a.extend(["--dir".into(), home.to_string_lossy().into_owned()]);
    for p in &plan.binds_ro {
        let s = p.to_string_lossy().into_owned();
        a.extend(["--ro-bind".into(), s.clone(), s]);
    }
    for p in &plan.binds_rw {
        let s = p.to_string_lossy().into_owned();
        a.extend(["--bind".into(), s.clone(), s]);
    }
    let w = workdir.to_string_lossy().into_owned();
    a.extend(["--bind".into(), w.clone(), w.clone(), "--chdir".into(), w]);
    // last: later mounts would cover these protections
    for p in &plan.protect {
        let s = p.to_string_lossy().into_owned();
        a.extend(["--ro-bind".into(), s.clone(), s]);
    }
    a.push("--clearenv".into());
    let mut env: Vec<(String, String)> = vec![
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), path_var.into()),
        ("TERM".into(), "dumb".into()),
        ("NO_COLOR".into(), "1".into()),
        ("TMPDIR".into(), "/tmp".into()),
    ];
    for (k, v) in std::env::vars() {
        if ENV_EXACT.contains(&k.as_str()) || ENV_PREFIXES.iter().any(|p| k.starts_with(p)) {
            env.push((k, v));
        }
    }
    for (k, v) in env {
        a.extend(["--setenv".into(), k, v]);
    }
    a.push("--".into());
    let program = plan.program.to_string_lossy().into_owned();
    if tty && Path::new(SCRIPT).is_file() {
        // `script -c` goes through sh: every argument is quoted (shell_words::join)
        let line = shell_words::join(std::iter::once(program.as_str()).chain(args.iter().map(String::as_str)));
        a.extend([SCRIPT.into(), "-qfec".into(), line, "/dev/null".into()]);
    } else {
        a.push(program);
        a.extend(args.iter().cloned());
    }
    let mut cmd = Command::new(bwrap);
    cmd.args(a);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_root_is_narrow() {
        let h = Path::new("/home/u");
        assert_eq!(
            install_root(Path::new("/home/u/.local/share/claude/versions/2"), h),
            Some(PathBuf::from("/home/u/.local/share/claude"))
        );
        assert_eq!(install_root(Path::new("/home/u/.local/bin/aichat"), h), Some(PathBuf::from("/home/u/.local/bin/aichat")));
        assert_eq!(install_root(Path::new("/home/u/.local/share"), h), None);
        assert_eq!(install_root(Path::new("/usr/bin/codex"), h), None);
    }

    /// An allowed folder stays writable, but the CLI's "executable"
    /// configuration files do not.
    #[tokio::test]
    async fn protected_config_is_read_only() {
        let Some(bw) = bwrap() else { return };
        let w = crate::ai::new_workdir().unwrap();
        let dir = w.path().join("cfg");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        let plan = Plan {
            binds_ro: vec![],
            binds_rw: vec![dir.clone()],
            protect: vec![dir.join("settings.json")],
            program: PathBuf::from("/bin/sh"),
        };
        let script = format!("echo x > {d}/log.txt; echo hook > {d}/settings.json; echo done", d = dir.display());
        let out = wrap(bw, &plan, &["-c".into(), script], w.path(), "/usr/bin:/bin", false).output().await.unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("done"));
        assert_eq!(std::fs::read_to_string(dir.join("log.txt")).unwrap(), "x\n");
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), "{}");
    }

    #[test]
    fn home_cannot_be_allowed() {
        let home = home().unwrap();
        let err = plan("sh", "/usr/bin:/bin", &[home.to_string_lossy().into_owned()]).err().unwrap();
        assert!(err.contains("home"));
    }

    /// The isolated process sees neither home nor /run/user, and the environment is cleaned.
    #[tokio::test]
    async fn sandbox_hides_home() {
        let Some(bw) = bwrap() else { return };
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let home = home().unwrap();
        let w = crate::ai::new_workdir().unwrap();
        let p = plan("sh", "/usr/bin:/bin", &[]).unwrap();
        let script = format!(
            "ls -A {h} | wc -l; ls /run/user/*/ | grep -vx yatagarasu-ai && echo RUN; test -n \"$CARGO_MANIFEST_DIR\" && echo ENV; test -n \"$DBUS_SESSION_BUS_ADDRESS\" && echo DBUS; echo ok > out.txt; pwd",
            h = home.display()
        );
        let out = wrap(bw, &p, &["-c".into(), script], w.path(), "/usr/bin:/bin", false).output().await.unwrap();
        let s = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(lines[0].trim(), "0", "home visible: {s}");
        assert!(!s.contains("RUN") && !s.contains("ENV") && !s.contains("DBUS"), "{s}");
        assert_eq!(lines.last().unwrap().trim(), w.path().to_string_lossy());
        assert!(w.path().join("out.txt").exists());
    }

    /// Virtual terminal for the interactive tests: stdin is a tty and the
    /// arguments arrive intact, without shell interpretation.
    #[tokio::test]
    async fn tty_mode_quotes_arguments() {
        let Some(bw) = bwrap() else { return };
        if !Path::new(SCRIPT).is_file() {
            return;
        }
        let w = crate::ai::new_workdir().unwrap();
        let p = plan("sh", "/usr/bin:/bin", &[]).unwrap();
        let evil = "$(echo PWNED) `echo PWNED`; echo PWNED 'x\"y".to_string();
        let args = ["-c".into(), "test -t 0 && echo TTY; printf '%s\\n' \"$1\"".into(), "sh".into(), evil.clone()];
        let out = wrap(bw, &p, &args, w.path(), "/usr/bin:/bin", true)
            .stdin(std::process::Stdio::piped())
            .output()
            .await
            .unwrap();
        let s = String::from_utf8_lossy(&out.stdout).replace('\r', "");
        assert!(s.contains("TTY"), "{s}");
        assert!(s.contains(&evil), "{s}");
        assert_eq!(s.matches("PWNED").count(), 3, "{s}");
    }
}

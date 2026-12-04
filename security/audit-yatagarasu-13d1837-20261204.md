# Security Audit — Yatagarasu 0.3.1+ (updates, build pipeline, translations, folder actions)

| | |
|---|---|
| Repository | `https://github.com/TeddyI3/yatagarasu` |
| Commit | `13d1837989c15d1fbb6adf02243299abec22852e` (`master`) |
| Date | 2026-12-04 |
| Techniques | SAST / DAST / IAST |

## 1. Executive Summary

Overall risk: **medium**, driven by one finding in the release process rather than in the app. The audit covers what changed after the previous report (`c1ebabc`, AUD-013…AUD-019): signed automatic updates and diagnostics, the Linux packaging and publishing scripts, the English/Italian translation layer, and the new folder actions (mark all as read, folder and account colors, trusted senders for remote content, animations).

There are **2 findings: 1 High, 1 Low**, numbered from AUD-020.
- **AUD-020 (High)**: the updater signing key is exported into the environment of the whole build, so every third-party build script, proc-macro and Node tool run by `npm ci`/`tauri build` can read it, with network access. A single compromised dependency could steal it and sign malicious updates that every installed copy would accept. Confirmed at runtime with a dummy key.
- **AUD-021 (Low)**: "Always from this sender" trusts the `From` address, which is not authenticated: a forged message from a trusted address loads remote content (read confirmation, IP address). Confirmed in WebKit.

The app's new surface otherwise holds: the hostile IMAP server could not inject commands through folder names, tampered local settings and hostile error texts were rendered inert, diagnostics remove email addresses, the webview still has no updater permissions. No secrets in code or history; dependencies unchanged since the previous audit.

## 2. Coverage & Methodology

| Phase | Run | Coverage | Notes |
|------|----------|-----------|------|
| SAST | Yes | Whole repository (95 files, ~18,100 lines of Rust/TS/Svelte). semgrep 1.186.0 with `p/rust`, `p/typescript`, `p/javascript`, `p/secrets`, `p/owasp-top-ten`, `p/xss`. Manual review of the new surface: `update.rs`, `i18n.rs`, `src/lib/i18n/index.ts`, `scripts/build-linux.sh`, `scripts/publish-release.sh`, `packaging/linux/Dockerfile`, `mail::mark_all_read` and the `mark_folder_read` command, `ai::drop_unused_default`, `colors.ts`, `motion.ts`, trusted-sender logic in `state.svelte.ts`/`MailBody.svelte`, `Sidebar.svelte` menus, capabilities and CSP. SCA with osv-scanner 2.7.1 and npm audit; secrets with gitleaks 8.30.1 and trufflehog 3.100.1 (code + history) | History has 2 commits |
| DAST | Yes | **Backend**: library built in the project's build image (rustc 1.100.1) and attacked from an `--internal` Docker network by a recording IMAP server (Python 3.13, TLS with a throwaway CA). 4 cases D1–D4 on `mark_all_read`. **UI**: production build of the cloned frontend served with the real CSP from `tauri.conf.json`, driven with Playwright 1.58 / **WebKit**, `--network none`, simulated IPC. 7 cases U30–U36 | Real Tauri runtime not driven (as in the previous reports); updater not exercised against a hostile update server |
| IAST | Partial | Recording IMAP server log (every command received), WebKit request log and DOM inspection, and a build-time probe: a stand-in crate build script and Node run inside the real build image with the same environment as `build-linux.sh` and a **dummy** key, reporting what they can see | No IAST agent for Rust/WebKit; no real dependency was modified |

## 3. Findings summary

| ID | Title | Severity | Detected by | Confidence |
|----|--------|----------|-------------|-----------|
| AUD-020 | Updater signing key exposed to all build-time third-party code, with network access | High (7.6) | SAST + IAST | High |
| AUD-021 | Trusted sender for remote content based on the unauthenticated `From` address | Low (3.1) | SAST + DAST | High |

**Checks passed, no finding:**
- D1: "Mark all as read" sends `SELECT` and a single `STORE 1:* +FLAGS.SILENT (\Seen)`.
- D2: folder name with CR/LF (`INBOX\r\nA9 DELETE INBOX…`) rejected by `imap_safe` before any byte reaches the server.
- D3: empty folder: `SELECT` only, no `STORE`.
- D4: folder name with quotes and parentheses: escaped by the `imap` crate, no command injected.
- U31: tampered colors in `localStorage` (`red;background:url(https://attacker.test/…)`, `#12345g`): discarded, 0 external requests, valid colors applied.
- U32: hostile error text (`<img onerror=…> {0} {1}`) shown as plain text in the notice, no element created, no script run.
- U33: an email address inside an error is replaced by `<email>` in the diagnostics.
- U34: tampered trusted-sender list (objects, numbers, markup): only strings kept, rendered as text.
- U35: tampered animation preference: falls back to `full`/`reduced`.
- U36: placeholders inside translated arguments (`{1}{0}` as folder name) are not expanded again.
- Updater: signature checked against the embedded public key, https endpoint, no updater permission for the webview (`capabilities/default.json` still only `core:default`, `core:window:allow-set-title`), installs handled in Rust.
- `initialization_script` injects only the fixed string `"it"`/`"en"`.
- gitleaks: 0; trufflehog: 1 unverified match on a fake test credential (`123-abc…`, `GOCSPX-x` in `oauth.rs` tests); npm audit: 0.

## 4. Detailed findings

### AUD-020 — Updater signing key exposed to all build-time third-party code — High (CVSS 7.6 `AV:N/AC:H/PR:H/UI:R/S:C/C:H/I:H/A:H`)
- **Detected by**: SAST (`scripts/build-linux.sh:21,28`) · IAST (build-time probe with a dummy key)
- **Location**: `scripts/build-linux.sh`:
  ```bash
  -v "$key:/run/signing.key:ro" \
  ...
  export TAURI_SIGNING_PRIVATE_KEY="$(cat /run/signing.key)" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
  rm -rf /target/release/bundle
  npm ci --no-audit --no-fund
  npm run tauri build
  ```
- **Description**: the private key that signs updates is exported (and mounted as a file) **before** installing and compiling dependencies. Everything that runs afterwards inherits it: npm lifecycle scripts, the Vite/Svelte toolchain, and every Rust build script and proc-macro of the dependency graph. The container has network access, and the Cargo registry and target directories are persistent volumes reused across releases. The key has no password. Tauri's updater trusts any package signed with this key, so whoever obtains it can push an update that every installed copy downloads, verifies and installs (on `.deb`/`.rpm` after the administrator password prompt, on AppImage silently).
- **Evidence / PoC** (stand-in build script and Node, real build image, same environment as the script, **dummy** key):
  ```
  [probe 0.1.0] cargo:warning=PROBE key_env_len=58 key_file_readable=true network=true
  NODE key_env_len=58
  ```
  Dependency graph: 594 crates, of which up to **116 with build scripts and 48 proc-macros** (all platforms); 87 npm packages. In addition `packaging/linux/Dockerfile` uses an unpinned `ubuntu:22.04` tag, installs Rust with `curl … | sh` and Node from a tarball without checksum verification.
- **Impact**: a single compromised dependency release (or a compromised download during the image build) can exfiltrate the key, poison the persistent caches, and enable remote code execution on every installation through the update channel. Preconditions are high (compromise of a dependency and a release build), hence AC:H/PR:H/UI:R.
- **Remediation**:
  1. Build without the key: `npm ci --ignore-scripts`, then `tauri build` with `bundle.createUpdaterArtifacts` disabled or with the key unset, in the networked container.
  2. Sign in a **separate step without network and without dependencies**: `tauri signer sign` (or minisign) on the finished AppImage/deb/rpm in a container started with `--network none` that receives only the key and the packages, then generate `latest.json`.
  3. Protect the key with a password (entered only in the signing step) and keep a backup offline.
  4. Pin the build image by digest, verify the Node tarball and rustup with checksums, and do not reuse the `target` volume across releases.
- **References**: CWE-522, CWE-829, CWE-494; SLSA Build L2/L3; OWASP A08:2021 (Software and Data Integrity Failures)

### AUD-021 — Trusted sender based on the unauthenticated `From` address — Low (CVSS 3.1 `AV:N/AC:H/PR:N/UI:R/S:U/C:L/I:N/A:N`)
- **Detected by**: SAST (`src/lib/components/MailBody.svelte`: `allowRemote = app.trustsSender(sender)`, `sender = m.from?.address`) · DAST (U30)
- **Location**: `src/lib/state.svelte.ts` (`trustsSender`), `src/lib/components/MailBody.svelte`, `src/lib/components/Reader.svelte`
- **Description**: "Always from this sender" stores the sender's address, and later messages whose `From` header has that address load remote content without asking. The `From` header is chosen by whoever sends the message: anyone who guesses a trusted address (a bank, a newsletter, a colleague) can send a message that loads their remote resources as soon as it is opened.
- **Evidence / PoC** (WebKit, real CSP, `remoteSenders = ["alerts@bank.example"]`):
  ```
  RESULT U30-trusted-sender-spoof FAIL untrusted_requests=0 spoofed_from_requests=1 (From header not authenticated)
  ```
  The message from an untrusted address made no request; the forged one with the trusted `From` requested `https://tracker.attacker.test/p.gif?uid=1`.
- **Impact**: the sender learns that and when the message was opened and the user's IP address (the protection that remote-content blocking provides). No code execution: the iframe still runs without scripts.
- **Remediation**: honor the trust only when the receiving provider authenticated the message: read the `Authentication-Results` header added by the user's own server (Gmail, iCloud, Fastmail…) and require `dmarc=pass` (or `dkim=pass` with a `header.d` aligned to the `From` domain), considering only the topmost header added by the provider's `authserv-id`. Otherwise keep the banner and explain why the content was not loaded automatically.
- **References**: CWE-290, CWE-359; RFC 8601 (Authentication-Results), RFC 7489 (DMARC)

## 5. Dependencies (SCA)

| Ecosystem | Package | Version | Advisory | Note |
|---|---|---|---|---|
| crates | tauri-plugin-updater | 2.14.1 (new since `c1ebabc`) | — | Signature verification with minisign keys |
| crates | regex-lite | 0.1.9 (new, dev-only) | — | Used by the translation tests only |
| crates | glib, proc-macro-error, chrono, zbus_names, zvariant, zvariant_derive | unchanged | RUSTSEC-2024-0429 (GHSA-wrw7-89jp-8q8g), -2024-0370, -2026-0543, -2026-0371, -2026-0370, -2026-0372 | Same 6 transitive advisories as the previous reports (AUD-011) |
| npm | — | — | 0 vulnerabilities | `npm audit` and osv-scanner; the only package with an install script is `fsevents` (macOS only, not installed on Linux) |

## 6. Secret scanning (code + history)

- `gitleaks git` and `gitleaks dir` on the clone: **0 results** (2 commits).
- trufflehog: 1 **unverified** `GCPApplicationDefaultCredentials` match in `src-tauri/src/oauth.rs` test code (`client_id` `123-abc.apps.googleusercontent.com`, `client_secret` `GOCSPX-x`): a fake fixture, not a credential.
- `tauri.conf.json` holds only the updater **public** key, as expected.

## 7. Limitations

- **Tauri runtime not driven**: UI tested in WebKit with the real CSP and simulated IPC, as in the previous reports.
- **Updater**: verified by review (signature check, endpoint, permissions); not attacked with a hostile update server or a malformed `latest.json`.
- **AUD-020** is demonstrated with a stand-in build script and a dummy key; no real dependency was modified and the real key was never used.
- **Mark all as read** was tested against a recording server, not against Gmail or iCloud.
- Animations (`motion.ts`, CSS) have no security surface beyond the tampering case U35.

## 8. Remediation (after the audit)

| ID | Status | Change |
|----|--------|--------|
| AUD-020 | Fixed in the build scripts; the key password is set by the maintainer with `scripts/protect-signing-key.sh` | `scripts/build-linux.sh` builds in a container without the key (`npm ci --ignore-scripts`, `createUpdaterArtifacts` off, `cargo --locked`, no persistent caches), then signs in a second container with `--network none`, read-only, no capabilities, only the packages, the key and the Tauri CLI pinned in the image. `scripts/verify-signatures.mjs` checks every signature against the public key in `tauri.conf.json`, in `build-linux.sh` and again in `publish-release.sh`. The Dockerfile pins Ubuntu by digest, checks Node and rustup by SHA-256, pins the Rust toolchain and installs the Tauri CLI from tarballs checked against the `package-lock.json` integrity. |
| AUD-021 | Fixed | The backend computes `senderVerified` from the topmost `Authentication-Results` (the provider's): `dmarc=pass` for the `From` domain or `dkim=pass` aligned with it; iCloud writes one header per check, so there the first verdict of each check counts; for iCloud Hide My Email (`From` rewritten to an `@icloud.com` alias) iCloud's DMARC verdict for the original sender in `X-ICLOUD-HME` counts. Messages with more than one `From` are never verified. Remote content loads by itself only for a trusted **and** verified sender; otherwise the banner explains why. |

Verification: unit tests for the verdict parser (forged headers below the provider's, failures, unaligned signatures, comments, iCloud layout, Hide My Email, duplicated `From`); on the local cache of real Google and iCloud accounts (read-only, counts only) almost every message with a provider verdict was verified, and none without one. Signing chain tested with a dummy key: signatures made offline pass the checker, a modified package and a package signed with another key are rejected, the password change keeps the public key. Residual limit of AUD-021: a provider that adds no `Authentication-Results` at all leaves a forged one on top.

## Appendix — tools, versions, commands run

| Tool | Version | Use |
|---|---|---|
| semgrep | 1.186.0 (container `semgrep/semgrep`) | `semgrep scan --config p/rust --config p/typescript --config p/javascript --config p/secrets --config p/owasp-top-ten --config p/xss --metrics=off --json /src` |
| gitleaks | 8.30.1 | `gitleaks git /repo` · `gitleaks dir /repo` |
| trufflehog | 3.100.1 | `trufflehog git file:///repo --no-update --json` |
| osv-scanner | 2.7.1 | `osv-scanner scan source -L src-tauri/Cargo.lock -L package-lock.json` |
| npm audit | npm 10.9.9 (node:22-alpine) | `npm audit --package-lock-only --json` |
| rustc / node | 1.100.1 / 22.12.0 (project build image) | harness `sec_test.rs` (D1–D4, only in the audit copy), build-time probe, `cargo metadata` |
| evil-imap | Python 3.13 (`python -I`), TLS with a throwaway CA | recording IMAP server on `--internal` network |
| Playwright / WebKit | 1.58.0 | U30–U36, `--network none`, CSP from `tauri.conf.json` injected |

Isolation:
- repository cloned anonymously into a new empty directory (`/tmp/audit-13d1837/src`); build and execution only in containers;
- DAST backend on `docker network create --internal`, UI with `--network none`;
- certificates, passwords and the signing key used by the tests were throwaway values generated for the audit; the real updater key was never read.

### Machine-readable findings

```json
{
  "target": "yatagarasu",
  "commit": "13d1837989c15d1fbb6adf02243299abec22852e",
  "date": "2026-12-04",
  "findings": [
    {"id": "AUD-020", "severity": "High", "cvss": 7.6, "vector": "AV:N/AC:H/PR:H/UI:R/S:C/C:H/I:H/A:H", "cwe": ["CWE-522", "CWE-829", "CWE-494"], "detected_by": ["SAST", "IAST"], "confidence": "high", "locations": ["scripts/build-linux.sh:21", "scripts/build-linux.sh:28", "packaging/linux/Dockerfile"], "fix": "build without the key and --ignore-scripts; sign in a separate offline step; password-protected key; pinned and verified build inputs", "status": "open"},
    {"id": "AUD-021", "severity": "Low", "cvss": 3.1, "vector": "AV:N/AC:H/PR:N/UI:R/S:U/C:L/I:N/A:N", "cwe": ["CWE-290", "CWE-359"], "detected_by": ["SAST", "DAST"], "confidence": "high", "locations": ["src/lib/state.svelte.ts::trustsSender", "src/lib/components/MailBody.svelte"], "fix": "honor trust only with dmarc=pass (or aligned dkim=pass) in the provider's Authentication-Results", "status": "open"}
  ],
  "passed_checks": ["D1", "D2", "D3", "D4", "U31", "U32", "U33", "U34", "U35", "U36", "gitleaks", "npm-audit"]
}
```

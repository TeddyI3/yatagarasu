# Performance & Resource Optimization Audit — Yatagarasu

| | |
|---|---|
| **Repository** | `TeddyI3/yatagarasu` |
| **Version / Commit** | `0.2.0` · `61b7ece` (`master`) |
| **Stack** | Tauri `2.12.7` (Rust `edition 2024`, Tokio `1.54`, `rusqlite 0.43`, `imap 3.0.0-alpha.15`, `mail-parser 0.11`, `lettre 0.11`) + Svelte `5.56` / SvelteKit `3.4` / Vite `8.0` |
| **Goal** | Maximize responsiveness and perceived smoothness while minimizing RAM RSS, CPU/wakeups (battery), disk I/O, network traffic and binary size |
| **Date** | 2026-11-30 |

> All items of this audit were implemented in the commit "Performance: IMAP network, SQLite cache, startup and list (audit OPT-01…OPT-21)". Links point to the code as it was at `61b7ece`.

---

## 1. Executive Summary

Yatagarasu starts from a **surprisingly clean and well-designed base**: no superfluous frontend dependency (hand-made SVG icons in [Icon.svelte](src/lib/components/Icon.svelte), zero heavy UI frameworks), Rust release build already configured with `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true` ([Cargo.toml](src-tauri/Cargo.toml)), SQLite cache in WAL mode ([cache.rs](src-tauri/src/cache.rs)) and separate IMAP lanes ([mail.rs](src-tauri/src/mail.rs)).

The line-by-line analysis of the whole codebase (35 source files, ~11,200 lines) found however **21 concrete optimization areas (`OPT-01`–`OPT-21`)**: **6 Critical**, **7 High**, **6 Medium** and **2 Low/Micro**.

The 5 main bottlenecks that today hold back performance and resource usage are:

1. **IMAP network & connections (`OPT-01`, `OPT-02`, `OPT-03`, `OPT-04`)**: `list_folders` runs `N+1` sequential `STATUS` on every refresh and every IDLE event; attachments, searches and threads bypass the SQLite cache; every account opens up to **4 persistent TLS connections** without expiry (`Lane::Prefetch` never closes) with a serial warm-up at startup.
2. **SQLite cache & inline image pipeline (`OPT-09`, `OPT-10`, `OPT-11`)**: a single `Mutex<Connection>` cancels the concurrency benefits of WAL; RFC822 bodies are stored uncompressed up to 1 GB with a `trim()` that does a full table scan `SUM(LENGTH(raw))` blocking the UI; opening emails with inline images does a double MIME parse + Base64 + JSON IPC + byte-by-byte `atob()` in JS (RAM peak **4×–5×**).
3. **Disk I/O & cold start (`OPT-08`, `OPT-18`, `OPT-19`)**: `config::load()` rereads and parses `config.json` from disk on **every single IMAP command**; at startup `get_config()` runs a synchronous `fork+exec` of `bwrap` and sequential D-Bus calls to the keyring **before** showing even a single message from the cache.
4. **CPU / battery at rest and streaming (`OPT-07`, `OPT-14`, `OPT-15`)**: `idle.rs` does polling-sleep at **250 ms** (4 wakeups/s per account), emits an empty `mail://changed` when the 20 minutes of IDLE expire; on Linux `WEBKIT_DISABLE_DMABUF_RENDERER=1` disables GPU compositing for everyone (even outside KDE/Wayland), making `backdrop-filter: blur(20px)`, the `background-position` + `mask-composite` animation in [AiPanel.svelte](src/lib/components/AiPanel.svelte) and the `JSON.stringify` of the whole body on every keystroke/token in [Composer.svelte](src/lib/components/Composer.svelte) very expensive.
5. **DOM & Svelte 5 reactivity (`OPT-13`, `OPT-16`, `OPT-20`)**: non-virtualized message list with deep `$state` Proxies on thousands of objects, an `Intl.DateTimeFormat` allocated for every single row in `shortDate()`, and triage with up to 3,000 entries loaded synchronously from `localStorage` when the module boots.

> [!TIP]
> Applying only **Phase 1 (Quick Wins)** can cut cold start times by **50–70%**, reduce IMAP round trips **5×–20×**, eliminate CPU wakeups at idle (from 4 Hz/account to **0 Hz**) and drastically cut RAM peaks without overturning the architecture.

---

## 2. Bottleneck map (cold start & hot paths)

```mermaid
flowchart TD
    Boot["Tauri window start"] --> MainEnv["main.rs: global WEBKIT_DISABLE_DMABUF_RENDERER=1 (OPT-14)"]
    Boot --> Warmup["Serial Ui + Bg warm-up thread per account (OPT-03)"]
    Boot --> IdleStart["1 thread + 1 IDLE TLS conn per account (OPT-03, OPT-07)"]
    Boot --> InitJS["state.svelte.ts: sync loadTriage() + deep Proxy (OPT-20)"]
    InitJS --> GetCfg["IPC get_config (OPT-08, OPT-18)"]
    GetCfg --> Keyring["Sync D-Bus keyring x N accounts"]
    GetCfg --> Bwrap["fork+exec bwrap ... true (blocks first paint!)"]
    GetCfg --> OAuthFile["2x read oauth-clients.json"]
    OAuthFile --> Waterfall["Waterfall: N x cached_folders -> N x cached_messages (OPT-19)"]
    Waterfall --> SqlLock["Single SQLite mutex + JSON decode->re-encode (OPT-10)"]
    Waterfall --> SyncBg["list_folders (N+1 STATUS) vs sync_page on the same Lane::Background (OPT-01, OPT-19)"]
    SyncBg --> Prefetch["Prefetch 40 mails: 8x config::load + 8x EXAMINE + connection open forever (OPT-03, OPT-04, OPT-08)"]
    Prefetch --> Trim["Every 50 writes: trim() full scan of 1 GB holding the SQLite mutex (OPT-09)"]
```

---

## 3. Findings summary (`OPT-01`–`OPT-21`)

| ID | Area | Title | Impact | Effort | Resources affected |
|---|---|---|---|---|---|
| **OPT-01** | IMAP / Network | `list_folders`: N+1 sequential `STATUS (UNSEEN)` round trips (on IDLE too) | **Critical** | Low-Medium | Latency, Network, Concurrency |
| **OPT-02** | IMAP / Cache | `save_attachment` and `message_attachments` ignore the SQLite cache | **Critical** | Low | Bandwidth, Latency, CPU |
| **OPT-03** | IMAP / Resources | Up to 4 persistent TLS connections per account, no TTL, serial warm-up | **Critical** | Medium | RAM, Sockets, Server limits |
| **OPT-08** | Backend / I/O | `config::load()` rereads from disk on every IMAP command + sync I/O on async workers | **Critical** | Low | Latency, Disk I/O, CPU |
| **OPT-09** | SQLite / Disk | Uncompressed bodies (1 GB), full-scan `trim()` under mutex, space never given back | **Critical** | Medium | Disk, RAM, UI latency |
| **OPT-13** | Frontend / DOM | Non-virtualized `MessageList`, deep `$state` Proxy, `Intl.DateTimeFormat` per row | **Critical** | Medium | CPU, RAM, FPS |
| **OPT-04** | IMAP / Network | Redundant `SELECT`/`EXAMINE`/`CAPABILITY`/`LIST` (`role_path`) on every action | **High** | Low-Medium | Latency, RTT |
| **OPT-05** | IMAP / Cache | `search_messages` and `thread_messages` do not use the SQLite cache / FTS5 | **High** | Medium-High | Latency, Network, Offline |
| **OPT-06** | IMAP / Bandwidth | `SUMMARY_QUERY` downloads whole RFC822 headers (8–25 KB) instead of `HEADER.FIELDS` | **High** | Low | Bandwidth, RAM, parsing CPU |
| **OPT-07** | IDLE / OAuth | 250 ms polling (`4 Hz` CPU wakeups), false `mail://changed` on timeout, OAuth refresh not deduplicated | **High** | Low | Battery, CPU, Network |
| **OPT-10** | SQLite / Concurrency | Single `Mutex<Connection>` cancels WAL, N+1 queries, writes without transactions | **High** | Medium | UI latency, Disk I/O |
| **OPT-11** | IPC / RAM | `get_message` re-parses MIME and passes up to 25 MB of inline images as Base64 JSON + `atob()` | **High** | Medium-High | RAM (5× peak), CPU, Latency |
| **OPT-14** | WebKitGTK / GPU | Global `WEBKIT_DISABLE_DMABUF_RENDERER=1` + `backdrop-filter` and non-composited animations | **High** | Low | CPU, Battery, Smoothness |
| **OPT-15** | AI streaming / UI | No IPC coalescing, `JSON.stringify` on every keystroke/token in `Composer`, unbounded `stderr` | **High** | Low | CPU, RAM, GC, FPS |
| **OPT-12** | Attachments / SMTP | Leak in `AttachState`, 25 MB clone in `resolve()`, wasted `email.formatted()` for Gmail/Outlook | **Medium** | Low | RAM (~120 MB peak), Bandwidth |
| **OPT-16** | Frontend / HTML | `MailBody` does `split/join` × N, double `outerHTML`, false positives on `<a href>`, eager `aiPresets()` | **Medium** | Low | CPU, GC, UX |
| **OPT-17** | Bundle / Assets | `@fontsource-variable/inter` puts every Unicode subset (~350 KB+) in the binary | **Medium** | Low | Binary, RAM, Startup |
| **OPT-18** | Rust / System | Synchronous `bwrap` in `get_config()`, `xdg-open` zombie processes, D-Bus per notification, glibc arenas | **Medium** | Low-Medium | Startup, RAM RSS, OS |
| **OPT-19** | Startup architecture | IPC waterfall in `init()` + 10 min timer active even with the window hidden/IDLE healthy | **Medium** | Medium | Cold start, Battery |
| **OPT-20** | Frontend / Storage | `triage` (3,000 entries) in `localStorage` synchronously at boot + deep Proxy + orphaned data | **Medium** | Medium | Startup, RAM, Cleanup |
| **OPT-21** | Micro-optimizations | String allocations/uncompressed UID sets in Rust, modern Vite target, build profile | **Low** | Low | CPU, Binary, Bandwidth |

---

## 4. Detailed audit

### 4.1 Network, IMAP, IDLE & OAuth2

#### `OPT-01` — `list_folders`: N+1 sequential `STATUS (UNSEEN)` round trips `[Critical]`
- **Where**: [mail.rs](src-tauri/src/mail.rs), [state.svelte.ts](src/lib/state.svelte.ts)
- **Problem**: after `LIST "" "*"`, `list_folders()` iterates over **every single folder** calling `s.status(&f.path, "(UNSEEN)")` in sequence. With 40–100 folders/labels (common on Gmail/Exchange), it generates 40–100 serial RTTs (**2–10 seconds**), keeping `Lane::Background` busy. In addition `onServerChange()` ([state.svelte.ts](src/lib/state.svelte.ts)) calls `refreshFolders(account)` on every IMAP IDLE wake-up (even though `IDLE` watches **only `INBOX`**), delaying the update of the message list.
- **Optimization**:
  1. **Use `LIST-STATUS` (RFC 5819)** when present in the server's `CAPABILITY` (supported by Gmail, Dovecot, Fastmail, Cyrus, iCloud, Outlook): a single `LIST "" "*" RETURN (STATUS (UNSEEN))` command (through `run_command_and_read_response`, already used in [mail.rs](src-tauri/src/mail.rs)) cuts the RTTs from **N+1 to 1**.
  2. **Smart fallback** on servers without `LIST-STATUS`: run `STATUS` immediately only for folders with a role (`inbox`, `drafts`, `junk`) and for the current view; update secondary folders later or skip `all`/`sent`/`trash`.
  3. **On an IDLE event (`mail://changed`)**: do not call `list_folders` on the whole tree! Update only `INBOX` (`STATUS "INBOX" (UNSEEN)` or the count derived from `sync_page`), leaving the full folder refresh to a manual request or every 30–60 minutes.

#### `OPT-02` — `save_attachment` and `message_attachments` bypass the SQLite cache `[Critical]`
- **Where**: [lib.rs](src-tauri/src/lib.rs), [mail.rs](src-tauri/src/mail.rs)
- **Problem**: when the user reads an email (whose `raw` was just saved in SQLite) and saves 3 attachments of 10 MB or clicks *Forward* / *Edit draft*, both `save_attachment` and `attachment_parts` call `fetch_raw(s, folder, uid)`, downloading **the whole RFC822 email from the server again every single time** (30 MB+ wasted instead of 0 bytes of network).
- **Optimization**:
  1. Extract the attachment parsing logic from `&[u8]` (as already done for `parse_full`!).
  2. In `save_attachment` and `message_attachments`, check **`mail_cache(&app).body(&account, &folder, uid)` first**; download from IMAP only on a cache miss (and save into the cache if below the maximum size).
  3. *(Evolution)* For huge emails not in the cache (> 4 MB), use `BODYSTRUCTURE` + `BODY.PEEK[<section>]` to download only the single MIME part requested.

#### `OPT-03` — Explosion of persistent TLS connections (up to 4/account), no TTL and serial warm-up `[Critical]`
- **Where**: [lib.rs](src-tauri/src/lib.rs), [mail.rs](src-tauri/src/mail.rs), [idle.rs](src-tauri/src/idle.rs)
- **Problem**:
  - Every account can keep **4 simultaneous TLS/IMAP connections**: `Lane::Ui`, `Lane::Background`, `Lane::Prefetch`, `idle-{id}`. With 3 accounts = **12 open TLS sockets**, which exceed or approach the `MAXCONNECTIONS` limits of Dovecot (often 5–10 per IP) and Gmail (15 in total across all devices), multiplying the RAM of OpenSSL sessions and TCP buffers.
  - `Lane::Prefetch` is opened by `schedule_prefetch` and **never closed** for the rest of the app's session, even if it is not used for hours.
  - The warm-up in [lib.rs](src-tauri/src/lib.rs) opens `Ui` and `Background` **in series** on every account: at startup it holds the `Lane::Background` mutex just as `refreshAll()` asks for `list_folders`, and opens `Lane::Ui` even when all recent emails are already in the local cache.
- **Optimization**:
  1. **Close `Lane::Prefetch` immediately** (with `logout()` / removing the slot) at the end of the batch in `schedule_prefetch`, or make it share `Background` at low priority, yielding the lock between chunks only when no operations are queued.
  2. **Introduce an idle TTL (e.g. 5 minutes)** on the `Ui` and `Background` connections: a single lightweight task (or a check on a single timer, not 1 thread per account) closes idle sessions, freeing sockets, TLS memory and server slots.
  3. **Open `Lane::Ui` on demand (lazily)** if the local cache is already populated; parallelize the `Background` warm-up across accounts only where it is really needed.
  4. **Set `SO_KEEPALIVE`** on the TCP sockets (or through `socket2`) to detect dead connections earlier without waiting for the 8 s `PROBE_TIMEOUT` ([mail.rs](src-tauri/src/mail.rs)).

#### `OPT-04` — Redundant `SELECT`/`EXAMINE`/`CAPABILITY`/`LIST` commands on every operation `[High]`
- **Where**: [mail.rs](src-tauri/src/mail.rs)
- **Problem**:
  - `role_path()` runs a full `LIST "" "*"` over the network on every `gmail_thread` (every click on an email!), `thread`, `save_draft` (every 45 s!) and `append_sent`.
  - `gmail_thread()` calls `s.capabilities()` on every click on an email.
  - `set_flag`, `move_message`, `delete_uid`, `fetch_raw` run `s.select(folder)` even when the folder is already selected on the same `Conn` session.
  - `schedule_prefetch` ([lib.rs](src-tauri/src/lib.rs)) enters and leaves `with_lane` for every chunk of 5 UIDs → runs **8× `EXAMINE`** for 40 emails!
- **Optimization**:
  1. Enrich `Conn` in [mail.rs](src-tauri/src/mail.rs) with:
     ```rust
     struct Conn {
         session: Session,
         tcp: TcpStream,
         last_used: Instant,
         caps: CapabilitiesCache, // has_list_status, has_condstore, has_xgm_ext, has_move, has_uidplus
         selected: Option<(String, bool /* read_only */)>,
     }
     ```
     This way `ensure_selected(folder, rw)` saves **1 RTT on every consecutive flag/delete/move/open** in the same folder, and `CAPABILITY` is read **only once** at login.
  2. **Resolve `role_path()` from the SQLite `folder_list` cache** (falling back to `LIST` only if the cache is empty) → saves 1 `LIST` on every click on an email and every draft autosave.
  3. Run `EXAMINE` **only once** for the whole `schedule_prefetch` loop instead of once every 5 UIDs.
  4. **`CONDSTORE` support (RFC 7162)** in `sync_page`: by saving `highestmodseq` in the `mailbox` table, later syncs ask only for `FETCH 1:* (UID FLAGS) (CHANGEDSINCE <modseq>)` instead of downloading the flags of all 60 messages on every page.

#### `OPT-05` — Search (`search_messages`) and conversations (`thread_messages`) do not use the local cache `[High]`
- **Where**: [mail.rs](src-tauri/src/mail.rs), [state.svelte.ts](src/lib/state.svelte.ts)
- **Problem**:
  - **Search**: every search query blocks `Lane::Ui`, sends `UID SEARCH TEXT` to the server and then downloads up to 100 headers+previews with `fetch_summaries`, ignoring that almost all of them are already in SQLite.
  - **Conversations**: `loadThread()` ([state.svelte.ts](src/lib/state.svelte.ts)) is called **for every opened email**, even for newsletters or isolated messages without `inReplyTo` or `references` (because it always includes `msg.messageId`). On non-Gmail servers it launches a `UID SEARCH` with nested `OR`s on `HEADER` over two folders (notoriously slow), and then downloads again up to 100 summaries already in the cache!
- **Optimization**:
  1. **Instant local search with SQLite FTS5** (already compiled in the bundled `libsqlite3-sys`): index `subject`, `from_name`, `from_addr`, `to_addrs`, `preview` (and optionally the text extracted from downloaded bodies) in a `summary_fts` virtual table → results in **< 2 ms** with 0 bytes of network, with an explicit *"Search the server too"* button for mail not in the cache.
  2. Even when searching on the server (`search` and `thread`), filter the returned `uids` through `cache.summaries()` and call `fetch_summaries()` **only for the missing UIDs** (then saving the results in the cache!).
  3. **Local threading**: store `message_id`, `in_reply_to`, `thread_id` (`X-GM-THRID` on Gmail or a root id computed from `References`) in indexed columns of `summary` to show the thread **instantly from SQLite** without blocking on the network on every click.

#### `OPT-06` — `SUMMARY_QUERY` downloads whole RFC822 headers instead of `HEADER.FIELDS` `[High]`
- **Where**: [mail.rs](src-tauri/src/mail.rs), [idle.rs](src-tauri/src/idle.rs)
- **Problem**: `BODY.PEEK[HEADER]` downloads **every** header (`Received`, `DKIM-Signature`, `ARC-Seal`, `Authentication-Results`, `X-MS-Exchange-*` chains), which today commonly weigh **8–25 KB per email** (0.5–1.5 MB per page of 60 emails). Yet `summarize()` reads only 6 headers (`From`, `To`, `Subject`, `Date`, `Message-ID`, `Content-Type`) and `notify_new()` in [idle.rs](src-tauri/src/idle.rs) only 2 (`From`, `Subject`).
- **Optimization**:
  - Replace `BODY.PEEK[HEADER]` with:
    ```text
    BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES CONTENT-TYPE)]
    ```
    and in `idle.rs` with `BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]`.
  - **Impact**: a **~90–95%** reduction of header bandwidth and of CPU time spent in `mail-parser` during the initial sync. (Also add `BODYSTRUCTURE` for an exact `has_attachments` flag instead of the `multipart/mixed` heuristic, and `X-GM-THRID` if the server has `X-GM-EXT-1`.)

#### `OPT-07` — `idle.rs` & `oauth.rs`: 250 ms busy-sleep, false `mail://changed`, `TlsConnector`/`ureq::Agent` recreated, OAuth thundering herd `[High]`
- **Where**: [idle.rs](src-tauri/src/idle.rs), [oauth.rs](src-tauri/src/oauth.rs), [mail.rs](src-tauri/src/mail.rs)
- **Problems**:
  1. **Continuous CPU wakeups (`4 Hz` / account)**: `idle::sleep()` does `std::thread::sleep(250ms)` in a loop for the whole `POLL_EVERY` (120 s) and for the whole offline backoff (up to 300 s). On laptops it keeps the CPU out of deep C-states. Same pattern at `100ms` in [oauth.rs](src-tauri/src/oauth.rs).
  2. **False `mail://changed` event when IDLE expires**: in [idle.rs](src-tauri/src/idle.rs), `on_change()` is called **unconditionally** even when `IDLE` simply exits because of the 20-minute timeout (or after `NOOP` in polling) without any new email or change! Every 20 min per account it triggers a full, empty `refreshFolders` + `listMessages` + `schedule_prefetch` cycle.
  3. **Double `UID SEARCH` in `idle.rs:156-167`**: it runs `UID SEARCH UID {next}:*` and then a second `UID SEARCH UID {next}:* UNSEEN` instead of a single `UID FETCH {next}:* (UID FLAGS BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])`.
  4. **Thundering herd on the OAuth2 refresh**: in [oauth.rs](src-tauri/src/oauth.rs), at startup 3–4 threads (`idle`, `warm-up Ui`, `warm-up Bg`, `list_folders`) find the cache empty and fire **3–4 simultaneous HTTPS `POST /token`** for the same account (also risking errors with providers that rotate the refresh token!).
  5. **`TlsConnector::new()` ([mail.rs](src-tauri/src/mail.rs)) and `ureq::Agent` ([oauth.rs](src-tauri/src/oauth.rs))** are instantiated from scratch on every call, reloading the system CA certificates from the filesystem each time.
- **Optimization**:
  1. Replace `sleep()` in `idle.rs` with `Condvar::wait_timeout` (and `stop_watch` calls `cvar.notify_all()`) → **0 wakeups/s** during sleep/backoff and a stop in **< 1 ms**. In `oauth.rs`, use `tokio::net::TcpListener` with `tokio::select!` on the cancellation token.
  2. In `idle.rs`, compare `exists`/`unseen`/the IDLE response (`wait_while` receives the `UnsolicitedResponse` events!) and call `on_change()` **only if a change actually arrived** (`Exists`, `Expunge`, `Fetch` or a new UID).
  3. Merge the two `UID SEARCH` + `notify_new` into a single `UID FETCH` when `exists` grew.
  4. Protect the refresh in `oauth::access_token()` with a per-account `Mutex` (*double-checked locking* / singleflight pattern) + `OnceLock<ureq::Agent>` in `oauth.rs` + `OnceLock<TlsConnector>` in `mail.rs`.

---

### 4.2 Configuration, keyring & synchronous I/O

#### `OPT-08` — `config::load()` rereads from disk on every operation + synchronous I/O on async Tokio workers `[Critical]`
- **Where**: [config.rs](src-tauri/src/config.rs), [mail.rs](src-tauri/src/mail.rs), [idle.rs](src-tauri/src/idle.rs), [lib.rs](src-tauri/src/lib.rs), [oauth.rs](src-tauri/src/oauth.rs)
- **Problem**:
  - `config::load()` opens `config.json`, reads all of it, runs `serde_json::from_str`, allocates a `HashSet` to deduplicate the ids and checks `upgrade_legacy`. It is called **inside `ImapState::with_lane()`** ([mail.rs](src-tauri/src/mail.rs)), that is **on every single IMAP command** (8 times during a single `schedule_prefetch`!), on every IDLE notification and on every `ai_run`.
  - The `async` commands `save_preferences`, `save_ai_settings`, `ai_run`, `ai_test` ([lib.rs](src-tauri/src/lib.rs)) call `config::load()` and `config::save()` (which runs `f.sync_all()`, that is `fsync`!) **directly on Tokio's async threads** without `spawn_blocking`.
  - In `get_config()` ([lib.rs](src-tauri/src/lib.rs)), `config::secret_for(&a)` makes **sequential** synchronous D-Bus calls to the keyring for every account, and `oauth::app_client()` reads `oauth-clients.json` from disk **twice in a row**.
- **Optimization**:
  1. Manage `AppConfig` as in-memory Tauri state (`RwLock<Arc<AppConfig>>`), loaded only once at boot and updated atomically only inside `config::save()` (always in `spawn_blocking`).
  2. Cache `AppClients` (`oauth-clients.json`) in memory too, invalidating it only in `import_google_client` / `set_microsoft_client`.
  3. For `has_secret`: parallelize the keyring check at startup (or cache the `HashMap<String, bool>` map, invalidated only by `save_account`/`delete_account`, and do not retry the v0.1 legacy key after the first negative check).

---

### 4.3 Local SQLite cache & message/attachment pipeline

#### `OPT-09` — Uncompressed RFC822 bodies, blocking full-scan `trim()` and disk space never reclaimed `[Critical]`
- **Where**: [cache.rs](src-tauri/src/cache.rs)
- **Problem**:
  1. **No body compression**: RFC822 messages are stored raw up to `1 GB`. HTML, text and base64 MIME are highly redundant: compressing them reduces disk space and read/write I/O **3×–5×** (and `flate2` is **already** in the binary through Tauri's `png` dependency; alternatively `zstd` level 3 gives better ratios at > 300 MB/s decompression!).
  2. **`trim()` is an $O(N)$ full scan under a global mutex**: every 50 writes, `SELECT COALESCE(SUM(LENGTH(raw)), 0) FROM body` scans the whole table (a `size INTEGER` column is missing and there is no index on `fetched` → `ORDER BY fetched ASC` builds a temporary B-tree), then runs `DELETE` **one by one without a transaction** while holding `self.db.lock()`, freezing any UI click!
  3. **Space never given back to the filesystem**: without `PRAGMA auto_vacuum = INCREMENTAL` + `PRAGMA incremental_vacuum(64)`, neither `trim()` nor `purge_account()` ever reduce the physical size of `mail.db`.
  4. **FIFO eviction, not LRU**: `fetched` is never updated on read, so frequently read emails may be evicted.
- **Optimization**:
  - Add transparent compression (e.g. a 1-byte header `0x00` raw / `0x01` deflate/zstd, skipping compression if the result does not save at least 10%).
  - Update the `body` schema:
    ```sql
    PRAGMA auto_vacuum = INCREMENTAL;
    CREATE TABLE IF NOT EXISTS body (
        account  TEXT NOT NULL,
        path     TEXT NOT NULL,
        uid      INTEGER NOT NULL,
        raw      BLOB NOT NULL,
        size     INTEGER NOT NULL,
        accessed INTEGER NOT NULL,
        PRIMARY KEY (account, path, uid)
    );
    CREATE INDEX IF NOT EXISTS body_by_accessed ON body (accessed ASC);
    ```
  - Keep the total bytes in memory (`AtomicI64`, initialized once at startup from `SELECT COALESCE(SUM(size), 0) FROM body`): `put_body` checks the limit in **$O(1)$ without any query**!
  - Run `trim()` in **a single transaction** with batched `DELETE` + `PRAGMA incremental_vacuum(100)`.
  - Update `accessed` in `body()` only if `now() - accessed > 3600` (true LRU without write amplification).

#### `OPT-10` — Single `Mutex<Connection>` cancels WAL, N+1 queries, non-transactional writes on async Tokio `[High]`
- **Where**: [cache.rs](src-tauri/src/cache.rs), [lib.rs](src-tauri/src/lib.rs)
- **Problem**:
  1. WAL allows concurrent readers with 1 writer, but `Cache` uses **a single `Connection` behind a `Mutex`**: when `prefetch` writes 4 MB or runs `trim()`, every UI read (`cached_messages`, `get_message`) stays blocked!
  2. Essential PRAGMAs are missing: `PRAGMA busy_timeout = 5000`, `PRAGMA temp_store = MEMORY`, `PRAGMA cache_size = -16000` (16 MB) and `PRAGMA optimize` on close.
  3. **N+1 queries**: `summaries()` and `missing_bodies()` run 60 single queries in a loop instead of 1 `WHERE uid IN (...)` query.
  4. **Writes without transactions**: `remove_missing()` runs `2×N` autocommit `DELETE`s (500 deleted emails = 1,000 WAL commits!); likewise for `remove()`, `purge_account()`, `sync_mailbox()` and the `prefetch` loop ([mail.rs](src-tauri/src/mail.rs)).
  5. **Flags buried in the JSON**: `set_flag()` reads the whole JSON, deserializes it, changes 1 bool, serializes it again and runs `INSERT OR REPLACE` (also updating the `summary_by_date` index!). And `get_message` ([lib.rs](src-tauri/src/lib.rs)) takes the mutex twice and parses the whole JSON just to read 3 flags.
  6. **Blocking SQLite calls on async Tokio threads**: several commands in [lib.rs](src-tauri/src/lib.rs) call `mail_cache(&app)` outside `spawn_blocking`.
- **Optimization**:
  1. **Split into 1 `writer: Mutex<Connection>` + 1 `reader: Mutex<Connection>`** (opened `SQLITE_OPEN_READ_ONLY` with `PRAGMA query_only = ON`) → UI reads are **never blocked again** by prefetch or background sync!
  2. Wrap **every** multi-row mutation (`remove_missing`, `remove`, `purge_account`, `sync_mailbox`, `put_bodies`, `trim`) in explicit `BEGIN IMMEDIATE ... COMMIT` transactions and replace the N+1 loops with batched `IN (?3, ?4, ...)` queries.
  3. Promote `seen`, `flagged`, `answered`, `draft`, `size`, `message_id`, `thread_id` to **native SQLite columns** (so `set_flag` is `UPDATE summary SET seen = ? WHERE ...` without touching the JSON or the date index, and `get_message` reads body + 3 flags in **1 single JOIN query**).
  4. Move every remaining `mail_cache()` call in `lib.rs` inside `blocking(...)`.

#### `OPT-11` — `get_message` + inline image pipeline: 5× RAM peak, double Base64 and `atob()` on the main thread `[High]`
- **Where**: [lib.rs](src-tauri/src/lib.rs), [mail.rs](src-tauri/src/mail.rs), [MailBody.svelte](src/lib/components/MailBody.svelte)
- **Problem**: to open an email with 10 MB of inline images (even if already cached!):
  1. SQLite reads ~13 MB of RFC822 → `mail_parser` parses and decodes base64 (10 MB) → [mail.rs](src-tauri/src/mail.rs) **re-encodes everything as Base64** (13.3 MB) → Tauri serializes it into a huge JSON string → JS parses the JSON → [MailBody.svelte](src/lib/components/MailBody.svelte) runs `atob()` + a byte-by-byte JS `charCodeAt` loop into a `Uint8Array` + `new Blob([bytes])`, blocking the main thread!
  2. RAM peak: **~55–70 MB** for an email with 10 MB of images.
  3. Going back and forth between 2 emails with `j`/`k` repeats the whole cycle every time.
  4. In [mail.rs](src-tauri/src/mail.rs), `h.contains(&format!("cid:{cid}"))` reallocates a `String` and scans the whole HTML linearly for every single attachment.
- **Optimization**:
  1. **Eliminate Base64 & JSON for inline binaries**: in Tauri 2, return only the metadata `inline: [{ cid, mime, token }]` in the `get_message` JSON, and serve the raw image bytes through **binary IPC (`tauri::ipc::Response::new(bytes)`)** or an **asynchronous custom URI scheme** (`register_asynchronous_uri_scheme_protocol` with a one-time token bound to the message). On the JS side, `invoke<ArrayBuffer>(...)` directly creates `new Blob([buf], { type })` → **zero Base64, zero `atob()`, zero `charCodeAt` loop, RAM peak reduced 4×–5×**.
  2. **In-memory LRU cache of 8–16 parsed `FullMessage`s** (cap e.g. 15 MB, without duplicating raw) on the Rust side: navigating back and forth with `j`/`k` drops to **< 1 ms**.
  3. Extract the `cid:` references in the HTML in a single pass into a `HashSet<&str>` before the loop over the attachments.

#### `OPT-12` — Outgoing attachments and SMTP: memory leak in `AttachState`, 25 MB clone and double MIME formatting `[Medium]`
- **Where**: [attachments.rs](src-tauri/src/attachments.rs), [smtp.rs](src-tauri/src/smtp.rs), [lib.rs](src-tauri/src/lib.rs), [Composer.svelte](src/lib/components/Composer.svelte)
- **Problem**:
  1. **`email.formatted()` wasted for Gmail/Outlook/iCloud**: [smtp.rs](src-tauri/src/smtp.rs) formats and re-encodes the whole message (up to ~33 MB with 25 MB of attachments) after it was already sent, and [lib.rs](src-tauri/src/lib.rs) **discards it immediately** when `server_saves_sent(&account)` is `true`!
  2. **25 MB clone under mutex**: `AttachState::resolve()` clones every `Item` (including `Source::Bytes(Vec<u8>)` up to 25 MB) while holding the mutex. In addition the tokens created by *Forward* / *Edit draft* or drag and drop never expire or get cleaned up if the composer is replaced or closed abnormally (a leak of up to 25 MB per draft!).
  3. **Autosave on `Lane::Ui` every 45 s**: `save_draft()` uses `imap(&app).with(...)` (`Lane::Ui`!), blocking the user's clicks while uploading up to 25 MB of attachments every 45 s for every tiny change to the text!
- **Optimization**:
  1. Pass `need_raw: bool` to `smtp::send()` (avoiding `email.formatted()` when `server_saves_sent` is `true` → **-33 MB RAM and -50% CPU** when sending!).
  2. Change `Source::Bytes(Vec<u8>)` to `Source::Bytes(Arc<[u8]>)` (or `Arc<Vec<u8>>`) to clone only a pointer in `resolve()`, and add `AttachState::clear_all()` when a new composer is closed/initialized (at most one composer is open).
  3. Move `save_draft()` to `Lane::Background` and adapt the autosave interval if the draft contains heavy attachments (e.g. > 2 MB → autosave every 180 s or a local draft until it is saved/closed).

---

### 4.4 Svelte 5 frontend, DOM & WebKitGTK rendering (Linux/Wayland)

#### `OPT-13` — Non-virtualized `MessageList`, deep `$state` Proxy and `Intl.DateTimeFormat` per row `[Critical]`
- **Where**: [MessageList.svelte](src/lib/components/MessageList.svelte), [state.svelte.ts](src/lib/state.svelte.ts), [format.ts](src/lib/format.ts)
- **Problem**:
  1. **Unbounded DOM**: infinite scroll accumulates hundreds/thousands of `<button class="item">` (~12 nodes + SVG each → 10,000+ DOM nodes) without virtualization or `content-visibility: auto`.
  2. **Deep `$state` Proxy on all bulk data**: `messages`, `folders`, `message`, `thread` in [state.svelte.ts](src/lib/state.svelte.ts) create thousands of nested Svelte 5 `Proxy` objects (for every `MessageSummary` + `from` + `to[]` + `Contact`).
  3. **`Intl.DateTimeFormat` allocated on every row**: `shortDate()` ([format.ts](src/lib/format.ts)) calls `toLocaleTimeString`/`toLocaleDateString` with an options object on every render of every row. In JavaScriptCore (WebKitGTK), this is **20×–50× slower** than reusing static `Intl.DateTimeFormat` instances.
  4. **Non-memoized getters & $O(N)$ scans**: `visibleMessages`, `unreadInbox`, `selectedSummary` ([state.svelte.ts](src/lib/state.svelte.ts)) are plain JS getters, not `$derived`; `accountLabel(m.account)` does a `.find()` for every row; `msgKey(m)` is computed twice per row; `onScroll` ([MessageList.svelte](src/lib/components/MessageList.svelte)) reads `scrollTop`/`clientHeight`/`scrollHeight` on every scroll tick.
- **Optimization**:
  1. **List virtualization** (~40 lines of plain Svelte, zero external dependencies, keeping only ~20 rows mounted in the DOM + an overscan of 6) — and as an immediate step: `content-visibility: auto; contain-intrinsic-size: auto 78px; contain: layout style paint;` on `.item`.
  2. **Singleton `Intl.DateTimeFormat`s** in [format.ts](src/lib/format.ts):
     ```ts
     const fmtTime = new Intl.DateTimeFormat("it-IT", { hour: "2-digit", minute: "2-digit" });
     const fmtWeekday = new Intl.DateTimeFormat("it-IT", { weekday: "long" });
     const fmtShort = new Intl.DateTimeFormat("it-IT", { day: "2-digit", month: "2-digit", year: "2-digit" });
     const fmtLong = new Intl.DateTimeFormat("it-IT", { weekday: "long", day: "numeric", month: "long", year: "numeric", hour: "2-digit", minute: "2-digit" });
     ```
     and compute `todayStart` once per day/minute instead of 2× `new Date()` per row!
  3. **Switch to `$state.raw`** for `messages`, `folders`, `message`, `thread`, `config`, `triage` (updating with targeted copy-on-write when a flag changes) + turn the derived getters into `$derived` and index `accountsById = $derived(new Map(...))` and `msgIndexByKey`.
  4. Replace `onscroll` with an **`IntersectionObserver`** on a sentinel at the bottom of the list (zero JS work while scrolling!).

#### `OPT-14` — Global `WEBKIT_DISABLE_DMABUF_RENDERER=1` + repaint-heavy CSS in WebKitGTK `[High]`
- **Where**: [main.rs](src-tauri/src/main.rs), [AiPanel.svelte](src/lib/components/AiPanel.svelte), `src/routes/+page.svelte` (now [App.svelte](src/App.svelte)), [MessageList.svelte](src/lib/components/MessageList.svelte)
- **Problem**:
  1. [main.rs](src-tauri/src/main.rs) sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` **on all of Linux**, forcing frame transfer through shared memory (CPU/SHM) instead of zero-copy GPU DMA-BUF even on X11, GNOME/Mutter, Sway/Hyprland or WebKitGTK versions where the KDE/Wayland bug does not exist. On 4K/HiDPI displays this pushes the CPU to 30–80% during scrolling and animations!
  2. During AI streaming (10–60 s), `.card.streaming::before` ([AiPanel.svelte](src/lib/components/AiPanel.svelte)) animates **`background-position`** with `mask-composite: exclude`: `background-position` is not accelerated on the compositor thread and forces **60 software full repaints/s**!
  3. `.toast` uses `backdrop-filter: blur(20px)` on a background that is already 92% opaque (`rgba(40,40,42,0.92)`): a huge CPU cost (20px Gaussian convolution) for almost no visual benefit.
  4. Every `.item::before` separator ([MessageList.svelte](src/lib/components/MessageList.svelte)) uses `transform: scaleY(0.6)`, creating hundreds of useless layers/transforms.
- **Optimization**:
  1. Apply `WEBKIT_DISABLE_DMABUF_RENDERER=1` in [main.rs](src-tauri/src/main.rs) **only when `XDG_SESSION_TYPE == "wayland"` and `XDG_CURRENT_DESKTOP` contains `KDE`** (always letting the variable win if the user set it).
  2. In [AiPanel.svelte](src/lib/components/AiPanel.svelte), replace the `background-position` animation with a simple `opacity` pulse on the static gradient border (or `transform: translateX(...)` in an `overflow: hidden` box) → **100% compositor-only, ~0% CPU**.
  3. Remove `backdrop-filter: blur(20px)` from `.toast` and replace `transform: scaleY(0.6)` with `opacity: 0.6` (or `border-top`) in `MessageList.svelte`.
  4. Add `@media (prefers-reduced-motion: reduce)` in [app.css](src/app.css) to turn off superfluous transitions and animations.

#### `OPT-15` — AI streaming: IPC per single token, `JSON.stringify` on every keystroke in `Composer`, unbounded `stderr` `[High]`
- **Where**: [ai.rs](src-tauri/src/ai.rs), [AiPanel.svelte](src/lib/components/AiPanel.svelte), [Composer.svelte](src/lib/components/Composer.svelte), [Settings.svelte](src/lib/components/Settings.svelte)
- **Problem**:
  1. **Non-coalesced IPC (`ai.rs:472-480`)**: every `stdout.read()` immediately emits a Tauri `ai://chunk` event (50–150 IPC events/s with fast models!).
  2. **`JSON.stringify` of the whole email on every keystroke and token (`Composer.svelte:30-33, 159-162`)**:
     `dirty = $derived(snapshot() !== saved)` serializes the whole `d.body` (which may include 100 KB of quoted thread) to JSON on **every single keystroke** and **every single AI token**, where on top of that line 161 does `d.body = out + quoted`, reallocating a 100 KB string 80 times per second!
  3. **Scroll thrashing in `AiPanel.svelte:43-57`**: every chunk schedules a new `requestAnimationFrame` without deduplication, calling `scrollTo({ top: scrollHeight, behavior: "smooth" })` (forces a sync `scrollHeight` layout and restarts a smooth animation that interrupts itself dozens of times per second!).
  4. **Unbounded `stderr` in `ai.rs:444-465`**: `all.extend_from_slice(&buf[..n])` grows without limit in RAM (even when `live_err == true`, where at line 462 it is then discarded unused!), even though line 493 needs only the last **1,500 characters**.
  5. In [Settings.svelte](src/lib/components/Settings.svelte), `linkParts(o.text)` reruns the regex over the whole accumulated log on every chunk.
- **Optimization**:
  1. **25–33 ms coalescing** in [ai.rs](src-tauri/src/ai.rs): accumulate the bytes read and flush to `ai://chunk` at most every ~30 ms (or when the buffer reaches 4 KB / at EOF) → cuts IPC events by **70–85%** with the same visual smoothness (~30–60 fps).
  2. **Ring buffer limited to 8 KB** for `stderr` in `ai.rs` (and **0 allocations** in `all` when `live_err == true`).
  3. **In `Composer.svelte`**: remove `JSON.stringify` from `dirty`! Compare the individual scalar fields for direct equality (`d.body !== saved.body || d.subject !== saved.subject || ...` — an $O(1)$ comparison by string reference in JS!) and update `d.body` during AI streaming at most once per frame (`rAF`).
  4. **In `AiPanel.svelte`**: deduplicate `scrollDown()` with a `scrollPending` flag and use `scroller.scrollTop = scroller.scrollHeight` (no `behavior: "smooth"` while streaming).

#### `OPT-16` — `MailBody.svelte` (double DOM serialization, remote content false positives) & eager `aiPresets()` `[Medium]`
- **Where**: [MailBody.svelte](src/lib/components/MailBody.svelte), [Settings.svelte](src/lib/components/Settings.svelte), [ai.rs](src-tauri/src/ai.rs)
- **Problem**:
  1. In `MailBody.svelte:41`, `for (const b of blobs) source = source.split("cid:...").join(b.url)` copies the whole HTML N times for N inline images; a single `.replace(/cid:([^"'\s)>]+)/g, ...)` with a `Map` is better.
  2. At line 46, `[...el.attributes]` allocates an array for every DOM node (1,000–3,000 allocations per newsletter); iterating `el.attributes` backwards eliminates every allocation.
  3. At line 61, `const markup = doc.documentElement.outerHTML` **serializes the whole DOM a first time** just for the `remote` regex, and then at line 63 serializes `head.innerHTML` + `body.innerHTML` again. On top of that the regex at line 62 includes `href=...https?:`, which triggers the *"Remote content blocked"* banner even on emails that contain **only a normal `<a href="https://...">` link** (and no remote image)!
  4. In `MailBody.svelte:128-138` (plain text), it creates 1 `onclick` closure for every URL and 1 `<div>` for every line; **event delegation** on the `.plain` container reduces memory and mount time on long emails.
  5. `ResizeObserver` ([MailBody.svelte](src/lib/components/MailBody.svelte)) changes `height` without a `rAF` throttle.
  6. `Settings.svelte:267` calls `api.aiPresets()` when any tab opens, and `ai::presets()` ([ai.rs](src-tauri/src/ai.rs)) recomputes `augmented_path()` 8 times (120+ `stat()`/`canonicalize()`).
- **Optimization**:
  - Compute `remote` during the existing DOM walk (checking only `src`, `srcset`, `background`, `poster`, `<link href>`, inline `style` and `<style>` `url(http...)`), removing `doc.documentElement.outerHTML` (**-50% HTML serialization cost** + false positives eliminated).
  - Load `api.aiPresets()` **lazily** only the first time the `"ai"` tab opens, and memoize `augmented_path()` in a `OnceLock<String>`.

---

### 4.5 Cold start, system resources, bundle & compilation

#### `OPT-17` — The `@fontsource-variable/inter` font bundle includes every Unicode subset `[Medium]`
- **Where**: `src/routes/+layout.svelte` (now [fonts.css](src/lib/fonts.css)), [app.css](src/app.css), [package.json](package.json)
- **Problem**: `import "@fontsource-variable/inter"` copies into `frontendDist` (embedded in the Tauri binary!) every WOFF2 subset (`latin`, `latin-ext`, `cyrillic`, `cyrillic-ext`, `greek`, `greek-ext`, `vietnamese`, ~350–450 KB), and puts it before the system font, forcing WebKit to decode the variable font into private memory even on macOS/Windows/Linux where the system font is already in shared RAM.
- **Optimization**:
  - Option A (maximum lightness, **-350 KB binary, 0 ms decode, less WebKit RAM**): use the native system font stack (`-apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", system-ui, sans-serif`), removing `@fontsource-variable/inter`.
  - Option B (keep Inter on Linux at -80% weight): import only `@fontsource-variable/inter/wght-latin.css` (or `latin` + `latin-ext`, ~50–75 KB).
  - Replace `static/favicon.png` (16 KB, 128×128 decoded to a bitmap in Sidebar/Reader/Settings) with the SVG already present in [icon.svg](assets/icon.svg) (4.9 KB, or a ~2 KB 48×48 PNG for the sidebar).

#### `OPT-18` — Cold start blocked by `bwrap`, `xdg-open` zombie processes, D-Bus and glibc RAM fragmentation `[Medium]`
- **Where**: [lib.rs](src-tauri/src/lib.rs), [sandbox.rs](src-tauri/src/sandbox.rs), [ai.rs](src-tauri/src/ai.rs), [desktop.rs](src-tauri/src/desktop.rs), [Cargo.toml](src-tauri/Cargo.toml)
- **Problems**:
  1. **`bwrap` run synchronously on the critical startup path**: `get_config()` ([lib.rs](src-tauri/src/lib.rs)) calls `sandbox::available()`, which does `fork + exec` of `bwrap --unshare-all ... true` **before** the UI receives `config` and can read the SQLite cache!
  2. **Zombie processes on Linux (`desktop.rs:39-40, 62, 66`)**: `.spawn().map(|_| ())` abandons the `Child` without `wait()`. Every link opened with `xdg-open` leaves a `<defunct>` process as long as Yatagarasu stays open!
  3. **D-Bus recreated on every notification (`desktop.rs:49, 78`)**: it opens/authenticates/closes a new connection to the session bus for every single notification, blocking the IDLE thread for up to 3 s × 3 = 9 s if the notification daemon is slow!
  4. **Repeated syscalls in `ai.rs` / `sandbox.rs`**: `private_base()` creates/`stat`s/deletes an `.owner-*` file and runs `chmod` on **every** AI invocation; `system_links()` repeats 5 `read_link`/`is_dir` on every run.
  5. **glibc RSS fragmentation on Linux**: the per-thread arenas of `glibc malloc` (multiplied by Tokio's `spawn_blocking` threads) keep tens of MB of memory after download/parse/send peaks of attachments.
- **Optimization**:
  1. Move `sandbox::available()` out of `get_config()` (compute it in the background after startup or on demand when the AI settings open).
  2. Reap the `Child`ren of `desktop::launch` / `reveal` in a lightweight task (`tokio::process::Command` or a `std::thread::spawn` / channel reaper), and send D-Bus notifications through a small dedicated worker with a persistent session connection.
  3. Memoize `system_links()` and the effective UID (obtained only once at first use) in a `OnceLock`, keeping the `AUD-001` check `meta.uid() == my_uid` and `!meta.file_type().is_symlink()` intact.
  4. Evaluate **`mimalloc`** as `#[global_allocator]` on Linux (or `MALLOC_ARENA_MAX=2` + `malloc_trim(0)` after large operations) to keep the Rust RSS low and stable even after hours of use.

#### `OPT-19` — IPC waterfall at startup & 10 min polling active in the background too `[Medium]`
- **Where**: [state.svelte.ts](src/lib/state.svelte.ts), `src/routes/+page.svelte` (now [App.svelte](src/App.svelte)), [cache.rs](src-tauri/src/cache.rs)
- **Problem**:
  1. Startup runs a waterfall of `1 + 2N` sequential IPC calls (`getConfig` → `N × cachedFolders` → `N × cachedMessages`), each of which deserializes JSON from SQLite in Rust **only to serialize it again as JSON** towards the WebView!
  2. `refreshAll()` launches `refreshFolders(id)` and `loadMessages()` in parallel but **both use `Lane::Background`**, serializing on the same mutex.
  3. The safety timer every 10 minutes calls `refreshAll()` on every account **even if the window is hidden/minimized or IDLE is connected and healthy**.
- **Optimization**:
  1. Create a single **`bootstrap()`** command on the Rust side that returns in 1 IPC `{ config, folders, initialPage }` reading from the SQLite cache (using `serde_json::value::RawValue` to forward the cache JSON without a double decode/encode!). Time to first paint of mail from the cache: **< 50 ms**.
  2. Start the 10 min fallback timer only for accounts **without a healthy IDLE** (exposing a health state from the backend) and skip it when `document.hidden` is `true` (running instead a targeted refresh on `visibilitychange` if more than 5 min have passed).

#### `OPT-20` — `triage` in `localStorage` synchronously at boot + deep Proxy + orphaned data `[Medium]`
- **Where**: [triage.ts](src/lib/triage.ts), [state.svelte.ts](src/lib/state.svelte.ts)
- **Problem**: `loadTriage()` is called at the top level of `AppState`'s initialization (synchronous parsing of up to 3,000 JSON entries before the first frame) and assigned to `$state` (creating 3,000 Proxies). Every `setTriage()` rewrites the whole JSON into `localStorage` synchronously. In addition, removing an account never deletes its triage data.
- **Optimization**:
  - Move `triage` into a `triage(account, message_id, cat, why, updated)` table inside `mail.db`: it is loaded only for the messages of the active page, cleaned up automatically in `purge_account()`, and zero synchronous I/O on the JS main thread! (As an immediate intermediate step: change `triage` to `$state.raw` and load it after the first render.)

#### `OPT-21` — Rust, Vite & build profile micro-optimizations `[Low]`
- **Where**: [mail.rs](src-tauri/src/mail.rs), [state.svelte.ts](src/lib/state.svelte.ts), [vite.config.js](vite.config.js), [Cargo.toml](src-tauri/Cargo.toml)
- **Targeted changes**:
  1. **IMAP UID sequence set compression** (`1,2,3,4,5,8,9,10` → `1:5,8:10`) in a single-allocation `uid_set(uids: &[u32]) -> String` helper: shorter IMAP commands and 0 temporary `Vec<String>` in `mail.rs`.
  2. **Remove `.to_lowercase()` / `split_whitespace().collect()` allocations**: use `eq_ignore_ascii_case` where possible and collapse the preview's spaces in a single pass on `String::with_capacity`.
  3. **Replace `JSON.stringify(this.view)`** in `fixView()` ([state.svelte.ts](src/lib/state.svelte.ts)) with a direct comparison of the fields.
  4. **Modern target in [vite.config.js](vite.config.js)**: set `build: { target: ["es2022", "safari16", "chrome110"] }` (WebKitGTK 4.1 / WKWebView / WebView2 natively support ES2022 → a more compact JS bundle that is faster to parse).
  5. **Rust release profile ([Cargo.toml](src-tauri/Cargo.toml))**: test a global `opt-level = "s"` with `[profile.release.package.mail-parser] opt-level = 3` and `[profile.release.package.libsqlite3-sys] opt-level = 3` → reduces the binary and i-cache/mapped RSS by **~20–30%** without sacrificing the speed of the hot parsers. Evaluate `crate-type = ["rlib"]` if not building for mobile (faster release build).
  6. *(Optional, long term)*: the app is a **single-route** SPA (`+page.svelte`): evaluate whether to keep SvelteKit or migrate to Vite + plain Svelte 5 to eliminate SvelteKit's routing/navigation runtime (~25–35 KB of JS and bootstrap work).

---

## 5. Prioritized plan (roadmap)

### Phase 1 — Quick Wins (1–2 days · maximum impact, minimum risk)

Isolated changes, easy to test with the existing unit/e2e suite:

- [ ] **`OPT-08`**: `AppConfig` in `RwLock<Arc<AppConfig>>` + `OnceLock` for `AppClients`, `TlsConnector`, `ureq::Agent`, `augmented_path`, `system_links`; move `config::save` and `mail_cache` into `spawn_blocking`.
- [ ] **`OPT-18` (cold start)**: remove `sandbox::available()` from `get_config()` (lazy/async check) + reap `xdg-open` processes.
- [ ] **`OPT-02`**: check `mail_cache().body()` before the network in `save_attachment` and `message_attachments`.
- [ ] **`OPT-06`**: switch to `BODY.PEEK[HEADER.FIELDS (...)]` in `SUMMARY_QUERY` and `idle.rs`.
- [ ] **`OPT-07`**: `Condvar` instead of `sleep(250ms)` in `idle.rs`; emit `mail://changed` only on real changes; singleflight mutex on `oauth::access_token()`.
- [ ] **`OPT-12`**: skip `email.formatted()` in `smtp::send()` when `server_saves_sent` is `true`; `Arc<[u8]>` in `AttachState`; move `save_draft` to `Lane::Background`.
- [ ] **`OPT-13` (quick wins)**: singleton `Intl.DateTimeFormat` in `format.ts`, `$state.raw` on `messages`/`triage`, `content-visibility: auto` on `.item`, `IntersectionObserver` for infinite scroll.
- [ ] **`OPT-14` & `OPT-15`**: limit `WEBKIT_DISABLE_DMABUF_RENDERER=1` to Wayland+KDE, remove `backdrop-filter: blur(20px)` from the toast, replace `background-position` in `AiPanel.svelte`, remove `JSON.stringify` from `Composer.svelte`, 30 ms coalescing + `stderr` ring buffer in `ai.rs`.
- [ ] **`OPT-16` & `OPT-17`**: remove `outerHTML` + fix the `remote` false positive in `MailBody.svelte`; lazy `aiPresets()`; only the `latin` subset of Inter (or the system font).

### Phase 2 — Structural optimizations (3–5 days · a step change)

- [ ] **`OPT-01` & `OPT-04`**: `LIST-STATUS` (RFC 5819) in `list_folders`, cache of `CAPABILITY` and `selected_mailbox` in `Conn`, `role_path` from SQLite, refresh of `INBOX` only on IDLE events, `CONDSTORE` support.
- [ ] **`OPT-03`**: immediate closing of `Lane::Prefetch` at the end of the batch, 5 min idle TTL on `Ui`/`Background`, lazy `Lane::Ui` when the cache is populated, `SO_KEEPALIVE`.
- [ ] **`OPT-09` & `OPT-10`**: SQLite schema v2 with **1 writer + 1 read-only reader**, transparent `body` compression (deflate/zstd), native columns for flags/headers/size/accessed, `auto_vacuum = INCREMENTAL`, batched `IN (...)` queries, every write in a transaction, $O(1)$ `trim()` on an atomic counter.
- [ ] **`OPT-11`**: serve inline images through **binary IPC (`tauri::ipc::Response`) or a custom protocol**, eliminating Base64/`atob()` + an in-memory LRU for the last 10 `FullMessage`s.
- [ ] **`OPT-13` (virtualization)**: virtualized list in `MessageList.svelte`.
- [ ] **`OPT-19` & `OPT-20`**: single `bootstrap()` command at startup + moving `triage` into SQLite.

### Phase 3 — Excellence & evolution

- [ ] **`OPT-05`**: local **SQLite FTS5** index for instant offline search (< 2 ms) and local threading from the cache.
- [ ] **`OPT-18` (allocator)**: benchmark `mimalloc` on Linux to reduce long-term RSS.
- [ ] **`OPT-21`**: selective `opt-level = "s"` profile, Vite ES2022 target, possible migration from SvelteKit to Vite + plain Svelte 5.

---

## 6. Performance budget & verification metrics

| Metric | Current estimated state (`61b7ece`) | Target after Phase 1+2 | How to measure |
|---|---|---|---|
| **Cold start → mail list from the cache** | ~400–900 ms (blocked by `bwrap` + keyring + IPC waterfall) | **< 100 ms** | `performance.now()` from `onMount` to the render of `.item` |
| **Folder refresh (50 folders)** | ~2–8 s (51 sequential RTTs) | **~80–150 ms** (1 `LIST-STATUS` RTT) | Timing of `list_folders` on Dovecot / Gmail |
| **Opening a cached email (with 5 MB of images)** | ~150–350 ms, peak **+30–40 MB** RAM | **< 25 ms**, peak **+6–8 MB** RAM | `/usr/bin/time -v` (`VmHWM`) + WebKit Timeline |
| **Saving an attachment of an open email (10 MB)** | ~2–10 s (10 MB of network) | **< 15 ms (0 B of network)** | Dovecot log / `save_attachment` IPC timing |
| **CPU & wakeups at rest (3 accounts)** | ~12 wakeups/s (`250ms` sleep) + a spike every 10–20 min | **0 wakeups/s** at idle, CPU **< 0.1%** | `sudo powertop` / `pidstat -w -p <pid> 5` |
| **RAM RSS at rest (Rust backend)** | ~25–60 MB (rises to 100+ MB after peaks with glibc) | **< 18–25 MB** stable | `ps -o rss,pss -p <pid>` / `heaptrack` |
| **Cache disk space (5,000 emails)** | ~1 GB (cap reached early, never compacted) | **~250–350 MB** (compression + `incremental_vacuum`) | `ls -lh ~/.cache/yatagarasu/mail.db*` |
| **Steady-state TLS connections / account** | 3–4 (up to 12 with 3 accounts) | **1–2** (only IDLE + 1 on demand with a TTL) | `ss -tpn \| grep yatagarasu` |
| **DOM nodes with 1,000 emails loaded** | ~12,000+ nodes + ~5,000 Proxies | **< 300 nodes**, ~0 deep Proxies | WebKit Inspector / `document.querySelectorAll('*').length` |

### Recommended profiling commands (Linux)

```bash
# 1. RAM peak (VmHWM) and page faults of the release binary
/usr/bin/time -v ./src-tauri/target/release/yatagarasu

# 2. CPU wakeups and context switches at rest (target: ~0/s)
pidstat -w -u -p $(pgrep yatagarasu) 5

# 3. Open TCP/TLS sockets (check the reduction of connections)
ss -tpn | grep yatagarasu

# 4. SQLite query plan analysis (check for zero SCAN TABLE on body/summary)
sqlite3 ~/.cache/yatagarasu/mail.db "EXPLAIN QUERY PLAN SELECT rowid, size FROM body ORDER BY accessed ASC LIMIT 50;"

# 5. Rust heap allocation profiling
heaptrack ./src-tauri/target/release/yatagarasu
```

---

## 7. Compatibility with the security audit (`AUD-001`–`AUD-012`)

Every proposed optimization fully preserves the controls verified in [audit-yatagarasu-dbd8543-20261126.md](security/audit-yatagarasu-dbd8543-20261126.md):

- **`AUD-001` (private AI workdir)**: caching only the process UID in a `OnceLock` and checking `meta.uid() == uid && !is_symlink()` keeps the anti-symlink/multi-user protection unchanged without creating/deleting probe files on every run.
- **`AUD-002` (`cid:` anti-amplification)**: passing inline binaries through binary IPC / a custom protocol with caps (64 parts / 25 MB) **further strengthens** the defense by reducing the RSS peak 4×–5×.
- **`AUD-004` (sandboxed iframe & links)**: `sandbox="allow-same-origin allow-popups"`, the strict CSP and `on_new_window` stay unchanged; the DOM pre-cleaning is only faster and without false positives on `<a href>` links.
- **`AUD-006` / `AUD-012` (credentials and `same_endpoint`)**: secrets stay in the system keyring (only the `has_secret` boolean or the expiring OAuth access token enters RAM, as already today); `config::save()` keeps the atomic `0600` + `rename` write.
- **Cache privacy (`mail.db`)**: `PRAGMA auto_vacuum = INCREMENTAL` + `PRAGMA secure_delete = FAST` improve privacy because the data of removed accounts (`purge_account`) is actually released from the file on disk.

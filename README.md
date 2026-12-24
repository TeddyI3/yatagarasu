# Yatagarasu 🐦‍⬛

A desktop mail and calendar client for Linux, with an AI assistant that works with **the AI you choose**:
a service with your API key (Anthropic, OpenAI, Google Gemini, or any compatible with OpenAI, also on your computer), or
any command-line AI (Claude Code, Codex, Antigravity, Gemini, Ollama, llm, aichat, OpenCode…).

Stack: **Tauri 2** (Rust) + **Svelte 5** (Vite, no SvelteKit: a single screen). Native system title bar.
The interface is in English and Italian, chosen from the system language.

## Install

The quickest way is the installer: it picks the right package for your distribution, checks it against the
release's checksums and asks whether you want a shortcut in the application launcher, on the desktop, both or neither.

```sh
curl -fsSL https://raw.githubusercontent.com/TeddyI3/yatagarasu/master/install.sh | bash
```

Add `-s -- --uninstall` to remove it again (`bash -s -- --help` lists the options).

Or download the latest version from [**Releases**](https://github.com/TeddyI3/yatagarasu/releases/latest). It needs
64-bit Linux (x86_64): Ubuntu 22.04, Debian 12, Fedora 38, Mint 21 or newer.

| Distribution | File | How to install it |
|---|---|---|
| Ubuntu, Debian, Linux Mint, Pop!_OS, elementary | `.deb` | double click, or `sudo apt install ./Yatagarasu_*_amd64.deb` |
| Fedora, openSUSE, RHEL | `.rpm` | `sudo dnf install ./Yatagarasu-*.x86_64.rpm` |
| Any other (Arch, Manjaro…) | `.AppImage` | `chmod +x Yatagarasu_*.AppImage`, then double click |

On Ubuntu the AppImage needs FUSE 2: `sudo apt install libfuse2` (`libfuse2t64` on Ubuntu 24.04 and later).

Yatagarasu checks for a new version by itself, at startup and every 6 hours: a notice appears in the bottom right
corner, press **Update and restart**. With `.deb` and `.rpm` the system asks for the administrator password. Every
update is signed and is installed only if the signature is valid.

### Connecting your mail

At the first launch, type your email address.

- **Gmail**: you need an *app password*. Turn on
  [2-Step Verification](https://myaccount.google.com/signinoptions/twosv), open
  [App passwords](https://myaccount.google.com/apppasswords), type "Yatagarasu", press *Create* and paste the
  16-letter password. It works for both mail and calendar.
- **iCloud**: you need an *app-specific password*: [account.apple.com](https://account.apple.com) → *Sign-In and
  Security* → *App-Specific Passwords*.
- **Other providers** (Fastmail, corporate servers, most national providers): usually your password and the
  IMAP/SMTP servers given by the provider (*Manual settings*).
- **Outlook, Hotmail, Live**: Microsoft accepts only registered apps (OAuth2); see
  [Google and Microsoft sign-in](#google-and-microsoft-sign-in-oauth2).

Passwords stay in the system keyring (GNOME Keyring or KWallet). Without a keyring they go to the configuration
file, readable only by your user.

### Reporting a problem

*Settings* → *General* → **Show diagnostics**, then **Copy** and paste the text into a message or an issue. It
contains version, system, account servers and recent errors; it contains no email addresses, passwords or message
content.

## Features

- **Several accounts** and a **unified mailbox** ("All Inboxes"), with the sender chosen in the composer
- IMAP/SMTP accounts (SSL/TLS or STARTTLS; STARTTLS is mandatory, never a fallback to clear text)
- Sign-in with a **password** or **OAuth2** (XOAUTH2: Gmail/Workspace, Microsoft 365/Outlook or a custom provider)
- Presets for Gmail, Outlook, iCloud, Fastmail
- Passwords and refresh tokens in the system keyring (Secret Service / KWallet / Keychain); without one, in the
  configuration file with 600 permissions
- **Real-time mail** with IMAP IDLE and **system notifications** (sender and subject; a click opens that
  message); optional **always-on background daemon** (`yatagarasu --daemon`, enabled from *Settings → General* as a
  `systemd --user` service with XDG autostart fallback) that watches incoming mail without keeping GTK/WebKit in memory
  and coordinates with the open window over D-Bus so connections and notifications are never duplicated
- **Local cache** (SQLite) like Apple Mail: folders, lists and messages already seen open immediately, offline too;
  the server is synced in the background downloading only new messages and changed flags, and recent messages (up to 4
  MB) are prefetched. When a server does not answer, the saved mail stays in the list, which says that it is not up to
  date and for which accounts. With CONDSTORE (Gmail, Dovecot…) an unchanged folder costs a single command, and if
  only flags changed only those arrive. Compressed bodies, the least used dropped above 1 GB, reads on a connection
  separate from writes. At startup configuration, folders and first page arrive in a single call. File in
  `~/.cache/yatagarasu/mail.db` (600 permissions, `secure_delete`), which also holds the AI triage; removing an
  account deletes its cache and triage
- **Frugal networking**: separate connections for clicks, background work and prefetch, closed after 5 minutes of
  inactivity; folders and unread counts with a single command (LIST-STATUS) where the server supports it; the
  selected folder is remembered (consecutive flags and moves without a new SELECT); only the headers needed; Gmail
  conversations with `X-GM-THRID`; attachments and inline images taken from the message already downloaded
- Folders with automatic roles (Inbox, Sent, Drafts, Trash, Archive, Junk), unread counts; iPhone/Mac Notes
  folders hidden
- **Calendar** (Google and iCloud over CalDAV, other providers through `/.well-known/caldav`): day, week and month
  views; create, edit and delete events, recurring ones included (RRULE computed in the event's time zone).
  Event details: **Join** button for Meet, Zoom, Teams and other video calls, clickable links, location on the
  map, organizer and guests with their answers, relative time ("in 25 min", "in progress")
- Message list with infinite scroll, on one line or two (with a preview), **virtualized** (smooth with thousands of messages); it keeps its
  place when new mail arrives
- **Instant search** in the local cache (subject, sender, recipients, preview; accent-insensitive), completed by
  the server's results, which also search the text and messages never downloaded
- HTML reading in an isolated iframe (no scripts, DOM pre-cleaning), **remote content blocked** until you load
  it, inline `cid:` images served as `blob:`
- **Mail in the theme of the app**: in the dark theme the colors of an email are adapted one by one, keeping their hue
  and a contrast that can be read; "Original colors" shows the sender's. In the light theme emails stay as designed
- Links in emails and events open a confirmation sheet with the **real domain**, and warn if the link text shows
  another site, if the domain is punycode, an IP or clear text (http)
- Sender's real address always visible, warning if the display name contains another address
- Attachments saved in `~/Downloads` with neutralized names (no RTLO or control characters)
- Reply, Reply All, Forward (correct `In-Reply-To`/`References` and original attachments), flag, archive (Gmail
  included), delete, spam, move to any folder
- **Context menu** on right click, as in Apple Mail
- **Outgoing attachments** from the 📎 button or by dropping files on the window (max 25 MB)
- **Drafts on the server** (Drafts folder): autosave every 45 s, `Ctrl+S`, reopening with "Edit draft"
- **Conversations**: the open message shows the other messages of the same thread (Sent included), immediately
  from the cache; the server is queried only for messages that reply to something
- **Signature** per account
- **Undo send** (off until you choose how long, *Settings → Reading and writing*): a sent message waits some seconds and
  can be taken back. Closing the app sends it first; if it cannot leave, it goes to Drafts and a notification says so
- Your choice of when an opened message counts as read, and whether a reply goes to one or to all
- Copy in "Sent" for servers that do not do it themselves
- AI assistant with streaming output, which says beforehand whether it can work and what is missing:
  - **Summarize**, **Draft reply**, **What do I need to do?**, free questions about the email
  - In the composer: **Write with AI** from an instruction, **Rewrite** (improve, fix, shorter, formal,
    friendlier, in English), undo
  - **Sort with AI**: classifies the list (Important, To do, Personal, Work, Notifications, Newsletters,
    Promotions) with quick filters
  - Personal style added to every request
- **Automatic signed updates** and a diagnostics report for bug reports
- Light/dark theme following the system or chosen in the settings, native title bar (with folder and unread count in the title)
- **Usable without the mouse**, with contrast and names for screen readers checked against WCAG 2.2 AA; what is still
  missing is in the [design audit](ux-audit-yatagarasu.md)

## The icon in the system tray (Linux)

With the background daemon on (*Settings → General*), its icon is in the system tray, also with the window closed. A
click opens the window; a right click opens the menu:

| Choice | What it does |
|---|---|
| Open Yatagarasu · New message · Inbox · Drafts · Calendar · Settings | Opens the window there, or uses the one already open. A message you are writing is never replaced |
| Check for new mail | Connects to every account again, and says also when there is nothing new |
| Pause / Resume background mail | Closes the connections: no announcements until you resume, or until the daemon starts again |
| Restart background mail | Starts again with the settings on disk |
| Quit and stop background mail | Closes the window too, asking first if you are writing. The daemon comes back when you open the app or log in |

Closing the window, or `Ctrl+Q`, leaves the daemon and its icon running. The icon tells
the state: normal, faded while it connects, grey with a pause mark, or with a red mark when an account is not connected
(the tooltip and the menu say which). *Settings → General* shows the same, from the same source.

The icon uses the StatusNotifierItem protocol, on X11 and Wayland alike: KDE Plasma, Waybar, Noctalia and other shells
for Hyprland and Sway show it. **GNOME** shows no such icons by itself: install the extension
[AppIndicator and KStatusNotifierItem Support](https://extensions.gnome.org/extension/615/appindicator-support/).
Without a tray the daemon works the same, and the icon appears as soon as a tray starts.

Besides new mail, you are notified when a provider refuses the sign-in and when the daemon stops unexpectedly while the
window is open ("Notifications for problems", which can be turned off).

## Shortcuts

| Key | Action |
|---|---|
| `Ctrl+N` | New message (new event in the calendar) |
| `Ctrl+R` / `Ctrl+Shift+R` | Reply / Reply All |
| `Ctrl+Shift+F` | Forward |
| `Ctrl+J` | Open/close the assistant |
| `Ctrl+F` | Search |
| `Ctrl+,` | Settings |
| `F5` | Check for new mail (reload the events in the calendar) |
| `Ctrl+Q` | Close the window; the background daemon, if it is on, goes on |
| `Ctrl+1` / `Ctrl+2` | Mail / Calendar |
| `Ctrl+K` | Command palette: every action, folder and person, filtered as you type |
| `V` | Move the open message to a folder (in the palette) |
| `Ctrl+B` | Show/hide the sidebar; the rail with Mail, Calendar and the accounts stays (click an account's letter to see only that account) |
| `↑ ↓` or `j k` · `Home` `End` | Previous/next message · first/last loaded |
| `Space` / `Shift+Space` | Scroll the open message, from the list too |
| `Del` · `e` · `u` · `l` | Trash · Archive · Read/unread · Flag |
| `Ctrl+Z` | Undo the last archive, delete or move, or take back a sent message, while its notice is on screen |
| `Ctrl++` `Ctrl+-` `Ctrl+0` | Larger, smaller, normal size (80–200 %, as far as the window has room) |
| `Ctrl+P` | Export the message as PDF |
| `Ctrl+Enter` / `Ctrl+S` | Send / Save draft (in the composer) |
| `t` · `d` · `w` · `m` · `← →` | Today · Day · Week · Month · Previous/next (in the calendar) |
| `Enter` · `Del` | Edit · Delete the selected event (Delete asks first) |

`Esc` closes the window in front, and the arrows move in menus and submenus. Shortcuts of a letter alone can be turned
off in *Settings → General*, for those who dictate or press them by mistake. On Linux Super and Alt are never used,
alone or with another key: they belong to the window manager. On a Mac `⌘` works like `Ctrl`.

The window goes down to 940×560. Where there is no room for every pane, the open assistant takes the place of the
sidebar and then of the list: `Ctrl+B` and `Ctrl+F` bring them back.

## Connecting an AI

Settings → **Assistant** → **Add provider**. No provider is required over another, and none needs the others. There are
two kinds:

| | Services | Programs |
|---|---|---|
| What they are | an AI reached over the network with an API key | a command on this computer |
| Which | Anthropic, OpenAI, Google Gemini, any *OpenAI-compatible* address | Claude Code, Codex, Ollama, llm, your own script… |
| Sign-in | the key, kept in the system keyring | the program's own |

You can keep more than one and choose which to use from the assistant panel each time; the conversation goes on with the
new one. The programs already installed are offered with one click ("Found on this computer"); at the first launch
Yatagarasu configures the one it finds.

The assistant opens from the toolbar of the message, or with `Ctrl+J`. Before any request it says whether it can work:

| State | Meaning |
|---|---|
| Available, Connected | the program is there, and so is the isolation if it is on; the service answered |
| Not set up | no provider: the panel explains what is needed and opens the settings |
| Incomplete | no command, key, address or model, or an allowed folder that does not exist |
| Key not accepted | the service refused the API key |
| Wrong address | what answers there is not an AI service |
| Model not available | the service does not have that model, or your key cannot use it |
| Limit reached | too many requests, or no credit |
| Not available | the program or `bubblewrap` is not installed, or the service does not answer: "Check again" |

### Services

1. **Add provider** → choose the service.
2. Paste the API key ("Get a key" opens the page where it is created). *OpenAI-compatible* also asks for the address, for
   example `https://openrouter.ai/api/v1`, or `http://localhost:11434/v1` for Ollama and `http://localhost:1234/v1` for
   LM Studio; a server on your computer usually needs no key.
3. **Load models** and choose one, or write its name. Yatagarasu suggests no model: the list comes from the service.
4. **Test**, then **Save**. The first time, a **system window** asks you to approve the address.

| Service | Authentication | API |
|---|---|---|
| Anthropic | API key (`x-api-key`) | Messages |
| OpenAI | API key (`Authorization: Bearer`) | Chat Completions, with `store: false` |
| Google Gemini | API key (`x-goog-api-key`) | `streamGenerateContent` |
| OpenAI-compatible | API key if the service asks for one | Chat Completions |

A model that does not support that API cannot be used, and "Test" says so. **An Anthropic API key and the sign-in of
Claude Code are different things**: a `CLAUDE_CODE_OAUTH_TOKEN` does not work as a key, and is refused with an
explanation. To use a Claude Code subscription add the *Claude Code* program; it is one provider among the others.

**Checks.** A typed key is not taken for a good one. When the assistant or its settings open, Yatagarasu asks the service
for its list of models, which is free and contains no email; a good answer holds for 5 minutes. If the list is not enough
(the model is not in it, or the last request failed) it sends a request of a few words. **Test** always sends one.

**Keys.** They go to the system keyring; without one, to the configuration file, readable only by your user, and the
settings say so. The interface can write a key but never read it back: requests start from the Rust side, which sends the
key only to the address it was typed for. If the address changes, or the provider is removed, the key is forgotten.
Addresses must be `https://`, except on this computer; redirects are not followed; error messages never contain the key.
There are no environment variables to set, in development or in production.

### Programs

Whether you are signed in to a CLI is known only by asking it: press **Test**.

Yatagarasu does not connect to MCP servers, on purpose. The text of an email is written by others, and a tool that
reaches your files or accounts is what an instruction hidden in it would use.

A program is just a command line:

- by default the prompt is written to **stdin** and the answer read from **stdout**;
- `{prompt_file}` is replaced with the path of a private file (`0600`) that contains the prompt;
- `{prompt}` passes the prompt as an argument (not recommended: visible in `/proc`, max 100 KB).

The command never goes through a shell (no injection) and runs in a **new private directory for every run**
(`0700`, deleted at the end). Every new command must be approved in a **system window**.

**Isolation (Linux, bubblewrap):** by default every CLI sees only the system read-only, its own installation, its
own configuration (e.g. `~/.claude`, `~/.codex`) and the working folder. It does not see the rest of the home
folder, the keyring, D-Bus, the SSH agent or the environment variables, except those of AI providers such as
`ANTHROPIC_API_KEY`. The CLI's hooks, MCP servers and plugins stay read-only. You can allow extra folders for each
provider; turning isolation off or widening it requires confirmation. It needs the `bubblewrap` package.

| Provider | Command | Type |
|---|---|---|
| Claude Code | `claude -p --tools "" --strict-mcp-config --disable-slash-commands --no-session-persistence` | text only |
| Ollama | `ollama run llama3.2` | text only |
| llm | `llm -m gpt-4o` | text only |
| aichat | `aichat` | text only |
| Codex | `codex exec --ephemeral --skip-git-repo-check --sandbox read-only --color never -` | agentic |
| Antigravity | `agy --disable-slash-commands -p {prompt}` | agentic |
| Gemini CLI | `gemini` | agentic |
| OpenCode | `opencode run {prompt_file}` | agentic |
| Your script | `python3 /path/my_agent.py` | to check |

**Signing in to CLIs inside the sandbox.** Claude Code and Codex store the sign-in in a file (`~/.claude`,
`~/.codex`): if you already signed in from the terminal they work right away. Antigravity uses the system keyring
instead, which is not reachable from the sandbox (the mail passwords are there too): press **Test**, open the
sign-in link that appears, complete the sign-in in the browser and paste the code in the field below (within 60
seconds). The token is saved to a file in `~/.gemini` / `~/.config/antigravity` and is valid only for isolated
use. Alternatively set `GEMINI_API_KEY`. The interactive test uses a virtual terminal (util-linux `script`) inside
the sandbox.

The AI answers in the language of the interface, or in the language of the email when replying.

> **Security:** the text of emails is untrusted input (prompt injection). Prefer **text-only** providers.
> **Agentic** ones can use tools: with isolation they cannot reach your files, but they see their own
> configuration and the network. Yatagarasu flags agentic providers and blocks with a confirmation the drafts that
> contain private keys or tokens.

## Google and Microsoft sign-in (OAuth2)

As in other clients: type the address, press **Sign in with Google** (or **with Microsoft**), authorize in the
browser and you are done, without a password and without server fields. PKCE sign-in with a redirect to
`127.0.0.1`; Yatagarasu never sees your password, the refresh token goes to the keyring.

Every mail client must be registered with Google and Microsoft. Yatagarasu ships nobody else's credentials: you
register them **once**, for free, and they work for all your accounts. The step-by-step guide appears in
Settings → Account when you type a Gmail or Outlook address. For Gmail the simplest way is an app password
(above): the Google Cloud registration is under "Sign in with Google (advanced setup)".

- **Google** (about 10 minutes):
  1. [Google Cloud](https://console.cloud.google.com/projectcreate): create a project, for example "Yatagarasu".
  2. [Google Auth Platform](https://console.cloud.google.com/auth/overview) → *Get started*: app name, your
     email, audience **External**.
  3. *Audience* → **Publish app** (status "In production"): in testing mode Google expires the sign-in every 7
     days. For personal use Google's verification is not needed: the sign-in shows "unverified app" → *Advanced* →
     *Go to Yatagarasu*.
  4. [Clients](https://console.cloud.google.com/auth/clients) → *Create client* → **Desktop app** → *Download
     JSON*.
  5. In Yatagarasu: **Import Google credentials…** and choose the file. It is saved in
     `~/.config/yatagarasu/oauth-clients.json` (600 permissions).
- **Microsoft**: [Entra](https://entra.microsoft.com) → *App registrations* → *New registration*, account types
  "any organizational directory and personal Microsoft accounts", redirect **Public client/native**
  `http://localhost`. Paste the **Application (client) ID** in Yatagarasu.

Whoever builds Yatagarasu can also embed the credentials in the binary with the build-time variables
`YATA_GOOGLE_CLIENT_ID`, `YATA_GOOGLE_CLIENT_SECRET` and `YATA_MICROSOFT_CLIENT_ID`. A different Client ID per
account (*Manual settings*) remains possible.

## Development

```bash
npm install
npm run tauri dev      # run in development
npm run check          # Svelte/TS type check
npm test               # frontend logic (Node's own test runner)
npm run test:ui        # the interface, in WebKitGTK (about half a minute)
cd src-tauri && cargo test
```

Linux system dependencies: `webkit2gtk-4.1`, `libsoup3`, `openssl`, `dbus`; `bubblewrap` recommended.

In Wayland sessions the window is drawn by the GPU (WebKitGTK's DMA-BUF renderer), except on KDE Plasma, where with it
the window was seen to stop repainting until it was resized: there Yatagarasu sets `WEBKIT_DISABLE_DMABUF_RENDERER=1`.
It also does so, until the next version, after two starts in a row that end within 5 seconds, as with a driver that does
not work. To choose yourself, start the app with the variable set (`0` = GPU, `1` = no GPU); to try the GPU again,
delete `~/.config/yatagarasu/gpu-start`. The rules are in `src-tauri/src/renderer.rs`.

### Translations

Strings are written in English in the code: `t("…")` in TypeScript/Svelte, `tr!("…")` and `i18n::t("…")` in Rust,
with positional placeholders `{0}`, `{1}`. Translations are catalogs keyed by the English text in
`src/lib/i18n/<lang>.json`, shared by the interface and the backend; the language comes from `LC_ALL`,
`LC_MESSAGES` or `LANG`. A test (`cargo test i18n`) fails if a string used in the code has no Italian translation
or if a translation loses a placeholder. Where one English word needs two translations, a context goes before it and is
never shown: `t("verb|Archive")` is the button, `t("Archive")` the folder (frontend only).

### Interface

**Motion.** Durations, curves and entrances are the `--motion-*`, `--ease-*` and `--enter-*` tokens of `src/app.css`; a
test refuses other values in the components. Only `transform` and `opacity` move, with two exceptions that animate a
height: folding an account in the sidebar, and a message that opens (`Unfold.svelte`: its header is there at once, lines
take the place of a text that needs more than a moment, then the card grows once to the height of the message, or to the
end of the window if it is longer; going quickly through the list nothing moves). What is under the pointer changes color
at once and fades when the pointer leaves: `transition: background-color var(--motion-leave)`, the rest is in `app.css`. Settings → General → Motion & Animations has two options, Smooth animations and Reduced motion.
Until one is picked the app follows the system's "reduce motion", also while it is open; a choice that differs from the
system's wins over it and is remembered; picking what the system asks for goes back to following it.
Do not put blurred shadows on something as tall as an email: without the GPU they are drawn again at every frame.

Colors, sizes and shadows are tokens in `src/app.css`, for both themes. Some things are done in one place only:

| For | Use |
|---|---|
| a question | `await app.ask({ title, text, ok, danger })`. Never `confirm()` or `alert()`: the dialog plugin makes them asynchronous, and the answer would always be yes (`npm test` refuses them) |
| a window over the app | `use:modal` or `use:layer` (`src/lib/dialog.ts`): the focus goes in, stays, and comes back |
| a key | `press(e)` (`src/lib/keys.ts`) tells whether it is for the app; it leaves out Super and Alt |
| text on a color the user chose | `inkOn(color)`, and `app.markOf(id)` for an account |
| whether the assistant can work | `app.aiUsable()`, and `<AiSetup />` to say why not |
| a request to the AI | `streamAi()` (`src/lib/ai.ts`), the same for every provider; an error is an `AiError`, already in words |
| the colors of an email | `src/lib/mailstyle.ts` |

The method, the findings and what remains to be done are in the [design audit](ux-audit-yatagarasu.md).

### Adding an AI service

The assistant sends a prompt and receives text; it does not know who answers. Conversations are kept by the interface, as
questions and answers, and never in the format of a provider.

| File | What is in it |
|---|---|
| `src-tauri/src/ai.rs` | states and errors common to all, and the programs |
| `src-tauri/src/ai/api.rs` | the services: network, streaming, errors in words, checks, models |
| `src-tauri/src/ai/adapters.rs` | what sets each service apart: address, headers, request, answer |

To add one, implement `Adapter` and add it to `ADAPTERS`: settings, onboarding checks, key storage and streaming follow. A
service that does not stream works too, its answer arrives whole. If its errors have names of their own, `explain` in
`api.rs` turns them into the common ones. A service that copies OpenAI needs no code: *OpenAI-compatible* is enough.
`cargo test real_services -- --ignored` tries the real addresses with a wrong key.

### Interface tests

`npm run test:ui` builds the interface with a fake backend (`tests/ui/mock.js`) and tries it in the engine the app uses on
Linux, on a screen that is not yours: your mail and settings are not involved. Every screen is checked in both themes, in
Italian and in the smallest window (contrast, names, cut or tiny text, targets), then come mail colors, keys, focus and
the list without a connection. It needs WebKitGTK's `MiniBrowser` and `WebKitWebDriver`, `kwin_wayland` and
`dbus-run-session`; if one is missing the tests are skipped and say which.

```bash
node --test-name-pattern="secret" tests/ui/run.mjs   # one test; a failed one leaves a picture in tests/ui/out/failed/
node tests/ui/shots.mjs settings it                  # pictures of the screens, in tests/ui/out/ (all without arguments)
UI_SOURCE=../other-checkout npm run test:ui          # the same on another version, to compare
```

A new screen goes in `tests/ui/scenes.mjs`: checks and pictures then include it.

### Packages and updates

```bash
scripts/build-linux.sh          # signed AppImage, .deb, .rpm in dist/<version>/ (Docker, Ubuntu 22.04)
scripts/publish-release.sh      # GitHub release of this repository with latest.json
scripts/protect-signing-key.sh  # sets or changes the password of the signing key
```

Before a release: version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`, notes in
`packaging/release-notes/<version>.md` (the first paragraph appears in the app's update notice), commit. Packages
are built from the commit, not from modified files.

The app installed from a package checks `latest.json` at startup and every 6 hours, and installs only packages
signed with the key `~/.tauri/yatagarasu-updater.key` (the public key is in `tauri.conf.json`). **Keep a backup
of it:** without that key installed copies no longer accept updates.

The key never reaches the build: packages are built in a container without it, then signed in a second container
with no network and no project code, and the signatures are checked against the public key before publishing.
The build image pins Ubuntu by digest and checks Node, rustup and the Tauri CLI against known hashes.

### Security

SAST + DAST + IAST audits with re-tests of the fixes: [`security/`](security/).

### End-to-end tests

`src-tauri/src/e2e_test.rs` tests SMTP sending with attachments, drafts, conversations, XOAUTH2, IDLE and every
IMAP operation against real servers (Dovecot on `localhost:4993`/`4143` with an OAuth2 passdb via introspection,
GreenMail for SMTP on `localhost:3465`):

```bash
YATA_E2E=1 SSL_CERT_FILE=ca.pem cargo test e2e -- --ignored --nocapture
```

The configuration lives in `~/.config/yatagarasu/config.json` (`XDG_CONFIG_HOME` is honored).

## Roadmap

- Outlook calendar (Microsoft Graph: Outlook does not offer CalDAV)
- HTML composer (formatting, inline images)
- Isolation of AI CLIs on macOS too (`sandbox-exec`)
- Windows and macOS packages (code signing and notarization)
- Rules and persistent server-side sorting

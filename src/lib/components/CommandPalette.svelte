<script lang="ts">
  // Command palette (Ctrl+K): every action, folder and person in one list,
  // filtered as you type. Arrows move, Enter runs, Esc closes.
  import { tick } from "svelte";
  import { app, roleTitle } from "#lib/state.svelte.js";
  import { displayName } from "#lib/api.js";
  import { folderTree } from "#lib/folders.js";
  import { t } from "#lib/i18n/index.js";
  import Icon from "./Icon.svelte";

  interface Item {
    id: string;
    icon: string;
    label: string;
    hint?: string;
    keys?: string[];
    /** extra words the filter matches (an address, the account) */
    also?: string;
    run: () => void;
    /** keeps the palette open (opens another list) */
    stay?: boolean;
  }
  interface Group {
    name: string;
    items: Item[];
  }

  let query = $state("");
  let active = $state(0);
  /** second step of "Move to folder": the folders of the message's account */
  let moving = $state(app.paletteMode === "move" && !!app.message && !app.multi);
  let input = $state<HTMLInputElement>();
  let list = $state<HTMLElement>();

  const close = () => {
    app.paletteOpen = false;
    app.paletteMode = "all";
  };
  let m = $derived(app.multi ? null : app.message);
  let picked = $derived(app.multi);
  let accounts = $derived(app.accounts.filter((a) => a.hasSecret));
  let multiAccount = $derived(accounts.length > 1);

  function actions(): Item[] {
    const out: Item[] = [];
    if (m) {
      const msg = m;
      out.push(
        { id: "reply", icon: "reply", label: t("Reply"), keys: ["Ctrl", "R"], run: () => app.reply(msg) },
        { id: "replyall", icon: "replyAll", label: t("Reply All"), keys: ["Ctrl", "Shift", "R"], run: () => app.reply(msg, true) },
        { id: "forward", icon: "forward", label: t("Forward"), keys: ["Ctrl", "Shift", "F"], run: () => app.forward(msg) },
        { id: "archive", icon: "archive", label: t("Archive"), keys: ["E"], run: () => app.moveTo(msg, "archive") },
        { id: "move", icon: "folder", label: t("Move to folder…"), keys: ["V"], stay: true, run: () => ((moving = true), (query = ""), (active = 0)) },
        { id: "flag", icon: "flag", label: msg.flagged ? t("Unflag") : t("Flag"), keys: ["L"], run: () => app.toggleFlag(msg) },
        { id: "unread", icon: "envelope", label: t("Mark as unread"), keys: ["U"], run: () => app.toggleSeen(msg) },
        { id: "pdf", icon: "download", label: t("Export as PDF…"), keys: ["Ctrl", "P"], run: () => app.exportPdf([msg]) },
        { id: "delete", icon: "trash", label: t("Delete"), keys: ["Del"], run: () => app.moveTo(msg, "trash") },
      );
    } else if (picked) {
      out.push(
        { id: "archive", icon: "archive", label: t("Archive the selected messages"), keys: ["E"], run: () => app.pickedMoveTo("archive") },
        { id: "read", icon: "envelopeOpen", label: t("Mark the selected messages as read"), keys: ["U"], run: () => app.pickedFlag("seen", true) },
        { id: "pdf", icon: "download", label: t("Export the selected messages as PDF…"), keys: ["Ctrl", "P"], run: () => app.exportPdf(app.pickedMessages) },
        { id: "delete", icon: "trash", label: t("Delete the selected messages"), keys: ["Del"], run: () => app.pickedMoveTo("trash") },
      );
    }
    out.push(
      { id: "compose", icon: "compose", label: t("New message"), keys: ["Ctrl", "N"], run: () => app.compose() },
      { id: "assistant", icon: "sparkles", label: t("Open the assistant"), keys: ["Ctrl", "J"], run: () => (app.aiOpen = true) },
      { id: "search", icon: "search", label: t("Search mail"), keys: ["Ctrl", "F"], run: () => document.querySelector<HTMLInputElement>(".list .sfield input")?.focus() },
      { id: "refresh", icon: "refresh", label: t("Check for new mail"), run: () => app.refreshAll() },
      { id: "sidebar", icon: "sidebar", label: app.sidebar.mini ? t("Show sidebar") : t("Hide sidebar"), keys: ["Ctrl", "B"], run: () => app.toggleSidebar() },
      { id: "settings", icon: "gear", label: t("Settings"), keys: ["Ctrl", ","], run: () => (app.settingsOpen = true) },
    );
    return out;
  }

  function places(): Item[] {
    const out: Item[] = [
      { id: "go-mail", icon: "envelope", label: t("Mail"), keys: ["Ctrl", "1"], run: () => app.setMode("mail") },
      { id: "go-cal", icon: "calendar", label: t("Calendar"), keys: ["Ctrl", "2"], run: () => app.setMode("calendar") },
    ];
    if (multiAccount) out.push({ id: "go-unified", icon: "inbox", label: t("All Inboxes"), hint: app.unreadInbox ? t("{0} unread", app.unreadInbox) : undefined, run: () => (app.setMode("mail"), app.setScope(null)) });
    for (const a of accounts) {
      const tree = folderTree(app.folders[a.id] ?? []);
      for (const { f } of [...tree.favorites, ...tree.others]) {
        const name = f.role ? (roleTitle[f.role] ?? f.name) : f.name;
        out.push({
          id: `go-${a.id}-${f.path}`,
          icon: f.role === "inbox" ? "inbox" : "folder",
          label: multiAccount ? `${a.name || a.email} › ${name}` : name,
          hint: f.unread ? t("{0} unread", f.unread) : undefined,
          also: f.path,
          run: () => (app.setMode("mail"), app.openView({ kind: "folder", account: a.id, path: f.path })),
        });
      }
    }
    return out;
  }

  /** senders of the loaded mail: "all mail from…" */
  function people(): Item[] {
    const seen = new Map<string, string>();
    for (const x of app.messages) {
      const addr = x.from?.address?.toLowerCase();
      if (addr && !seen.has(addr)) seen.set(addr, displayName(x.from));
    }
    return [...seen].map(([addr, name]) => ({
      id: `person-${addr}`,
      icon: "person",
      label: name,
      hint: addr,
      also: addr,
      run: () => {
        app.setMode("mail");
        app.search = addr;
        app.loadMessages();
      },
    }));
  }

  function moveTargets(): Item[] {
    if (!m) return [];
    const msg = m;
    const tree = folderTree(app.folders[msg.account] ?? []);
    return [...tree.favorites, ...tree.others]
      .filter(({ f }) => f.path !== msg.folder)
      .map(({ f }) => ({
        id: `to-${f.path}`,
        icon: f.role === "trash" ? "trash" : f.role === "archive" ? "archive" : "folder",
        label: f.role ? (roleTitle[f.role] ?? f.name) : f.name,
        also: f.path,
        run: () => app.moveToFolder(msg, f.path),
      }));
  }

  const match = (q: string, i: Item) => !q || `${i.label} ${i.hint ?? ""} ${i.also ?? ""}`.toLowerCase().includes(q);

  let groups = $derived.by((): Group[] => {
    const q = query.trim().toLowerCase();
    const all: Group[] = moving
      ? [{ name: t("Move to"), items: moveTargets() }]
      : [
          { name: t("Actions"), items: actions() },
          { name: t("Go to"), items: places() },
          { name: t("People"), items: people() },
        ];
    // without a query, a short list: the palette shows what it can do, typing finds the rest
    const limits: Record<string, number> = q || moving ? {} : { [t("Go to")]: 5, [t("People")]: 3 };
    return all
      .map((g) => ({ ...g, items: g.items.filter((i) => match(q, i)).slice(0, limits[g.name] ?? 50) }))
      .filter((g) => g.items.length);
  });
  let flat = $derived(groups.flatMap((g) => g.items));
  let current = $derived(flat.length ? Math.min(active, flat.length - 1) : 0);

  function run(i: Item) {
    if (!i.stay) close();
    i.run();
    if (i.stay) tick().then(() => input?.focus());
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!flat.length) return;
      active = (current + (e.key === "ArrowDown" ? 1 : flat.length - 1)) % flat.length;
      tick().then(() => list?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" }));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (flat[current]) run(flat[current]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (moving) {
        moving = false;
        query = "";
        active = 0;
      } else close();
    } else if (e.key === "Backspace" && !query && moving) {
      moving = false;
    }
  }

  $effect(() => {
    input?.focus();
  });
</script>

<!-- the backdrop closes on click; the keyboard closes with Esc from the field -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="palette" role="dialog" aria-modal="true" aria-label={t("Command palette")}>
    <div class="top">
      <Icon name="search" size={16} />
      {#if moving}<span class="step">{t("Move to")}</span>{/if}
      <input
        bind:this={input}
        bind:value={query}
        oninput={() => (active = 0)}
        onkeydown={onKey}
        role="combobox"
        aria-expanded="true"
        aria-controls="palette-list"
        aria-activedescendant={flat.length ? `pal-${current}` : undefined}
        aria-label={t("Type a command, folder, or person")}
        placeholder={moving ? t("Folder name") : t("Type a command, folder, or person")}
        spellcheck="false"
        autocomplete="off"
      />
      <button class="close" aria-label={t("Close")} title="Esc" onclick={close}><Icon name="close" size={14} /></button>
    </div>
    <div class="results" id="palette-list" role="listbox" aria-label={t("Results")} bind:this={list}>
      {#each groups as g (g.name)}
        <div class="group" role="presentation">{g.name}</div>
        {#each g.items as i (i.id)}
          {@const n = flat.indexOf(i)}
          <button
            id="pal-{n}"
            class="item"
            class:on={n === current}
            role="option"
            aria-selected={n === current}
            tabindex="-1"
            onmousemove={() => (active = n)}
            onclick={() => run(i)}
          >
            <span class="ico"><Icon name={i.icon} size={15} /></span>
            <span class="label">{i.label}</span>
            {#if i.hint}<span class="hint">{i.hint}</span>{/if}
            {#if i.keys}<span class="keys">{#each i.keys as k (k)}<kbd>{k}</kbd>{/each}</span>{/if}
          </button>
        {/each}
      {:else}
        <div class="none">{t("Nothing matches “{0}”", query)}</div>
      {/each}
    </div>
    <div class="foot">
      <kbd>↑</kbd><kbd>↓</kbd> {t("to move")}
      <span class="gap"></span><kbd>↵</kbd> {t("to run")}
      <span class="gap"></span><kbd>Esc</kbd> {moving ? t("to go back") : t("to close")}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 80;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding-top: 12vh;
    background: var(--scrim);
  }
  .palette {
    width: min(580px, calc(100vw - 48px));
    border-radius: 16px;
    background: var(--raised);
    box-shadow: var(--shadow-sheet);
    overflow: hidden;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 12px 0 16px;
    border-bottom: 1px solid var(--separator);
    color: var(--text-2);
  }
  .step {
    flex: none;
    padding: 2px 8px;
    border-radius: 6px;
    background: var(--accent-soft);
    color: var(--accent-on-soft);
    font-size: 12px;
    font-weight: 500;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 50px;
    border: 0;
    outline: 0;
    background: transparent;
    font-size: 14px;
    color: var(--text);
  }
  input::placeholder {
    color: var(--text-3);
  }
  .close {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: 6px;
  }
  .close:hover {
    background: var(--bg-hover);
    color: var(--text);
  }
  .results {
    max-height: min(440px, 56vh);
    overflow-y: auto;
    padding: 6px;
  }
  .group {
    padding: 8px 10px 6px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-2);
  }
  .item {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 34px;
    padding: 0 10px;
    border-radius: 8px;
    text-align: left;
  }
  .item.on {
    background: var(--raised-selected);
  }
  .item.on::before {
    content: "";
    position: absolute;
    left: 0;
    top: 9px;
    bottom: 9px;
    width: 2px;
    border-radius: 1px;
    background: var(--accent);
  }
  .ico {
    display: flex;
    color: var(--text-2);
  }
  .label {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .hint {
    flex: none;
    max-width: 40%;
    font-size: 12px;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .keys {
    flex: none;
    display: flex;
    gap: 3px;
  }
  .none {
    padding: 28px 10px;
    text-align: center;
    color: var(--text-2);
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 10px 16px;
    border-top: 1px solid var(--separator);
    font-size: 12px;
    color: var(--text-2);
  }
  .gap {
    width: 10px;
  }
</style>

<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { api, msgKey, type InlinePart } from "#lib/api.js";
  import Icon from "./Icon.svelte";
  import { t } from "#lib/i18n/index.js";

  let {
    html,
    text,
    inline = [],
    source = null,
    sender = null,
    verified = false,
    print = false,
    remote = false,
    onrendered,
  }: {
    html: string | null;
    text: string;
    inline?: InlinePart[];
    /** message to ask the inline image bytes from */
    source?: { account: string; folder: string; uid: number } | null;
    /** sender's address: remote content loads by itself if the user trusts it */
    sender?: string | null;
    /** the provider confirmed the sender (AUD-021): the From header alone can be forged */
    verified?: boolean;
    /** copy for a PDF export: no banner, does not touch the open message's state */
    print?: boolean;
    /** remote content allowed anyway (the user loaded it in the reader) */
    remote?: boolean;
    /** print: called once the content and its images are laid out */
    onrendered?: () => void;
  } = $props();

  let allowRemote = $state(false);
  let frame = $state<HTMLIFrameElement>();
  let height = $state(200);

  // every new message starts again with remote content blocked, unless the
  // sender is trusted and the provider confirmed the message comes from them
  let trusted = $derived(app.trustsSender(sender));
  $effect(() => {
    html;
    allowRemote = (trusted && verified) || remote;
  });
  const sourceKey = () => (source ? msgKey(source) : null);
  // plain text: nothing to wait for
  $effect(() => {
    if (print && !html) onrendered?.();
  });

  // Inline images: raw bytes from the backend (ArrayBuffer, no Base64 or
  // atob), one blob: URL per part, revoked when the message changes (AUD-002).
  let blobs = $state.raw(new Map<string, string>());
  let ready = $state(true);
  $effect(() => {
    const parts = inline;
    const src = source;
    if (!parts.length || !src) {
      blobs = new Map();
      ready = true;
      return;
    }
    ready = false;
    let alive = true;
    const made: string[] = [];
    Promise.all(
      parts.map(async (p) => {
        const buf = await api.inlinePart(src.account, src.folder, src.uid, p.cid);
        const url = URL.createObjectURL(new Blob([buf], { type: p.mime }));
        if (alive) made.push(url);
        else URL.revokeObjectURL(url);
        return [p.cid, url] as const;
      }),
    )
      .then((list) => alive && (blobs = new Map(list)))
      .catch(() => alive && (blobs = new Map()))
      .finally(() => alive && (ready = true));
    return () => {
      alive = false;
      made.forEach((u) => URL.revokeObjectURL(u));
    };
  });

  const REMOTE = /^\s*(https?:)?\/\//i;
  const REMOTE_CSS = /url\(\s*["']?\s*(https?:)?\/\/|@import\s+["']?\s*(https?:)?\/\//i;

  const DROP = "script,noscript,base,meta,iframe,frame,frameset,object,embed,applet,portal,link:not([rel~=stylesheet])";

  /**
   * Pre-cleaning (defense in depth: scripts and requests are already blocked by sandbox + CSP).
   * DOMParser creates an inert document: no scripts, no network requests.
   */
  let prepared = $derived.by(() => {
    if (!html) return { body: "", head: "", links: new Map<string, string[]>(), remote: false };
    // a single pass for all cids (before: one copy of the HTML per image)
    const urls = blobs;
    const markup = urls.size ? html.replace(/cid:([^"'\s)<>]+)/g, (m, id: string) => urls.get(id) ?? m) : html;
    const doc = new DOMParser().parseFromString(markup, "text/html");
    doc.querySelectorAll(DROP).forEach((n) => n.remove());
    const links = new Map<string, string[]>();
    let remote = false;
    for (const el of doc.querySelectorAll("*")) {
      const tag = el.tagName;
      // backwards: attributes can be removed without copying the list
      for (let i = el.attributes.length - 1; i >= 0; i--) {
        const attr = el.attributes[i];
        const name = attr.name.toLowerCase();
        const value = attr.value;
        if (name.startsWith("on") || ((name === "href" || name === "src" || name === "action" || name === "formaction") && value.trim().toLowerCase().startsWith("javascript:"))) {
          el.removeAttribute(attr.name);
          continue;
        }
        // content the browser would load by itself (a normal <a href> link does not)
        if (!remote) {
          if (name === "src" || name === "background" || name === "poster") remote = REMOTE.test(value);
          else if (name === "srcset") remote = value.split(",").some((c) => REMOTE.test(c));
          else if ((name === "href" || name === "xlink:href") && tag !== "A" && tag !== "AREA") remote = REMOTE.test(value);
          else if (name === "style") remote = REMOTE_CSS.test(value);
        }
      }
      if (!remote && tag === "STYLE") remote = REMOTE_CSS.test(el.textContent ?? "");
      if (el.tagName === "A" && el.getAttribute("href")) {
        el.setAttribute("target", "_blank");
        el.setAttribute("rel", "noopener noreferrer");
        const href = (el as HTMLAnchorElement).getAttribute("href")!;
        const label = (el.textContent ?? "").trim();
        if (label) links.set(href, [...(links.get(href) ?? []), label]);
      }
    }
    return { body: doc.body?.innerHTML ?? "", head: doc.head?.innerHTML ?? "", links, remote };
  });

  // visible texts of the links of the current message, for the anti-phishing warning
  $effect(() => {
    if (!print) app.linkLabels = prepared.links;
  });

  let srcdoc = $derived.by(() => {
    // wait for the inline images: a single load of the iframe
    if (!html || !ready) return "";
    const img = allowRemote ? "data: blob: https: http:" : "data: blob:";
    return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${img}; style-src 'unsafe-inline'; font-src data:; media-src 'none'; form-action 'none'; base-uri 'none'">
<base target="_blank">
<style>
  html,body{margin:0;padding:0;background:#fff;color:#1d1d1f}
  body{font:14px/1.5 -apple-system,"Inter Variable","Segoe UI",system-ui,sans-serif;padding:4px 2px;overflow-wrap:anywhere}
  img{max-width:100%;height:auto}
  table{max-width:100%}
  blockquote{margin:0 0 0 4px;padding-left:12px;border-left:2px solid #c7c7cc;color:#555}
  a{color:#0068da}
  pre{white-space:pre-wrap}
</style>${prepared.head ?? ""}</head><body>${prepared.body}</body></html>`;
  });

  // In WebKit the parent's listeners do not run in a sandboxed iframe without scripts:
  // the height is measured with ResizeObserver (which works), link clicks go
  // through target=_blank -> on_new_window in Rust -> confirmation in the UI (AUD-004).
  let observer: ResizeObserver | null = null;
  function handleLoad() {
    const doc = frame?.contentDocument;
    if (!doc) return;
    const measure = () => (height = Math.max(80, doc.documentElement.scrollHeight));
    measure();
    observer?.disconnect();
    // at most one measurement per frame (images that load change it often)
    let pending = false;
    observer = new ResizeObserver(() => {
      if (pending) return;
      pending = true;
      requestAnimationFrame(() => {
        pending = false;
        measure();
      });
    });
    observer.observe(doc.documentElement);
    if (print) afterImages(doc).then(() => requestAnimationFrame(() => (measure(), onrendered?.())));
  }

  /** print: waits for the images of the message (at most 8 seconds). Polling:
   *  listeners do not run inside the sandboxed iframe (see above). */
  async function afterImages(doc: Document) {
    for (let waited = 0; waited < 8000 && [...doc.images].some((i) => !i.complete); waited += 100) {
      await new Promise((ok) => setTimeout(ok, 100));
    }
  }
  $effect(() => () => observer?.disconnect());

  // plain text: clickable links, dimmed quotes
  const urlRe = /(https?:\/\/[^\s<>"')\]]+)/g;
  let lines = $derived(text.replace(/\r\n/g, "\n").split("\n"));
  // a single handler for all the links of the plain text
  function onPlainClick(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    app.requestOpenLink(a.getAttribute("href") ?? "");
  }
</script>

{#if html}
  {#if prepared.remote && !allowRemote && !print}
    <div class="banner">
      <Icon name="photo" size={15} />
      <span
        >{trusted
          ? t("Remote content not loaded: your mail provider could not confirm that this message really comes from {0}.", sender ?? "")
          : t("Remote content blocked to protect your privacy.")}</span
      >
      <button
        class="btn"
        onclick={() => {
          allowRemote = true;
          app.remoteLoaded = sourceKey();
        }}>{t("Load")}</button
      >
      {#if sender && verified && !trusted}
        <button
          class="btn"
          title={t("Remote content from {0} will load automatically. You can change this in Settings → General.", sender)}
          onclick={() => {
            app.setTrustedSender(sender, true);
            allowRemote = true;
          }}>{t("Always from this sender")}</button
        >
      {/if}
    </div>
  {/if}
  <div class="paper">
    <iframe
      bind:this={frame}
      title={t("Message content")}
      sandbox="allow-same-origin allow-popups"
      referrerpolicy="no-referrer"
      {srcdoc}
      style:height="{height}px"
      onload={handleLoad}
    ></iframe>
  </div>
{:else}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="plain" onclick={onPlainClick}>
    {#each lines as line}
      <div class:quote={line.startsWith(">")}>
        {#each line.split(urlRe) as part, i}
          {#if i % 2 === 1}
            <a href={part}>{part}</a>
          {:else}{part}{/if}
        {/each}{#if !line}&nbsp;{/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .banner {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
    margin-bottom: 14px;
    border-radius: 9px;
    background: var(--bg-input);
    color: var(--text-2);
    font-size: 12px;
  }
  .banner span {
    flex: 1;
  }
  .banner .btn {
    height: 24px;
    font-size: 12px;
  }
  .paper {
    background: #fff;
    border-radius: 8px;
    padding: 4px 6px;
  }
  iframe {
    display: block;
    width: 100%;
    border: 0;
    background: #fff;
  }
  .plain {
    font-size: 14px;
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
    cursor: text;
  }
  .quote {
    color: var(--text-2);
  }
  a {
    color: var(--accent);
  }
</style>

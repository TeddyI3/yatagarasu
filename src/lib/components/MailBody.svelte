<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { api, msgKey, type InlinePart } from "#lib/api.js";
  import Icon from "./Icon.svelte";
  import { t } from "#lib/i18n/index.js";
  import { answerTheme } from "#lib/prefs.js";
  import { isDesigned, mailLook, mapAttribute, mapCss } from "#lib/mailstyle.js";
  // the interface font, inlined: the email's frame only accepts fonts as data: (CSP)
  import geistLatin from "../../../node_modules/@fontsource-variable/geist/files/geist-latin-wght-normal.woff2?inline";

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
    onready,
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
    /** the message is laid out, at its height (its remote images may still be on their way) */
    onready?: () => void;
  } = $props();

  let allowRemote = $state(false);
  /** the user asked for the sender's own colors (a designed mail, dark theme) */
  let original = $state(false);
  $effect(() => {
    html;
    original = false;
  });
  // the frame has the theme of the rest of the window
  let dark = $derived(app.dark);
  let frame = $state<HTMLIFrameElement>();
  let height = $state(80);
  /** the mail paints a ground of its own: it fills the frame up to rounded corners */
  let ground = $state(false);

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
    if (html) return;
    if (print) onrendered?.();
    onready?.();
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

  /** color attributes of old-style HTML: bgcolor, <font color>, link colors, borders */
  const COLOR_ATTRS = new Set(["bgcolor", "color", "text", "link", "vlink", "alink", "bordercolor"]);

  const DROP = "script,noscript,base,meta,iframe,frame,frameset,object,embed,applet,portal,link:not([rel~=stylesheet])";

  /** dark theme: the mail's own colors are rewritten for it (src/lib/mailstyle.ts) */
  let recolor = $derived(dark && !print && !original);

  /**
   * Pre-cleaning (defense in depth: scripts and requests are already blocked by sandbox + CSP).
   * DOMParser creates an inert document: no scripts, no network requests.
   */
  let prepared = $derived.by(() => {
    const mapping = recolor;
    if (!html) return { open: "<html><body>", body: "", head: "", links: new Map<string, string[]>(), remote: false, look: { background: false, darkText: false } };
    // a single pass for all cids (before: one copy of the HTML per image)
    const urls = blobs;
    const markup = urls.size ? html.replace(/cid:([^"'\s)<>]+)/g, (m, id: string) => urls.get(id) ?? m) : html;
    const doc = new DOMParser().parseFromString(markup, "text/html");
    doc.querySelectorAll(DROP).forEach((n) => n.remove());
    const links = new Map<string, string[]>();
    let remote = false;
    // what carries color, to tell a designed mail from one a person wrote
    const styles: string[] = [];
    const fontColors: string[] = [];
    let bgAttributes = 0;
    for (const el of doc.querySelectorAll("*")) {
      const tag = el.tagName;
      // backwards: attributes can be removed without copying the list
      for (let i = el.attributes.length - 1; i >= 0; i--) {
        const attr = el.attributes[i];
        const name = attr.name.toLowerCase();
        const value = attr.value;
        if (name === "style") {
          styles.push(value);
          if (mapping) el.setAttribute("style", mapCss(value));
        } else if (name === "bgcolor" || name === "background") bgAttributes++;
        else if (name === "color" && tag === "FONT") fontColors.push(value);
        if (mapping && name !== "style" && COLOR_ATTRS.has(name)) el.setAttribute(attr.name, mapAttribute(name, value));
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
      if (tag === "STYLE") {
        let css = el.textContent ?? "";
        // the frame would answer for the system, and the user chose another theme
        if (app.prefs.theme !== "system" && !print) el.textContent = css = answerTheme(css, dark && !original);
        styles.push(css);
        if (!remote) remote = REMOTE_CSS.test(css);
        if (mapping) el.textContent = mapCss(css);
      }
      if (el.tagName === "A" && el.getAttribute("href")) {
        el.setAttribute("target", "_blank");
        el.setAttribute("rel", "noopener noreferrer");
        const href = (el as HTMLAnchorElement).getAttribute("href")!;
        const label = (el.textContent ?? "").trim();
        if (label) links.set(href, [...(links.get(href) ?? []), label]);
      }
    }
    // The theme of the page is ours, whatever the mail declares (":root{color-scheme:light}" is
    // common): if the frame's is not the app's, WebKit puts an opaque sheet, white or black, under it.
    // Style rules lose to the one in srcdoc; an attribute with !important would not.
    doc.documentElement.style.removeProperty("color-scheme");
    // <html> and <body> keep their attributes: a light text may count on the
    // dark ground set there, a right-to-left mail on its direction
    const shell = [doc.documentElement, doc.body].map((el) => (el.cloneNode(false) as HTMLElement).outerHTML.replace(/<\/\w+>$/, ""));
    return { open: shell[0], body: shell[1] + doc.body.innerHTML, head: doc.head.innerHTML, links, remote, look: mailLook({ styles, bgAttributes, fontColors }) };
  });

  // visible texts of the links of the current message, for the anti-phishing warning
  $effect(() => {
    if (!print) app.linkLabels = prepared.links;
  });

  /** height of the frame's sideways scrollbar */
  const SCROLLBAR = 10;
  /** a mail wider than the reader is shrunk to fit down to this scale; past it, it scrolls sideways */
  const SMALLEST = 0.7;

  /** a PDF export keeps a light paper; on screen the mail takes the app's theme */
  let paper = $derived(print);
  let designed = $derived(isDesigned(prepared.look));

  let srcdoc = $derived.by(() => {
    if (!html) return "";
    const scheme = !paper && !original && dark ? "dark" : "light";
    // wait for the inline images: a single load of the iframe. The empty frame
    // declares its theme too, or it would show as a white sheet meanwhile.
    if (!ready) return `<!doctype html><html style="color-scheme:${scheme}">`;
    const img = allowRemote ? "data: blob: https: http:" : "data: blob:";
    // the app's colors, read from its variables (they change with the theme)
    const css = getComputedStyle(document.documentElement);
    const v = (name: string, fallback: string) => css.getPropertyValue(name).trim() || fallback;
    const c = paper || original
      ? { fg: "#1d1d1f", muted: "#555", line: "#c7c7cc", link: "#0057b8" }
      : { fg: v("--text", "#1d1d1f"), muted: v("--text-2", "#555"), line: v("--separator-strong", "#c7c7cc"), link: v("--accent-text", "#0057b8") };
    // no background here: the card or the paper shows through, unless the mail sets its own
    return `<!doctype html>${prepared.open}<head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${img}; style-src 'unsafe-inline'; font-src data:; media-src 'none'; form-action 'none'; base-uri 'none'">
<base target="_blank">
<style>
  @font-face{font-family:"Geist";font-weight:100 900;font-display:block;src:url(${geistLatin}) format("woff2-variations")}
  html{overflow-y:hidden}
  html:root:root{color-scheme:${scheme}!important}
  html:root,html:root>body{height:auto!important;min-height:0!important;max-height:none!important}
  html,body{margin:0;padding:0;color:${c.fg}}
  body{font:14px/22px "Geist",-apple-system,"Segoe UI",system-ui,sans-serif;padding:4px 2px;overflow-wrap:anywhere}
  :where([data-ground]) body{padding:12px 14px}
  img{max-width:100%;height:auto}
  table{max-width:100%}
  blockquote{margin:0 0 0 4px;padding-left:12px;border-left:2px solid ${c.line};color:${c.muted}}
  a{color:${c.link}}
  hr{border:0;border-top:1px solid ${c.line}}
  pre{white-space:pre-wrap}
  ::-webkit-scrollbar{height:${SCROLLBAR}px}
  ::-webkit-scrollbar-track{background:transparent}
  ::-webkit-scrollbar-thumb{background:${c.line} padding-box;border:3px solid transparent;border-radius:${SCROLLBAR}px}
</style>${prepared.head}</head>${prepared.body}</body></html>`;
  });

  // An email has no window of its own. A height taken from it ("100vh", or 100% on the body, see
  // the style above) would be the frame's, which follows the email's, which follows the frame's…
  // and the message would grow for ever. The content decides; elsewhere the units count as in a
  // window 600 px high.
  const HAS_WINDOW_UNIT = /\d[dsl]?v(?:h|b|min|max)\b/i;
  const WINDOW_UNIT = /(^|[^\d.])([\d.]+)[dsl]?v(?:h|b|min|max)\b/gi;
  function forgetWindow(doc: Document) {
    const fix = (style: CSSStyleDeclaration) => {
      for (const name of Array.from({ length: style.length }, (_, i) => style[i])) {
        const value = style.getPropertyValue(name);
        const free = value.replace(WINDOW_UNIT, (_, before: string, n: string) => `${before}${Number(n) * 6}px`);
        if (free === value) continue;
        if (/^(min-|max-)?(height|block-size)$/.test(name)) style.removeProperty(name);
        else style.setProperty(name, free, style.getPropertyPriority(name));
      }
    };
    const walk = (rules: CSSRuleList) => {
      for (const rule of rules) {
        if ("style" in rule) fix(rule.style as CSSStyleDeclaration);
        if ("cssRules" in rule) walk(rule.cssRules as CSSRuleList);
      }
    };
    for (const sheet of doc.styleSheets) walk(sheet.cssRules);
    for (const el of doc.querySelectorAll<HTMLElement>("[style]")) if (HAS_WINDOW_UNIT.test(el.getAttribute("style")!)) fix(el.style);
  }

  // In WebKit the parent's listeners do not run in a sandboxed iframe without scripts:
  // the height is measured with ResizeObserver (which works), link clicks go
  // through target=_blank -> on_new_window in Rust -> confirmation in the UI (AUD-004).
  let observer: ResizeObserver | null = null;
  function handleLoad() {
    const view = frame?.contentWindow;
    const doc = frame?.contentDocument;
    if (!view || !doc?.body) return;
    const root = doc.documentElement;
    if (HAS_WINDOW_UNIT.test(html!)) forgetWindow(doc);
    ground = [doc.body, root].some((el) => !/^(transparent|rgba\(.*, 0\)|rgb\(255, 255, 255\))$/.test(view.getComputedStyle(el).backgroundColor));
    root.toggleAttribute("data-ground", ground);
    let width = 0;
    /** how far down goes what is outside the flow (absolute positions), at this width */
    let outside = 0;
    const measure = () => {
      if (!frame) return;
      // The size of the content itself: `scrollHeight` is never less than the
      // frame, which WebKit resizes only at the next paint, so with it alone the
      // frame would not shrink for a shorter mail.
      doc.body.style.zoom = "";
      let wide = root.scrollWidth;
      // what sticks out covers the margin on that side: give it back
      if (wide > root.clientWidth) wide += parseFloat(view.getComputedStyle(doc.body).paddingRight) || 0;
      if (wide > root.clientWidth) doc.body.style.zoom = String(Math.max(SMALLEST, Math.floor((root.clientWidth / wide) * 1000) / 1000));
      if (root.clientWidth !== width) [width, outside] = [root.clientWidth, 0];
      const flow = root.offsetHeight;
      if (root.scrollHeight > Math.max(root.clientHeight, flow)) outside = root.scrollHeight;
      height = Math.max(24, flow, outside) + (root.scrollWidth > root.clientWidth ? SCROLLBAR : 0);
    };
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
    observer.observe(root);
    // not the empty page that waits for the inline images
    if (doc.querySelector("meta")) onready?.();
    if (print) afterImages(doc).then(() => requestAnimationFrame(() => (measure(), onrendered?.())));
  }

  /** print: waits for the images of the message (at most 8 seconds). Polling:
   *  listeners do not run inside the sandboxed iframe (see above). */
  async function afterImages(doc: Document) {
    for (let waited = 0; waited < 8000 && [...doc.images].some((i) => !i.complete); waited += 100) {
      await new Promise((ok) => setTimeout(ok, 100));
    }
  }
  // another page is about to load in the frame (handleLoad watches it again), or the message goes
  $effect.pre(() => {
    srcdoc;
    return () => observer?.disconnect();
  });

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
  {#if designed && dark && !print}
    <div class="colors">
      <button class="tb-btn" onclick={() => (original = !original)} title={original ? t("Show the message in the app's colors") : t("Show the colors the sender chose")}>
        <Icon name="palette" size={13} />{original ? t("Match theme") : t("Original colors")}
      </button>
    </div>
  {/if}
  <div class="frame" class:paper class:original class:ground>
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
    background: var(--bg-selected-muted);
    color: var(--text);
    font-size: 12px;
  }
  .banner span {
    flex: 1;
  }
  .banner .btn {
    height: 24px;
    font-size: 12px;
  }
  .colors {
    display: flex;
    justify-content: flex-end;
    margin: -6px 0 6px;
  }
  .colors .tb-btn {
    height: 24px;
    font-size: 12px;
    font-weight: 500;
  }
  /* the sender's own colors, or a PDF export: on a light paper of their own */
  .frame.original,
  .frame.paper {
    background: #fff;
    border-radius: 8px;
    padding: 12px 14px;
  }
  .frame.ground {
    border-radius: 8px;
    padding: 0;
    overflow: hidden;
  }
  iframe {
    display: block;
    width: 100%;
    border: 0;
    background: transparent;
  }
  .paper iframe,
  .original iframe {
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
    color: var(--accent-text);
  }
</style>

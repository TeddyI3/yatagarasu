<script lang="ts">
  // One message as it appears in an exported PDF: header and body, light
  // colors whatever the theme. Shown only while printing (see print.ts).
  import { app } from "#lib/state.svelte.js";
  import { msgKey, type Contact, type FullMessage } from "#lib/api.js";
  import { fileSize, longDate, safeName } from "#lib/format.js";
  import MailBody from "./MailBody.svelte";
  import { t } from "#lib/i18n/index.js";

  let { m, onrendered }: { m: FullMessage; onrendered: () => void } = $props();

  const who = (c: Contact) => (c.name ? `${c.name} <${c.address}>` : c.address);
  const list = (cs: Contact[]) => cs.map(who).join(", ");
</script>

<article class="print-msg">
  <h1>{m.subject || t("(no subject)")}</h1>
  <table>
    <tbody>
      <tr><th>{t("From:")}</th><td>{m.from ? who(m.from) : ""}</td></tr>
      <tr><th>{t("To:")}</th><td>{list(m.to)}</td></tr>
      {#if m.cc.length}<tr><th>Cc:</th><td>{list(m.cc)}</td></tr>{/if}
      <tr><th>{t("Date:")}</th><td>{longDate(m.date)}</td></tr>
      {#if m.attachments.length}
        <tr><th>{t("Attachments:")}</th><td>{m.attachments.map((a) => `${safeName(a.name)} (${fileSize(a.size)})`).join(", ")}</td></tr>
      {/if}
    </tbody>
  </table>
  <div class="body">
    <MailBody
      print
      html={m.html}
      text={m.text}
      inline={m.inline}
      source={{ account: m.account, folder: m.folder, uid: m.uid }}
      sender={m.from?.address ?? null}
      verified={m.senderVerified}
      remote={app.remoteLoaded === msgKey(m)}
      {onrendered}
    />
  </div>
</article>

<style>
  .print-msg {
    color: #1d1d1f;
    background: #fff;
    font: 13px/1.45 -apple-system, "Inter Variable", "Segoe UI", system-ui, sans-serif;
  }
  .print-msg + :global(.print-msg) {
    break-before: page;
  }
  h1 {
    font-size: 18px;
    margin: 0 0 10px;
  }
  table {
    border-collapse: collapse;
    margin-bottom: 12px;
    width: 100%;
  }
  th {
    text-align: left;
    vertical-align: top;
    color: #6e6e73;
    font-weight: 500;
    padding: 1px 10px 1px 0;
    white-space: nowrap;
    width: 1%;
  }
  td {
    padding: 1px 0;
    overflow-wrap: anywhere;
  }
  .body {
    border-top: 1px solid #d2d2d7;
    padding-top: 10px;
  }
</style>

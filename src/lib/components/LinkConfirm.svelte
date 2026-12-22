<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { api, errorText } from "#lib/api.js";
  import { inFront, modal } from "#lib/dialog.js";
  import { press } from "#lib/keys.js";
  import { t } from "#lib/i18n/index.js";
  import Icon from "./Icon.svelte";

  let link = $derived(app.pendingLink!);
  let danger = $derived(link.warnings.length > 0);
  let openBtn = $state<HTMLButtonElement>();
  let cancelBtn = $state<HTMLButtonElement>();
  let sheet = $state<HTMLElement>();

  $effect(() => {
    // with warnings the default button becomes "Cancel"
    (danger ? cancelBtn : openBtn)?.focus();
  });

  function close() {
    app.pendingLink = null;
  }
  function open() {
    api.openLink(link.url).catch((e) => app.notify(errorText(e), "error"));
    close();
  }
  function copy() {
    navigator.clipboard.writeText(link.url);
    app.notify(t("Link copied"));
    close();
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && press(e) && inFront(sheet) && close()} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="sheet" bind:this={sheet} use:modal role={danger ? "alertdialog" : "dialog"} aria-modal="true" aria-label={t("Open link")} aria-describedby="link-host link-why">
    <div class="icon" class:danger><Icon name={danger ? "junk" : "forward"} size={22} /></div>
    <h2>{danger ? t("This link may be deceptive") : t("Open the link in the browser?")}</h2>
    <p class="host" id="link-host">{link.host}</p>
    <p class="url">{link.url}</p>
    {#if danger}
      <ul id="link-why">
        {#each link.warnings as w}<li>{w}</li>{/each}
      </ul>
    {/if}
    <div class="actions">
      <button class="btn" onclick={copy}><Icon name="copy" size={13} /> {t("Copy")}</button>
      <span class="spacer"></span>
      <button class="btn" bind:this={cancelBtn} onclick={close}>{t("Cancel")}</button>
      <button bind:this={openBtn} class="btn" class:primary={!danger} class:danger onclick={open}>
        {danger ? t("Open anyway") : t("Open")}
      </button>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    display: grid;
    place-items: center;
    z-index: 70;
  }
  .sheet {
    width: min(440px, calc(100vw - 60px));
    padding: 22px 22px 16px;
    border-radius: 12px;
    background: var(--bg-elevated);
    box-shadow: var(--shadow-sheet);
    text-align: center;
    animation: pop 0.2s cubic-bezier(0.2, 0.9, 0.3, 1.15);
  }
  @keyframes pop {
    from {
      transform: scale(0.96);
      opacity: 0;
    }
  }
  .icon {
    width: 44px;
    height: 44px;
    margin: 0 auto 10px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--accent-soft);
    color: var(--accent-on-soft);
  }
  .icon.danger {
    background: var(--danger-soft);
    color: var(--danger);
  }
  h2 {
    margin: 0 0 8px;
    font-size: 14px;
  }
  .host {
    margin: 0;
    font-size: 17px;
    font-weight: 700;
    overflow-wrap: anywhere;
  }
  .url {
    margin: 4px 0 0;
    font: 12px/17px var(--font-mono);
    color: var(--text-2);
    overflow-wrap: anywhere;
    max-height: 72px;
    overflow: auto;
    user-select: text;
    -webkit-user-select: text;
  }
  ul {
    text-align: left;
    margin: 12px 0 0;
    padding: 10px 12px 10px 28px;
    border-radius: 8px;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 12.5px;
  }
  .actions {
    display: flex;
    gap: 8px;
    margin-top: 18px;
  }
  .spacer {
    flex: 1;
  }
</style>

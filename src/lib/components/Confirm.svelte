<script lang="ts">
  // The question asked with `app.ask`: what is about to happen, Cancel, and a
  // button that names the action. Cancel has the focus if there is no way back.
  import { app } from "#lib/state.svelte.js";
  import { inFront, modal } from "#lib/dialog.js";
  import { press } from "#lib/keys.js";
  import { t } from "#lib/i18n/index.js";

  const q = app.question!;
  let sheet = $state<HTMLElement>();
  let no = $state<HTMLButtonElement>();
  let yes = $state<HTMLButtonElement>();

  $effect(() => (q.danger ? no : yes)?.focus());

  function onKey(e: KeyboardEvent) {
    if (e.key !== "Escape" || !press(e) || !inFront(sheet)) return;
    e.preventDefault();
    q.answer(false);
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && q.answer(false)}>
  <div class="sheet" bind:this={sheet} use:modal role="alertdialog" aria-modal="true" aria-labelledby="ask-title" aria-describedby="ask-text">
    <h2 id="ask-title">{q.title}</h2>
    {#if q.text}<p id="ask-text">{q.text}</p>{/if}
    <div class="actions">
      <button class="btn" bind:this={no} onclick={() => q.answer(false)}>{q.cancel ?? t("Cancel")}</button>
      <button class="btn" class:primary={!q.danger} class:danger={q.danger} bind:this={yes} onclick={() => q.answer(true)}>{q.ok}</button>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 95;
    display: grid;
    place-items: center;
    background: var(--scrim);
  }
  .sheet {
    width: min(420px, calc(100vw - 60px));
    max-height: calc(100vh - 60px);
    overflow-y: auto;
    padding: 20px 22px 16px;
    border-radius: 12px;
    background: var(--bg-elevated);
    box-shadow: var(--shadow-sheet);
    animation: pop 0.2s cubic-bezier(0.2, 0.9, 0.3, 1.15);
  }
  @keyframes pop {
    from {
      transform: scale(0.96);
      opacity: 0;
    }
  }
  h2 {
    margin: 0;
    font-size: 15px;
    line-height: 21px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  p {
    margin: 8px 0 0;
    color: var(--text-2);
    white-space: pre-line;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }
</style>

<script lang="ts">
  // In place of the assistant when it cannot work: why, and what to do about it.
  // It never suggests that something is connected when it is not (issue #11).
  import { onMount } from "svelte";
  import { app } from "#lib/state.svelte.js";
  import { api } from "#lib/api.js";
  import type { AiReport } from "#lib/aistate.js";
  import Icon from "./Icon.svelte";
  import { t } from "#lib/i18n/index.js";

  let { report, compact = false }: { report: AiReport; /** one line, for the composer */ compact?: boolean } = $props();

  let name = $derived(report.provider?.name || report.provider?.command || t("The AI provider"));

  // programs already on the computer: named here, added only in the settings
  let found = $state<string[]>([]);
  $effect(() => {
    if (report.state !== "unconfigured" || compact) return;
    api.aiPresets().then((list) => (found = list.filter((p) => p.installed).map((p) => p.name))).catch(() => {});
  });

  let checking = $state(false);
  async function again() {
    checking = true;
    await app.checkAi();
    checking = false;
  }
  // the program is installed from another window: look again when this one comes back
  onMount(() => {
    const look = () => {
      if (report.provider?.kind !== "command") return; // a service is asked only when the user wants
      app.checkAi();
    };
    window.addEventListener("focus", look);
    return () => window.removeEventListener("focus", look);
  });
</script>

{#if compact}
  <div class="line" role="status">
    <Icon name="sparkles" size={13} />
    <span>{report.state === "unconfigured" ? t("No AI is set up yet.") : `${name}: ${report.problem ?? ""}`}</span>
    {#if report.state !== "unconfigured"}<button class="btn small" disabled={checking} onclick={again}>{t("Check again")}</button>{/if}
    <button class="btn small" onclick={() => app.openAiSettings()}>{report.state === "unconfigured" ? t("Set up…") : t("AI settings")}</button>
  </div>
{:else if report.state === "checking"}
  <div class="setup" role="status"><div class="spinner"></div>{#if report.provider && report.provider.kind !== "command"}<p>{t("Connecting to {0}…", name)}</p>{/if}</div>
{:else}
  <div class="setup">
    <span class="mark" class:off={report.state !== "unconfigured"}><Icon name={report.state === "unconfigured" ? "sparkles" : "junk"} size={22} /></span>
    {#if report.state === "unconfigured"}
      <h2>{t("The assistant is not set up")}</h2>
      <p>{t("It can summarize a message, draft a reply, answer questions about it and sort the list. To do so it needs an AI provider, which you choose.")}</p>
      <ul>
        <li>{t("A service, with your API key: Anthropic, OpenAI, Google Gemini, or any that is compatible with OpenAI.")}</li>
        <li>{t("A program on this computer, such as Claude Code, Codex or Ollama.")}</li>
      </ul>
      <p>{t("None is connected now, and no email goes to an AI until you set one up.")}</p>
      {#if found.length}<p class="found"><Icon name="check" size={13} stroke={2} /> <span>{t("Found on this computer: {0}", found.join(", "))}</span></p>{/if}
      <button class="btn primary" onclick={() => app.openAiSettings()}>{t("Set up the assistant")}</button>
      <p class="note">{t("API keys stay in the system keyring. Programs use their own sign-in.")}</p>
    {:else}
      <h2>{report.state === "incomplete" ? t("{0} is not set up completely", name) : t("{0} cannot be used now", name)}</h2>
      <p class="problem">{report.problem}</p>
      {#if report.toFix}
        <p>{t("Put it right in the settings, then come back here.")}</p>
        <div class="row">
          <button class="btn primary" onclick={() => app.openAiSettings()}>{t("Open the AI settings")}</button>
          {#if report.state !== "incomplete"}<button class="btn" disabled={checking} onclick={again}>{t("Check again")}</button>{/if}
        </div>
      {:else}
        <p>{t("Once it is fixed, press “Check again”. You can also choose another provider in the settings.")}</p>
        <div class="row">
          <button class="btn primary" disabled={checking} onclick={again}>{t("Check again")}</button>
          <button class="btn" onclick={() => app.openAiSettings()}>{t("Open the AI settings")}</button>
        </div>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .setup {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 6px;
    color: var(--text-2);
  }
  .mark {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 12px;
    background: var(--accent-soft);
    color: var(--accent-on-soft);
  }
  .mark.off {
    background: var(--bg-selected-muted);
    color: var(--warning);
  }
  h2 {
    margin: 4px 0 0;
    font-size: 15px;
    line-height: 20px;
    font-weight: 600;
    color: var(--text);
  }
  p,
  ul {
    margin: 0;
  }
  ul {
    padding-left: 18px;
  }
  li + li {
    margin-top: 4px;
  }
  .found {
    display: flex;
    gap: 6px;
    color: var(--text);
  }
  .found :global(svg) {
    flex: none;
    margin-top: 3px;
    color: var(--success);
  }
  .problem {
    color: var(--text);
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .note {
    font-size: 12px;
    line-height: 17px;
    color: var(--text-3);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .line {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--text-2);
  }
  .line span {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
</style>

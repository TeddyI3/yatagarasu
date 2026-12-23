<script lang="ts">
  // Fields of an AI service (Settings → Assistant): only those it needs. The key is written here
  // and never read back: the backend tells only that there is one.
  import { api, errorText, type AiProvider, type AiService } from "#lib/api.js";
  import { app } from "#lib/state.svelte.js";
  import { t } from "#lib/i18n/index.js";

  let {
    p,
    service,
    stored,
    typed = $bindable(),
    save,
  }: {
    p: AiProvider;
    service: AiService;
    /** a key is stored, and is for this address */
    stored: boolean;
    /** the key typed now; "" = forget the stored one */
    typed: string | undefined;
    /** saves the settings, so that the service can be asked */
    save: () => Promise<boolean>;
  } = $props();

  let models = $state<string[] | null>(null);
  let loading = $state(false);
  let problem = $state("");
  let askable = $derived((!service.customAddress || !!p.endpoint.trim()) && (!service.needsKey || !!typed || (stored && typed !== "")));

  async function load() {
    loading = true;
    problem = "";
    try {
      if (!(await save())) return;
      models = await api.aiModels(p.id);
      if (!models.length) problem = t("The service gave no list: write the name of the model.");
      else if (models.length === 1 && !p.model) p.model = models[0];
    } catch (e) {
      models = null;
      problem = errorText(e);
    } finally {
      loading = false;
    }
  }
</script>

{#if service.customAddress}
  <input class="field mono" bind:value={p.endpoint} aria-label={t("Address")} placeholder={t("Address, e.g. https://openrouter.ai/api/v1 or http://localhost:11434/v1")} spellcheck="false" />
{/if}
<div class="line">
  <input
    class="field mono"
    type="password"
    autocomplete="off"
    value={typed ?? ""}
    oninput={(e) => (typed = e.currentTarget.value || undefined)}
    aria-label={t("API key")}
    placeholder={typed === "" ? t("The stored key is forgotten when you save") : stored ? t("Key stored: type another one to replace it") : service.needsKey ? t("API key") : t("API key (if the service asks for one)")}
    spellcheck="false"
  />
  {#if stored && typed !== ""}
    <button class="btn small" onclick={() => (typed = "")}>{t("Forget key")}</button>
  {:else if service.keyPage && !stored}
    <button class="btn small" onclick={() => api.openLink(service.keyPage!).catch((e) => app.notify(errorText(e), "error"))}>{t("Get a key")}</button>
  {/if}
</div>
{#if p.hasKey && !stored}
  <p class="note">{t("The stored key was for the earlier address: type the key of this one.")}</p>
{:else if p.keyFallback && stored}
  <p class="note">{t("The system keyring is not available: the key is in the configuration file, readable only by your user.")}</p>
{/if}
<div class="line">
  <input class="field mono" bind:value={p.model} aria-label={t("Model")} placeholder={t("Model")} spellcheck="false" />
  <button class="btn small" disabled={!askable || loading} title={t("Saves the provider, then asks the service which models it has")} onclick={load}>
    {#if loading}<div class="spinner"></div>{/if}
    {t("Load models")}
  </button>
</div>
{#if models?.length}
  <select class="field" aria-label={t("Models of {0}", p.name)} value={models.includes(p.model) ? p.model : ""} onchange={(e) => e.currentTarget.value && (p.model = e.currentTarget.value)}>
    <option value="">{t("Choose a model…")}</option>
    {#each models as m (m)}<option value={m}>{m}</option>{/each}
  </select>
{/if}
{#if problem}<p class="note bad" role="alert">{problem}</p>{/if}

<style>
  .line {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .line .field {
    flex: 1;
    min-width: 0;
  }
  .field {
    background: var(--bg-elevated);
  }
  .btn.small {
    height: 26px;
    padding: 0 10px;
    flex-shrink: 0;
  }
  .note {
    margin: 0;
    font-size: 12px;
    color: var(--text-2);
  }
  .note.bad {
    color: var(--danger);
  }
</style>

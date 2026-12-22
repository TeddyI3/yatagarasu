<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "#lib/state.svelte.js";
  import { errorText } from "#lib/api.js";
  import { cal, hm, parseYmd, ymd } from "#lib/calendar.svelte.js";
  import { inFront, modal } from "#lib/dialog.js";
  import { press } from "#lib/keys.js";
  import Icon from "./Icon.svelte";
  import { t } from "#lib/i18n/index.js";

  const ed = cal.editing!;
  const existing = ed.event;
  const d = ed.draft;

  let title = $state(d.title);
  let location = $state(d.location);
  let notes = $state(d.notes);
  let allDay = $state(d.allDay);
  let calendarUrl = $state(ed.calendar);
  let sDate = $state(d.start.slice(0, 10));
  let sTime = $state(d.start.slice(11, 16) || "09:00");
  let eDate = $state(d.end.slice(0, 10));
  let eTime = $state(d.end.slice(11, 16) || "10:00");
  /** null = recurrence unchanged (existing events) */
  let repeat = $state<string | null>(d.repeat);
  let saving = $state(false);
  let error = $state("");
  let titleInput = $state<HTMLInputElement>();
  let sheet = $state<HTMLElement>();

  onMount(() => titleInput?.focus());

  const now = () => JSON.stringify([title, location, notes, allDay, calendarUrl, sDate, sTime, eDate, eTime, repeat]);
  const opened = now();

  const toDate = (date: string, time: string) => {
    const base = parseYmd(date);
    const [h, m] = time.split(":").map(Number);
    return new Date(base.getFullYear(), base.getMonth(), base.getDate(), h || 0, m || 0);
  };

  // moving the start keeps the duration, as in Apple Calendar
  let prevStart = toDate(d.start.slice(0, 10), d.start.slice(11, 16) || "09:00").getTime();
  function startChanged() {
    const s = toDate(sDate, sTime);
    if (Number.isNaN(s.getTime())) return;
    const end = toDate(eDate, eTime);
    const moved = new Date(end.getTime() + (s.getTime() - prevStart));
    if (!Number.isNaN(moved.getTime())) {
      eDate = ymd(moved);
      eTime = hm(moved);
    }
    prevStart = s.getTime();
  }

  let invalid = $derived.by(() => {
    const s = allDay ? parseYmd(sDate) : toDate(sDate, sTime);
    const e = allDay ? parseYmd(eDate) : toDate(eDate, eTime);
    if (Number.isNaN(s.getTime()) || Number.isNaN(e.getTime())) return t("Invalid date");
    if (e < s) return t("The end is before the start");
    return "";
  });

  let calendars = $derived(existing ? cal.calendars.filter((c) => c.url === calendarUrl) : cal.writable);

  async function save() {
    if (invalid || saving) return;
    saving = true;
    error = "";
    try {
      await cal.save({
        event: existing,
        calendar: calendarUrl,
        draft: {
          title: title.trim() || t("New event"),
          location,
          notes,
          allDay,
          start: allDay ? sDate : `${sDate}T${sTime}`,
          end: allDay ? eDate : `${eDate}T${eTime}`,
          repeat,
        },
      });
    } catch (e) {
      error = errorText(e);
    } finally {
      saving = false;
    }
  }

  async function close() {
    if (saving) return;
    if (now() !== opened) {
      const ok = await app.ask({
        title: existing ? t("Discard the changes?") : t("Discard this event?"),
        text: existing ? t("What you changed in “{0}” is not saved yet.", existing.title) : t("The new event is not saved yet."),
        ok: t("Discard"),
        cancel: t("Keep editing"),
        danger: true,
      });
      if (!ok) return;
    }
    cal.editing = null;
  }

  function onKey(e: KeyboardEvent) {
    if (e.defaultPrevented || !inFront(sheet)) return;
    const how = press(e);
    if (!how) return;
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && how === "command") {
      e.preventDefault();
      save();
    }
  }

  function accountLabel(id: string) {
    const a = app.account(id);
    return a ? a.name || a.email : id;
  }

  // all day ↔ time: consistent dates
  function toggleAllDay() {
    if (!allDay && eDate < sDate) eDate = sDate;
    if (allDay && sDate === eDate && eTime <= sTime) {
      const s = toDate(sDate, sTime);
      const e = new Date(s.getTime() + 3_600_000);
      eDate = ymd(e);
      eTime = hm(e);
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="sheet" bind:this={sheet} use:modal role="dialog" aria-modal="true" aria-label={existing ? t("Edit event") : t("New event")}>
    <form
      onsubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <input class="title-input" bind:this={titleInput} bind:value={title} placeholder={t("New event")} aria-label={t("Title")} />

      <div class="grid">
        <span class="k">{t("Calendar")}</span>
        <select class="field" bind:value={calendarUrl} disabled={!!existing} aria-label={t("Calendar")}>
          {#each calendars as c (c.url)}
            <option value={c.url}>{c.name} — {accountLabel(c.account)}</option>
          {/each}
        </select>

        <span class="k"></span>
        <label class="check">
          <input type="checkbox" bind:checked={allDay} onchange={toggleAllDay} /> {t("All day")}
        </label>

        <span class="k">{t("Start")}</span>
        <div class="when">
          <input class="field" type="date" bind:value={sDate} onchange={startChanged} aria-label={t("Start date")} />
          {#if !allDay}<input class="field time" type="time" bind:value={sTime} onchange={startChanged} aria-label={t("Start time")} />{/if}
        </div>

        <span class="k">{t("End")}</span>
        <div class="when">
          <input class="field" type="date" bind:value={eDate} aria-label={t("End date")} />
          {#if !allDay}<input class="field time" type="time" bind:value={eTime} aria-label={t("End time")} />{/if}
        </div>

        <span class="k">{t("Repeat")}</span>
        <select class="field" bind:value={repeat} aria-label={t("Repeat")}>
          {#if existing?.recurring}<option value={null}>{t("As now (existing series)")}</option>{/if}
          {#if existing && !existing.recurring}<option value={null}>{t("Never")}</option>{:else}<option value="">{t("Never")}</option>{/if}
          <option value="DAILY">{t("Every day")}</option>
          <option value="WEEKLY">{t("Every week")}</option>
          <option value="MONTHLY">{t("Every month")}</option>
          <option value="YEARLY">{t("Every year")}</option>
          {#if existing?.recurring}<option value="">{t("Stop repeating")}</option>{/if}
        </select>

        <span class="k">{t("Location")}</span>
        <input class="field" bind:value={location} placeholder={t("Add a location")} aria-label={t("Location")} />

        <span class="k top">{t("Notes")}</span>
        <textarea class="field notes" bind:value={notes} placeholder={t("Add notes")} aria-label={t("Notes")}></textarea>
      </div>

      {#if existing?.recurring}
        <p class="hint"><Icon name="repeat" size={12} /> {t("Changes apply to the whole series.")}</p>
      {/if}
      {#if invalid || error}<p class="error" role="alert">{error || invalid}</p>{/if}

      <footer class="actions">
        {#if existing}
          <button type="button" class="btn danger" onclick={() => cal.askRemove(existing, existing.recurring)} title={existing.recurring ? t("Delete only this occurrence") : t("Delete")}>
            <Icon name="trash" size={13} /> {existing.recurring ? t("Delete this one") : t("Delete")}
          </button>
        {/if}
        <span class="spacer"></span>
        <button type="button" class="btn" onclick={close}>{t("Cancel")}</button>
        <button type="submit" class="btn primary" disabled={!!invalid || saving}>{saving ? t("Saving…") : t("Save")}</button>
      </footer>
    </form>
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
    width: min(480px, calc(100vw - 60px));
    max-height: calc(100vh - 60px);
    overflow-y: auto;
    padding: 18px 20px 16px;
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
  .title-input {
    width: 100%;
    border: 0;
    outline: none;
    background: none;
    font-size: 19px;
    font-weight: 700;
    padding: 2px 0 12px;
    margin-bottom: 12px;
    border-bottom: 0.5px solid var(--separator);
  }
  .grid {
    display: grid;
    grid-template-columns: 84px 1fr;
    gap: 9px 10px;
    align-items: center;
  }
  .k {
    font-size: 12px;
    color: var(--text-2);
    text-align: right;
  }
  .k.top {
    align-self: start;
    padding-top: 7px;
  }
  .when {
    display: flex;
    gap: 6px;
  }
  .when .field {
    flex: 1;
  }
  .when .time {
    flex: 0 0 110px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
  }
  .notes {
    height: 78px;
    padding: 7px 10px;
    resize: vertical;
  }
  select.field {
    padding-right: 6px;
  }
  .hint {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 12px 0 0;
    font-size: 12px;
    color: var(--text-2);
  }
  .error {
    margin: 10px 0 0;
    font-size: 12px;
    color: var(--danger);
    white-space: pre-wrap;
  }
  .actions {
    display: flex;
    gap: 8px;
    margin-top: 16px;
  }
  .spacer {
    flex: 1;
  }
</style>

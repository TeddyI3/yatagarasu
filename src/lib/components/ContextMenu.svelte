<script lang="ts" module>
  export type MenuItem =
    | "sep"
    | {
        label: string;
        icon?: string;
        /** color swatch shown in place of the icon */
        color?: string;
        /** check mark next to the label */
        checked?: boolean;
        hint?: string;
        danger?: boolean;
        disabled?: boolean;
        action?: () => void;
        /** submenu items (e.g. "Move to") */
        items?: MenuItem[];
      };
</script>

<script lang="ts">
  // Menu of a right click or of a button. Keys: arrows, Home, End and the first
  // letter move, → and Enter open a submenu, ← goes back, Esc and Tab close.
  import { onMount, tick } from "svelte";
  import { layer } from "#lib/dialog.js";
  import { isTab, press } from "#lib/keys.js";
  import { app } from "#lib/state.svelte.js";
  import Icon from "./Icon.svelte";
  import Self from "./ContextMenu.svelte";

  let {
    x,
    y,
    items,
    onclose,
    sub = false,
    back = 0,
    onenter,
  }: {
    x: number;
    y: number;
    items: MenuItem[];
    onclose: () => void;
    sub?: boolean;
    /** for a submenu: left edge of the parent item, where to open if there is no room on the right */
    back?: number;
    /** for a submenu: the pointer went into it */
    onenter?: () => void;
  } = $props();

  let el = $state<HTMLElement>();
  let left = $state(0);
  let top = $state(0);
  /** item with its submenu open */
  let open = $state<number | null>(null);
  let subPos = $state({ x: 0, y: 0, back: 0 });
  let active = $state(-1);
  /** the keys are for the submenu */
  let inSub = $state(false);
  let child = $state<{ key: (e: KeyboardEvent) => void; first: () => void }>();

  // the menu stays inside the window: without room it opens to the left/upwards
  async function place() {
    left = x;
    top = y;
    await tick();
    if (!el) return;
    const r = el.getBoundingClientRect();
    const w = window.innerWidth;
    const h = window.innerHeight;
    if (left + r.width > w - 6) left = Math.max(6, sub ? back - r.width + 2 : w - r.width - 6);
    if (top + r.height > h - 6) top = Math.max(6, h - r.height - 6);
  }
  onMount(() => {
    place();
    if (sub) return;
    const { destroy } = layer(el!);
    const close = (e: Event) => {
      if (e.target instanceof Element && e.target.closest(".ctx")) return;
      onclose();
    };
    // in the capture phase: closes even if the click lands on another button
    window.addEventListener("pointerdown", close, true);
    window.addEventListener("wheel", close, { passive: true });
    window.addEventListener("resize", onclose);
    window.addEventListener("blur", onclose);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("pointerdown", close, true);
      window.removeEventListener("wheel", close);
      window.removeEventListener("resize", onclose);
      window.removeEventListener("blur", onclose);
      window.removeEventListener("keydown", onKey, true);
      destroy();
    };
  });

  function onKey(e: KeyboardEvent) {
    const how = press(e);
    if (!how) return;
    // the app's shortcuts do not fire while the menu is open
    e.stopPropagation();
    if (how === "command") return;
    e.preventDefault();
    if (isTab(e) || (e.key === "Escape" && !inSub)) onclose();
    else key(e);
  }

  /** A key for this menu, or for the submenu the user is in. */
  export function key(e: KeyboardEvent) {
    const it = items[active];
    if (inSub && child) {
      if (e.key !== "ArrowLeft" && e.key !== "Escape") return child.key(e);
      inSub = false;
      open = null;
      go(active, 1);
    } else if (e.key === "ArrowDown") go(active + 1, 1);
    else if (e.key === "ArrowUp") go(active < 0 ? -1 : active - 1, -1);
    else if (e.key === "Home") go(0, 1);
    else if (e.key === "End") go(-1, -1);
    else if (e.key === "ArrowRight") it && it !== "sep" && it.items && enter(active);
    else if (e.key === "Enter" || e.key === " ") active >= 0 && run(active);
    else if (e.key.length === 1) {
      const starts = (i: number) => {
        const x = items[i];
        return x !== "sep" && !x.disabled && x.label.trim().toLowerCase().startsWith(e.key.toLowerCase());
      };
      const i = items.map((_, n) => (active + 1 + n) % items.length).find(starts);
      if (i !== undefined) go(i, 1);
    }
  }
  /** The first item that can be used, from `i` on in the direction of `step`. */
  function go(i: number, step: number) {
    for (let n = 0; n < items.length; n++, i += step) {
      i = (i + items.length) % items.length;
      const it = items[i];
      if (it === "sep" || it.disabled) continue;
      active = i;
      open = null;
      itemAt(i)?.focus();
      return;
    }
  }
  export const first = () => go(0, 1);

  const itemAt = (i: number) => el?.querySelector<HTMLElement>(`[data-i="${i}"]`);

  function openSub(i: number) {
    const r = itemAt(i)!.getBoundingClientRect();
    subPos = { x: r.right - 2, y: r.top - 5, back: r.left };
    open = i;
  }
  /** Opens the submenu of item `i` and moves the keys into it. */
  async function enter(i: number) {
    openSub(i);
    inSub = true;
    await tick();
    child?.first();
  }

  function run(i: number) {
    const it = items[i];
    if (it === "sep" || it.disabled) return;
    if (it.items) return void enter(i);
    onclose();
    it.action?.();
  }

  function hover(i: number) {
    active = i;
    inSub = false;
    const it = items[i];
    if (it !== "sep" && it.items && !it.disabled) openSub(i);
    else open = null;
  }
</script>

<div class="ctx" bind:this={el} style:left="{left}px" style:top="{top}px" role="menu" tabindex="-1" oncontextmenu={(e) => e.preventDefault()} onpointerenter={() => onenter?.()}>
  {#each items as it, i}
    {#if it === "sep"}
      <div class="sep" role="separator"></div>
    {:else}
      <button
        class="it"
        class:danger={it.danger}
        class:active={active === i}
        disabled={it.disabled}
        data-i={i}
        tabindex="-1"
        role={it.checked === undefined ? "menuitem" : "menuitemradio"}
        aria-checked={it.checked}
        aria-haspopup={it.items ? "menu" : undefined}
        aria-expanded={it.items ? open === i : undefined}
        onmouseenter={() => hover(i)}
        onclick={() => run(i)}
      >
        <span class="ic">{#if it.color}<span class="swatch" style:background={it.color}></span>{:else if it.icon}<Icon name={it.icon} size={15} />{/if}</span>
        <span class="lb">{it.label}</span>
        {#if it.checked}<span class="hint"><Icon name="check" size={12} stroke={2.4} /></span>{/if}
        {#if it.items}
          <span class="chev"><Icon name="chevronDown" size={11} /></span>
        {:else if it.hint && (app.letters || it.hint.length > 1)}
          <span class="hint">{it.hint}</span>
        {/if}
      </button>
    {/if}
  {/each}
</div>

{#if open !== null}
  {@const parent = items[open]}
  {#if parent !== "sep" && parent.items}
    <Self bind:this={child} x={subPos.x} y={subPos.y} back={subPos.back} items={parent.items} {onclose} sub onenter={() => (inSub = true)} />
  {/if}
{/if}

<style>
  .ctx {
    position: fixed;
    z-index: 1000;
    min-width: 210px;
    max-width: 320px;
    max-height: calc(100vh - 12px);
    overflow-y: auto;
    padding: 5px;
    border-radius: 12px;
    background: var(--raised);
    box-shadow: var(--shadow-sheet);
    font-size: 13px;
    user-select: none;
  }
  .it {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 30px;
    padding: 0 8px;
    border-radius: 8px;
    text-align: left;
    color: var(--text);
    transition: background-color var(--motion-leave);
  }
  .ctx:focus {
    outline: none;
  }
  .it:focus-visible {
    outline-offset: -2px;
  }
  .it.active:not(:disabled) {
    background: var(--raised-selected);
  }
  .it:disabled {
    opacity: 0.4;
  }
  .it.danger:not(.active) {
    color: var(--danger);
  }
  .ic {
    width: 16px;
    display: flex;
    justify-content: center;
    flex-shrink: 0;
    color: var(--text-2);
  }
  .it.danger .ic {
    color: inherit;
  }
  .swatch {
    width: 11px;
    height: 11px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1px var(--separator-strong);
  }
  .lb {
    flex: 1;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .hint {
    font: 500 11px/14px var(--font-mono);
    color: var(--text-2);
  }
  .chev {
    display: flex;
    transform: rotate(-90deg);
    opacity: 0.7;
  }
  .sep {
    height: 1px;
    margin: 4px 6px;
    background: var(--separator);
  }
</style>

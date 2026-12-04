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
  import { onMount, tick } from "svelte";
  import Icon from "./Icon.svelte";
  import Self from "./ContextMenu.svelte";

  let {
    x,
    y,
    items,
    onclose,
    sub = false,
    back = 0,
  }: {
    x: number;
    y: number;
    items: MenuItem[];
    onclose: () => void;
    sub?: boolean;
    /** for a submenu: left edge of the parent item, where to open if there is no room on the right */
    back?: number;
  } = $props();

  let el = $state<HTMLElement>();
  let left = $state(0);
  let top = $state(0);
  /** item with its submenu open */
  let open = $state<number | null>(null);
  let subPos = $state({ x: 0, y: 0, back: 0 });
  let active = $state(-1);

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
    const close = (e: Event) => {
      if (e.target instanceof Element && e.target.closest(".ctx")) return;
      onclose();
    };
    const key = (e: KeyboardEvent) => onKey(e);
    // in the capture phase: closes even if the click lands on another button
    window.addEventListener("pointerdown", close, true);
    window.addEventListener("wheel", onclose, { passive: true });
    window.addEventListener("resize", onclose);
    window.addEventListener("blur", onclose);
    window.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("pointerdown", close, true);
      window.removeEventListener("wheel", onclose);
      window.removeEventListener("resize", onclose);
      window.removeEventListener("blur", onclose);
      window.removeEventListener("keydown", key, true);
    };
  });

  const usable = (i: number) => {
    const it = items[i];
    return it !== "sep" && !it.disabled;
  };

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
      return;
    }
    if (open !== null) return; // keyboard in submenus is not needed: the mouse is used
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step) {
      e.preventDefault();
      e.stopPropagation();
      for (let n = 0, i = active; n < items.length; n++) {
        i = (i + step + items.length) % items.length;
        if (usable(i)) {
          active = i;
          break;
        }
      }
    } else if (e.key === "Enter" && active >= 0) {
      e.preventDefault();
      e.stopPropagation();
      run(active);
    } else {
      // the app's shortcuts do not fire while the menu is open
      e.stopPropagation();
    }
  }

  function run(i: number) {
    const it = items[i];
    if (it === "sep" || it.disabled || it.items) return;
    onclose();
    it.action?.();
  }

  function hover(i: number, e: MouseEvent) {
    active = i;
    const it = items[i];
    if (it !== "sep" && it.items && !it.disabled) {
      const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
      subPos = { x: r.right - 2, y: r.top - 5, back: r.left };
      open = i;
    } else {
      open = null;
    }
  }
</script>

<div class="ctx" bind:this={el} style:left="{left}px" style:top="{top}px" role="menu" tabindex="-1" oncontextmenu={(e) => e.preventDefault()}>
  {#each items as it, i}
    {#if it === "sep"}
      <div class="sep" role="separator"></div>
    {:else}
      <button
        class="it"
        class:danger={it.danger}
        class:active={active === i}
        disabled={it.disabled}
        role="menuitem"
        onmouseenter={(e) => hover(i, e)}
        onclick={() => run(i)}
      >
        <span class="ic">{#if it.color}<span class="swatch" style:background={it.color}></span>{:else if it.icon}<Icon name={it.icon} size={15} />{/if}</span>
        <span class="lb">{it.label}</span>
        {#if it.checked}<span class="hint"><Icon name="check" size={12} stroke={2.4} /></span>{/if}
        {#if it.items}
          <span class="chev"><Icon name="chevronDown" size={11} /></span>
        {:else if it.hint}
          <span class="hint">{it.hint}</span>
        {/if}
      </button>
    {/if}
  {/each}
</div>

{#if open !== null}
  {@const parent = items[open]}
  {#if parent !== "sep" && parent.items}
    <Self x={subPos.x} y={subPos.y} back={subPos.back} items={parent.items} {onclose} sub />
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
    border-radius: 9px;
    background: color-mix(in srgb, var(--bg-elevated) 92%, transparent);
    backdrop-filter: blur(24px) saturate(1.6);
    box-shadow: 0 10px 34px rgba(0, 0, 0, 0.22), 0 0 0 0.5px var(--separator-strong);
    font-size: 13px;
    user-select: none;
  }
  .it {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 24px;
    padding: 0 8px 0 6px;
    border-radius: 5px;
    text-align: left;
    color: var(--text);
  }
  .it.active:not(:disabled) {
    background: var(--accent);
    color: #fff;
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
  }
  .swatch {
    width: 11px;
    height: 11px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 0.5px rgba(0, 0, 0, 0.25);
  }
  .lb {
    flex: 1;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .hint {
    font-size: 11.5px;
    opacity: 0.55;
  }
  .chev {
    display: flex;
    transform: rotate(-90deg);
    opacity: 0.7;
  }
  .sep {
    height: 1px;
    margin: 5px 8px;
    background: var(--separator-strong);
  }
</style>

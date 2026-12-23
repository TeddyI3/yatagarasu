<script lang="ts" module>
  /** when a message was last opened: going quickly through the list, nothing moves */
  let last = -Infinity;
</script>

<script lang="ts">
  // The body of a message while it opens: some lines hold its place if it takes a moment, then the
  // card grows once to the height of the message, whose text fades in.
  import { tick, type Snippet } from "svelte";
  import { motionMs } from "#lib/motion.js";

  /** `children` gets a function to call once the content is laid out, at its height */
  let { children }: { children: Snippet<[() => void]> } = $props();

  /** the lines show after this (as in the style below): most messages are there before */
  const PATIENCE = 100;
  const BROWSING = 350;
  const LINES = [38, 94, 88, 97, 61];

  const born = performance.now();
  const calm = born - last > BROWSING;
  last = born;

  let box = $state<HTMLElement>();
  let open = $state(false);
  let moving = $state(false);

  async function unfold() {
    const el = box;
    if (!el || open) return;
    const before = el.offsetHeight;
    const linesSeen = performance.now() - born > PATIENCE;
    const duration = calm || linesSeen ? motionMs("open") : 0;
    moving = duration > 0;
    open = true;
    await tick();
    if (!duration || !el.isConnected) return;
    const full = el.offsetHeight;
    // a short message that was there at once does not shrink from lines nobody saw
    const from = linesSeen ? before : Math.min(before, full);
    // Past the end of the window nothing is seen: a long newsletter does not have to run down
    // thousands of pixels in the same time.
    const pane = el.closest(".scroll")?.getBoundingClientRect();
    const room = pane ? pane.bottom - el.getBoundingClientRect().top + 60 : full;
    const to = Math.min(full, Math.max(from, room));
    const easing = getComputedStyle(el).getPropertyValue("--ease-enter").trim() || "ease-out";
    // finished or cancelled (another message was opened), the height is its own again
    await el.animate([{ height: `${from}px` }, { height: `${to}px` }], { duration, easing }).finished.catch(() => {});
    moving = false;
  }
</script>

<div class="unfold" class:moving bind:this={box}>
  {#if !open || moving}
    <div class="lines" class:gone={open} aria-hidden="true">
      {#each LINES as width, i (i)}<i style:width="{width}%" style:--n={i}></i>{/each}
    </div>
  {/if}
  <div class="content" class:open class:moving inert={!open}>{@render children(unfold)}</div>
</div>

<style>
  .unfold {
    position: relative;
  }
  .unfold.moving {
    overflow: hidden;
  }
  /* laid out at its width, out of sight, until it is ready */
  .content:not(.open) {
    position: absolute;
    inset: 0 0 auto;
    opacity: 0;
    pointer-events: none;
  }
  .content.moving {
    animation: var(--enter-fade);
  }
  .lines {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 7px 2px 10px;
    animation: motion-fade var(--motion-normal) var(--ease-enter) 100ms backwards;
  }
  .lines.gone {
    position: absolute;
    inset: 0 0 auto;
    opacity: 0;
    transition: opacity var(--motion-fast) var(--ease-standard);
  }
  i {
    height: 9px;
    border-radius: 5px;
    background: var(--skeleton);
    animation: breathe 900ms ease-in-out calc(var(--n) * 110ms) infinite alternate;
  }
  @keyframes breathe {
    to { opacity: 0.4; }
  }
</style>

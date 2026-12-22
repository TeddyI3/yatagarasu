<script lang="ts">
  // Text with clickable links: the segments arrive already filtered (http/https/mailto only)
  // and are rendered as text; the click goes through `onopen` (confirmation as in emails).
  import type { Seg } from "#lib/richtext.js";

  let { segs, onopen }: { segs: Seg[]; onopen: (s: Seg) => void } = $props();
</script>

{#each segs as s, i (i)}{#if s.href}<a
      href={s.href}
      title={s.href.replace(/^mailto:/, "")}
      onclick={(e) => {
        e.preventDefault();
        onopen(s);
      }}>{s.text}</a
    >{:else}{s.text}{/if}{/each}

<style>
  a {
    color: var(--accent-text);
    text-decoration: none;
    overflow-wrap: anywhere;
    cursor: pointer;
  }
  a:hover {
    text-decoration: underline;
  }
</style>

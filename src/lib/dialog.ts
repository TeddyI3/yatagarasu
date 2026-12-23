// Windows over the app: composer, settings, confirmations, palette, menus.
// The focus goes in when one opens, stays in while it is there, and goes back
// where it was when it closes.
import { tick } from "svelte";
import { isTab } from "./keys";

/** open windows, the one in front last */
const stack: HTMLElement[] = [];
/** to call when the one in front changes */
const onChange = new Set<() => void>();
/** notices on screen: Tab reaches them from a window too, after its own controls */
const notices = new Set<HTMLElement>();
/** last thing focused in the app itself: where to go back from a window opened by another one that is gone */
let home: HTMLElement | null = null;

const CAN_FOCUS = "button, input, select, textarea, a[href], iframe, [tabindex]";
const stops = (node: HTMLElement) =>
  [...node.querySelectorAll<HTMLElement>(CAN_FOCUS)].filter((el) => el.tabIndex >= 0 && !el.matches(":disabled") && el.getClientRects().length > 0);

/** Whether this window is the one in front: the keys are for it alone. */
export const inFront = (node: HTMLElement | undefined) => !!node && stack[stack.length - 1] === node;

/** Action: a window that takes the focus and gives it back. Tab is free to leave it. */
export function layer(node: HTMLElement) {
  const at = document.activeElement;
  const back = at instanceof HTMLElement && at !== document.body && !node.contains(at) ? at : null;
  if (back && !stack.some((w) => w.contains(back))) home = back;
  stack.push(node);
  onChange.forEach((f) => f());
  if (!node.contains(at)) {
    node.tabIndex = -1;
    node.focus({ preventScroll: true });
  }
  return {
    destroy() {
      stack.splice(stack.indexOf(node), 1);
      onChange.forEach((f) => f());
      // once what comes next is in place, and only if it did not take the focus
      tick().then(() => {
        if (document.activeElement && document.activeElement !== document.body) return;
        const to = back?.isConnected ? back : home?.isConnected ? home : null;
        to?.focus({ preventScroll: true });
      });
    },
  };
}

/** Action: like `layer`, and Tab goes round inside the window and the notices over it. */
export function modal(node: HTMLElement) {
  const { destroy } = layer(node);
  const onKey = (e: KeyboardEvent) => {
    if (!isTab(e) || !inFront(node)) return;
    const own = stops(node);
    const all = [...own, ...[...notices].flatMap(stops)];
    if (!all.length) return e.preventDefault();
    const at = document.activeElement as HTMLElement;
    const edge = e.shiftKey ? own[0] : own[own.length - 1];
    if (at !== edge && at !== node && node.contains(at)) return;
    e.preventDefault();
    const i = all.indexOf(at);
    const to = i < 0 ? (e.shiftKey ? all.length - 1 : 0) : i + (e.shiftKey ? -1 : 1);
    all[(to + all.length) % all.length].focus();
  };
  window.addEventListener("keydown", onKey, true);
  return {
    destroy() {
      window.removeEventListener("keydown", onKey, true);
      destroy();
    },
  };
}

/**
 * Action, for a message fixed at the bottom of the screen: where it would cover the buttons at the
 * foot of the window in front, it goes just above them, and follows as that window changes. A
 * window without them can keep clear of it: `--notice` is the room it takes at the bottom.
 */
export function offButtons(node: HTMLElement) {
  let front: HTMLElement | undefined;
  /** what had the focus before it came in here */
  let back: HTMLElement | null = null;
  const onFocus = (e: FocusEvent) => {
    if (e.relatedTarget instanceof HTMLElement && !node.contains(e.relatedTarget)) back = e.relatedTarget;
  };
  notices.add(node);
  node.addEventListener("focusin", onFocus);
  const root = document.documentElement.style;
  const sizes = new ResizeObserver(() => place());
  function place() {
    if (front !== stack[stack.length - 1]) {
      if (front) sizes.unobserve(front);
      front = stack[stack.length - 1];
      if (front) sizes.observe(front);
    }
    node.style.bottom = "";
    root.setProperty("--notice", `${node.offsetHeight + 30}px`);
    const foot = front?.querySelector("footer")?.getBoundingClientRect();
    const own = node.getBoundingClientRect();
    const near = 12;
    if (foot && foot.bottom > own.top - near && foot.top < own.bottom) node.style.bottom = `${window.innerHeight - foot.top + 8}px`;
  }
  place();
  sizes.observe(node); // a longer message takes its place
  onChange.add(place);
  window.addEventListener("resize", place);
  return {
    destroy() {
      sizes.disconnect();
      notices.delete(node);
      root.removeProperty("--notice");
      node.removeEventListener("focusin", onFocus);
      if (back)
        tick().then(() => {
          if (document.activeElement && document.activeElement !== document.body) return;
          (back?.isConnected ? back : stack[stack.length - 1])?.focus({ preventScroll: true });
        });
      onChange.delete(place);
      window.removeEventListener("resize", place);
    },
  };
}

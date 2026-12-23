// How the user wants mail and the window to behave: kept in localStorage, one key each, and only
// known values are read back. The first option of each is the default, what the app did before it
// could be chosen, and is not written down.

export const OPTIONS = {
  /** colors of the app: the system's, or one of the two anyway */
  theme: ["system", "light", "dark"],
  /** rows of the message list: one line, or two with the beginning of the text */
  density: ["compact", "comfortable"],
  /** when an opened message counts as read */
  markRead: ["open", "delay", "never"],
  /** what Ctrl+R and the bar under a message do; Ctrl+Shift+R does the other */
  reply: ["one", "all"],
  /** seconds a sent message waits, and can be taken back */
  undoSend: ["0", "5", "10", "20", "30"],
} as const;

export type Prefs = { [K in keyof typeof OPTIONS]: (typeof OPTIONS)[K][number] };

/** What was saved if it is still an option, else the default. */
export function parsePref<K extends keyof Prefs>(key: K, saved: string | null): Prefs[K] {
  const known = OPTIONS[key] as readonly string[];
  return (saved !== null && known.includes(saved) ? saved : known[0]) as Prefs[K];
}

export function loadPrefs(): Prefs {
  const keys = Object.keys(OPTIONS) as (keyof Prefs)[];
  return Object.fromEntries(keys.map((k) => [k, parsePref(k, localStorage.getItem(k))])) as Prefs;
}

export function savePref<K extends keyof Prefs>(key: K, value: Prefs[K]) {
  if (value === OPTIONS[key][0]) localStorage.removeItem(key);
  else localStorage.setItem(key, value);
}

export const isDark = (theme: Prefs["theme"], systemDark: boolean) => (theme === "system" ? systemDark : theme === "dark");

/**
 * Style sheets of an email that ask for the system's theme get the answer of the app's, when the user
 * chose another one: "(prefers-color-scheme: dark)" becomes a condition always true, or never.
 */
export function answerTheme(css: string, dark: boolean): string {
  return css.replace(/\(\s*prefers-color-scheme\s*:\s*(dark|light)\s*\)/gi, (_, asked: string) => ((asked.toLowerCase() === "dark") === dark ? "(min-width: 0px)" : "(max-width: 0px)"));
}

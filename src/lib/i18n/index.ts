// Interface strings are written in English in the code; other languages are
// catalogs keyed by the English text (src/lib/i18n/<lang>.json), shared with the
// Rust backend. Placeholders are positional: {0}, {1}…
import it from "./it.json";

const catalogs: Record<string, Record<string, string>> = { it };

/** "it" or "en": the backend's choice (LC_ALL / LC_MESSAGES / LANG), else the browser's. */
export const lang: string = (() => {
  const fromBackend = (window as { __YATA_LANG__?: string }).__YATA_LANG__;
  const code = (fromBackend || navigator.language || "en").slice(0, 2).toLowerCase();
  return code in catalogs ? code : "en";
})();

/** BCP 47 locale for dates and numbers. */
export const locale = lang === "it" ? "it-IT" : navigator.language.startsWith("en") ? navigator.language : "en-US";

const catalog = catalogs[lang] ?? null;

/**
 * Translates an English string, filling {0}, {1}… with `args`.
 * One English word may need two translations: t("verb|Archive") is what the button does, t("Archive")
 * the folder. What comes before the bar tells them apart in the catalog and is never shown.
 */
export function t(text: string, ...args: (string | number)[]): string {
  const tpl = catalog?.[text] ?? text.replace(/^[a-z]+\|/, "");
  return args.length ? tpl.replace(/\{(\d+)\}/g, (m, i) => (args[+i] === undefined ? m : String(args[+i]))) : tpl;
}

/** Singular or plural form, then translated: tn("{0} message", "{0} messages", n). */
export function tn(one: string, other: string, n: number, ...args: (string | number)[]): string {
  return t(n === 1 ? one : other, n, ...args);
}

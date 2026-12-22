// Detector of secrets in AI-generated or outgoing text (AUD-003).
// It catches exfiltration through prompt injection: a draft that contains keys
// or tokens must not leave without an explicit confirmation.

import { app } from "./state.svelte.js";
import { t } from "./i18n";

const patterns: { label: string; re: RegExp }[] = [
  { get label() { return t("private key"); }, re: /-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----/ },
  { get label() { return t("SSH key"); }, re: /\b(?:ssh-(?:rsa|ed25519|dss)|ecdsa-sha2-nistp\d+) AAAA[0-9A-Za-z+/]{40,}/ },
  { get label() { return t("AWS key"); }, re: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/ },
  { get label() { return t("GitHub token"); }, re: /\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{60,})\b/ },
  { get label() { return t("GitLab token"); }, re: /\bglpat-[A-Za-z0-9_-]{20,}\b/ },
  { get label() { return t("Slack token"); }, re: /\bxox[abposr]-[A-Za-z0-9-]{10,}\b/ },
  { get label() { return t("API key (sk-…)"); }, re: /\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{24,}\b/ },
  { get label() { return t("Google API key"); }, re: /\bAIza[0-9A-Za-z_-]{35}\b/ },
  { label: "JSON Web Token", re: /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/ },
  { get label() { return t("contents of /etc/shadow or passwd"); }, re: /^[a-z_][a-z0-9_-]*:(?:\$[0-9a-z]+\$|x:\d+:\d+:)/m },
];

export function findSecrets(text: string): string[] {
  return [...new Set(patterns.filter((p) => p.re.test(text)).map((p) => p.label))];
}

/** true if it is fine to go on (no secrets, or the user confirms). */
export async function confirmNoSecrets(text: string, context: string): Promise<boolean> {
  const found = findSecrets(text);
  if (!found.length) return true;
  return app.ask({
    title: t("Warning: {0} seems to contain {1}.", context, found.join(", ")),
    text: t("It could be an attempt to steal data through a hostile email (prompt injection). Check the text before continuing."),
    ok: t("Continue anyway"),
    danger: true,
  });
}

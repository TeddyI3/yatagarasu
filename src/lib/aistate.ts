// What the assistant can do right now, worked out from the settings and from
// what the backend finds (src-tauri/src/ai.rs, `status`): on the computer for a
// program, by asking it for a service. Nothing is shown as connected when it is not.
import type { AiProvider } from "./api";

export interface ProviderStatus {
  id: string;
  /**
   * incomplete: to put right in the settings (no command, no key, a folder that is not there).
   * unavailable: a program or the isolation is missing, or the service does not work.
   * checking: a service that has not answered yet.
   */
  state: "available" | "incomplete" | "unavailable" | "checking";
  /** for a service that does not work; null otherwise */
  reason: "auth" | "endpoint" | "model" | "unreachable" | "limit" | "rejected" | "other" | null;
  /** what is wrong, in the user's language; null if available */
  problem: string | null;
}

export interface AiReport {
  /** "checking": there is no answer yet */
  state: "unconfigured" | ProviderStatus["state"];
  /** where the requests go, as `ai_run` picks it */
  provider: AiProvider | null;
  problem: string | null;
  /** waiting does not help: something has to change in the settings */
  toFix: boolean;
}

/** The provider asked for, else the default one, else the first (same rule as the backend). */
export function pickProvider(providers: AiProvider[], wanted: string | null, byDefault: string | null): AiProvider | null {
  return providers.find((p) => p.id === wanted) ?? providers.find((p) => p.id === byDefault) ?? providers[0] ?? null;
}

export function aiReport(providers: AiProvider[], wanted: string | null, byDefault: string | null, found: ProviderStatus[] | null): AiReport {
  const provider = pickProvider(providers, wanted, byDefault);
  if (!provider) return { state: "unconfigured", provider: null, problem: null, toFix: false };
  const s = found?.find((x) => x.id === provider.id);
  const toFix = s?.state === "incomplete" || ["auth", "endpoint", "model"].includes(s?.reason ?? "");
  return { state: s?.state ?? "checking", provider, problem: s?.problem ?? null, toFix };
}

/** New answers over the old ones: while a service is asked again, what was known of it stays. */
export function mergeStatus(before: ProviderStatus[] | null, now: ProviderStatus[]): ProviderStatus[] {
  return now.map((s) => (s.state === "checking" ? (before?.find((b) => b.id === s.id) ?? s) : s));
}

/** Whether a failed request looks like a CLI that wants the user to sign in. */
export function asksToSignIn(error: string): boolean {
  return /\blog[ -]?in\b|not logged|authenticat|sign[ -]?in\b|accedi|api key|unauthori[sz]ed|\b401\b/i.test(error);
}

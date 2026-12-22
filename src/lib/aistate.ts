// What the assistant can do right now, worked out from the settings and from
// what the backend finds on the computer (src-tauri/src/ai.rs, `status`).
// Nothing is run to know it, and nothing is shown as connected when it is not.
import type { AiProvider } from "./api";

export interface ProviderStatus {
  id: string;
  /**
   * incomplete: to put right in the settings (no command, a folder that is not there).
   * unavailable: the settings are fine, the program or the isolation is missing.
   */
  state: "available" | "incomplete" | "unavailable";
  /** what is wrong, in the user's language; null if available */
  problem: string | null;
}

export interface AiReport {
  /** "checking": the backend has not answered yet */
  state: "unconfigured" | "checking" | ProviderStatus["state"];
  /** where the requests go, as `ai_run` picks it */
  provider: AiProvider | null;
  problem: string | null;
}

/** The provider asked for, else the default one, else the first (same rule as the backend). */
export function pickProvider(providers: AiProvider[], wanted: string | null, byDefault: string | null): AiProvider | null {
  return providers.find((p) => p.id === wanted) ?? providers.find((p) => p.id === byDefault) ?? providers[0] ?? null;
}

export function aiReport(providers: AiProvider[], wanted: string | null, byDefault: string | null, found: ProviderStatus[] | null): AiReport {
  const provider = pickProvider(providers, wanted, byDefault);
  if (!provider) return { state: "unconfigured", provider: null, problem: null };
  const s = found?.find((x) => x.id === provider.id);
  return { state: s?.state ?? "checking", provider, problem: s?.problem ?? null };
}

/** Whether a failed request looks like a CLI that wants the user to sign in. */
export function asksToSignIn(error: string): boolean {
  return /\blog[ -]?in\b|not logged|authenticat|sign[ -]?in\b|accedi|api key|unauthori[sz]ed|\b401\b/i.test(error);
}

import { invoke } from "@tauri-apps/api/core";

export interface HealthStatus {
  status: string;
  version: string;
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function checkBackendHealth(): Promise<HealthStatus> {
  return invoke<HealthStatus>("health_check");
}

export interface RequestController {
  nextSignal: () => AbortSignal;
  cancel: () => void;
}

export function createRequestController(): RequestController {
  let active: AbortController | null = null;

  return {
    nextSignal(): AbortSignal {
      if (active !== null) {
        active.abort();
      }
      active = new AbortController();
      return active.signal;
    },
    cancel(): void {
      if (active !== null) {
        active.abort();
        active = null;
      }
    },
  };
}

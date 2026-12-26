import { useEffect, useState } from "react";
import {
  checkBackendHealth,
  getErrorLabelTr,
  isAppError,
  isTauriRuntime,
} from "../core";
import type { HealthStatus } from "../core";
import "./App.css";

type ThemeMode = "light" | "dark";

type HealthState =
  | { kind: "idle" }
  | { kind: "web_preview" }
  | { kind: "loading" }
  | { kind: "ok"; data: HealthStatus }
  | { kind: "error"; message: string };

function detectInitialTheme(): ThemeMode {
  if (
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches
  ) {
    return "dark";
  }
  return "light";
}

export function App() {
  const [theme, setTheme] = useState<ThemeMode>(detectInitialTheme);
  const [health, setHealth] = useState<HealthState>({ kind: "idle" });

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  useEffect(() => {
    if (!isTauriRuntime()) {
      setHealth({ kind: "web_preview" });
      return;
    }

    let cancelled = false;
    setHealth({ kind: "loading" });

    checkBackendHealth()
      .then((data) => {
        if (!cancelled) {
          setHealth({ kind: "ok", data });
        }
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          const message = isAppError(err)
            ? `${getErrorLabelTr(err.code)} (${err.code})`
            : "Çekirdek sağlık kontrolü başarısız oldu";
          setHealth({ kind: "error", message });
        }
      });

    return () => {
      cancelled = true;
    };
  }, []);

  const toggleTheme = () => {
    setTheme((prev) => (prev === "dark" ? "light" : "dark"));
  };

  return (
    <main className="shell">
      <header className="shell-header">
        <div>
          <h1 className="shell-title">Market Radar</h1>
          <p className="shell-subtitle">Faz 0 iskeleti — veri adaptörü henüz bağlı değil</p>
        </div>
        <button
          type="button"
          className="shell-button"
          onClick={toggleTheme}
          aria-label="Tema değiştir"
        >
          {theme === "dark" ? "Açık Tema" : "Koyu Tema"}
        </button>
      </header>

      <section className="shell-card" aria-label="Çekirdek durumu">
        <div className="shell-row">
          <span className="shell-label">Çekirdek (IPC)</span>
          {health.kind === "ok" && (
            <span className="shell-value status-ok">
              {health.data.status} · v{health.data.version}
            </span>
          )}
          {health.kind === "loading" && (
            <span className="shell-value">Kontrol ediliyor…</span>
          )}
          {health.kind === "web_preview" && (
            <span className="shell-value status-warn">Tarayıcı önizlemesi</span>
          )}
          {health.kind === "error" && (
            <span className="shell-value status-error">{health.message}</span>
          )}
          {health.kind === "idle" && (
            <span className="shell-value">Bekliyor</span>
          )}
        </div>
      </section>
    </main>
  );
}

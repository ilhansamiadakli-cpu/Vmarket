import { describe, expect, it } from "vitest";
import {
  ERROR_CODES,
  createRequestController,
  getErrorLabelTr,
  isAppError,
} from "../index";

describe("core/errors", () => {
  it("7 zorunlu hata kodunun tamamini icerir", () => {
    expect(ERROR_CODES).toEqual([
      "NET_OFFLINE",
      "NET_TIMEOUT",
      "ADAPTER_RATE_LIMITED",
      "ADAPTER_SCHEMA_DRIFT",
      "LOCATION_NO_BRANCH",
      "SYNC_DEFERRED",
      "OPT_PARTIAL_STOCK",
    ]);
  });

  it("her hata kodu icin bos olmayan Turkce etiket dondurur", () => {
    for (const code of ERROR_CODES) {
      const label = getErrorLabelTr(code);
      expect(label.trim().length).toBeGreaterThan(0);
    }
  });

  it("isAppError gecerli ve gecersiz nesneleri dogru ayirt eder", () => {
    expect(
      isAppError({
        code: "NET_TIMEOUT",
        message: "Zaman asimi",
        retryable: true,
        source: "marketfiyati",
      }),
    ).toBe(true);

    expect(
      isAppError({
        code: "NET_OFFLINE",
        message: "Baglanti yok",
        retryable: true,
      }),
    ).toBe(true);

    expect(
      isAppError({
        code: "UNKNOWN_CODE",
        message: "Gecersiz",
        retryable: false,
      }),
    ).toBe(false);

    expect(
      isAppError({
        code: "NET_OFFLINE",
        message: "Eksik retryable",
      }),
    ).toBe(false);

    expect(isAppError(null)).toBe(false);
    expect(isAppError("NET_OFFLINE")).toBe(false);
  });
});

describe("core/ipc request controller", () => {
  it("yeni istek baslatildiginda onceki sinyali iptal eder", () => {
    const controller = createRequestController();
    const first = controller.nextSignal();
    expect(first.aborted).toBe(false);

    const second = controller.nextSignal();
    expect(first.aborted).toBe(true);
    expect(second.aborted).toBe(false);

    controller.cancel();
    expect(second.aborted).toBe(true);
  });
});

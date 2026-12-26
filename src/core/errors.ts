export const ERROR_CODES = [
  "NET_OFFLINE",
  "NET_TIMEOUT",
  "ADAPTER_RATE_LIMITED",
  "ADAPTER_SCHEMA_DRIFT",
  "LOCATION_NO_BRANCH",
  "SYNC_DEFERRED",
  "OPT_PARTIAL_STOCK",
] as const;

export type ErrorCode = (typeof ERROR_CODES)[number];

export interface AppError {
  code: ErrorCode;
  message: string;
  retryable: boolean;
  source?: string;
}

const ERROR_CODE_SET: ReadonlySet<string> = new Set<string>(ERROR_CODES);

const ERROR_LABELS_TR: Record<ErrorCode, string> = {
  NET_OFFLINE: "İnternet bağlantısı yok",
  NET_TIMEOUT: "İstek zaman aşımına uğradı",
  ADAPTER_RATE_LIMITED: "Kaynak geçici olarak istek sınırına ulaştı",
  ADAPTER_SCHEMA_DRIFT: "Veri kaynağı yanıt biçimi değişti",
  LOCATION_NO_BRANCH: "Seçili konumda şube bulunamadı",
  SYNC_DEFERRED: "Senkronizasyon ertelendi",
  OPT_PARTIAL_STOCK: "Bazı ürünler seçili marketlerde bulunamadı",
};

export function isErrorCode(value: unknown): value is ErrorCode {
  return typeof value === "string" && ERROR_CODE_SET.has(value);
}

export function isAppError(value: unknown): value is AppError {
  if (typeof value !== "object" || value === null) {
    return false;
  }

  const candidate = value as Record<string, unknown>;
  if (
    !isErrorCode(candidate.code) ||
    typeof candidate.message !== "string" ||
    typeof candidate.retryable !== "boolean"
  ) {
    return false;
  }

  if (
    candidate.source !== undefined &&
    candidate.source !== null &&
    typeof candidate.source !== "string"
  ) {
    return false;
  }

  return true;
}

export function getErrorLabelTr(code: ErrorCode): string {
  return ERROR_LABELS_TR[code];
}

import { IconAlert, IconRefresh } from "./Icons";

interface StatusBannerProps {
  code: string | null;
  message: string;
  retryable: boolean;
  onRetry: () => void;
}

export function StatusBanner({
  code,
  message,
  retryable,
  onRetry,
}: StatusBannerProps) {
  return (
    <div className="status-banner" role="alert">
      <div className="status-banner-copy">
        <span className="status-banner-icon">
          <IconAlert size={15} />
        </span>
        <span className="status-banner-text">{message}</span>
        {code && <code className="error-code-tag">{code}</code>}
      </div>
      {retryable && (
        <button type="button" className="btn-secondary btn-compact" onClick={onRetry}>
          <IconRefresh size={14} />
          <span>Tekrar Dene</span>
        </button>
      )}
    </div>
  );
}

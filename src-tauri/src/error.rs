use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    NetOffline,
    NetTimeout,
    AdapterRateLimited,
    AdapterSchemaDrift,
    LocationNoBranch,
    SyncDeferred,
    OptPartialStock,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for AppError {}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code,
            message: message.into(),
            retryable,
            source: None,
        }
    }

    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_all_required_error_codes_as_screaming_snake_case() {
        let cases = [
            (ErrorCode::NetOffline, "\"NET_OFFLINE\""),
            (ErrorCode::NetTimeout, "\"NET_TIMEOUT\""),
            (ErrorCode::AdapterRateLimited, "\"ADAPTER_RATE_LIMITED\""),
            (ErrorCode::AdapterSchemaDrift, "\"ADAPTER_SCHEMA_DRIFT\""),
            (ErrorCode::LocationNoBranch, "\"LOCATION_NO_BRANCH\""),
            (ErrorCode::SyncDeferred, "\"SYNC_DEFERRED\""),
            (ErrorCode::OptPartialStock, "\"OPT_PARTIAL_STOCK\""),
        ];

        for (code, expected) in cases {
            let serialized = serde_json::to_string(&code);
            assert_eq!(serialized.ok().as_deref(), Some(expected));
        }
    }

    #[test]
    fn serializes_app_error_contract_with_optional_source() {
        let without_source = AppError::new(ErrorCode::NetOffline, "Baglanti yok", true);
        let json_without = serde_json::to_value(&without_source).ok();
        assert_eq!(
            json_without,
            Some(serde_json::json!({
                "code": "NET_OFFLINE",
                "message": "Baglanti yok",
                "retryable": true
            }))
        );

        let with_source = AppError::new(ErrorCode::AdapterSchemaDrift, "Alan eksik", false)
            .with_source("marketfiyati");
        let json_with = serde_json::to_value(&with_source).ok();
        assert_eq!(
            json_with,
            Some(serde_json::json!({
                "code": "ADAPTER_SCHEMA_DRIFT",
                "message": "Alan eksik",
                "retryable": false,
                "source": "marketfiyati"
            }))
        );
    }
}

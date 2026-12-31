use chrono::{SecondsFormat, Utc};
use std::collections::BTreeMap;
use std::fmt::Write as FmtWrite;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

const LOGS_SUBDIR: &str = "logs";
const LOG_FILENAME: &str = "vmarket.log";
const DEFAULT_MAX_LOG_FILE_BYTES: u64 = 1_048_576; // 1 MiB
const DEFAULT_MAX_ROTATED_FILES: usize = 3; // toplam maks ~4 MiB

struct RotatingLogWriter {
    logs_dir: PathBuf,
    file_path: PathBuf,
    file: File,
    current_size: u64,
    max_file_bytes: u64,
    max_rotated_files: usize,
}

impl RotatingLogWriter {
    fn open(logs_dir: &Path, max_file_bytes: u64, max_rotated_files: usize) -> std::io::Result<Self> {
        std::fs::create_dir_all(logs_dir)?;
        let file_path = logs_dir.join(LOG_FILENAME);
        let file = open_log_file(&file_path, true)?;
        let current_size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            logs_dir: logs_dir.to_path_buf(),
            file_path,
            file,
            current_size,
            max_file_bytes: max_file_bytes.max(128),
            max_rotated_files: max_rotated_files.max(1),
        })
    }

    fn write_line(&mut self, line: &str) {
        let bytes = line.as_bytes();
        if self.current_size > 0
            && self.current_size.saturating_add(bytes.len() as u64) > self.max_file_bytes
        {
            let _ = self.rotate();
        }
        if self.file.write_all(bytes).is_ok() {
            self.current_size = self.current_size.saturating_add(bytes.len() as u64);
        }
    }

    fn rotate(&mut self) -> std::io::Result<()> {
        let _ = self.file.flush();

        let oldest = self
            .logs_dir
            .join(format!("{LOG_FILENAME}.{}", self.max_rotated_files));
        if oldest.exists() {
            let _ = std::fs::remove_file(&oldest);
        }

        for idx in (1..self.max_rotated_files).rev() {
            let src = self.logs_dir.join(format!("{LOG_FILENAME}.{idx}"));
            let dst = self.logs_dir.join(format!("{LOG_FILENAME}.{}", idx + 1));
            if src.exists() {
                let _ = std::fs::rename(&src, &dst);
            }
        }

        let first_backup = self.logs_dir.join(format!("{LOG_FILENAME}.1"));
        if self.file_path.exists() {
            let _ = std::fs::rename(&self.file_path, &first_backup);
        }

        self.file = open_log_file(&self.file_path, false)?;
        self.current_size = 0;
        Ok(())
    }
}

fn open_log_file(path: &Path, append: bool) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true);
    if append {
        opts.append(true);
    } else {
        opts.truncate(true);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    opts.open(path)
}

pub struct VmarketSubscriber {
    max_level: Level,
    write_stderr: bool,
    file_writer: Option<Mutex<RotatingLogWriter>>,
    next_span_id: AtomicU64,
}

impl VmarketSubscriber {
    fn build(
        app_data_dir: Option<&Path>,
        max_level: Level,
        write_stderr: bool,
        max_file_bytes: u64,
        max_rotated_files: usize,
    ) -> Self {
        let file_writer = app_data_dir
            .and_then(|dir| {
                let logs_dir = dir.join(LOGS_SUBDIR);
                RotatingLogWriter::open(&logs_dir, max_file_bytes, max_rotated_files).ok()
            })
            .map(Mutex::new);

        // Uretimde dosya acilamazsa sessizce stderr fallback'e dus, asla cokme.
        let effective_stderr = write_stderr || file_writer.is_none();

        Self {
            max_level,
            write_stderr: effective_stderr,
            file_writer,
            next_span_id: AtomicU64::new(1),
        }
    }

    fn allows_metadata(&self, metadata: &Metadata<'_>) -> bool {
        let target = metadata.target();
        let level = *metadata.level();
        if target.starts_with("vmarket") {
            level <= self.max_level
        } else {
            // Ucuncu parti kutuphanelerde yalnizca WARN/ERROR gecsin (gurultu engeli).
            level <= Level::WARN && level <= self.max_level
        }
    }
}

struct RedactingVisitor {
    message: Option<String>,
    fields: BTreeMap<String, String>,
}

impl RedactingVisitor {
    fn new() -> Self {
        Self {
            message: None,
            fields: BTreeMap::new(),
        }
    }

    fn record_value(&mut self, field: &Field, raw: String) {
        let name = field.name();
        let safe = if is_sensitive_field(name) {
            "[REDACTED]".to_string()
        } else {
            sanitize_log_text(&raw)
        };
        if name == "message" {
            self.message = Some(safe);
        } else {
            self.fields.insert(name.to_string(), safe);
        }
    }
}

impl Visit for RedactingVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_value(field, format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_value(field, value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record_value(field, value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.record_value(field, value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.record_value(field, value.to_string());
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.record_value(field, value.to_string());
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.record_value(field, value.to_string());
    }
}

impl Subscriber for VmarketSubscriber {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        self.allows_metadata(metadata)
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        let raw = self.next_span_id.fetch_add(1, Ordering::Relaxed).max(1);
        Id::from_u64(raw)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let meta = event.metadata();
        if !self.allows_metadata(meta) {
            return;
        }

        let mut visitor = RedactingVisitor::new();
        event.record(&mut visitor);

        let ts = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let mut line = String::with_capacity(160);
        let _ = write!(line, "{ts} [{}] {}:", meta.level(), meta.target());
        if let Some(msg) = visitor.message {
            let _ = write!(line, " {msg}");
        }
        for (k, v) in visitor.fields {
            let _ = write!(line, " {k}={v}");
        }
        line.push('\n');

        if let Some(ref writer_lock) = self.file_writer {
            if let Ok(mut guard) = writer_lock.lock() {
                guard.write_line(&line);
            }
        }
        if self.write_stderr {
            let mut stderr = std::io::stderr().lock();
            let _ = stderr.write_all(line.as_bytes());
        }
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

fn is_sensitive_field(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("authorization")
        || lower.contains("api_key")
        || lower.contains("cookie")
        || lower.contains("credential")
        || lower == "jwt"
}

pub fn sanitize_log_text(raw: &str) -> String {
    let single_line: String = raw
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let scrubbed = redact_bearer_tokens(&single_line);
    let scrubbed = redact_query_secrets(&scrubbed);
    let scrubbed = redact_url_userinfo(&scrubbed);
    redact_jwt_tokens(&scrubbed)
}

fn redact_bearer_tokens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = find_ascii_case_insensitive(rest, "bearer ") {
        out.push_str(&rest[..idx]);
        out.push_str("Bearer [REDACTED]");
        let after = &rest[idx + 7..];
        let token_len = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | ')' | '}'))
            .unwrap_or(after.len());
        rest = &after[token_len..];
    }
    out.push_str(rest);
    out
}

fn redact_query_secrets(input: &str) -> String {
    let mut result = input.to_string();
    for key in ["jwt=", "auth_token=", "token=", "password=", "secret="] {
        let mut out = String::with_capacity(result.len());
        let mut rest = result.as_str();
        while let Some(idx) = find_ascii_case_insensitive(rest, key) {
            out.push_str(&rest[..idx + key.len()]);
            out.push_str("[REDACTED]");
            let after = &rest[idx + key.len()..];
            let val_len = after
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ',' | ';' | ')' | '}')
                })
                .unwrap_or(after.len());
            rest = &after[val_len..];
        }
        out.push_str(rest);
        result = out;
    }
    result
}

fn redact_url_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_pos) = rest.find("://") {
        let after_scheme = &rest[scheme_pos + 3..];
        let authority_end = after_scheme
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\''))
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..authority_end];
        if let Some(at_pos) = authority.rfind('@') {
            out.push_str(&rest[..scheme_pos + 3]);
            out.push_str("[REDACTED]@");
            out.push_str(&authority[at_pos + 1..]);
            rest = &after_scheme[authority_end..];
        } else {
            out.push_str(&rest[..scheme_pos + 3]);
            rest = after_scheme;
        }
    }
    out.push_str(rest);
    out
}

fn redact_jwt_tokens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find("eyJ") {
        let candidate = &rest[pos..];
        let tok_len = candidate
            .find(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            })
            .unwrap_or(candidate.len());
        let token = &candidate[..tok_len];
        let dot_count = token.bytes().filter(|&b| b == b'.').count();
        if dot_count == 2 && token.len() >= 20 {
            out.push_str(&rest[..pos]);
            out.push_str("[REDACTED_JWT]");
            rest = &candidate[tok_len..];
        } else {
            out.push_str(&rest[..pos + 3]);
            rest = &candidate[3..];
        }
    }
    out.push_str(rest);
    out
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let needle_bytes = needle.as_bytes();
    if needle_bytes.is_empty() || needle_bytes.len() > haystack.len() {
        return None;
    }
    haystack
        .as_bytes()
        .windows(needle_bytes.len())
        .position(|w| w.eq_ignore_ascii_case(needle_bytes))
}

fn parse_env_level() -> Level {
    match std::env::var("VMARKET_LOG")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("error") => Level::ERROR,
        Some("warn") => Level::WARN,
        Some("info") => Level::INFO,
        Some("debug") => Level::DEBUG,
        Some("trace") => Level::TRACE,
        _ => Level::INFO,
    }
}

fn install_global_subscriber(subscriber: VmarketSubscriber) {
    let _ = tracing::subscriber::set_global_default(subscriber);
}

/// Global tracing subscriber'ini guvenle ve idempotent bicimde baslatir.
/// Gelistirme (debug) derlemelerinde stderr + rotasyonlu log dosyasina,
/// uretim (release) derlemelerinde yalnizca `app_data_dir/logs/vmarket.log`
/// dosyasina (dosya acilamazsa sessizce stderr fallback'e) yazar.
pub fn init_logging(app_data_dir: Option<&Path>) {
    let max_level = parse_env_level();
    let write_stderr = cfg!(debug_assertions);
    let subscriber = VmarketSubscriber::build(
        app_data_dir,
        max_level,
        write_stderr,
        DEFAULT_MAX_LOG_FILE_BYTES,
        DEFAULT_MAX_ROTATED_FILES,
    );
    install_global_subscriber(subscriber);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn writes_structured_log_lines_to_file_and_filters_noisy_external_targets() {
        let dir = tempdir().expect("tempdir");
        let subscriber = VmarketSubscriber::build(
            Some(dir.path()),
            Level::INFO,
            false,
            DEFAULT_MAX_LOG_FILE_BYTES,
            DEFAULT_MAX_ROTATED_FILES,
        );

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "vmarket_lib::services::sync", pushed = 3_u64, "sync tamamlandi");
            tracing::info!(target: "hyper::client::pool", "gurultulu ucuncu parti info");
            tracing::warn!(target: "hyper::client::pool", "onemli ucuncu parti uyarisi");
        });

        let content = std::fs::read_to_string(dir.path().join("logs").join("vmarket.log"))
            .expect("log dosyasi okunmali");
        assert!(content.contains("[INFO] vmarket_lib::services::sync: sync tamamlandi pushed=3"));
        assert!(
            !content.contains("gurultulu ucuncu parti info"),
            "dis kutuphanelerin INFO loglari filtrelenmeli"
        );
        assert!(
            content.contains("onemli ucuncu parti uyarisi"),
            "dis kutuphanelerin WARN loglari korunmali"
        );
    }

    #[test]
    fn rotates_log_files_and_caps_total_rotated_count() {
        let dir = tempdir().expect("tempdir");
        let subscriber = VmarketSubscriber::build(Some(dir.path()), Level::INFO, false, 200, 2);

        tracing::subscriber::with_default(subscriber, || {
            for idx in 0..25 {
                tracing::info!(
                    target: "vmarket_lib::rotation_test",
                    seq = idx,
                    "rotasyon testi icin yeterli uzunlukta ornek log satiri"
                );
            }
        });

        let logs_dir = dir.path().join("logs");
        assert!(logs_dir.join("vmarket.log").exists());
        assert!(logs_dir.join("vmarket.log.1").exists());
        assert!(logs_dir.join("vmarket.log.2").exists());
        assert!(
            !logs_dir.join("vmarket.log.3").exists(),
            "max_rotated_files=2 siniri asilmamali"
        );
    }

    #[test]
    fn redacts_sensitive_field_names_jwt_bearer_and_url_credentials() {
        let dir = tempdir().expect("tempdir");
        let subscriber = VmarketSubscriber::build(
            Some(dir.path()),
            Level::INFO,
            false,
            DEFAULT_MAX_LOG_FILE_BYTES,
            DEFAULT_MAX_ROTATED_FILES,
        );

        let fake_jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ0ZXN0In0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                target: "vmarket_lib::services::sync",
                auth_token = fake_jwt,
                authorization = "Bearer top-secret-bearer-999",
                detail = %format!("failed auth Bearer inline-bearer-777 url=libsql://admin:superpass@db.turso.io?jwt=query-secret-123 raw={fake_jwt}"),
                "senkronizasyon hatasi"
            );
        });

        let content = std::fs::read_to_string(dir.path().join("logs").join("vmarket.log"))
            .expect("log dosyasi okunmali");
        assert!(!content.contains(fake_jwt), "JWT loglara sizmamali");
        assert!(
            !content.contains("top-secret-bearer-999"),
            "authorization alani maskelenmeli"
        );
        assert!(
            !content.contains("inline-bearer-777"),
            "satir ici Bearer token maskelenmeli"
        );
        assert!(
            !content.contains("superpass"),
            "URL kimlik bilgileri maskelenmeli"
        );
        assert!(
            !content.contains("query-secret-123"),
            "query parametresindeki jwt maskelenmeli"
        );
        assert!(content.contains("auth_token=[REDACTED]"));
        assert!(content.contains("[REDACTED_JWT]"));
    }

    #[test]
    fn gracefully_falls_back_when_log_path_is_unwritable_and_init_is_idempotent() {
        let dir = tempdir().expect("tempdir");
        // app_data_dir yerine normal bir dosya yolu ver -> create_dir_all(file/logs) basarisiz olur
        let blocking_file = dir.path().join("not_a_directory");
        std::fs::write(&blocking_file, b"blocker").expect("blocking file");

        let subscriber = VmarketSubscriber::build(
            Some(&blocking_file),
            Level::INFO,
            false,
            DEFAULT_MAX_LOG_FILE_BYTES,
            DEFAULT_MAX_ROTATED_FILES,
        );
        assert!(
            subscriber.file_writer.is_none(),
            "acilamayan log dizininde file_writer None olmali ve cokmemeli"
        );
        assert!(
            subscriber.write_stderr,
            "dosya acilamadiginda stderr fallback devreye girmeli"
        );

        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(target: "vmarket_lib::test", "fallback guvenli calismali");
        });

        // Global kurulum birden fazla kez cagrilsa bile panik atmamali (test ciktisini kirletmeden)
        install_global_subscriber(VmarketSubscriber::build(
            Some(dir.path()),
            Level::ERROR,
            false,
            DEFAULT_MAX_LOG_FILE_BYTES,
            DEFAULT_MAX_ROTATED_FILES,
        ));
        init_logging(Some(&blocking_file));
        init_logging(None);
    }
}

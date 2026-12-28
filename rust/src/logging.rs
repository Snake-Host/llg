use crate::assets::Layout;
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once, OnceLock};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

pub const LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;
pub const LOG_MAX_FILES: usize = 5;

static REGISTERED_SECRETS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static PANIC_HOOK: Once = Once::new();
static LOG_STORE: OnceLock<Arc<LogStore>> = OnceLock::new();

fn registered_secrets() -> &'static Mutex<Vec<String>> {
    REGISTERED_SECRETS.get_or_init(|| Mutex::new(Vec::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }
}

pub fn log_dir(layout: &Layout) -> PathBuf {
    layout.home.join("logs")
}

pub struct LoggingGuard {
    store: Arc<LogStore>,
}

impl Drop for LoggingGuard {
    fn drop(&mut self) {
        let _ = self.store.flush_all();
    }
}

pub struct RollingFile {
    dir: PathBuf,
    stem: String,
    max_bytes: u64,
    max_files: usize,
    file: File,
    current_size: u64,
}

impl RollingFile {
    pub fn new(
        dir: PathBuf,
        stem: &str,
        max_bytes: u64,
        max_files: usize,
    ) -> Result<Self, String> {
        if max_files == 0 {
            return Err("max_files must be greater than zero".to_string());
        }
        if stem.trim().is_empty() {
            return Err("log file stem must not be empty".to_string());
        }
        fs::create_dir_all(&dir)
            .map_err(|err| format!("failed to create log directory {}: {err}", dir.display()))?;
        let active = dir.join(format!("{stem}.log"));
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&active)
            .map_err(|err| format!("failed to open log file {}: {err}", active.display()))?;
        let current_size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            dir,
            stem: stem.to_string(),
            max_bytes,
            max_files,
            file,
            current_size,
        })
    }

    fn rotated_path(&self, index: usize) -> PathBuf {
        self.dir.join(format!("{}.{index}.log", self.stem))
    }

    fn rotate(&mut self) -> Result<(), String> {
        let active = self.dir.join(format!("{}.log", self.stem));
        let rotated_count = self.max_files.saturating_sub(1);
        if rotated_count == 0 {
            self.file = File::create(&active)
                .map_err(|err| format!("failed to truncate {}: {err}", active.display()))?;
            self.current_size = 0;
            return Ok(());
        }
        let oldest = self.rotated_path(rotated_count);
        let _ = fs::remove_file(&oldest);
        for index in (1..rotated_count).rev() {
            let from = self.rotated_path(index);
            let to = self.rotated_path(index + 1);
            if from.is_file() {
                let _ = fs::remove_file(&to);
                fs::rename(&from, &to).map_err(|err| {
                    format!("failed to rotate log {} to {}: {err}", from.display(), to.display())
                })?;
            }
        }
        fs::rename(&active, self.rotated_path(1)).map_err(|err| {
            format!("failed to rotate active log {}: {err}", active.display())
        })?;
        self.file = File::create(&active)
            .map_err(|err| format!("failed to create new log {}: {err}", active.display()))?;
        self.current_size = 0;
        Ok(())
    }

    pub fn write_log_line(&mut self, line: &str) -> Result<(), String> {
        let mut text = line.to_string();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let bytes = text.as_bytes();
        if self.current_size > 0 && self.current_size + bytes.len() as u64 > self.max_bytes {
            self.rotate()?;
        }
        self.file
            .write_all(bytes)
            .map_err(|err| format!("failed to write log: {err}"))?;
        self.current_size += bytes.len() as u64;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), String> {
        self.file.flush().map_err(|err| format!("failed to flush log: {err}"))
    }
}

pub struct LogStore {
    dir: PathBuf,
    max_bytes: u64,
    max_files: usize,
    files: Mutex<BTreeMap<String, Arc<Mutex<RollingFile>>>>,
}

impl LogStore {
    fn new(layout: &Layout, max_bytes: u64, max_files: usize) -> Result<Self, String> {
        let store = Self {
            dir: log_dir(layout),
            max_bytes,
            max_files,
            files: Mutex::new(BTreeMap::new()),
        };
        store.channel("llg")?;
        Ok(store)
    }

    fn channel(&self, channel: &str) -> Result<Arc<Mutex<RollingFile>>, String> {
        let mut files = self
            .files
            .lock()
            .map_err(|_| "log store lock poisoned".to_string())?;
        if let Some(file) = files.get(channel) {
            return Ok(file.clone());
        }
        let rolling = RollingFile::new(
            self.dir.clone(),
            channel,
            self.max_bytes,
            self.max_files,
        )?;
        let file = Arc::new(Mutex::new(rolling));
        files.insert(channel.to_string(), file.clone());
        Ok(file)
    }

    fn append_line(&self, layout: &Layout, channel: &str, line: &str) -> Result<(), String> {
        let file = self.channel(channel)?;
        let redacted = redact_text(line, &[], layout);
        let mut file = file
            .lock()
            .map_err(|_| "log lock poisoned".to_string())?;
        file.write_log_line(&redacted)
    }

    fn flush_all(&self) -> Result<(), String> {
        let files: Vec<Arc<Mutex<RollingFile>>> = {
            let files = self
                .files
                .lock()
                .map_err(|_| "log store lock poisoned".to_string())?;
            files.values().cloned().collect()
        };
        for file in files {
            let mut file = file
                .lock()
                .map_err(|_| "log lock poisoned".to_string())?;
            file.flush()?;
        }
        Ok(())
    }
}

fn channel_for_component(component: &str) -> &'static str {
    match component.trim().to_ascii_lowercase().as_str() {
        "sing-box" | "sing_box" => "sing-box",
        "speederv2" | "speederv2.exe" | "udpspeeder" | "udpspeeder.exe" => "speederv2",
        "wireguard" | "wireguard.exe" => "wireguard",
        _ => "llg",
    }
}

fn component_log_json(component: &str, line: &str, is_stderr: Option<bool>) -> String {
    let mut fields = serde_json::Map::new();
    fields.insert("message".to_string(), serde_json::Value::String(line.to_string()));
    fields.insert(
        "component".to_string(),
        serde_json::Value::String(component.to_string()),
    );
    if let Some(is_stderr) = is_stderr {
        fields.insert("stderr".to_string(), serde_json::Value::Bool(is_stderr));
    }
    let timestamp = chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.6fZ")
        .to_string();
    serde_json::json!({
        "timestamp": timestamp,
        "level": "INFO",
        "fields": fields,
        "target": "llg::component"
    })
    .to_string()
}

fn write_component_log(layout: &Layout, component: &str, line: &str, is_stderr: Option<bool>) {
    let Some(store) = LOG_STORE.get() else {
        return;
    };
    let channel = channel_for_component(component);
    let payload = component_log_json(component, line, is_stderr);
    if let Err(err) = store.append_line(layout, channel, &payload) {
        tracing::warn!(
            error = %redact_text(&err, &[], layout),
            "failed to write component log"
        );
    }
}

pub fn log_component_line(layout: &Layout, component: &str, line: &str) {
    write_component_log(layout, component, line, None);
}

pub fn register_redaction_secrets(secrets: &[String]) {
    let mut global = registered_secrets().lock().unwrap();
    for secret in secrets {
        let trimmed = secret.trim();
        if !trimmed.is_empty() && !global.iter().any(|existing| existing == trimmed) {
            global.push(trimmed.to_string());
        }
    }
}

fn all_secrets(explicit: &[String]) -> Vec<String> {
    let mut values: Vec<String> = explicit
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if let Ok(global) = registered_secrets().lock() {
        for secret in global.iter() {
            if !values.iter().any(|existing| existing == secret) {
                values.push(secret.clone());
            }
        }
    }
    values.sort_by(|a, b| b.len().cmp(&a.len()));
    values
}

fn replace_ascii_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let hay = haystack.as_bytes();
    let ndl = needle.as_bytes();
    let ndl_lower: Vec<u8> = ndl.iter().map(|b| b.to_ascii_lowercase()).collect();
    let mut output = String::with_capacity(haystack.len());
    let mut index = 0usize;
    while index < hay.len() {
        if index + ndl.len() <= hay.len()
            && hay[index..index + ndl.len()]
                .iter()
                .map(|b| b.to_ascii_lowercase())
                .eq(ndl_lower.iter().copied())
        {
            output.push_str(replacement);
            index += ndl.len();
        } else {
            let ch = haystack[index..].chars().next().unwrap();
            output.push(ch);
            index += ch.len_utf8();
        }
    }
    output
}

fn is_ipv6_token_char(byte: u8) -> bool {
    byte.is_ascii_hexdigit() || byte == b':' || byte == b'.'
}

fn parse_ipv6_side(side: &str, allow_ipv4_tail: bool, groups: &mut usize) -> bool {
    if side.is_empty() {
        return true;
    }
    let tokens: Vec<&str> = side.split(':').collect();
    for (index, token) in tokens.iter().enumerate() {
        if token.is_empty() {
            return false;
        }
        let is_last = index + 1 == tokens.len();
        if allow_ipv4_tail && is_last && token.contains('.') {
            if token.parse::<std::net::Ipv4Addr>().is_err() {
                return false;
            }
            *groups += 2;
        } else if token.len() <= 4 && token.chars().all(|ch| ch.is_ascii_hexdigit()) {
            *groups += 1;
        } else {
            return false;
        }
    }
    true
}

fn looks_like_ipv6(token: &str) -> bool {
    if !token.contains(':') {
        return false;
    }
    let sides: Vec<&str> = token.split("::").collect();
    if sides.len() > 2 {
        return false;
    }
    let mut groups = 0usize;
    if sides.len() == 2 {
        let left = sides[0];
        let right = sides[1];
        if !parse_ipv6_side(right, true, &mut groups) {
            return false;
        }
        if !parse_ipv6_side(left, right.is_empty(), &mut groups) {
            return false;
        }
        groups > 0 && groups < 8
    } else {
        parse_ipv6_side(token, true, &mut groups) && groups == 8
    }
}

fn is_rust_path_ipv6_candidate(token: &str, previous: Option<u8>) -> bool {
    let Some(previous) = previous else {
        return false;
    };
    if !(previous.is_ascii_alphanumeric() || previous == b'_') {
        return false;
    }
    let looks_like_scope = |rest: &str| {
        !rest.is_empty()
            && !rest.contains(':')
            && rest.chars().all(|ch| ch.is_ascii_hexdigit())
    };
    token
        .strip_prefix("::")
        .is_some_and(looks_like_scope)
        || token.strip_suffix("::").is_some_and(looks_like_scope)
}

fn mask_ipv6(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'[' {
            if let Some(close_rel) = input[index + 1..].find(']') {
                let close = index + 1 + close_rel;
                let inner = &input[index + 1..close];
                let candidate = inner.split('%').next().unwrap_or(inner);
                if looks_like_ipv6(candidate) {
                    output.push_str("<IP>");
                    index = close + 1;
                    continue;
                }
            }
        }
        if is_ipv6_token_char(bytes[index])
            && (index == 0 || !is_ipv6_token_char(bytes[index - 1]))
        {
            let start = index;
            while index < bytes.len() && is_ipv6_token_char(bytes[index]) {
                index += 1;
            }
            let token = &input[start..index];
            let previous = start.checked_sub(1).map(|position| bytes[position]);
            if looks_like_ipv6(token) && !is_rust_path_ipv6_candidate(token, previous) {
                output.push_str("<IP>");
            } else {
                output.push_str(token);
            }
            continue;
        }
        let ch = input[index..].chars().next().unwrap();
        output.push(ch);
        index += ch.len_utf8();
    }
    output
}

fn mask_ipv4(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_digit()
            && (index == 0
                || (!bytes[index - 1].is_ascii_digit() && bytes[index - 1] != b'.'))
        {
            if let Some(end) = parse_ipv4_at(bytes, index) {
                output.push_str("<IP>");
                index = end;
                continue;
            }
        }
        let ch = input[index..].chars().next().unwrap();
        output.push(ch);
        index += ch.len_utf8();
    }
    output
}

fn parse_ipv4_at(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start;
    for octet in 0..4 {
        let digits_start = index;
        let mut value: u32 = 0;
        while index < bytes.len() && bytes[index].is_ascii_digit() && index - digits_start < 3 {
            value = value * 10 + (bytes[index] - b'0') as u32;
            index += 1;
        }
        if index == digits_start || value > 255 {
            return None;
        }
        if octet < 3 {
            if index >= bytes.len() || bytes[index] != b'.' {
                return None;
            }
            index += 1;
        }
    }
    if index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'.') {
        return None;
    }
    Some(index)
}

pub fn redact_text(text: &str, secrets: &[String], layout: &Layout) -> String {
    let mut output = text.to_string();
    for secret in all_secrets(secrets) {
        if secret.len() >= 3 {
            output = output.replace(&secret, "[REDACTED]");
        }
    }
    let mut raw_paths: Vec<(String, &str)> = Vec::new();
    let llg_home = layout.home.to_string_lossy().to_string();
    if !llg_home.is_empty() {
        raw_paths.push((llg_home, "<LLG_HOME>"));
    }
    if let Ok(home) = env::var("HOME") {
        if !home.trim().is_empty() {
            raw_paths.push((home, "<HOME>"));
        }
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            raw_paths.push((profile, "<HOME>"));
        }
    }
    let mut paths: Vec<(String, &str)> = Vec::new();
    for (path, replacement) in raw_paths {
        let variants = [
            path.clone(),
            path.replace('\\', "/"),
            path.replace('\\', "\\\\"),
            path.replace('/', "\\"),
        ];
        for variant in variants {
            if !variant.is_empty() && !paths.iter().any(|(existing, _)| existing == &variant) {
                paths.push((variant, replacement));
            }
        }
    }
    paths.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    for (path, replacement) in paths {
        output = replace_ascii_case_insensitive(&output, &path, replacement);
    }
    let masked = mask_ipv6(&output);
    mask_ipv4(&masked)
}

pub struct RedactingWriter {
    file: Arc<Mutex<RollingFile>>,
    layout: Layout,
    pending: Vec<u8>,
}

impl RedactingWriter {
    fn new(file: Arc<Mutex<RollingFile>>, layout: Layout) -> Self {
        Self {
            file,
            layout,
            pending: Vec::new(),
        }
    }

    fn write_chunk(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.pending.extend_from_slice(bytes);
        while let Some(position) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=position).collect();
            let text = String::from_utf8_lossy(&line);
            let redacted = redact_text(text.trim_end_matches(['\r', '\n']), &[], &self.layout);
            let mut file = self
                .file
                .lock()
                .map_err(|_| io::Error::new(io::ErrorKind::Other, "log lock poisoned"))?;
            file.write_log_line(&redacted)
                .map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
        }
        Ok(())
    }
}

impl Write for RedactingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_chunk(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.pending.is_empty() {
            let text = String::from_utf8_lossy(&self.pending).to_string();
            self.pending.clear();
            let redacted = redact_text(&text, &[], &self.layout);
            let mut file = self
                .file
                .lock()
                .map_err(|_| io::Error::new(io::ErrorKind::Other, "log lock poisoned"))?;
            file.write_log_line(&redacted)
                .map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
            file.flush()
                .map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
        } else if let Ok(mut file) = self.file.lock() {
            let _ = file.flush();
        }
        Ok(())
    }
}

impl Drop for RedactingWriter {
    fn drop(&mut self) {
        let _ = Write::flush(self);
    }
}

struct RedactingMakeWriter {
    file: Arc<Mutex<RollingFile>>,
    layout: Layout,
}

impl<'a> MakeWriter<'a> for RedactingMakeWriter {
    type Writer = RedactingWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter::new(self.file.clone(), self.layout.clone())
    }
}

pub fn init_logging(layout: &Layout, level: LogLevel) -> Result<LoggingGuard, String> {
    let selected = env::var("LLG_LOG")
        .ok()
        .and_then(|value| LogLevel::parse(&value))
        .unwrap_or(level);
    let store = Arc::new(LogStore::new(layout, LOG_MAX_BYTES, LOG_MAX_FILES)?);
    let file = store.channel("llg")?;
    let writer = RedactingMakeWriter {
        file,
        layout: layout.clone(),
    };
    let filter = EnvFilter::new(selected.as_str());
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .with_writer(writer)
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|err| format!("failed to initialize logging: {err}"))?;
    let _ = LOG_STORE.set(store.clone());
    PANIC_HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            let payload = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "non-string panic payload".to_string());
            let location = info
                .location()
                .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
                .unwrap_or_else(|| "unknown".to_string());
            let backtrace = std::backtrace::Backtrace::force_capture();
            tracing::error!(panic = %payload, location = %location, backtrace = %backtrace, "panic");
        }));
    });
    Ok(LoggingGuard { store })
}

pub fn log_child_line(layout: &Layout, component: &str, is_stderr: bool, line: &str) {
    write_component_log(layout, component, line, Some(is_stderr));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn layout(tmp: &tempfile::TempDir) -> crate::assets::Layout {
        crate::assets::Layout::new(tmp.path().join("home"))
    }

    #[test]
    fn log_level_parse_and_env_default() {
        assert_eq!(LogLevel::parse("ERROR"), Some(LogLevel::Error));
        assert_eq!(LogLevel::parse("warn"), Some(LogLevel::Warn));
        assert_eq!(LogLevel::parse("Info"), Some(LogLevel::Info));
        assert_eq!(LogLevel::parse("debug"), Some(LogLevel::Debug));
        assert_eq!(LogLevel::parse("TRACE"), Some(LogLevel::Trace));
        assert_eq!(LogLevel::parse("verbose"), None);
        assert_eq!(LogLevel::Info.as_str(), "info");
    }

    #[test]
    fn redact_masks_keys_paths_and_ipv4() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let text = format!(
            "PrivateKey=privkey psk=psk home={} game={} vps=203.0.113.10 lan=10.77.0.2 sing-box=1.14.11",
            layout.home.display(),
            layout.home.join("Game/foo.exe").display()
        );
        let redacted = redact_text(&text, &["privkey".to_string(), "psk".to_string()], &layout);
        assert!(redacted.contains("[REDACTED]"), "{redacted}");
        assert!(redacted.contains("<LLG_HOME>"), "{redacted}");
        assert!(redacted.contains("<IP>"), "{redacted}");
        assert!(redacted.contains("1.14.11"), "{redacted}");
        for forbidden in [
            "privkey",
            "psk",
            &layout.home.to_string_lossy().to_string(),
            "203.0.113.10",
            "10.77.0.2",
        ] {
            assert!(!redacted.contains(forbidden), "leaked {forbidden}: {redacted}");
        }
        assert!(redacted.contains("sing-box=1.14.11"));
    }

    #[test]
    fn redact_masks_ipv6_after_word_prefixes_without_breaking_rust_paths() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let text = r#"src:2001:db8::1 ipv6:2001:db8::1 v6:2001:db8::1 {"target":"llg::component","message":"std::thread llg::engine"}"#;
        let redacted = redact_text(text, &[], &layout);
        assert!(!redacted.contains("2001:db8"), "{redacted}");
        assert!(redacted.contains("llg::component"), "{redacted}");
        assert!(redacted.contains("std::thread"), "{redacted}");
        assert!(redacted.contains("llg::engine"), "{redacted}");
    }

    #[test]
    fn redact_preserves_rust_target_json_paths() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let text = r#"{"target":"llg::component","message":"llg::engine std::thread"}"#;
        let redacted = redact_text(text, &[], &layout);
        assert!(redacted.contains("llg::component"), "{redacted}");
        assert!(redacted.contains("llg::engine"), "{redacted}");
        assert!(redacted.contains("std::thread"), "{redacted}");
    }

    #[test]
    fn redact_masks_ipv6_addresses_without_breaking_timestamps() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let text = "v6=2001:db8::1 bracket=[2001:db8::1]:51820 mapped=::ffff:192.0.2.1 time=2026-12-27T20:44:25.022953Z";
        let redacted = redact_text(text, &[], &layout);
        assert!(!redacted.contains("2001:db8"), "{redacted}");
        assert!(!redacted.contains("192.0.2.1"), "{redacted}");
        assert!(redacted.contains("<IP>"), "{redacted}");
        assert!(redacted.contains("20:44:25"), "{redacted}");
    }

    #[test]
    fn redact_masks_json_escaped_windows_paths_case_insensitively() {
        let tmp = tempfile::TempDir::new().unwrap();
        let win_home = tmp.path().join(r"Users\Alice\AppData\Local\LLG");
        let layout = crate::assets::Layout::new(win_home.clone());
        let dir = tmp.path().join("logs");
        let rolling = RollingFile::new(dir.clone(), "llg", 4096, 3).unwrap();
        let file = std::sync::Arc::new(std::sync::Mutex::new(rolling));
        let mut writer = RedactingWriter::new(file, layout);
        let home_text = win_home.to_string_lossy().to_string();
        let line = serde_json::json!({
            "message": format!(
                "path {home_text} lower {} slash {}",
                home_text.to_ascii_lowercase(),
                home_text.replace('\\', "/")
            )
        })
        .to_string();
        writer.write_all(line.as_bytes()).unwrap();
        writer.write_all(b"\n").unwrap();
        writer.flush().unwrap();
        let content = fs::read_to_string(dir.join("llg.log")).unwrap();
        assert!(!content.contains("Alice"), "{content}");
        assert!(!content.contains("alice"), "{content}");
        assert!(!content.to_ascii_lowercase().contains("users"), "{content}");
        assert!(content.contains("<LLG_HOME>"), "{content}");
    }

    #[test]
    fn rolling_file_rotates_and_retains_oldest_bound() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mut rolling = RollingFile::new(tmp.path().to_path_buf(), "llg", 8, 3).unwrap();
        rolling.write_log_line("one\n").unwrap();
        rolling.write_log_line("two\n").unwrap();
        rolling.write_log_line("three\n").unwrap();
        rolling.write_log_line("four\n").unwrap();
        let names: Vec<String> = fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(names.len() <= 3, "{names:?}");
        assert!(names.contains(&"llg.log".to_string()));
        assert!(names.contains(&"llg.1.log".to_string()));
        let active = fs::read_to_string(tmp.path().join("llg.log")).unwrap();
        assert!(active.contains("four"));
        let rotated = fs::read_to_string(tmp.path().join("llg.1.log")).unwrap();
        assert!(rotated.contains("three"));
        assert!(!names.contains(&"llg.3.log".to_string()));
    }

    #[test]
    fn redacting_writer_sanitizes_complete_lines() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let dir = log_dir(&layout);
        let rolling = RollingFile::new(dir.clone(), "llg", 1024, 3).unwrap();
        let file = std::sync::Arc::new(std::sync::Mutex::new(rolling));
        let mut writer = RedactingWriter::new(file.clone(), layout.clone());
        writer.write_all(b"ip=203.0.113.10 partial").unwrap();
        assert!(
            !dir.join("llg.log").exists()
                || fs::read_to_string(dir.join("llg.log")).unwrap().is_empty()
        );
        writer.write_all(b" done\n").unwrap();
        let content = fs::read_to_string(dir.join("llg.log")).unwrap();
        assert!(!content.contains("203.0.113.10"), "{content}");
        assert!(content.contains("<IP>"), "{content}");
        writer.flush().unwrap();
    }

    #[test]
    fn registered_secrets_are_redacted_by_writer() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        register_redaction_secrets(&["registered-secret-key".to_string()]);
        let dir = log_dir(&layout);
        let rolling = RollingFile::new(dir.clone(), "llg", 1024, 3).unwrap();
        let file = std::sync::Arc::new(std::sync::Mutex::new(rolling));
        let mut writer = RedactingWriter::new(file, layout);
        writer.write_all(b"key registered-secret-key\n").unwrap();
        writer.flush().unwrap();
        let content = fs::read_to_string(dir.join("llg.log")).unwrap();
        assert!(!content.contains("registered-secret-key"), "{content}");
        assert!(content.contains("[REDACTED]"), "{content}");
    }

    #[test]
    fn component_logs_are_separate_and_redacted() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        register_redaction_secrets(&["component-secret".to_string()]);
        let store = LogStore::new(&layout, 4096, 3).unwrap();
        let home = layout.home.to_string_lossy().to_string();
        for channel in ["llg", "sing-box", "speederv2", "wireguard"] {
            store
                .append_line(
                    &layout,
                    channel,
                    &format!(
                        "{channel} component-secret {home}/Game/foo.exe vps=203.0.113.10 v6=2001:db8::1"
                    ),
                )
                .unwrap();
        }
        let dir = log_dir(&layout);
        for (channel, file) in [
            ("llg", "llg.log"),
            ("sing-box", "sing-box.log"),
            ("speederv2", "speederv2.log"),
            ("wireguard", "wireguard.log"),
        ] {
            let content = fs::read_to_string(dir.join(file)).unwrap();
            assert!(content.contains(channel), "{file}: {content}");
            assert!(!content.contains("component-secret"), "{file}: {content}");
            assert!(!content.contains(&home), "{file}: {content}");
            assert!(!content.contains("203.0.113.10"), "{file}: {content}");
            assert!(!content.contains("2001:db8::1"), "{file}: {content}");
            assert!(content.contains("[REDACTED]"), "{file}: {content}");
            assert!(content.contains("<IP>"), "{file}: {content}");
        }
        let llg_only = fs::read_to_string(dir.join("llg.log")).unwrap();
        assert!(!llg_only.contains("sing-box"), "{llg_only}");
        assert!(!llg_only.contains("speederv2"), "{llg_only}");
        assert!(!llg_only.contains("wireguard"), "{llg_only}");
    }

    #[test]
    fn component_rotation_is_per_channel() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let store = LogStore::new(&layout, 8, 3).unwrap();
        store.append_line(&layout, "llg", "llg line").unwrap();
        for index in 0..4 {
            store
                .append_line(&layout, "sing-box", &format!("sing box line {index}"))
                .unwrap();
        }
        let dir = log_dir(&layout);
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert!(names.contains(&"llg.log".to_string()), "{names:?}");
        assert!(!names.contains(&"llg.1.log".to_string()), "{names:?}");
        assert!(names.contains(&"sing-box.log".to_string()), "{names:?}");
        assert!(names.contains(&"sing-box.1.log".to_string()), "{names:?}");
        assert!(names.contains(&"sing-box.2.log".to_string()), "{names:?}");
        assert!(!names.contains(&"sing-box.3.log".to_string()), "{names:?}");
        let active = fs::read_to_string(dir.join("sing-box.log")).unwrap();
        assert!(active.contains("sing box line 3"), "{active}");
        let rotated = fs::read_to_string(dir.join("sing-box.1.log")).unwrap();
        assert!(rotated.contains("sing box line 2"), "{rotated}");
    }

}

//! Helpers shared by the `apifox-gen` CLI for AI/automation workflows:
//! reusing OpenIDEA plugin bindings/settings, filtering by Java class or single
//! API, applying `context-path`, building secret-safe `curl` stdin configs, and
//! formatting structured sync results.
//!
//! Pure logic only (no subprocess or network calls), so everything is testable
//! without Rust HTTP crates, an IDE, or a live Apifox token.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::apifox;
use crate::model::Endpoint;
use crate::rules::RuleBook;

pub const PLUGIN_ID: &str = "lidengyin.apifox-sync";
pub const KEYCHAIN_SERVICE: &str = "ai.l0ng.openidea.plugin.lidengyin.apifox-sync";
pub const DEFAULT_SERVER: &str = "https://api.apifox.com";
pub const DEFAULT_TIMEOUT_MS: u32 = 60_000;

const MODES: [(&str, &str); 4] = [
    ("智能合并", "AUTO_MERGE"),
    ("覆盖所有字段", "OVERWRITE_EXISTING"),
    ("不导入", "KEEP_EXISTING"),
    ("保留两者", "CREATE_NEW"),
];

const NAMINGS: [(&str, &str); 7] = [
    ("保持原样", "original"),
    ("小驼峰", "camel"),
    ("大驼峰", "pascal"),
    ("下划线", "snake"),
    ("短横线", "kebab"),
    ("全小写", "flat"),
    ("全大写", "upper"),
];

const HTTP_VERBS: &[&str] = &[
    "GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS", "TRACE",
];

/// Global plugin options stored in OpenIDEA's `settings.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommonOptions {
    pub server: Option<String>,
    pub endpoint_mode: Option<String>,
    pub schema_mode: Option<String>,
    pub naming: Option<String>,
    pub update_folder: Option<bool>,
}

/// One module (or `rule_module`) -> Apifox target binding, matching the
/// plugin shell's stored JSON schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub enabled: bool,
    pub name: String,
    pub path: String,
    pub project_id: String,
    pub project_name: String,
    pub branch_id: Option<u64>,
    pub branch_name: String,
    pub module_id: Option<u64>,
    pub module_name: String,
    pub endpoint_folder_id: Option<u64>,
    pub endpoint_folder_name: String,
    pub schema_folder_id: Option<u64>,
    pub endpoint_mode: String,
    pub schema_mode: String,
    pub naming: String,
    pub update_folder: bool,
    pub rule_module: String,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            enabled: true,
            name: String::new(),
            path: String::new(),
            project_id: String::new(),
            project_name: String::new(),
            branch_id: None,
            branch_name: String::new(),
            module_id: None,
            module_name: String::new(),
            endpoint_folder_id: None,
            endpoint_folder_name: String::new(),
            schema_folder_id: None,
            endpoint_mode: "AUTO_MERGE".into(),
            schema_mode: "AUTO_MERGE".into(),
            naming: "original".into(),
            update_folder: false,
            rule_module: String::new(),
        }
    }
}

impl Binding {
    pub fn from_json(v: &Value) -> Self {
        Self {
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            name: json_text(v, "name"),
            path: json_text(v, "path"),
            project_id: json_cell(v, "projectId"),
            project_name: json_text(v, "projectName"),
            branch_id: json_u64(v, "branchId"),
            branch_name: json_text(v, "branchName"),
            module_id: json_u64(v, "moduleId"),
            module_name: json_text(v, "moduleName"),
            endpoint_folder_id: json_u64(v, "endpointFolderId"),
            endpoint_folder_name: json_text(v, "endpointFolderName"),
            schema_folder_id: json_u64(v, "schemaFolderId"),
            endpoint_mode: mode_value(&json_text(v, "endpointMode")).to_string(),
            schema_mode: mode_value(&json_text(v, "schemaMode")).to_string(),
            naming: naming_value(&json_text(v, "naming")).to_string(),
            update_folder: v.get("updateFolder").and_then(Value::as_bool).unwrap_or(false),
            rule_module: json_text(v, "ruleModule"),
        }
    }

    pub fn apply_common(&mut self, opts: &CommonOptions) {
        if let Some(m) = &opts.endpoint_mode {
            self.endpoint_mode = m.clone();
        }
        if let Some(m) = &opts.schema_mode {
            self.schema_mode = m.clone();
        }
        if let Some(n) = &opts.naming {
            self.naming = n.clone();
        }
        if let Some(u) = opts.update_folder {
            self.update_folder = u;
        }
    }

    pub fn display(&self) -> String {
        if !self.rule_module.trim().is_empty() {
            self.rule_module.clone()
        } else if !self.name.trim().is_empty() {
            self.name.clone()
        } else if !self.path.trim().is_empty() {
            self.path.clone()
        } else {
            "（项目根）".into()
        }
    }

    pub fn branch_label(&self) -> String {
        if self.branch_name.is_empty() {
            "(主分支)".into()
        } else {
            self.branch_name.clone()
        }
    }

    pub fn module_label(&self) -> String {
        if self.module_name.is_empty() {
            "(默认模块)".into()
        } else {
            self.module_name.clone()
        }
    }

    pub fn folder_label(&self) -> String {
        if !self.endpoint_folder_name.is_empty() {
            self.endpoint_folder_name.clone()
        } else if let Some(id) = self.endpoint_folder_id {
            format!("目录 #{id}")
        } else {
            "根目录".into()
        }
    }

    pub fn to_import_options(&self) -> apifox::ImportOptions {
        apifox::ImportOptions {
            branch_id: self.branch_id,
            module_id: self.module_id,
            endpoint_folder_id: self.endpoint_folder_id,
            schema_folder_id: self.schema_folder_id,
            endpoint_mode: self.endpoint_mode.clone(),
            schema_mode: self.schema_mode.clone(),
            update_folder: self.update_folder,
        }
    }

    pub fn to_target_json(&self) -> Value {
        json!({
            "binding": self.display(),
            "path": self.path,
            "ruleModule": self.rule_module,
            "projectId": self.project_id,
            "projectName": self.project_name,
            "branchId": self.branch_id,
            "branchName": self.branch_label(),
            "moduleId": self.module_id,
            "moduleName": self.module_label(),
            "endpointFolderId": self.endpoint_folder_id,
            "endpointFolderName": self.folder_label(),
            "schemaFolderId": self.schema_folder_id,
            "endpointMode": self.endpoint_mode,
            "schemaMode": self.schema_mode,
            "naming": self.naming,
            "updateFolder": self.update_folder,
        })
    }
}

/// Resolved project configuration loaded from OpenIDEA storage / `.apifox-sync.json`.
#[derive(Debug, Clone)]
pub struct ProjectConfig {
    pub root: PathBuf,
    pub server: String,
    pub bindings: Vec<Binding>,
    pub source: String,
    pub common: CommonOptions,
}

/// Parsed single-API selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiSelector {
    MethodAndPath { method: String, path: String },
    PathOnly { path: String },
    ClassMethod { class: String, method: String },
    MethodOnly { method: String },
}

impl ApiSelector {
    pub fn parse(raw: &str, has_class_filter: bool) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("API 选择器不能为空".into());
        }
        if let Some((class, method)) = trimmed.split_once('#') {
            let class = class.trim();
            let method = method.trim();
            if class.is_empty() || method.is_empty() {
                return Err(format!(
                    "无效的 API 选择器「{raw}」，格式应为 ClassName#methodName"
                ));
            }
            return Ok(Self::ClassMethod {
                class: class.to_string(),
                method: method.to_string(),
            });
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() == 2 {
            let verb = parts[0].to_ascii_uppercase();
            if HTTP_VERBS.contains(&verb.as_str()) && parts[1].starts_with('/') {
                return Ok(Self::MethodAndPath {
                    method: verb,
                    path: normalize_api_path(parts[1]),
                });
            }
        }
        if parts.len() == 1 {
            let token = parts[0];
            if token.starts_with('/') {
                return Ok(Self::PathOnly {
                    path: normalize_api_path(token),
                });
            }
            if has_class_filter {
                return Ok(Self::MethodOnly {
                    method: token.to_string(),
                });
            }
        }
        Err(format!(
            "无法识别的 API 选择器「{raw}」；支持格式：\"POST /path\"、\"ClassName#method\"、\"/path\"，或配合 --class 使用 \"method\""
        ))
    }
}

/// Locates OpenIDEA's data directory (supports `OPENIDEA_DATA_DIR` override and
/// `/Users/<USER>` fallback when `$HOME` is redirected by a sandbox/profile).
pub fn openidea_data_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("OPENIDEA_DATA_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let p = PathBuf::from(home).join("Library/Application Support/ai.l0ng.openidea");
            if p.is_dir() {
                return Some(p);
            }
        }
        let user = std::env::var("USER").or_else(|_| std::env::var("LOGNAME"));
        if let Ok(user) = user {
            let trimmed = user.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from("/Users")
                    .join(trimmed)
                    .join("Library/Application Support/ai.l0ng.openidea");
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
        None
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var("APPDATA")
            .ok()
            .map(|d| PathBuf::from(d).join("ai.l0ng.openidea"))
            .filter(|p| p.is_dir())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let p = PathBuf::from(xdg).join("ai.l0ng.openidea");
            if p.is_dir() {
                return Some(p);
            }
        }
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join(".local/share/ai.l0ng.openidea"))
            .filter(|p| p.is_dir())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", unix)))]
    {
        None
    }
}

/// Parses one OpenIDEA plugin storage file: 2-byte little-endian key length +
/// UTF-8 key + UTF-8 value.
pub fn parse_storage_entry(raw: &[u8]) -> Option<(String, String)> {
    if raw.len() < 2 {
        return None;
    }
    let klen = u16::from_le_bytes([raw[0], raw[1]]) as usize;
    let end = 2usize.checked_add(klen)?;
    if end > raw.len() {
        return None;
    }
    let key = std::str::from_utf8(&raw[2..end]).ok()?.to_string();
    let val = std::str::from_utf8(&raw[end..]).ok()?.to_string();
    Some((key, val))
}

/// Reads all key-value entries from an OpenIDEA plugin `storage/` directory.
pub fn read_storage_map(storage_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(entries) = std::fs::read_dir(storage_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read(&path) else {
            continue;
        };
        if let Some((k, v)) = parse_storage_entry(&raw) {
            out.insert(normalize_storage_key(&k), v);
        }
    }
    out
}

fn normalize_storage_key(key: &str) -> String {
    if let Some((prefix, rest)) = key.split_once(':') {
        let norm = rest.replace('\\', "/");
        format!("{prefix}:{}", norm.trim_end_matches('/'))
    } else {
        key.to_string()
    }
}

/// Parses `plugins."lidengyin.apifox-sync"` from OpenIDEA's `settings.toml`
/// (supports both top-level `plugins = { ... }` inline tables and
/// `[plugins."lidengyin.apifox-sync"]` sections).
pub fn parse_plugin_settings(toml_text: &str, plugin_id: &str) -> CommonOptions {
    let mut opts = CommonOptions::default();
    let mut table_text: Option<String> = None;
    let mut section_mode = false;
    let mut in_plugin_section = false;
    let target_section = format!("[plugins.\"{plugin_id}\"]");
    let target_section_single = format!("[plugins.'{plugin_id}']");

    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section_mode = true;
            in_plugin_section = trimmed == target_section || trimmed == target_section_single;
            continue;
        }
        if in_plugin_section {
            if let Some((k, v)) = split_kv(trimmed) {
                apply_setting_kv(&mut opts, k, v);
            }
            continue;
        }
        if !section_mode {
            if let Some((k, v)) = split_kv(trimmed) {
                if k == "plugins" && v.starts_with('{') {
                    if let Some(inline) = extract_inline_table_value(v, plugin_id) {
                        table_text = Some(inline);
                    }
                }
            }
        }
    }

    if let Some(inner) = table_text {
        for pair in split_toml_inline_entries(&inner) {
            if let Some((k, v)) = split_kv(pair.trim()) {
                apply_setting_kv(&mut opts, k, v);
            }
        }
    }
    opts
}

fn apply_setting_kv(opts: &mut CommonOptions, raw_key: &str, raw_val: &str) {
    let key = unquote_toml(raw_key);
    let val = strip_inline_comment(raw_val).trim();
    match key.as_str() {
        "server" => {
            let s = unquote_toml(val).trim_end_matches('/').to_string();
            if s.starts_with("http://") || s.starts_with("https://") {
                opts.server = Some(s);
            }
        }
        "endpointMode" => opts.endpoint_mode = Some(mode_value(&unquote_toml(val)).to_string()),
        "schemaMode" => opts.schema_mode = Some(mode_value(&unquote_toml(val)).to_string()),
        "naming" => opts.naming = Some(naming_value(&unquote_toml(val)).to_string()),
        "updateFolder" => match val {
            "true" => opts.update_folder = Some(true),
            "false" => opts.update_folder = Some(false),
            _ => {}
        },
        _ => {}
    }
}

fn split_kv(text: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if q == '"' && ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '=' => return Some((text[..i].trim(), text[i + 1..].trim())),
            _ => {}
        }
    }
    None
}

fn extract_inline_table_value(table: &str, target_key: &str) -> Option<String> {
    let trimmed = table.trim();
    let inner = trimmed.strip_prefix('{')?;
    let end = find_matching_delim(inner, '{', '}')?;
    for entry in split_toml_inline_entries(&inner[..end]) {
        if let Some((k, v)) = split_kv(entry.trim()) {
            if unquote_toml(k) == target_key {
                let v = v.trim();
                if let Some(sub) = v.strip_prefix('{') {
                    if let Some(sub_end) = find_matching_delim(sub, '{', '}') {
                        return Some(sub[..sub_end].to_string());
                    }
                }
            }
        }
    }
    None
}

fn split_toml_inline_entries(inner: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut brace = 0i32;
    let mut bracket = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in inner.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if q == '"' && ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '{' => brace += 1,
            '}' => brace -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            ',' if brace == 0 && bracket == 0 => {
                let seg = inner[start..i].trim();
                if !seg.is_empty() {
                    out.push(seg);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn find_matching_delim(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 1i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if q == '"' && ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn strip_inline_comment(text: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if q == '"' && ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '#' => return &text[..i],
            _ => {}
        }
    }
    text
}

fn unquote_toml(text: &str) -> String {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(rest.len());
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if let Some(rest) = t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        rest.to_string()
    } else {
        t.to_string()
    }
}

/// Loads bindings and options matching OpenIDEA plugin behaviour:
/// storage -> `.apifox-sync.json` -> legacy storage, walking up parent
/// directories so running from a submodule still finds the project root binding.
pub fn load_project_config(start_dir: &Path, data_dir: Option<&Path>) -> ProjectConfig {
    let canonical = std::fs::canonicalize(start_dir).unwrap_or_else(|_| start_dir.to_path_buf());
    let common = data_dir
        .and_then(|d| std::fs::read_to_string(d.join("settings.toml")).ok())
        .map(|text| parse_plugin_settings(&text, PLUGIN_ID))
        .unwrap_or_default();
    let storage = data_dir
        .map(|d| {
            read_storage_map(
                &d.join("plugins")
                    .join(".data")
                    .join(PLUGIN_ID)
                    .join("storage"),
            )
        })
        .unwrap_or_default();

    let mut found_root: Option<PathBuf> = None;
    let mut found_bindings: Vec<Binding> = Vec::new();
    let mut found_source = "none";

    for dir in canonical.ancestors() {
        let dir_key = path_key(dir);
        let mapping_key = format!("apifox.mappings:{dir_key}");
        if let Some(raw) = storage.get(&mapping_key) {
            let mut rows = parse_bindings_json(raw);
            rows.retain(|m| m.enabled && !m.project_id.is_empty());
            if !rows.is_empty() {
                found_root = Some(dir.to_path_buf());
                found_bindings = rows;
                found_source = "openidea-storage";
                break;
            }
        }
        let sync_file = dir.join(".apifox-sync.json");
        if sync_file.is_file() {
            if let Ok(text) = std::fs::read_to_string(&sync_file) {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    if let Some(items) = value.get("mappings").and_then(Value::as_array) {
                        let mut rows: Vec<Binding> =
                            items.iter().map(Binding::from_json).collect();
                        rows.retain(|m| m.enabled && !m.project_id.is_empty());
                        if !rows.is_empty() {
                            found_root = Some(dir.to_path_buf());
                            found_bindings = rows;
                            found_source = ".apifox-sync.json";
                            break;
                        }
                    }
                }
            }
        }
        if let Some(legacy) = legacy_binding(&storage, dir, &dir_key) {
            found_root = Some(dir.to_path_buf());
            found_bindings = vec![legacy];
            found_source = "openidea-legacy";
            break;
        }
    }

    let root = found_root.unwrap_or(canonical);
    for b in &mut found_bindings {
        b.apply_common(&common);
    }
    let root_key = path_key(&root);
    let server = resolve_server(&common, &storage, &root_key);

    ProjectConfig {
        root,
        server,
        bindings: found_bindings,
        source: found_source.to_string(),
        common,
    }
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

fn parse_bindings_json(raw: &str) -> Vec<Binding> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Array(items)) => items.iter().map(Binding::from_json).collect(),
        _ => Vec::new(),
    }
}

fn legacy_binding(storage: &HashMap<String, String>, dir: &Path, dir_key: &str) -> Option<Binding> {
    let project = storage
        .get(&format!("apifox.project_id:{dir_key}"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if project.is_empty() {
        return None;
    }
    let branch = storage
        .get(&format!("apifox.branch:{dir_key}"))
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let module = storage
        .get(&format!("apifox.module:{dir_key}:0"))
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("项目")
        .to_string();
    Some(Binding {
        name,
        project_id: project,
        branch_id: branch.as_ref().and_then(|v| json_u64(v, "id")),
        branch_name: branch
            .as_ref()
            .map(|v| json_text(v, "name"))
            .unwrap_or_default(),
        module_id: module.as_ref().and_then(|v| json_u64(v, "id")),
        module_name: module
            .as_ref()
            .map(|v| json_text(v, "name"))
            .unwrap_or_default(),
        ..Binding::default()
    })
}

fn resolve_server(common: &CommonOptions, storage: &HashMap<String, String>, root_key: &str) -> String {
    if let Some(s) = &common.server {
        if s != DEFAULT_SERVER {
            return s.clone();
        }
    }
    if let Some(saved) = storage.get(&format!("apifox.server:{root_key}")) {
        let trimmed = saved.trim().trim_end_matches('/');
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return trimmed.to_string();
        }
    }
    DEFAULT_SERVER.to_string()
}

pub fn rewrite_server(url: &str, base: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.is_empty() || base == DEFAULT_SERVER {
        url.to_string()
    } else {
        url.replacen(DEFAULT_SERVER, base, 1)
    }
}

/// Exact parity with plugin shell's `binding_for`: `rule_module` match wins,
/// otherwise the deepest bound code module directory holding `source`.
pub fn binding_for(bindings: &[Binding], module: &str, source: &str) -> Option<usize> {
    let module = module.trim();
    if !module.is_empty() {
        if let Some(i) = bindings
            .iter()
            .position(|b| rule_modules(&b.rule_module).iter().any(|m| m == module))
        {
            return Some(i);
        }
    }
    bindings
        .iter()
        .enumerate()
        .filter(|(_, b)| b.rule_module.trim().is_empty() && crate::in_module(source, &b.path))
        .max_by_key(|(_, b)| b.path.len())
        .map(|(i, _)| i)
}

pub fn rule_modules(text: &str) -> Vec<String> {
    text.split([',', '，'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Strictly parses a `--delete` target: requires explicit `"METHOD /path"`.
pub fn parse_delete_target(raw: &str) -> Result<(String, String), String> {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() != 2 {
        return Err(format!(
            "无效的 --delete 目标「{raw}」；必须显式指定 \"METHOD /path\"（例如 \"POST /home/old\"）"
        ));
    }
    let verb = parts[0].to_ascii_uppercase();
    if !HTTP_VERBS.contains(&verb.as_str()) || !parts[1].starts_with('/') {
        return Err(format!(
            "无效的 --delete 目标「{raw}」；HTTP 方法或路径不合法（示例：\"POST /home/old\"）"
        ));
    }
    Ok((verb, normalize_api_path(parts[1])))
}

/// Matches remote Apifox endpoints by exact HTTP method and normalized path
/// (filtering by `module_id` when the binding targets a specific module).
pub fn match_remote_endpoints<'a>(
    remote: &'a [apifox::RemoteEndpoint],
    method: &str,
    path: &str,
    module_id: Option<u64>,
) -> Vec<&'a apifox::RemoteEndpoint> {
    let target_path = normalize_api_path(path);
    remote
        .iter()
        .filter(|e| {
            if let Some(mid) = module_id {
                if e.module_id != Some(mid) {
                    return false;
                }
            }
            e.method.eq_ignore_ascii_case(method) && normalize_api_path(&e.path) == target_path
        })
        .collect()
}

/// Selects a single target binding for `--delete` when `--project` is not given.
pub fn resolve_delete_binding(
    bindings: &[Binding],
    code_module: Option<&str>,
) -> Result<Binding, String> {
    if bindings.is_empty() {
        return Err("未找到 Apifox 绑定配置（请先在 OpenIDEA 绑定模块、配置 .apifox-sync.json 或传 --project）".into());
    }
    if let Some(cm) = code_module {
        let cm = cm.trim().trim_end_matches('/');
        if let Some(b) = bindings.iter().find(|b| {
            (!b.path.is_empty() && b.path.trim_end_matches('/') == cm)
                || (!b.name.is_empty() && b.name == cm)
                || rule_modules(&b.rule_module).iter().any(|m| m == cm)
        }) {
            return Ok(b.clone());
        }
        let avail: Vec<String> = bindings.iter().map(Binding::display).collect();
        return Err(format!(
            "未找到模块「{cm}」对应的绑定；当前已绑定：{}",
            avail.join("、")
        ));
    }
    let first = &bindings[0];
    let same_target = bindings.iter().all(|b| {
        b.project_id == first.project_id
            && b.branch_id == first.branch_id
            && b.module_id == first.module_id
    });
    if same_target {
        return Ok(first.clone());
    }
    let avail: Vec<String> = bindings
        .iter()
        .map(|b| format!("{} -> 项目 {}", b.display(), b.project_id))
        .collect();
    Err(format!(
        "当前项目绑定了多个不同的 Apifox 目标，请传 --code-module 或 --project 指定删除目标：{}",
        avail.join("；")
    ))
}

/// Groups endpoint indices by matched binding index; returns `(batches, unbound)`.
pub fn plan_batches(
    bindings: &[Binding],
    endpoints: &[Endpoint],
) -> (BTreeMap<usize, Vec<usize>>, Vec<usize>) {
    let mut grouped: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut unbound = Vec::new();
    for (i, ep) in endpoints.iter().enumerate() {
        match binding_for(bindings, &ep.module, &ep.source) {
            Some(bi) => grouped.entry(bi).or_default().push(i),
            None => unbound.push(i),
        }
    }
    (grouped, unbound)
}

/// Resolves a `--class` query (simple name, FQN, or relative/absolute `.java`
/// path) to a unique project-relative file path.
pub fn resolve_class_path(paths: &[String], query: &str, root: &Path) -> Result<String, String> {
    let matches = match_class_paths(paths, query, root);
    match matches.len() {
        0 => Err(format!("未找到 Java 类：{query}")),
        1 => Ok(matches[0].clone()),
        _ => Err(format!(
            "Java 类「{query}」匹配到多个文件，请改用全限定名或相对路径：{}",
            matches.join(", ")
        )),
    }
}

pub fn match_class_paths(paths: &[String], query: &str, root: &Path) -> Vec<String> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let root_norm = path_key(root);
    let q_norm = q.replace('\\', "/");

    let is_path = q_norm.contains('/') || q_norm.to_ascii_lowercase().ends_with(".java");
    if is_path {
        let rel = if !root_norm.is_empty() {
            let root_prefix = format!("{root_norm}/");
            if q_norm == root_norm {
                String::new()
            } else if let Some(rest) = q_norm.strip_prefix(&root_prefix) {
                rest.to_string()
            } else {
                q_norm.trim_start_matches('/').to_string()
            }
        } else {
            q_norm.trim_start_matches('/').to_string()
        };
        let target = if rel.to_ascii_lowercase().ends_with(".java") {
            rel
        } else {
            format!("{rel}.java")
        };
        let exact: Vec<String> = paths
            .iter()
            .filter(|p| p.eq_ignore_ascii_case(&target))
            .cloned()
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        let suffix = format!("/{target}");
        return paths
            .iter()
            .filter(|p| {
                let p_low = p.to_ascii_lowercase();
                let s_low = suffix.to_ascii_lowercase();
                p_low.ends_with(&s_low)
            })
            .cloned()
            .collect();
    }

    if q_norm.contains('.') {
        let target = format!("{}.java", q_norm.replace('.', "/"));
        let suffix = format!("/{target}");
        return paths
            .iter()
            .filter(|p| {
                let p_low = p.to_ascii_lowercase();
                p_low.eq_ignore_ascii_case(&target) || p_low.ends_with(&suffix.to_ascii_lowercase())
            })
            .cloned()
            .collect();
    }

    paths
        .iter()
        .filter(|p| file_stem(p) == q_norm)
        .cloned()
        .collect()
}

/// Selects endpoint indices matching the given API selectors.
pub fn select_by_api_selectors(
    endpoints: &[Endpoint],
    selectors: &[ApiSelector],
    root: &Path,
) -> Result<Vec<usize>, String> {
    let mut picked: Vec<usize> = Vec::new();
    for sel in selectors {
        let hits: Vec<usize> = match sel {
            ApiSelector::MethodAndPath { method, path } => endpoints
                .iter()
                .enumerate()
                .filter(|(_, ep)| {
                    ep.method.eq_ignore_ascii_case(method)
                        && normalize_api_path(&ep.path) == *path
                })
                .map(|(i, _)| i)
                .collect(),
            ApiSelector::PathOnly { path } => {
                let matches: Vec<usize> = endpoints
                    .iter()
                    .enumerate()
                    .filter(|(_, ep)| normalize_api_path(&ep.path) == *path)
                    .map(|(i, _)| i)
                    .collect();
                if matches.len() > 1 {
                    let list: Vec<String> = matches
                        .iter()
                        .map(|&i| format!("{} {} ({})", endpoints[i].method, endpoints[i].path, endpoints[i].operation_id))
                        .collect();
                    return Err(format!(
                        "路径「{path}」匹配到多个接口，请加上 HTTP 方法：{}",
                        list.join("；")
                    ));
                }
                matches
            }
            ApiSelector::ClassMethod { class, method } => {
                let all_sources: Vec<String> = {
                    let mut v: Vec<String> = endpoints.iter().map(|e| e.source.clone()).collect();
                    v.sort();
                    v.dedup();
                    v
                };
                let matched_sources = match_class_paths(&all_sources, class, root);
                if matched_sources.len() > 1 {
                    return Err(format!(
                        "类「{class}」匹配到多个文件，请改用全限定名或路径：{}",
                        matched_sources.join(", ")
                    ));
                }
                endpoints
                    .iter()
                    .enumerate()
                    .filter(|(_, ep)| {
                        let source_ok = if matched_sources.is_empty() {
                            false
                        } else {
                            matched_sources.iter().any(|s| s == &ep.source)
                        };
                        let op_ok = operation_matches_method(&ep.operation_id, method)
                            || (source_ok
                                && operation_matches_class_and_method(
                                    &ep.operation_id,
                                    file_stem(&ep.source),
                                    method,
                                ));
                        (source_ok && op_ok)
                            || (matched_sources.is_empty()
                                && !class.contains('/')
                                && !class.contains('.')
                                && operation_matches_class_and_method(&ep.operation_id, class, method))
                    })
                    .map(|(i, _)| i)
                    .collect()
            }
            ApiSelector::MethodOnly { method } => endpoints
                .iter()
                .enumerate()
                .filter(|(_, ep)| operation_matches_method(&ep.operation_id, method))
                .map(|(i, _)| i)
                .collect(),
        };

        if hits.is_empty() {
            return Err(format!(
                "未匹配到 API「{}」；当前扫描到的接口（最多展示 20 条）：{}",
                format_selector(sel),
                format_candidates(endpoints)
            ));
        }
        for i in hits {
            if !picked.contains(&i) {
                picked.push(i);
            }
        }
    }
    picked.sort_unstable();
    Ok(picked)
}

fn format_selector(sel: &ApiSelector) -> String {
    match sel {
        ApiSelector::MethodAndPath { method, path } => format!("{method} {path}"),
        ApiSelector::PathOnly { path } => path.clone(),
        ApiSelector::ClassMethod { class, method } => format!("{class}#{method}"),
        ApiSelector::MethodOnly { method } => method.clone(),
    }
}

fn format_candidates(endpoints: &[Endpoint]) -> String {
    if endpoints.is_empty() {
        return "（无）".into();
    }
    let items: Vec<String> = endpoints
        .iter()
        .take(20)
        .map(|ep| format!("{} {} [{}]", ep.method, ep.path, ep.operation_id))
        .collect();
    let more = endpoints.len().saturating_sub(20);
    if more > 0 {
        format!("{} …另有 {more} 个", items.join(", "))
    } else {
        items.join(", ")
    }
}

fn operation_matches_method(operation_id: &str, method: &str) -> bool {
    match operation_id.split_once('_') {
        Some((_, m)) => m == method,
        None => false,
    }
}

fn operation_matches_class_and_method(operation_id: &str, class: &str, method: &str) -> bool {
    let prefix = format!("{}_", lower_first(class));
    operation_id.strip_prefix(&prefix) == Some(method)
}

fn lower_first(s: &str) -> String {
    let mut it = s.chars();
    match it.next() {
        Some(c) => c.to_lowercase().collect::<String>() + it.as_str(),
        None => String::new(),
    }
}

pub fn normalize_api_path(path: &str) -> String {
    let p = path.trim();
    let with_slash = if p.starts_with('/') {
        p.to_string()
    } else {
        format!("/{p}")
    };
    let trimmed = with_slash.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".into()
    } else {
        trimmed.to_string()
    }
}

fn file_stem(path: &str) -> &str {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.strip_suffix(".java").unwrap_or(base)
}

/// Skips build artifacts and test sources, matching OpenIDEA plugin's `is_doc_source`.
pub fn is_doc_source(path: &str) -> bool {
    let norm = format!("/{}", path.replace('\\', "/").to_ascii_lowercase());
    const SKIP: &[&str] = &[
        "/target/",
        "/build/",
        "/out/",
        "/.git/",
        "/node_modules/",
        "/.idea/",
        "/src/test/",
    ];
    !SKIP.iter().any(|s| norm.contains(s))
}

/// Reads `http.timeOut` from the root rule config, falling back to 60s.
pub fn http_timeout_ms(book: &RuleBook) -> u32 {
    book.for_path("")
        .simple("http.timeOut")
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_TIMEOUT_MS)
}

/// Extracts `server.servlet.context-path` / `server.context-path` / `context-path:`.
pub fn read_context(text: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with("//") {
            continue;
        }
        for key in ["server.servlet.context-path", "server.context-path"] {
            if let Some(rest) = t.strip_prefix(key) {
                if let Some(value) = rest.trim_start().strip_prefix('=') {
                    let value = clean_value(value);
                    if !value.is_empty() {
                        return Some(value);
                    }
                }
            }
        }
        if let Some(rest) = t.strip_prefix("context-path:") {
            let value = clean_value(rest);
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

fn clean_value(value: &str) -> String {
    value.trim().trim_matches('"').trim_matches('\'').to_string()
}

/// Exact parity with plugin shell's `context_for`.
pub fn context_for(source: &str, contexts: &[(String, String)]) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for (dir, prefix) in contexts {
        let module = config_module(dir);
        if !crate::in_module(source, module) {
            continue;
        }
        let depth = module.split('/').filter(|s| !s.is_empty()).count();
        if best.map(|(d, _)| depth > d).unwrap_or(true) {
            best = Some((depth, prefix));
        }
    }
    best.map(|(_, prefix)| prefix.to_string())
}

fn config_module(dir: &str) -> &str {
    let dir = dir.trim_end_matches('/');
    match dir
        .find("/src/main/")
        .or_else(|| dir.strip_prefix("src/main/").map(|_| 0))
    {
        Some(i) => &dir[..i],
        None => dir,
    }
}

/// Strips optional `Bearer ` prefix and surrounding whitespace from a token.
pub fn normalize_token(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

/// Builds stdin config for `curl --config -`, keeping the Bearer token out of
/// process `argv`.
pub fn curl_config_text(url: &str, headers: &[(String, String)], token: &str) -> Result<String, String> {
    let placeholder = format!("{{{{secret:{}}}}}", apifox::SECRET_NAME);
    let mut out = format!("url = \"{}\"\n", curl_escape(url)?);
    for (k, v) in headers {
        let resolved = if v.contains(&placeholder) {
            v.replace(&placeholder, token)
        } else {
            v.clone()
        };
        let line = format!("{k}: {resolved}");
        out.push_str(&format!("header = \"{}\"\n", curl_escape(&line)?));
    }
    Ok(out)
}

fn curl_escape(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' | '\n' => return Err("请求头或 URL 不能包含换行符".into()),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    Ok(out)
}

/// Parses `curl --write-out '\n%{http_code}'` output into `(status, body)`.
pub fn parse_curl_output(stdout: &str) -> Result<(u16, String), String> {
    let trimmed = stdout.trim_end_matches(&['\r', '\n'][..]);
    let (body, code_raw) = trimmed.rsplit_once('\n').unwrap_or(("", trimmed));
    let status = code_raw
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("无法解析 HTTP 状态码：{}", code_raw.trim()))?;
    Ok((status, body.to_string()))
}

fn mode_value(label: &str) -> &'static str {
    MODES
        .iter()
        .find(|(l, m)| *l == label || *m == label)
        .map(|(_, m)| *m)
        .unwrap_or("AUTO_MERGE")
}

fn naming_value(label: &str) -> &'static str {
    NAMINGS
        .iter()
        .find(|(l, v)| *l == label || *v == label)
        .map(|(_, v)| *v)
        .unwrap_or("original")
}

fn json_text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn json_cell(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn json_u64(v: &Value, key: &str) -> Option<u64> {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Endpoint;

    fn ep(method: &str, path: &str, source: &str, op_id: &str, module: &str) -> Endpoint {
        Endpoint {
            method: method.into(),
            path: path.into(),
            tag: "tag".into(),
            summary: op_id.into(),
            description: String::new(),
            operation_id: op_id.into(),
            params: Vec::new(),
            body: None,
            responses: Vec::new(),
            deprecated: false,
            line: 1,
            source: source.into(),
            module: module.into(),
            folder: None,
            tags: None,
            status: None,
            prefixed: false,
        }
    }

    #[test]
    fn parses_openidea_storage_u16_le_prefix() {
        let key = "apifox.mappings:/repo/demo";
        let val = r#"[{"projectId":"9175119","path":"smart-system"}]"#;
        let mut raw = (key.len() as u16).to_le_bytes().to_vec();
        raw.extend_from_slice(key.as_bytes());
        raw.extend_from_slice(val.as_bytes());
        assert_eq!(
            parse_storage_entry(&raw),
            Some((key.to_string(), val.to_string()))
        );
        assert_eq!(parse_storage_entry(&[5, 0, b'a']), None);
        assert_eq!(parse_storage_entry(&[1]), None);
    }

    #[test]
    fn parses_openidea_settings_inline_and_section_tables() {
        let inline = r#"plugins = { "aritti.spring-beans" = { "springBeans.checkKotlinSpringPlugin" = false }, "lidengyin.apifox-sync" = { endpointMode = "覆盖所有字段", mappings = [], schemaMode = "覆盖所有字段", updateFolder = true, server = "https://apifox.internal/" } }
[appearance]
theme = "dark"
"#;
        let opts = parse_plugin_settings(inline, PLUGIN_ID);
        assert_eq!(opts.server.as_deref(), Some("https://apifox.internal"));
        assert_eq!(opts.endpoint_mode.as_deref(), Some("OVERWRITE_EXISTING"));
        assert_eq!(opts.schema_mode.as_deref(), Some("OVERWRITE_EXISTING"));
        assert_eq!(opts.update_folder, Some(true));
        assert_eq!(opts.naming, None);

        let section = r#"
[plugins."lidengyin.apifox-sync"]
endpointMode = "智能合并"
naming = "下划线"
updateFolder = false
"#;
        let opts2 = parse_plugin_settings(section, PLUGIN_ID);
        assert_eq!(opts2.endpoint_mode.as_deref(), Some("AUTO_MERGE"));
        assert_eq!(opts2.naming.as_deref(), Some("snake"));
        assert_eq!(opts2.update_folder, Some(false));
    }

    #[test]
    fn matches_binding_by_rule_module_then_deepest_path() {
        let bindings = vec![
            Binding {
                name: "root".into(),
                path: String::new(),
                project_id: "1".into(),
                ..Binding::default()
            },
            Binding {
                name: "sys".into(),
                path: "smart-system".into(),
                project_id: "2".into(),
                ..Binding::default()
            },
            Binding {
                name: "special".into(),
                path: String::new(),
                rule_module: "城运, 应急".into(),
                project_id: "3".into(),
                ..Binding::default()
            },
        ];
        assert_eq!(
            binding_for(&bindings, "", "smart-system/src/main/java/A.java"),
            Some(1)
        );
        assert_eq!(
            binding_for(&bindings, "城运", "smart-system/src/main/java/A.java"),
            Some(2)
        );
        assert_eq!(
            binding_for(&bindings, "其他", "smart-new-pai/src/main/java/B.java"),
            Some(0)
        );
        let no_root = vec![bindings[1].clone()];
        assert_eq!(
            binding_for(&no_root, "", "smart-new-pai/src/main/java/B.java"),
            None
        );
    }

    #[test]
    fn resolves_class_by_simple_name_fqn_and_path() {
        let root = Path::new("/repo");
        let paths = vec![
            "smart-new-pai/src/main/java/com/smart/duty/controller/DutyController.java".into(),
            "smart-system/src/main/java/com/smart/sys/IndexController.java".into(),
            "smart-new-pai/src/main/java/com/smart/pai/IndexController.java".into(),
        ];
        assert_eq!(
            resolve_class_path(&paths, "DutyController", root).unwrap(),
            paths[0]
        );
        assert_eq!(
            resolve_class_path(&paths, "com.smart.duty.controller.DutyController", root).unwrap(),
            paths[0]
        );
        assert_eq!(
            resolve_class_path(
                &paths,
                "/repo/smart-new-pai/src/main/java/com/smart/duty/controller/DutyController.java",
                root
            )
            .unwrap(),
            paths[0]
        );
        assert!(resolve_class_path(&paths, "IndexController", root).is_err());
        assert_eq!(
            resolve_class_path(&paths, "com.smart.pai.IndexController", root).unwrap(),
            paths[2]
        );
    }

    #[test]
    fn selects_single_api_across_supported_formats() {
        let root = Path::new("/repo");
        let eps = vec![
            ep(
                "POST",
                "/pai/duty/page",
                "smart-new-pai/src/main/java/com/smart/duty/DutyController.java",
                "dutyController_page",
                "",
            ),
            ep(
                "GET",
                "/pai/duty/detail",
                "smart-new-pai/src/main/java/com/smart/duty/DutyController.java",
                "dutyController_detail",
                "",
            ),
            ep(
                "DELETE",
                "/pai/duty/detail",
                "smart-new-pai/src/main/java/com/smart/duty/DutyController.java",
                "dutyController_remove",
                "",
            ),
        ];

        let s1 = ApiSelector::parse("post /pai/duty/page/", false).unwrap();
        assert_eq!(select_by_api_selectors(&eps, &[s1], root).unwrap(), vec![0]);

        let s2 = ApiSelector::parse("DutyController#detail", false).unwrap();
        assert_eq!(select_by_api_selectors(&eps, &[s2], root).unwrap(), vec![1]);

        let s3 = ApiSelector::parse("remove", true).unwrap();
        assert_eq!(select_by_api_selectors(&eps, &[s3], root).unwrap(), vec![2]);

        let s4 = ApiSelector::parse("/pai/duty/detail", false).unwrap();
        assert!(select_by_api_selectors(&eps, &[s4], root).is_err());

        let s5 = ApiSelector::parse("POST /pai/duty/missing", false).unwrap();
        let err = select_by_api_selectors(&eps, &[s5], root).unwrap_err();
        assert!(err.contains("/pai/duty/page"));
    }

    #[test]
    fn escapes_curl_config_and_rejects_newlines() {
        let headers = vec![
            ("X-Apifox-Api-Version".into(), "2024-03-28".into()),
            (
                "Authorization".into(),
                "Bearer {{secret:apifox_token}}".into(),
            ),
        ];
        let cfg = curl_config_text(
            "https://api.apifox.com/v1/projects/1/import-openapi",
            &headers,
            "tok\"en\\1",
        )
        .unwrap();
        assert!(cfg.contains("header = \"Authorization: Bearer tok\\\"en\\\\1\""));
        assert!(!cfg.contains("{{secret:apifox_token}}"));
        assert!(curl_config_text("https://a.com\r\nbad", &[], "x").is_err());
    }

    #[test]
    fn parses_curl_status_and_body() {
        let (status, body) = parse_curl_output("{\"success\":true}\n200").unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, "{\"success\":true}");
    }

    #[test]
    fn loads_project_config_walking_up_from_submodule() {
        let base = std::env::temp_dir().join(format!(
            "apifox_sync_cli_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let sub = repo.join("smart-system");
        let storage_dir = base
            .join("openidea/plugins/.data")
            .join(PLUGIN_ID)
            .join("storage");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&storage_dir).unwrap();

        let canonical_repo = std::fs::canonicalize(&repo).unwrap();
        let key = format!("apifox.mappings:{}", path_key(&canonical_repo));
        let val = json!([{
            "enabled": true,
            "name": "smart-system",
            "path": "smart-system",
            "projectId": "9175119",
            "projectName": "测试项目"
        }])
        .to_string();
        let mut raw = (key.len() as u16).to_le_bytes().to_vec();
        raw.extend_from_slice(key.as_bytes());
        raw.extend_from_slice(val.as_bytes());
        std::fs::write(storage_dir.join("entry1"), raw).unwrap();
        std::fs::write(
            base.join("openidea/settings.toml"),
            r#"plugins = { "lidengyin.apifox-sync" = { endpointMode = "覆盖所有字段", updateFolder = true } }"#,
        )
        .unwrap();

        let cfg = load_project_config(&sub, Some(&base.join("openidea")));
        assert_eq!(cfg.source, "openidea-storage");
        assert_eq!(cfg.root, canonical_repo);
        assert_eq!(cfg.bindings.len(), 1);
        assert_eq!(cfg.bindings[0].project_id, "9175119");
        assert_eq!(cfg.bindings[0].endpoint_mode, "OVERWRITE_EXISTING");
        assert!(cfg.bindings[0].update_folder);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn context_path_applies_to_matching_module() {
        let contexts = vec![
            ("smart-system/src/main/resources".into(), "/sys".into()),
            ("smart-new-pai/src/main/resources/config".into(), "/pai".into()),
        ];
        assert_eq!(
            context_for("smart-system/src/main/java/A.java", &contexts).as_deref(),
            Some("/sys")
        );
        assert_eq!(
            context_for("smart-new-pai/src/main/java/B.java", &contexts).as_deref(),
            Some("/pai")
        );
        assert_eq!(context_for("other/src/main/java/C.java", &contexts), None);
    }

    #[test]
    fn doc_source_skips_build_and_test_dirs() {
        assert!(is_doc_source("smart-system/src/main/java/A.java"));
        assert!(!is_doc_source("smart-system/src/test/java/ATest.java"));
        assert!(!is_doc_source("target/generated-sources/A.java"));
    }

    #[test]
    fn parses_delete_target_strictly() {
        assert_eq!(
            parse_delete_target("post /pai/duty/old/").unwrap(),
            ("POST".into(), "/pai/duty/old".into())
        );
        assert!(parse_delete_target("/pai/duty/old").is_err());
        assert!(parse_delete_target("DutyController#old").is_err());
        assert!(parse_delete_target("FOO /pai/duty/old").is_err());
    }

    #[test]
    fn matches_remote_endpoints_with_module_filter() {
        let remote = vec![
            apifox::RemoteEndpoint {
                id: 1,
                name: "a".into(),
                method: "post".into(),
                path: "/home/old/".into(),
                status: "developing".into(),
                folder_id: 10,
                module_id: Some(100),
            },
            apifox::RemoteEndpoint {
                id: 2,
                name: "b".into(),
                method: "POST".into(),
                path: "/home/old".into(),
                status: "developing".into(),
                folder_id: 20,
                module_id: Some(200),
            },
        ];
        assert_eq!(match_remote_endpoints(&remote, "POST", "/home/old", None).len(), 2);
        let filtered = match_remote_endpoints(&remote, "POST", "/home/old", Some(100));
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, 1);
    }

    #[test]
    fn resolves_delete_binding_safely() {
        let b1 = Binding {
            name: "smart-system".into(),
            path: "smart-system".into(),
            project_id: "9175119".into(),
            ..Binding::default()
        };
        let b2 = Binding {
            name: "smart-new-pai".into(),
            path: "smart-new-pai".into(),
            project_id: "9175120".into(),
            ..Binding::default()
        };
        assert_eq!(
            resolve_delete_binding(&[b1.clone()], None).unwrap().project_id,
            "9175119"
        );
        assert!(resolve_delete_binding(&[b1.clone(), b2.clone()], None).is_err());
        assert_eq!(
            resolve_delete_binding(&[b1, b2], Some("smart-new-pai"))
                .unwrap()
                .project_id,
            "9175120"
        );
    }
}

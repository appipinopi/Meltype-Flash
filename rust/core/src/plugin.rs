// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! プラグイン (変換の拡張パック)。
//!
//! 読み込むのは利用者が書いた JSON のファイルだけです。プラグインはコードを実行できず、
//! ネットワークにも触れず、ファイルを書き換えることもできません (入力の途中で外部へ問い合わせない方針を守るため)。
//! 読み込みはホストが `configure` か `install` を呼んだときだけで、既定では何もしません。
//!
//! `plugin.json` の形式:
//!
//! ```json
//! {
//!   "id": "example.kaomoji",
//!   "name": "かおもじ",
//!   "version": "1.0.0",
//!   "apiVersion": 1,
//!   "license": "CC0-1.0",
//!   "contributions": {
//!     "candidates": { "かおもじ": ["(^^)"] },
//!     "emoji": { "かおもじ": ["🙂"] },
//!     "snippets": [{ "reading": "おつかれ", "text": "お疲れさまです。" }],
//!     "contexts": [{ "reading": "あけ", "candidate": "朱", "context": ["色"] }]
//!   }
//! }
//! ```
use std::collections::BTreeMap;
#[cfg(feature = "filesystem")]
use std::collections::{BTreeSet, HashSet};
use std::sync::{OnceLock, RwLock};

/// このビルドが読める形式の版。
pub const API_VERSION: u32 = 1;
/// 1 つの `plugin.json` の上限 (バイト)。
pub const MAX_PLUGIN_BYTES: u64 = 1 << 20;
/// 1 つのプラグインが持てる項目 (候補・絵文字・定型句・文脈) の合計の上限。
pub const MAX_ENTRIES: usize = 20_000;
/// 1 つの読みに対する候補の上限。
pub const MAX_CANDIDATES_PER_READING: usize = 32;
const MAX_READING: usize = 64;
const MAX_TEXT: usize = 512;

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    license: String,
    #[serde(default)]
    api_version: Option<u32>,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    contributions: RawContributions,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawContributions {
    #[serde(default)]
    candidates: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    emoji: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    snippets: Vec<RawSnippet>,
    #[serde(default)]
    contexts: Vec<RawContext>,
}

#[derive(Debug, serde::Deserialize)]
struct RawSnippet {
    #[serde(default)]
    reading: String,
    #[serde(default)]
    text: String,
}

#[derive(Debug, serde::Deserialize)]
struct RawContext {
    #[serde(default)]
    reading: String,
    #[serde(default)]
    candidate: String,
    #[serde(default)]
    context: Vec<String>,
}

/// 読み込んだ 1 つのプラグイン。
#[derive(Debug, Clone, Default)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub license: String,
    /// `plugin.json` の中で無効にされているか。
    pub enabled: bool,
    candidates: BTreeMap<String, Vec<String>>,
    emoji: BTreeMap<String, Vec<String>>,
    snippets: Vec<(String, String)>,
    contexts: Vec<(String, String, Vec<String>)>,
}

impl Plugin {
    /// 持ち込む項目の数。
    pub fn entries(&self) -> usize {
        self.candidates.values().map(Vec::len).sum::<usize>()
            + self.emoji.values().map(Vec::len).sum::<usize>()
            + self.snippets.len()
            + self.contexts.len()
    }
}

/// 読み込めたプラグインと、読めなかったファイルの理由。
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub registry: Registry,
    pub errors: Vec<String>,
}

/// 有効なプラグインを集めたもの。
#[derive(Debug, Clone, Default)]
pub struct Registry {
    plugins: Vec<Plugin>,
}

impl Registry {
    pub fn plugins(&self) -> &[Plugin] {
        &self.plugins
    }
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }
    fn add(&mut self, plugin: Plugin) -> Result<(), String> {
        if self.plugins.iter().any(|other| other.id == plugin.id) {
            return Err(format!("id が重複しています: {}", plugin.id));
        }
        self.plugins.push(plugin);
        Ok(())
    }
    /// 変換の候補。プラグインは同梱の辞書より先に並びます。
    pub fn candidates(&self, reading: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for plugin in &self.plugins {
            for word in plugin.candidates.get(reading).into_iter().flatten() {
                if !out.contains(word) {
                    out.push(word.clone());
                }
            }
        }
        out
    }
    pub fn emoji(&self, reading: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for plugin in &self.plugins {
            for word in plugin.emoji.get(reading).into_iter().flatten() {
                if !out.contains(word) {
                    out.push(word.clone());
                }
            }
        }
        out
    }
    /// 予測変換に出す定型句。読みが打ったかなの前から一致するものだけ。
    pub fn snippets(&self, kana: &str) -> Vec<String> {
        let mut out = Vec::new();
        for plugin in &self.plugins {
            for (reading, text) in &plugin.snippets {
                if reading.starts_with(kana) && kana.chars().count() >= 2 && !out.contains(text) {
                    out.push(text.clone());
                }
            }
        }
        out
    }
    /// 文脈の手がかりで選ぶ候補。手がかりが 1 つでも当たった最初の規則を使います。
    pub fn context(&self, reading: &str, surrounding: &str) -> Option<String> {
        for plugin in &self.plugins {
            for (rule_reading, candidate, cues) in &plugin.contexts {
                for end in reading.char_indices().map(|(i, c)| i + c.len_utf8()).rev() {
                    if reading[..end] != *rule_reading {
                        continue;
                    }
                    if cues.iter().any(|cue| surrounding.contains(cue.as_str())) {
                        return Some(format!("{candidate}{}", &reading[end..]));
                    }
                }
            }
        }
        None
    }
}

fn kana_reading(reading: &str) -> bool {
    !reading.is_empty()
        && reading.chars().count() <= MAX_READING
        && reading
            .chars()
            .all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー')
}

fn clean_text(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= MAX_TEXT && !text.chars().any(|c| c.is_control())
}

fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    id.chars().count() >= 2
        && id.chars().count() <= 64
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// JSON 1 つを読み取ります。壊れているときは理由を返します。
pub fn parse(json: &str) -> Result<Plugin, String> {
    let raw: RawManifest =
        serde_json::from_str(json).map_err(|error| format!("JSON を読めません: {error}"))?;
    if !valid_id(&raw.id) {
        return Err(format!(
            "id は 2〜64 文字の小文字・数字・.・_・- で書いてください: {:?}",
            raw.id
        ));
    }
    if raw.api_version.unwrap_or(API_VERSION) != API_VERSION {
        return Err(format!(
            "apiVersion が {API_VERSION} ではありません: {:?}",
            raw.api_version
        ));
    }
    let mut plugin = Plugin {
        id: raw.id.clone(),
        name: if raw.name.is_empty() {
            raw.id.clone()
        } else {
            raw.name.clone()
        },
        version: raw.version.clone(),
        description: raw.description.clone(),
        author: raw.author.clone(),
        license: raw.license.clone(),
        enabled: raw.enabled,
        ..Plugin::default()
    };
    let mut total = 0;
    for (reading, words) in &raw.contributions.candidates {
        if !kana_reading(reading) {
            return Err(format!("読みはかなで書いてください: {reading:?}"));
        }
        let mut kept = Vec::new();
        for word in words.iter().filter(|word| clean_text(word)) {
            if kept.len() == MAX_CANDIDATES_PER_READING {
                break;
            }
            if !kept.contains(word) {
                kept.push(word.clone());
            }
        }
        total += kept.len();
        plugin.candidates.insert(reading.clone(), kept);
    }
    for (reading, words) in &raw.contributions.emoji {
        if !kana_reading(reading) {
            return Err(format!("読みはかなで書いてください: {reading:?}"));
        }
        let mut kept = Vec::new();
        for word in words.iter().filter(|word| clean_text(word)) {
            if kept.len() == MAX_CANDIDATES_PER_READING {
                break;
            }
            if !kept.contains(word) {
                kept.push(word.clone());
            }
        }
        total += kept.len();
        plugin.emoji.insert(reading.clone(), kept);
    }
    for snippet in &raw.contributions.snippets {
        if !kana_reading(&snippet.reading) {
            return Err(format!("読みはかなで書いてください: {:?}", snippet.reading));
        }
        if !clean_text(&snippet.text) {
            return Err(format!("定型句が空か長すぎます: {:?}", snippet.text));
        }
        total += 1;
        plugin
            .snippets
            .push((snippet.reading.clone(), snippet.text.clone()));
    }
    for rule in &raw.contributions.contexts {
        if !kana_reading(&rule.reading) {
            return Err(format!("読みはかなで書いてください: {:?}", rule.reading));
        }
        if !clean_text(&rule.candidate) {
            return Err(format!("候補が空か長すぎます: {:?}", rule.candidate));
        }
        let cues: Vec<String> = rule
            .context
            .iter()
            .filter(|cue| clean_text(cue))
            .cloned()
            .collect();
        if cues.is_empty() {
            return Err(format!("文脈の語がありません: {:?}", rule.reading));
        }
        total += 1;
        plugin
            .contexts
            .push((rule.reading.clone(), rule.candidate.clone(), cues));
    }
    if total == 0 {
        return Err("候補・絵文字・定型句・文脈のどれもありません".into());
    }
    if total > MAX_ENTRIES {
        return Err(format!("項目が多すぎます: {total} > {MAX_ENTRIES}"));
    }
    Ok(plugin)
}

/// JSON を 1 つ読み取って、使えるプラグインの一覧に加えます。
pub fn add_json(registry: &mut Registry, json: &str) -> Result<(), String> {
    let plugin = parse(json)?;
    if !plugin.enabled {
        return Ok(());
    }
    registry.add(plugin)
}

static CURRENT: OnceLock<RwLock<Registry>> = OnceLock::new();

/// プラグインを差し替えます。ホストが起動時か設定の変更時に呼びます。
pub fn install(registry: Registry) {
    let cell = CURRENT.get_or_init(|| RwLock::new(Registry::default()));
    if let Ok(mut current) = cell.write() {
        *current = registry;
    }
}

/// いま使っているプラグイン (無ければ `None`)。
pub fn with<R>(f: impl FnOnce(&Registry) -> R) -> Option<R> {
    CURRENT
        .get()
        .and_then(|cell| cell.read().ok().map(|registry| f(&registry)))
}

pub fn candidates(reading: &str) -> Vec<String> {
    with(|registry| registry.candidates(reading)).unwrap_or_default()
}

pub fn emoji(reading: &str) -> Vec<String> {
    with(|registry| registry.emoji(reading)).unwrap_or_default()
}

pub fn snippets(kana: &str) -> Vec<String> {
    with(|registry| registry.snippets(kana)).unwrap_or_default()
}

pub fn context(reading: &str, surrounding: &str) -> Option<String> {
    with(|registry| registry.context(reading, surrounding)).flatten()
}

/// 設定に従ってプラグインを読み込みます。`PluginsEnabled` が無効なら何もしません。
///
/// `directory` は設定の `PluginDirectory` が空のときに使うフォルダーです。
#[cfg(feature = "filesystem")]
pub fn configure(settings: &crate::settings::Settings, directory: &std::path::Path) -> Loaded {
    if !settings.boolean("PluginsEnabled") {
        install(Registry::default());
        return Loaded::default();
    }
    let configured = settings.text("PluginDirectory").trim();
    let directory = if configured.is_empty() {
        directory.to_path_buf()
    } else {
        std::path::PathBuf::from(configured)
    };
    let disabled: BTreeSet<String> = settings
        .text("PluginDisabled")
        .split([',', '、', ' '])
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    let loaded = load_directory(&directory, &disabled);
    install(loaded.registry.clone());
    loaded
}

/// フォルダーの中の `plugin.json` (または `名前.json`) を読み込みます。
/// 読めないファイルは飛ばし、理由を `errors` に残します。
#[cfg(feature = "filesystem")]
pub fn load_directory(directory: &std::path::Path, disabled: &BTreeSet<String>) -> Loaded {
    let mut loaded = Loaded::default();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return loaded;
    };
    let mut paths: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut seen: HashSet<String> = HashSet::new();
    for path in paths {
        let file = if path.is_dir() {
            path.join("plugin.json")
        } else {
            match path.extension().and_then(|e| e.to_str()) {
                Some("json") => path.clone(),
                _ => continue,
            }
        };
        let Ok(metadata) = std::fs::metadata(&file) else {
            continue;
        };
        if metadata.len() > MAX_PLUGIN_BYTES {
            loaded.errors.push(format!(
                "ファイルが大きすぎます ({} バイト): {}",
                metadata.len(),
                file.display()
            ));
            continue;
        }
        let Ok(json) = std::fs::read_to_string(&file) else {
            loaded
                .errors
                .push(format!("読めません: {}", file.display()));
            continue;
        };
        match parse(&json) {
            Ok(plugin) => {
                if disabled.contains(&plugin.id) || !plugin.enabled {
                    continue;
                }
                if !seen.insert(plugin.id.clone()) {
                    loaded
                        .errors
                        .push(format!("id が重複しています: {}", plugin.id));
                    continue;
                }
                if let Err(error) = loaded.registry.add(plugin) {
                    loaded.errors.push(error);
                }
            }
            Err(error) => loaded.errors.push(format!("{}: {error}", file.display())),
        }
    }
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"{
        "id": "example.kaomoji",
        "name": "かおもじ",
        "version": "1.0.0",
        "apiVersion": 1,
        "contributions": {
            "candidates": { "かおもじ": ["(^^)", "m(_ _)m"] },
            "emoji": { "かおもじ": ["🙂"] },
            "snippets": [{ "reading": "おつかれ", "text": "お疲れさまです。" }],
            "contexts": [{ "reading": "あけ", "candidate": "朱", "context": ["色"] }]
        }
    }"#;

    #[test]
    fn json_adds_candidates() {
        let mut registry = Registry::default();
        add_json(&mut registry, EXAMPLE).unwrap();
        assert_eq!(registry.candidates("かおもじ"), ["(^^)", "m(_ _)m"]);
        assert_eq!(registry.emoji("かおもじ"), ["🙂"]);
        assert_eq!(registry.snippets("おつ"), ["お疲れさまです。"]);
        assert!(registry.snippets("お").is_empty(), "1 文字では出さない");
        assert_eq!(
            registry.context("あけい", "空の色").as_deref(),
            Some("朱い")
        );
        assert_eq!(registry.context("あけ", "空"), None);
    }

    #[test]
    fn broken_json_is_rejected() {
        for json in [
            r#"{ "id": "Bad Id", "contributions": { "candidates": { "あ": ["亜"] } } }"#,
            r#"{ "id": "ok", "contributions": { "candidates": { "aka": ["赤"] } } }"#,
            r#"{ "id": "ok", "apiVersion": 2, "contributions": { "candidates": { "あか": ["赤"] } } }"#,
            r#"{ "id": "ok", "contributions": {} }"#,
            r#"{ "id": "ok", "contributions": { "candidates": { "あか": [] } } }"#,
            "not json",
        ] {
            assert!(parse(json).is_err(), "{json}");
        }
    }

    #[test]
    fn disabled_plugin_is_skipped() {
        let mut registry = Registry::default();
        add_json(
            &mut registry,
            &EXAMPLE
                .replace("example.kaomoji", "example.off")
                .replace("\"apiVersion\"", "\"enabled\": false, \"apiVersion\""),
        )
        .unwrap();
        assert!(registry.is_empty());
    }
}

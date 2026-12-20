// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! プラグイン (変換の拡張パック)。
//!
//! 読み込むのは利用者が書いた JSON のファイルだけです。プラグインはコードを実行できず、
//! ネットワークにも触れず、ファイルを書き換えることもできません (入力の途中で外部へ問い合わせない方針を守るため)。
//! 読み込みはホストが `configure` か `install` を呼んだときだけで、既定では何もしません。
//!
//! `plugin.json` の形式 (apiVersion 1):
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
//!     "contexts": [{ "reading": "あけ", "candidate": "朱", "context": ["色"] }],
//!     "dictionaries": [{ "id": "tech", "name": "技術用語", "entries": { "てすと": ["テスト"] } }],
//!     "aiModels": [],
//!     "settings": [{ "key": "example.kaomoji.style", "type": "Choice", "label": "好み", "choices": ["標準", "短い"], "default": "標準" }]
//!   }
//! }
//! ```
use crate::ai_catalog::{Model, ModelFile};
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(feature = "filesystem")]
use std::collections::BTreeSet;
use std::collections::{BTreeMap, HashSet};
use std::sync::{OnceLock, RwLock};

/// このビルドが読める形式の版。
pub const API_VERSION: u32 = 1;
/// 1 つの `plugin.json` の上限 (バイト)。
pub const MAX_PLUGIN_BYTES: u64 = 1 << 20;
/// 1 つのプラグインが持てる項目 (候補・絵文字・定型句・文脈・辞書・AIモデル・設定) の合計の上限。
pub const MAX_ENTRIES: usize = 20_000;
/// 1 つの読みに対する候補の上限。
pub const MAX_CANDIDATES_PER_READING: usize = 32;
const MAX_READING: usize = 64;
const MAX_TEXT: usize = 512;
const MAX_SETTINGS: usize = 64;
const MAX_DICTIONARIES: usize = 64;
const MAX_MODELS: usize = 32;

/// アプリに同梱するプラグインの一覧 (Vencord のプラグイン一覧のように、設定画面で選んで使う)。
#[cfg(any(feature = "filesystem", test))]
const BUNDLED: &[(&str, &str)] = &[
    ("kaomoji.json", include_str!("../data/plugins/kaomoji.json")),
    (
        "business-snippets.json",
        include_str!("../data/plugins/business-snippets.json"),
    ),
    ("emoji.json", include_str!("../data/plugins/emoji.json")),
    (
        "developer-terms.json",
        include_str!("../data/plugins/developer-terms.json"),
    ),
];

#[derive(Debug, Default, Deserialize)]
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
    homepage: String,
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

#[derive(Debug, Default, Deserialize)]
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
    #[serde(default)]
    dictionaries: Vec<RawDictionary>,
    #[serde(default)]
    ai_models: Vec<Model>,
    #[serde(default)]
    settings: Vec<RawSetting>,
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

#[derive(Debug, Default, Deserialize)]
struct RawDictionary {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    entries: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSetting {
    #[serde(default)]
    key: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    category: String,
    #[serde(default, rename = "default")]
    default_value: Option<Value>,
    #[serde(default)]
    choices: Vec<String>,
    #[serde(default)]
    minimum: Option<i64>,
    #[serde(default)]
    maximum: Option<i64>,
}

/// プラグインが足す辞書 1 つ分。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryPack {
    pub id: String,
    pub name: String,
    pub description: String,
    pub plugin_id: String,
    pub entries: BTreeMap<String, Vec<String>>,
}

impl DictionaryPack {
    pub fn entries_count(&self) -> usize {
        self.entries.values().map(Vec::len).sum()
    }
}

/// 一覧表示用の辞書の要約 (中身の単語は含めない)。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionarySummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub plugin_id: String,
    pub entries: usize,
}

/// プラグインが設定画面へ足す設定項目。値は通常の settings に保存されます。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingSpec {
    /// `plugin id.名前` の形。通常の設定と同じく config.json に保存します。
    pub key: String,
    /// Boolean / String / Integer / Choice のどれか。
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    pub description: String,
    pub category: String,
    pub default: Value,
    pub choices: Vec<String>,
    pub minimum: Option<i64>,
    pub maximum: Option<i64>,
    pub plugin_id: String,
}

impl SettingSpec {
    pub fn validate(&self, value: &Value) -> Result<(), String> {
        let valid = match self.kind.as_str() {
            "Boolean" => value.is_boolean(),
            "String" => value.as_str().is_some_and(|text| {
                text.chars().count() <= MAX_TEXT && !text.chars().any(char::is_control)
            }),
            "Integer" => value.as_i64().is_some_and(|number| {
                self.minimum.is_none_or(|minimum| number >= minimum)
                    && self.maximum.is_none_or(|maximum| number <= maximum)
            }),
            "Choice" => value
                .as_str()
                .is_some_and(|text| self.choices.iter().any(|choice| choice == text)),
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(format!(
                "プラグインの設定 {} の値が正しくありません",
                self.key
            ))
        }
    }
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
    pub homepage: String,
    /// `plugin.json` の中で無効にされているか。
    pub enabled: bool,
    candidates: BTreeMap<String, Vec<String>>,
    emoji: BTreeMap<String, Vec<String>>,
    snippets: Vec<(String, String)>,
    contexts: Vec<(String, String, Vec<String>)>,
    dictionaries: Vec<DictionaryPack>,
    ai_models: Vec<Model>,
    settings: Vec<SettingSpec>,
}

impl Plugin {
    /// 持ち込む項目の数。
    pub fn entries(&self) -> usize {
        self.candidates.values().map(Vec::len).sum::<usize>()
            + self.emoji.values().map(Vec::len).sum::<usize>()
            + self.snippets.len()
            + self.contexts.len()
            + self
                .dictionaries
                .iter()
                .map(DictionaryPack::entries_count)
                .sum::<usize>()
            + self.ai_models.len()
            + self.settings.len()
    }

    /// このプラグインが足す辞書。
    pub fn dictionaries(&self) -> &[DictionaryPack] {
        &self.dictionaries
    }

    /// このプラグインが足す AI モデル。
    pub fn ai_models(&self) -> &[Model] {
        &self.ai_models
    }

    /// このプラグインが足す設定項目。
    pub fn settings(&self) -> &[SettingSpec] {
        &self.settings
    }
}

/// 項目の種類ごとの数。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub candidates: usize,
    pub emoji: usize,
    pub snippets: usize,
    pub contexts: usize,
    pub dictionaries: usize,
    pub dictionary_entries: usize,
    pub ai_models: usize,
    pub settings: usize,
}

impl Counts {
    #[cfg(any(feature = "filesystem", test))]
    fn of(plugin: &Plugin) -> Self {
        Self {
            candidates: plugin.candidates.values().map(Vec::len).sum(),
            emoji: plugin.emoji.values().map(Vec::len).sum(),
            snippets: plugin.snippets.len(),
            contexts: plugin.contexts.len(),
            dictionaries: plugin.dictionaries.len(),
            dictionary_entries: plugin
                .dictionaries
                .iter()
                .map(DictionaryPack::entries_count)
                .sum(),
            ai_models: plugin.ai_models.len(),
            settings: plugin.settings.len(),
        }
    }
}

/// 設定画面の一覧に出すプラグイン 1 件分。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub license: String,
    pub homepage: String,
    pub api_version: u32,
    /// 同梱なら `bundled`、追加ファイルならそのパス。
    pub source: String,
    pub bundled: bool,
    /// 全体の有効設定・manifest・個別設定をすべて満たして実際に使われるか。
    pub enabled: bool,
    /// 全体の有効設定を除き、このプラグイン自体が選ばれているか。
    pub selected: bool,
    /// `plugin.json` 自体に `"enabled": false` が書かれているか。
    pub manifest_enabled: bool,
    pub counts: Counts,
    pub dictionaries: Vec<DictionarySummary>,
    pub ai_models: Vec<Model>,
    pub settings: Vec<SettingSpec>,
}

/// 見つけたプラグイン全部と、読めなかった理由。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovered {
    /// 設定 `PluginsEnabled` がオンか。
    pub plugins_enabled: bool,
    pub directory: String,
    pub plugins: Vec<PluginInfo>,
    pub errors: Vec<String>,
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
    values: serde_json::Map<String, Value>,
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
        for model in &plugin.ai_models {
            if crate::ai_catalog::models()
                .iter()
                .any(|known| known.id == model.id)
                || self
                    .plugins
                    .iter()
                    .any(|other| other.ai_models.iter().any(|m| m.id == model.id))
            {
                return Err(format!("AIモデルの id が重複しています: {}", model.id));
            }
            if crate::ai_catalog::models()
                .iter()
                .any(|known| known.directory == model.directory)
                || self.plugins.iter().any(|other| {
                    other
                        .ai_models
                        .iter()
                        .any(|m| m.directory == model.directory)
                })
            {
                return Err(format!(
                    "AIモデルの directory が重複しています: {}",
                    model.directory
                ));
            }
        }
        for dictionary in &plugin.dictionaries {
            if self.plugins.iter().any(|other| {
                other
                    .dictionaries
                    .iter()
                    .any(|known| known.id == dictionary.id)
            }) {
                return Err(format!("辞書の id が重複しています: {}", dictionary.id));
            }
        }
        for setting in &plugin.settings {
            if self
                .plugins
                .iter()
                .any(|other| other.settings.iter().any(|s| s.key == setting.key))
            {
                return Err(format!("設定の key が重複しています: {}", setting.key));
            }
        }
        for spec in &plugin.settings {
            self.values
                .entry(spec.key.clone())
                .or_insert_with(|| spec.default.clone());
        }
        self.plugins.push(plugin);
        Ok(())
    }
    /// 変換の候補。プラグインの候補と辞書は同梱の辞書より先に並びます。
    pub fn candidates(&self, reading: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for plugin in &self.plugins {
            for word in plugin.candidates.get(reading).into_iter().flatten() {
                if !out.contains(word) {
                    out.push(word.clone());
                }
            }
        }
        for plugin in &self.plugins {
            for dictionary in &plugin.dictionaries {
                let mut words: Vec<String> = dictionary
                    .entries
                    .get(reading)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect();
                // 辞書プラグイン向けの決まった設定名。ほかの設定は保存だけを行います。
                let include_english = self
                    .values
                    .get(&format!("{}.include-english", plugin.id))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if !include_english {
                    words.retain(|word| !word.chars().all(|c| c.is_ascii_alphabetic() || c == ' '));
                }
                match self
                    .values
                    .get(&format!("{}.style", plugin.id))
                    .and_then(Value::as_str)
                {
                    Some("短い") => {
                        words.sort_by_key(|word| word.chars().count());
                    }
                    Some("かたかな") => {
                        words.sort_by_key(|word| {
                            !word
                                .chars()
                                .all(|c| ('ァ'..='ヶ').contains(&c) || c == 'ー')
                        });
                    }
                    _ => {}
                }
                for word in words {
                    if !out.contains(&word) {
                        out.push(word);
                    }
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
    /// 使っているプラグインの辞書の一覧。
    pub fn dictionary_packs(&self) -> Vec<DictionaryPack> {
        self.plugins
            .iter()
            .flat_map(|plugin| plugin.dictionaries.iter().cloned())
            .collect()
    }
    /// 使っているプラグインの AI モデル。
    pub fn ai_models(&self) -> Vec<Model> {
        self.plugins
            .iter()
            .flat_map(|plugin| plugin.ai_models.iter().cloned())
            .collect()
    }
    /// 使っているプラグインの設定項目。
    pub fn setting_specs(&self) -> Vec<SettingSpec> {
        self.plugins
            .iter()
            .flat_map(|plugin| plugin.settings.iter().cloned())
            .collect()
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

fn valid_token(value: &str, max: usize) -> bool {
    value
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && value.len() <= max
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !value.contains("..")
        && !value.ends_with('.')
}

fn validate_model(plugin_id: &str, model: &Model) -> Result<(), String> {
    if !valid_token(&model.id, 64) {
        return Err(format!(
            "AIモデルの id は64文字以内の英数字・.・_・-で書いてください: {:?}",
            model.id
        ));
    }
    if !model
        .id
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
    {
        return Err(format!(
            "AIモデルの id は英字で始めてください: {:?}",
            model.id
        ));
    }
    if !matches!(
        model.family.as_str(),
        "Zenz" | "Jinen" | "Kanakanji" | "Shunti" | "Gamma" | "Qwen" | "Shion"
    ) {
        return Err(format!(
            "AIモデルの family が対応していません: {:?}",
            model.family
        ));
    }
    if !clean_text(&model.label) || model.label.chars().count() > 128 {
        return Err(format!(
            "AIモデルの label が空か長すぎます: {:?}",
            model.label
        ));
    }
    if !valid_token(&model.directory, 64) {
        return Err(format!(
            "AIモデルの directory が正しくありません: {:?}",
            model.directory
        ));
    }
    if !clean_text(&model.license) || !clean_text(&model.source) {
        return Err("AIモデルの license と source を書いてください".into());
    }
    if !model.source.starts_with("https://") || model.source.len() > MAX_TEXT {
        return Err("AIモデルの source は https:// で始まる URL にしてください".into());
    }
    if model.family == "Shunti" {
        if model.protocol != "shunti" {
            return Err("Shunti の AIモデルの protocol は shunti にしてください".into());
        }
        if !model.directory.starts_with("shunti-") {
            return Err("Shunti の AIモデルの directory は shunti- で始めてください".into());
        }
        let mut names: Vec<&str> = model.files.iter().map(|f| f.name.as_str()).collect();
        names.sort_unstable();
        if names != ["kkc_lex.bin", "kkc_model.bin"] {
            return Err(
                "Shunti の AIモデルは kkc_lex.bin と kkc_model.bin の 2 つが必要です".into(),
            );
        }
    } else {
        if !["zenz-v1", "zenz-v2", "zenz-v3", "jinen"].contains(&model.protocol.as_str()) {
            return Err(format!(
                "AIモデルの protocol が対応していません: {:?}",
                model.protocol
            ));
        }
        if model.files.len() != 1 || model.files[0].name != "model.gguf" {
            return Err("GGUF の AIモデルは model.gguf の 1 つだけが必要です".into());
        }
    }
    for file in &model.files {
        validate_model_file(file)?;
    }
    if model.files.is_empty() {
        return Err(format!("AIモデル {plugin_id} に files がありません"));
    }
    Ok(())
}

fn validate_model_file(file: &ModelFile) -> Result<(), String> {
    if !matches!(
        file.name.as_str(),
        "model.gguf" | "kkc_lex.bin" | "kkc_model.bin"
    ) {
        return Err(format!(
            "AIモデルのファイル名が対応していません: {:?}",
            file.name
        ));
    }
    if !file.url.starts_with("https://") || file.url.len() > 1024 {
        return Err(format!(
            "AIモデルの URL は https:// にしてください: {:?}",
            file.url
        ));
    }
    if file.sha256.len() != 64 || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "AIモデルの sha256 が正しくありません: {:?}",
            file.sha256
        ));
    }
    if file.size == 0 || file.size > 4 * 1024 * 1024 * 1024 {
        return Err(format!("AIモデルの size が正しくありません: {}", file.size));
    }
    Ok(())
}

fn push_unique(target: &mut Vec<String>, word: &str) {
    if !target.iter().any(|existing| existing == word) {
        target.push(word.to_owned());
    }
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
    for (label, value, max) in [
        ("name", &raw.name, 128),
        ("version", &raw.version, 64),
        ("description", &raw.description, MAX_TEXT),
        ("author", &raw.author, 128),
        ("license", &raw.license, 128),
        ("homepage", &raw.homepage, MAX_TEXT),
    ] {
        if !value.is_empty() && (!clean_text(value) || value.chars().count() > max) {
            return Err(format!("{label} が長すぎるか、制御文字を含んでいます"));
        }
    }
    if !raw.homepage.is_empty() && !raw.homepage.starts_with("https://") {
        return Err("homepage は https:// で始まる URL にしてください".into());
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
        homepage: raw.homepage.clone(),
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
    if raw.contributions.dictionaries.len() > MAX_DICTIONARIES {
        return Err(format!(
            "辞書が多すぎます: {} > {MAX_DICTIONARIES}",
            raw.contributions.dictionaries.len()
        ));
    }
    let mut dictionary_ids = HashSet::new();
    for dictionary in &raw.contributions.dictionaries {
        let id = if dictionary.id.is_empty() {
            dictionary.name.clone()
        } else {
            dictionary.id.trim().to_owned()
        };
        if !valid_id(&id) || !dictionary_ids.insert(id.clone()) {
            return Err(format!("辞書の id が正しくないか重複しています: {id:?}"));
        }
        let name = if dictionary.name.trim().is_empty() {
            id.clone()
        } else {
            dictionary.name.trim().to_owned()
        };
        if !clean_text(&name) || name.chars().count() > 128 {
            return Err(format!("辞書の名前が空か長すぎます: {name:?}"));
        }
        let description = dictionary.description.trim().to_owned();
        if !description.is_empty() && !clean_text(&description) {
            return Err(format!("辞書の説明が長すぎます: {id:?}"));
        }
        let mut entries = BTreeMap::new();
        for (reading, words) in &dictionary.entries {
            if !kana_reading(reading) {
                return Err(format!("辞書の読みはかなで書いてください: {reading:?}"));
            }
            let mut kept = Vec::new();
            for word in words.iter().filter(|word| clean_text(word)) {
                if kept.len() == MAX_CANDIDATES_PER_READING {
                    break;
                }
                push_unique(&mut kept, word);
            }
            if !kept.is_empty() {
                total += kept.len();
                entries.insert(reading.clone(), kept);
            }
        }
        if entries.is_empty() {
            return Err(format!("辞書に使える単語がありません: {id:?}"));
        }
        plugin.dictionaries.push(DictionaryPack {
            id,
            name,
            description,
            plugin_id: plugin.id.clone(),
            entries,
        });
    }
    if raw.contributions.ai_models.len() > MAX_MODELS {
        return Err(format!(
            "AIモデルが多すぎます: {} > {MAX_MODELS}",
            raw.contributions.ai_models.len()
        ));
    }
    let mut model_ids = HashSet::new();
    let mut model_directories = HashSet::new();
    for model in &raw.contributions.ai_models {
        validate_model(&plugin.id, model)?;
        if crate::ai_catalog::models()
            .iter()
            .any(|known| known.id == model.id)
            || !model_ids.insert(model.id.clone())
        {
            return Err(format!("AIモデルの id が重複しています: {}", model.id));
        }
        if crate::ai_catalog::models()
            .iter()
            .any(|known| known.directory == model.directory)
            || !model_directories.insert(model.directory.clone())
        {
            return Err(format!(
                "AIモデルの directory が重複しています: {}",
                model.directory
            ));
        }
        total += 1;
        plugin.ai_models.push(model.clone());
    }
    if raw.contributions.settings.len() > MAX_SETTINGS {
        return Err(format!(
            "設定が多すぎます: {} > {MAX_SETTINGS}",
            raw.contributions.settings.len()
        ));
    }
    let prefix = format!("{}.", plugin.id);
    for setting in &raw.contributions.settings {
        let key = setting.key.trim();
        let suffix = key.strip_prefix(&prefix).unwrap_or("");
        if suffix.is_empty()
            || !suffix
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            || suffix.ends_with('.')
            || suffix.contains("..")
            || key.len() > 80
            || !key.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
            })
            || plugin.settings.iter().any(|known| known.key == key)
        {
            return Err(format!(
                "設定の key は {} で始まる小文字・数字・.・_・- にしてください: {:?}",
                prefix, setting.key
            ));
        }
        let label = if setting.label.trim().is_empty() {
            key.to_owned()
        } else {
            setting.label.trim().to_owned()
        };
        if !clean_text(&label) || label.chars().count() > 128 {
            return Err(format!("設定の名前が空か長すぎます: {key:?}"));
        }
        let description = if setting.description.trim().is_empty() {
            label.clone()
        } else {
            setting.description.trim().to_owned()
        };
        if !clean_text(&description) {
            return Err(format!("設定の説明が長すぎます: {key:?}"));
        }
        let category = if setting.category.trim().is_empty() {
            "プラグイン".to_owned()
        } else {
            setting.category.trim().to_owned()
        };
        if !clean_text(&category) || category.chars().count() > 64 {
            return Err(format!("設定の分類が空か長すぎます: {key:?}"));
        }
        let kind = match setting.kind.as_str() {
            "Boolean" => "Boolean",
            "String" => "String",
            "Integer" => "Integer",
            "Choice" => "Choice",
            other => {
                return Err(format!(
                "設定の type は Boolean・String・Integer・Choice のどれかにしてください: {other:?}"
            ))
            }
        };
        let mut choices = Vec::new();
        if kind == "Choice" {
            if setting.choices.is_empty() || setting.choices.len() > 32 {
                return Err(format!("設定の choices は1〜32個にしてください: {key:?}"));
            }
            for choice in &setting.choices {
                if !clean_text(choice) || choice.chars().count() > 64 {
                    return Err(format!("設定の choice が空か長すぎます: {key:?}"));
                }
                if choices.iter().any(|known| known == choice) {
                    return Err(format!("設定の choice が重複しています: {choice:?}"));
                }
                choices.push(choice.clone());
            }
        }
        let default = match setting.default_value.clone() {
            Some(value) => value,
            None if kind == "Boolean" => Value::Bool(false),
            None if kind == "String" => Value::String(String::new()),
            None if kind == "Integer" => serde_json::json!(0),
            None => Value::String(choices.first().cloned().unwrap_or_default()),
        };
        if kind != "Integer" && (setting.minimum.is_some() || setting.maximum.is_some()) {
            return Err(format!(
                "設定の minimum・maximum は Integer のときだけ書けます: {key:?}"
            ));
        }
        if setting
            .minimum
            .zip(setting.maximum)
            .is_some_and(|(minimum, maximum)| minimum > maximum)
        {
            return Err(format!("設定の minimum が maximum より大きいです: {key:?}"));
        }
        let spec = SettingSpec {
            key: key.to_owned(),
            kind: kind.to_owned(),
            label,
            description,
            category,
            default,
            choices,
            minimum: setting.minimum,
            maximum: setting.maximum,
            plugin_id: plugin.id.clone(),
        };
        spec.validate(&spec.default)?;
        total += 1;
        plugin.settings.push(spec);
    }
    if total == 0 {
        return Err("候補・絵文字・定型句・文脈・辞書・AIモデル・設定のどれもありません".into());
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

/// いま使っているプラグインが足す辞書。
pub fn dictionary_packs() -> Vec<DictionaryPack> {
    with(|registry| registry.dictionary_packs()).unwrap_or_default()
}

/// いま使っているプラグインが足す辞書の要約。
pub fn dictionary_summaries() -> Vec<DictionarySummary> {
    dictionary_packs()
        .into_iter()
        .map(|pack| DictionarySummary {
            id: pack.id.clone(),
            name: pack.name.clone(),
            description: pack.description.clone(),
            plugin_id: pack.plugin_id.clone(),
            entries: pack.entries_count(),
        })
        .collect()
}

/// いま使っているプラグインが足す AI モデル。
pub fn models() -> Vec<Model> {
    with(|registry| registry.ai_models()).unwrap_or_default()
}

/// いま使っているプラグインが足す設定項目。
pub fn setting_specs() -> Vec<SettingSpec> {
    with(|registry| registry.setting_specs()).unwrap_or_default()
}

/// key に対応するプラグイン設定項目 (無ければ `None`)。
pub fn setting_spec(key: &str) -> Option<SettingSpec> {
    setting_specs().into_iter().find(|spec| spec.key == key)
}

/// 設定 `PluginDisabled` を id の一覧として読む。
#[cfg(feature = "filesystem")]
fn disabled_ids(settings: &Settings) -> BTreeSet<String> {
    settings
        .text("PluginDisabled")
        .split([',', '、', ' ', '\n', '\r'])
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

/// プラグイン 1 つを有効/無効にする。設定 `PluginDisabled` を更新します。
/// 保存と読み直しはホストが行います。
pub fn set_enabled(settings: &mut Settings, id: &str, enabled: bool) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!(
            "プラグイン id は 2〜64 文字の小文字・数字・.・_・- で書いてください: {id:?}"
        ));
    }
    let mut ids: Vec<String> = settings
        .text("PluginDisabled")
        .split([',', '、', ' ', '\n', '\r'])
        .map(str::trim)
        .filter(|id| valid_id(id))
        .map(str::to_owned)
        .collect();
    if enabled {
        ids.retain(|known| known != id);
    } else if !ids.iter().any(|known| known == id) {
        ids.push(id.to_owned());
    }
    ids.sort();
    ids.dedup();
    settings.set("PluginDisabled", Value::String(ids.join(", ")))
}

/// 設定に従ってプラグインを読み込みます。`PluginsEnabled` が無効なら何もしません。
///
/// `directory` は設定の `PluginDirectory` が空のときに使うフォルダーです。
#[cfg(feature = "filesystem")]
pub fn configure(settings: &Settings, directory: &std::path::Path) -> Loaded {
    if !settings.boolean("PluginsEnabled") {
        install(Registry::default());
        return Loaded::default();
    }
    let directory = resolve_directory(settings, directory);
    let disabled = disabled_ids(settings);
    let scanned = scan_all(&directory);
    let mut loaded = Loaded {
        errors: scanned.errors,
        ..Loaded::default()
    };
    for entry in &scanned.entries {
        if !entry.manifest_enabled || disabled.contains(&entry.plugin.id) {
            continue;
        }
        if let Err(error) = loaded.registry.add(entry.plugin.clone()) {
            loaded.errors.push(error);
        }
    }
    for spec in loaded.registry.setting_specs() {
        if let Some(value) = settings.0.get(&spec.key) {
            if spec.validate(value).is_ok() {
                loaded.registry.values.insert(spec.key, value.clone());
            }
        }
    }
    install(loaded.registry.clone());
    loaded
}

/// 設定 `PluginDirectory` を解決します。空ならプロファイルの `plugins` フォルダーです。
#[cfg(feature = "filesystem")]
pub fn resolve_directory(settings: &Settings, directory: &std::path::Path) -> std::path::PathBuf {
    let configured = settings.text("PluginDirectory").trim();
    if configured.is_empty() {
        directory.to_path_buf()
    } else {
        std::path::PathBuf::from(configured)
    }
}

#[cfg(feature = "filesystem")]
struct ScannedPlugin {
    plugin: Plugin,
    source: String,
    bundled: bool,
    manifest_enabled: bool,
}

#[cfg(feature = "filesystem")]
#[derive(Default)]
struct Scanned {
    entries: Vec<ScannedPlugin>,
    errors: Vec<String>,
}

#[cfg(feature = "filesystem")]
fn scan_directory(directory: &std::path::Path, seen: &mut HashSet<String>) -> Scanned {
    let mut scanned = Scanned::default();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return scanned;
    };
    let mut paths: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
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
            scanned.errors.push(format!(
                "ファイルが大きすぎます ({} バイト): {}",
                metadata.len(),
                file.display()
            ));
            continue;
        }
        let Ok(json) = std::fs::read_to_string(&file) else {
            scanned
                .errors
                .push(format!("読めません: {}", file.display()));
            continue;
        };
        match parse(&json) {
            Ok(plugin) => {
                if !seen.insert(plugin.id.clone()) {
                    scanned
                        .errors
                        .push(format!("id が重複しています: {}", plugin.id));
                    continue;
                }
                scanned.entries.push(ScannedPlugin {
                    manifest_enabled: plugin.enabled,
                    plugin,
                    source: file.display().to_string(),
                    bundled: false,
                });
            }
            Err(error) => scanned.errors.push(format!("{}: {error}", file.display())),
        }
    }
    scanned
}

#[cfg(feature = "filesystem")]
fn scan_all(directory: &std::path::Path) -> Scanned {
    let mut scanned = Scanned::default();
    let mut seen: HashSet<String> = HashSet::new();
    for (name, json) in BUNDLED {
        match parse(json) {
            Ok(plugin) => {
                seen.insert(plugin.id.clone());
                scanned.entries.push(ScannedPlugin {
                    manifest_enabled: plugin.enabled,
                    plugin,
                    source: format!("bundled:{name}"),
                    bundled: true,
                });
            }
            Err(error) => scanned
                .errors
                .push(format!("同梱プラグイン {name}: {error}")),
        }
    }
    let additional = scan_directory(directory, &mut seen);
    scanned.entries.extend(additional.entries);
    scanned.errors.extend(additional.errors);
    scanned
}

/// 設定画面の一覧用に、同梱プラグインと `plugins` フォルダーのプラグインを全部返します。
/// 無効にしているプラグインも含み、読めなかったファイルは `errors` に残します。
#[cfg(feature = "filesystem")]
pub fn discover(settings: &Settings, directory: &std::path::Path) -> Discovered {
    let directory = resolve_directory(settings, directory);
    let disabled = disabled_ids(settings);
    let scanned = scan_all(&directory);
    let plugins = scanned
        .entries
        .into_iter()
        .map(|entry| {
            let selected = entry.manifest_enabled && !disabled.contains(&entry.plugin.id);
            let enabled = settings.boolean("PluginsEnabled") && selected;
            PluginInfo {
                id: entry.plugin.id.clone(),
                name: entry.plugin.name.clone(),
                version: entry.plugin.version.clone(),
                description: entry.plugin.description.clone(),
                author: entry.plugin.author.clone(),
                license: entry.plugin.license.clone(),
                homepage: entry.plugin.homepage.clone(),
                api_version: API_VERSION,
                source: entry.source,
                bundled: entry.bundled,
                enabled,
                selected,
                manifest_enabled: entry.manifest_enabled,
                counts: Counts::of(&entry.plugin),
                dictionaries: entry
                    .plugin
                    .dictionaries
                    .iter()
                    .map(|pack| DictionarySummary {
                        id: pack.id.clone(),
                        name: pack.name.clone(),
                        description: pack.description.clone(),
                        plugin_id: pack.plugin_id.clone(),
                        entries: pack.entries_count(),
                    })
                    .collect(),
                ai_models: entry.plugin.ai_models.clone(),
                settings: entry.plugin.settings.clone(),
            }
        })
        .collect();
    Discovered {
        plugins_enabled: settings.boolean("PluginsEnabled"),
        directory: directory.display().to_string(),
        plugins,
        errors: scanned.errors,
    }
}

/// フォルダーの中の `plugin.json` (または `名前.json`) だけを読み込みます。
/// 同梱プラグインは含みません。同梱も含める通常の読み込みは `configure` を使います。
/// 読めないファイルは飛ばし、理由を `errors` に残します。
#[cfg(feature = "filesystem")]
pub fn load_directory(directory: &std::path::Path, disabled: &BTreeSet<String>) -> Loaded {
    let mut loaded = Loaded::default();
    let mut seen = HashSet::new();
    let scanned = scan_directory(directory, &mut seen);
    loaded.errors = scanned.errors;
    for entry in scanned.entries {
        if disabled.contains(&entry.plugin.id) || !entry.manifest_enabled {
            continue;
        }
        if let Err(error) = loaded.registry.add(entry.plugin) {
            loaded.errors.push(error);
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

    #[test]
    fn bundled_plugins_are_valid_and_unique() {
        let mut ids = std::collections::HashSet::new();
        for (name, json) in BUNDLED {
            let plugin = parse(json).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(ids.insert(plugin.id.clone()), "duplicate {}", plugin.id);
        }
        assert!(ids.contains("meltype.kaomoji"));
        assert!(ids.contains("meltype.developer-terms"));
    }

    #[test]
    fn dictionaries_models_and_settings_extend_the_api() {
        let json = r#"{
            "id": "example.api",
            "name": "API の見本",
            "apiVersion": 1,
            "contributions": {
                "dictionaries": [{
                    "id": "words",
                    "name": "追加のことば",
                    "entries": { "あお": ["蒼"] }
                }],
                "aiModels": [{
                    "id": "example.custom-small-q4",
                    "family": "Zenz",
                    "label": "Custom small / Q4",
                    "directory": "example-custom-small-q4",
                    "protocol": "zenz-v3",
                    "license": "mit",
                    "source": "https://example.com/model",
                    "available": true,
                    "files": [{
                        "name": "model.gguf",
                        "url": "https://example.com/model.gguf",
                        "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                        "size": 1024
                    }]
                }],
                "settings": [
                    { "key": "example.api.mode", "type": "Choice", "label": "モード", "choices": ["標準", "短い"] },
                    { "key": "example.api.flag", "type": "Boolean", "label": "フラグ", "default": true }
                ]
            }
        }"#;
        let plugin = parse(json).unwrap();
        assert_eq!(plugin.entries(), 4);
        assert_eq!(plugin.dictionaries()[0].entries_count(), 1);
        assert_eq!(plugin.ai_models()[0].id, "example.custom-small-q4");
        assert_eq!(plugin.settings()[0].default, serde_json::json!("標準"));
        assert!(plugin.settings()[0]
            .validate(&serde_json::json!("短い"))
            .is_ok());
        assert!(plugin.settings()[0]
            .validate(&serde_json::json!("ほか"))
            .is_err());

        let mut registry = Registry::default();
        add_json(&mut registry, json).unwrap();
        assert_eq!(registry.candidates("あお"), ["蒼"]);
        assert_eq!(registry.ai_models()[0].family, "Zenz");
        assert_eq!(registry.setting_specs().len(), 2);
    }

    #[test]
    fn invalid_api_contributions_are_rejected() {
        let base =
            |body: &str| format!(r#"{{ "id": "example.bad", "contributions": {{ {body} }} }}"#);
        for body in [
            r#""settings": [{ "key": "Other.flag", "type": "Boolean", "label": "x" }]"#,
            r#""settings": [{ "key": "example.bad.", "type": "Boolean", "label": "x" }]"#,
            r#""settings": [{ "key": "example.bad..flag", "type": "Boolean", "label": "x" }]"#,
            r#""settings": [{ "key": "example.bad.count", "type": "Integer", "label": "x", "minimum": 5, "maximum": 1 }]"#,
            r#""settings": [{ "key": "example.bad.flag", "type": "Unknown", "label": "x" }]"#,
            r#""settings": [{ "key": "example.bad.mode", "type": "Choice", "label": "x", "choices": ["a"], "default": "b" }]"#,
            r#""dictionaries": [{ "id": "Bad Id", "entries": { "あ": ["亜"] } }]"#,
            r#""aiModels": [{ "id": "example.model", "family": "Other", "label": "x", "directory": "x", "protocol": "zenz-v3", "license": "mit", "source": "https://example.com", "available": true, "files": [] }]"#,
            r#""aiModels": [{ "id": "zenz-v3.1-small-q5_k_m", "family": "Zenz", "label": "x", "directory": "x", "protocol": "zenz-v3", "license": "mit", "source": "https://example.com", "available": true, "files": [{ "name": "model.gguf", "url": "https://example.com/m.gguf", "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "size": 1 }] }]"#,
        ] {
            assert!(parse(&base(body)).is_err(), "{body}");
        }
    }

    #[test]
    fn set_enabled_rejects_ids_that_would_break_the_disabled_list() {
        let mut settings = Settings::default();
        assert!(set_enabled(&mut settings, "bad,id", false).is_err());
        assert!(set_enabled(&mut settings, "Bad Id", false).is_err());
        set_enabled(&mut settings, "example.kaomoji", false).unwrap();
        assert_eq!(settings.text("PluginDisabled"), "example.kaomoji");
        set_enabled(&mut settings, "example.kaomoji", true).unwrap();
        assert_eq!(settings.text("PluginDisabled"), "");
    }

    #[test]
    fn dictionary_settings_filter_and_order_candidates() {
        let plugin = parse(
            r#"{"id":"example.words","name":"Words","contributions":{
                "dictionaries":[{"id":"words","name":"Words","entries":{"でぷろい":["デプロイ","deploy"]}}],
                "settings":[
                    {"key":"example.words.include-english","type":"Boolean","label":"English","default":true},
                    {"key":"example.words.style","type":"Choice","label":"Style","default":"標準","choices":["標準","短い","かたかな"]}
                ]}}"#,
        )
        .unwrap();
        let mut registry = Registry::default();
        registry.add(plugin).unwrap();
        assert_eq!(registry.candidates("でぷろい"), ["デプロイ", "deploy"]);
        registry
            .values
            .insert("example.words.include-english".into(), Value::Bool(false));
        assert_eq!(registry.candidates("でぷろい"), ["デプロイ"]);
    }

    #[cfg(feature = "filesystem")]
    #[test]
    fn discover_separates_selected_from_effective_enabled() {
        let directory = std::env::temp_dir().join("meltype-plugin-discover-none");
        let discovered = discover(&Settings::default(), &directory);
        assert!(!discovered.plugins_enabled);
        assert!(discovered.plugins.iter().any(|plugin| {
            plugin.id == "meltype.kaomoji" && plugin.selected && !plugin.enabled
        }));

        let mut settings = Settings::default();
        settings
            .set("PluginsEnabled", serde_json::json!(true))
            .unwrap();
        let discovered = discover(&settings, &directory);
        assert!(discovered
            .plugins
            .iter()
            .any(|plugin| { plugin.id == "meltype.kaomoji" && plugin.selected && plugin.enabled }));
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! プラグイン (変換の拡張パック) の試験。
//! フォルダーを読む試験なので、ファイルを読む機能 (filesystem) があるビルドだけで動かします。
#![cfg(feature = "filesystem")]
use meltype_core::dictionary::Dictionary;
use meltype_core::plugin;
use std::sync::Mutex;

/// プラグインの登録はプロセス全体で1つなので、試験どうしを順番に走らせる。
static PLUGIN_TEST: Mutex<()> = Mutex::new(());

const SAMPLE: &str = r#"{
  "id": "sample.short",
  "name": "短い語の見本",
  "version": "1.0.0",
  "apiVersion": 1,
  "license": "CC0-1.0",
  "contributions": {
    "candidates": { "あか": ["緋色"] },
    "emoji": { "かおもじ": ["🙂"] },
    "snippets": [{ "reading": "ありがとう", "text": "ありがとうございます。" }],
    "contexts": [{ "reading": "あけ", "candidate": "朱", "context": ["色"] }]
  }
}"#;

#[test]
fn plugin_candidates_are_used_before_the_bundled_dictionary() {
    let _test = PLUGIN_TEST.lock().unwrap();
    let dictionary = Dictionary::bundled();
    assert!(
        dictionary
            .candidates("あか", "Asia/Tokyo")
            .iter()
            .any(|word| word == "赤"),
        "同梱の辞書に「赤」がある"
    );
    let mut registry = plugin::Registry::default();
    plugin::add_json(&mut registry, SAMPLE).unwrap();
    plugin::install(registry);
    let dictionary = Dictionary::bundled();
    assert_eq!(
        dictionary
            .candidates("あか", "Asia/Tokyo")
            .first()
            .map(String::as_str),
        Some("緋色"),
        "プラグインの候補を先に出す"
    );
    assert!(dictionary
        .candidates("あか", "Asia/Tokyo")
        .iter()
        .any(|word| word == "赤"));
    assert!(dictionary.emoji("かおもじ").iter().any(|word| word == "🙂"));
    assert_eq!(plugin::snippets("ありが"), ["ありがとうございます。"]);
    assert_eq!(plugin::context("あけい", "空の色").as_deref(), Some("朱い"));
    // 別の読みには影響しない。
    assert!(plugin::candidates("かき").is_empty());
    plugin::install(plugin::Registry::default());
    assert!(!dictionary
        .candidates("あか", "Asia/Tokyo")
        .iter()
        .any(|word| word == "緋色"));
}

/// 設定が無効のままなら、プラグインは何も変えない。
#[cfg(feature = "filesystem")]
#[test]
fn plugin_without_settings_changes_no_candidates() {
    let _test = PLUGIN_TEST.lock().unwrap();
    let dictionary = Dictionary::bundled();
    let plain = dictionary.candidates("あか", "Asia/Tokyo");
    let mut registry = plugin::Registry::default();
    plugin::add_json(&mut registry, SAMPLE).unwrap();
    plugin::install(registry);
    let settings = meltype_core::settings::Settings::default();
    let empty = std::env::temp_dir().join("meltype-plugin-none");
    assert!(plugin::configure(&settings, &empty).registry.is_empty());
    assert_eq!(dictionary.candidates("あか", "Asia/Tokyo"), plain);
}

#[cfg(feature = "filesystem")]
#[test]
fn a_broken_plugin_never_stops_the_others() {
    let _test = PLUGIN_TEST.lock().unwrap();
    let directory =
        std::env::temp_dir().join(format!("meltype-plugin-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(directory.join("good")).unwrap();
    std::fs::create_dir_all(directory.join("bad")).unwrap();
    std::fs::write(directory.join("good/plugin.json"), SAMPLE).unwrap();
    std::fs::write(
        directory.join("bad/plugin.json"),
        r#"{ "id": "BAD ID", "contributions": {} }"#,
    )
    .unwrap();
    let loaded = plugin::load_directory(&directory, &Default::default());
    assert_eq!(loaded.registry.plugins().len(), 1, "{:?}", loaded.errors);
    assert_eq!(loaded.registry.plugins()[0].id, "sample.short");
    assert!(!loaded.errors.is_empty(), "壊れたファイルの理由を残す");
    let disabled = ["sample.short".to_owned()].into_iter().collect();
    let loaded = plugin::load_directory(&directory, &disabled);
    assert!(loaded.registry.is_empty(), "設定で外したものは読まない");
    let _ = std::fs::remove_dir_all(&directory);
}

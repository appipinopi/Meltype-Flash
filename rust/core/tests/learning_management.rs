// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
use meltype_core::{
    control,
    storage::{Change, Store},
};
use serde_json::json;

#[test]
fn forgetting_individual_learning_keeps_other_readings_dictionary_and_snippets() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .record(vec![
            Change::Language {
                raw: "sushi".into(),
                english: true,
                explicit: true,
            },
            Change::Conversion {
                reading: "はし".into(),
                text: "橋".into(),
                translation: false,
            },
            Change::Conversion {
                reading: "はし".into(),
                text: "bridge".into(),
                translation: true,
            },
            Change::Phrase {
                reading: "はしをわたる".into(),
                text: "橋を渡る".into(),
            },
            Change::Phrase {
                reading: "はしをわたる".into(),
                text: "端を渡る".into(),
            },
            Change::Phrase {
                reading: "ほかのぶん".into(),
                text: "他の文".into(),
            },
        ])
        .unwrap();
    control::execute(
        &store,
        &json!({"op":"dictionary_set","reading":"はし","word":"箸"}),
    )
    .unwrap();
    control::execute(
        &store,
        &json!({"op":"snippet_set","name":"sig","text":"署名"}),
    )
    .unwrap();
    for key in ["language:sushi", "conversion:はし", "phrase:はしをわたる"] {
        control::execute(&store, &json!({"op":"learning_remove","key":key})).unwrap();
    }
    let state = store.load().unwrap();
    assert!(state.language_counts.is_empty());
    assert!(state.preferences.english.is_empty());
    assert!(state.preferences.selected.is_empty());
    assert!(state.translations.is_empty());
    assert_eq!(state.phrases.len(), 1);
    assert_eq!(state.phrases[0].text, "他の文");
    assert_eq!(state.preferences.user_dictionary["はし"], ["箸"]);
    assert_eq!(state.snippets["sig"], "署名");
}

#[test]
fn translation_counts_keep_short_readings_and_normal_history_uses_utf16_length() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .record(vec![
            Change::Conversion {
                reading: "き".into(),
                text: "tree".into(),
                translation: true,
            },
            Change::Conversion {
                reading: "き".into(),
                text: "tree".into(),
                translation: true,
            },
            Change::Conversion {
                reading: "き".into(),
                text: "木".into(),
                translation: false,
            },
            Change::Conversion {
                reading: "😀".into(),
                text: "笑顔".into(),
                translation: false,
            },
        ])
        .unwrap();
    let state = store.load().unwrap();
    assert_eq!(state.translations["き"]["tree"], 2);
    assert!(!state.preferences.selected.contains_key("き"));
    assert_eq!(
        state.preferences.selected.get("😀").map(String::as_str),
        Some("笑顔")
    );
}

#[test]
fn user_dictionary_categories_are_saved_edited_and_removed() {
    // 上流 #2426・#2484: 分類を付けて登録し、後から変え、削除で消える。
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    control::execute(
        &store,
        &json!({"op":"dictionary_set","reading":"めるたいぷ","word":"Meltype","category":"仕事"}),
    )
    .unwrap();
    control::execute(
        &store,
        &json!({"op":"dictionary_set","reading":"はし","word":"箸","category":"食事"}),
    )
    .unwrap();
    let result = control::execute(&store, &json!({"op":"dictionary_categories"})).unwrap();
    assert_eq!(result["categories"], json!(["仕事", "食事"]));
    assert_eq!(result["words"]["めるたいぷ\tMeltype"], "仕事");
    // 分類だけを変える (同じ読み・単語で登録し直す)。
    control::execute(
        &store,
        &json!({"op":"dictionary_set","reading":"めるたいぷ","word":"Meltype","category":"開発"}),
    )
    .unwrap();
    let state = store.load().unwrap();
    assert_eq!(
        meltype_core::user_dictionary::category_of(
            &state.preferences.user_dictionary_categories,
            "めるたいぷ",
            "Meltype"
        ),
        "開発"
    );
    assert_eq!(state.preferences.user_dictionary["めるたいぷ"], ["Meltype"]);
    // 分類を省略した登録では今の分類のまま。
    control::execute(
        &store,
        &json!({"op":"dictionary_set","reading":"めるたいぷ","word":"Meltype"}),
    )
    .unwrap();
    let state = store.load().unwrap();
    assert_eq!(
        meltype_core::user_dictionary::category_of(
            &state.preferences.user_dictionary_categories,
            "めるたいぷ",
            "Meltype"
        ),
        "開発"
    );
    // 語を消すと分類も消える。
    control::execute(
        &store,
        &json!({"op":"dictionary_remove","reading":"めるたいぷ","word":"Meltype"}),
    )
    .unwrap();
    let result = control::execute(&store, &json!({"op":"dictionary_categories"})).unwrap();
    assert_eq!(result["categories"], json!(["食事"]));
}

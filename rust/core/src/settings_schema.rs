// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 既存の生成メタデータとFlash追加設定から、UIとJSON Schemaを組み立てる。
use crate::settings::Settings;
use serde_json::{json, Value};
use std::sync::OnceLock;

pub const OPTIONAL_BOOLEANS: &[&str] = &[
    "DisableZShortcuts",
    "MuhenkanKatakanaCycle",
    "SpaceAroundNumbers",
    "SkkMode",
    "AsyncConversion",
];

pub fn metadata() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut data: Value = serde_json::from_str(
            &include_str!("../../settings-app/settings-ui.json")
                .replace("Meltype", "Meltype-FLASH"),
        )
        .expect("settings UI metadata");
        for (key, label, description) in [
            ("SpaceAroundNumbers", "日本語と半角数字の間に空白を入れる", "確定時に日本語と半角数字の境界へ半角空白を追加します。英数字の識別子・URL・ファイル名は対象外です。既定はオフです。"),
            ("DisableZShortcuts", "z記号変換を無効にする", "z.・z/・zhなどによる記号入力を無効にします。既定はオフです。"),
            ("MuhenkanKatakanaCycle", "無変換でカタカナを切り替える", "入力中の無変換キーで全角カタカナ→半角カタカナ→ひらがなを切り替えます。キーの役割を分ける設定より優先します。既定はオフです。"),
        ] {
            let fields = data["fields"].as_array_mut().unwrap();
            // 本家の設定へ追加された項目は、生成済みの表示定義を使う。
            if !fields.iter().any(|field| field["key"] == key) {
                fields.push(json!({
                    "key":key, "type":"Boolean", "category":"1. 全般",
                    "label":label, "description":description,
                }));
            }
        }
        // 本家で削除された設定と、「記号の形」へまとめた旧設定は出さない
        // (ZenzaiDevice #3071、FullWidthParentheses・SquareBrackets・
        // FullWidthSlash・SlashAsMiddleDot は Symbols の行へ移行済み)。
        data["fields"].as_array_mut().unwrap().retain(|field| {
            !matches!(
                field["key"].as_str(),
                Some(
                    "ZenzaiDevice"
                        | "FullWidthParentheses"
                        | "SquareBrackets"
                        | "FullWidthSlash"
                        | "SlashAsMiddleDot"
                )
            )
        });
        for (key, typ, category, label, description) in [
            ("Symbols", "Symbols", "6. 記号・スペース", "記号の形", "日本語の中で打った記号の形を、記号ごとに選びます。引用符は開きと閉じの組で選べます (例: “”)。英語の中と Markdown の記号は常に半角です。選んでいない記号は Meltype が決めます (日本語の中で打った \" と ' は半角のままです)。"),
            ("EnglishMentions", "Boolean", "3. 判定", "@ の後ろを英語にする", "英字の名前のメンション (@kuraido) を英字のまま入れます。OFF にすると @tanakasan → @田中さん のように日本語で変換できます。"),
            ("KeigoMode", "Boolean", "5. 候補", "リアルタイム敬語変換", "打ったそばから敬語に書き換えます (例: りょうかい → 承知いたしました)。Space で元の表現に戻せます。既定はオフです。"),
            ("RomajiTable", "RomajiTable", "2. 入力モード", "ローマ字の表", "ローマ字入力で使う組み込みの表です。AZIK は kz → かん、kt → こと のような拡張ローマ字です。自分の romaji.txt の綴りが優先します。"),
            ("RegisterWordHotkey", "String", "7. キー操作", "ユーザー辞書に単語を登録", "単語登録を開くキーです。Ctrl・Alt・Win のどれかと組み合わせます (例: Ctrl+F7)。空にすると無効になります。"),
            ("CapsLockTypesCapitals", "Boolean", "7. キー操作", "CapsLock で大文字を入力", "日本語入力中も CapsLock で大文字を打ちます。OFF のときは CapsLock が ON でも Shift の側にそろえて日本語に変換します。既定はオフです。"),
            ("AtokConversionKeys", "Boolean", "7. キー操作", "変換中の矢印キーを ATOK と同じにする", "変換中、← → で文節の区切りを変え、Shift + ← → で文節を移り、↓ で選んだ文節までを確定します。既定はオフです。"),
        ] {
            let fields = data["fields"].as_array_mut().unwrap();
            if !fields.iter().any(|field| field["key"] == key) {
                fields.push(json!({
                    "key":key, "type":typ, "category":category,
                    "label":label, "description":description,
                }));
            }
        }
        data["enums"]["RomajiTable"] = json!({"Standard":"標準","Azik":"AZIK"});
        data["enums"]["AiModel"] = json!({"None":"使用しない","Zenz":"Zenz","Shunti":"shuntelligence","Jinen":"Jinen","Kanakanji":"kanakanji-edge","Gamma":"Gamma","Qwen":"Qwen","Shion":"Shion"});
        data["fields"].as_array_mut().unwrap().push(json!({"key":"AiModel","type":"AiModel","category":"1a. AI","label":"AIモデル","description":"使用しない・Zenz・Jinen・kanakanji-edge・shuntelligence・Gamma・Qwen・Shionから選択します。導入とパスは選択したモデルだけ表示します。"}));
        // 通貨の換算に使うレートの出どころ。固定は同梱の配布時のレート、自動はホストが
        // ECB の参照レートを取りに行ったもの (取れなければ固定)、手入力は自分で入れた数
        data["enums"]["CurrencyRateMode"] = json!({"Fixed":"固定（同梱のレート）","Auto":"自動（ネットから取得）","Manual":"手入力"});
        data["fields"].as_array_mut().unwrap().push(json!({"key":"CurrencyRateMode","type":"CurrencyRateMode","category":"14. 通貨","label":"通貨のレート","description":"金額の換算に使うレートの出どころです。固定はこの版に同梱した配布時のレート、自動はネットから取った最新のレート (Windows・macOS・Linux。取れなければ固定)、手入力は自分で入れた数です。"}));
        data["fields"].as_array_mut().unwrap().push(json!({"key":"CurrencyDecimals","type":"Integer","category":"14. 通貨","label":"換算した額の小数の桁","description":"換算した額を小数第何位まで書くか (0〜4。既定は 1)。固定・自動・手入力のどれでも同じ桁数で書きます。0 にすると 1 の位まで (15,923 → 2万円)、4 にすると 1.5924万円 のように書きます。"}));
        data["fields"].as_array_mut().unwrap().push(json!({"key":"CurrencyManualRates","type":"String","category":"14. 通貨","label":"手入力のレート","description":"1 単位あたりの円。数値だけなら米ドル (150 と書くと 1 ドル=150 円)、通貨コードを書くとその通貨 (USD 150、EUR=170、GBP:200)。カンマ・セミコロン・改行で区切って複数書けます。"}));
  // プラグイン (変換の拡張パック)。JSON だけを読み、コードは実行しない。既定は無効。
  data["fields"].as_array_mut().unwrap().push(json!({"key":"PluginsEnabled","type":"Boolean","category":"1. 全般","label":"プラグインを使う","description":"プロファイルの plugins フォルダーのプラグイン (JSON の拡張パック) を読み、変換の候補・絵文字・定型句・文脈・辞書・AIモデル・設定を足します。プラグインはコードを実行できません。既定はオフです。設定画面のプラグイン一覧でも切り替えられます。"}));
  data["fields"].as_array_mut().unwrap().push(json!({"key":"PluginDirectory","type":"String","category":"1. 全般","label":"プラグインのフォルダー","description":"空のときはプロファイルの plugins フォルダーを読みます。別のフォルダーに置いたプラグインを使うときに書きます。"}));
  data["fields"].as_array_mut().unwrap().push(json!({"key":"PluginDisabled","type":"String","category":"1. 全般","label":"使わないプラグイン","description":"plugins フォルダーに置いたまま使わないプラグインの id をカンマで区切って書きます (例: example.kaomoji, sample.weather)。"}));
        data
    })
}

pub fn schema() -> Value {
    let data = metadata();
    let mut defaults = Settings::default().0;
    for key in OPTIONAL_BOOLEANS {
        defaults.insert((*key).into(), json!(false));
    }
    let mut properties = serde_json::Map::new();
    for (key, default) in defaults {
        let typ = match &default {
            Value::Bool(_) => "boolean",
            Value::Number(_) => "integer",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
            Value::Null => continue,
        };
        let mut field = json!({"type":typ,"default":default});
        if let Some(meta) = data["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == key)
        {
            field["title"] = meta["label"].clone();
            field["description"] = meta["description"].clone();
            if let Some(choices) = meta["type"]
                .as_str()
                .and_then(|t| data["enums"][t].as_object())
            {
                field["enum"] = json!(choices.keys().collect::<Vec<_>>());
            }
        }
        properties.insert(key, field);
    }
    properties.insert(
        "AiModel".into(),
        json!({"type":"string","enum":["None","Zenz","Shunti","Jinen","Kanakanji","Gamma","Qwen","Shion"],"title":"AIモデル"}),
    );
    properties.insert(
        "UseShunti".into(),
        json!({"type":"boolean","default":false}),
    );
    properties.insert("ShuntiHelperPath".into(), json!({"type":"string"}));
    properties.insert("$schema".into(), json!({"type":"string"}));
    for family in crate::ai_model::AiModel::ALL
        .into_iter()
        .filter(|m| *m != crate::ai_model::AiModel::None)
    {
        properties.insert(crate::ai_catalog::key(family).into(), json!({"type":"string", "enum":crate::ai_catalog::all_models().iter().filter(|m| m.family == family.value()).map(|m| m.id.clone()).collect::<Vec<_>>()}));
    }
    for spec in crate::plugin::setting_specs() {
        let mut property = json!({
            "title": spec.label,
            "description": spec.description,
            "default": spec.default,
        });
        property["type"] = match spec.kind.as_str() {
            "Boolean" => json!("boolean"),
            "Integer" => json!("integer"),
            _ => json!("string"),
        };
        if spec.kind == "Choice" {
            property["enum"] = json!(spec.choices);
        }
        if let Some(minimum) = spec.minimum {
            property["minimum"] = json!(minimum);
        }
        if let Some(maximum) = spec.maximum {
            property["maximum"] = json!(maximum);
        }
        properties.insert(spec.key.clone(), property);
    }
    json!({
        "$schema":"https://json-schema.org/draft/2020-12/schema",
        "title":"Meltype-FLASH config.json",
        "type":"object", "properties":properties, "additionalProperties":false,
    })
}

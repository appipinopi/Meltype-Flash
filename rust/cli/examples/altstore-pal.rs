// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 署名済みアプリと公証後のADPから、公開前のPALソースJSONを作る手動用ツール。
//!
//! 使い方:
//!   cargo run -p meltype-cli --example altstore-pal -- --app <署名済み.app> --adp <ADPのルート> \
//!     --tag <タグ> --marketplace-id <Apple ID> --developer-name <表示名> \
//!     --icon-url <HTTPS URL> --download-url <ADPのmanifest.jsonのHTTPS URL> \
//!     --release-date <公開日> --output <出力先JSON>

use plist::{Dictionary, Value};
use serde::ser::{SerializeMap, Serializer};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// 生成するPALソースJSON。項目の並びはPython版と同じにする。
#[derive(Serialize)]
struct Source {
    name: &'static str,
    subtitle: &'static str,
    website: &'static str,
    nsfw: bool,
    apps: Vec<AppEntry>,
    news: Vec<serde_json::Value>,
}

#[derive(Serialize)]
struct AppEntry {
    name: &'static str,
    #[serde(rename = "bundleIdentifier")]
    bundle_identifier: String,
    #[serde(rename = "marketplaceID")]
    marketplace_id: String,
    #[serde(rename = "developerName")]
    developer_name: String,
    #[serde(rename = "localizedDescription")]
    localized_description: &'static str,
    #[serde(rename = "iconURL")]
    icon_url: String,
    category: &'static str,
    versions: Vec<VersionEntry>,
    #[serde(rename = "appPermissions")]
    app_permissions: AppPermissions,
}

#[derive(Serialize)]
struct VersionEntry {
    version: String,
    #[serde(rename = "buildVersion")]
    build_version: String,
    #[serde(rename = "marketingVersion")]
    marketing_version: String,
    date: String,
    #[serde(rename = "downloadURL")]
    download_url: String,
    size: u64,
    #[serde(rename = "minOSVersion")]
    min_os_version: String,
}

#[derive(Serialize)]
struct AppPermissions {
    entitlements: Vec<String>,
    privacy: Privacy,
}

/// プライバシー説明。見つけた順（本体→拡張）を保って出す。
struct Privacy(Vec<(String, serde_json::Value)>);

impl Serialize for Privacy {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

struct Args {
    app: PathBuf,
    adp: PathBuf,
    tag: String,
    marketplace_id: String,
    developer_name: String,
    icon_url: String,
    download_url: String,
    release_date: String,
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// 認証情報を含まないHTTPS URLか確かめ、パスの部分を返す。
fn https_url_path(value: &str) -> Result<&str, String> {
    let invalid = || "公開URLには認証情報を含まないHTTPS URLを指定してください".to_string();
    let (scheme, rest) = value.split_once("://").ok_or_else(invalid)?;
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(invalid());
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.contains('@') {
        return Err(invalid());
    }
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return Err(invalid());
    }
    if rest.contains('#') {
        return Err("公開URLにフラグメントは指定できません".to_string());
    }
    let path = &rest[authority_end..];
    let path_end = path.find(['?', '#']).unwrap_or(path.len());
    Ok(&path[..path_end])
}

/// 公開日がISO形式（日付だけでも、日時でも）か確かめる。
fn check_release_date(value: &str) -> Result<(), String> {
    let invalid = || format!("Invalid isoformat string: '{value}'");
    let text = value.strip_suffix('Z').unwrap_or(value);
    let (date, time) = match text.find(['T', ' ']) {
        Some(split) => (&text[..split], Some(&text[split + 1..])),
        None => (text, None),
    };
    let (year, month, day) = if date.len() == 8 && digits(date) {
        (
            date[..4].parse::<i64>().map_err(|_| invalid())?,
            date[4..6].parse::<u32>().map_err(|_| invalid())?,
            date[6..8].parse::<u32>().map_err(|_| invalid())?,
        )
    } else {
        let parts: Vec<&str> = date.split('-').collect();
        if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
            return Err(invalid());
        }
        (
            parts[0].parse::<i64>().map_err(|_| invalid())?,
            parts[1].parse::<u32>().map_err(|_| invalid())?,
            parts[2].parse::<u32>().map_err(|_| invalid())?,
        )
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(invalid()),
    };
    if !(1..=9999).contains(&year) || day == 0 || day > days_in_month {
        return Err(invalid());
    }
    if let Some(time) = time {
        // 末尾の時差（+09:00など）を外してから時刻を見る。
        let clock = match time.rfind(['+', '-']) {
            Some(split) if split > 0 => {
                let offset = &time[split + 1..];
                let offset_parts: Vec<&str> = offset.split(':').collect();
                if offset_parts.len() > 3
                    || !offset_parts
                        .iter()
                        .all(|part| part.len() == 2 && digits(part))
                {
                    return Err(invalid());
                }
                &time[..split]
            }
            _ => time,
        };
        let clock = clock.split(['.', ',']).next().unwrap_or("");
        let parts: Vec<&str> = clock.split(':').collect();
        if parts.len() < 2 || parts.len() > 3 {
            return Err(invalid());
        }
        let limits = [24, 60, 60];
        for (part, limit) in parts.iter().zip(limits) {
            if part.len() != 2 || !digits(part) || part.parse::<u32>().unwrap_or(99) >= limit {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn plist_truthy(value: Option<&Value>) -> bool {
    match value {
        None => false,
        Some(Value::Boolean(flag)) => *flag,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Dictionary(map)) => !map.is_empty(),
        Some(Value::Data(data)) => !data.is_empty(),
        Some(Value::Integer(number)) => {
            number.as_signed() != Some(0) && number.as_unsigned() != Some(0)
        }
        Some(Value::Real(number)) => *number != 0.0,
        Some(_) => true,
    }
}

fn load_plist(path: &Path) -> Result<Dictionary, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    // XML形式とバイナリ形式のどちらも読める。
    let value = Value::from_reader(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    value
        .into_dictionary()
        .ok_or_else(|| format!("{}は辞書形式のplistではありません", path.display()))
}

fn plist_to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::String(text) => serde_json::Value::String(text.clone()),
        Value::Boolean(flag) => serde_json::Value::Bool(*flag),
        Value::Integer(number) => number
            .as_signed()
            .map(|signed| serde_json::json!(signed))
            .or_else(|| {
                number
                    .as_unsigned()
                    .map(|unsigned| serde_json::json!(unsigned))
            })
            .unwrap_or(serde_json::Value::Null),
        Value::Real(number) => serde_json::Number::from_f64(*number)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Value::Array(items) => serde_json::Value::Array(items.iter().map(plist_to_json).collect()),
        Value::Dictionary(map) => serde_json::Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), plist_to_json(value)))
                .collect(),
        ),
        Value::Data(data) => {
            serde_json::Value::Array(data.iter().map(|byte| serde_json::json!(byte)).collect())
        }
        Value::Date(date) => serde_json::Value::String(date.to_xml_format()),
        Value::Uid(uid) => serde_json::json!(uid.get()),
        _ => serde_json::Value::Null,
    }
}

/// CFBundleVersionなどをPythonのstr()と同じ見た目にする（12 → "12"、12.0 → "12.0"）。
fn plist_to_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Boolean(true)) => "True".to_string(),
        Some(Value::Boolean(false)) => "False".to_string(),
        Some(Value::Integer(number)) => number
            .as_signed()
            .map(|signed| signed.to_string())
            .or_else(|| number.as_unsigned().map(|unsigned| unsigned.to_string()))
            .unwrap_or_default(),
        Some(Value::Real(number)) if number.fract() == 0.0 => format!("{number:.1}"),
        Some(Value::Real(number)) => format!("{number}"),
        _ => String::new(),
    }
}

/// ディレクトリ以下を再帰的に集め、パス文字列の順に並べる。
fn collect_recursive(root: &Path, suffix: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if file_name(&path).ends_with(suffix) {
            found.push(path.clone());
        }
        // リンク先のディレクトリへは入らない（Pythonのrglobと同じ）。
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            collect_recursive(&path, suffix, found);
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn sorted_recursive(root: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    collect_recursive(root, suffix, &mut found);
    found.sort_by_key(|path| path.to_string_lossy().into_owned());
    found
}

/// codesignの実行口。テストでは偽物に差し替える。
type CodesignRunner<'a> = dyn Fn(&[&str]) -> Result<Vec<u8>, String> + 'a;

/// codesignで署名を確かめ、entitlementsを読む。
fn signed_entitlements(bundle: &Path, run: &CodesignRunner<'_>) -> Result<Dictionary, String> {
    // codesignはmacOSで実行する。署名の検査はAppleの公証確認を代替しない。
    let bundle = bundle.to_string_lossy().into_owned();
    run(&["codesign", "--verify", "--strict", &bundle])?;
    let output = run(&["codesign", "--display", "--entitlements", ":-", &bundle])?;
    let value = Value::from_reader(Cursor::new(output)).map_err(|error| error.to_string())?;
    let entitlements = value
        .into_dictionary()
        .ok_or("entitlementsが辞書形式ではありません")?;
    if plist_truthy(entitlements.get("get-task-allow")) {
        return Err("開発用の署名はPAL配布に使用できません".to_string());
    }
    if !plist_truthy(entitlements.get("application-identifier"))
        || !plist_truthy(entitlements.get("com.apple.developer.team-identifier"))
    {
        return Err("Appleの配布署名とTeam IDが必要です".to_string());
    }
    Ok(entitlements)
}

fn real_codesign(args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new(args[0])
        .args(&args[1..])
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "Command '{args:?}' returned non-zero exit status {}.",
            output.status.code().unwrap_or(-1)
        ))
    }
}

fn make_source(
    args: &Args,
    entitlements_of: &dyn Fn(&Path) -> Result<Dictionary, String>,
) -> Result<Source, String> {
    // flash-v<数字.数字.数字>[-preview.<数字>] で、0.1.0-preview.6以降だけが対象。
    let parsed_tag = (|| {
        let rest = args.tag.strip_prefix("flash-v")?;
        let (version, preview) = match rest.split_once("-preview.") {
            Some((version, preview)) => (version, Some(preview)),
            None => (rest, None),
        };
        let parts: Vec<&str> = version.split('.').collect();
        if parts.len() != 3 || !parts.iter().all(|part| digits(part)) {
            return None;
        }
        if preview.is_some_and(|preview| !digits(preview)) {
            return None;
        }
        let numbers: Vec<u64> = parts
            .iter()
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        let preview_number = match preview {
            Some(preview) => Some(preview.parse::<u64>().ok()?),
            None => None,
        };
        // 正式版は同じ版のプレビュー版より後として比べる。
        let key = (
            numbers[0],
            numbers[1],
            numbers[2],
            u64::from(preview.is_none()),
            preview_number.unwrap_or(0),
        );
        Some((version.to_string(), preview.map(str::to_string), key))
    })();
    let Some((tag_version, preview, key)) = parsed_tag else {
        return Err(
            "PAL対応はflash-v0.1.0-preview.6以降の正式版・プレビュー版が対象です".to_string(),
        );
    };
    if key < (0, 1, 0, 0, 6) {
        return Err(
            "PAL対応はflash-v0.1.0-preview.6以降の正式版・プレビュー版が対象です".to_string(),
        );
    }
    if !digits(&args.marketplace_id) || args.marketplace_id.starts_with('0') {
        return Err("App Store Connectの実際のApple IDを指定してください".to_string());
    }
    if args.developer_name.trim().is_empty() {
        return Err("開発者の表示名が必要です".to_string());
    }
    check_release_date(&args.release_date)?;
    https_url_path(&args.icon_url)?;
    let download_path = https_url_path(&args.download_url)?;
    if !download_path.ends_with("/manifest.json") {
        return Err("IPAではなく、公開するADPのmanifest.json URLを指定してください".to_string());
    }

    let signature = args.adp.join("signature");
    if !signature.is_file() || fs::metadata(&signature).map(|m| m.len()).unwrap_or(0) == 0 {
        return Err("公証後のADPのsignatureが必要です".to_string());
    }
    let manifest_text =
        fs::read_to_string(args.adp.join("manifest.json")).map_err(|e| e.to_string())?;
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_text).map_err(|e| e.to_string())?;
    if manifest.as_object().is_none_or(|map| map.is_empty()) {
        return Err("ADPのmanifest.jsonが空です".to_string());
    }
    let variants = sorted_recursive(&args.adp.join("variant"), ".ipa");
    if variants.is_empty()
        || variants
            .iter()
            .any(|path| fs::metadata(path).map(|m| m.len()).unwrap_or(0) == 0)
    {
        return Err("ADPのvariant内に実際のIPAが必要です".to_string());
    }

    let info = load_plist(&args.app.join("Info.plist"))?;
    if info
        .get("CFBundleShortVersionString")
        .and_then(Value::as_string)
        != Some(tag_version.as_str())
    {
        return Err("タグとアプリのCFBundleShortVersionStringが一致しません".to_string());
    }
    let build_version = plist_to_text(info.get("CFBundleVersion"));
    let build_parts: Vec<&str> = build_version.split('.').collect();
    if build_parts.len() > 3 || !build_parts.iter().all(|part| digits(part)) {
        return Err("CFBundleVersionが必要です".to_string());
    }
    let min_os = info.get("MinimumOSVersion").and_then(Value::as_string);
    let bundle_id = info.get("CFBundleIdentifier").and_then(Value::as_string);
    let (Some(min_os), Some(bundle_id)) = (min_os, bundle_id) else {
        return Err("アプリの最低OSとBundle Identifierが必要です".to_string());
    };
    if min_os.is_empty() || bundle_id.is_empty() {
        return Err("アプリの最低OSとBundle Identifierが必要です".to_string());
    }
    let keyboard = args.app.join("PlugIns").join("MeltypeFlashKeyboard.appex");
    if !keyboard.is_dir() {
        return Err("キーボード拡張がありません。拡張を保持して署名してください".to_string());
    }

    let mut permissions: BTreeSet<String> = BTreeSet::new();
    let mut privacy: Vec<(String, serde_json::Value)> = Vec::new();
    let mut parent: Option<(String, BTreeSet<String>)> = None;
    let mut bundles = vec![args.app.clone()];
    bundles.extend(sorted_recursive(&args.app, ".appex"));
    for bundle in &bundles {
        let bundle_info = load_plist(&bundle.join("Info.plist"))?;
        if bundle_info.get("DTPlatformName").and_then(Value::as_string) != Some("iphoneos") {
            return Err("Simulator版はPAL配布に使用できません".to_string());
        }
        for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
            if bundle_info.get(key) != info.get(key) {
                return Err("本体と拡張のバージョンが一致しません".to_string());
            }
        }
        let child_id = bundle_info
            .get("CFBundleIdentifier")
            .and_then(Value::as_string)
            .ok_or("'CFBundleIdentifier'")?;
        if *bundle == keyboard {
            if !child_id.starts_with(&format!("{bundle_id}.")) {
                return Err("キーボードのBundle Identifierが本体に属していません".to_string());
            }
            let point = bundle_info
                .get("NSExtension")
                .and_then(Value::as_dictionary)
                .and_then(|extension| extension.get("NSExtensionPointIdentifier"))
                .and_then(Value::as_string);
            if point != Some("com.apple.keyboard-service") {
                return Err("キーボード拡張の種類が不正です".to_string());
            }
        }
        let entitlements = entitlements_of(bundle)?;
        let groups: BTreeSet<String> =
            match entitlements.get("com.apple.security.application-groups") {
                Some(Value::Array(items)) if !items.is_empty() => items
                    .iter()
                    .map(|item| format!("{:?}", plist_to_json(item)))
                    .collect(),
                _ => {
                    return Err("背景設定を共有するApp Groupの配布署名が必要です".to_string());
                }
            };
        let team = entitlements
            .get("com.apple.developer.team-identifier")
            .and_then(Value::as_string)
            .ok_or("'com.apple.developer.team-identifier'")?;
        if entitlements
            .get("application-identifier")
            .and_then(Value::as_string)
            != Some(&format!("{team}.{child_id}"))
        {
            return Err(
                "署名のApplication IdentifierとBundle Identifierが一致しません".to_string(),
            );
        }
        match &parent {
            None => parent = Some((team.to_string(), groups)),
            Some((parent_team, parent_groups)) => {
                if team != parent_team || groups != *parent_groups {
                    return Err("本体と拡張の署名チーム・App Groupが一致しません".to_string());
                }
            }
        }
        permissions.extend(entitlements.keys().cloned());
        for (key, value) in bundle_info.iter() {
            if key.starts_with("NS") && key.contains("UsageDescription") {
                match privacy.iter_mut().find(|(existing, _)| existing == key) {
                    Some((_, slot)) => *slot = plist_to_json(value),
                    None => privacy.push((key.clone(), plist_to_json(value))),
                }
            }
        }
    }
    permissions.remove("application-identifier");
    permissions.remove("com.apple.developer.team-identifier");

    Ok(Source {
        name: "Meltype-FLASH",
        subtitle: "日本語・英語を入力できるキーボード",
        website: "https://github.com/appipinopi/Meltype-Flash",
        nsfw: false,
        apps: vec![AppEntry {
            name: "Meltype-FLASH",
            bundle_identifier: bundle_id.to_string(),
            marketplace_id: args.marketplace_id.clone(),
            developer_name: args.developer_name.clone(),
            localized_description: "日本語・英語の入力、かなフリックとQWERTYに対応するキーボードです。設定アプリでキーボードを追加して使います。",
            icon_url: args.icon_url.clone(),
            category: "utilities",
            versions: vec![VersionEntry {
                version: tag_version.clone(),
                build_version,
                marketing_version: match &preview {
                    Some(preview) => format!("{tag_version} Pre{preview}"),
                    None => tag_version,
                },
                date: args.release_date.clone(),
                download_url: args.download_url.clone(),
                size: fs::metadata(&variants[0]).map(|m| m.len()).unwrap_or(0),
                min_os_version: min_os.to_string(),
            }],
            app_permissions: AppPermissions {
                entitlements: permissions.into_iter().collect(),
                privacy: Privacy(privacy),
            },
        }],
        news: Vec::new(),
    })
}

fn write_source(output: &Path, source: &Source) -> Result<(), String> {
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
    }
    // 既存の公開履歴やソースを誤って上書きしない。
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|error| error.to_string())?;
    let json = serde_json::to_string_pretty(source).map_err(|error| error.to_string())?;
    file.write_all(json.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .map_err(|error| error.to_string())
}

const USAGE: &str = "使い方: altstore-pal --app <署名済み.app> --adp <ADPのルート> --tag <タグ> \
--marketplace-id <Apple ID> --developer-name <表示名> --icon-url <HTTPS URL> \
--download-url <ADPのmanifest.jsonのHTTPS URL> --release-date <公開日> --output <出力先JSON>";

fn parse_args(argv: &[String]) -> Result<(Args, PathBuf), String> {
    let names = [
        "app",
        "adp",
        "tag",
        "marketplace-id",
        "developer-name",
        "icon-url",
        "download-url",
        "release-date",
        "output",
    ];
    let mut values: Vec<(String, String)> = Vec::new();
    let mut index = 0;
    while index < argv.len() {
        let arg = &argv[index];
        let Some(option) = arg.strip_prefix("--") else {
            return Err(format!("不明な引数です: {arg}"));
        };
        let (name, inline) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (option, None),
        };
        if !names.contains(&name) {
            return Err(format!("不明な引数です: --{name}"));
        }
        let value = match inline {
            Some(value) => value,
            None => {
                index += 1;
                argv.get(index)
                    .cloned()
                    .ok_or_else(|| format!("--{name} の値が必要です"))?
            }
        };
        values.push((name.to_string(), value));
        index += 1;
    }
    let get = |name: &str| -> Result<String, String> {
        values
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .ok_or_else(|| format!("--{name} が必要です"))
    };
    Ok((
        Args {
            app: PathBuf::from(get("app")?),
            adp: PathBuf::from(get("adp")?),
            tag: get("tag")?,
            marketplace_id: get("marketplace-id")?,
            developer_name: get("developer-name")?,
            icon_url: get("icon-url")?,
            download_url: get("download-url")?,
            release_date: get("release-date")?,
        },
        PathBuf::from(get("output")?),
    ))
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("署名済みアプリと公証後のADPから、公開前のPALソースJSONを作る。\n{USAGE}");
        return;
    }
    let (args, output) = match parse_args(&argv) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{USAGE}\n{error}");
            std::process::exit(2);
        }
    };
    let result = make_source(&args, &|bundle| signed_entitlements(bundle, &real_codesign))
        .and_then(|source| write_source(&output, &source));
    if let Err(error) = result {
        eprintln!("PALソースを生成できません: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(entries: &[(&str, Value)]) -> Dictionary {
        entries
            .iter()
            .map(|(key, value)| (key.to_string(), value.clone()))
            .collect()
    }

    fn text(value: &str) -> Value {
        Value::String(value.to_string())
    }

    struct Fixture {
        _temp: tempfile::TempDir,
        app: PathBuf,
        keyboard: PathBuf,
        adp: PathBuf,
        info: Dictionary,
        child_info: Dictionary,
        args: Args,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let app = root.join("MeltypeFlash.app");
            let keyboard = app.join("PlugIns").join("MeltypeFlashKeyboard.appex");
            fs::create_dir_all(&keyboard).unwrap();
            let info = dict(&[
                ("CFBundleIdentifier", text("com.appipinopi.meltypeflash")),
                ("CFBundleShortVersionString", text("0.1.0")),
                ("CFBundleVersion", text("12")),
                ("MinimumOSVersion", text("15.0")),
                ("DTPlatformName", text("iphoneos")),
            ]);
            let mut child_info = info.clone();
            child_info.insert(
                "CFBundleIdentifier".to_string(),
                text("com.appipinopi.meltypeflash.keyboard"),
            );
            child_info.insert(
                "NSExtension".to_string(),
                Value::Dictionary(dict(&[(
                    "NSExtensionPointIdentifier",
                    text("com.apple.keyboard-service"),
                )])),
            );
            child_info.insert(
                "NSCameraUsageDescription".to_string(),
                text("テスト用の権限説明"),
            );
            Self::write_info(&app, &info);
            Self::write_info(&keyboard, &child_info);
            let adp = root.join("adp");
            fs::create_dir_all(adp.join("variant")).unwrap();
            fs::write(adp.join("manifest.json"), "{\"test\": true}").unwrap();
            fs::write(adp.join("signature"), b"test-signature").unwrap();
            fs::write(adp.join("variant").join("test.ipa"), b"test-ipa").unwrap();
            let args = Args {
                app: app.clone(),
                adp: adp.clone(),
                tag: "flash-v0.1.0-preview.6".to_string(),
                marketplace_id: "123456789".to_string(),
                developer_name: "Test Developer".to_string(),
                icon_url: "https://example.com/icon.png".to_string(),
                download_url: "https://example.com/pre6/manifest.json".to_string(),
                release_date: "2026-10-24".to_string(),
            };
            Self {
                _temp: temp,
                app,
                keyboard,
                adp,
                info,
                child_info,
                args,
            }
        }

        fn write_info(bundle: &Path, info: &Dictionary) {
            // Pythonのplistlib.dumpsと同じバイナリ形式で書く。
            let mut bytes = Vec::new();
            Value::Dictionary(info.clone())
                .to_writer_binary(&mut bytes)
                .unwrap();
            fs::write(bundle.join("Info.plist"), bytes).unwrap();
        }

        fn entitlements(&self, bundle: &Path) -> Dictionary {
            let identifier = if bundle == self.keyboard {
                "com.appipinopi.meltypeflash.keyboard"
            } else {
                "com.appipinopi.meltypeflash"
            };
            dict(&[
                (
                    "application-identifier",
                    text(&format!("TEAM.{identifier}")),
                ),
                ("com.apple.developer.team-identifier", text("TEAM")),
                (
                    "com.apple.security.application-groups",
                    Value::Array(vec![text("group.test")]),
                ),
            ])
        }

        fn generate(&self) -> Result<serde_json::Value, String> {
            let source = make_source(&self.args, &|bundle| Ok(self.entitlements(bundle)))?;
            Ok(serde_json::to_value(source).unwrap())
        }

        fn set_stable_version(&mut self) {
            self.args.tag = "flash-v1.0.0".to_string();
            for info in [&mut self.info, &mut self.child_info] {
                info.insert("CFBundleShortVersionString".to_string(), text("1.0.0"));
                info.insert("CFBundleVersion".to_string(), text("13"));
            }
            Self::write_info(&self.app, &self.info);
            Self::write_info(&self.keyboard, &self.child_info);
        }
    }

    #[test]
    fn source_uses_actual_versions_size_and_extension_permissions() {
        let fixture = Fixture::new();
        let source = fixture.generate().unwrap();
        let app = &source["apps"][0];
        assert_eq!(app["versions"][0]["version"], "0.1.0");
        assert_eq!(app["versions"][0]["buildVersion"], "12");
        assert_eq!(app["versions"][0]["marketingVersion"], "0.1.0 Pre6");
        assert_eq!(app["versions"][0]["size"], 8);
        assert_eq!(
            app["appPermissions"]["entitlements"],
            serde_json::json!(["com.apple.security.application-groups"])
        );
        assert_eq!(
            app["appPermissions"]["privacy"]["NSCameraUsageDescription"],
            "テスト用の権限説明"
        );
    }

    #[test]
    fn pre5_and_older_are_rejected() {
        let mut fixture = Fixture::new();
        for tag in ["flash-v0.1.0-preview.5", "flash-v0.0.9-preview.99"] {
            fixture.args.tag = tag.to_string();
            assert!(fixture.generate().is_err(), "{tag}");
        }
    }

    #[test]
    fn stable_source_uses_matching_app_and_extension_versions() {
        let mut fixture = Fixture::new();
        fixture.set_stable_version();
        let source = fixture.generate().unwrap();
        let app = &source["apps"][0];
        assert_eq!(app["versions"][0]["version"], "1.0.0");
        assert_eq!(app["versions"][0]["buildVersion"], "13");
        assert_eq!(app["versions"][0]["marketingVersion"], "1.0.0");
        assert_eq!(
            app["appPermissions"]["entitlements"],
            serde_json::json!(["com.apple.security.application-groups"])
        );
    }

    #[test]
    fn stable_tag_and_app_version_must_match() {
        let mut fixture = Fixture::new();
        fixture.args.tag = "flash-v1.0.0".to_string();
        let error = fixture.generate().unwrap_err();
        assert!(error.contains("タグとアプリ"), "{error}");
    }

    #[test]
    fn stable_extension_version_and_build_must_match_app() {
        let mut fixture = Fixture::new();
        fixture.set_stable_version();
        for (key, value) in [
            ("CFBundleShortVersionString", "0.1.0"),
            ("CFBundleVersion", "12"),
        ] {
            let mut child = fixture.child_info.clone();
            child.insert(key.to_string(), text(value));
            Fixture::write_info(&fixture.keyboard, &child);
            let error = fixture.generate().unwrap_err();
            assert!(error.contains("本体と拡張のバージョン"), "{key}: {error}");
        }
    }

    #[test]
    fn stable_tags_older_than_pal_support_are_rejected() {
        let mut fixture = Fixture::new();
        for tag in ["flash-v0.0.9", "v1.0.0", "flash-v1.0.0-pre.1"] {
            fixture.args.tag = tag.to_string();
            let error = fixture.generate().unwrap_err();
            assert!(error.contains("PAL対応"), "{tag}: {error}");
        }
    }

    #[test]
    fn unsigned_ipa_url_is_rejected() {
        let mut fixture = Fixture::new();
        fixture.args.download_url = "https://example.com/unsigned.ipa".to_string();
        assert!(fixture.generate().is_err());
    }

    #[test]
    fn missing_adp_signature_is_rejected() {
        let fixture = Fixture::new();
        fs::remove_file(fixture.adp.join("signature")).unwrap();
        assert!(fixture.generate().is_err());
    }

    #[test]
    fn missing_keyboard_is_rejected() {
        let fixture = Fixture::new();
        fs::remove_file(fixture.keyboard.join("Info.plist")).unwrap();
        fs::remove_dir(&fixture.keyboard).unwrap();
        assert!(fixture.generate().is_err());
    }

    #[test]
    fn simulator_and_mismatched_build_are_rejected() {
        let fixture = Fixture::new();
        for (key, value) in [
            ("DTPlatformName", "iphonesimulator"),
            ("CFBundleVersion", "13"),
        ] {
            let mut child = fixture.child_info.clone();
            child.insert(key.to_string(), text(value));
            Fixture::write_info(&fixture.keyboard, &child);
            assert!(fixture.generate().is_err(), "{key}");
        }
    }

    #[test]
    fn mismatched_app_groups_are_rejected() {
        let fixture = Fixture::new();
        let result = make_source(&fixture.args, &|bundle| {
            let mut entitlements = fixture.entitlements(bundle);
            if bundle == fixture.keyboard {
                entitlements.insert(
                    "com.apple.security.application-groups".to_string(),
                    Value::Array(vec![text("group.other")]),
                );
            }
            Ok(entitlements)
        });
        assert!(result.is_err());
    }

    #[test]
    fn codesign_failure_is_not_ignored() {
        let fixture = Fixture::new();
        let result = signed_entitlements(&fixture.app, &|_| {
            Err("Command 'codesign' returned non-zero exit status 1.".to_string())
        });
        assert!(result.is_err());
    }

    #[test]
    fn development_signature_is_rejected() {
        let fixture = Fixture::new();
        let mut bytes = Vec::new();
        Value::Dictionary(dict(&[("get-task-allow", Value::Boolean(true))]))
            .to_writer_binary(&mut bytes)
            .unwrap();
        let result = signed_entitlements(&fixture.app, &|_| Ok(bytes.clone()));
        assert!(result.is_err());
    }

    #[test]
    fn xml_info_plist_is_accepted() {
        let fixture = Fixture::new();
        let mut bytes = Vec::new();
        Value::Dictionary(fixture.info.clone())
            .to_writer_xml(&mut bytes)
            .unwrap();
        fs::write(fixture.app.join("Info.plist"), bytes).unwrap();
        assert!(fixture.generate().is_ok());
    }

    #[test]
    fn https_url_rejects_credentials_and_fragments() {
        let mut fixture = Fixture::new();
        for url in [
            "http://example.com/icon.png",
            "https://user:pass@example.com/icon.png",
            "https://example.com/icon.png#fragment",
            "https:///icon.png",
        ] {
            fixture.args.icon_url = url.to_string();
            assert!(fixture.generate().is_err(), "{url}");
        }
    }

    #[test]
    fn output_is_never_overwritten() {
        let fixture = Fixture::new();
        let source =
            make_source(&fixture.args, &|bundle| Ok(fixture.entitlements(bundle))).unwrap();
        let output = fixture
            ._temp
            .path()
            .join("nested")
            .join("altstore-source.json");
        write_source(&output, &source).unwrap();
        let written = fs::read_to_string(&output).unwrap();
        assert!(written.ends_with('\n'));
        let parsed: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(parsed["name"], "Meltype-FLASH");
        assert!(write_source(&output, &source).is_err());
        assert_eq!(fs::read_to_string(&output).unwrap(), written);
    }
}

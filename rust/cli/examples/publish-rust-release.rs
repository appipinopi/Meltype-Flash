// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 全OS・測定値・本文画像を検証して、リリースの下書きを作る。
//!
//! 使い方: cargo run --locked -p meltype-cli --example publish-rust-release --
//!   --tag <タグ> --sha <40桁SHA> --assets <配布物ディレクトリ>
//!   (--benchmark <測定ディレクトリ> | --skip-benchmark)
//!   --output <本文出力先> [--publish] [--update-existing]
//!
//! 変更内容は折りたたまず表示し、ベンチマークだけを折りたたむ。

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const REPO: &str = "appipinopi/Meltype-Flash";
const MEDIA_BRANCH: &str = "release-media";
const COMBINED_IMAGES: &[&str] = &[
    "speed-32-64.png",
    "speed-128-256.png",
    "speed-short-edit.png",
    "cpu.png",
    "ram.png",
];
const PACKAGES: &[&str] = &[
    "Meltype-flash-Windows-x64.zip",
    "Meltype-flash-Linux-x64.tar.gz",
    "Meltype-flash-macOS-arm64.zip",
    "Meltype-flash-macOS-x64.zip",
    "Meltype-flash-Android-debug.apk",
    "Meltype-flash-ChromeOS.zip",
    "Meltype-flash-iOS-unsigned.ipa",
    "Meltype-flash-iOS-Simulator-arm64.zip",
    "Meltype-flash-iOS-source.zip",
    "Meltype-flash-Linux-x64.deb",
    "Meltype-flash-Linux-x64.rpm",
    "Meltype-flash-Windows-x64-setup.exe",
    "Meltype-flash-Shunti-Linux-x64.tar.gz",
    "Meltype-flash-Shunti-Windows-x64.zip",
    "Meltype-flash-Shunti-macOS-arm64.zip",
    "Meltype-flash-Shunti-macOS-x64.zip",
    "Meltype-flash-ChromeOS.crx",
    "updates.xml",
];
const DOCUMENTS: &[&str] = &["LICENSE", "THIRD-PARTY-NOTICES.md", "SHA256SUMS.txt"];

fn rust_images() -> Vec<String> {
    COMBINED_IMAGES
        .iter()
        .map(|name| format!("rust-{name}"))
        .collect()
}
fn images() -> Vec<String> {
    let mut all = rust_images();
    all.extend(COMBINED_IMAGES.iter().map(|name| name.to_string()));
    all
}
fn zoom_images() -> Vec<String> {
    images()
        .iter()
        .map(|name| name.replace(".png", ".svg"))
        .collect()
}

type GhFn<'a> = dyn Fn(&[String], Option<&Value>) -> Result<String, String> + 'a;
type GitFn<'a> = dyn Fn(&[String]) -> Result<String, String> + 'a;

fn real_gh(args: &[String], payload: Option<&Value>) -> Result<String, String> {
    let mut command = Command::new("gh");
    command.args(args);
    if payload.is_some() {
        command.args(["--input", "-"]);
        command.stdin(Stdio::piped());
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    if let Some(payload) = payload {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(payload).unwrap().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(format!(
            "gh が失敗しました ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn real_git(args: &[String]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(format!(
            "git が失敗しました ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn api(
    gh: &GhFn,
    path: &str,
    payload: Option<&Value>,
    method: Option<&str>,
) -> Result<Value, String> {
    let mut args = vec!["api".to_string(), format!("repos/{REPO}/{path}")];
    if let Some(method) = method {
        args.push("--method".to_string());
        args.push(method.to_string());
    }
    let text = gh(&args, payload)?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn find_release(gh: &GhFn, tag: &str) -> Result<Option<Value>, String> {
    // タグ未作成の下書きは /releases/tags/{tag} では取得できない。
    // 認証済みの一覧を全ページ検索し、既存の下書きも重複作成しない。
    let args: Vec<String> = [
        "api",
        &format!("repos/{REPO}/releases?per_page=100"),
        "--paginate",
        "--slurp",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let pages: Value = serde_json::from_str(&gh(&args, None)?).map_err(|e| e.to_string())?;
    if let Some(pages) = pages.as_array() {
        for page in pages {
            if let Some(releases) = page.as_array() {
                for release in releases {
                    if release["tag_name"].as_str() == Some(tag) {
                        return Ok(Some(release.clone()));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn asset_digests(release: &Value) -> BTreeMap<String, Option<String>> {
    release["assets"]
        .as_array()
        .map(|assets| {
            assets
                .iter()
                .filter_map(|asset| {
                    asset["name"].as_str().map(|name| {
                        (
                            name.to_string(),
                            asset["digest"].as_str().map(str::to_string),
                        )
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn validate_existing_release(
    gh: &GhFn,
    release: Option<&Value>,
    tag: &str,
    sha: &str,
    prerelease: bool,
) -> Result<BTreeMap<String, Option<String>>, String> {
    let Some(release) = release else {
        return Err(
            "ベンチマーク更新対象の公開リリースが見つからないか、設定が一致しません".to_string(),
        );
    };
    if release["draft"].as_bool() == Some(true)
        || release["prerelease"].as_bool() != Some(prerelease)
    {
        return Err(
            "ベンチマーク更新対象の公開リリースが見つからないか、設定が一致しません".to_string(),
        );
    }
    if release["tag_name"].as_str() != Some(tag) {
        return Err("更新対象のタグが一致しません".to_string());
    }
    let target = api(gh, &format!("git/ref/tags/{tag}"), None, None)?;
    if target["object"]["sha"].as_str() != Some(sha) {
        return Err("公開済みタグのソースSHAが更新対象と一致しません".to_string());
    }
    let expected: HashSet<&str> = PACKAGES.iter().chain(DOCUMENTS).copied().collect();
    let assets = asset_digests(release);
    if assets.keys().map(String::as_str).collect::<HashSet<_>>() != expected
        || assets
            .values()
            .any(|digest| !digest.as_deref().is_some_and(|d| d.starts_with("sha256:")))
    {
        return Err("既存の配布ファイル一式またはSHA256が確認できません".to_string());
    }
    Ok(assets)
}

fn update_existing_release(
    gh: &GhFn,
    release: &Value,
    title: &str,
    body: &str,
    original_assets: &BTreeMap<String, Option<String>>,
) -> Result<Value, String> {
    let id = release["id"].as_u64().ok_or("リリースIDがありません")?;
    let updated = api(
        gh,
        &format!("releases/{id}"),
        Some(&json!({"name": title, "body": body})),
        Some("PATCH"),
    )?;
    let assets = asset_digests(&updated);
    if normalize_markdown(updated["body"].as_str().unwrap_or("")) != normalize_markdown(body)
        || &assets != original_assets
    {
        return Err("更新後の本文が一致しないか、既存の配布ファイルが変わりました".to_string());
    }
    Ok(updated)
}

/// Cargo.toml の [workspace.package] version を読む (Python版 tomllib 相当)。
fn workspace_version(manifest: &str) -> Result<String, String> {
    let mut in_section = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
            continue;
        }
        if in_section {
            if let Some(rest) = line.strip_prefix("version") {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('=') {
                    let value = rest.trim().trim_matches(|c| c == '"' || c == '\'');
                    return Ok(value.to_string());
                }
            }
        }
    }
    Err("Cargo.toml に workspace.package.version がありません".to_string())
}

fn source_version(git: &GitFn, sha: &str) -> Result<String, String> {
    let manifest = git(&["show".to_string(), format!("{sha}:Cargo.toml")])?;
    workspace_version(&manifest)
}

fn is_table_row(line: &str) -> bool {
    line.len() >= 2 && line.starts_with('|') && line.ends_with('|')
}

fn normalize_markdown(text: &str) -> String {
    let text = text.replace('\r', "");
    let lines: Vec<&str> = text.split('\n').collect();
    let mut output: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if lines[index].is_empty() {
            let mut next = index;
            while next < lines.len() && lines[next].is_empty() {
                next += 1;
            }
            let before = output.last().copied().unwrap_or("");
            let after = lines.get(next).copied().unwrap_or("");
            // 表の行同士の間の空行は取り除き、それ以外は空行1つまでに潰す。
            if !(is_table_row(before) && is_table_row(after))
                && !output.is_empty()
                && next < lines.len()
            {
                output.push("");
            }
            index = next;
        } else {
            output.push(lines[index]);
            index += 1;
        }
    }
    format!("{}\n", output.join("\n").trim())
}

fn collapse_benchmark(body: &str) -> Result<String, String> {
    // 変更内容はそのまま表示し、長大な測定結果だけを閉じる。
    let heading = "## ベンチマーク";
    let (before, content) = body
        .split_once(&format!("{heading}\n"))
        .ok_or("ベンチマーク見出しがありません")?;
    let content = if content.trim_start().starts_with("<details>") {
        content.to_string()
    } else {
        format!(
            "\n<details>\n<summary>▶ ベンチマーク</summary>\n\n{}\n\n</details>\n\n",
            content.trim()
        )
    };
    Ok(normalize_markdown(&format!("{before}{heading}\n{content}")))
}

fn sha256_hex(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn read_text_bom(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    Ok(text
        .strip_prefix('\u{feff}')
        .map(str::to_string)
        .unwrap_or(text))
}

fn validate_assets(directory: &Path) -> Result<(), String> {
    let expected: HashSet<&str> = PACKAGES.iter().chain(DOCUMENTS).copied().collect();
    let actual: HashSet<String> = fs::read_dir(directory)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    if actual.iter().map(String::as_str).collect::<HashSet<_>>() != expected {
        return Err("配布ファイルが不足、または不要な添付が混入しています".to_string());
    }
    if expected.iter().any(|name| {
        let path = directory.join(name);
        !path.is_file() || fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == 0
    }) {
        return Err("空の配布ファイルがあります".to_string());
    }
    let sums_text = read_text_bom(&directory.join("SHA256SUMS.txt"))?;
    let mut sums: BTreeMap<String, String> = BTreeMap::new();
    for line in sums_text.lines() {
        let mut parts = line.splitn(2, |c: char| c.is_whitespace());
        let (Some(digest), Some(name)) = (parts.next(), parts.next()) else {
            return Err("SHA256SUMS.txt の形式が不正です".to_string());
        };
        sums.insert(name.trim().to_string(), digest.to_string());
    }
    if !PACKAGES.iter().all(|name| sums.contains_key(*name)) {
        return Err("全OSのチェックサムが必要です".to_string());
    }
    for name in PACKAGES {
        let data = fs::read(directory.join(name)).map_err(|e| e.to_string())?;
        if sha256_hex(&data) != sums[*name] {
            return Err(format!("配布ファイルのSHA256不一致: {name}"));
        }
    }
    Ok(())
}

fn is_svg_root(path: &Path) -> bool {
    // Python版 ElementTree のルートタグ {http://www.w3.org/2000/svg}svg 検査相当。
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let mut rest = text.trim_start();
    loop {
        if let Some(stripped) = rest.strip_prefix("<?") {
            let Some(end) = stripped.find("?>") else {
                return false;
            };
            rest = stripped[end + 2..].trim_start();
        } else if let Some(stripped) = rest.strip_prefix("<!--") {
            let Some(end) = stripped.find("-->") else {
                return false;
            };
            rest = stripped[end + 3..].trim_start();
        } else if rest.starts_with("<!") {
            let Some(end) = rest.find('>') else {
                return false;
            };
            rest = rest[end + 1..].trim_start();
        } else {
            break;
        }
    }
    let Some(tag_end) = rest.find('>') else {
        return false;
    };
    let tag = &rest[..tag_end];
    (tag.starts_with("<svg ") || tag.starts_with("<svg>") || tag == "<svg")
        && (tag.contains("xmlns=\"http://www.w3.org/2000/svg\"")
            || tag.contains("xmlns='http://www.w3.org/2000/svg'"))
}

fn validate_benchmark(directory: &Path, sha: &str) -> Result<(Value, String), String> {
    let report: Value = serde_json::from_str(&read_text_bom(&directory.join("report.json"))?)
        .map_err(|e| e.to_string())?;
    if report["comparison_kind"].as_str() != Some("rust-versions")
        || report["new_commit"].as_str() != Some(sha)
    {
        return Err("ビルド元とベンチマークのコミットが一致しません".to_string());
    }
    if ![
        "binaries_unchanged",
        "sources_unchanged",
        "accepted_performance_baseline",
    ]
    .iter()
    .all(|key| report[*key].as_bool() == Some(true))
    {
        return Err("測定前後の整合性検査が必要です".to_string());
    }
    let non_empty = |value: &Value| match value {
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Null => false,
        _ => true,
    };
    if !non_empty(&report["results"]) || !non_empty(&report["process_resources"]) {
        return Err("ベンチマークの測定値がありません".to_string());
    }
    let accuracy = &report["fixed_text_accuracy"];
    let accuracy_path = directory.join("accuracy.json");
    let accuracy_ok = !accuracy.is_null()
        && accuracy["non_regression_gate"]["passed"].as_bool() == Some(true)
        && accuracy_path.is_file()
        && read_text_bom(&accuracy_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .is_some_and(|parsed| &parsed == accuracy);
    if !accuracy_ok {
        return Err("固定文の精度チェック結果が必要です".to_string());
    }
    let old_commit = report["old_commit"].as_str().unwrap_or("");
    if old_commit.len() != 40
        || !old_commit
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("以前の版のコミットSHAが不正です".to_string());
    }
    let summary: Value =
        serde_json::from_str(&read_text_bom(&directory.join("charts/summary.json"))?)
            .map_err(|e| e.to_string())?;
    let report_bytes = fs::read(directory.join("report.json")).map_err(|e| e.to_string())?;
    if summary["full_report_sha256"].as_str() != Some(sha256_hex(&report_bytes).as_str()) {
        return Err("箱ひげ図と測定レポートが一致しません".to_string());
    }
    for name in images() {
        let data = fs::read(directory.join("charts").join(&name)).map_err(|e| e.to_string())?;
        if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(format!("箱ひげ図がありません: {name}"));
        }
    }
    for name in zoom_images() {
        if !is_svg_root(&directory.join("charts").join(&name)) {
            return Err(format!("拡大用のSVGが不正です: {name}"));
        }
    }
    let notes = read_text_bom(&directory.join("charts/README.md"))?;
    if ![
        "## 固定文の精度",
        "## 全入力の中央値",
        "## CPU・RAMのプロセス中央値",
        "## 全画像",
    ]
    .iter()
    .all(|heading| notes.contains(heading))
    {
        return Err("測定結果の本文がありません".to_string());
    }
    let before_images = notes.split("## 全画像").next().unwrap_or("");
    Ok((report, normalize_markdown(before_images)))
}

fn parse_tag(tag: &str) -> Result<(String, Option<String>), String> {
    let error = || "Flashの正式版またはプレビュー版のタグが必要です".to_string();
    let rest = tag.strip_prefix("flash-v").ok_or_else(error)?;
    let (version, preview) = match rest.split_once("-preview.") {
        Some((version, preview)) => {
            if preview.is_empty() || !preview.bytes().all(|b| b.is_ascii_digit()) {
                return Err(error());
            }
            (version, Some(preview.to_string()))
        }
        None => (rest, None),
    };
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(error());
    }
    Ok((version.to_string(), preview))
}

fn notes_heading(tag: &str) -> Result<String, String> {
    // リリースノートの見出し。タグはゼロ埋め (flash-v0001.0001.0019)、ノートは 1.1.19 と書く。
    let (version, preview) = parse_tag(tag)?;
    let normalized = version
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0).to_string())
        .collect::<Vec<_>>()
        .join(".");
    let suffix = preview.map(|p| format!(" Pre{p}")).unwrap_or_default();
    Ok(format!("# Meltype-FLASH v{normalized}{suffix}\n"))
}

fn compose_body(
    tag: &str,
    sha: &str,
    benchmark: Option<&str>,
    media_sha: &str,
    changes: &str,
    release_notes: &str,
) -> Result<(String, String), String> {
    let (version, preview) = parse_tag(tag)?;
    let title = format!(
        "Meltype-FLASH v{version}{}",
        preview
            .as_ref()
            .map(|p| format!(" Pre{p}"))
            .unwrap_or_default()
    );
    let description = if preview.is_some() {
        "共通Rustコアを使う開発プレビューです。"
    } else {
        "共通Rustコアを使う正式版です。"
    };
    let mut rows: Vec<String> = vec![
        format!("# {title}"),
        String::new(),
        format!("{description}ビルド成功と各OSの実機確認は別です。"),
        String::new(),
        "## 変更内容".to_string(),
        String::new(),
    ];
    // 同じ版の説明があれば、利用者向けの変更点をコミット一覧より先に載せる。
    let notes = normalize_markdown(release_notes);
    let heading = notes_heading(tag)?;
    if let Some(section) = notes.strip_prefix(&heading) {
        let section = section.split("\n---\n").next().unwrap_or("");
        rows.extend(
            section
                .lines()
                .filter(|line| line.starts_with("- "))
                .map(str::to_string),
        );
        rows.push(String::new());
        rows.push("### ソースの変更".to_string());
        rows.push(String::new());
    }
    // コミット件名は命令として実行せず、コード表記のテキストとして載せる。
    rows.extend(changes.lines().filter(|line| !line.is_empty()).map(|line| {
        format!(
            "- `{}`",
            line.replace('`', "'")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        )
    }));
    rows.extend(
        [
            "",
            "## ビルドと確認範囲",
            "",
            "同じコミットの全OS配布ビルドが成功した後に、この下書きを作成しています。",
            "",
            "|OS|配布ビルド|実機でのIME入力|",
            "|---|---|---|",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    for os_name in ["Windows", "macOS", "Linux", "Android", "ChromeOS", "iOS"] {
        rows.push(format!("|{os_name}|成功|未実施|"));
    }
    rows.extend(
        [
            "",
            "Windows・macOSはCI専用試験、Linuxは隔離IBus、Androidはエミュレーター、ChromeOSは実WASM・模擬IME API、iOSはiOS Simulatorで検証しています。通常アプリ・物理端末でのIME入力確認とは別です。",
            "",
            "## 配布と導入",
            "",
            "|OS|配布ファイル|使い方|",
            "|---|---|---|",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    let platforms: Vec<(&str, Vec<&str>, &str)> = vec![
        (
            "Windows x64",
            vec![PACKAGES[0], PACKAGES[11]],
            "rust/WINDOWS-PACKAGE.md",
        ),
        (
            "Linux x64",
            vec![PACKAGES[1], PACKAGES[9], PACKAGES[10]],
            "linux/README.md",
        ),
        (
            "macOS Apple Silicon / Intel",
            vec![PACKAGES[2], PACKAGES[3]],
            "mac/README.md",
        ),
        ("Android", vec![PACKAGES[4]], "android/README.md"),
        (
            "ChromeOS",
            vec![PACKAGES[5], PACKAGES[16]],
            "chromeos/README.md",
        ),
        (
            "iOS",
            vec![PACKAGES[6], PACKAGES[7], PACKAGES[8]],
            "ios/README.md",
        ),
        (
            "Linux x64 任意導入 shunti",
            vec![PACKAGES[12]],
            "linux/README.md",
        ),
        (
            "Windows x64 任意導入 shunti",
            vec![PACKAGES[13]],
            "rust/WINDOWS-PACKAGE.md",
        ),
        (
            "macOS 任意導入 shunti",
            vec![PACKAGES[14], PACKAGES[15]],
            "rust/AI-MODELS.md",
        ),
    ];
    for (os_name, files, guide) in platforms {
        let links = files
            .iter()
            .map(|name| {
                format!("[{name}](https://github.com/{REPO}/releases/download/{tag}/{name})")
            })
            .collect::<Vec<_>>()
            .join("<br>");
        rows.push(format!(
            "|{os_name}|{links}|[導入手順](https://github.com/{REPO}/blob/{sha}/{guide})|"
        ));
    }
    rows.extend(
        [
            "",
            "iOSのIPAは未署名です。実機へ入れるには自分のApple IDでの署名が必要です。Simulator ZIPとソースZIPは開発用です。",
            "Androidはdebug署名、macOSはアドホック署名です。ChromeOSは通常のデスクトップChrome用IMEではありません。",
            "LinuxのdebはUbuntu 24.04以降向け、rpmはglibc 2.39以降のRPM系環境向けです。apt・dnfでの導入手順はLinuxの案内を参照してください。",
            "各配布ファイルのSHA256は添付のSHA256SUMS.txtで確認できます。",
            "",
            "## ベンチマーク",
            "",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    match benchmark {
        None => {
            rows.push("今回は依頼者の指定によりベンチマークを実施していません。".to_string());
            rows.push(String::new());
        }
        Some(benchmark) => {
            // 見出しを1段下げる (Python版 re.sub(r"(?m)^(#+) ", r"\1# ") 相当)。
            let shifted = benchmark
                .lines()
                .map(|line| {
                    let hashes = line.bytes().take_while(|b| *b == b'#').count();
                    if hashes > 0 && line[hashes..].starts_with(' ') {
                        format!("#{}", line)
                    } else {
                        line.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            rows.push(shifted);
            rows.push(
                "GitHub共有Linuxランナー上の共通Coreの測定です。全OSの入力遅延や常駐IME全体の性能を示すものではありません。"
                    .to_string(),
            );
            rows.push(String::new());
            rows.push("### 箱ひげ図".to_string());
            rows.push(String::new());
            for (heading, names) in [
                ("Rust前版・現在版（2者比較）", rust_images()),
                (
                    "C#・Rust前版・現在版（3者比較）",
                    COMBINED_IMAGES.iter().map(|n| n.to_string()).collect(),
                ),
            ] {
                rows.push(format!("#### {heading}"));
                rows.push(String::new());
                for name in names {
                    let base =
                        format!("https://raw.githubusercontent.com/{REPO}/{media_sha}/{tag}/");
                    rows.push(format!("![{name}]({base}{name})"));
                    rows.push(String::new());
                    rows.push(format!(
                        "[拡大表示（SVG）]({base}{})",
                        name.replace(".png", ".svg")
                    ));
                    rows.push(String::new());
                }
            }
            rows.push(
                "測定レポート・画像・生データのダウンロード用アセットは添付していません。"
                    .to_string(),
            );
            rows.push(String::new());
        }
    }
    let body = collapse_benchmark(&normalize_markdown(&rows.join("\n")))?;
    // Python版 re.search(r"\]\((?!https://)[^)]+\)", body) 相当。
    let mut rest = body.as_str();
    while let Some(position) = rest.find("](") {
        let after = &rest[position + 2..];
        if !after.starts_with("https://") {
            if let Some(close) = after.find(')') {
                if close > 0 {
                    return Err("本文にローカルファイルへのリンクがあります".to_string());
                }
            }
        }
        rest = after;
    }
    Ok((title, body))
}

fn count_tags(html: &str, tag: &str) -> usize {
    let needle = format!("<{tag}");
    html.match_indices(&needle)
        .filter(|(index, _)| {
            html[index + needle.len()..]
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        })
        .count()
}

fn validate_rendered(gh: &GhFn, body: &str, expected_images: usize) -> Result<(), String> {
    let args = vec!["api".to_string(), "markdown".to_string()];
    let html = gh(
        &args,
        Some(&json!({"text": body, "mode": "gfm", "context": REPO})),
    )?;
    let minimum_tables = if expected_images > 0 { 3 } else { 2 };
    if count_tags(&html, "table") < minimum_tables || count_tags(&html, "img") != expected_images {
        return Err("GitHubで表または箱ひげ図を描画できません".to_string());
    }
    Ok(())
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let bytes = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn publish_images(gh: &GhFn, tag: &str, charts: &Path) -> Result<String, String> {
    // CIからGitデータAPIで画像専用ブランチへ保存する。
    // コミットSHAのURLを本文へ埋め込み、過去リリースの画像を変更しない。
    let refs = api(
        gh,
        &format!("git/matching-refs/heads/{MEDIA_BRANCH}"),
        None,
        None,
    )?;
    let parent = refs
        .as_array()
        .and_then(|refs| {
            refs.iter()
                .find(|r| r["ref"].as_str() == Some(&format!("refs/heads/{MEDIA_BRANCH}")))
        })
        .and_then(|r| r["object"]["sha"].as_str().map(str::to_string));
    let mut payload = json!({"tree": []});
    if let Some(parent) = &parent {
        let commit = api(gh, &format!("git/commits/{parent}"), None, None)?;
        payload["base_tree"] = commit["tree"]["sha"].clone();
    }
    for name in images().iter().chain(zoom_images().iter()) {
        let data = fs::read(charts.join(name)).map_err(|e| e.to_string())?;
        let blob = api(
            gh,
            "git/blobs",
            Some(&json!({"content": base64_encode(&data), "encoding": "base64"})),
            None,
        )?;
        payload["tree"].as_array_mut().unwrap().push(json!({
            "path": format!("{tag}/{name}"),
            "mode": "100644",
            "type": "blob",
            "sha": blob["sha"],
        }));
    }
    let tree = api(gh, "git/trees", Some(&payload), None)?;
    let commit = api(
        gh,
        "git/commits",
        Some(&json!({
            "message": format!("docs: {tag}の本文用箱ひげ図"),
            "tree": tree["sha"],
            "parents": parent.as_ref().map(|p| vec![p.clone()]).unwrap_or_default(),
        })),
        None,
    )?;
    let commit_sha = commit["sha"]
        .as_str()
        .ok_or("画像コミットSHAがありません")?
        .to_string();
    if parent.is_some() {
        api(
            gh,
            &format!("git/refs/heads/{MEDIA_BRANCH}"),
            Some(&json!({"sha": commit_sha, "force": false})),
            Some("PATCH"),
        )?;
    } else {
        api(
            gh,
            "git/refs",
            Some(&json!({"ref": format!("refs/heads/{MEDIA_BRANCH}"), "sha": commit_sha})),
            None,
        )?;
    }
    Ok(commit_sha)
}

struct Args {
    tag: String,
    sha: String,
    assets: PathBuf,
    benchmark: Option<PathBuf>,
    skip_benchmark: bool,
    output: PathBuf,
    publish: bool,
    update_existing: bool,
}

struct Deps<'a> {
    gh: &'a GhFn<'a>,
    git: &'a GitFn<'a>,
    cargo_toml: String,
    release_notes: String,
}

fn execute(args: &Args, deps: &Deps) -> Result<Option<String>, String> {
    if args.update_existing && (!args.publish || args.skip_benchmark) {
        return Err("--update-existing には --publish と --benchmark が必要です".to_string());
    }
    let (_, preview) = parse_tag(&args.tag)?;
    let prerelease = preview.is_some();
    if args.sha.len() != 40
        || !args
            .sha
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("完全なコミットSHAが必要です".to_string());
    }
    if args.publish {
        let head = (deps.git)(&["rev-parse".to_string(), "HEAD".to_string()])?
            .trim()
            .to_string();
        let version = if args.update_existing {
            source_version(deps.git, &args.sha)?
        } else {
            workspace_version(&deps.cargo_toml)?
        };
        let tag_version = args.tag.strip_prefix("flash-v").unwrap_or(&args.tag);
        let core = tag_version.split('-').next().unwrap_or("");
        let normalized = format!(
            "{}{}",
            core.split('.')
                .map(|part| part.parse::<u64>().unwrap_or(0).to_string())
                .collect::<Vec<_>>()
                .join("."),
            tag_version[core.len()..].replace("-preview.", "-pre.")
        );
        if (!args.update_existing && head != args.sha) || normalized != version {
            return Err("タグ・ソースの版・実行元コミットが一致しません".to_string());
        }
    }
    validate_assets(&args.assets)?;
    let (benchmark, baseline) = if args.skip_benchmark {
        let baseline = (deps.git)(&[
            "describe".to_string(),
            "--tags".to_string(),
            "--match".to_string(),
            "flash-v*".to_string(),
            "--abbrev=0".to_string(),
            format!("{}^", args.sha),
        ])?;
        (None, baseline.trim().to_string())
    } else {
        let benchmark_dir = args.benchmark.as_deref().ok_or("--benchmark が必要です")?;
        let (report, benchmark) = validate_benchmark(benchmark_dir, &args.sha)?;
        (
            Some(benchmark),
            report["old_commit"].as_str().unwrap_or("").to_string(),
        )
    };
    let changes = (deps.git)(&[
        "log".to_string(),
        "--format=%s".to_string(),
        format!("{baseline}..{}", args.sha),
    ])?;
    let (mut title, mut body) = compose_body(
        &args.tag,
        &args.sha,
        benchmark.as_deref(),
        &args.sha,
        &changes,
        &deps.release_notes,
    )?;
    let expected_images = if args.skip_benchmark {
        0
    } else {
        images().len()
    };
    validate_rendered(deps.gh, &body, expected_images)?;
    let mut existing: Option<Value> = None;
    let mut original_assets: Option<BTreeMap<String, Option<String>>> = None;
    if args.publish {
        existing = find_release(deps.gh, &args.tag)?;
        if args.update_existing {
            original_assets = Some(validate_existing_release(
                deps.gh,
                existing.as_ref(),
                &args.tag,
                &args.sha,
                prerelease,
            )?);
        } else if existing.is_some() {
            return Err("同じタグのリリースが既にあります。上書きしません".to_string());
        }
        if !args.skip_benchmark {
            let charts = args.benchmark.as_deref().unwrap().join("charts");
            let media_sha = publish_images(deps.gh, &args.tag, &charts)?;
            let composed = compose_body(
                &args.tag,
                &args.sha,
                benchmark.as_deref(),
                &media_sha,
                &changes,
                &deps.release_notes,
            )?;
            title = composed.0;
            body = composed.1;
            validate_rendered(deps.gh, &body, expected_images)?;
        }
    }
    fs::write(&args.output, &body).map_err(|e| e.to_string())?;
    // アプリだけでなくライセンスのハッシュも最終一覧へ含める。
    let mut names: Vec<&str> = PACKAGES.iter().chain(&DOCUMENTS[..2]).copied().collect();
    names.sort();
    let mut hashes = String::new();
    for name in names {
        let data = fs::read(args.assets.join(name)).map_err(|e| e.to_string())?;
        hashes.push_str(&format!("{}  {name}\n", sha256_hex(&data)));
    }
    fs::write(args.assets.join("SHA256SUMS.txt"), hashes).map_err(|e| e.to_string())?;
    if args.publish {
        if args.update_existing {
            let release = update_existing_release(
                deps.gh,
                existing.as_ref().unwrap(),
                &title,
                &body,
                original_assets.as_ref().unwrap(),
            )?;
            return Ok(release["html_url"].as_str().map(str::to_string));
        }
        let mut create_args: Vec<String> = vec![
            "release".to_string(),
            "create".to_string(),
            args.tag.clone(),
        ];
        create_args.extend(
            PACKAGES
                .iter()
                .chain(DOCUMENTS)
                .map(|name| args.assets.join(name).to_string_lossy().to_string()),
        );
        create_args.extend([
            "--repo".to_string(),
            REPO.to_string(),
            "--target".to_string(),
            args.sha.clone(),
            "--title".to_string(),
            title,
            "--notes-file".to_string(),
            args.output.to_string_lossy().to_string(),
            format!("--prerelease={prerelease}"),
            "--draft".to_string(),
        ]);
        (deps.gh)(&create_args, None)?;
        let release = find_release(deps.gh, &args.tag)?.ok_or("作成した下書きを取得できません")?;
        if release["draft"].as_bool() != Some(true)
            || release["prerelease"].as_bool() != Some(prerelease)
        {
            return Err(
                "GitHub上の下書き・プレリリース設定が期待した内容と一致しません".to_string(),
            );
        }
        let uploaded = asset_digests(&release);
        let mut expected: BTreeMap<String, Option<String>> = BTreeMap::new();
        for name in PACKAGES.iter().chain(DOCUMENTS) {
            let data = fs::read(args.assets.join(name)).map_err(|e| e.to_string())?;
            expected.insert(
                name.to_string(),
                Some(format!("sha256:{}", sha256_hex(&data))),
            );
        }
        if uploaded != expected
            || normalize_markdown(release["body"].as_str().unwrap_or("")) != body
        {
            return Err("GitHub上の添付または本文が期待した内容と一致しません".to_string());
        }
        return Ok(release["html_url"].as_str().map(str::to_string));
    }
    Ok(None)
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut tag = None;
    let mut sha = None;
    let mut assets = None;
    let mut benchmark = None;
    let mut skip_benchmark = false;
    let mut output = None;
    let mut publish = false;
    let mut update_existing = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |name: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{name} には値が必要です"))
        };
        match arg.as_str() {
            "--tag" => tag = Some(value("--tag")?),
            "--sha" => sha = Some(value("--sha")?),
            "--assets" => assets = Some(PathBuf::from(value("--assets")?)),
            "--benchmark" => benchmark = Some(PathBuf::from(value("--benchmark")?)),
            "--skip-benchmark" => skip_benchmark = true,
            "--output" => output = Some(PathBuf::from(value("--output")?)),
            "--publish" => publish = true,
            "--update-existing" => update_existing = true,
            "--help" | "-h" => {
                return Err("使い方: publish-rust-release --tag <タグ> --sha <SHA> --assets <配布物> (--benchmark <測定> | --skip-benchmark) --output <本文> [--publish] [--update-existing]".to_string())
            }
            other => return Err(format!("不明な引数です: {other}")),
        }
    }
    if benchmark.is_some() == skip_benchmark {
        return Err("--benchmark と --skip-benchmark のどちらか一方が必要です".to_string());
    }
    Ok(Args {
        tag: tag.ok_or("--tag が必要です")?,
        sha: sha.ok_or("--sha が必要です")?,
        assets: assets.ok_or("--assets が必要です")?,
        benchmark,
        skip_benchmark,
        output: output.ok_or("--output が必要です")?,
        publish,
        update_existing,
    })
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&raw) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    // Python版と同じく Cargo.toml はカレントディレクトリ、RELEASE-NOTES はリポジトリ内を見る。
    let cargo_toml = fs::read_to_string("Cargo.toml").unwrap_or_default();
    let release_notes =
        fs::read_to_string(repo_root().join("rust/RELEASE-NOTES.md")).unwrap_or_default();
    let deps = Deps {
        gh: &real_gh,
        git: &real_git,
        cargo_toml,
        release_notes,
    };
    match execute(&args, &deps) {
        Ok(Some(url)) => {
            println!("{url}");
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            if error.starts_with("--update-existing") || error == "完全なコミットSHAが必要です"
            {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn write_assets(directory: &Path) {
        for name in PACKAGES.iter().chain(&DOCUMENTS[..2]) {
            fs::write(directory.join(name), b"fixture").unwrap();
        }
        let sums: String = PACKAGES
            .iter()
            .map(|name| format!("{}  {name}\n", sha256_hex(b"fixture")))
            .collect();
        fs::write(directory.join("SHA256SUMS.txt"), sums).unwrap();
    }

    #[test]
    fn draft_without_tag_is_found_on_later_pages() {
        let draft = json!({"id": 42, "tag_name": "flash-v0.1.0-preview.5", "draft": true});
        let pages = json!([[{"tag_name": "flash-v0.1.0-preview.50", "draft": false}], [draft]]);
        let calls = RefCell::new(Vec::new());
        let gh = |args: &[String], _payload: Option<&Value>| {
            calls.borrow_mut().push(args.to_vec());
            Ok(pages.to_string())
        };
        assert_eq!(
            find_release(&gh, "flash-v0.1.0-preview.5").unwrap(),
            Some(draft)
        );
        assert_eq!(
            calls.borrow()[0],
            vec![
                "api".to_string(),
                format!("repos/{REPO}/releases?per_page=100"),
                "--paginate".to_string(),
                "--slurp".to_string(),
            ]
        );
    }

    #[test]
    fn published_release_is_also_detected_to_prevent_overwrite() {
        let release = json!({"id": 43, "tag_name": "flash-v0.1.0-preview.4", "draft": false});
        let pages = json!([[release]]);
        let gh = |_: &[String], _: Option<&Value>| Ok(pages.to_string());
        assert_eq!(
            find_release(&gh, "flash-v0.1.0-preview.4").unwrap(),
            Some(release)
        );
    }

    fn existing_release() -> Value {
        json!({
            "id": 26, "tag_name": "flash-v1.1.26", "draft": false, "prerelease": false,
            "assets": PACKAGES.iter().chain(DOCUMENTS)
                .map(|name| json!({"name": name, "digest": "sha256:abc"})).collect::<Vec<_>>(),
        })
    }

    #[test]
    fn existing_release_update_requires_same_source_and_preserves_assets() {
        let release = existing_release();
        let sha = "a".repeat(40);
        let gh = |_: &[String], _: Option<&Value>| {
            Ok(json!({"object": {"sha": "a".repeat(40)}}).to_string())
        };
        let original =
            validate_existing_release(&gh, Some(&release), "flash-v1.1.26", &sha, false).unwrap();
        assert_eq!(
            original.keys().map(String::as_str).collect::<HashSet<_>>(),
            PACKAGES
                .iter()
                .chain(DOCUMENTS)
                .copied()
                .collect::<HashSet<_>>()
        );
        let calls = RefCell::new(Vec::new());
        let updated = json!({
            "html_url": "https://example.invalid/release",
            "body": "Benchmark results",
            "assets": release["assets"],
        });
        let gh = |args: &[String], payload: Option<&Value>| {
            calls.borrow_mut().push((args.to_vec(), payload.cloned()));
            Ok(updated.to_string())
        };
        let result =
            update_existing_release(&gh, &release, "v1.1.26", "Benchmark results", &original)
                .unwrap();
        assert_eq!(result["html_url"], "https://example.invalid/release");
        let calls = calls.borrow();
        assert_eq!(
            calls[0].0,
            vec![
                "api".to_string(),
                format!("repos/{REPO}/releases/26"),
                "--method".to_string(),
                "PATCH".to_string(),
            ]
        );
        assert_eq!(
            calls[0].1,
            Some(json!({"name": "v1.1.26", "body": "Benchmark results"}))
        );
    }

    #[test]
    fn existing_release_version_is_read_from_tagged_commit() {
        let calls = RefCell::new(Vec::new());
        let git = |args: &[String]| {
            calls.borrow_mut().push(args.to_vec());
            Ok("[workspace.package]\nversion=\"1.1.26\"\n".to_string())
        };
        assert_eq!(source_version(&git, &"a".repeat(40)).unwrap(), "1.1.26");
        assert_eq!(
            calls.borrow()[0],
            vec!["show".to_string(), format!("{}:Cargo.toml", "a".repeat(40))]
        );
    }

    #[test]
    fn existing_release_update_rejects_source_or_asset_mismatch() {
        let mut release = existing_release();
        let sha = "a".repeat(40);
        let gh = |_: &[String], _: Option<&Value>| {
            Ok(json!({"object": {"sha": "b".repeat(40)}}).to_string())
        };
        let error = validate_existing_release(&gh, Some(&release), "flash-v1.1.26", &sha, false)
            .unwrap_err();
        assert!(error.contains("ソースSHA"), "{error}");
        release["assets"].as_array_mut().unwrap().pop();
        let gh = |_: &[String], _: Option<&Value>| {
            Ok(json!({"object": {"sha": "a".repeat(40)}}).to_string())
        };
        let error = validate_existing_release(&gh, Some(&release), "flash-v1.1.26", &sha, false)
            .unwrap_err();
        assert!(error.contains("配布ファイル一式"), "{error}");
    }

    #[test]
    fn missing_release_is_distinct_from_an_api_error() {
        let gh = |_: &[String], _: Option<&Value>| Ok(json!([[]]).to_string());
        assert_eq!(find_release(&gh, "flash-v0.1.0-preview.5").unwrap(), None);
        let gh = |_: &[String], _: Option<&Value>| Err("API unavailable".to_string());
        assert_eq!(
            find_release(&gh, "flash-v0.1.0-preview.5").unwrap_err(),
            "API unavailable"
        );
    }

    #[test]
    fn only_all_platforms_licenses_and_sums_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        write_assets(dir.path());
        validate_assets(dir.path()).unwrap();
        for extra in [
            "speed-1.png",
            "BUILD-PROVENANCE.json",
            "README-iOS.md",
            "RELEASE-NOTES.md",
            "benchmark.zip",
            "Meltype-flash-Windows.zip",
        ] {
            fs::write(dir.path().join(extra), b"extra").unwrap();
            assert!(validate_assets(dir.path()).is_err(), "{extra}");
            fs::remove_file(dir.path().join(extra)).unwrap();
        }
        fs::remove_file(dir.path().join(PACKAGES[6])).unwrap();
        assert!(validate_assets(dir.path()).is_err());
    }

    #[test]
    fn tampered_package_fails_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        write_assets(dir.path());
        fs::write(dir.path().join(PACKAGES[0]), b"changed").unwrap();
        assert!(validate_assets(dir.path()).unwrap_err().contains("SHA256"));
    }

    #[test]
    fn windows_newlines_do_not_split_table_rows() {
        let text = "# Title\r\r\n\r\n|OS|File|\r\r\n|---|---|\r\r\n|Windows|app.zip|\r\r\n";
        let fixed = normalize_markdown(text);
        assert!(
            fixed.contains("|OS|File|\n|---|---|\n|Windows|app.zip|"),
            "{fixed}"
        );
        assert!(!fixed.contains('\r'));
    }

    #[test]
    fn body_has_all_os_and_inline_images_without_benchmark_download_links() {
        let benchmark = "# 測定\n\n## 全入力の中央値\n\n|入力|値|\n|---|---|\n|sample|1|\n";
        let (title, body) = compose_body(
            "flash-v0.1.0-preview.4",
            &"a".repeat(40),
            Some(benchmark),
            &"b".repeat(40),
            "fix: table\nfix: `quoted` <tag>",
            "",
        )
        .unwrap();
        assert_eq!(title, "Meltype-FLASH v0.1.0 Pre4");
        for os_name in ["Windows", "Linux", "macOS", "Android", "ChromeOS", "iOS"] {
            assert!(
                body.contains(&format!("|{os_name}|成功|未実施|")),
                "{os_name}"
            );
        }
        for scope in [
            "CI専用試験",
            "隔離IBus",
            "エミュレーター",
            "実WASM・模擬IME API",
            "iOS Simulator",
        ] {
            assert!(body.contains(scope), "{scope}");
        }
        assert!(body.contains("通常アプリ・物理端末でのIME入力確認とは別です"));
        assert_eq!(body.matches(".png)").count(), 10);
        assert_eq!(body.matches(".svg)").count(), 10);
        assert!(body.contains(&format!("/{}/flash-v0.1.0-preview.4/", "b".repeat(40))));
        assert!(!body.contains("releases/download/flash-v0.1.0-preview.4/cpu.png"));
        assert!(!body.contains("[全測定"));
        assert!(body.contains("&lt;tag&gt;"));
    }

    #[test]
    fn changes_are_visible_and_only_benchmark_is_collapsed() {
        let (_, body) = compose_body(
            "flash-v1.0.0",
            &"a".repeat(40),
            Some("測定結果"),
            &"b".repeat(40),
            "fix: release",
            "",
        )
        .unwrap();
        let changes = body
            .split("## 変更内容\n")
            .nth(1)
            .unwrap()
            .split("## ビルドと確認範囲\n")
            .next()
            .unwrap();
        let benchmark = body.split("## ベンチマーク\n").nth(1).unwrap();
        assert!(changes.contains("- `fix: release`"));
        assert!(!changes.contains("<details>"));
        assert!(!body.contains("詳細な変更内容"));
        assert!(benchmark.contains("<details>\n<summary>▶ ベンチマーク</summary>"));
        assert_eq!(body.matches("<details>").count(), 1);
    }

    #[test]
    fn stable_body_uses_release_title_and_retains_signing_limits() {
        let (title, body) = compose_body(
            "flash-v1.0.0",
            &"a".repeat(40),
            Some("測定結果"),
            &"b".repeat(40),
            "fix: release",
            "",
        )
        .unwrap();
        assert_eq!(title, "Meltype-FLASH v1.0.0");
        assert!(body.contains("共通Rustコアを使う正式版です"));
        assert!(!body.contains("開発プレビュー"));
        assert!(body.contains("iOSのIPAは未署名です"));
        assert!(body.contains("Androidはdebug署名、macOSはアドホック署名です"));
        for os_name in ["Windows", "macOS", "Linux", "Android", "ChromeOS", "iOS"] {
            assert!(
                body.contains(&format!("|{os_name}|成功|未実施|")),
                "{os_name}"
            );
        }
        assert_eq!(body.matches(".png)").count(), 10);
        assert_eq!(body.matches(".svg)").count(), 10);
        assert!(body.contains(&format!("/{}/flash-v1.0.0/", "b".repeat(40))));
    }

    #[test]
    fn only_flash_stable_and_preview_tags_are_accepted() {
        assert_eq!(
            parse_tag("flash-v1.0.0").unwrap(),
            ("1.0.0".to_string(), None)
        );
        assert_eq!(
            parse_tag("flash-v0.1.0-preview.7").unwrap(),
            ("0.1.0".to_string(), Some("7".to_string()))
        );
        for tag in [
            "v1.0.0",
            "rust-v1.0.0",
            "flash-v1.0.0-pre.1",
            "flash-v1.0.0-preview",
            "flash-v1.0.0-preview.1-extra",
        ] {
            assert!(parse_tag(tag).is_err(), "{tag}");
        }
    }

    #[test]
    fn zero_padded_tag_uses_the_unpadded_release_notes_heading() {
        assert_eq!(
            notes_heading("flash-v0001.0001.0019").unwrap(),
            "# Meltype-FLASH v1.1.19\n"
        );
        assert_eq!(
            notes_heading("flash-v1.0.0").unwrap(),
            "# Meltype-FLASH v1.0.0\n"
        );
        assert_eq!(
            notes_heading("flash-v0000.0001.0000-preview.4").unwrap(),
            "# Meltype-FLASH v0.1.0 Pre4\n"
        );
    }

    fn write_benchmark(directory: &Path, sha: &str) {
        fs::create_dir_all(directory.join("charts")).unwrap();
        let report = json!({
            "comparison_kind": "rust-versions",
            "new_commit": sha,
            "old_commit": "b".repeat(40),
            "binaries_unchanged": true,
            "sources_unchanged": true,
            "accepted_performance_baseline": true,
            "results": [{"case": "sample"}],
            "process_resources": [{}],
            "versions": ["csharp", "old", "new"],
            "fixed_text_accuracy": {"non_regression_gate": {"passed": true}, "cases": []},
        });
        let report_text = report.to_string();
        fs::write(directory.join("report.json"), &report_text).unwrap();
        fs::write(
            directory.join("accuracy.json"),
            report["fixed_text_accuracy"].to_string(),
        )
        .unwrap();
        fs::write(
            directory.join("charts/summary.json"),
            json!({"full_report_sha256": sha256_hex(report_text.as_bytes())}).to_string(),
        )
        .unwrap();
        fs::write(
            directory.join("charts/README.md"),
            "## 固定文の精度\n\n## 全入力の中央値\n\n## CPU・RAMのプロセス中央値\n\n## 表示範囲外の測定値\n\n|項目|値|\n|---|---|\n|sample|999|\n\n## 全画像\n\n[raw](data.csv)",
        )
        .unwrap();
        for name in images() {
            fs::write(
                directory.join("charts").join(name),
                b"\x89PNG\r\n\x1a\nfixture",
            )
            .unwrap();
        }
        for name in zoom_images() {
            fs::write(
                directory.join("charts").join(name),
                "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            )
            .unwrap();
        }
    }

    /// Python版 publish_fixture 相当。gh/git をモックし、測定検証は実フィクスチャで行う。
    fn publish_fixture(
        root: &Path,
        tag: &str,
        version: &str,
        release_override: Option<Value>,
        skip_benchmark: bool,
    ) -> Result<(Vec<Vec<String>>, usize), String> {
        let assets = root.join("assets");
        fs::create_dir_all(&assets).unwrap();
        write_assets(&assets);
        let benchmark_dir = root.join("benchmark");
        if !skip_benchmark {
            write_benchmark(&benchmark_dir, &"a".repeat(40));
        }
        let output = root.join("body.md");
        let lookups = RefCell::new(0usize);
        let create_calls = RefCell::new(Vec::new());
        let assets_for_gh = assets.clone();
        let output_for_gh = output.clone();
        let tag_owned = tag.to_string();
        let gh = |args: &[String], payload: Option<&Value>| -> Result<String, String> {
            if args.get(1).map(String::as_str) == Some("markdown") {
                let text = payload.unwrap()["text"].as_str().unwrap_or("");
                return Ok(if text.contains("ベンチマークを実施していません") {
                    "<table></table>".repeat(2)
                } else {
                    format!(
                        "{}{}",
                        "<table role=\"table\"></table>".repeat(3),
                        "<img src=\"a\">".repeat(10)
                    )
                });
            }
            if args.first().map(String::as_str) == Some("release") {
                create_calls.borrow_mut().push(args.to_vec());
                return Ok(String::new());
            }
            let path = args.get(1).cloned().unwrap_or_default();
            if path.contains("/releases?per_page=100") {
                let mut count = lookups.borrow_mut();
                *count += 1;
                if *count == 1 {
                    return Ok(json!([[]]).to_string());
                }
                let mut release = json!({
                    "tag_name": tag_owned,
                    "draft": true,
                    "prerelease": tag_owned.contains("-preview."),
                    "html_url": "https://example.invalid/release",
                    "body": fs::read_to_string(&output_for_gh).unwrap_or_default(),
                    "assets": PACKAGES.iter().chain(DOCUMENTS).map(|name| json!({
                        "name": name,
                        "digest": format!("sha256:{}", sha256_hex(&fs::read(assets_for_gh.join(name)).unwrap())),
                    })).collect::<Vec<_>>(),
                });
                if let Some(overrides) = &release_override {
                    for (key, value) in overrides.as_object().unwrap() {
                        release[key] = value.clone();
                    }
                }
                return Ok(json!([[release]]).to_string());
            }
            // 画像ブランチ系API: 親なしで media commit を返す。
            if path.contains("matching-refs") {
                return Ok(json!([]).to_string());
            }
            Ok(json!({"sha": "b".repeat(40)}).to_string())
        };
        let git = |args: &[String]| -> Result<String, String> {
            Ok(match args.first().map(String::as_str) {
                Some("rev-parse") => format!("{}\n", "a".repeat(40)),
                Some("describe") => "flash-v1.0.4\n".to_string(),
                Some("log") => "fix: release\n".to_string(),
                _ => String::new(),
            })
        };
        let args = Args {
            tag: tag.to_string(),
            sha: "a".repeat(40),
            assets,
            benchmark: if skip_benchmark {
                None
            } else {
                Some(benchmark_dir)
            },
            skip_benchmark,
            output: output.clone(),
            publish: true,
            update_existing: false,
        };
        let deps = Deps {
            gh: &gh,
            git: &git,
            cargo_toml: format!("[workspace.package]\nversion = \"{version}\"\n"),
            release_notes: String::new(),
        };
        let result = execute(&args, &deps)?;
        assert_eq!(result.as_deref(), Some("https://example.invalid/release"));
        if skip_benchmark {
            let body = fs::read_to_string(&output).unwrap();
            assert!(body.contains("ベンチマークを実施していません"));
            assert!(!body.contains("raw.githubusercontent.com"));
        }
        Ok((create_calls.into_inner(), lookups.into_inner()))
    }

    #[test]
    fn explicit_skip_publishes_all_assets_without_measurements_or_images() {
        let dir = tempfile::tempdir().unwrap();
        let (calls, lookups) =
            publish_fixture(dir.path(), "flash-v1.0.5", "1.0.5", None, true).unwrap();
        assert_eq!(lookups, 2);
        assert_eq!(calls.len(), 1);
        assert!(calls[0].iter().any(|arg| arg == "--draft"));
        for name in PACKAGES {
            assert!(calls[0].iter().any(|arg| arg.ends_with(name)), "{name}");
        }
    }

    #[test]
    fn skipped_benchmark_rendering_requires_both_tables_and_no_images() {
        let gh = |_: &[String], _: Option<&Value>| Ok("<table></table>".repeat(2));
        validate_rendered(&gh, "body", 0).unwrap();
        for html in [
            "<table></table>".to_string(),
            format!("{}<img src=\"stale\">", "<table></table>".repeat(2)),
        ] {
            let gh = |_: &[String], _: Option<&Value>| Ok(html.clone());
            assert!(validate_rendered(&gh, "body", 0).is_err());
        }
    }

    #[test]
    fn publish_keeps_stable_and_preview_releases_as_drafts() {
        for (tag, version, flag) in [
            ("flash-v1.0.0", "1.0.0", "--prerelease=false"),
            ("flash-v0.1.0-preview.7", "0.1.0-pre.7", "--prerelease=true"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (calls, lookups) = publish_fixture(dir.path(), tag, version, None, false).unwrap();
            assert_eq!(lookups, 2, "{tag}");
            assert_eq!(calls.len(), 1, "{tag}");
            assert_eq!(
                &calls[0][..3],
                &["release".to_string(), "create".to_string(), tag.to_string()]
            );
            assert!(calls[0].iter().any(|arg| arg == flag), "{tag}");
            assert!(calls[0].iter().any(|arg| arg == "--draft"), "{tag}");
        }
    }

    #[test]
    fn publish_rejects_wrong_release_settings_after_upload() {
        for overrides in [json!({"draft": false}), json!({"prerelease": true})] {
            let dir = tempfile::tempdir().unwrap();
            let error =
                publish_fixture(dir.path(), "flash-v1.0.0", "1.0.0", Some(overrides), false)
                    .unwrap_err();
            assert!(error.contains("下書き・プレリリース設定"), "{error}");
        }
    }

    #[test]
    fn github_rendering_requires_tables_and_ten_images() {
        let html = format!(
            "{}{}",
            "<table role=\"table\"></table>".repeat(3),
            "<img src=\"a\">".repeat(10)
        );
        let gh = |_: &[String], _: Option<&Value>| Ok(html.clone());
        validate_rendered(&gh, "body", images().len()).unwrap();
        for html in [
            "<p>broken table</p>".to_string(),
            "<table>".repeat(3),
            format!(
                "{}{}",
                "<table role=\"table\"></table>".repeat(3),
                "<img src=\"a\">".repeat(5)
            ),
        ] {
            let gh = |_: &[String], _: Option<&Value>| Ok(html.clone());
            assert!(validate_rendered(&gh, "body", images().len()).is_err());
        }
    }

    #[test]
    fn benchmark_must_match_source_report_and_charts() {
        let dir = tempfile::tempdir().unwrap();
        write_benchmark(dir.path(), &"a".repeat(40));
        let (_, body) = validate_benchmark(dir.path(), &"a".repeat(40)).unwrap();
        assert!(!body.contains("data.csv"));
        assert!(body.contains("表示範囲外の測定値"));
        assert!(body.contains("|sample|999|"));
        assert!(validate_benchmark(dir.path(), &"c".repeat(40)).is_err());
        fs::write(
            dir.path().join("charts/summary.json"),
            "{\"full_report_sha256\":\"stale\"}",
        )
        .unwrap();
        assert!(validate_benchmark(dir.path(), &"a".repeat(40))
            .unwrap_err()
            .contains("一致"));
    }

    #[test]
    fn media_commit_uses_only_image_branch_and_preserves_parent() {
        let calls = RefCell::new(Vec::new());
        let gh = |args: &[String], payload: Option<&Value>| -> Result<String, String> {
            let path = args.get(1).cloned().unwrap_or_default();
            let method = if args.iter().any(|a| a == "PATCH") {
                Some("PATCH")
            } else {
                None
            };
            calls
                .borrow_mut()
                .push((path.clone(), payload.cloned(), method));
            if path.contains("matching-refs") {
                return Ok(
                    json!([{"ref": "refs/heads/release-media", "object": {"sha": "parent"}}])
                        .to_string(),
                );
            }
            if path.ends_with("git/commits/parent") {
                return Ok(json!({"tree": {"sha": "old-tree"}}).to_string());
            }
            Ok(json!({"sha": "media-commit"}).to_string())
        };
        let dir = tempfile::tempdir().unwrap();
        for name in images().iter().chain(zoom_images().iter()) {
            fs::write(dir.path().join(name), b"png").unwrap();
        }
        assert_eq!(
            publish_images(&gh, "flash-v0.1.0-preview.4", dir.path()).unwrap(),
            "media-commit"
        );
        let calls = calls.borrow();
        let tree = calls
            .iter()
            .find(|(path, _, _)| path.ends_with("git/trees"))
            .and_then(|(_, payload, _)| payload.clone())
            .unwrap();
        assert_eq!(tree["base_tree"], "old-tree");
        let names: HashSet<String> = tree["tree"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                entry["path"]
                    .as_str()
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(
            names,
            images()
                .iter()
                .chain(zoom_images().iter())
                .cloned()
                .collect::<HashSet<_>>()
        );
        let (path, payload, method) = calls.last().unwrap();
        assert!(path.ends_with("git/refs/heads/release-media"), "{path}");
        assert_eq!(*method, Some("PATCH"));
        assert_eq!(payload.as_ref().unwrap()["force"], false);
    }
}

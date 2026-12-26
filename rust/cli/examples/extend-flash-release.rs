// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 既存プラットフォームのバイナリを置き換えずに、Flashプレリリースを拡張する手動用ツール。
//!
//! 使い方:
//!   cargo run -p meltype-cli --example extend-flash-release -- verify <ファイル> <SHA256SUMS.txt>
//!   cargo run -p meltype-cli --example extend-flash-release -- publish <タグ> <配布物ディレクトリ>

use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const REPO: &str = "appipinopi/Meltype-Flash";

fn sha256_hex(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// SHA256SUMS.txtに書かれた値とファイルのSHA256が合うか確かめる。
fn verify(path: &Path, checksums: &Path) -> Result<(), String> {
    let text = fs::read_to_string(checksums).map_err(|error| error.to_string())?;
    // Python版のutf-8-sigと同じく、先頭のBOMは読み飛ばす。
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut expected: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        // 「<ハッシュ>  <ファイル名>」の形。ファイル名に空白があってもそのまま使う。
        let line = line.trim_start();
        let split = line
            .find(char::is_whitespace)
            .ok_or_else(|| format!("Invalid SHA256SUMS line: {line}"))?;
        let (hash, rest) = line.split_at(split);
        expected.insert(rest.trim_start(), hash);
    }
    if sha256_hex(path)?
        != expected
            .get(file_name(path).as_str())
            .copied()
            .unwrap_or("")
    {
        return Err(format!("SHA256 mismatch: {}", path.display()));
    }
    Ok(())
}

/// 外部コマンドの実行口。テストでは偽物に差し替えて、ghやgitを呼ばずに確かめる。
trait Runner {
    /// コマンドを実行し、失敗したらエラーにする（出力はそのまま表示する）。
    fn run(&self, args: &[&str]) -> Result<(), String>;
    /// コマンドを実行して標準出力を受け取る。失敗したらエラーにする。
    fn output(&self, args: &[&str]) -> Result<Vec<u8>, String>;
}

struct RealRunner;

impl Runner for RealRunner {
    fn run(&self, args: &[&str]) -> Result<(), String> {
        let status = Command::new(args[0])
            .args(&args[1..])
            .status()
            .map_err(|error| error.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("Command failed: {}", args.join(" ")))
        }
    }

    fn output(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let output = Command::new(args[0])
            .args(&args[1..])
            .stderr(Stdio::inherit())
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(format!("Command failed: {}", args.join(" ")))
        }
    }
}

fn parse_preview_tag(tag: &str) -> Option<(&str, &str)> {
    // flash-v<数字.数字.数字>-preview.<数字> の形だけを受け付ける。
    let rest = tag.strip_prefix("flash-v")?;
    let (version, preview) = rest.split_once("-preview.")?;
    let parts: Vec<&str> = version.split('.').collect();
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if parts.len() == 3 && parts.iter().all(|part| digits(part)) && digits(preview) {
        Some((version, preview))
    } else {
        None
    }
}

fn json_truthy(value: Option<&serde_json::Value>) -> bool {
    match value {
        Some(serde_json::Value::Bool(flag)) => *flag,
        Some(serde_json::Value::Null) | None => false,
        Some(serde_json::Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(serde_json::Value::String(text)) => !text.is_empty(),
        Some(serde_json::Value::Array(items)) => !items.is_empty(),
        Some(serde_json::Value::Object(map)) => !map.is_empty(),
    }
}

fn release_json(runner: &dyn Runner, tag: &str) -> Result<serde_json::Value, String> {
    let output = runner.output(&["gh", "api", &format!("repos/{REPO}/releases/tags/{tag}")])?;
    serde_json::from_slice(&output).map_err(|error| error.to_string())
}

fn publish(tag: &str, directory: &Path, runner: &dyn Runner) -> Result<(), String> {
    let (version, preview) = parse_preview_tag(tag).ok_or("Invalid Flash tag")?;
    let version = format!("{version}-pre.{preview}");
    let mut assets: Vec<PathBuf> = fs::read_dir(directory)
        .map_err(|error| error.to_string())?
        .map(|entry| entry.map(|entry| entry.path()).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    assets.sort_by_key(|path| path.to_string_lossy().into_owned());
    let mut expected: BTreeSet<String> = [
        "Meltype-flash-Windows.zip".to_string(),
        "Meltype-flash-Windows-portable.zip".to_string(),
        format!("Meltype-flash-{version}-setup.exe"),
        "Meltype-flash-Linux-x64.zip".to_string(),
        "Meltype-flash-Linux-arm64.zip".to_string(),
        format!("meltype-flash_{version}_amd64.deb"),
        format!("meltype-flash_{version}_arm64.deb"),
        "Meltype-flash-iOS-Simulator-arm64.zip".to_string(),
        "Meltype-flash-iOS-source.zip".to_string(),
        "Meltype-flash-iOS-unsigned.ipa".to_string(),
        "README-iOS.md".to_string(),
    ]
    .into_iter()
    .collect();
    let names: BTreeSet<String> = assets.iter().map(|path| file_name(path)).collect();
    let usable = assets.iter().all(|path| {
        fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.len() > 0)
            .unwrap_or(false)
    });
    if names != expected || !usable {
        return Err("Missing, extra, or empty distribution assets".to_string());
    }
    // 生成物の検証には残すが、同一Windows ZIPと単独の説明書は添付しない。
    let excluded: BTreeSet<&str> = ["Meltype-flash-Windows.zip", "README-iOS.md"]
        .into_iter()
        .collect();
    assets.retain(|path| !excluded.contains(file_name(path).as_str()));
    expected.retain(|name| !excluded.contains(name.as_str()));

    let release = release_json(runner, tag)?;
    if !json_truthy(release.get("prerelease")) {
        return Err("Expected an existing prerelease".to_string());
    }
    let existing: BTreeSet<&str> = release["assets"]
        .as_array()
        .map(|assets| {
            assets
                .iter()
                .filter_map(|asset| asset["name"].as_str())
                .collect()
        })
        .unwrap_or_default();
    if existing.iter().any(|name| expected.contains(*name)) {
        return Err("Distribution assets already exist; refusing to overwrite".to_string());
    }

    let temporary = tempfile::tempdir().map_err(|error| error.to_string())?;
    runner.run(&[
        "gh",
        "release",
        "download",
        tag,
        "--repo",
        REPO,
        "--pattern",
        "SHA256SUMS.txt",
        "--dir",
        &temporary.path().to_string_lossy(),
    ])?;
    let checksums = temporary.path().join("SHA256SUMS.txt");
    let old = fs::read_to_string(&checksums).map_err(|error| error.to_string())?;
    let mut extra = String::new();
    for path in &assets {
        extra.push_str(&format!("{}  {}\n", sha256_hex(path)?, file_name(path)));
    }
    fs::write(&checksums, format!("{}\n{extra}", old.trim_end()))
        .map_err(|error| error.to_string())?;

    let asset_args: Vec<String> = assets
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let mut upload: Vec<&str> = vec!["gh", "release", "upload", tag, "--repo", REPO];
    upload.extend(asset_args.iter().map(String::as_str));
    runner.run(&upload)?;

    // GitHubはアセット名の一部の文字（~など）を書き換える。
    // SHA256SUMSを公開する前に、実際に上がった名前とdigestを確かめる。
    let uploaded = release_json(runner, tag)?;
    let digests: HashMap<&str, &str> = uploaded["assets"]
        .as_array()
        .map(|assets| {
            assets
                .iter()
                .filter_map(|asset| Some((asset["name"].as_str()?, asset["digest"].as_str()?)))
                .collect()
        })
        .unwrap_or_default();
    for path in &assets {
        let name = file_name(path);
        if digests.get(name.as_str()).copied() != Some(&format!("sha256:{}", sha256_hex(path)?)) {
            return Err(format!("Uploaded asset name or digest mismatch: {name}"));
        }
    }
    runner.run(&[
        "gh",
        "release",
        "upload",
        tag,
        "--repo",
        REPO,
        &checksums.to_string_lossy(),
        "--clobber",
    ])?;

    let sha = runner.output(&["git", "rev-parse", "HEAD"])?;
    let sha = String::from_utf8_lossy(&sha).trim().to_string();
    let body = release["body"].as_str().unwrap_or_default();
    let mut notes = format!("{body}\n\n## 追加の配布形式\n\n");
    notes.push_str(
        "WindowsセットアップEXE・ポータブルZIP、Linux x64/ARM64 ZIP・debを追加しました。\n",
    );
    notes.push_str("デスクトップのエンジンは同じリリースタグから作成しています。debはUbuntu 24.04以降向けです。\n");
    notes.push_str("iOSは初期プレビューです。unsigned.ipaはWindowsのAltStore Classicなどで自分のApple IDを使って署名して入れるための実機用IPAです。直接インストールはできず、キーボード拡張を残して署名する必要があります。Simulator ZIPはApple Silicon Mac用、source ZIPはXcode向けです。\n");
    notes.push_str(&format!(
        "追加パッケージとiOSのソース: {REPO}@{sha}。[iOSの導入手順](https://github.com/{REPO}/blob/{sha}/ios/README.md)を参照してください。\n"
    ));
    let note_file = temporary.path().join("notes.md");
    // Windowsで既存のCRLFを再変換するとCRが重複し、Markdown表が崩れる。
    fs::write(&note_file, notes.replace('\r', "")).map_err(|error| error.to_string())?;
    runner.run(&[
        "gh",
        "release",
        "edit",
        tag,
        "--repo",
        REPO,
        "--notes-file",
        &note_file.to_string_lossy(),
    ])
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("verify") if args.len() >= 3 => verify(Path::new(&args[1]), Path::new(&args[2])),
        Some("publish") if args.len() >= 3 => publish(&args[1], Path::new(&args[2]), &RealRunner),
        _ => {
            eprintln!("Expected verify or publish");
            std::process::exit(1);
        }
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn checksums_reject_corruption() {
        let directory = tempfile::tempdir().unwrap();
        let asset = directory.path().join("example.zip");
        fs::write(&asset, b"actual").unwrap();
        let sums = directory.path().join("SHA256SUMS.txt");
        fs::write(
            &sums,
            format!("{:x}  example.zip\n", Sha256::digest(b"actual")),
        )
        .unwrap();
        verify(&asset, &sums).unwrap();
        fs::write(&asset, b"changed").unwrap();
        let error = verify(&asset, &sums).unwrap_err();
        assert!(error.contains("SHA256"), "{error}");
    }

    #[test]
    fn checksums_accept_bom_and_names_with_spaces() {
        let directory = tempfile::tempdir().unwrap();
        let asset = directory.path().join("my file.zip");
        fs::write(&asset, b"actual").unwrap();
        let sums = directory.path().join("SHA256SUMS.txt");
        fs::write(
            &sums,
            format!("\u{feff}{:x}  my file.zip\n", Sha256::digest(b"actual")),
        )
        .unwrap();
        verify(&asset, &sums).unwrap();
    }

    /// ghとgitの代わり。呼び出しを記録し、決まった応答を返す。
    #[derive(Default)]
    struct FakeRunner {
        calls: RefCell<Vec<Vec<String>>>,
        uploaded: RefCell<Vec<PathBuf>>,
        checksums: RefCell<Option<String>>,
        notes: RefCell<Option<String>>,
        prerelease: bool,
        existing: Vec<String>,
        wrong_digest: bool,
    }

    impl FakeRunner {
        fn record(&self, args: &[&str]) {
            self.calls
                .borrow_mut()
                .push(args.iter().map(|arg| arg.to_string()).collect());
        }
    }

    impl Runner for FakeRunner {
        fn run(&self, args: &[&str]) -> Result<(), String> {
            self.record(args);
            match &args[..3] {
                ["gh", "release", "download"] => {
                    let dir = Path::new(args[args.len() - 1]);
                    fs::write(
                        dir.join("SHA256SUMS.txt"),
                        format!("{:x}  existing.zip\n", Sha256::digest(b"old")),
                    )
                    .unwrap();
                }
                ["gh", "release", "upload"] if args.contains(&"--clobber") => {
                    let path = Path::new(args[args.len() - 2]);
                    *self.checksums.borrow_mut() = Some(fs::read_to_string(path).unwrap());
                }
                ["gh", "release", "upload"] => {
                    *self.uploaded.borrow_mut() = args[6..].iter().map(PathBuf::from).collect();
                }
                ["gh", "release", "edit"] => {
                    let path = Path::new(args[args.len() - 1]);
                    *self.notes.borrow_mut() = Some(fs::read_to_string(path).unwrap());
                }
                other => panic!("unexpected command: {other:?}"),
            }
            Ok(())
        }

        fn output(&self, args: &[&str]) -> Result<Vec<u8>, String> {
            self.record(args);
            if args[0] == "git" {
                return Ok(b"deadbeef\n".to_vec());
            }
            assert_eq!(&args[..2], ["gh", "api"]);
            if self.uploaded.borrow().is_empty() {
                let assets: Vec<_> = self
                    .existing
                    .iter()
                    .map(|name| serde_json::json!({"name": name}))
                    .collect();
                Ok(serde_json::json!({
                    "prerelease": self.prerelease,
                    "assets": assets,
                    "body": "既存の説明\r\n| 表 |\r\n",
                })
                .to_string()
                .into_bytes())
            } else {
                let assets: Vec<_> = self
                    .uploaded
                    .borrow()
                    .iter()
                    .map(|path| {
                        let digest = if self.wrong_digest {
                            "sha256:0000".to_string()
                        } else {
                            format!("sha256:{}", sha256_hex(path).unwrap())
                        };
                        serde_json::json!({"name": file_name(path), "digest": digest})
                    })
                    .collect();
                Ok(
                    serde_json::json!({"prerelease": true, "assets": assets, "body": ""})
                        .to_string()
                        .into_bytes(),
                )
            }
        }
    }

    fn distribution_dir(version: &str) -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        for name in [
            "Meltype-flash-Windows.zip".to_string(),
            "Meltype-flash-Windows-portable.zip".to_string(),
            format!("Meltype-flash-{version}-setup.exe"),
            "Meltype-flash-Linux-x64.zip".to_string(),
            "Meltype-flash-Linux-arm64.zip".to_string(),
            format!("meltype-flash_{version}_amd64.deb"),
            format!("meltype-flash_{version}_arm64.deb"),
            "Meltype-flash-iOS-Simulator-arm64.zip".to_string(),
            "Meltype-flash-iOS-source.zip".to_string(),
            "Meltype-flash-iOS-unsigned.ipa".to_string(),
            "README-iOS.md".to_string(),
        ] {
            fs::write(directory.path().join(&name), name.as_bytes()).unwrap();
        }
        directory
    }

    #[test]
    fn partial_release_is_never_uploaded() {
        let directory = tempfile::tempdir().unwrap();
        let runner = FakeRunner {
            prerelease: true,
            ..Default::default()
        };
        let error = publish("flash-v0.1.0-preview.2", directory.path(), &runner).unwrap_err();
        assert!(error.contains("distribution"), "{error}");
        assert!(runner.calls.borrow().is_empty());
    }

    #[test]
    fn invalid_tag_is_rejected_before_any_command() {
        let directory = distribution_dir("0.1.0-pre.2");
        let runner = FakeRunner {
            prerelease: true,
            ..Default::default()
        };
        for tag in ["flash-v0.1.0", "v0.1.0-preview.2", "flash-v0.1-preview.2"] {
            assert_eq!(
                publish(tag, directory.path(), &runner).unwrap_err(),
                "Invalid Flash tag"
            );
        }
        assert!(runner.calls.borrow().is_empty());
    }

    #[test]
    fn publish_uploads_expected_assets_and_appends_notes() {
        let directory = distribution_dir("0.1.0-pre.2");
        let runner = FakeRunner {
            prerelease: true,
            existing: vec!["existing.zip".to_string(), "SHA256SUMS.txt".to_string()],
            ..Default::default()
        };
        publish("flash-v0.1.0-preview.2", directory.path(), &runner).unwrap();

        // 除外2件（同一Windows ZIPと単独の説明書）は上がらない。
        let uploaded: Vec<String> = runner
            .uploaded
            .borrow()
            .iter()
            .map(|path| file_name(path))
            .collect();
        assert_eq!(uploaded.len(), 9);
        assert!(!uploaded.contains(&"Meltype-flash-Windows.zip".to_string()));
        assert!(!uploaded.contains(&"README-iOS.md".to_string()));
        assert!(uploaded.contains(&"Meltype-flash-0.1.0-pre.2-setup.exe".to_string()));

        // SHA256SUMSには既存行の後ろへ、上がった分だけが足される。
        let checksums = runner.checksums.borrow().clone().unwrap();
        let lines: Vec<&str> = checksums.lines().collect();
        assert_eq!(lines.len(), 10);
        assert!(lines[0].ends_with("  existing.zip"));
        assert!(lines[1..]
            .iter()
            .all(|line| !line.contains("Meltype-flash-Windows.zip")
                && !line.contains("README-iOS.md")));

        // 説明は既存本文の後ろへ足され、CRは残らない。
        let notes = runner.notes.borrow().clone().unwrap();
        assert!(!notes.contains('\r'));
        assert!(notes.starts_with("既存の説明\n| 表 |\n\n\n## 追加の配布形式\n\n"));
        assert!(notes.contains(&format!("{REPO}@deadbeef")));
    }

    #[test]
    fn publish_refuses_non_prerelease_and_existing_assets() {
        let directory = distribution_dir("0.1.0-pre.2");
        let runner = FakeRunner::default();
        let error = publish("flash-v0.1.0-preview.2", directory.path(), &runner).unwrap_err();
        assert!(error.contains("prerelease"), "{error}");

        let runner = FakeRunner {
            prerelease: true,
            existing: vec!["Meltype-flash-Linux-x64.zip".to_string()],
            ..Default::default()
        };
        let error = publish("flash-v0.1.0-preview.2", directory.path(), &runner).unwrap_err();
        assert!(error.contains("refusing to overwrite"), "{error}");
        assert!(runner
            .calls
            .borrow()
            .iter()
            .all(|call| call[1] != "release"));
    }

    #[test]
    fn publish_stops_before_sums_when_digest_differs() {
        let directory = distribution_dir("0.1.0-pre.2");
        let runner = FakeRunner {
            prerelease: true,
            wrong_digest: true,
            ..Default::default()
        };
        let error = publish("flash-v0.1.0-preview.2", directory.path(), &runner).unwrap_err();
        assert!(error.contains("digest mismatch"), "{error}");
        assert!(runner.checksums.borrow().is_none());
        assert!(runner.notes.borrow().is_none());
    }
}

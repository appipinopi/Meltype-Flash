// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 公開済みの検証済みdebから、署名付きAPT更新リポジトリーを作る。
//!
//! 使い方: cargo run --locked -p meltype-cli --example publish-linux-apt -- <タグ> <出力>

use flate2::Compression;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// ゼロ埋めのタグ (flash-v0001.0001.0020) を deb の版 (1.1.20) に直す。
fn tag_version(tag: &str) -> String {
    tag.strip_prefix("flash-v")
        .unwrap_or(tag)
        .split('.')
        .map(|part| {
            part.parse::<u64>()
                .map(|n| n.to_string())
                .unwrap_or_else(|_| part.to_string())
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn is_final_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix("flash-v") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn run_output(command: &mut Command) -> Result<Vec<u8>, String> {
    let output = command.output().map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "{:?} が失敗しました: {}",
            command.get_program(),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn run_checked(command: &mut Command) -> Result<(), String> {
    let status = command.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{:?} が失敗しました ({status})",
            command.get_program()
        ))
    }
}

fn build(tag: &str, output: &Path) -> Result<(), String> {
    if !is_final_tag(tag) {
        return Err("正式版タグが必要です".to_string());
    }
    let release_text = run_output(Command::new("gh").args([
        "api",
        &format!("repos/appipinopi/Meltype-Flash/releases/tags/{tag}"),
    ]))?;
    let release: serde_json::Value =
        serde_json::from_slice(&release_text).map_err(|e| e.to_string())?;
    if release["draft"].as_bool() == Some(true) || release["prerelease"].as_bool() == Some(true) {
        return Err("公開済み正式版だけを登録します".to_string());
    }
    let asset = release["assets"]
        .as_array()
        .and_then(|assets| {
            assets
                .iter()
                .find(|a| a["name"] == "Meltype-flash-Linux-x64.deb")
        })
        .ok_or("Meltype-flash-Linux-x64.deb がありません")?;
    let asset_id = asset["id"].as_u64().ok_or("資産IDがありません")?;
    let output = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(output)
    };
    let pool = output.join("apt/pool");
    fs::create_dir_all(&pool).map_err(|e| e.to_string())?;
    let package = pool.join("meltype-flash.deb");
    {
        let file = fs::File::create(&package).map_err(|e| e.to_string())?;
        let status = Command::new("gh")
            .args([
                "api",
                &format!("repos/appipinopi/Meltype-Flash/releases/assets/{asset_id}"),
                "-H",
                "Accept: application/octet-stream",
            ])
            .stdout(Stdio::from(file))
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("gh が失敗しました ({status})"));
        }
    }
    let actual = format!(
        "sha256:{:x}",
        Sha256::digest(fs::read(&package).map_err(|e| e.to_string())?)
    );
    if Some(actual.as_str()) != asset["digest"].as_str() {
        return Err("debのSHA-256が一致しません".to_string());
    }
    let version = String::from_utf8_lossy(&run_output(
        Command::new("dpkg-deb")
            .arg("-f")
            .arg(&package)
            .arg("Version"),
    )?)
    .trim()
    .to_string();
    if version != tag_version(tag) {
        return Err("debと公開タグの版が一致しません".to_string());
    }
    let apt = output.join("apt");
    let binary = apt.join("dists/stable/main/binary-amd64");
    fs::create_dir_all(&binary).map_err(|e| e.to_string())?;
    let packages = run_output(
        Command::new("apt-ftparchive")
            .args(["packages", "pool"])
            .current_dir(&apt),
    )?;
    fs::write(binary.join("Packages"), &packages).map_err(|e| e.to_string())?;
    // Python版 gzip.compress(packages, mtime=0) と同じく時刻0・圧縮レベル9で圧縮する。
    let mut encoder = flate2::GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), Compression::default());
    encoder.write_all(&packages).map_err(|e| e.to_string())?;
    let compressed = encoder.finish().map_err(|e| e.to_string())?;
    fs::write(binary.join("Packages.gz"), compressed).map_err(|e| e.to_string())?;
    let release_file = apt.join("dists/stable/Release");
    let release_bytes = run_output(
        Command::new("apt-ftparchive")
            .args([
                "-o",
                "APT::FTPArchive::Release::Origin=Meltype-FLASH",
                "-o",
                "APT::FTPArchive::Release::Label=Meltype-FLASH",
                "-o",
                "APT::FTPArchive::Release::Suite=stable",
                "-o",
                "APT::FTPArchive::Release::Codename=stable",
                "-o",
                "APT::FTPArchive::Release::Architectures=amd64",
                "-o",
                "APT::FTPArchive::Release::Components=main",
                "release",
                "dists/stable",
            ])
            .current_dir(&apt),
    )?;
    fs::write(&release_file, release_bytes).map_err(|e| e.to_string())?;
    for (filename, mode) in [
        ("InRelease", "--clearsign"),
        ("Release.gpg", "--detach-sign"),
    ] {
        run_checked(Command::new("gpg").args([
            "--batch",
            "--yes",
            "--armor",
            mode,
            "--output",
            &release_file.with_file_name(filename).to_string_lossy(),
            &release_file.to_string_lossy(),
        ]))?;
    }
    fs::copy(
        repo_root().join("rust/meltype-flash-archive-key.asc"),
        apt.join("meltype-flash-archive-key.asc"),
    )
    .map_err(|e| e.to_string())?;
    fs::write(output.join(".nojekyll"), "").map_err(|e| e.to_string())?;
    fs::write(
        output.join("index.html"),
        "<!doctype html><meta charset=\"utf-8\"><title>Meltype-FLASH APT</title><p>Meltype-FLASH Ubuntu向け署名付き更新リポジトリーです。導入方法はGitHubのLinux案内を参照してください。</p>",
    )
    .map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("使い方: publish-linux-apt <タグ> <出力ディレクトリ>");
        return ExitCode::FAILURE;
    }
    match build(&args[0], Path::new(&args[1])) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_padded_tag_matches_the_deb_version() {
        // タグはゼロ埋め (flash-v0001.0001.0020)、deb の版は 1.1.20
        assert_eq!(tag_version("flash-v0001.0001.0020"), "1.1.20");
        assert_eq!(tag_version("flash-v1.1.20"), "1.1.20");
        assert_eq!(tag_version("flash-v0001.0001.0019"), "1.1.19");
    }

    #[test]
    fn only_final_release_tags_are_published() {
        assert_eq!(
            build("flash-v0001.0001.0020-preview.1", Path::new("unused")).unwrap_err(),
            "正式版タグが必要です"
        );
        assert_eq!(
            build("v1.1.20", Path::new("unused")).unwrap_err(),
            "正式版タグが必要です"
        );
    }
}

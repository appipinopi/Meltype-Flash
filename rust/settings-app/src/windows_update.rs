// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 公開済み Rust Windows ZIP の確認・取得・検査・管理更新。
//!
//! 以前は Update-Windows.ps1 が担っていた処理で、設定アプリ自身が
//! `meltype-flash.exe --update-windows <Check|Stage|Apply> [--run-id <32 hex>] [--what-if]`
//! で実行する。取得元はこのフォークの公開リリースだけで、任意 URL は扱わない。
#![cfg_attr(not(windows), allow(dead_code))]

use crate::windows_manage::{
    is_child, is_reparse_point, print_line, random_hex32, read_install_state, run_manage,
    set_log_file, sha256_file, test_package, ManageAction, ManageArgs, ManageOs, UpdateAction,
    UpdateArgs,
};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const REPOSITORY: &str = "appipinopi/Meltype-Flash";
const LIMIT: u64 = 268_435_456;
const RELEASES_URL: &str =
    "https://api.github.com/repos/appipinopi/Meltype-Flash/releases?per_page=20";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Chosen {
    release_id: serde_json::Value,
    tag: String,
    asset_name: String,
    size: u64,
    sha256: String,
    uri: String,
}

/// 旧 Select-Release。一覧の先頭ではなく、条件を満たす中で一番新しい版を選ぶ。
fn select_release(releases: &serde_json::Value) -> Option<Chosen> {
    let mut best: Option<Chosen> = None;
    let mut best_version: Option<(u64, u64, u64)> = None;
    for release in releases.as_array()? {
        if release["draft"] == serde_json::Value::Bool(true)
            || release["prerelease"] == serde_json::Value::Bool(true)
        {
            continue;
        }
        let Some(tag) = release["tag_name"].as_str() else {
            continue;
        };
        let Some(version) = parse_tag(tag) else {
            continue;
        };
        if best_version.is_some_and(|best| version <= best) {
            continue;
        }
        let Some(assets) = release["assets"].as_array() else {
            continue;
        };
        for asset in assets {
            let Some(name) = asset["name"].as_str() else {
                continue;
            };
            if !asset_name_matches(name) {
                continue;
            }
            let Some(size) = asset["size"].as_u64() else {
                continue;
            };
            if size == 0 || size > LIMIT {
                continue;
            }
            let Some(digest) = asset["digest"].as_str() else {
                continue;
            };
            let Some(sha256) = digest.strip_prefix("sha256:") else {
                continue;
            };
            if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let expected = format!(
                "https://github.com/{REPOSITORY}/releases/download/{}/{}",
                escape_data_string(tag),
                escape_data_string(name)
            );
            if asset["browser_download_url"].as_str() != Some(expected.as_str()) {
                continue;
            }
            best_version = Some(version);
            best = Some(Chosen {
                release_id: release["id"].clone(),
                tag: tag.to_owned(),
                asset_name: name.to_owned(),
                size,
                sha256: sha256.to_ascii_lowercase(),
                uri: expected,
            });
            break;
        }
    }
    best
}

fn parse_tag(tag: &str) -> Option<(u64, u64, u64)> {
    let mut parts = tag.strip_prefix("flash-v")?.split('.');
    let version = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if parts.next().is_some() {
        return None;
    }
    Some(version)
}

/// `(?i)^Meltype[-_.]flash[-_.]Windows[-_.a-z0-9]*\.zip$` と同じ判定。
fn asset_name_matches(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("meltype") else {
        return false;
    };
    let Some(rest) = strip_separator(rest) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix("flash") else {
        return false;
    };
    let Some(rest) = strip_separator(rest) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix("windows") else {
        return false;
    };
    let Some(middle) = rest.strip_suffix(".zip") else {
        return false;
    };
    middle
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
}

fn strip_separator(text: &str) -> Option<&str> {
    text.strip_prefix(['-', '_', '.'])
}

/// Uri.EscapeDataString と同じく、非予約文字以外を %XX にする。
fn escape_data_string(text: &str) -> String {
    let mut escaped = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            escaped.push(byte as char);
        } else {
            escaped.push_str(&format!("%{byte:02X}"));
        }
    }
    escaped
}

// ---- 通信境界。テストでは偽物に差し替えてネットワークを使わない ----

trait UpdateTransport {
    fn releases(&self) -> Result<serde_json::Value, String>;
    fn download(&self, uri: &str, destination: &Path, expected_size: u64) -> Result<(), String>;
}

struct RealTransport;

#[cfg(windows)]
impl UpdateTransport for RealTransport {
    fn releases(&self) -> Result<serde_json::Value, String> {
        let mut body = Vec::new();
        http::get(
            RELEASES_URL,
            &["api.github.com"],
            Some("application/vnd.github+json"),
            None,
            8 * 1024 * 1024,
            20,
            &mut body,
        )?;
        serde_json::from_slice(&body)
            .map_err(|error| format!("Release list is not valid JSON: {error}"))
    }
    fn download(&self, uri: &str, destination: &Path, expected_size: u64) -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
        let total = http::get(
            uri,
            &[
                "github.com",
                "release-assets.githubusercontent.com",
                "objects.githubusercontent.com",
            ],
            None,
            Some(expected_size),
            LIMIT,
            120,
            &mut file,
        )?;
        if total != expected_size {
            return Err("Incomplete update download".into());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
impl UpdateTransport for RealTransport {
    fn releases(&self) -> Result<serde_json::Value, String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn download(&self, _uri: &str, _destination: &Path, _expected_size: u64) -> Result<(), String> {
        Err("Windowsでのみ実行できます".into())
    }
}

/// 旧 Read-UpdateFailure。昇格側のログ末尾を失敗理由に添える。
fn read_update_failure(path: &Path) -> String {
    if path.is_file() && !is_reparse_point(path) {
        if let Ok(text) = std::fs::read_to_string(path) {
            let lines: Vec<&str> = text.lines().collect();
            let tail = lines[lines.len().saturating_sub(40)..].join("\n");
            let detail = if tail.chars().count() > 4000 {
                tail.chars().skip(tail.chars().count() - 4000).collect()
            } else {
                tail
            };
            return format!("Detailed log: {}\n{detail}", path.display());
        }
    }
    format!(
        "No detailed log was created. Expected log: {}",
        path.display()
    )
}

pub(crate) fn run_update(
    args: &UpdateArgs,
    os: &dyn ManageOs,
    exe_dir: &Path,
) -> Result<(), String> {
    run_update_with(args, os, exe_dir, &RealTransport)
}

fn run_update_with(
    args: &UpdateArgs,
    os: &dyn ManageOs,
    exe_dir: &Path,
    transport: &dyn UpdateTransport,
) -> Result<(), String> {
    let mut run_id = args.run_id.clone();
    // Apply の前段。WhatIf では導入確認も昇格もログ作成もしない。
    if args.action == UpdateAction::Apply && !args.what_if {
        if run_id.is_empty() {
            run_id = random_hex32();
        }
        let installed_root = os.installed_root()?;
        if !installed_root.join("installed.json").is_file() {
            return Err("No managed Rust IME installation. Use meltype-flash.exe \
                 --manage-windows Install first; portable use supports Stage only."
                .into());
        }
        if !os.is_administrator() {
            let code = os.elevate_update(&run_id)?;
            if code != 0 {
                let detail = read_update_failure(
                    &installed_root
                        .join("update-logs")
                        .join(format!("{run_id}.log")),
                );
                return Err(format!("Elevated updater failed: {code}\n{detail}"));
            }
            let state = read_install_state(&installed_root.join("installed.json"))?
                .ok_or("Invalid updated tray path")?;
            let package = state["package"]
                .as_str()
                .ok_or("Invalid updated tray path")?;
            let new_exe = Path::new(package).join("meltype-flash.exe");
            if !is_child(&installed_root.join("versions"), &new_exe) || !new_exe.is_file() {
                return Err("Invalid updated tray path".into());
            }
            os.start_tray(&new_exe)?;
            print_line(&format!(
                "Updated tray started. Installation logs: {}",
                installed_root.join("update-logs").display()
            ));
            return Ok(());
        }
        let log_root = installed_root.join("update-logs");
        for path in [&installed_root, &log_root] {
            if std::fs::symlink_metadata(path).is_ok() && is_reparse_point(path) {
                return Err("Reparse point in update log path".into());
            }
        }
        std::fs::create_dir_all(&log_root)
            .map_err(|error| format!("{}: {error}", log_root.display()))?;
        set_log_file(&log_root.join(format!("{run_id}.log")))?;
    }
    let chosen = select_release(&transport.releases()?).ok_or(
        "No stable Rust Windows ZIP with a GitHub SHA256 digest is published in this fork.",
    )?;
    // 既に同じ版なら取得しない。受領記録は実行ファイルの隣にある。
    let receipt_path = exe_dir.join("update-receipt.json");
    if receipt_path.is_file() {
        let text = std::fs::read_to_string(&receipt_path)
            .map_err(|error| format!("{}: {error}", receipt_path.display()))?;
        let receipt: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|error| format!("{}: {error}", receipt_path.display()))?;
        if receipt["releaseId"] == chosen.release_id
            && receipt["sha256"]
                .as_str()
                .is_some_and(|sha| sha.eq_ignore_ascii_case(&chosen.sha256))
        {
            print_line("This package is already current.");
            return Ok(());
        }
    }
    print_line(&format!(
        "Rust Windows update: {} / {} ({} bytes)",
        chosen.tag, chosen.asset_name, chosen.size
    ));
    if args.action == UpdateAction::Check {
        return Ok(());
    }
    if args.what_if {
        print_line(&format!(
            "What if: Performing the operation \"{} verified Rust Windows update\" on target \"{}\".",
            args.action.name(),
            chosen.uri
        ));
        return Ok(());
    }
    // 取得先は残す。Stage の結果として利用者が中身を確かめられる。
    let stage = tempfile::Builder::new()
        .prefix("Meltype-flash-update-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    let stage_root = stage.path().to_owned();
    std::mem::forget(stage);
    let archive = stage_root.join("update.zip");
    transport.download(&chosen.uri, &archive, chosen.size)?;
    if !sha256_file(&archive)?.eq_ignore_ascii_case(&chosen.sha256) {
        return Err("GitHub release digest mismatch. Update was not applied.".into());
    }
    let package = stage_root.join("package");
    expand_checked(&archive, &package)
        .map_err(|error| format!("Downloaded package verification failed: {error}"))?;
    test_package(&package)
        .map_err(|error| format!("Downloaded package verification failed: {error}"))?;
    print_line(&format!("Package hashes verified: {}", package.display()));
    print_line(&format!("Verified staged update: {}", package.display()));
    if args.action == UpdateAction::Stage {
        return Ok(());
    }
    run_manage(
        &ManageArgs {
            action: ManageAction::Update,
            package: Some(package.clone()),
            replace_existing: false,
            skip_current_user_startup: false,
            what_if: false,
        },
        os,
        exe_dir,
    )
    .map_err(|error| format!("Update failed. Previous version files were retained. {error}"))?;
    // 受領記録は古い配布フォルダーではなく、新しく導入した版へ書く。
    let installed_root = os.installed_root()?;
    let state = read_install_state(&installed_root.join("installed.json"))?
        .ok_or("Updated installation receipt does not match downloaded package")?;
    let stamp = &sha256_file(&package.join("SHA256SUMS.json"))?[..16];
    let expected = installed_root.join("versions").join(stamp);
    let installed_package = state["package"].as_str().unwrap_or_default();
    if !crate::windows_manage::same_path(Path::new(installed_package), &expected) {
        return Err("Updated installation receipt does not match downloaded package".into());
    }
    let receipt = serde_json::json!({
        "releaseId": chosen.release_id,
        "sha256": chosen.sha256,
        "tag": chosen.tag,
    });
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(
        serde_json::to_string_pretty(&receipt)
            .map_err(|error| error.to_string())?
            .as_bytes(),
    );
    std::fs::write(expected.join("update-receipt.json"), bytes)
        .map_err(|error| error.to_string())?;
    print_line("Update installed. Launch the tray from the new version folder.");
    Ok(())
}

// ---- ZIP 展開。旧 Expand-Checked と同じ境界で先に全項目を検査する ----

struct ZipEntry {
    name: String,
    method: u16,
    flags: u16,
    crc: u32,
    compressed_size: u64,
    size: u64,
    external_attributes: u32,
    local_offset: u64,
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    bytes
        .get(offset..offset + 2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .ok_or_else(|| "Update archive is truncated".to_owned())
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    bytes
        .get(offset..offset + 4)
        .map(|quad| u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
        .ok_or_else(|| "Update archive is truncated".to_owned())
}

fn central_directory(file: &mut std::fs::File) -> Result<Vec<ZipEntry>, String> {
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    let tail_size = length.min(65_557);
    file.seek(SeekFrom::Start(length - tail_size))
        .map_err(|error| error.to_string())?;
    let mut tail = vec![0u8; tail_size as usize];
    file.read_exact(&mut tail)
        .map_err(|error| error.to_string())?;
    // 終端レコード (EOCD) を末尾から探す。コメント長が合うものだけ使う。
    let mut eocd = None;
    if tail.len() >= 22 {
        for offset in (0..=tail.len() - 22).rev() {
            if read_u32(&tail, offset)? == 0x0605_4b50
                && offset + 22 + read_u16(&tail, offset + 20)? as usize == tail.len()
            {
                eocd = Some(offset);
                break;
            }
        }
    }
    let eocd = eocd.ok_or("Update archive is not a ZIP file")?;
    let count = read_u16(&tail, eocd + 10)? as usize;
    let directory_size = read_u32(&tail, eocd + 12)? as u64;
    let directory_offset = read_u32(&tail, eocd + 16)? as u64;
    if count > 4096 || directory_size > 64 * 1024 * 1024 {
        return Err("Update archive exceeds extraction bounds".into());
    }
    if directory_offset
        .checked_add(directory_size)
        .is_none_or(|end| end > length)
    {
        return Err("Update archive is truncated".into());
    }
    file.seek(SeekFrom::Start(directory_offset))
        .map_err(|error| error.to_string())?;
    let mut directory = vec![0u8; directory_size as usize];
    file.read_exact(&mut directory)
        .map_err(|error| error.to_string())?;
    let mut entries = Vec::new();
    let mut offset = 0usize;
    for _ in 0..count {
        if read_u32(&directory, offset)? != 0x0201_4b50 {
            return Err("Update archive central directory is invalid".into());
        }
        let flags = read_u16(&directory, offset + 8)?;
        let method = read_u16(&directory, offset + 10)?;
        let crc = read_u32(&directory, offset + 16)?;
        let compressed_size = read_u32(&directory, offset + 20)? as u64;
        let size = read_u32(&directory, offset + 24)? as u64;
        let name_len = read_u16(&directory, offset + 28)? as usize;
        let extra_len = read_u16(&directory, offset + 30)? as usize;
        let comment_len = read_u16(&directory, offset + 32)? as usize;
        let external_attributes = read_u32(&directory, offset + 38)?;
        let local_offset = read_u32(&directory, offset + 42)? as u64;
        // ZIP64 の目印があるものは境界外として扱う。配布 ZIP は通常形式。
        if compressed_size == u64::from(u32::MAX)
            || size == u64::from(u32::MAX)
            || local_offset == u64::from(u32::MAX)
        {
            return Err("Update archive exceeds extraction bounds".into());
        }
        let name_bytes = directory
            .get(offset + 46..offset + 46 + name_len)
            .ok_or("Update archive is truncated")?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| "Unsafe update archive path".to_owned())?
            .to_owned();
        entries.push(ZipEntry {
            name,
            method,
            flags,
            crc,
            compressed_size,
            size,
            external_attributes,
            local_offset,
        });
        offset += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc
}

fn expand_checked(archive: &Path, destination: &Path) -> Result<(), String> {
    let mut file =
        std::fs::File::open(archive).map_err(|error| format!("{}: {error}", archive.display()))?;
    let entries = central_directory(&mut file)?;
    // 先に全項目を検査し、1 つでも危なければ何も展開しない。
    let mut expanded: u64 = 0;
    let mut paths: BTreeSet<String> = BTreeSet::new();
    for entry in &entries {
        expanded = expanded
            .checked_add(entry.size)
            .filter(|total| *total <= 1_073_741_824)
            .ok_or("Update archive exceeds extraction bounds")?;
        if entry.name.contains([':', '\\'])
            || entry.name.starts_with('/')
            || entry.name.split('/').any(|part| part == "..")
        {
            return Err("Unsafe update archive path".into());
        }
        let trimmed = entry.name.trim_end_matches('/');
        if trimmed.is_empty() || !is_child(destination, &destination.join(trimmed)) {
            return Err("Duplicate or escaping update archive path".into());
        }
        let key = destination.join(trimmed).to_string_lossy().to_lowercase();
        if !paths.insert(key) {
            return Err("Duplicate or escaping update archive path".into());
        }
        // Unix のリンクや特殊ファイルは特権側の配布へ入れない。
        let kind = (entry.external_attributes >> 16) & 0xf000;
        if !matches!(kind, 0 | 0x8000 | 0x4000) {
            return Err("Update archive contains special files".into());
        }
        if entry.flags & 1 != 0 {
            return Err("Update archive contains encrypted files".into());
        }
        if !matches!(entry.method, 0 | 8) {
            return Err(format!(
                "Unsupported update archive compression: {}",
                entry.method
            ));
        }
    }
    std::fs::create_dir(destination)
        .map_err(|error| format!("{}: {error}", destination.display()))?;
    for entry in &entries {
        let trimmed = entry.name.trim_end_matches('/');
        let path = destination.join(trimmed);
        if entry.name.ends_with('/') {
            std::fs::create_dir_all(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        // ローカルヘッダーを読み飛ばしてデータ位置を求める。
        file.seek(SeekFrom::Start(entry.local_offset))
            .map_err(|error| error.to_string())?;
        let mut header = [0u8; 30];
        file.read_exact(&mut header)
            .map_err(|error| error.to_string())?;
        if read_u32(&header, 0)? != 0x0403_4b50 {
            return Err("Update archive local header is invalid".into());
        }
        let name_len = read_u16(&header, 26)? as u64;
        let extra_len = read_u16(&header, 28)? as u64;
        file.seek(SeekFrom::Current((name_len + extra_len) as i64))
            .map_err(|error| error.to_string())?;
        let limited = (&mut file).take(entry.compressed_size);
        let mut reader: Box<dyn Read> = if entry.method == 8 {
            Box::new(flate2::read::DeflateDecoder::new(limited))
        } else {
            Box::new(limited)
        };
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let mut crc = u32::MAX;
        let mut written: u64 = 0;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = reader.read(&mut buffer).map_err(|error| {
                format!("Update archive entry is corrupt: {} ({error})", entry.name)
            })?;
            if read == 0 {
                break;
            }
            written += read as u64;
            if written > entry.size {
                return Err(format!("Update archive entry is corrupt: {}", entry.name));
            }
            crc = crc32_update(crc, &buffer[..read]);
            output
                .write_all(&buffer[..read])
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
        if written != entry.size || crc ^ u32::MAX != entry.crc {
            return Err(format!("Update archive entry is corrupt: {}", entry.name));
        }
    }
    Ok(())
}

// ---- WinHTTP。許可したホストだけへ、リダイレクトを自分でたどる ----

#[cfg(windows)]
mod http {
    use std::ffi::c_void;
    use std::io::Write;
    use std::time::{Duration, Instant};

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access: u32,
            proxy: *const u16,
            bypass: *const u16,
            flags: u32,
        ) -> *mut c_void;
        fn WinHttpConnect(
            session: *mut c_void,
            host: *const u16,
            port: u16,
            reserved: u32,
        ) -> *mut c_void;
        fn WinHttpOpenRequest(
            connect: *mut c_void,
            verb: *const u16,
            path: *const u16,
            version: *const u16,
            referer: *const u16,
            accept: *const *const u16,
            flags: u32,
        ) -> *mut c_void;
        fn WinHttpSetTimeouts(
            session: *mut c_void,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
        fn WinHttpSetOption(
            handle: *mut c_void,
            option: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            request: *mut c_void,
            headers: *const u16,
            length: u32,
            data: *const c_void,
            data_length: u32,
            total: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: *mut c_void,
            level: u32,
            name: *const u16,
            buffer: *mut c_void,
            size: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            request: *mut c_void,
            buffer: *mut c_void,
            size: u32,
            read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
    }

    struct Handle(*mut c_void);
    impl Handle {
        fn new(pointer: *mut c_void) -> Result<Self, String> {
            if pointer.is_null() {
                Err(format!(
                    "Update download failed: {}",
                    std::io::Error::last_os_error()
                ))
            } else {
                Ok(Self(pointer))
            }
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// https・許可ホスト・既定ポート・利用者情報なしだけを通す。
    fn parse_url(url: &str, allowed_hosts: &[&str]) -> Result<(String, String), String> {
        let rest = url
            .strip_prefix("https://")
            .ok_or("Untrusted update download host")?;
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        if authority.contains('@') || authority.contains('#') {
            return Err("Untrusted update download host".into());
        }
        let host = match authority.rsplit_once(':') {
            Some((host, "443")) => host,
            Some(_) => return Err("Untrusted update download host".into()),
            None => authority,
        };
        let host = host.to_ascii_lowercase();
        if !allowed_hosts.contains(&host.as_str()) {
            return Err("Untrusted update download host".into());
        }
        if !path.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("Untrusted update download host".into());
        }
        Ok((host, path.to_owned()))
    }

    fn resolve_redirect(current: &str, location: &str) -> String {
        if location.starts_with("https://") || location.starts_with("http://") {
            location.to_owned()
        } else if let Some(rest) = location.strip_prefix("//") {
            format!("https://{rest}")
        } else if location.starts_with('/') {
            // 現在の URL のホスト部分までを残す。
            let authority_end = current[8..]
                .find('/')
                .map(|index| index + 8)
                .unwrap_or(current.len());
            format!("{}{location}", &current[..authority_end])
        } else {
            let directory = current.rfind('/').map(|index| index + 1).unwrap_or(0);
            format!("{}{location}", &current[..directory])
        }
    }

    fn query_header(request: *mut c_void, level: u32) -> Option<String> {
        unsafe {
            let mut size = 0u32;
            WinHttpQueryHeaders(
                request,
                level,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
            );
            if size == 0 {
                return None;
            }
            let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
            if WinHttpQueryHeaders(
                request,
                level,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
            ) == 0
            {
                return None;
            }
            let units = &buffer[..(size as usize / 2).min(buffer.len())];
            let text = String::from_utf16_lossy(units);
            Some(text.trim_end_matches('\0').to_owned())
        }
    }

    /// GET して本文を sink へ書く。戻り値は書いたバイト数。
    pub(super) fn get(
        url: &str,
        allowed_hosts: &[&str],
        accept: Option<&str>,
        expected_size: Option<u64>,
        cap: u64,
        deadline_seconds: u64,
        sink: &mut dyn Write,
    ) -> Result<u64, String> {
        let deadline = Instant::now() + Duration::from_secs(deadline_seconds);
        let mut current = url.to_owned();
        for redirect in 0..=5 {
            let (host, path) = parse_url(&current, allowed_hosts)?;
            unsafe {
                // WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY = 4。
                let session = Handle::new(WinHttpOpen(
                    wide("Meltype-flash-Updater").as_ptr(),
                    4,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                ))?;
                if WinHttpSetTimeouts(session.0, 20_000, 20_000, 20_000, 30_000) == 0 {
                    return Err("Update download failed: timeouts".into());
                }
                let connect = Handle::new(WinHttpConnect(session.0, wide(&host).as_ptr(), 443, 0))?;
                // WINHTTP_FLAG_SECURE = 0x800000。
                let request = Handle::new(WinHttpOpenRequest(
                    connect.0,
                    wide("GET").as_ptr(),
                    wide(&path).as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0x80_0000,
                ))?;
                // WINHTTP_OPTION_DISABLE_FEATURE = 63、WINHTTP_DISABLE_REDIRECTS = 2。
                // リダイレクト先のホストを自分で確かめるため自動追跡を切る。
                let disable_redirects = 2u32;
                WinHttpSetOption(request.0, 63, (&disable_redirects as *const u32).cast(), 4);
                let headers = accept.map(|accept| wide(&format!("Accept: {accept}\r\n")));
                let (header_ptr, header_len) = match &headers {
                    Some(headers) => (headers.as_ptr(), (headers.len() - 1) as u32),
                    None => (std::ptr::null(), 0),
                };
                if WinHttpSendRequest(request.0, header_ptr, header_len, std::ptr::null(), 0, 0, 0)
                    == 0
                    || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
                {
                    return Err(format!(
                        "Update download failed: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                // WINHTTP_QUERY_STATUS_CODE = 19。
                let status: u32 = query_header(request.0, 19)
                    .and_then(|text| text.trim().parse().ok())
                    .ok_or("Update download failed: status")?;
                if matches!(status, 301 | 302 | 303 | 307 | 308) {
                    if redirect == 5 {
                        return Err("Too many update redirects".into());
                    }
                    // WINHTTP_QUERY_LOCATION = 33。
                    let location =
                        query_header(request.0, 33).ok_or("Too many update redirects")?;
                    current = resolve_redirect(&current, &location);
                    continue;
                }
                if !(200..300).contains(&status) {
                    return Err(format!("Update download failed: HTTP {status}"));
                }
                // WINHTTP_QUERY_CONTENT_LENGTH = 5。
                if let (Some(expected), Some(length)) = (
                    expected_size,
                    query_header(request.0, 5).and_then(|text| text.trim().parse::<u64>().ok()),
                ) {
                    if length != expected {
                        return Err("Update length mismatch".into());
                    }
                }
                let mut total: u64 = 0;
                let mut buffer = [0u8; 64 * 1024];
                loop {
                    if Instant::now() > deadline {
                        return Err("Update download exceeds bounds".into());
                    }
                    let mut read = 0u32;
                    if WinHttpReadData(
                        request.0,
                        buffer.as_mut_ptr().cast(),
                        buffer.len() as u32,
                        &mut read,
                    ) == 0
                    {
                        return Err(format!(
                            "Update download failed: {}",
                            std::io::Error::last_os_error()
                        ));
                    }
                    if read == 0 {
                        break;
                    }
                    total += u64::from(read);
                    if total > cap || expected_size.is_some_and(|expected| total > expected) {
                        return Err("Update download exceeds bounds".into());
                    }
                    sink.write_all(&buffer[..read as usize])
                        .map_err(|error| error.to_string())?;
                }
                return Ok(total);
            }
        }
        Err("Too many update redirects".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_manage::{guid_bytes, REQUIRED_ENTRIES};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn release(tag: &str, name: &str, digest: &str, url: &str) -> serde_json::Value {
        serde_json::json!([{
            "id": 123,
            "tag_name": tag,
            "draft": false,
            "prerelease": false,
            "assets": [{
                "name": name,
                "size": 100,
                "digest": digest,
                "browser_download_url": url,
            }],
        }])
    }

    fn good_release(digest: &str) -> serde_json::Value {
        release(
            "flash-v1.0.0",
            "Meltype-flash-Windows-x64.zip",
            digest,
            "https://github.com/appipinopi/Meltype-Flash/releases/download/flash-v1.0.0/Meltype-flash-Windows-x64.zip",
        )
    }

    // 旧 Test-UpdateWindows.ps1 の選択・除外条件を移したもの。
    #[test]
    fn release_selection_filters_untrusted_and_picks_newest() {
        let digest = format!("sha256:{}", "a".repeat(64));
        assert!(select_release(&good_release(&digest)).is_some());
        let mut cases: Vec<serde_json::Value> = Vec::new();
        let mut missing_digest = good_release(&digest);
        missing_digest[0]["assets"][0]["digest"] = serde_json::Value::Null;
        cases.push(missing_digest);
        cases.push(release(
            "flash-v1.0.0",
            "Meltype-flash-Windows-x64.zip",
            &digest,
            "https://example.org/update.zip",
        ));
        cases.push(release(
            "flash-v1.0.0",
            "Meltype-flash-Windows-x64.zip",
            &digest,
            "https://github.com/appipinopi/Meltype/releases/download/flash-v1.0.0/Meltype-flash-Windows-x64.zip",
        ));
        let mut draft = good_release(&digest);
        draft[0]["draft"] = serde_json::Value::Bool(true);
        cases.push(draft);
        let mut prerelease = good_release(&digest);
        prerelease[0]["prerelease"] = serde_json::Value::Bool(true);
        cases.push(prerelease);
        cases.push(release(
            "flash-v1.0.0",
            "Meltype-Windows.zip",
            &digest,
            "https://github.com/appipinopi/Meltype-Flash/releases/download/flash-v1.0.0/Meltype-Windows.zip",
        ));
        for case in cases {
            assert!(select_release(&case).is_none(), "{case}");
        }
        // 一覧順が 1.0.9 → 1.0.10 でも新しい方を選ぶ。
        let mut ordered = serde_json::json!([]);
        for tag in ["flash-v1.0.9", "flash-v1.0.10", "flash-v1.0.8"] {
            let one = release(
                tag,
                "Meltype-flash-Windows-x64.zip",
                &digest,
                &format!(
                    "https://github.com/appipinopi/Meltype-Flash/releases/download/{tag}/Meltype-flash-Windows-x64.zip"
                ),
            );
            ordered.as_array_mut().unwrap().push(one[0].clone());
        }
        assert_eq!(select_release(&ordered).unwrap().tag, "flash-v1.0.10");
        assert!(asset_name_matches("Meltype-flash-Windows-x64.zip"));
        assert!(asset_name_matches("meltype_flash.windows.zip"));
        assert!(!asset_name_matches("Meltype-Windows.zip"));
        assert!(!asset_name_matches("Meltype-flash-Windows-x64.zip.exe"));
    }

    #[test]
    fn update_failure_log_is_surfaced() {
        let root = tempfile::tempdir().unwrap();
        let log = root.path().join("elevated.log");
        std::fs::write(&log, "controlled elevation failure").unwrap();
        assert!(read_update_failure(&log).contains("controlled elevation failure"));
        assert!(read_update_failure(&root.path().join("missing.log")).contains("No detailed log"));
    }

    /// 保存形式 (無圧縮) の ZIP を組み立てる固定具。
    fn stored_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        zip_bytes(
            &entries
                .iter()
                .map(|(name, bytes, attrs)| (*name, 0u16, bytes.to_vec(), *bytes, *attrs))
                .collect::<Vec<_>>(),
        )
    }

    type ZipFixtureEntry<'a> = (&'a str, u16, Vec<u8>, &'a [u8], u32);

    fn zip_bytes(entries: &[ZipFixtureEntry]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, method, compressed, plain, attrs) in entries {
            let crc = crc32_update(u32::MAX, plain) ^ u32::MAX;
            let offset = out.len() as u32;
            let mut local = Vec::new();
            local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            local.extend_from_slice(&20u16.to_le_bytes());
            local.extend_from_slice(&0x800u16.to_le_bytes());
            local.extend_from_slice(&method.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&crc.to_le_bytes());
            local.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            local.extend_from_slice(&(plain.len() as u32).to_le_bytes());
            local.extend_from_slice(&(name.len() as u16).to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(name.as_bytes());
            local.extend_from_slice(compressed);
            out.extend_from_slice(&local);
            let mut entry = Vec::new();
            entry.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            entry.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes());
            entry.extend_from_slice(&20u16.to_le_bytes());
            entry.extend_from_slice(&0x800u16.to_le_bytes());
            entry.extend_from_slice(&method.to_le_bytes());
            entry.extend_from_slice(&0u16.to_le_bytes());
            entry.extend_from_slice(&0u16.to_le_bytes());
            entry.extend_from_slice(&crc.to_le_bytes());
            entry.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            entry.extend_from_slice(&(plain.len() as u32).to_le_bytes());
            entry.extend_from_slice(&(name.len() as u16).to_le_bytes());
            entry.extend_from_slice(&0u16.to_le_bytes()); // extra
            entry.extend_from_slice(&0u16.to_le_bytes()); // comment
            entry.extend_from_slice(&0u16.to_le_bytes()); // disk
            entry.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            entry.extend_from_slice(&attrs.to_le_bytes());
            entry.extend_from_slice(&offset.to_le_bytes());
            entry.extend_from_slice(name.as_bytes());
            central.extend_from_slice(&entry);
        }
        let directory_offset = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&directory_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// 検査を通る配布 ZIP の中身。
    fn package_zip() -> Vec<u8> {
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut manifest = serde_json::Map::new();
        for name in REQUIRED_ENTRIES {
            let mut bytes = format!("fixture:{name}").into_bytes();
            if name.ends_with("MeltypeTip.dll") {
                bytes.extend_from_slice(&guid_bytes("{C540BAF6-88B1-5B30-B524-2C8702B034FC}"));
                bytes.extend_from_slice(&guid_bytes("{6D01DE9C-8AB3-5CFC-A5C6-10893CDF8762}"));
            }
            manifest.insert(
                name.to_owned(),
                serde_json::Value::String(format!("{:x}", {
                    use sha2::Digest;
                    sha2::Sha256::digest(&bytes)
                })),
            );
            files.push((name.to_owned(), bytes));
        }
        files.push((
            "SHA256SUMS.json".into(),
            serde_json::Value::Object(manifest).to_string().into_bytes(),
        ));
        let entries: Vec<(&str, &[u8], u32)> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice(), 0o100644 << 16))
            .collect();
        stored_zip(&entries)
    }

    #[derive(Default)]
    struct FakeInner {
        registration: HashMap<String, PathBuf>,
        calls: Vec<String>,
        tray: Option<PathBuf>,
    }

    struct FakeOs {
        root: PathBuf,
        admin: bool,
        elevate_code: i32,
        elevated_package: Option<PathBuf>,
        inner: RefCell<FakeInner>,
    }

    impl FakeOs {
        fn new(root: PathBuf, admin: bool) -> Self {
            Self {
                root,
                admin,
                elevate_code: 0,
                elevated_package: None,
                inner: RefCell::new(FakeInner::default()),
            }
        }
    }

    impl ManageOs for FakeOs {
        fn install_root(&self) -> Result<PathBuf, String> {
            Ok(self.root.clone())
        }
        fn installed_root(&self) -> Result<PathBuf, String> {
            Ok(self.root.clone())
        }
        fn is_administrator(&self) -> bool {
            self.admin
        }
        fn registered_server(&self, arch: &str) -> Result<Option<PathBuf>, String> {
            Ok(self.inner.borrow().registration.get(arch).cloned())
        }
        fn register_server(&self, arch: &str, dll: &Path, remove: bool) -> Result<(), String> {
            let mut inner = self.inner.borrow_mut();
            inner.calls.push(format!("register:{arch}:{remove}"));
            if remove {
                inner.registration.remove(arch);
            } else {
                inner.registration.insert(arch.to_owned(), dll.to_owned());
            }
            Ok(())
        }
        fn startup_maintenance(&self, _exe: &Path, operation: &str) -> Result<bool, String> {
            self.inner
                .borrow_mut()
                .calls
                .push(format!("startup:{operation}"));
            Ok(false)
        }
        fn set_start_menu_shortcut(&self, _exe: &Path) -> Result<(), String> {
            Ok(())
        }
        fn remove_start_menu_shortcut(&self) -> Result<(), String> {
            Ok(())
        }
        fn elevate_update(&self, _run_id: &str) -> Result<i32, String> {
            if self.elevate_code == 0 {
                if let Some(package) = &self.elevated_package {
                    std::fs::create_dir_all(package).unwrap();
                    std::fs::write(package.join("meltype-flash.exe"), "new").unwrap();
                    std::fs::write(
                        self.root.join("installed.json"),
                        serde_json::json!({"package": package.display().to_string()}).to_string(),
                    )
                    .unwrap();
                }
            }
            Ok(self.elevate_code)
        }
        fn start_tray(&self, exe: &Path) -> Result<(), String> {
            self.inner.borrow_mut().tray = Some(exe.to_owned());
            Ok(())
        }
    }

    struct FakeTransport {
        releases: RefCell<serde_json::Value>,
        archive: PathBuf,
        downloads: Cell<usize>,
    }

    impl FakeTransport {
        fn new(root: &Path, archive_bytes: &[u8]) -> Self {
            let archive = root.join("fixture.zip");
            std::fs::write(&archive, archive_bytes).unwrap();
            let digest = format!("sha256:{}", sha256_file(&archive).unwrap());
            let mut releases = good_release(&digest);
            releases[0]["assets"][0]["size"] = serde_json::json!(archive_bytes.len());
            Self {
                releases: RefCell::new(releases),
                archive,
                downloads: Cell::new(0),
            }
        }
    }

    impl UpdateTransport for FakeTransport {
        fn releases(&self) -> Result<serde_json::Value, String> {
            Ok(self.releases.borrow().clone())
        }
        fn download(
            &self,
            _uri: &str,
            destination: &Path,
            _expected_size: u64,
        ) -> Result<(), String> {
            self.downloads.set(self.downloads.get() + 1);
            std::fs::copy(&self.archive, destination).map_err(|error| error.to_string())?;
            Ok(())
        }
    }

    fn update(action: UpdateAction) -> UpdateArgs {
        UpdateArgs {
            action,
            run_id: String::new(),
            what_if: false,
        }
    }

    // 旧 Test-UpdateWindows.ps1 の Stage 系シナリオを移したもの。
    #[test]
    fn check_and_what_if_do_not_download_stage_verifies() {
        let root = tempfile::tempdir().unwrap();
        let exe_dir = root.path().join("portable");
        std::fs::create_dir_all(&exe_dir).unwrap();
        let transport = FakeTransport::new(root.path(), &package_zip());
        let os = FakeOs::new(root.path().join("installed"), false);

        run_update_with(&update(UpdateAction::Check), &os, &exe_dir, &transport).unwrap();
        assert_eq!(transport.downloads.get(), 0, "Check downloaded a ZIP");
        let mut what_if = update(UpdateAction::Stage);
        what_if.what_if = true;
        run_update_with(&what_if, &os, &exe_dir, &transport).unwrap();
        assert_eq!(transport.downloads.get(), 0, "WhatIf downloaded a ZIP");
        run_update_with(&update(UpdateAction::Stage), &os, &exe_dir, &transport).unwrap();
        assert_eq!(transport.downloads.get(), 1);

        // ダイジェスト不一致は適用前に止める。
        transport.releases.borrow_mut()[0]["assets"][0]["digest"] =
            serde_json::Value::String(format!("sha256:{}", "0".repeat(64)));
        let error =
            run_update_with(&update(UpdateAction::Stage), &os, &exe_dir, &transport).unwrap_err();
        assert!(error.contains("digest mismatch"), "{error}");

        // 受領記録が同じ版なら再取得しない。
        let digest = sha256_file(&transport.archive).unwrap();
        transport.releases.borrow_mut()[0]["assets"][0]["digest"] =
            serde_json::Value::String(format!("sha256:{digest}"));
        std::fs::write(
            exe_dir.join("update-receipt.json"),
            serde_json::json!({"releaseId": 123, "sha256": digest}).to_string(),
        )
        .unwrap();
        let before = transport.downloads.get();
        run_update_with(&update(UpdateAction::Stage), &os, &exe_dir, &transport).unwrap();
        assert_eq!(
            transport.downloads.get(),
            before,
            "current release downloaded again"
        );
    }

    #[test]
    fn unsafe_archive_entries_are_rejected_before_extraction() {
        let root = tempfile::tempdir().unwrap();
        for entry in [
            "../escape.txt",
            "/absolute.txt",
            "C:/drive.txt",
            "folder\\bad.txt",
        ] {
            let archive = root.path().join("bad.zip");
            std::fs::write(
                &archive,
                stored_zip(&[(entry, b"controlled payload", 0o100644 << 16)]),
            )
            .unwrap();
            let destination = root.path().join("out");
            let error = expand_checked(&archive, &destination).unwrap_err();
            assert!(
                error.contains("Unsafe update archive path"),
                "{entry}: {error}"
            );
            assert!(!destination.exists(), "unsafe archive was extracted");
        }
        let archive = root.path().join("duplicates.zip");
        std::fs::write(
            &archive,
            stored_zip(&[
                ("a.txt", b"one", 0o100644 << 16),
                ("A.txt", b"two", 0o100644 << 16),
            ]),
        )
        .unwrap();
        let error = expand_checked(&archive, &root.path().join("out2")).unwrap_err();
        assert!(error.contains("Duplicate or escaping"), "{error}");
        // シンボリックリンクは特殊ファイルとして拒否する。
        let archive = root.path().join("link.zip");
        std::fs::write(&archive, stored_zip(&[("link", b"target", 0o120777 << 16)])).unwrap();
        let error = expand_checked(&archive, &root.path().join("out3")).unwrap_err();
        assert!(error.contains("special files"), "{error}");
    }

    #[test]
    fn deflated_entries_expand_and_crc_is_checked() {
        let root = tempfile::tempdir().unwrap();
        let plain = b"deflated payload deflated payload".as_slice();
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(plain).unwrap();
        let compressed = encoder.finish().unwrap();
        let archive = root.path().join("deflated.zip");
        std::fs::write(
            &archive,
            zip_bytes(&[("payload.txt", 8, compressed, plain, 0o100644 << 16)]),
        )
        .unwrap();
        let destination = root.path().join("out");
        expand_checked(&archive, &destination).unwrap();
        assert_eq!(
            std::fs::read(destination.join("payload.txt")).unwrap(),
            plain
        );
    }

    #[test]
    fn apply_as_administrator_installs_and_writes_receipt() {
        let root = tempfile::tempdir().unwrap();
        let installed = root.path().join("installed");
        std::fs::create_dir_all(installed.join("versions/old")).unwrap();
        std::fs::write(
            installed.join("installed.json"),
            serde_json::json!({"package": installed.join("versions/old").display().to_string()})
                .to_string(),
        )
        .unwrap();
        let exe_dir = root.path().join("portable");
        std::fs::create_dir_all(&exe_dir).unwrap();
        let transport = FakeTransport::new(root.path(), &package_zip());
        let os = FakeOs::new(installed.clone(), true);
        let mut apply = update(UpdateAction::Apply);
        apply.run_id = "b".repeat(32);
        run_update_with(&apply, &os, &exe_dir, &transport).unwrap();
        let state = read_install_state(&installed.join("installed.json"))
            .unwrap()
            .unwrap();
        let package = PathBuf::from(state["package"].as_str().unwrap());
        assert!(package.starts_with(installed.join("versions")));
        assert!(package.join("meltype-flash.exe").is_file());
        let receipt_bytes = std::fs::read(package.join("update-receipt.json")).unwrap();
        let receipt: serde_json::Value = serde_json::from_slice(
            receipt_bytes
                .strip_prefix(&[0xef, 0xbb, 0xbf])
                .unwrap_or(&receipt_bytes),
        )
        .unwrap();
        assert_eq!(receipt["tag"], "flash-v1.0.0");
        assert!(
            installed
                .join("update-logs")
                .join(format!("{}.log", "b".repeat(32)))
                .is_file(),
            "elevated transcript log was not written"
        );
        assert!(
            os.inner.borrow().tray.is_none(),
            "admin apply started the tray"
        );
    }

    #[test]
    fn apply_without_installation_and_elevation_failure() {
        let root = tempfile::tempdir().unwrap();
        let installed = root.path().join("installed");
        std::fs::create_dir_all(&installed).unwrap();
        let exe_dir = root.path().join("portable");
        std::fs::create_dir_all(&exe_dir).unwrap();
        let transport = FakeTransport::new(root.path(), &package_zip());
        let os = FakeOs::new(installed.clone(), false);
        let error =
            run_update_with(&update(UpdateAction::Apply), &os, &exe_dir, &transport).unwrap_err();
        assert!(error.contains("--manage-windows Install"), "{error}");
        assert_eq!(transport.downloads.get(), 0);

        // 昇格側が失敗したらログ末尾を添えて知らせる。
        std::fs::write(installed.join("installed.json"), "{}").unwrap();
        let run_id = "c".repeat(32);
        std::fs::create_dir_all(installed.join("update-logs")).unwrap();
        std::fs::write(
            installed.join("update-logs").join(format!("{run_id}.log")),
            "controlled elevation failure",
        )
        .unwrap();
        let mut os = FakeOs::new(installed.clone(), false);
        os.elevate_code = 3;
        let mut apply = update(UpdateAction::Apply);
        apply.run_id = run_id;
        let error = run_update_with(&apply, &os, &exe_dir, &transport).unwrap_err();
        assert!(error.contains("Elevated updater failed: 3"), "{error}");
        assert!(error.contains("controlled elevation failure"), "{error}");

        // 昇格側が成功したら新しい版のトレイを通常ユーザーで起動する。
        let package = installed.join("versions").join("d".repeat(16));
        let mut os = FakeOs::new(installed.clone(), false);
        os.elevated_package = Some(package.clone());
        run_update_with(&update(UpdateAction::Apply), &os, &exe_dir, &transport).unwrap();
        assert_eq!(
            os.inner.borrow().tray.as_deref(),
            Some(package.join("meltype-flash.exe").as_path())
        );
    }
}

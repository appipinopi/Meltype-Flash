// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 同意後にだけ呼ぶモデル導入。入力処理からネットワークへ接続しない。
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Deserialize)]
pub struct DataFile {
    pub name: String,
    pub url: String,
    pub sha256: String,
}
#[derive(Deserialize)]
pub struct Package {
    pub revision: String,
    pub files: Vec<DataFile>,
}
pub fn shunti_package() -> Package {
    serde_json::from_value(
        serde_json::from_str::<Value>(crate::PACKAGES).unwrap()["shunti"].clone(),
    )
    .unwrap()
}
pub fn shunti_package_variant(id: &str) -> io::Result<Package> {
    let catalog: Value = serde_json::from_str(crate::MODEL_CATALOG)?;
    let model = catalog["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id && m["family"] == "Shunti")
        .ok_or_else(|| failure("shuntiのモデルが一覧にありません"))?;
    Ok(Package {
        revision: model["directory"]
            .as_str()
            .unwrap()
            .strip_prefix("shunti-")
            .unwrap()
            .to_owned(),
        files: serde_json::from_value(model["files"].clone())?,
    })
}
pub fn install_shunti_variant(root: &Path, id: &str) -> io::Result<PathBuf> {
    install_with(root, &shunti_package_variant(id)?, download)
}
fn failure(message: impl ToString) -> io::Error {
    io::Error::other(message.to_string())
}
pub fn sha256(path: &Path) -> io::Result<String> {
    let mut input = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(format!("{:x}", digest.finalize()))
}
fn regular(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_file() || info.file_type().is_symlink() {
        return Err(failure("AIパッケージに通常ファイル以外が含まれています"));
    }
    Ok(())
}
fn child(root: &Path, name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || name.contains(['\\', ':'])
        || Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(failure("AIパッケージのパスが不正です"));
    }
    Ok(root.join(name))
}
pub fn download(url: &str, path: &Path, expected: &str) -> io::Result<()> {
    if !url.starts_with("https://")
        || expected.len() != 64
        || !expected.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(failure("AI配布元またはSHA-256が不正です"));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header("User-Agent", "Meltype-AI-Setup")
        .call()
        .map_err(failure)?;
    let mut output = File::create(path)?;
    let copied = io::copy(
        &mut response.body_mut().as_reader().take(1024 * 1024 * 1024 + 1),
        &mut output,
    )?;
    output.sync_all()?;
    if copied > 1024 * 1024 * 1024 || sha256(path)? != expected.to_ascii_lowercase() {
        return Err(failure("AIファイルのSHA-256が一致しません"));
    }
    Ok(())
}
fn installed(target: &Path, package: &Package) -> io::Result<()> {
    if fs::symlink_metadata(target)?.file_type().is_symlink() {
        return Err(failure("AI環境にリンクは使用できません"));
    }
    let receipt: Value = serde_json::from_slice(&fs::read(target.join("receipt.json"))?)?;
    if receipt["revision"] != package.revision {
        return Err(failure("AI環境の版が一致しません"));
    }
    for spec in &package.files {
        let path = child(target, &spec.name)?;
        regular(&path)?;
        if receipt["files"][&spec.name] != spec.sha256 || sha256(&path)? != spec.sha256 {
            return Err(failure("既存のAI環境が変更されています"));
        }
    }
    Ok(())
}
fn install_with(
    root: &Path,
    package: &Package,
    mut fetch: impl FnMut(&str, &Path, &str) -> io::Result<()>,
) -> io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    let target = child(root, &format!("shunti-{}-data", package.revision))?;
    if target.exists() {
        installed(&target, package)?;
        return Ok(target);
    }
    let stage = tempfile::Builder::new()
        .prefix(".setup-shunti-")
        .tempdir_in(root)?;
    let mut files = BTreeMap::new();
    for spec in &package.files {
        let path = child(stage.path(), &spec.name)?;
        fetch(&spec.url, &path, &spec.sha256)?;
        regular(&path)?;
        if sha256(&path)? != spec.sha256 {
            return Err(failure("取得したAIモデルの検証に失敗しました"));
        }
        files.insert(spec.name.clone(), spec.sha256.clone());
    }
    fs::write(
        stage.path().join("receipt.json"),
        serde_json::to_vec(&json!({"revision":package.revision,"files":files}))?,
    )?;
    fs::rename(stage.path(), &target)?;
    installed(&target, package)?;
    Ok(target)
}
pub fn install_shunti_data(root: &Path) -> io::Result<PathBuf> {
    install_with(root, &shunti_package(), download)
}

/// AI環境の導入先OS。配置と検証条件はOSごとに従来のスクリプトとそろえる。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Os {
    Windows,
    Linux,
    Macos,
}
fn current_os() -> io::Result<Os> {
    match std::env::consts::OS {
        "windows" => Ok(Os::Windows),
        "linux" => Ok(Os::Linux),
        "macos" => Ok(Os::Macos),
        _ => Err(failure("このOSではAI環境を作成できません")),
    }
}
fn current_arch() -> io::Result<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("x64"),
        "aarch64" => Ok("arm64"),
        _ => Err(failure("このCPUは未対応です")),
    }
}
fn valid_name(name: &str) -> bool {
    // 先頭は英数字、以降は英数字と -._ だけを許す。
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
        && bytes.all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
}
fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn read_json(path: &Path) -> io::Result<Value> {
    let bytes = fs::read(path)?;
    // Windows PowerShellが書いたreceiptにはBOMが付くことがある。
    Ok(serde_json::from_slice(
        bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes),
    )?)
}
fn rel_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap()
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// 選択モデルの記録を検証し、配置名と取得ファイルを取り出す。
fn model_spec(shunti: bool, model: Option<&Value>) -> io::Result<(String, Option<Vec<DataFile>>)> {
    let Some(model) = model else {
        return Ok((
            if shunti {
                "shunti-14801bff-s8"
            } else {
                "zenz-v3.1"
            }
            .to_owned(),
            None,
        ));
    };
    let directory = model["directory"].as_str().unwrap_or("");
    let files: Vec<DataFile> = serde_json::from_value(model["files"].clone())
        .map_err(|_| failure("モデルの記録が不正です"))?;
    let names_ok = if shunti {
        model["family"] == "Shunti"
            && files.len() == 2
            && files.iter().any(|f| f.name == "kkc_lex.bin")
            && files.iter().any(|f| f.name == "kkc_model.bin")
    } else {
        files.len() == 1 && files[0].name == "model.gguf"
    };
    if model["available"] != true
        || !valid_name(directory)
        || !names_ok
        || files
            .iter()
            .any(|f| !f.url.starts_with("https://") || !valid_sha256(&f.sha256))
    {
        return Err(failure("モデルの記録が不正です"));
    }
    Ok((directory.to_owned(), Some(files)))
}

fn target_name(os: Os, shunti: bool, directory: &str, arch: &str) -> String {
    match (os, shunti) {
        (Os::Macos, true) => format!("{directory}-macos-{arch}"),
        (Os::Macos, false) => format!("{directory}-b12125-macos-{arch}"),
        (Os::Windows, true) => format!("{directory}-windows-{arch}"),
        (Os::Linux, true) => directory.to_owned(),
        (_, false) => format!("{directory}-b12125-{arch}"),
    }
}
fn helper_name(os: Os) -> &'static str {
    if os == Os::Windows {
        "shunti-helper.exe"
    } else {
        "shunti-helper"
    }
}

/// 既存環境のreceiptと全ファイルを検証し、使うパスを返す。
/// Windowsの旧receiptは区切りがバックスラッシュ、ハッシュが大文字のことがある。
fn installed_result(target: &Path, shunti: bool, os: Os) -> io::Result<Value> {
    if fs::symlink_metadata(target)?.file_type().is_symlink() {
        return Err(failure("AI環境にリンクは使用できません"));
    }
    let receipt = read_json(&target.join("receipt.json"))?;
    let listed = receipt["files"]
        .as_object()
        .ok_or_else(|| failure("AI環境の記録が不正です"))?;
    let normalize = |name: &str| {
        if os == Os::Windows {
            name.replace('\\', "/")
        } else {
            name.to_owned()
        }
    };
    let mut files = BTreeMap::new();
    for (name, expected) in listed {
        let expected = expected
            .as_str()
            .ok_or_else(|| failure("AI環境の記録が不正です"))?;
        files.insert(normalize(name), expected.to_owned());
    }
    for (name, expected) in &files {
        let path = child(target, name)?;
        regular(&path)?;
        if !sha256(&path)?.eq_ignore_ascii_case(expected) {
            return Err(failure("既存のAI環境が変更されています"));
        }
    }
    if shunti {
        let required: &[&str] = match os {
            Os::Windows => &[
                "shunti-helper.exe",
                "kkc_lex.bin",
                "kkc_model.bin",
                "runtime-receipt.json",
                "LICENSE",
                "MELTYPE-LICENSE.txt",
                "THIRD_PARTY_NOTICES.md",
                "DATA_SOURCES.md",
                "UPSTREAM.txt",
            ],
            Os::Linux => &[
                "shunti-helper",
                "libshunti.so",
                "kkc_lex.bin",
                "kkc_model.bin",
            ],
            Os::Macos => &[],
        };
        if required.iter().any(|name| !files.contains_key(*name)) {
            return Err(failure("shunti環境が不完全です"));
        }
        let helper = match receipt["helper"].as_str() {
            Some(name) => normalize(name),
            None if os != Os::Macos => helper_name(os).to_owned(),
            None => return Err(failure("shunti環境が不完全です")),
        };
        if !files.contains_key(&helper) {
            return Err(failure("shunti環境が不完全です"));
        }
        Ok(json!({"engine":"shunti", "helper":child(target, &helper)?}))
    } else {
        let mut result = json!({});
        for key in ["server", "model"] {
            let name = receipt[key]
                .as_str()
                .map(normalize)
                .ok_or_else(|| failure("AI環境が不完全です"))?;
            if !files.contains_key(&name) {
                return Err(failure("AI環境が不完全です"));
            }
            result[key] = json!(child(target, &name)?);
        }
        Ok(result)
    }
}

fn github_release(url: &str, user_agent: &str) -> io::Result<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header("User-Agent", user_agent)
        .call()
        .map_err(failure)?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(failure("配布情報が大きすぎます"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// リリース情報から配布ファイルのURL一致とSHA-256を取り出す。
fn release_digest(
    release: &Value,
    name: &str,
    expected_url: &str,
    exactly_one: bool,
) -> io::Result<String> {
    let assets: Vec<&Value> = release["assets"]
        .as_array()
        .map(|assets| assets.iter().filter(|a| a["name"] == name).collect())
        .unwrap_or_default();
    if assets.is_empty() || exactly_one && assets.len() != 1 {
        return Err(failure("配布ファイルが公開されていません"));
    }
    let asset = assets[0];
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| valid_sha256(s));
    if asset["browser_download_url"] != expected_url || digest.is_none() {
        return Err(failure("配布元またはSHA-256が一致しません"));
    }
    Ok(digest.unwrap().to_ascii_lowercase())
}

fn extract_zip(
    archive: &Path,
    dest: &Path,
    flat: bool,
    allow_dirs: bool,
    max_entries: usize,
    max_bytes: u64,
    case_insensitive: bool,
) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(failure)?;
    if zip.len() > max_entries {
        return Err(failure("配布アーカイブのファイル数が多すぎます"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut total = 0u64;
    let mut copied_total = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(failure)?;
        let name = std::str::from_utf8(entry.name_raw())
            .map_err(|_| failure("配布アーカイブのパスが不正です"))?
            .to_owned();
        let is_dir = name.ends_with('/');
        let relative = name.trim_end_matches('/');
        if flat {
            if !valid_name(&name) {
                return Err(failure("配布アーカイブのパスが不正です"));
            }
        } else {
            child(dest, relative)?;
        }
        if is_dir && !allow_dirs {
            return Err(failure("配布アーカイブにフォルダーが含まれています"));
        }
        if let Some(mode) = entry.unix_mode() {
            let kind = mode & 0o170000;
            if kind != 0 && kind != 0o100000 && !(allow_dirs && kind == 0o040000)
                || is_dir != (kind == 0o040000) && kind != 0
            {
                return Err(failure("配布アーカイブに特殊ファイルが含まれています"));
            }
        }
        let key = if case_insensitive {
            relative.to_ascii_lowercase()
        } else {
            relative.to_owned()
        };
        if !seen.insert(key) {
            return Err(failure("配布アーカイブに重複したパスがあります"));
        }
        total = total
            .checked_add(entry.size())
            .filter(|total| *total <= max_bytes)
            .ok_or_else(|| failure("配布アーカイブの展開サイズが大きすぎます"))?;
        let path = child(dest, relative)?;
        if is_dir {
            fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = File::create(&path)?;
        let copied = io::copy(
            &mut entry.by_ref().take(max_bytes - copied_total + 1),
            &mut output,
        )?;
        copied_total += copied;
        if copied_total > max_bytes || copied != entry.size() {
            return Err(failure("配布アーカイブの展開サイズが不正です"));
        }
    }
    Ok(())
}

/// 実行環境内のリンクを、配布フォルダー内の通常ファイルのコピーへ置き換える。
/// receiptの検証がリンクをたどらないようにするため。
fn flatten_links(root: &Path, at: &Path) -> io::Result<()> {
    let canonical_root = root.canonicalize()?;
    for entry in fs::read_dir(at)? {
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_symlink() {
            let resolved = path.canonicalize()?;
            if !resolved.starts_with(&canonical_root) || !resolved.is_file() {
                return Err(failure(
                    "実行環境のリンクが配布フォルダー外を参照しています",
                ));
            }
            let bytes = fs::read(&resolved)?;
            #[cfg(unix)]
            let permissions = fs::metadata(&resolved)?.permissions();
            fs::remove_file(&path)?;
            fs::write(&path, bytes)?;
            #[cfg(unix)]
            fs::set_permissions(&path, permissions)?;
        } else if meta.is_dir() {
            flatten_links(root, &path)?;
        } else if meta.is_file() {
            // setuidなどの特殊な権限ビットは残さない。
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = meta.permissions().mode();
                if mode & 0o7000 != 0 {
                    fs::set_permissions(&path, fs::Permissions::from_mode(mode & 0o777))?;
                }
            }
        } else {
            return Err(failure("実行環境に通常ファイル以外が含まれています"));
        }
    }
    Ok(())
}

fn extract_tar_gz(archive: &Path, dest: &Path, flat: bool, max_bytes: u64) -> io::Result<()> {
    let decoder = flate2::read::GzDecoder::new(File::open(archive)?);
    let mut bundle = tar::Archive::new(decoder);
    let mut seen = std::collections::HashSet::new();
    let mut total = 0u64;
    let mut count = 0usize;
    for entry in bundle.entries()? {
        let mut entry = entry?;
        count += 1;
        if count > 10000 {
            return Err(failure("配布アーカイブのファイル数が多すぎます"));
        }
        total = total
            .checked_add(entry.size())
            .filter(|total| *total <= max_bytes)
            .ok_or_else(|| failure("配布アーカイブの展開サイズが大きすぎます"))?;
        let name = std::str::from_utf8(&entry.path_bytes())
            .map_err(|_| failure("配布アーカイブのパスが不正です"))?
            .to_owned();
        let kind = entry.header().entry_type();
        if flat {
            if name.is_empty()
                || name.starts_with('.')
                || name.contains(['/', '\\', ':'])
                || !kind.is_file()
            {
                return Err(failure("不正な実行環境パッケージです"));
            }
            if !seen.insert(name.clone()) {
                return Err(failure("配布アーカイブに重複したパスがあります"));
            }
            let mut output = File::create(child(dest, &name)?)?;
            let copied = io::copy(&mut entry.by_ref().take(max_bytes + 1), &mut output)?;
            if copied > max_bytes || copied != entry.size() {
                return Err(failure("配布アーカイブの展開サイズが不正です"));
            }
            continue;
        }
        if name.contains(['\\', ':']) {
            return Err(failure("配布アーカイブのパスが不正です"));
        }
        let components: Vec<String> = Path::new(&name)
            .components()
            .map(|c| match c {
                Component::Normal(part) => Ok(part.to_string_lossy().into_owned()),
                Component::CurDir => Ok(String::new()),
                _ => Err(failure("配布アーカイブのパスが不正です")),
            })
            .collect::<io::Result<_>>()?;
        let relative = components
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        if relative.is_empty() && !kind.is_dir() {
            return Err(failure("配布アーカイブのパスが不正です"));
        }
        let metadata = matches!(
            kind,
            tar::EntryType::XHeader
                | tar::EntryType::XGlobalHeader
                | tar::EntryType::GNULongName
                | tar::EntryType::GNULongLink
        );
        if !metadata
            && !kind.is_file()
            && !kind.is_dir()
            && kind != tar::EntryType::Symlink
            && kind != tar::EntryType::Link
        {
            return Err(failure("配布アーカイブに特殊ファイルが含まれています"));
        }
        if !kind.is_dir() && !metadata && !seen.insert(relative) {
            return Err(failure("配布アーカイブに重複したパスがあります"));
        }
        if !entry.unpack_in(dest)? {
            return Err(failure("配布アーカイブのパスが不正です"));
        }
    }
    if !flat {
        flatten_links(dest, dest)?;
    }
    Ok(())
}

fn probe_output_ok(os: Os, shunti: bool, stdout: &[u8]) -> bool {
    if !shunti {
        return true;
    }
    match os {
        Os::Macos => stdout.contains(&0x1f),
        Os::Linux => stdout.starts_with(b"READY\n") && stdout.contains(&0x1f),
        Os::Windows => {
            let rest = stdout
                .strip_prefix(b"READY\r\n")
                .or_else(|| stdout.strip_prefix(b"READY\n"));
            let Some(rest) = rest else { return false };
            let line = rest.split(|b| *b == b'\n').next().unwrap_or(rest);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            line.iter()
                .position(|b| *b == 0x1f)
                .is_some_and(|at| at >= 1 && !line[..at].contains(&b'\r'))
        }
    }
}

/// 導入した実行ファイルが実際に起動・変換できるか確かめる。
fn probe(executable: &Path, shunti: bool, os: Os) -> io::Result<()> {
    use std::io::Write;
    let timeout = if shunti || os == Os::Macos { 30 } else { 15 };
    let mut command = std::process::Command::new(executable);
    if !shunti {
        command.arg("--version");
    }
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| failure(format!("AI実行環境を起動できません: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        if shunti {
            stdin.write_all("C\t\tきょうはいいてんきです\n".as_bytes())?;
        }
    }
    let mut stdout_pipe = child.stdout.take().unwrap();
    let stdout_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut bytes);
        bytes
    });
    let mut stderr_pipe = child.stderr.take().unwrap();
    let stderr_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut bytes);
        bytes
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            return Err(failure("AI起動確認がタイムアウトしました"));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    if !status.success() || !probe_output_ok(os, shunti, &stdout) {
        let detail: String = String::from_utf8_lossy(&stderr)
            .trim()
            .chars()
            .take(1000)
            .collect();
        return Err(failure(format!(
            "AI起動・変換の確認に失敗しました: {detail}"
        )));
    }
    Ok(())
}

fn find_executable(root: &Path, name: &str) -> Option<PathBuf> {
    for entry in fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        let kind = entry.file_type().ok()?;
        if kind.is_dir() {
            if let Some(found) = find_executable(&path, name) {
                return Some(found);
            }
        } else if kind.is_file() && path.file_name().is_some_and(|n| n == name) {
            return Some(path);
        }
    }
    None
}
fn collect_recursive(
    root: &Path,
    at: &Path,
    files: &mut BTreeMap<String, String>,
) -> io::Result<()> {
    for entry in fs::read_dir(at)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_recursive(root, &path, files)?;
        } else if kind.is_file() {
            files.insert(rel_posix(root, &path), sha256(&path)?);
        } else {
            return Err(failure("AIパッケージに通常ファイル以外が含まれています"));
        }
    }
    Ok(())
}
fn collect_flat(stage: &Path, files: &mut BTreeMap<String, String>) -> io::Result<()> {
    for entry in fs::read_dir(stage)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_file() {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            files.insert(name, sha256(&path)?);
        } else if !kind.is_dir() {
            return Err(failure("AIパッケージに通常ファイル以外が含まれています"));
        }
    }
    Ok(())
}

/// shuntiパッケージ内のruntime-receipt.jsonを検証する。
fn verify_runtime_receipt(dest: &Path, os: Os) -> io::Result<()> {
    let receipt = read_json(&dest.join("runtime-receipt.json"))?;
    if os != Os::Linux && receipt["commit"] != "14801bffb90c9ea5f2dd0f594943a97ea35c8a1a" {
        return Err(failure("shuntiの版が一致しません"));
    }
    let files = receipt["files"]
        .as_object()
        .ok_or_else(|| failure("shuntiの記録が不正です"))?;
    let required: &[&str] = match os {
        Os::Windows => &[
            "shunti-helper.exe",
            "LICENSE",
            "MELTYPE-LICENSE.txt",
            "THIRD_PARTY_NOTICES.md",
            "DATA_SOURCES.md",
            "UPSTREAM.txt",
        ],
        Os::Macos => &[
            "shunti-helper",
            "LICENSE",
            "MELTYPE-LICENSE.txt",
            "THIRD_PARTY_NOTICES.md",
            "DATA_SOURCES.md",
        ],
        Os::Linux => &[],
    };
    if required.iter().any(|name| !files.contains_key(*name)) {
        return Err(failure("shuntiのパッケージが不完全です"));
    }
    for (name, expected) in files {
        let name_ok = match os {
            Os::Windows => valid_name(name),
            Os::Linux => {
                !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
            }
            Os::Macos => true,
        };
        let path = child(dest, name)?;
        regular(&path)?;
        if !name_ok
            || !expected.as_str().is_some_and(|sha| {
                sha256(&path).is_ok_and(|actual| actual.eq_ignore_ascii_case(sha))
            })
        {
            return Err(failure("shuntiのファイルが変更されています"));
        }
    }
    Ok(())
}

type ApiFn<'a> = &'a dyn Fn(&str, &str) -> io::Result<Value>;
type FetchFn<'a> = &'a dyn Fn(&str, &Path, &str) -> io::Result<()>;
type ProbeFn<'a> = &'a dyn Fn(&Path, bool, Os) -> io::Result<()>;
/// ネットワーク取得と起動確認。テストでは固定データへ差し替える。
struct Transport<'a> {
    api: ApiFn<'a>,
    fetch: FetchFn<'a>,
    probe: ProbeFn<'a>,
}

fn fetch_verified(fetch: FetchFn, url: &str, path: &Path, expected: &str) -> io::Result<()> {
    fetch(url, path, expected)?;
    regular(path)?;
    if !sha256(path)?.eq_ignore_ascii_case(expected) {
        return Err(failure("取得したファイルのSHA-256が一致しません"));
    }
    Ok(())
}

/// 実行環境アーカイブの取得元URLとSHA-256を決める。
fn runtime_source(os: Os, shunti: bool, arch: &str, api: ApiFn) -> io::Result<(String, String)> {
    if shunti {
        match os {
            Os::Macos => {
                let release = api(
                    "https://api.github.com/repos/appipinopi/Meltype-Flash/releases/latest",
                    "Meltype-AI-Setup",
                )?;
                let tag = release["tag_name"]
                    .as_str()
                    .filter(|s| {
                        s.starts_with("flash-v")
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                    })
                    .ok_or_else(|| failure("配布版が不正です"))?;
                let name = format!("Meltype-flash-Shunti-macOS-{arch}.zip");
                let url = format!(
                    "https://github.com/appipinopi/Meltype-Flash/releases/download/{tag}/{name}"
                );
                let digest = release_digest(&release, &name, &url, false)?;
                Ok((url, digest))
            }
            Os::Windows => {
                let release = api(
                    "https://api.github.com/repos/appipinopi/Meltype-Flash/releases/latest",
                    "Meltype-Shunti-Setup",
                )?;
                let tag = release["tag_name"].as_str().unwrap_or("");
                let version_ok = tag.strip_prefix("flash-v").is_some_and(|version| {
                    let parts: Vec<&str> = version.split('.').collect();
                    parts.len() == 3
                        && parts
                            .iter()
                            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                });
                if release["draft"] == true || release["prerelease"] == true || !version_ok {
                    return Err(failure("配布版が不正です"));
                }
                let name = "Meltype-flash-Shunti-Windows-x64.zip";
                let url = format!(
                    "https://github.com/appipinopi/Meltype-Flash/releases/download/{tag}/{name}"
                );
                let digest = release_digest(&release, name, &url, true)?;
                Ok((url, digest))
            }
            Os::Linux => {
                let release = api(
                    "https://api.github.com/repos/appipinopi/Meltype-Flash/releases/tags/flash-v1.0.6",
                    "Meltype-Shunti-Setup",
                )?;
                let name = "Meltype-flash-Shunti-Linux-x64.tar.gz";
                let url = format!(
                    "https://github.com/appipinopi/Meltype-Flash/releases/download/flash-v1.0.6/{name}"
                );
                let digest = release_digest(&release, name, &url, false)?;
                Ok((url, digest))
            }
        }
    } else if os == Os::Macos {
        let name = format!("llama-b12125-bin-macos-{arch}.tar.gz");
        let hash = if arch == "arm64" {
            "2585d0d097ba3277b8856d81b8bb1b3d1b1556f27ccf3d6717f6438bb27070a6"
        } else {
            "434b6c4bad334d937392a2f2629b4337544e39bb0881710659cf3b70d501f71a"
        };
        Ok((
            format!("https://github.com/ggml-org/llama.cpp/releases/download/b12125/{name}"),
            hash.to_owned(),
        ))
    } else {
        let release = api(
            "https://api.github.com/repos/ggml-org/llama.cpp/releases/tags/b12125",
            "Meltype-AI-Setup",
        )?;
        let name = if os == Os::Windows {
            format!("llama-b12125-bin-win-cpu-{arch}.zip")
        } else {
            format!("llama-b12125-bin-ubuntu-{arch}.tar.gz")
        };
        let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/b12125/{name}");
        let digest = release_digest(&release, &name, &url, false)?;
        Ok((url, digest))
    }
}

fn install_variant_with(
    root: &Path,
    shunti: bool,
    model: Option<&Value>,
    os: Os,
    arch: &str,
    transport: &Transport,
) -> io::Result<Value> {
    if shunti && os != Os::Macos && arch != "x64" {
        return Err(failure(if os == Os::Windows {
            "shuntiはWindows x64専用です"
        } else {
            "shunti追加パッケージはLinux x64専用です"
        }));
    }
    let (directory, specs) = model_spec(shunti, model)?;
    let parent = root.join("ai");
    fs::create_dir_all(&parent)?;
    if fs::symlink_metadata(&parent)?.file_type().is_symlink() {
        return Err(failure("AIフォルダーにリンクは使用できません"));
    }
    let target = parent.join(target_name(os, shunti, &directory, arch));
    if fs::symlink_metadata(&target).is_ok() {
        let paths = installed_result(&target, shunti, os)?;
        if let Some(specs) = &specs {
            let base = if shunti && os == Os::Macos {
                target.join("runtime")
            } else {
                target.clone()
            };
            for spec in specs {
                let path = child(&base, &spec.name)?;
                if !sha256(&path)?.eq_ignore_ascii_case(&spec.sha256) {
                    return Err(failure("選択したモデルと一致しません"));
                }
            }
        }
        return Ok(paths);
    }
    let stage = tempfile::Builder::new()
        .prefix(".setup-")
        .tempdir_in(&parent)?;
    // アーカイブは展開先の外へ置き、同名ファイルとの衝突を避ける。
    let archive = tempfile::Builder::new()
        .prefix(".setup-archive-")
        .tempfile_in(&parent)?
        .into_temp_path();
    let (url, digest) = runtime_source(os, shunti, arch, transport.api)?;
    fetch_verified(transport.fetch, &url, &archive, &digest)?;
    let flat = shunti && os != Os::Macos;
    let dest = if flat {
        stage.path().to_owned()
    } else {
        let runtime = stage.path().join("runtime");
        fs::create_dir(&runtime)?;
        runtime
    };
    match (os, shunti) {
        (Os::Windows, true) => {
            extract_zip(&archive, &dest, true, false, 100, 128 * 1024 * 1024, true)?
        }
        (Os::Macos, true) => extract_zip(
            &archive,
            &dest,
            false,
            false,
            usize::MAX,
            128 * 1024 * 1024,
            false,
        )?,
        (Os::Linux, true) => extract_tar_gz(&archive, &dest, true, 128 * 1024 * 1024)?,
        (Os::Windows, false) => extract_zip(
            &archive,
            &dest,
            false,
            true,
            10000,
            1024 * 1024 * 1024,
            true,
        )?,
        (_, false) => extract_tar_gz(&archive, &dest, false, 1024 * 1024 * 1024)?,
    }
    drop(archive);
    let executable;
    if shunti {
        verify_runtime_receipt(&dest, os)?;
        let specs = specs.unwrap_or_else(|| shunti_package().files);
        for spec in &specs {
            fetch_verified(
                transport.fetch,
                &spec.url,
                &child(&dest, &spec.name)?,
                &spec.sha256,
            )?;
        }
        executable = dest.join(helper_name(os));
        regular(&executable)?;
    } else {
        let server_name = if os == Os::Windows {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        executable = find_executable(&dest, server_name)
            .ok_or_else(|| failure("llama-serverがありません"))?;
        let spec = specs
            .and_then(|mut files| files.pop())
            .unwrap_or_else(|| DataFile {
                name: "model.gguf".into(),
                url: "https://huggingface.co/Miwa-Keita/zenz-v3.1-small-gguf/resolve/ddf6e44b2e05ab7ea9a3e31559c5e7948761365c/ggml-model-Q5_K_M.gguf".into(),
                sha256: "4de930c06bef8c263aa1aa40684af206db4ce1b96375b3b8ed0ea508e0b14f6c".into(),
            });
        fetch_verified(
            transport.fetch,
            &spec.url,
            &stage.path().join("model.gguf"),
            &spec.sha256,
        )?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))?;
    }
    (transport.probe)(&executable, shunti, os)?;
    let mut files = BTreeMap::new();
    if flat {
        collect_flat(stage.path(), &mut files)?;
    } else {
        collect_recursive(stage.path(), stage.path(), &mut files)?;
    }
    let mut receipt = json!({"files": files});
    if shunti {
        if os == Os::Macos {
            receipt["helper"] = json!(rel_posix(stage.path(), &executable));
        }
    } else {
        receipt["server"] = json!(rel_posix(stage.path(), &executable));
        receipt["model"] = json!("model.gguf");
    }
    fs::write(
        stage.path().join("receipt.json"),
        serde_json::to_vec(&receipt)?,
    )?;
    // 公開前に検証し、不完全な環境を残さない。
    installed_result(stage.path(), shunti, os)?;
    fs::rename(stage.path(), &target)?;
    installed_result(&target, shunti, os)
}

/// 同意後にだけ呼ぶAI環境の導入。Windows・Linux・macOS共通で、
/// 配置とreceipt形式は従来の各OS向けセットアップとそろえる。
pub fn install_variant(root: &Path, shunti: bool, model: Option<&Value>) -> io::Result<Value> {
    install_variant_with(
        root,
        shunti,
        model,
        current_os()?,
        current_arch()?,
        &Transport {
            api: &github_release,
            fetch: &download,
            probe: &probe,
        },
    )
}
#[cfg(target_os = "macos")]
pub fn install_macos(root: &Path, shunti: bool) -> io::Result<Value> {
    install_macos_variant(root, shunti, None)
}
#[cfg(target_os = "macos")]
pub fn install_macos_variant(
    root: &Path,
    shunti: bool,
    model: Option<&Value>,
) -> io::Result<Value> {
    install_variant(root, shunti, model)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_variants_keep_the_existing_default_and_pair_known_data_files() {
        let default = shunti_package_variant("shunti-v7-s8p").unwrap();
        assert_eq!(default.revision, shunti_package().revision);
        assert_eq!(default.files[0].sha256, shunti_package().files[0].sha256);
        for id in [
            "shunti-v5-s7",
            "shunti-v5-xs5",
            "shunti-v6-s8p",
            "shunti-v6-xs5",
            "shunti-v7-s8p",
            "shunti-v7-xs5",
            "shunti-v8-s9",
            "shunti-v8-xs5",
            "shunti-v9-s9",
            "shunti-v9-xs6",
            "shunti-open-v1-m5",
            "shunti-open-v1-s9",
            "shunti-open-v1-xs6",
            "shunti-open-v1-purexs2",
        ] {
            let package = shunti_package_variant(id).unwrap();
            assert_eq!(package.files.len(), 2);
            assert_eq!(package.files[0].name, "kkc_lex.bin");
            assert_eq!(package.files[1].name, "kkc_model.bin");
        }
        assert!(shunti_package_variant("unknown").is_err());
        assert!(shunti_package_variant("jinen-v2-small-q5_k_m").is_err());
    }
    #[test]
    fn verified_data_is_reused_and_modified_files_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let bytes = b"test model";
        let sha = format!("{:x}", Sha256::digest(bytes));
        let package = Package {
            revision: "fixture".into(),
            files: vec![DataFile {
                name: "model.bin".into(),
                url: "https://example.invalid/model".into(),
                sha256: sha,
            }],
        };
        let installed =
            install_with(root.path(), &package, |_, path, _| fs::write(path, bytes)).unwrap();
        assert_eq!(
            install_with(root.path(), &package, |_, _, _| panic!(
                "unexpected download"
            ))
            .unwrap(),
            installed
        );
        fs::write(installed.join("model.bin"), b"modified").unwrap();
        assert!(install_with(root.path(), &package, |_, _, _| panic!(
            "unexpected download"
        ))
        .is_err());
    }
    #[test]
    fn failed_download_is_not_published_and_paths_cannot_escape() {
        let root = tempfile::tempdir().unwrap();
        let package = Package {
            revision: "fixture".into(),
            files: vec![DataFile {
                name: "model.bin".into(),
                url: "https://example.invalid/model".into(),
                sha256: "0".repeat(64),
            }],
        };
        assert!(install_with(root.path(), &package, |_, path, _| fs::write(
            path, b"wrong"
        ))
        .is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        for path in ["../escape", "/root", "C:escape", "a/../b", "a\\b"] {
            assert!(child(root.path(), path).is_err());
        }
    }
    fn digest_of(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }
    fn zip_bytes(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for (name, data, mode) in entries {
            let mut options = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            if let Some(mode) = mode {
                options = options.unix_permissions(*mode);
            }
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }
    fn tar_gz_bytes(entries: &[(&str, &[u8], Option<&str>)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::default(),
        ));
        for (name, data, link) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_path(name).unwrap();
            header.set_mode(0o755);
            if let Some(target) = link {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_link_name(target).unwrap();
                header.set_size(0);
                header.set_cksum();
                builder.append(&header, io::empty()).unwrap();
            } else {
                header.set_size(data.len() as u64);
                header.set_cksum();
                builder.append(&header, *data).unwrap();
            }
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    // tarクレートが作れない不正な名前のヘッダーを手で組み立てる。
    fn tar_gz_raw_name(name: &str, data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000755\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u32 = header.iter().map(|b| *b as u32).sum();
        header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
        let mut tar = header.to_vec();
        tar.extend_from_slice(data);
        tar.resize(1024, 0);
        tar.resize(1536, 0);
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&tar).unwrap();
        encoder.finish().unwrap()
    }
    fn release_json(name: &str, url: &str, archive: &[u8]) -> Value {
        json!({"tag_name":"flash-v1.0.7","draft":false,"prerelease":false,
            "assets":[{"name":name,"browser_download_url":url,
            "digest":format!("sha256:{}", digest_of(archive))}]})
    }
    fn spec_json(directory: &str, family: &str, files: &[(&str, &[u8])]) -> Value {
        json!({"directory":directory,"family":family,"available":true,
            "files":files.iter().map(|(name, data)| json!({
                "name":name,
                "url":format!("https://example.invalid/{name}"),
                "sha256":digest_of(data)})).collect::<Vec<_>>()})
    }
    // URL末尾のファイル名で固定データを返す取得役。ネットワークは使わない。
    fn fake_fetch<'a>(
        archive_url: &'a str,
        archive: &'a [u8],
        models: Vec<(&'a str, &'a [u8])>,
    ) -> impl Fn(&str, &Path, &str) -> io::Result<()> + 'a {
        move |url, path, _| {
            let data = if url == archive_url {
                archive
            } else {
                models
                    .iter()
                    .find(|(name, _)| url.ends_with(name))
                    .map(|(_, data)| *data)
                    .ok_or_else(|| failure(format!("unexpected download: {url}")))?
            };
            fs::write(path, data)
        }
    }
    fn no_network_api(_: &str, _: &str) -> io::Result<Value> {
        panic!("unexpected network access")
    }
    fn no_network_fetch(_: &str, _: &Path, _: &str) -> io::Result<()> {
        panic!("unexpected network access")
    }
    fn probe_ok(_: &Path, _: bool, _: Os) -> io::Result<()> {
        Ok(())
    }

    #[test]
    fn linux_install_reuse_offline_and_tamper_rejection() {
        let root = tempfile::tempdir().unwrap();
        let model = b"model fixture";
        let archive = tar_gz_bytes(&[
            ("llama/llama-server", b"runtime fixture", None),
            ("llama/libllama.so.1", b"library", None),
            ("llama/libllama.so", b"", Some("libllama.so.1")),
        ]);
        let name = "llama-b12125-bin-ubuntu-x64.tar.gz";
        let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/b12125/{name}");
        let release = release_json(name, &url, &archive);
        let api = |_: &str, _: &str| Ok(release.clone());
        let fetch = fake_fetch(&url, &archive, vec![("model.gguf", model)]);
        let spec = spec_json("jinen-test-q5", "Zenz", &[("model.gguf", model)]);
        let paths = install_variant_with(
            root.path(),
            false,
            Some(&spec),
            Os::Linux,
            "x64",
            &Transport {
                api: &api,
                fetch: &fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        let server = Path::new(paths["server"].as_str().unwrap());
        assert!(server.ends_with("ai/jinen-test-q5-b12125-x64/runtime/llama/llama-server"));
        assert!(Path::new(paths["model"].as_str().unwrap()).is_file());
        // リンクは通常ファイルのコピーになっている。
        let library = server.parent().unwrap().join("libllama.so");
        assert!(!fs::symlink_metadata(&library)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&library).unwrap(), b"library");
        assert_eq!(fs::read_dir(root.path().join("ai")).unwrap().count(), 1);
        // 検証済み環境はネットワークなしで再利用する。
        let again = install_variant_with(
            root.path(),
            false,
            Some(&spec),
            Os::Linux,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        assert_eq!(again, paths);
        // 選択モデルが違う記録では再利用しない。
        let wrong = spec_json("jinen-test-q5", "Zenz", &[("model.gguf", b"other")]);
        assert!(install_variant_with(
            root.path(),
            false,
            Some(&wrong),
            Os::Linux,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok
            },
        )
        .is_err());
        // 改竄されたモデルは拒否する。
        fs::write(paths["model"].as_str().unwrap(), b"changed").unwrap();
        assert!(install_variant_with(
            root.path(),
            false,
            Some(&spec),
            Os::Linux,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok
            },
        )
        .is_err());
    }

    #[test]
    fn corrupt_model_and_failed_probe_do_not_publish_environment() {
        let root = tempfile::tempdir().unwrap();
        let archive = tar_gz_bytes(&[("llama-server", b"runtime", None)]);
        let name = "llama-b12125-bin-ubuntu-x64.tar.gz";
        let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/b12125/{name}");
        let release = release_json(name, &url, &archive);
        let api = |_: &str, _: &str| Ok(release.clone());
        let spec = spec_json("jinen-test-q5", "Zenz", &[("model.gguf", b"expected")]);
        let corrupt = fake_fetch(&url, &archive, vec![("model.gguf", b"corrupt".as_slice())]);
        assert!(install_variant_with(
            root.path(),
            false,
            Some(&spec),
            Os::Linux,
            "x64",
            &Transport {
                api: &api,
                fetch: &corrupt,
                probe: &probe_ok
            },
        )
        .is_err());
        assert_eq!(fs::read_dir(root.path().join("ai")).unwrap().count(), 0);
        let fetch = fake_fetch(&url, &archive, vec![("model.gguf", b"expected".as_slice())]);
        let probe_ng = |_: &Path, _: bool, _: Os| Err(failure("probe failed"));
        assert!(install_variant_with(
            root.path(),
            false,
            Some(&spec),
            Os::Linux,
            "x64",
            &Transport {
                api: &api,
                fetch: &fetch,
                probe: &probe_ng
            },
        )
        .is_err());
        assert_eq!(fs::read_dir(root.path().join("ai")).unwrap().count(), 0);
    }

    fn shunti_runtime_receipt(names: &[&str], commit: bool) -> Vec<u8> {
        let files: BTreeMap<&str, String> = names
            .iter()
            .map(|name| (*name, digest_of(b"fixture")))
            .collect();
        let mut receipt = json!({"files": files});
        if commit {
            receipt["commit"] = json!("14801bffb90c9ea5f2dd0f594943a97ea35c8a1a");
        }
        serde_json::to_vec(&receipt).unwrap()
    }

    #[test]
    fn windows_shunti_install_reuse_and_tamper_rejection() {
        let root = tempfile::tempdir().unwrap();
        let names = [
            "shunti-helper.exe",
            "LICENSE",
            "MELTYPE-LICENSE.txt",
            "THIRD_PARTY_NOTICES.md",
            "DATA_SOURCES.md",
            "UPSTREAM.txt",
        ];
        let receipt = shunti_runtime_receipt(&names, true);
        let mut entries: Vec<(&str, &[u8], Option<u32>)> = names
            .iter()
            .map(|name| (*name, b"fixture".as_slice(), None))
            .collect();
        entries.push(("runtime-receipt.json", &receipt, None));
        let archive = zip_bytes(&entries);
        let name = "Meltype-flash-Shunti-Windows-x64.zip";
        let url = format!(
            "https://github.com/appipinopi/Meltype-Flash/releases/download/flash-v1.0.7/{name}"
        );
        let release = release_json(name, &url, &archive);
        let api = |_: &str, _: &str| Ok(release.clone());
        let lex = b"lex fixture";
        let model = b"model fixture";
        let fetch = fake_fetch(
            &url,
            &archive,
            vec![("kkc_lex.bin", lex), ("kkc_model.bin", model)],
        );
        let spec = spec_json(
            "shunti-test-s8",
            "Shunti",
            &[("kkc_lex.bin", lex), ("kkc_model.bin", model)],
        );
        let paths = install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Windows,
            "x64",
            &Transport {
                api: &api,
                fetch: &fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        let helper = Path::new(paths["helper"].as_str().unwrap());
        assert!(helper.ends_with("ai/shunti-test-s8-windows-x64/shunti-helper.exe"));
        assert_eq!(paths["engine"], "shunti");
        // receiptはfilesだけを持つ。
        let saved: Value = serde_json::from_slice(
            &fs::read(helper.parent().unwrap().join("receipt.json")).unwrap(),
        )
        .unwrap();
        assert!(saved.get("helper").is_none());
        assert!(saved["files"].get("UPSTREAM.txt").is_some());
        let again = install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Windows,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        assert_eq!(again, paths);
        fs::write(helper.parent().unwrap().join("kkc_model.bin"), b"tampered").unwrap();
        assert!(install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Windows,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok
            },
        )
        .is_err());
        // Windows/Linuxのshuntiはx64専用。
        assert!(install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Windows,
            "arm64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok
            },
        )
        .is_err());
    }

    #[test]
    fn linux_shunti_flat_install_and_reuse() {
        let root = tempfile::tempdir().unwrap();
        let names = ["shunti-helper", "libshunti.so"];
        let receipt = shunti_runtime_receipt(&names, false);
        let archive = tar_gz_bytes(&[
            ("shunti-helper", b"fixture", None),
            ("libshunti.so", b"fixture", None),
            ("runtime-receipt.json", &receipt, None),
        ]);
        let name = "Meltype-flash-Shunti-Linux-x64.tar.gz";
        let url = format!(
            "https://github.com/appipinopi/Meltype-Flash/releases/download/flash-v1.0.6/{name}"
        );
        let release = release_json(name, &url, &archive);
        let api = |_: &str, _: &str| Ok(release.clone());
        let lex = b"lex fixture";
        let model = b"model fixture";
        let fetch = fake_fetch(
            &url,
            &archive,
            vec![("kkc_lex.bin", lex), ("kkc_model.bin", model)],
        );
        let spec = spec_json(
            "shunti-test-s8",
            "Shunti",
            &[("kkc_lex.bin", lex), ("kkc_model.bin", model)],
        );
        let paths = install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Linux,
            "x64",
            &Transport {
                api: &api,
                fetch: &fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        let helper = Path::new(paths["helper"].as_str().unwrap());
        // Linuxは配置名に接尾辞が付かず、モデルも直下に置く。
        assert!(helper.ends_with("ai/shunti-test-s8/shunti-helper"));
        assert!(helper.parent().unwrap().join("kkc_model.bin").is_file());
        let again = install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Linux,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        assert_eq!(again, paths);
        assert!(install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Linux,
            "arm64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok
            },
        )
        .is_err());
    }

    #[test]
    fn macos_shunti_keeps_runtime_layout() {
        let root = tempfile::tempdir().unwrap();
        let names = [
            "shunti-helper",
            "LICENSE",
            "MELTYPE-LICENSE.txt",
            "THIRD_PARTY_NOTICES.md",
            "DATA_SOURCES.md",
        ];
        let receipt = shunti_runtime_receipt(&names, true);
        let mut entries: Vec<(&str, &[u8], Option<u32>)> = names
            .iter()
            .map(|name| (*name, b"fixture".as_slice(), None))
            .collect();
        entries.push(("runtime-receipt.json", &receipt, None));
        let archive = zip_bytes(&entries);
        let name = "Meltype-flash-Shunti-macOS-arm64.zip";
        let url = format!(
            "https://github.com/appipinopi/Meltype-Flash/releases/download/flash-v1.0.7/{name}"
        );
        let release = release_json(name, &url, &archive);
        let api = |_: &str, _: &str| Ok(release.clone());
        let lex = b"lex fixture";
        let model = b"model fixture";
        let fetch = fake_fetch(
            &url,
            &archive,
            vec![("kkc_lex.bin", lex), ("kkc_model.bin", model)],
        );
        let spec = spec_json(
            "shunti-test-s8",
            "Shunti",
            &[("kkc_lex.bin", lex), ("kkc_model.bin", model)],
        );
        let paths = install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Macos,
            "arm64",
            &Transport {
                api: &api,
                fetch: &fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        let helper = Path::new(paths["helper"].as_str().unwrap());
        assert!(helper.ends_with("ai/shunti-test-s8-macos-arm64/runtime/shunti-helper"));
        assert!(helper.parent().unwrap().join("kkc_model.bin").is_file());
        let again = install_variant_with(
            root.path(),
            true,
            Some(&spec),
            Os::Macos,
            "arm64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        assert_eq!(again, paths);
    }

    #[test]
    fn archives_cannot_escape_or_hide_special_files() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("dest");
        fs::create_dir(&dest).unwrap();
        for name in [
            "../escape",
            "/escape",
            "a\\escape",
            "C:escape",
            "a/../escape",
        ] {
            let archive = root.path().join("bad.zip");
            fs::write(&archive, zip_bytes(&[(name, b"bad", None)])).unwrap();
            assert!(
                extract_zip(&archive, &dest, false, true, 100, 1024, true).is_err(),
                "{name}"
            );
        }
        // 重複（Windowsでは大文字小文字違いも）と特殊ファイルとフォルダーを拒否する。
        let archive = root.path().join("dup.zip");
        fs::write(
            &archive,
            zip_bytes(&[("a.txt", b"1", None), ("A.txt", b"2", None)]),
        )
        .unwrap();
        assert!(extract_zip(&archive, &dest, true, false, 100, 1024, true).is_err());
        let archive = root.path().join("link.zip");
        let mut bytes = zip_bytes(&[("link", b"target", Some(0o777))]);
        // 中央ディレクトリの外部属性をシンボリックリンク（0o120777）へ書き換える。
        let central = bytes
            .windows(4)
            .position(|window| window == b"PK\x01\x02")
            .unwrap();
        bytes[central + 5] = 3;
        bytes[central + 38..central + 42].copy_from_slice(&((0o120777u32) << 16).to_le_bytes());
        fs::write(&archive, bytes).unwrap();
        assert!(extract_zip(&archive, &dest, false, true, 100, 1024, true).is_err());
        let archive = root.path().join("dir.zip");
        fs::write(&archive, zip_bytes(&[("dir/", b"", Some(0o040755))])).unwrap();
        assert!(extract_zip(&archive, &dest, true, false, 100, 1024, true).is_err());
        // サイズ上限を超える展開を拒否する。
        let archive = root.path().join("big.zip");
        fs::write(&archive, zip_bytes(&[("big.bin", &[7u8; 2048], None)])).unwrap();
        assert!(extract_zip(&archive, &dest, true, false, 100, 1024, true).is_err());
        // tar側の脱出・重複・平坦配置の違反も拒否する。
        for name in ["../escape", "/escape", "a/../escape"] {
            let archive = root.path().join("bad.tar.gz");
            fs::write(&archive, tar_gz_raw_name(name, b"bad")).unwrap();
            assert!(
                extract_tar_gz(&archive, &dest, false, 1024).is_err(),
                "{name}"
            );
        }
        let archive = root.path().join("dup.tar.gz");
        fs::write(
            &archive,
            tar_gz_bytes(&[("a.txt", b"1", None), ("a.txt", b"2", None)]),
        )
        .unwrap();
        assert!(extract_tar_gz(&archive, &dest, false, 1024).is_err());
        let archive = root.path().join("flat.tar.gz");
        fs::write(&archive, tar_gz_bytes(&[("dir/file", b"bad", None)])).unwrap();
        assert!(extract_tar_gz(&archive, &dest, true, 1024).is_err());
        assert!(!root.path().join("escape").exists());
    }

    #[test]
    fn windows_legacy_receipt_with_backslashes_is_reused() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("ai/zenz-v3.1-b12125-x64");
        fs::create_dir_all(target.join("runtime")).unwrap();
        fs::write(target.join("runtime/llama-server.exe"), b"a").unwrap();
        fs::write(target.join("model.gguf"), b"a").unwrap();
        let hash = digest_of(b"a").to_uppercase();
        // 旧PowerShell版のreceipt（バックスラッシュ区切り・大文字ハッシュ・BOM）。
        let receipt = json!({"server":"runtime\\llama-server.exe","model":"model.gguf",
            "files":{"runtime\\llama-server.exe":hash,"model.gguf":hash}});
        let mut bytes = vec![239, 187, 191];
        bytes.extend(serde_json::to_vec(&receipt).unwrap());
        fs::write(target.join("receipt.json"), bytes).unwrap();
        let paths = install_variant_with(
            root.path(),
            false,
            None,
            Os::Windows,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok,
            },
        )
        .unwrap();
        assert!(Path::new(paths["server"].as_str().unwrap()).ends_with("runtime/llama-server.exe"));
        fs::write(target.join("model.gguf"), b"changed").unwrap();
        assert!(installed_result(&target, false, Os::Windows).is_err());
    }

    #[test]
    fn invalid_model_spec_is_rejected_before_network() {
        let root = tempfile::tempdir().unwrap();
        let mut unavailable = spec_json("jinen-test", "Zenz", &[("model.gguf", b"m")]);
        unavailable["available"] = json!(false);
        let bad_directory = spec_json("../escape", "Zenz", &[("model.gguf", b"m")]);
        let bad_file = spec_json("jinen-test", "Zenz", &[("other.gguf", b"m")]);
        for spec in [unavailable, bad_directory, bad_file] {
            assert!(install_variant_with(
                root.path(),
                false,
                Some(&spec),
                Os::Linux,
                "x64",
                &Transport {
                    api: &no_network_api,
                    fetch: &no_network_fetch,
                    probe: &probe_ok
                },
            )
            .is_err());
        }
        let wrong_family = spec_json(
            "shunti-test",
            "Zenz",
            &[("kkc_lex.bin", b"l"), ("kkc_model.bin", b"m")],
        );
        assert!(install_variant_with(
            root.path(),
            true,
            Some(&wrong_family),
            Os::Linux,
            "x64",
            &Transport {
                api: &no_network_api,
                fetch: &no_network_fetch,
                probe: &probe_ok
            },
        )
        .is_err());
    }

    #[test]
    fn probe_conditions_match_each_os() {
        assert!(probe_output_ok(Os::Macos, true, b"abc\x1fdef"));
        assert!(!probe_output_ok(Os::Macos, true, b"READY\nabc"));
        assert!(probe_output_ok(Os::Linux, true, b"READY\nabc\x1fdef"));
        assert!(!probe_output_ok(Os::Linux, true, b"READY\r\nabc\x1fdef"));
        assert!(!probe_output_ok(Os::Linux, true, b"abc\x1fdef"));
        assert!(probe_output_ok(Os::Windows, true, b"READY\r\nabc\x1fdef"));
        assert!(probe_output_ok(Os::Windows, true, b"READY\nabc\x1fdef"));
        assert!(!probe_output_ok(Os::Windows, true, b"READY\n\x1fdef"));
        assert!(!probe_output_ok(Os::Windows, true, b"READY\nabc\ndef\x1f"));
        assert!(probe_output_ok(Os::Windows, false, b""));
    }
}

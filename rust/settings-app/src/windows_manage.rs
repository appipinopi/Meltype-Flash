// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Windows 配布物の導入・更新・登録解除と、登録なし起動の隠しコマンド。
//!
//! 以前は Manage-Windows.ps1 / Start-Portable.ps1 が担っていた処理で、
//! 設定アプリ自身が次の引数で実行する。
//!   meltype-flash.exe --manage-windows <Inspect|Install|Update|Uninstall|Cleanup>
//!       [--package <フォルダー>] [--replace-existing]
//!       [--skip-current-user-startup] [--what-if]
//!   meltype-flash.exe --start-portable [--tray] [--settings-only] [--install-shortcut]
//! 更新 (--update-windows) は windows_update.rs にある。
//! 個人データと旧バージョンは残す。純粋な判定は Windows 以外でもテストできる。
#![cfg_attr(not(windows), allow(dead_code))]

use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Meltype-FLASH 専用の COM クラス ID。元版 C# の登録とは別物。
pub(crate) const CLSID_TEXT: &str = "{C540BAF6-88B1-5B30-B524-2C8702B034FC}";
const PROFILE_TEXT: &str = "{6D01DE9C-8AB3-5CFC-A5C6-10893CDF8762}";
/// 配布マニフェストに必ずあるファイル。旧 ps1 3 本はもう含めない。
pub(crate) const REQUIRED_ENTRIES: [&str; 6] = [
    "meltype-flash.exe",
    "meltype-rs.exe",
    "tip/x64/MeltypeTip.dll",
    "tip/x86/MeltypeTip.dll",
    "tip/x64/meltype-tip-worker.exe",
    "tip/x86/meltype-tip-worker.exe",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ManageAction {
    Inspect,
    Install,
    Update,
    Uninstall,
    Cleanup,
}

impl ManageAction {
    fn parse(text: &str) -> Option<Self> {
        // PowerShell の ValidateSet と同じく大文字小文字は問わない。
        match text.to_ascii_lowercase().as_str() {
            "inspect" => Some(Self::Inspect),
            "install" => Some(Self::Install),
            "update" => Some(Self::Update),
            "uninstall" => Some(Self::Uninstall),
            "cleanup" => Some(Self::Cleanup),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Inspect => "Inspect",
            Self::Install => "Install",
            Self::Update => "Update",
            Self::Uninstall => "Uninstall",
            Self::Cleanup => "Cleanup",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManageArgs {
    pub action: ManageAction,
    pub package: Option<PathBuf>,
    pub replace_existing: bool,
    pub skip_current_user_startup: bool,
    pub what_if: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateAction {
    Check,
    Stage,
    Apply,
}

impl UpdateAction {
    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "check" => Some(Self::Check),
            "stage" => Some(Self::Stage),
            "apply" => Some(Self::Apply),
            _ => None,
        }
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Check => "Check",
            Self::Stage => "Stage",
            Self::Apply => "Apply",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdateArgs {
    pub action: UpdateAction,
    pub run_id: String,
    pub what_if: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PortableArgs {
    pub tray: bool,
    pub settings_only: bool,
    pub install_shortcut: bool,
}

pub(crate) enum HiddenCommand {
    Manage(ManageArgs),
    Update(UpdateArgs),
    Portable(PortableArgs),
}

const MANAGE_USAGE: &str = "usage: meltype-flash.exe --manage-windows \
    <Inspect|Install|Update|Uninstall|Cleanup> [--package <folder>] \
    [--replace-existing] [--skip-current-user-startup] [--what-if]";
const UPDATE_USAGE: &str = "usage: meltype-flash.exe --update-windows \
    <Check|Stage|Apply> [--run-id <32 hex>] [--what-if]";
const PORTABLE_USAGE: &str =
    "usage: meltype-flash.exe --start-portable [--tray] [--settings-only] [--install-shortcut]";

/// 先頭引数が隠しコマンドなら解釈する。違えば通常起動として None。
pub(crate) fn parse_hidden(args: &[OsString]) -> Result<Option<HiddenCommand>, String> {
    let Some(first) = args.first().and_then(|arg| arg.to_str()) else {
        return Ok(None);
    };
    let rest = &args[1..];
    match first {
        "--manage-windows" => parse_manage(rest).map(|args| Some(HiddenCommand::Manage(args))),
        "--update-windows" => parse_update(rest).map(|args| Some(HiddenCommand::Update(args))),
        "--start-portable" => parse_portable(rest).map(|args| Some(HiddenCommand::Portable(args))),
        _ => Ok(None),
    }
}

fn text_arg(arg: &OsString, usage: &str) -> Result<String, String> {
    arg.to_str()
        .map(str::to_owned)
        .ok_or_else(|| usage.to_owned())
}

fn parse_manage(args: &[OsString]) -> Result<ManageArgs, String> {
    let mut iter = args.iter();
    let action = iter
        .next()
        .and_then(|arg| arg.to_str())
        .and_then(ManageAction::parse)
        .ok_or_else(|| MANAGE_USAGE.to_owned())?;
    let mut parsed = ManageArgs {
        action,
        package: None,
        replace_existing: false,
        skip_current_user_startup: false,
        what_if: false,
    };
    while let Some(arg) = iter.next() {
        match text_arg(arg, MANAGE_USAGE)?.as_str() {
            "--package" => {
                if parsed.package.is_some() {
                    return Err(MANAGE_USAGE.into());
                }
                parsed.package = Some(PathBuf::from(iter.next().ok_or(MANAGE_USAGE)?));
            }
            "--replace-existing" if !parsed.replace_existing => parsed.replace_existing = true,
            "--skip-current-user-startup" if !parsed.skip_current_user_startup => {
                parsed.skip_current_user_startup = true;
            }
            "--what-if" if !parsed.what_if => parsed.what_if = true,
            _ => return Err(MANAGE_USAGE.into()),
        }
    }
    Ok(parsed)
}

fn parse_update(args: &[OsString]) -> Result<UpdateArgs, String> {
    let mut iter = args.iter();
    let action = iter
        .next()
        .and_then(|arg| arg.to_str())
        .and_then(UpdateAction::parse)
        .ok_or_else(|| UPDATE_USAGE.to_owned())?;
    let mut parsed = UpdateArgs {
        action,
        run_id: String::new(),
        what_if: false,
    };
    while let Some(arg) = iter.next() {
        match text_arg(arg, UPDATE_USAGE)?.as_str() {
            "--run-id" => {
                if !parsed.run_id.is_empty() {
                    return Err(UPDATE_USAGE.into());
                }
                parsed.run_id = text_arg(iter.next().ok_or(UPDATE_USAGE)?, UPDATE_USAGE)?;
                // 旧 -RunId の ValidatePattern と同じく小文字 16 進 32 桁だけ。
                if parsed.run_id.len() != 32
                    || !parsed
                        .run_id
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                {
                    return Err(UPDATE_USAGE.into());
                }
            }
            "--what-if" if !parsed.what_if => parsed.what_if = true,
            _ => return Err(UPDATE_USAGE.into()),
        }
    }
    Ok(parsed)
}

fn parse_portable(args: &[OsString]) -> Result<PortableArgs, String> {
    let mut parsed = PortableArgs::default();
    for arg in args {
        match text_arg(arg, PORTABLE_USAGE)?.as_str() {
            "--tray" if !parsed.tray => parsed.tray = true,
            "--settings-only" if !parsed.settings_only => parsed.settings_only = true,
            "--install-shortcut" if !parsed.install_shortcut => parsed.install_shortcut = true,
            _ => return Err(PORTABLE_USAGE.into()),
        }
    }
    Ok(parsed)
}

// ---- 出力。昇格した更新ではログファイルにも同じ文を残す ----

static LOG_FILE: Mutex<Option<File>> = Mutex::new(None);

pub(crate) fn set_log_file(path: &Path) -> Result<(), String> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    *LOG_FILE.lock().unwrap_or_else(|error| error.into_inner()) = Some(file);
    Ok(())
}

fn emit(line: &str, warning: bool) {
    // GUI サブシステムでは標準出力が無いことがある。失敗しても止めない。
    if warning {
        let _ = writeln!(std::io::stderr().lock(), "WARNING: {line}");
    } else {
        let _ = writeln!(std::io::stdout().lock(), "{line}");
    }
    if let Ok(mut log) = LOG_FILE.lock() {
        if let Some(file) = log.as_mut() {
            if warning {
                let _ = writeln!(file, "WARNING: {line}");
            } else {
                let _ = writeln!(file, "{line}");
            }
            let _ = file.flush();
        }
    }
}

pub(crate) fn print_line(line: &str) {
    emit(line, false);
}

pub(crate) fn warn_line(line: &str) {
    emit(line, true);
}

/// エラー終了時にも、開いている更新ログへ理由を残す。
pub(crate) fn log_error(line: &str) {
    if let Ok(mut log) = LOG_FILE.lock() {
        if let Some(file) = log.as_mut() {
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
    }
}

/// GUID の "N" 形式に似た 32 桁 16 進。実行 ID と一時名に使う。
pub(crate) fn random_hex32() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let seed = format!("{}-{now}-{count}", std::process::id());
    format!("{:x}", Sha256::digest(seed.as_bytes()))[..32].to_owned()
}

// ---- パスとハッシュの純粋な判定 ----

/// `.` と `..` を字面だけで畳み、絶対パスにする。リンクはたどらない。
fn normalize_absolute(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn component_texts(path: &Path) -> Vec<String> {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

/// `path` が `base` の中 (base 自身は除く) にあるか。大小文字は問わない。
pub(crate) fn is_child(base: &Path, path: &Path) -> bool {
    let base_parts = component_texts(&normalize_absolute(base));
    let path_parts = component_texts(&normalize_absolute(path));
    path_parts.len() > base_parts.len() && path_parts[..base_parts.len()] == base_parts[..]
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    component_texts(&normalize_absolute(left)) == component_texts(&normalize_absolute(right))
}

/// 旧 Assert-Child と同じく、根の外へ出るパスを拒否して正規化済みを返す。
pub(crate) fn assert_child(base: &Path, path: &Path) -> Result<PathBuf, String> {
    if is_child(base, path) {
        Ok(normalize_absolute(path))
    } else {
        Err(format!("Path leaves root: {}", path.display()))
    }
}

/// マニフェストの名前は `/` 区切りの相対パスだけを許す。
fn manifest_child(base: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || name.contains('\\')
        || name.contains(':')
        || name.starts_with('/')
        || Path::new(name).is_absolute()
    {
        return Err(format!("Path leaves root: {}", base.join(name).display()));
    }
    assert_child(base, &base.join(name))
}

pub(crate) fn is_reparse_point(path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT。ジャンクションもここで拾う。
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// GUID 文字列を DLL 内のバイト列 (Data1〜3 はリトルエンディアン) にする。
pub(crate) fn guid_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut raw = [0u8; 16];
    for (index, pair) in hex.as_bytes().chunks(2).enumerate() {
        raw[index] = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("0"), 16).unwrap_or(0);
    }
    // 先頭 4・2・2 バイトだけ並びを反転する。
    raw[..4].reverse();
    raw[4..6].reverse();
    raw[6..8].reverse();
    raw
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

pub(crate) type Manifest = Vec<(String, String)>;

pub(crate) fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let object = value
        .as_object()
        .ok_or_else(|| format!("{}: manifest must be an object", path.display()))?;
    let mut entries = Vec::new();
    for (name, digest) in object {
        let digest = digest
            .as_str()
            .ok_or_else(|| format!("Invalid manifest entry: {name}"))?;
        entries.push((name.clone(), digest.to_owned()));
    }
    Ok(entries)
}

/// 旧 Test-Package。必須項目・再解析ポイント・SHA-256・DLL の識別子を確かめる。
pub(crate) fn test_package(root: &Path) -> Result<Manifest, String> {
    let manifest = read_manifest(&root.join("SHA256SUMS.json"))?;
    for required in REQUIRED_ENTRIES {
        if !manifest.iter().any(|(name, _)| name == required) {
            return Err(format!("Missing manifest entry: {required}"));
        }
    }
    let root = normalize_absolute(root);
    for (name, expected) in &manifest {
        let path = manifest_child(&root, name)?;
        // ファイル自身から配布フォルダーの手前まで、リンクを許さない。
        let mut cursor = path.clone();
        while !same_path(&cursor, &root) {
            if std::fs::symlink_metadata(&cursor).is_err() {
                return Err(format!("Missing package file: {name}"));
            }
            if is_reparse_point(&cursor) {
                return Err(format!("Reparse point: {}", path.display()));
            }
            let Some(parent) = cursor.parent() else {
                return Err(format!("Invalid package parent: {}", path.display()));
            };
            cursor = parent.to_owned();
        }
        if !sha256_file(&path)?.eq_ignore_ascii_case(expected) {
            return Err(format!("SHA256 mismatch: {name}"));
        }
    }
    for arch in ["x64", "x86"] {
        let dll = root.join(format!("tip/{arch}/MeltypeTip.dll"));
        let bytes = std::fs::read(&dll).map_err(|error| format!("{}: {error}", dll.display()))?;
        for id in [CLSID_TEXT, PROFILE_TEXT] {
            if !contains_bytes(&bytes, &guid_bytes(id)) {
                return Err(format!(
                    "Missing Meltype-FLASH identity: tip/{arch}/MeltypeTip.dll. \
                     Rebuild the Flash DLL; legacy shared-ID packages cannot be installed."
                ));
            }
        }
    }
    Ok(manifest)
}

// ---- 導入先の状態ファイルと排他 ----

/// 旧 Enter-InstallLock。同時実行を防ぎ、根フォルダーを作る。
fn enter_install_lock(root: &Path) -> Result<File, String> {
    let lock_path = root.join(".install.lock");
    for path in [root, lock_path.as_path()] {
        if std::fs::symlink_metadata(path).is_ok() && is_reparse_point(path) {
            return Err("Reparse point in installation lock path".into());
        }
    }
    std::fs::create_dir_all(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|_| {
            "Another installation or update is running. Wait for it to finish, then retry."
                .to_owned()
        })?;
    use fs2::FileExt;
    file.try_lock_exclusive().map_err(|_| {
        "Another installation or update is running. Wait for it to finish, then retry.".to_owned()
    })?;
    Ok(file)
}

pub(crate) fn read_install_state(path: &Path) -> Result<Option<serde_json::Value>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(Some(value))
}

/// 旧 Write-InstallState。一時ファイルから置き換え、失敗時は前を残す。
fn write_install_state(path: &Path, state: &serde_json::Value) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok() && is_reparse_point(path) {
        return Err("Reparse point in installation state path".into());
    }
    let temporary = PathBuf::from(format!("{}.{}.tmp", path.display(), random_hex32()));
    let result = (|| -> Result<(), String> {
        // 旧版は BOM 付き UTF-8 で書いていた。読み手に合わせて残す。
        let mut bytes = vec![0xef, 0xbb, 0xbf];
        bytes.extend_from_slice(
            serde_json::to_string_pretty(state)
                .map_err(|error| error.to_string())?
                .as_bytes(),
        );
        std::fs::write(&temporary, bytes)
            .map_err(|error| format!("{}: {error}", temporary.display()))?;
        std::fs::rename(&temporary, path).map_err(|error| format!("{}: {error}", path.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn state_text(state: &serde_json::Value, key: &str) -> Result<String, String> {
    state[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("Invalid installation state: {key}"))
}

fn assert_no_reparse(root: &Path, path: &Path) -> Result<(), String> {
    let mut cursor = normalize_absolute(path);
    loop {
        if is_reparse_point(&cursor) {
            return Err(format!(
                "Reparse point in installation: {}",
                cursor.display()
            ));
        }
        if same_path(&cursor, root) {
            return Ok(());
        }
        let Some(parent) = cursor.parent() else {
            return Err("Installation root not found in parent chain".into());
        };
        cursor = parent.to_owned();
    }
}

struct RemovalPlan {
    files: Vec<PathBuf>,
    manifest: PathBuf,
    directories: Vec<PathBuf>,
}

/// 旧 Remove-ManagedFiles。消す前に全部を検査し、リンクや利用者の
/// ファイルには触らない。変更されたファイルがあれば止める。
fn remove_managed_files_with(
    root: &Path,
    remove: &mut dyn FnMut(&Path) -> std::io::Result<()>,
) -> Result<(), String> {
    assert_no_reparse(root, root)?;
    let versions = assert_child(root, &root.join("versions"))?;
    let mut plans = Vec::new();
    if std::fs::symlink_metadata(&versions).is_ok() {
        assert_no_reparse(root, &versions)?;
        let entries = std::fs::read_dir(&versions)
            .map_err(|error| format!("{}: {error}", versions.display()))?;
        let mut folders: Vec<PathBuf> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            // リンク先がフォルダーのものも候補に入れ、再解析検査で止める。
            if metadata.is_dir() || metadata.file_type().is_symlink() {
                folders.push(path);
            }
        }
        folders.sort();
        for folder in folders {
            let folder = assert_child(root, &folder)?;
            assert_no_reparse(root, &folder)?;
            let manifest_path = folder.join("SHA256SUMS.json");
            if !manifest_path.is_file() {
                continue;
            }
            assert_no_reparse(root, &manifest_path)?;
            let manifest = read_manifest(&manifest_path)?;
            let mut files = Vec::new();
            let mut directories = vec![folder.clone()];
            for (name, expected) in &manifest {
                let path = manifest_child(&folder, name)?;
                if std::fs::symlink_metadata(&path).is_ok() {
                    assert_no_reparse(root, &path)?;
                    if !path.is_file() {
                        return Err(format!("Manifest path is not a file: {}", path.display()));
                    }
                    if !sha256_file(&path)?.eq_ignore_ascii_case(expected) {
                        return Err(format!(
                            "Modified installed file retained; cleanup stopped: {}",
                            path.display()
                        ));
                    }
                    files.push(path.clone());
                }
                let mut parent = path.parent().map(Path::to_owned);
                while let Some(directory) = parent {
                    if same_path(&directory, &folder) {
                        break;
                    }
                    directories.push(assert_child(&folder, &directory)?);
                    parent = directory.parent().map(Path::to_owned);
                }
            }
            plans.push(RemovalPlan {
                files,
                manifest: manifest_path,
                directories,
            });
        }
    }
    let mut pending: Vec<PathBuf> = Vec::new();
    for plan in plans {
        for path in &plan.files {
            if remove(path).is_err() {
                pending.push(path.clone());
            }
        }
        // ロックされたファイルが残る間はマニフェストを残し、Cleanup で再試行できるようにする。
        if plan.files.iter().all(|path| !path.exists()) && remove(&plan.manifest).is_err() {
            pending.push(plan.manifest.clone());
        }
        let mut directories: Vec<PathBuf> = plan
            .directories
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        directories.sort_by_key(|path| std::cmp::Reverse(path.as_os_str().len()));
        for directory in directories {
            let empty = std::fs::read_dir(&directory)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if directory.is_dir() && empty && remove(&directory).is_err() {
                pending.push(directory);
            }
        }
    }
    if !pending.is_empty() {
        let list: Vec<String> = pending
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        warn_line(&format!(
            "Locked files retained. Close applications or reboot, then run \
             --manage-windows Cleanup: {}",
            list.join(", ")
        ));
    }
    print_line("Removed verified package files. User data and unlisted files were retained.");
    Ok(())
}

fn remove_managed_files(root: &Path) -> Result<(), String> {
    remove_managed_files_with(root, &mut |path| {
        if path.is_dir() && !is_reparse_point(path) {
            std::fs::remove_dir(path)
        } else {
            std::fs::remove_file(path)
        }
    })
}

// ---- OS 境界。テストでは偽物に差し替えて実登録を触らない ----

pub(crate) trait ManageOs {
    /// `%ProgramFiles%\Meltype-flash`。
    fn install_root(&self) -> Result<PathBuf, String>;
    /// 更新側が使う `%ProgramFiles%\Meltype-FLASH` (同じ場所)。
    fn installed_root(&self) -> Result<PathBuf, String>;
    fn is_administrator(&self) -> bool;
    fn assert_administrator(&self) -> Result<(), String> {
        if self.is_administrator() {
            Ok(())
        } else {
            Err("Run in an administrator PowerShell.".into())
        }
    }
    /// レジストリ両ビューで見た現在の登録先 DLL。
    fn registered_server(&self, arch: &str) -> Result<Option<PathBuf>, String>;
    /// regsvr32 で登録・登録解除する。
    fn register_server(&self, arch: &str, dll: &Path, remove: bool) -> Result<(), String>;
    /// 設定アプリの --startup-action を呼び、起動設定が有効かを返す。
    fn startup_maintenance(&self, exe: &Path, operation: &str) -> Result<bool, String>;
    fn set_start_menu_shortcut(&self, exe: &Path) -> Result<(), String>;
    fn remove_start_menu_shortcut(&self) -> Result<(), String>;
    /// 自分自身を管理者として --update-windows Apply で再実行し、終了コードを返す。
    fn elevate_update(&self, run_id: &str) -> Result<i32, String>;
    fn start_tray(&self, exe: &Path) -> Result<(), String>;
}

pub(crate) struct RealOs;

fn resolve_package(package: &Path) -> Result<PathBuf, String> {
    let root = normalize_absolute(package);
    if root.is_dir() {
        Ok(root)
    } else {
        Err(format!("Package folder not found: {}", package.display()))
    }
}

/// 旧 Manage-Windows.ps1 本体。exe_dir は --package 省略時の配布フォルダー。
pub(crate) fn run_manage(
    args: &ManageArgs,
    os: &dyn ManageOs,
    exe_dir: &Path,
) -> Result<(), String> {
    let package_root = resolve_package(args.package.as_deref().unwrap_or(exe_dir))?;
    let manifest = if matches!(args.action, ManageAction::Uninstall | ManageAction::Cleanup) {
        None
    } else {
        let manifest = test_package(&package_root)?;
        print_line(&format!(
            "Package hashes verified: {}",
            package_root.display()
        ));
        if args.action == ManageAction::Inspect {
            return Ok(());
        }
        Some(manifest)
    };
    let install_root = os.install_root()?;
    // WhatIf では管理者確認もロックもせず、導入先フォルダーも作らない。
    let _lock = if args.what_if {
        None
    } else {
        os.assert_administrator()?;
        Some(enter_install_lock(&install_root)?)
    };
    let state_path = assert_child(&install_root, &install_root.join("installed.json"))?;
    let state = read_install_state(&state_path)?;
    let mut old: Vec<(&str, Option<PathBuf>)> = Vec::new();
    for arch in ["x64", "x86"] {
        old.push((arch, os.registered_server(arch)?));
    }
    if args.action == ManageAction::Update && state.is_none() {
        return Err("No managed installation. Use Install first.".into());
    }
    if !matches!(args.action, ManageAction::Uninstall | ManageAction::Cleanup) {
        for (_, server) in &old {
            if let Some(server) = server {
                if !is_child(&install_root, server) && !args.replace_existing {
                    return Err(format!(
                        "Another Meltype-FLASH is registered: {}. Back up its data; \
                         use --replace-existing to replace the Meltype-FLASH registration.",
                        server.display()
                    ));
                }
            }
        }
    }
    if args.what_if {
        print_line(&format!(
            "What if: Performing the operation \"{} Meltype-FLASH IME\" on target \"{}\".",
            args.action.name(),
            install_root.display()
        ));
        return Ok(());
    }
    match args.action {
        ManageAction::Cleanup => {
            let Some(state) = &state else {
                return Err("Uninstall must complete before Cleanup.".into());
            };
            if state["unregistered"] != serde_json::Value::Bool(true) {
                return Err("Uninstall must complete before Cleanup.".into());
            }
            os.remove_start_menu_shortcut()?;
            for (_, server) in &old {
                if let Some(server) = server {
                    if is_child(&install_root, server) {
                        return Err("Installed IME is still registered; cleanup refused.".into());
                    }
                }
            }
            remove_managed_files(&install_root)
        }
        ManageAction::Uninstall => {
            let Some(mut state) = state else {
                return Err("No managed installation; nothing removed.".into());
            };
            let mut dlls: Vec<(&str, PathBuf)> = Vec::new();
            for (arch, server) in &old {
                let dll = assert_child(&install_root, Path::new(&state_text(&state, arch)?))?;
                if let Some(server) = server {
                    if !same_path(server, &dll) {
                        return Err(format!(
                            "Registration changed externally: {}",
                            server.display()
                        ));
                    }
                }
                dlls.push((arch, dll));
            }
            if !args.skip_current_user_startup {
                if state["startupProtocol"] != serde_json::json!(1) {
                    return Err(
                        "This old installation has no startup helper. Update first, or \
                         disable startup manually and pass --skip-current-user-startup."
                            .into(),
                    );
                }
                let helper = assert_child(
                    &install_root,
                    &Path::new(&state_text(&state, "package")?).join("meltype-flash.exe"),
                )?;
                os.startup_maintenance(&helper, "stop-tray")?;
                os.startup_maintenance(&helper, "disable")?;
            }
            for (arch, dll) in &dlls {
                os.register_server(arch, dll, true)?;
            }
            state["unregistered"] = serde_json::Value::Bool(true);
            write_install_state(&state_path, &state)?;
            if let Err(error) = os.remove_start_menu_shortcut() {
                warn_line(&format!(
                    "Could not remove the Start menu shortcut: {error}"
                ));
            }
            remove_managed_files(&install_root)?;
            print_line(
                "IME unregistered. Current-user tray/startup were processed unless \
                 explicitly skipped. User data is retained.",
            );
            Ok(())
        }
        ManageAction::Install | ManageAction::Update => {
            let manifest = manifest.expect("verified above");
            let stamp = &sha256_file(&package_root.join("SHA256SUMS.json"))?[..16];
            let version_root =
                assert_child(&install_root, &install_root.join("versions").join(stamp))?;
            if version_root.join("SHA256SUMS.json").is_file() {
                // 同じ配布の再導入では、使用中の DLL を上書きしない。
                test_package(&version_root)?;
                if sha256_file(&version_root.join("SHA256SUMS.json"))?
                    != sha256_file(&package_root.join("SHA256SUMS.json"))?
                {
                    return Err("Existing version folder belongs to a different package.".into());
                }
            } else {
                std::fs::create_dir_all(&version_root)
                    .map_err(|error| format!("{}: {error}", version_root.display()))?;
                for (name, _) in &manifest {
                    let destination = manifest_child(&version_root, name)?;
                    if let Some(parent) = destination.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|error| format!("{}: {error}", parent.display()))?;
                    }
                    std::fs::copy(manifest_child(&package_root, name)?, &destination)
                        .map_err(|error| format!("{}: {error}", destination.display()))?;
                }
                std::fs::copy(
                    package_root.join("SHA256SUMS.json"),
                    version_root.join("SHA256SUMS.json"),
                )
                .map_err(|error| error.to_string())?;
                test_package(&version_root)?;
            }
            let new_exe = version_root.join("meltype-flash.exe");
            if !args.skip_current_user_startup {
                // 新しい補助側で止めることで、旧トレイには明示的な手動終了を求める。
                os.startup_maintenance(&new_exe, "stop-tray")?;
            }
            let mut attempted: Vec<&str> = Vec::new();
            let registered = (|| -> Result<(), String> {
                for arch in ["x64", "x86"] {
                    attempted.push(arch);
                    os.register_server(
                        arch,
                        &version_root.join(format!("tip/{arch}/MeltypeTip.dll")),
                        false,
                    )?;
                }
                let new_state = serde_json::json!({
                    "x64": version_root.join("tip/x64/MeltypeTip.dll").display().to_string(),
                    "x86": version_root.join("tip/x86/MeltypeTip.dll").display().to_string(),
                    "package": version_root.display().to_string(),
                    "startupProtocol": 1,
                });
                write_install_state(&state_path, &new_state)
            })();
            if let Err(failure) = registered {
                // 触った側だけ旧登録へ戻す。旧 DLL が無ければ新しい登録を外す。
                for arch in attempted {
                    let previous = old
                        .iter()
                        .find(|(name, _)| *name == arch)
                        .and_then(|(_, server)| server.clone());
                    let rollback = match previous {
                        Some(dll) if dll.is_file() => os.register_server(arch, &dll, false),
                        _ => os.register_server(
                            arch,
                            &version_root.join(format!("tip/{arch}/MeltypeTip.dll")),
                            true,
                        ),
                    };
                    if let Err(error) = rollback {
                        warn_line(&format!("Rollback {arch} failed: {error}"));
                    }
                }
                return Err(failure);
            }
            if !args.skip_current_user_startup {
                match os.startup_maintenance(&new_exe, "rebind") {
                    Ok(enabled) => print_line(&format!(
                        "Current-user startup enabled: {}",
                        if enabled { "True" } else { "False" }
                    )),
                    Err(error) => {
                        return Err(format!(
                            "IME installation completed, but current-user startup was not \
                             updated: {error}. Old version files were retained; retry the \
                             startup helper from the new folder."
                        ));
                    }
                }
            }
            if let Err(error) = os.set_start_menu_shortcut(&new_exe) {
                warn_line(&format!(
                    "Could not create the Start menu shortcut: {error}"
                ));
            }
            print_line(&format!(
                "Installed: {}. Select Meltype-FLASH in Windows language settings; \
                 restart open applications.",
                version_root.display()
            ));
            print_line(&format!("Start tray: & '{}' --tray", new_exe.display()));
            Ok(())
        }
        ManageAction::Inspect => unreachable!("returned above"),
    }
}

// ---- 実 OS 境界 (Windows) ----

#[cfg(windows)]
mod win32 {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    pub(super) fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }
    pub(super) fn wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }
    pub(super) fn os_error(code: u32) -> String {
        std::io::Error::from_raw_os_error(code as i32).to_string()
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub(super) fn GetStdHandle(kind: u32) -> *mut c_void;
        pub(super) fn AttachConsole(process_id: u32) -> i32;
        pub(super) fn GetWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
        pub(super) fn ExpandEnvironmentStringsW(
            source: *const u16,
            destination: *mut u16,
            size: u32,
        ) -> u32;
        pub(super) fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        pub(super) fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
        pub(super) fn CloseHandle(handle: *mut c_void) -> i32;
    }
    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub(super) fn RegOpenKeyExW(
            key: *mut c_void,
            sub_key: *const u16,
            options: u32,
            access: u32,
            result: *mut *mut c_void,
        ) -> u32;
        pub(super) fn RegCreateKeyExW(
            key: *mut c_void,
            sub_key: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            access: u32,
            security: *const c_void,
            result: *mut *mut c_void,
            disposition: *mut u32,
        ) -> u32;
        pub(super) fn RegQueryValueExW(
            key: *mut c_void,
            value_name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> u32;
        pub(super) fn RegSetValueExW(
            key: *mut c_void,
            value_name: *const u16,
            reserved: u32,
            kind: u32,
            data: *const u8,
            size: u32,
        ) -> u32;
        pub(super) fn RegDeleteTreeW(key: *mut c_void, sub_key: *const u16) -> u32;
        pub(super) fn RegCloseKey(key: *mut c_void) -> u32;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        pub(super) fn IsUserAnAdmin() -> i32;
        pub(super) fn SHGetKnownFolderPath(
            id: *const Guid,
            flags: u32,
            token: *mut c_void,
            path: *mut *mut u16,
        ) -> i32;
        pub(super) fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        pub(super) fn CoTaskMemFree(memory: *mut c_void);
        pub(super) fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        pub(super) fn CoUninitialize();
        pub(super) fn CoCreateInstance(
            class: *const Guid,
            outer: *mut c_void,
            context: u32,
            interface: *const Guid,
            result: *mut *mut c_void,
        ) -> i32;
    }

    #[repr(C)]
    #[allow(dead_code)]
    pub(super) struct Guid {
        pub data1: u32,
        pub data2: u16,
        pub data3: u16,
        pub data4: [u8; 8],
    }
    impl Guid {
        pub(super) const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
            Self {
                data1,
                data2,
                data3,
                data4,
            }
        }
    }

    #[repr(C)]
    #[allow(dead_code)]
    pub(super) struct ShellExecuteInfo {
        pub size: u32,
        pub mask: u32,
        pub window: *mut c_void,
        pub verb: *const u16,
        pub file: *const u16,
        pub parameters: *const u16,
        pub directory: *const u16,
        pub show: i32,
        pub instance: *mut c_void,
        pub id_list: *mut c_void,
        pub class: *const u16,
        pub class_key: *mut c_void,
        pub hot_key: u32,
        pub icon: *mut c_void,
        pub process: *mut c_void,
    }

    pub(super) const HKLM: *mut c_void = 0x8000_0002usize as *mut c_void;
    pub(super) const KEY_READ: u32 = 0x2_0019;
    pub(super) const KEY_SET_VALUE: u32 = 0x0002;
    pub(super) const KEY_ALL_ACCESS: u32 = 0xF_003F;
    pub(super) const KEY_WOW64_64: u32 = 0x0100;
    pub(super) const KEY_WOW64_32: u32 = 0x0200;
    pub(super) const ERROR_FILE_NOT_FOUND: u32 = 2;
    pub(super) const ERROR_PATH_NOT_FOUND: u32 = 3;
    pub(super) const ERROR_MORE_DATA: u32 = 234;

    pub(super) struct RegKey(pub *mut c_void);
    impl Drop for RegKey {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    /// 文字列値を読む。キーが無ければ None。%変数% は展開する。
    pub(super) fn registry_string(
        view: u32,
        sub_key: &str,
        value_name: Option<&str>,
    ) -> Result<Option<String>, String> {
        unsafe {
            let mut raw = std::ptr::null_mut();
            let code = RegOpenKeyExW(HKLM, wide(sub_key).as_ptr(), 0, KEY_READ | view, &mut raw);
            if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
                return Ok(None);
            }
            if code != 0 {
                return Err(os_error(code));
            }
            let key = RegKey(raw);
            let name = value_name.map(wide);
            let name_ptr = name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr());
            let mut kind = 0u32;
            let mut size = 0u32;
            let code = RegQueryValueExW(
                key.0,
                name_ptr,
                std::ptr::null_mut(),
                &mut kind,
                std::ptr::null_mut(),
                &mut size,
            );
            if code == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if code != 0 && code != ERROR_MORE_DATA {
                return Err(os_error(code));
            }
            // REG_SZ / REG_EXPAND_SZ 以外は旧版の [string] 変換に合わせず拒否する。
            if kind != 1 && kind != 2 {
                return Err(format!("Registry value is not a string: {sub_key}"));
            }
            let mut bytes = vec![0u8; size as usize];
            let code = RegQueryValueExW(
                key.0,
                name_ptr,
                std::ptr::null_mut(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut size,
            );
            if code != 0 {
                return Err(os_error(code));
            }
            bytes.truncate(size as usize);
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let text = OsString::from_wide(&units)
                .to_string_lossy()
                .trim_end_matches('\0')
                .to_owned();
            if kind == 2 {
                let source = wide(&text);
                let needed = ExpandEnvironmentStringsW(source.as_ptr(), std::ptr::null_mut(), 0);
                if needed > 0 {
                    let mut expanded = vec![0u16; needed as usize];
                    let written =
                        ExpandEnvironmentStringsW(source.as_ptr(), expanded.as_mut_ptr(), needed);
                    if written > 0 && written <= needed {
                        expanded.truncate((written - 1) as usize);
                        return Ok(Some(
                            OsString::from_wide(&expanded)
                                .to_string_lossy()
                                .into_owned(),
                        ));
                    }
                }
            }
            Ok(Some(text))
        }
    }

    pub(super) fn program_files_dir() -> Result<PathBuf, String> {
        registry_string(
            KEY_WOW64_64,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion",
            Some("ProgramFilesDir"),
        )?
        .map(PathBuf::from)
        .ok_or_else(|| "ProgramFilesDir registry value is missing".to_owned())
    }

    pub(super) fn windows_dir() -> Result<PathBuf, String> {
        let mut buffer = vec![0u16; 32768];
        let count =
            unsafe { GetWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if count == 0 || count >= buffer.len() {
            return Err("Windows folder is unavailable".into());
        }
        Ok(PathBuf::from(OsString::from_wide(&buffer[..count])))
    }

    /// FOLDERID_CommonPrograms / FOLDERID_Programs。
    pub(super) fn known_folder(common: bool) -> Result<PathBuf, String> {
        let id = if common {
            Guid::new(
                0x0139_d44e,
                0x6afe,
                0x49f2,
                [0x86, 0x90, 0x3d, 0xaf, 0xca, 0xe6, 0xff, 0xb8],
            )
        } else {
            Guid::new(
                0xa77f_5d77,
                0x2e2b,
                0x44c3,
                [0xa6, 0xa2, 0xab, 0xa6, 0x01, 0x05, 0x4a, 0x51],
            )
        };
        unsafe {
            let mut raw: *mut u16 = std::ptr::null_mut();
            let result = SHGetKnownFolderPath(&id, 0, std::ptr::null_mut(), &mut raw);
            if result < 0 || raw.is_null() {
                return Err(format!("Start menu folder is unavailable: {result:#x}"));
            }
            let mut length = 0;
            while *raw.add(length) != 0 {
                length += 1;
            }
            let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, length)));
            CoTaskMemFree(raw.cast());
            Ok(path)
        }
    }

    // IShellLinkW / IPersistFile の vtable。使うメソッドだけ型を付ける。
    type QueryInterfaceFn =
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
    type SetTextFn = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;

    #[repr(C)]
    struct ShellLinkVtable {
        query_interface: QueryInterfaceFn,
        _add_ref: *const c_void,
        release: ReleaseFn,
        _get_path: *const c_void,
        _get_id_list: *const c_void,
        _set_id_list: *const c_void,
        _get_description: *const c_void,
        set_description: SetTextFn,
        _get_working_directory: *const c_void,
        set_working_directory: SetTextFn,
        _get_arguments: *const c_void,
        _set_arguments: *const c_void,
        _get_hotkey: *const c_void,
        _set_hotkey: *const c_void,
        _get_show_cmd: *const c_void,
        _set_show_cmd: *const c_void,
        _get_icon_location: *const c_void,
        set_icon_location: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
        _set_relative_path: *const c_void,
        _resolve: *const c_void,
        set_path: SetTextFn,
    }

    #[repr(C)]
    struct PersistFileVtable {
        _query_interface: QueryInterfaceFn,
        _add_ref: *const c_void,
        release: ReleaseFn,
        _get_class_id: *const c_void,
        _is_dirty: *const c_void,
        _load: *const c_void,
        save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
        _save_completed: *const c_void,
        _get_cur_file: *const c_void,
    }

    /// 途中で失敗しても COM オブジェクトを Release する。
    struct ReleaseGuard {
        object: *mut c_void,
        release: ReleaseFn,
    }
    impl Drop for ReleaseGuard {
        fn drop(&mut self) {
            unsafe {
                (self.release)(self.object);
            }
        }
    }

    /// WScript.Shell の CreateShortcut 相当を IShellLinkW で行う。
    pub(super) fn create_shortcut(
        link_path: &Path,
        target: &Path,
        working_directory: &Path,
    ) -> Result<(), String> {
        // CLSID_ShellLink / IID_IShellLinkW / IID_IPersistFile。
        let class = Guid::new(
            0x0002_1401,
            0x0000,
            0x0000,
            [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        );
        let shell_link = Guid::new(
            0x0002_14f9,
            0x0000,
            0x0000,
            [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        );
        let persist_file = Guid::new(
            0x0000_010b,
            0x0000,
            0x0000,
            [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        );
        unsafe {
            // COINIT_APARTMENTTHREADED。既に初期化済み (S_FALSE / 変更不可) でも進める。
            let initialized = CoInitializeEx(std::ptr::null_mut(), 2);
            let result = (|| -> Result<(), String> {
                let mut object: *mut c_void = std::ptr::null_mut();
                // CLSCTX_INPROC_SERVER = 1。
                let code =
                    CoCreateInstance(&class, std::ptr::null_mut(), 1, &shell_link, &mut object);
                if code < 0 || object.is_null() {
                    return Err(format!("Cannot create shortcut object: {code:#x}"));
                }
                let vtable = &**(object as *const *const ShellLinkVtable);
                let _guard = ReleaseGuard {
                    object,
                    release: vtable.release,
                };
                let check = |code: i32, what: &str| -> Result<(), String> {
                    if code < 0 {
                        Err(format!("Cannot set shortcut {what}: {code:#x}"))
                    } else {
                        Ok(())
                    }
                };
                check(
                    (vtable.set_path)(object, wide_path(target).as_ptr()),
                    "target",
                )?;
                check(
                    (vtable.set_working_directory)(object, wide_path(working_directory).as_ptr()),
                    "working directory",
                )?;
                check(
                    (vtable.set_icon_location)(object, wide_path(target).as_ptr(), 0),
                    "icon",
                )?;
                check(
                    (vtable.set_description)(object, wide("Meltype-FLASH").as_ptr()),
                    "description",
                )?;
                let mut persist: *mut c_void = std::ptr::null_mut();
                let code = (vtable.query_interface)(object, &persist_file, &mut persist);
                if code < 0 || persist.is_null() {
                    return Err(format!("Cannot save shortcut: {code:#x}"));
                }
                let persist_vtable = &**(persist as *const *const PersistFileVtable);
                let _persist_guard = ReleaseGuard {
                    object: persist,
                    release: persist_vtable.release,
                };
                // IPersistFile::Save(パス, TRUE)
                let code = (persist_vtable.save)(persist, wide_path(link_path).as_ptr(), 1);
                if code < 0 {
                    return Err(format!("Cannot save shortcut: {code:#x}"));
                }
                Ok(())
            })();
            if initialized >= 0 {
                CoUninitialize();
            }
            result
        }
    }

    /// App Paths へ実行ファイルの場所を登録する (64 ビットビュー)。
    pub(super) fn set_app_path(exe: &Path) -> Result<(), String> {
        unsafe {
            let mut raw = std::ptr::null_mut();
            let code = RegCreateKeyExW(
                HKLM,
                wide("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\Meltype-FLASH.exe")
                    .as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE | KEY_WOW64_64,
                std::ptr::null(),
                &mut raw,
                std::ptr::null_mut(),
            );
            if code != 0 {
                return Err(os_error(code));
            }
            let key = RegKey(raw);
            let bytes: Vec<u8> = wide_path(exe)
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect();
            let code = RegSetValueExW(
                key.0,
                std::ptr::null(),
                0,
                1,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
            if code != 0 {
                return Err(os_error(code));
            }
            Ok(())
        }
    }

    pub(super) fn remove_app_path() -> Result<(), String> {
        unsafe {
            let mut raw = std::ptr::null_mut();
            let code = RegOpenKeyExW(
                HKLM,
                wide("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths").as_ptr(),
                0,
                KEY_ALL_ACCESS | KEY_WOW64_64,
                &mut raw,
            );
            if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
                return Ok(());
            }
            if code != 0 {
                return Err(os_error(code));
            }
            let key = RegKey(raw);
            let code = RegDeleteTreeW(key.0, wide("Meltype-FLASH.exe").as_ptr());
            if code != 0 && code != ERROR_FILE_NOT_FOUND && code != ERROR_PATH_NOT_FOUND {
                return Err(os_error(code));
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
impl ManageOs for RealOs {
    fn install_root(&self) -> Result<PathBuf, String> {
        Ok(normalize_absolute(
            &win32::program_files_dir()?.join("Meltype-flash"),
        ))
    }
    fn installed_root(&self) -> Result<PathBuf, String> {
        Ok(win32::program_files_dir()?.join("Meltype-FLASH"))
    }
    fn is_administrator(&self) -> bool {
        unsafe { win32::IsUserAnAdmin() != 0 }
    }
    fn registered_server(&self, arch: &str) -> Result<Option<PathBuf>, String> {
        let view = if arch == "x64" {
            win32::KEY_WOW64_64
        } else {
            win32::KEY_WOW64_32
        };
        let sub_key = format!("SOFTWARE\\Classes\\CLSID\\{CLSID_TEXT}\\InprocServer32");
        Ok(win32::registry_string(view, &sub_key, None)?.map(PathBuf::from))
    }
    fn register_server(&self, arch: &str, dll: &Path, remove: bool) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        let windows = win32::windows_dir()?;
        // 設定アプリは x64。x86 DLL は SysWOW64 の regsvr32 で登録する。
        let exe = if arch == "x64" {
            windows.join("System32/regsvr32.exe")
        } else {
            windows.join("SysWOW64/regsvr32.exe")
        };
        let mut command = std::process::Command::new(&exe);
        command.arg("/s");
        if remove {
            command.arg("/u");
        }
        let status = command
            .arg(dll)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status()
            .map_err(|error| format!("{}: {error}", exe.display()))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "regsvr32 {arch} failed: {}",
                status.code().unwrap_or(-1)
            ))
        }
    }
    fn startup_maintenance(&self, exe: &Path, operation: &str) -> Result<bool, String> {
        startup_maintenance(exe, operation)
    }
    fn set_start_menu_shortcut(&self, exe: &Path) -> Result<(), String> {
        let shortcut = win32::known_folder(true)?.join("Meltype-FLASH.lnk");
        win32::create_shortcut(
            &shortcut,
            exe,
            exe.parent().unwrap_or_else(|| Path::new(".")),
        )?;
        win32::set_app_path(exe)?;
        print_line(&format!("Start menu shortcut: {}", shortcut.display()));
        Ok(())
    }
    fn remove_start_menu_shortcut(&self) -> Result<(), String> {
        let shortcut = win32::known_folder(true)?.join("Meltype-FLASH.lnk");
        if shortcut.exists() {
            std::fs::remove_file(&shortcut)
                .map_err(|error| format!("{}: {error}", shortcut.display()))?;
        }
        win32::remove_app_path()
    }
    fn elevate_update(&self, run_id: &str) -> Result<i32, String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let verb = win32::wide("runas");
        let file = win32::wide_path(&exe);
        let parameters = win32::wide(&format!("--update-windows Apply --run-id {run_id}"));
        let mut info = win32::ShellExecuteInfo {
            size: std::mem::size_of::<win32::ShellExecuteInfo>() as u32,
            mask: 0x40, // SEE_MASK_NOCLOSEPROCESS
            window: std::ptr::null_mut(),
            verb: verb.as_ptr(),
            file: file.as_ptr(),
            parameters: parameters.as_ptr(),
            directory: std::ptr::null(),
            show: 0, // SW_HIDE。経過は更新ログに残る。
            instance: std::ptr::null_mut(),
            id_list: std::ptr::null_mut(),
            class: std::ptr::null(),
            class_key: std::ptr::null_mut(),
            hot_key: 0,
            icon: std::ptr::null_mut(),
            process: std::ptr::null_mut(),
        };
        unsafe {
            if win32::ShellExecuteExW(&mut info) == 0 || info.process.is_null() {
                return Err(format!(
                    "Elevated updater could not start: {}",
                    std::io::Error::last_os_error()
                ));
            }
            win32::WaitForSingleObject(info.process, u32::MAX);
            let mut code = 1u32;
            win32::GetExitCodeProcess(info.process, &mut code);
            win32::CloseHandle(info.process);
            Ok(code as i32)
        }
    }
    fn start_tray(&self, exe: &Path) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(exe)
            .arg("--tray")
            .creation_flags(0x0800_0000)
            .spawn()
            .map_err(|error| format!("{}: {error}", exe.display()))?;
        Ok(())
    }
}

#[cfg(not(windows))]
impl ManageOs for RealOs {
    fn install_root(&self) -> Result<PathBuf, String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn installed_root(&self) -> Result<PathBuf, String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn is_administrator(&self) -> bool {
        false
    }
    fn registered_server(&self, _arch: &str) -> Result<Option<PathBuf>, String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn register_server(&self, _arch: &str, _dll: &Path, _remove: bool) -> Result<(), String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn startup_maintenance(&self, exe: &Path, operation: &str) -> Result<bool, String> {
        startup_maintenance(exe, operation)
    }
    fn set_start_menu_shortcut(&self, _exe: &Path) -> Result<(), String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn remove_start_menu_shortcut(&self) -> Result<(), String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn elevate_update(&self, _run_id: &str) -> Result<i32, String> {
        Err("Windowsでのみ実行できます".into())
    }
    fn start_tray(&self, _exe: &Path) -> Result<(), String> {
        Err("Windowsでのみ実行できます".into())
    }
}

/// 旧 Invoke-StartupMaintenance。結果 JSON の protocol / ok / enabled を確かめる。
fn startup_maintenance(exe: &Path, operation: &str) -> Result<bool, String> {
    if !exe.is_file() {
        return Err(format!("Startup helper missing: {}", exe.display()));
    }
    let report = tempfile::Builder::new()
        .prefix("meltype-startup-")
        .suffix(".json")
        .tempfile()
        .map_err(|error| error.to_string())?
        .into_temp_path();
    let mut command = std::process::Command::new(exe);
    command
        .args(["--startup-action", operation, "--startup-result"])
        .arg(&report)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{}: {error}", exe.display()))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(
                    "Startup helper timed out; no further installation steps were attempted."
                        .into(),
                );
            }
            None => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    };
    let text = std::fs::read_to_string(&report)
        .map_err(|error| format!("Startup maintenance failed: {error}"))?;
    let result: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("Startup maintenance failed: {error}"))?;
    let enabled = result["enabled"].as_bool();
    if !status.success()
        || result["protocol"] != serde_json::json!(1)
        || result["ok"] != serde_json::Value::Bool(true)
        || enabled.is_none()
    {
        let detail = result["error"].as_str().unwrap_or_default();
        return Err(format!("Startup maintenance failed: {detail}"));
    }
    Ok(enabled.unwrap_or(false))
}

// ---- 入口。GUI を出す前に隠しコマンドを処理する ----

#[derive(Clone, Copy, Default)]
pub(crate) struct PortableState {
    pub keyboard: bool,
    pub tray: bool,
}

static PORTABLE: OnceLock<PortableState> = OnceLock::new();

pub(crate) fn portable_state() -> PortableState {
    PORTABLE.get().copied().unwrap_or_default()
}

/// GUI サブシステムでも、親コンソールがあればそこへ出力する。
/// リダイレクト済みの標準出力・標準エラーはそのまま使う。
#[cfg(windows)]
fn attach_parent_console() {
    unsafe {
        let invalid = |handle: *mut std::ffi::c_void| handle.is_null() || handle as isize == -1;
        // STD_OUTPUT_HANDLE = -11、STD_ERROR_HANDLE = -12。
        if invalid(win32::GetStdHandle((-11i32) as u32))
            && invalid(win32::GetStdHandle((-12i32) as u32))
        {
            // ATTACH_PARENT_PROCESS = -1。
            win32::AttachConsole(u32::MAX);
        }
    }
}

/// 隠しコマンドなら終了コードを返し、ポータブル起動なら状態を残して
/// 通常の GUI 起動へ進む (None)。引数が違えば終了コード 2。
#[cfg(windows)]
pub(crate) fn command_line(args: &[OsString]) -> Option<i32> {
    let command = match parse_hidden(args) {
        Ok(Some(command)) => command,
        Ok(None) => return None,
        Err(usage) => {
            attach_parent_console();
            let _ = writeln!(std::io::stderr().lock(), "{usage}");
            return Some(2);
        }
    };
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned))
        .unwrap_or_else(|| PathBuf::from("."));
    match command {
        HiddenCommand::Manage(manage) => {
            attach_parent_console();
            match run_manage(&manage, &RealOs, &exe_dir) {
                Ok(()) => Some(0),
                Err(error) => {
                    let _ = writeln!(std::io::stderr().lock(), "{error}");
                    log_error(&error);
                    Some(1)
                }
            }
        }
        HiddenCommand::Update(update) => {
            attach_parent_console();
            match crate::windows_update::run_update(&update, &RealOs, &exe_dir) {
                Ok(()) => Some(0),
                Err(error) => {
                    let _ = writeln!(std::io::stderr().lock(), "{error}");
                    log_error(&error);
                    Some(1)
                }
            }
        }
        HiddenCommand::Portable(portable) => {
            if portable.install_shortcut {
                attach_parent_console();
                let exe = exe_dir.join("meltype-flash.exe");
                let result = win32::known_folder(false).and_then(|programs| {
                    win32::create_shortcut(&programs.join("Meltype-FLASH.lnk"), &exe, &exe_dir)
                });
                match result {
                    Ok(()) => print_line("Registered Meltype-FLASH in the Start menu."),
                    Err(error) => {
                        let _ = writeln!(std::io::stderr().lock(), "{error}");
                        return Some(1);
                    }
                }
            }
            // 旧 Start-Portable.ps1 と同じく、保存先は配布内 data に固定する。
            let data = exe_dir.join("data");
            if let Err(error) = std::fs::create_dir_all(&data) {
                let _ = writeln!(std::io::stderr().lock(), "{}: {error}", data.display());
                return Some(1);
            }
            std::env::set_var("MELTYPE_FLASH_DATA_DIR", &data);
            let _ = PORTABLE.set(PortableState {
                keyboard: !portable.settings_only,
                tray: portable.tray,
            });
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    fn args(texts: &[&str]) -> Vec<OsString> {
        texts.iter().map(OsString::from).collect()
    }

    #[test]
    fn hidden_commands_parse_and_reject_unknown_arguments() {
        match parse_hidden(&args(&[
            "--manage-windows",
            "install",
            "--package",
            "C:/pkg",
            "--replace-existing",
            "--what-if",
        ]))
        .unwrap()
        {
            Some(HiddenCommand::Manage(parsed)) => {
                assert_eq!(parsed.action, ManageAction::Install);
                assert_eq!(parsed.package.as_deref(), Some(Path::new("C:/pkg")));
                assert!(parsed.replace_existing && parsed.what_if);
                assert!(!parsed.skip_current_user_startup);
            }
            _ => panic!("manage command must parse"),
        }
        match parse_hidden(&args(&[
            "--update-windows",
            "Apply",
            "--run-id",
            &"a".repeat(32),
        ]))
        .unwrap()
        {
            Some(HiddenCommand::Update(parsed)) => assert_eq!(parsed.action, UpdateAction::Apply),
            _ => panic!("update command must parse"),
        }
        // 旧 -RunId と同じく大文字や短い ID は拒否する。
        assert!(parse_hidden(&args(&[
            "--update-windows",
            "Apply",
            "--run-id",
            &"A".repeat(32)
        ]))
        .is_err());
        assert!(parse_hidden(&args(&["--manage-windows", "Bogus"])).is_err());
        assert!(parse_hidden(&args(&["--manage-windows", "Install", "--bogus"])).is_err());
        assert!(parse_hidden(&args(&["--start-portable", "--bogus"])).is_err());
        match parse_hidden(&args(&["--start-portable", "--tray", "--install-shortcut"])).unwrap() {
            Some(HiddenCommand::Portable(parsed)) => {
                assert!(parsed.tray && parsed.install_shortcut && !parsed.settings_only);
            }
            _ => panic!("portable command must parse"),
        }
        assert!(parse_hidden(&args(&["--tray"])).unwrap().is_none());
        assert!(parse_hidden(&[]).unwrap().is_none());
    }

    #[test]
    fn guid_bytes_match_the_dll_layout() {
        assert_eq!(
            &guid_bytes(CLSID_TEXT)[..8],
            &[0xf6, 0xba, 0x40, 0xc5, 0xb1, 0x88, 0x30, 0x5b]
        );
    }

    /// 配布フォルダーの固定具。DLL には識別子バイト列を入れる。
    fn make_package(root: &Path, label: &str) -> PathBuf {
        let folder = root.join(label);
        let mut manifest = serde_json::Map::new();
        for name in REQUIRED_ENTRIES {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut bytes = format!("{label}:{name}").into_bytes();
            if name.ends_with("MeltypeTip.dll") {
                bytes.extend_from_slice(&guid_bytes(CLSID_TEXT));
                bytes.extend_from_slice(&guid_bytes(PROFILE_TEXT));
            }
            std::fs::write(&path, &bytes).unwrap();
            manifest.insert(
                name.to_owned(),
                serde_json::Value::String(sha256_file(&path).unwrap()),
            );
        }
        std::fs::write(
            folder.join("SHA256SUMS.json"),
            serde_json::to_string(&serde_json::Value::Object(manifest)).unwrap(),
        )
        .unwrap();
        folder
    }

    #[derive(Default)]
    struct FakeInner {
        registration: HashMap<String, PathBuf>,
        calls: Vec<String>,
        enabled: bool,
        startup_exe: Option<PathBuf>,
        fail_arch: String,
        fail_startup: bool,
        fail_stop: bool,
    }

    struct FakeOs {
        install_root: PathBuf,
        inner: RefCell<FakeInner>,
    }

    impl FakeOs {
        fn new(install_root: PathBuf) -> Self {
            Self {
                install_root,
                inner: RefCell::new(FakeInner::default()),
            }
        }
        fn calls(&self) -> Vec<String> {
            self.inner.borrow().calls.clone()
        }
    }

    impl ManageOs for FakeOs {
        fn install_root(&self) -> Result<PathBuf, String> {
            Ok(self.install_root.clone())
        }
        fn installed_root(&self) -> Result<PathBuf, String> {
            Ok(self.install_root.clone())
        }
        fn is_administrator(&self) -> bool {
            true
        }
        fn assert_administrator(&self) -> Result<(), String> {
            self.inner.borrow_mut().calls.push("admin".into());
            Ok(())
        }
        fn registered_server(&self, arch: &str) -> Result<Option<PathBuf>, String> {
            Ok(self.inner.borrow().registration.get(arch).cloned())
        }
        fn register_server(&self, arch: &str, dll: &Path, remove: bool) -> Result<(), String> {
            let mut inner = self.inner.borrow_mut();
            inner.calls.push(format!("register:{arch}:{remove}"));
            if remove {
                inner.registration.remove(arch);
                Ok(())
            } else {
                inner.registration.insert(arch.to_owned(), dll.to_owned());
                if inner.fail_arch == arch {
                    inner.fail_arch.clear();
                    Err("controlled registration failure".into())
                } else {
                    Ok(())
                }
            }
        }
        fn startup_maintenance(&self, exe: &Path, operation: &str) -> Result<bool, String> {
            let mut inner = self.inner.borrow_mut();
            inner.calls.push(format!("startup:{operation}"));
            if inner.fail_stop && operation == "stop-tray" {
                return Err("controlled stop failure".into());
            }
            if inner.fail_startup && operation != "stop-tray" {
                return Err("controlled startup failure".into());
            }
            if operation == "disable" {
                inner.enabled = false;
            } else if inner.enabled {
                inner.startup_exe = Some(exe.to_owned());
            }
            Ok(inner.enabled)
        }
        fn set_start_menu_shortcut(&self, _exe: &Path) -> Result<(), String> {
            self.inner.borrow_mut().calls.push("shortcut:set".into());
            Ok(())
        }
        fn remove_start_menu_shortcut(&self) -> Result<(), String> {
            self.inner.borrow_mut().calls.push("shortcut:remove".into());
            Ok(())
        }
        fn elevate_update(&self, _run_id: &str) -> Result<i32, String> {
            Err("not used".into())
        }
        fn start_tray(&self, _exe: &Path) -> Result<(), String> {
            Err("not used".into())
        }
    }

    fn manage(action: ManageAction, package: &Path) -> ManageArgs {
        ManageArgs {
            action,
            package: Some(package.to_owned()),
            replace_existing: false,
            skip_current_user_startup: false,
            what_if: false,
        }
    }

    fn receipt(os: &FakeOs) -> serde_json::Value {
        read_install_state(&os.install_root.join("installed.json"))
            .unwrap()
            .unwrap()
    }

    // 旧 Test-WindowsLifecycle.ps1 の全シナリオを移したもの。
    // OS 登録・昇格・起動プロセスの境界だけを偽物にし、実 IME は触らない。
    #[test]
    fn lifecycle_install_update_rollback_and_uninstall() {
        let root = tempfile::tempdir().unwrap();
        let one = make_package(root.path(), "one");
        let two = make_package(root.path(), "two");
        let three = make_package(root.path(), "three");
        let data = root.path().join("user-data.json");
        std::fs::write(&data, "keep learning and settings").unwrap();
        let os = FakeOs::new(root.path().join("installed"));

        let mut what_if = manage(ManageAction::Install, &one);
        what_if.what_if = true;
        run_manage(&what_if, &os, root.path()).unwrap();
        assert!(
            !os.install_root.exists(),
            "WhatIf created an install folder"
        );
        assert!(
            os.calls().is_empty(),
            "WhatIf reached a mutating OS boundary"
        );

        run_manage(&manage(ManageAction::Install, &one), &os, root.path()).unwrap();
        assert!(!os.inner.borrow().enabled, "opted-out startup was enabled");
        let first = receipt(&os);
        assert!(Path::new(first["x64"].as_str().unwrap()).is_file());

        os.inner.borrow_mut().enabled = true;
        run_manage(&manage(ManageAction::Update, &two), &os, root.path()).unwrap();
        let second = receipt(&os);
        assert_ne!(first["package"], second["package"]);
        assert_eq!(
            os.inner.borrow().startup_exe.as_deref(),
            Some(
                Path::new(second["package"].as_str().unwrap())
                    .join("meltype-flash.exe")
                    .as_path()
            )
        );
        assert!(
            Path::new(first["x64"].as_str().unwrap()).is_file(),
            "old DLL removed"
        );
        // 同じ配布の再更新は使用中 DLL を上書きせず成功する。
        run_manage(&manage(ManageAction::Update, &two), &os, root.path()).unwrap();

        let before = std::fs::read_to_string(os.install_root.join("installed.json")).unwrap();
        os.inner.borrow_mut().fail_stop = true;
        let error =
            run_manage(&manage(ManageAction::Update, &three), &os, root.path()).unwrap_err();
        assert!(error.contains("controlled stop failure"), "{error}");
        assert_eq!(
            std::fs::read_to_string(os.install_root.join("installed.json")).unwrap(),
            before
        );
        assert_eq!(
            os.inner.borrow().registration["x64"].as_os_str(),
            second["x64"].as_str().unwrap()
        );
        os.inner.borrow_mut().fail_stop = false;

        let error =
            run_manage(&manage(ManageAction::Cleanup, &three), &os, root.path()).unwrap_err();
        assert!(error.contains("Uninstall must complete"), "{error}");

        os.inner.borrow_mut().fail_arch = "x86".into();
        let error =
            run_manage(&manage(ManageAction::Update, &three), &os, root.path()).unwrap_err();
        assert!(error.contains("controlled registration failure"), "{error}");
        assert_eq!(
            std::fs::read_to_string(os.install_root.join("installed.json")).unwrap(),
            before
        );
        {
            let inner = os.inner.borrow();
            assert_eq!(
                inner.registration["x64"].as_os_str(),
                second["x64"].as_str().unwrap()
            );
            assert_eq!(
                inner.registration["x86"].as_os_str(),
                second["x86"].as_str().unwrap()
            );
        }

        os.inner.borrow_mut().fail_startup = true;
        let error =
            run_manage(&manage(ManageAction::Update, &three), &os, root.path()).unwrap_err();
        assert!(error.contains("installation completed"), "{error}");
        assert!(error.contains("startup was not updated"), "{error}");
        let third = receipt(&os);
        assert_ne!(third["package"], second["package"]);
        assert_eq!(
            os.inner.borrow().registration["x64"].as_os_str(),
            third["x64"].as_str().unwrap()
        );
        assert!(Path::new(second["x64"].as_str().unwrap()).is_file());
        os.inner.borrow_mut().fail_startup = false;
        run_manage(&manage(ManageAction::Update, &three), &os, root.path()).unwrap();

        let startup_calls = os
            .calls()
            .iter()
            .filter(|call| call.starts_with("startup:"))
            .count();
        os.inner
            .borrow_mut()
            .registration
            .insert("x86".into(), root.path().join("externally-registered.dll"));
        let error =
            run_manage(&manage(ManageAction::Uninstall, &three), &os, root.path()).unwrap_err();
        assert!(error.contains("Registration changed externally"), "{error}");
        assert_eq!(
            os.calls()
                .iter()
                .filter(|call| call.starts_with("startup:"))
                .count(),
            startup_calls,
            "ownership failure changed startup"
        );
        os.inner
            .borrow_mut()
            .registration
            .insert("x86".into(), PathBuf::from(third["x86"].as_str().unwrap()));
        os.inner.borrow_mut().fail_startup = true;
        let error =
            run_manage(&manage(ManageAction::Uninstall, &three), &os, root.path()).unwrap_err();
        assert!(error.contains("controlled startup failure"), "{error}");
        assert_eq!(
            os.inner.borrow().registration["x64"].as_os_str(),
            third["x64"].as_str().unwrap(),
            "startup failure should stop before unregistering"
        );
        os.inner.borrow_mut().fail_startup = false;
        os.inner.borrow_mut().calls.clear();
        let unlisted = Path::new(third["package"].as_str().unwrap()).join("my-notes.txt");
        std::fs::write(&unlisted, "preserve unlisted file").unwrap();
        run_manage(&manage(ManageAction::Uninstall, &three), &os, root.path()).unwrap();
        assert!(!Path::new(third["x64"].as_str().unwrap()).exists());
        assert_eq!(
            std::fs::read_to_string(&unlisted).unwrap(),
            "preserve unlisted file"
        );
        run_manage(&manage(ManageAction::Cleanup, &three), &os, root.path()).unwrap();
        assert!(unlisted.is_file(), "Cleanup removed unlisted file");
        {
            let inner = os.inner.borrow();
            assert!(!inner.enabled && inner.registration.is_empty());
        }
        assert_eq!(
            os.calls().join(","),
            "admin,startup:stop-tray,startup:disable,register:x64:true,\
             register:x86:true,shortcut:remove,admin,shortcut:remove"
        );
        assert_eq!(
            std::fs::read_to_string(&data).unwrap(),
            "keep learning and settings"
        );

        // 変更された導入ファイルがあると Cleanup は止まり、消さない。
        let bad_folder = os.install_root.join("versions/modified");
        std::fs::create_dir_all(&bad_folder).unwrap();
        let bad_file = bad_folder.join("owned.txt");
        std::fs::write(&bad_file, "original").unwrap();
        let digest = sha256_file(&bad_file).unwrap();
        let bad_manifest = bad_folder.join("SHA256SUMS.json");
        std::fs::write(&bad_manifest, format!("{{\"owned.txt\": \"{digest}\"}}")).unwrap();
        std::fs::write(&bad_file, "user modified").unwrap();
        let error =
            run_manage(&manage(ManageAction::Cleanup, &three), &os, root.path()).unwrap_err();
        assert!(
            error.contains("Modified installed file retained"),
            "{error}"
        );
        assert_eq!(std::fs::read_to_string(&bad_file).unwrap(), "user modified");
        std::fs::write(
            &bad_manifest,
            format!("{{\"../outside.txt\": \"{digest}\"}}"),
        )
        .unwrap();
        let error =
            run_manage(&manage(ManageAction::Cleanup, &three), &os, root.path()).unwrap_err();
        assert!(error.contains("Path leaves root"), "{error}");
        assert!(unlisted.is_file(), "preflight touched unrelated files");
    }

    // 旧 Test-Manage-Windows.ps1 の検査部分 (ロック・状態・改竄) を移したもの。
    #[test]
    fn inspect_rejects_tampering_missing_entries_and_traversal() {
        let root = tempfile::tempdir().unwrap();
        let package = make_package(root.path(), "fixture");
        let os = FakeOs::new(root.path().join("installed"));
        run_manage(&manage(ManageAction::Inspect, &package), &os, root.path()).unwrap();
        let mut what_if = manage(ManageAction::Install, &package);
        what_if.replace_existing = true;
        what_if.what_if = true;
        run_manage(&what_if, &os, root.path()).unwrap();

        std::fs::write(package.join("meltype-rs.exe"), "tampered").unwrap();
        let error =
            run_manage(&manage(ManageAction::Inspect, &package), &os, root.path()).unwrap_err();
        assert!(error.contains("SHA256 mismatch"), "{error}");

        let manifest_path = package.join("SHA256SUMS.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        manifest.as_object_mut().unwrap().remove("meltype-rs.exe");
        std::fs::write(&manifest_path, manifest.to_string()).unwrap();
        let error =
            run_manage(&manage(ManageAction::Inspect, &package), &os, root.path()).unwrap_err();
        assert!(error.contains("Missing manifest entry"), "{error}");

        manifest["meltype-rs.exe"] =
            serde_json::Value::String(sha256_file(&package.join("meltype-rs.exe")).unwrap());
        manifest["../outside.txt"] = serde_json::Value::String("bad".into());
        std::fs::write(&manifest_path, manifest.to_string()).unwrap();
        let error =
            run_manage(&manage(ManageAction::Inspect, &package), &os, root.path()).unwrap_err();
        assert!(error.contains("Path leaves root"), "{error}");
    }

    #[test]
    fn install_lock_and_state_replacement() {
        let root = tempfile::tempdir().unwrap();
        let first = enter_install_lock(root.path()).unwrap();
        let error = enter_install_lock(root.path()).unwrap_err();
        assert!(error.contains("Another installation or update"), "{error}");
        let state_path = root.path().join("installed.json");
        write_install_state(&state_path, &serde_json::json!({"package": "previous"})).unwrap();
        write_install_state(&state_path, &serde_json::json!({"package": "replacement"})).unwrap();
        let state = read_install_state(&state_path).unwrap().unwrap();
        assert_eq!(state["package"], "replacement");
        assert!(std::fs::read(&state_path)
            .unwrap()
            .starts_with(&[0xef, 0xbb, 0xbf]));
        let leftovers = std::fs::read_dir(root.path())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0, "state temporary files leaked");
        drop(first);
        enter_install_lock(root.path()).unwrap();
    }

    #[test]
    fn locked_files_keep_the_manifest_for_cleanup_retry() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("versions/v1");
        std::fs::create_dir_all(&folder).unwrap();
        let mut manifest = serde_json::Map::new();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(folder.join(name), name).unwrap();
            manifest.insert(
                name.to_owned(),
                serde_json::Value::String(sha256_file(&folder.join(name)).unwrap()),
            );
        }
        std::fs::write(
            folder.join("SHA256SUMS.json"),
            serde_json::Value::Object(manifest).to_string(),
        )
        .unwrap();
        let locked = folder.join("a.txt");
        remove_managed_files_with(root.path(), &mut |path| {
            if path == locked {
                Err(std::io::Error::from_raw_os_error(32))
            } else if path.is_dir() {
                std::fs::remove_dir(path)
            } else {
                std::fs::remove_file(path)
            }
        })
        .unwrap();
        assert!(locked.is_file(), "locked file was unexpectedly removed");
        assert!(
            folder.join("SHA256SUMS.json").is_file(),
            "retry manifest was removed"
        );
        assert!(!folder.join("b.txt").exists());
        remove_managed_files(root.path()).unwrap();
        assert!(
            !locked.exists(),
            "Cleanup did not remove previously locked file"
        );
    }

    #[test]
    fn foreign_registration_needs_replace_existing() {
        let root = tempfile::tempdir().unwrap();
        let package = make_package(root.path(), "fixture");
        let os = FakeOs::new(root.path().join("installed"));
        os.inner
            .borrow_mut()
            .registration
            .insert("x64".into(), root.path().join("elsewhere/MeltypeTip.dll"));
        let error =
            run_manage(&manage(ManageAction::Install, &package), &os, root.path()).unwrap_err();
        assert!(
            error.contains("Another Meltype-FLASH is registered"),
            "{error}"
        );
        assert!(error.contains("--replace-existing"), "{error}");
        let mut replace = manage(ManageAction::Install, &package);
        replace.replace_existing = true;
        run_manage(&replace, &os, root.path()).unwrap();
    }
}

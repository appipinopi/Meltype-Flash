// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Windows 配布フォルダーと ZIP を組み立て、PE 依存関係を検査する。
//! 旧 rust/package-windows.py の後継で、引数と成果物は同じ。
//! 旧 ps1 3 本 (導入・更新・ポータブル) は設定アプリの隠しコマンドに
//! なったため配布へ含めない。IME の登録は行わない。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example package-windows -- \
//!     --settings <meltype-flash.exe> --cli <meltype-rs.exe> \
//!     --worker-x64 <exe> --worker-x86 <exe> \
//!     --redist-root <VC/Redist/MSVC/<版>> --output <新しいフォルダー>

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: cargo run --locked -p meltype-cli --example package-windows -- \
    --settings <exe> --cli <exe> --worker-x64 <exe> --worker-x86 <exe> \
    [--tip-source <folder>] --redist-root <folder> --output <new folder>";

/// 配布に必須のバイナリと、その PE machine 値。
const REQUIRED: [(&str, u16); 6] = [
    ("meltype-flash.exe", 0x8664),
    ("meltype-rs.exe", 0x8664),
    ("tip/x64/MeltypeTip.dll", 0x8664),
    ("tip/x64/meltype-tip-worker.exe", 0x8664),
    ("tip/x86/MeltypeTip.dll", 0x14c),
    ("tip/x86/meltype-tip-worker.exe", 0x14c),
];
const REQUIRED_FILES: [&str; 3] = ["LICENSE", "THIRD-PARTY-NOTICES.md", "README-Windows.md"];
/// 設定アプリの隠しコマンドへ移ったため、配布に残ってはいけない旧スクリプト。
const LEGACY_SCRIPTS: [&str; 3] = [
    "Manage-Windows.ps1",
    "Start-Portable.ps1",
    "Update-Windows.ps1",
];
/// Windows 10/11 の部品。ビルド機に入っているだけの DLL は含めない。
const SYSTEM_DLLS: &[&str] = &[
    "advapi32",
    "bcrypt",
    "bcryptprimitives",
    "cfgmgr32",
    "combase",
    "comctl32",
    "comdlg32",
    "crypt32",
    "d2d1",
    "d3d11",
    "dcomp",
    "dinput8",
    "dwrite",
    "dwmapi",
    "dxgi",
    "gdi32",
    "hid",
    "imm32",
    "iphlpapi",
    "kernel32",
    "kernelbase",
    "mpr",
    "msimg32",
    "msvcrt",
    "mswsock",
    "ncrypt",
    "netapi32",
    "normaliz",
    "ntdll",
    "ole32",
    "oleacc",
    "oleaut32",
    "opengl32",
    "powrprof",
    "propsys",
    "psapi",
    "rpcrt4",
    "rstrtmgr",
    "secur32",
    "setupapi",
    "shell32",
    "shcore",
    "shlwapi",
    "sspicli",
    "ucrtbase",
    "uiautomationcore",
    "user32",
    "userenv",
    "usp10",
    "uxtheme",
    "version",
    "winhttp",
    "wininet",
    "winmm",
    "winspool",
    "wintrust",
    "ws2_32",
    "wtsapi32",
];

fn repo_root() -> PathBuf {
    if let Ok(current) = std::env::current_dir() {
        let mut cursor: Option<&Path> = Some(&current);
        while let Some(directory) = cursor {
            if directory
                .join("rust/cli/examples/package-windows.rs")
                .is_file()
                && directory.join("Cargo.toml").is_file()
            {
                return directory.to_owned();
            }
            cursor = directory.parent();
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

// ---- PE 検査。tools/check-rust-windows-package.py の inspect と同じ判定 ----

struct PeInfo {
    machine: u16,
    imports: Vec<String>,
    exports: Vec<String>,
}

fn unpack_u16(data: &[u8], offset: usize) -> Result<u16, String> {
    data.get(offset..offset + 2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .ok_or_else(|| "truncated PE image".to_owned())
}

fn unpack_u32(data: &[u8], offset: usize) -> Result<u32, String> {
    data.get(offset..offset + 4)
        .map(|quad| u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
        .ok_or_else(|| "truncated PE image".to_owned())
}

fn parse_pe(data: &[u8]) -> Result<PeInfo, String> {
    if data.len() < 2 || &data[..2] != b"MZ" {
        return Err("not a PE image".into());
    }
    let header = unpack_u32(data, 0x3c)? as usize;
    if data.get(header..header + 4) != Some(b"PE\0\0".as_slice()) {
        return Err("invalid PE signature".into());
    }
    let machine = unpack_u16(data, header + 4)?;
    let sections = unpack_u16(data, header + 6)? as usize;
    let optional_size = unpack_u16(data, header + 20)? as usize;
    let optional = header + 24;
    let magic = unpack_u16(data, optional)?;
    if magic != 0x10b && magic != 0x20b {
        return Err("unknown optional header".into());
    }
    let directories = optional + if magic == 0x20b { 112 } else { 96 };
    let count = unpack_u32(data, directories - 4)? as usize;
    let section_table = optional + optional_size;
    let rva = |value: u32| -> Result<usize, String> {
        for index in 0..sections {
            let base = section_table + index * 40;
            let size = unpack_u32(data, base + 8)?;
            let address = unpack_u32(data, base + 12)?;
            let raw_size = unpack_u32(data, base + 16)?;
            let raw = unpack_u32(data, base + 20)?;
            if address <= value && value < address + size.max(raw_size) {
                let offset = raw as usize + (value - address) as usize;
                if value - address >= raw_size || offset >= data.len() {
                    break;
                }
                return Ok(offset);
            }
        }
        Err(format!("unmapped RVA {value:x}"))
    };
    let string_at = |value: u32| -> Result<String, String> {
        let offset = rva(value)?;
        let end = data[offset..]
            .iter()
            .position(|byte| *byte == 0)
            .map(|position| offset + position)
            .ok_or("unterminated PE string")?;
        std::str::from_utf8(&data[offset..end])
            .map(str::to_owned)
            .map_err(|_| "invalid PE string".to_owned())
    };
    let directory = |index: usize| -> Result<(u32, u32), String> {
        if index >= count || directories + (index + 1) * 8 > optional + optional_size {
            return Ok((0, 0));
        }
        Ok((
            unpack_u32(data, directories + index * 8)?,
            unpack_u32(data, directories + index * 8 + 4)?,
        ))
    };
    let mut imports = Vec::new();
    for (index, stride, name_offset) in [(1usize, 20usize, 12usize), (13, 32, 4)] {
        let (address, size) = directory(index)?;
        if address == 0 {
            continue;
        }
        let offset = rva(address)?;
        let mut terminated = false;
        for entry in (0..size as usize).step_by(stride) {
            let descriptor = data
                .get(offset + entry..offset + entry + stride)
                .ok_or("truncated import descriptor")?;
            if descriptor.iter().all(|byte| *byte == 0) {
                terminated = true;
                break;
            }
            if index == 13 && unpack_u32(descriptor, 0)? & 1 == 0 {
                return Err("unsupported VA-based delay import".into());
            }
            let name = unpack_u32(descriptor, name_offset)?;
            imports.push(string_at(name)?.to_ascii_lowercase());
        }
        if !terminated {
            return Err("unterminated import directory".into());
        }
    }
    imports.sort();
    imports.dedup();
    let mut exports = Vec::new();
    let (address, _) = directory(0)?;
    if address != 0 {
        let offset = rva(address)?;
        let names = unpack_u32(data, offset + 24)? as usize;
        let table = unpack_u32(data, offset + 32)?;
        for index in 0..names {
            let name = unpack_u32(data, rva(table)? + index * 4)?;
            exports.push(string_at(name)?);
        }
    }
    Ok(PeInfo {
        machine,
        imports,
        exports,
    })
}

/// GUID 文字列を DLL 内のバイト列にする。
fn guid_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut raw = [0u8; 16];
    for (index, pair) in hex.as_bytes().chunks(2).enumerate() {
        raw[index] = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("0"), 16).unwrap_or(0);
    }
    raw[..4].reverse();
    raw[4..6].reverse();
    raw[6..8].reverse();
    raw
}

#[derive(Default)]
struct BinaryReport {
    machine: u16,
    imports: Vec<String>,
    exports: Vec<String>,
    sha256: String,
    bytes: u64,
    flash_identity: Option<bool>,
    resolved_imports: BTreeMap<String, String>,
}

struct Audit {
    errors: Vec<String>,
    binaries: BTreeMap<String, BinaryReport>,
}

impl Audit {
    fn passed(&self) -> bool {
        self.errors.is_empty()
    }
    fn to_json(&self, root: &Path) -> serde_json::Value {
        let binaries: serde_json::Map<String, serde_json::Value> = self
            .binaries
            .iter()
            .map(|(name, info)| {
                let mut value = serde_json::json!({
                    "machine": info.machine,
                    "imports": info.imports,
                    "exports": info.exports,
                    "sha256": info.sha256,
                    "bytes": info.bytes,
                    "resolved_imports": info.resolved_imports,
                });
                if let Some(identity) = info.flash_identity {
                    value["flash_identity"] = serde_json::Value::Bool(identity);
                }
                (name.clone(), value)
            })
            .collect();
        serde_json::json!({
            "passed": self.passed(),
            "errors": self.errors,
            "binaries": binaries,
            "system_data": "FST indexes and dictionary payload are embedded by rust/core/build.rs; no separate system TXT/FST runtime files required.",
            "settings": "User config and SQLite database are created in the Rust data directory; no personal data is shipped.",
            "optional_mozc": {
                "x64": root.join("tip/x64/mozc/meltype_mozc_helper.exe").is_file(),
                "x86": root.join("tip/x86/mozc/meltype_mozc_helper.exe").is_file(),
            },
            "limitations": [
                "Static PE/import/export and file inspection only; no IME registration or user-document input.",
                "This does not validate installation, updates, clean-machine operation or all dynamically loaded dependencies.",
                "The optional Mozc helper/model is not required for the System converter; Japanese Windows language components are needed.",
                "Unbounded setting and OS/learning-state enumeration is excluded from acceptance.",
            ],
        })
    }
}

/// 展開済み配布フォルダーを検査する。登録も導入もしない。
fn inspect(root: &Path) -> Audit {
    let mut audit = Audit {
        errors: Vec::new(),
        binaries: BTreeMap::new(),
    };
    for name in REQUIRED.iter().map(|(name, _)| *name).chain(REQUIRED_FILES) {
        if !root.join(name).is_file() {
            audit.errors.push(format!("missing required file: {name}"));
        }
    }
    for name in LEGACY_SCRIPTS {
        if root.join(name).exists() {
            audit.errors.push(format!(
                "legacy management script must not be packaged: {name}"
            ));
        }
    }
    let mut queue: Vec<(String, u16)> = REQUIRED
        .iter()
        .filter(|(name, _)| root.join(name).is_file())
        .map(|(name, arch)| ((*name).to_owned(), *arch))
        .collect();
    while let Some((name, arch)) = queue.first().cloned() {
        queue.remove(0);
        if audit.binaries.contains_key(&name) {
            continue;
        }
        let path = root.join(&name);
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(error) => {
                audit.errors.push(format!("{name}: {error}"));
                continue;
            }
        };
        let info = match parse_pe(&data) {
            Ok(info) => info,
            Err(error) => {
                audit.errors.push(format!("{name}: {error}"));
                continue;
            }
        };
        let mut report = BinaryReport {
            machine: info.machine,
            imports: info.imports,
            exports: info.exports,
            sha256: sha256_hex(&data),
            bytes: data.len() as u64,
            ..Default::default()
        };
        if info.machine != arch {
            audit.errors.push(format!(
                "{name}: wrong machine {:x}; expected {arch:x}",
                info.machine
            ));
        }
        if path
            .file_name()
            .is_some_and(|file| file == "MeltypeTip.dll")
        {
            let identity = [
                "C540BAF6-88B1-5B30-B524-2C8702B034FC",
                "6D01DE9C-8AB3-5CFC-A5C6-10893CDF8762",
            ]
            .iter()
            .all(|id| data.windows(16).any(|window| window == guid_bytes(id)));
            report.flash_identity = Some(identity);
            if !identity {
                audit.errors.push(format!(
                    "{name}: missing Meltype-FLASH service/profile identity; rebuild the Rust DLL"
                ));
            }
            for export in [
                "DllGetClassObject",
                "DllCanUnloadNow",
                "DllRegisterServer",
                "DllUnregisterServer",
            ] {
                if !report.exports.iter().any(|found| found == export) {
                    audit
                        .errors
                        .push(format!("{name}: missing TSF export {export}"));
                }
            }
        }
        // TIP DLL と worker は隣の DLL だけで解決する。別アーキテクチャは代用しない。
        let parent = path.parent().unwrap_or(root);
        let mut local: BTreeMap<String, PathBuf> = BTreeMap::new();
        if let Ok(entries) = std::fs::read_dir(parent) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    local.insert(
                        entry.file_name().to_string_lossy().to_ascii_lowercase(),
                        entry.path(),
                    );
                }
            }
        }
        for dependency in &report.imports {
            if let Some(target) = local.get(dependency) {
                let relative = target
                    .strip_prefix(root)
                    .unwrap_or(target)
                    .to_string_lossy()
                    .replace('\\', "/");
                report
                    .resolved_imports
                    .insert(dependency.clone(), relative.clone());
                queue.push((relative, arch));
            } else if dependency.starts_with("api-ms-win-")
                || dependency.starts_with("ext-ms-win-")
                || SYSTEM_DLLS.contains(&dependency.strip_suffix(".dll").unwrap_or(dependency))
            {
                report
                    .resolved_imports
                    .insert(dependency.clone(), "Windows 10/11".into());
            } else {
                audit.errors.push(format!(
                    "{name}: missing non-system dependency {dependency}"
                ));
            }
        }
        audit.binaries.insert(name, report);
    }
    let manifest_path = root.join("SHA256SUMS.json");
    if manifest_path.is_file() {
        match std::fs::read_to_string(&manifest_path)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                serde_json::from_str::<serde_json::Value>(&text).map_err(|error| error.to_string())
            }) {
            Ok(serde_json::Value::Object(manifest)) => {
                let root_absolute = root.canonicalize().unwrap_or_else(|_| root.to_owned());
                for (name, expected) in &manifest {
                    let path = root.join(name);
                    let inside = path
                        .canonicalize()
                        .map(|resolved| resolved.starts_with(&root_absolute))
                        .unwrap_or(false);
                    if !inside || !path.is_file() {
                        audit
                            .errors
                            .push(format!("invalid or missing manifest file: {name}"));
                    } else if sha256_file(&path).ok().as_deref() != expected.as_str() {
                        audit.errors.push(format!("manifest hash mismatch: {name}"));
                    }
                }
            }
            _ => audit.errors.push("invalid SHA256SUMS.json".into()),
        }
    }
    audit
}

// ---- 組み立て ----

struct Args {
    settings: PathBuf,
    cli: PathBuf,
    worker_x64: PathBuf,
    worker_x86: PathBuf,
    tip_source: Option<PathBuf>,
    redist_root: PathBuf,
    output: PathBuf,
}

fn parse_args(args: &[String]) -> Result<Option<Args>, String> {
    let mut values: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if matches!(arg.as_str(), "--help" | "-h") {
            return Ok(None);
        }
        let (key, inline) = match arg.split_once('=') {
            Some((key, value)) => (key.to_owned(), Some(value.to_owned())),
            None => (arg.clone(), None),
        };
        if !matches!(
            key.as_str(),
            "--settings"
                | "--cli"
                | "--worker-x64"
                | "--worker-x86"
                | "--tip-source"
                | "--redist-root"
                | "--output"
        ) {
            return Err(USAGE.into());
        }
        let value = match inline {
            Some(value) => value,
            None => iter.next().ok_or(USAGE)?.clone(),
        };
        if values.insert(key, PathBuf::from(value)).is_some() {
            return Err(USAGE.into());
        }
    }
    let tip_source = values.remove("--tip-source");
    let mut take = |key: &str| values.remove(key).ok_or_else(|| USAGE.to_owned());
    Ok(Some(Args {
        settings: take("--settings")?,
        cli: take("--cli")?,
        worker_x64: take("--worker-x64")?,
        worker_x86: take("--worker-x86")?,
        tip_source,
        redist_root: take("--redist-root")?,
        output: take("--output")?,
    }))
}

/// `(vcruntime|msvcp|concrt)\d+[^/\\]*\.dll` と同じ判定。入力は小文字化済み。
fn is_redistributable_crt(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".dll") else {
        return false;
    };
    if stem.contains(['/', '\\']) {
        return false;
    }
    for prefix in ["vcruntime", "msvcp", "concrt"] {
        if let Some(rest) = stem.strip_prefix(prefix) {
            return rest.starts_with(|c: char| c.is_ascii_digit());
        }
    }
    false
}

/// redist-root/<arch>/Microsoft.VC*.CRT/<dll> を大小文字を問わず探す。
fn redist_choices(redist_root: &Path, arch: &str, dependency: &str) -> Vec<PathBuf> {
    let mut choices = Vec::new();
    let Ok(entries) = std::fs::read_dir(redist_root.join(arch)) else {
        return choices;
    };
    for entry in entries.flatten() {
        let folder = entry.file_name().to_string_lossy().into_owned();
        if !(folder.starts_with("Microsoft.VC") && folder.ends_with(".CRT")) {
            continue;
        }
        if let Ok(files) = std::fs::read_dir(entry.path()) {
            for file in files.flatten() {
                if file
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(dependency)
                    && file.path().is_file()
                {
                    choices.push(file.path());
                }
            }
        }
    }
    choices.sort();
    choices
}

fn collect_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_owned()];
    while let Some(directory) = stack.pop() {
        if let Ok(entries) = std::fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.is_file() {
                    files.push(path);
                }
            }
        }
    }
    files.sort();
    files
}

fn relative_name(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 終了コード付きの失敗。2 は使い方・入力不足、1 は検査失敗。
struct Failure(i32, String);

fn assemble(repo: &Path, args: &Args) -> Result<serde_json::Value, Failure> {
    let output = if args.output.is_absolute() {
        args.output.clone()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(&args.output)
    };
    let archive = output.with_extension("zip");
    if output.exists() || archive.exists() {
        return Err(Failure(
            2,
            "choose new output and ZIP paths; existing artifacts are preserved".into(),
        ));
    }
    let tip_source = args
        .tip_source
        .clone()
        .unwrap_or_else(|| repo.join("native/tip/bin"));
    let sources: Vec<(&str, PathBuf)> = vec![
        ("meltype-flash.exe", args.settings.clone()),
        ("meltype-rs.exe", args.cli.clone()),
        (
            "tip/x64/MeltypeTip.dll",
            tip_source.join("rust-x64/MeltypeTip.dll"),
        ),
        (
            "tip/x86/MeltypeTip.dll",
            tip_source.join("rust-x86/MeltypeTip.dll"),
        ),
        ("tip/x64/meltype-tip-worker.exe", args.worker_x64.clone()),
        ("tip/x86/meltype-tip-worker.exe", args.worker_x86.clone()),
        ("LICENSE", repo.join("LICENSE")),
        (
            "THIRD-PARTY-NOTICES.md",
            repo.join("THIRD-PARTY-NOTICES.md"),
        ),
        ("README-Windows.md", repo.join("rust/WINDOWS-PACKAGE.md")),
        ("BRANDING.md", repo.join("rust/BRANDING.md")),
        (
            "Test-InstalledIme.ps1",
            repo.join("rust/Test-InstalledIme.ps1"),
        ),
    ];
    for (_, source) in &sources {
        if !source.is_file() {
            return Err(Failure(2, format!("missing input: {}", source.display())));
        }
    }
    let io_error = |error: std::io::Error| Failure(1, error.to_string());
    std::fs::create_dir_all(&output).map_err(io_error)?;
    for (name, source) in &sources {
        let target = output.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(io_error)?;
        }
        std::fs::copy(source, &target).map_err(io_error)?;
    }
    // アプリ同梱 CRT は利用側のアーキテクチャに合わせる。推移的な import も
    // 再検査し、既知の再配布可能名だけをコピーする。
    for _ in 0..8 {
        let report = inspect(&output);
        let mut missing: Vec<(String, u16, String)> = Vec::new();
        for (name, info) in &report.binaries {
            for dependency in &info.imports {
                if !info.resolved_imports.contains_key(dependency) {
                    missing.push((name.clone(), info.machine, dependency.clone()));
                }
            }
        }
        if missing.is_empty() {
            break;
        }
        let mut copied = false;
        for (name, machine, dependency) in missing {
            if !is_redistributable_crt(&dependency) {
                continue;
            }
            let arch = match machine {
                0x8664 => "x64",
                0x14c => "x86",
                _ => {
                    return Err(Failure(
                        1,
                        format!(
                            "cannot resolve redistributable {dependency} for machine {machine:x}"
                        ),
                    ));
                }
            };
            let choices = redist_choices(&args.redist_root, arch, &dependency);
            if choices.len() != 1 {
                return Err(Failure(
                    1,
                    format!("cannot resolve {arch} redistributable {dependency}"),
                ));
            }
            let destination = output
                .join(&name)
                .parent()
                .unwrap_or(&output)
                .join(&dependency);
            std::fs::copy(&choices[0], &destination).map_err(io_error)?;
            copied = true;
        }
        if !copied {
            break;
        }
    }
    let report = inspect(&output);
    let audit_json = serde_json::to_string_pretty(&report.to_json(&output))
        .map_err(|error| Failure(1, error.to_string()))?;
    std::fs::write(output.join("package-audit.json"), format!("{audit_json}\n"))
        .map_err(io_error)?;
    if !report.passed() {
        return Err(Failure(
            1,
            serde_json::to_string(&report.errors).unwrap_or_default(),
        ));
    }
    let mut manifest: BTreeMap<String, String> = BTreeMap::new();
    for path in collect_files(&output) {
        manifest.insert(
            relative_name(&output, &path),
            sha256_file(&path).map_err(|error| Failure(1, error))?,
        );
    }
    let manifest_json =
        serde_json::to_string_pretty(&manifest).map_err(|error| Failure(1, error.to_string()))?;
    std::fs::write(output.join("SHA256SUMS.json"), format!("{manifest_json}\n"))
        .map_err(io_error)?;
    // ZIP 化して、読み戻した全項目のハッシュがマニフェストと合うか確かめる。
    {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&archive)
            .map_err(io_error)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::FileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644);
        for path in collect_files(&output) {
            let name = relative_name(&output, &path);
            zip.start_file(&name, options)
                .map_err(|error| Failure(1, error.to_string()))?;
            let bytes = std::fs::read(&path).map_err(io_error)?;
            use std::io::Write;
            zip.write_all(&bytes).map_err(io_error)?;
        }
        zip.finish()
            .map_err(|error| Failure(1, error.to_string()))?;
    }
    {
        let file = std::fs::File::open(&archive).map_err(io_error)?;
        let mut zip = zip::ZipArchive::new(file).map_err(|error| Failure(1, error.to_string()))?;
        let names: BTreeSet<String> = (0..zip.len())
            .filter_map(|index| {
                zip.by_index(index)
                    .ok()
                    .map(|entry| entry.name().to_owned())
            })
            .collect();
        for (name, digest) in &manifest {
            if !names.contains(name) {
                return Err(Failure(1, format!("missing ZIP entry: {name}")));
            }
            let mut entry = zip
                .by_name(name)
                .map_err(|error| Failure(1, error.to_string()))?;
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(io_error)?;
            if &sha256_hex(&bytes) != digest {
                return Err(Failure(1, format!("ZIP entry hash mismatch: {name}")));
            }
        }
    }
    Ok(serde_json::json!({
        "package": output.display().to_string(),
        "zip": archive.display().to_string(),
        "binaries": report.binaries.len(),
        "passed": true,
        "installed": false,
        "registered": false,
    }))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match parse_args(&args) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => {
            println!("{USAGE}");
            return;
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    match assemble(&repo_root(), &parsed) {
        Ok(summary) => println!("{summary}"),
        Err(Failure(code, message)) => {
            eprintln!("{message}");
            std::process::exit(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tools/test_rust_windows_package.py の合成 PE と同じ形。
    fn image(machine: u16, imports: &[&str], exports: &[&str]) -> Vec<u8> {
        let mut data = vec![0u8; 4096];
        data[..2].copy_from_slice(b"MZ");
        let put16 = |data: &mut [u8], offset: usize, value: u16| {
            data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        };
        let put32 = |data: &mut [u8], offset: usize, value: u32| {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        put32(&mut data, 0x3c, 0x80);
        data[0x80..0x84].copy_from_slice(b"PE\0\0");
        put16(&mut data, 0x84, machine);
        put16(&mut data, 0x86, 1);
        put16(&mut data, 0x94, 0xf0);
        put16(&mut data, 0x98, 0x20b);
        put32(&mut data, 0x104, 16);
        for (index, value) in [3584u32, 0x1000, 3584, 512].iter().enumerate() {
            put32(&mut data, 0x190 + index * 4, *value);
        }
        let mut cursor = 0x600usize;
        let mut string = |data: &mut [u8], text: &str| -> u32 {
            let value = cursor;
            data[cursor..cursor + text.len()].copy_from_slice(text.as_bytes());
            cursor += text.len() + 1;
            (value + 0xe00) as u32
        };
        if !imports.is_empty() {
            put32(&mut data, 0x110, 0x1200);
            put32(&mut data, 0x114, ((imports.len() + 1) * 20) as u32);
            for (index, name) in imports.iter().enumerate() {
                let address = string(&mut data, name);
                put32(&mut data, 0x400 + index * 20 + 12, address);
            }
        }
        if !exports.is_empty() {
            put32(&mut data, 0x108, 0x1000);
            put32(&mut data, 0x10c, 40);
            put32(&mut data, 0x218, exports.len() as u32);
            put32(&mut data, 0x220, 0x1080);
            for (index, name) in exports.iter().enumerate() {
                let address = string(&mut data, name);
                put32(&mut data, 0x280 + index * 4, address);
            }
        }
        for id in [
            "C540BAF6-88B1-5B30-B524-2C8702B034FC",
            "6D01DE9C-8AB3-5CFC-A5C6-10893CDF8762",
        ] {
            data.extend_from_slice(&guid_bytes(id));
        }
        data
    }

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let exports = [
            "DllGetClassObject",
            "DllCanUnloadNow",
            "DllRegisterServer",
            "DllUnregisterServer",
        ];
        for (name, arch) in REQUIRED {
            let path = root.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(
                &path,
                image(
                    arch,
                    &["kernel32.dll"],
                    if name.ends_with(".dll") {
                        &exports
                    } else {
                        &[]
                    },
                ),
            )
            .unwrap();
        }
        for name in REQUIRED_FILES {
            std::fs::write(root.path().join(name), "fixture").unwrap();
        }
        root
    }

    #[test]
    fn complete_layout_passes_and_legacy_scripts_are_rejected() {
        let root = fixture();
        assert!(inspect(root.path()).passed());
        for name in LEGACY_SCRIPTS {
            std::fs::write(root.path().join(name), "fixture").unwrap();
            let audit = inspect(root.path());
            assert!(!audit.passed());
            assert!(audit.errors.iter().any(|error| error.contains(name)));
            std::fs::remove_file(root.path().join(name)).unwrap();
        }
        for name in REQUIRED_FILES {
            let saved = std::fs::read(root.path().join(name)).unwrap();
            std::fs::remove_file(root.path().join(name)).unwrap();
            assert!(inspect(root.path())
                .errors
                .iter()
                .any(|error| error.contains(name)));
            std::fs::write(root.path().join(name), saved).unwrap();
        }
    }

    #[test]
    fn old_shared_identity_and_wrong_machine_are_rejected() {
        let root = fixture();
        let dll = root.path().join("tip/x64/MeltypeTip.dll");
        let bytes = std::fs::read(&dll).unwrap();
        let mut replaced = bytes.clone();
        let identity = guid_bytes("C540BAF6-88B1-5B30-B524-2C8702B034FC");
        let position = replaced
            .windows(16)
            .position(|window| window == identity)
            .unwrap();
        replaced[position..position + 16].copy_from_slice(&[b'X'; 16]);
        std::fs::write(&dll, replaced).unwrap();
        let audit = inspect(root.path());
        assert!(!audit.passed());
        assert!(audit
            .errors
            .iter()
            .any(|error| error.contains("missing Meltype-FLASH")));
        std::fs::write(&dll, image(0x14c, &["kernel32.dll"], &[])).unwrap();
        assert!(!inspect(root.path()).passed());
    }

    #[test]
    fn runtime_in_another_architecture_is_not_a_fallback() {
        let root = fixture();
        let worker = root.path().join("tip/x86/meltype-tip-worker.exe");
        std::fs::write(&worker, image(0x14c, &["vcruntime140.dll"], &[])).unwrap();
        std::fs::write(
            root.path().join("tip/x64/vcruntime140.dll"),
            image(0x8664, &[], &[]),
        )
        .unwrap();
        assert!(!inspect(root.path()).passed());
        std::fs::write(
            root.path().join("tip/x86/vcruntime140.dll"),
            image(0x14c, &["api-ms-win-crt-runtime-l1-1-0.dll"], &[]),
        )
        .unwrap();
        assert!(inspect(root.path()).passed());
    }

    #[test]
    fn manifest_detects_tampering_and_path_escape() {
        let root = fixture();
        let digest = sha256_file(&root.path().join("LICENSE")).unwrap();
        let manifest = root.path().join("SHA256SUMS.json");
        std::fs::write(&manifest, format!("{{\"LICENSE\": \"{digest}\"}}")).unwrap();
        assert!(inspect(root.path()).passed());
        std::fs::write(root.path().join("LICENSE"), "modified").unwrap();
        assert!(!inspect(root.path()).passed());
        std::fs::write(&manifest, format!("{{\"../outside\": \"{digest}\"}}")).unwrap();
        assert!(!inspect(root.path()).passed());
    }

    #[test]
    fn assemble_copies_crt_and_writes_verified_zip_without_scripts() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir_all(repo.join("rust")).unwrap();
        for name in [
            "LICENSE",
            "THIRD-PARTY-NOTICES.md",
            "rust/WINDOWS-PACKAGE.md",
            "rust/BRANDING.md",
            "rust/Test-InstalledIme.ps1",
        ] {
            std::fs::write(repo.join(name), "fixture").unwrap();
        }
        let inputs = root.path().join("inputs");
        std::fs::create_dir_all(&inputs).unwrap();
        let exports = [
            "DllGetClassObject",
            "DllCanUnloadNow",
            "DllRegisterServer",
            "DllUnregisterServer",
        ];
        // 設定アプリだけ CRT を要求し、redist から補われることを確かめる。
        std::fs::write(
            inputs.join("settings.exe"),
            image(0x8664, &["kernel32.dll", "vcruntime140.dll"], &[]),
        )
        .unwrap();
        std::fs::write(
            inputs.join("cli.exe"),
            image(0x8664, &["kernel32.dll"], &[]),
        )
        .unwrap();
        std::fs::write(
            inputs.join("worker64.exe"),
            image(0x8664, &["kernel32.dll"], &[]),
        )
        .unwrap();
        std::fs::write(
            inputs.join("worker86.exe"),
            image(0x14c, &["kernel32.dll"], &[]),
        )
        .unwrap();
        let tip = root.path().join("tip");
        for (folder, arch) in [("rust-x64", 0x8664), ("rust-x86", 0x14c)] {
            std::fs::create_dir_all(tip.join(folder)).unwrap();
            std::fs::write(
                tip.join(folder).join("MeltypeTip.dll"),
                image(arch, &["kernel32.dll"], &exports),
            )
            .unwrap();
        }
        let redist = root.path().join("redist/x64/Microsoft.VC143.CRT");
        std::fs::create_dir_all(&redist).unwrap();
        std::fs::write(
            redist.join("vcruntime140.dll"),
            image(0x8664, &["kernel32.dll"], &[]),
        )
        .unwrap();
        let output = root.path().join("dist/Meltype-flash-Windows-x64");
        let summary = assemble(
            &repo,
            &Args {
                settings: inputs.join("settings.exe"),
                cli: inputs.join("cli.exe"),
                worker_x64: inputs.join("worker64.exe"),
                worker_x86: inputs.join("worker86.exe"),
                tip_source: Some(tip),
                redist_root: root.path().join("redist"),
                output: output.clone(),
            },
        )
        .unwrap_or_else(|Failure(_, message)| panic!("{message}"));
        assert_eq!(summary["passed"], true);
        assert!(output.join("vcruntime140.dll").is_file());
        for name in LEGACY_SCRIPTS {
            assert!(!output.join(name).exists());
        }
        assert!(output.join("SHA256SUMS.json").is_file());
        assert!(output.with_extension("zip").is_file());
        assert!(inspect(&output).passed());
    }
}

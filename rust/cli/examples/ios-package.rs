// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Package an unsigned DEVICE app, including its required keyboard extension.
//!
//! 使い方: cargo run --locked -p meltype-cli --example ios-package -- <MeltypeFlash.app> <出力.ipa>

use plist::Value;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn load_info(bundle: &Path) -> Result<plist::Dictionary, String> {
    let bytes = fs::read(bundle.join("Info.plist")).map_err(|e| e.to_string())?;
    match Value::from_reader(Cursor::new(bytes)).map_err(|e| e.to_string())? {
        Value::Dictionary(dict) => Ok(dict),
        _ => Err("Info.plist が辞書ではありません".to_string()),
    }
}

fn text<'a>(dict: &'a plist::Dictionary, key: &str) -> Option<&'a str> {
    dict.get(key).and_then(Value::as_string)
}

fn collect_files(dir: &Path, found: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_files(&path, found);
            } else if path.is_file() {
                found.push(path);
            }
        }
    }
}

fn package(app: &Path, archive: &Path) -> Result<(), String> {
    let app_info = load_info(app)?;
    let icon_name = app_info
        .get("CFBundleIcons")
        .and_then(Value::as_dictionary)
        .and_then(|icons| icons.get("CFBundlePrimaryIcon"))
        .and_then(Value::as_dictionary)
        .and_then(|primary| primary.get("CFBundleIconName"));
    if icon_name.is_none_or(|v| matches!(v, Value::String(s) if s.is_empty()))
        || !app.join("Assets.car").is_file()
    {
        return Err("App icon asset catalog missing".to_string());
    }
    let extension_dir = app.join("PlugIns/MeltypeFlashKeyboard.appex");
    for bundle in [app, extension_dir.as_path()] {
        let info = load_info(bundle)?;
        if text(&info, "DTPlatformName") != Some("iphoneos") {
            return Err("IPA requires a device build, not a Simulator build".to_string());
        }
        let executable =
            text(&info, "CFBundleExecutable").ok_or("CFBundleExecutable がありません")?;
        let binary = fs::read(bundle.join(executable)).map_err(|e| e.to_string())?;
        if binary.get(..8) != Some(&[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0x00, 0x00, 0x01][..]) {
            return Err("Expected an arm64 Mach-O binary".to_string());
        }
        if bundle != app {
            let extension = info
                .get("NSExtension")
                .and_then(Value::as_dictionary)
                .ok_or("Keyboard extension missing")?;
            if text(extension, "NSExtensionPointIdentifier") != Some("com.apple.keyboard-service") {
                return Err("Keyboard extension missing".to_string());
            }
            let open_access = extension
                .get("NSExtensionAttributes")
                .and_then(Value::as_dictionary)
                .and_then(|attrs| attrs.get("RequestsOpenAccess"));
            if !matches!(open_access, Some(Value::Boolean(_))) {
                return Err("Keyboard open-access capability must be explicit".to_string());
            }
            if !text(extension, "NSExtensionPrincipalClass")
                .is_some_and(|name| name.ends_with(".KeyboardViewController"))
            {
                return Err("Keyboard entry point missing".to_string());
            }
            let app_id = text(&app_info, "CFBundleIdentifier").unwrap_or("");
            if !text(&info, "CFBundleIdentifier")
                .is_some_and(|id| id.starts_with(&format!("{app_id}.")))
            {
                return Err(
                    "Keyboard bundle identifier must belong to the containing app".to_string(),
                );
            }
            for key in ["CFBundleVersion", "CFBundleShortVersionString"] {
                if text(&info, key).is_none_or(str::is_empty)
                    || text(&info, key) != text(&app_info, key)
                {
                    return Err("App and keyboard versions must match".to_string());
                }
            }
        }
    }
    if let Some(parent) = archive.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    // Python版 ZipFile(archive, 'x') と同じく既存ファイルは上書きしない。
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(archive)
        .map_err(|e| e.to_string())?;
    let app_name = app.file_name().unwrap_or_default().to_string_lossy();
    let mut files = Vec::new();
    collect_files(app, &mut files);
    files.sort();
    let mut writer = zip::ZipWriter::new(file);
    for path in &files {
        let relative = path
            .strip_prefix(app)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        // Python版 ZipFile.write と同じく実行権限を含むunix権限を保持する。
        let options =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        #[cfg(unix)]
        let options = {
            use std::os::unix::fs::PermissionsExt;
            match fs::metadata(path) {
                Ok(metadata) => options.unix_permissions(metadata.permissions().mode()),
                Err(_) => options,
            }
        };
        writer
            .start_file(format!("Payload/{app_name}/{relative}"), options)
            .map_err(|e| e.to_string())?;
        writer
            .write_all(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    writer.finish().map_err(|e| e.to_string())?;
    // Python版 testzip() 相当: 全エントリを読んでCRCを検証する。
    let mut check = zip::ZipArchive::new(fs::File::open(archive).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    for index in 0..check.len() {
        let mut entry = check
            .by_index(index)
            .map_err(|_| "Corrupted IPA".to_string())?;
        let mut sink = Vec::new();
        entry
            .read_to_end(&mut sink)
            .map_err(|_| "Corrupted IPA".to_string())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("使い方: ios-package <MeltypeFlash.app> <出力.ipa>");
        return ExitCode::FAILURE;
    }
    match package(Path::new(&args[0]), Path::new(&args[1])) {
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
    use plist::{Dictionary, Value};

    fn write_info(bundle: &Path, info: Dictionary) {
        let mut bytes = Vec::new();
        Value::Dictionary(info).to_writer_xml(&mut bytes).unwrap();
        fs::write(bundle.join("Info.plist"), bytes).unwrap();
    }

    fn base_info(identifier: &str) -> Dictionary {
        let mut info = Dictionary::new();
        for (key, value) in [
            ("DTPlatformName", "iphoneos"),
            ("CFBundleExecutable", "binary"),
            ("CFBundleIdentifier", identifier),
            ("CFBundleVersion", "6"),
            ("CFBundleShortVersionString", "0.1.0"),
        ] {
            info.insert(key.to_string(), Value::String(value.to_string()));
        }
        info
    }

    fn fixture(dir: &Path) -> (PathBuf, PathBuf) {
        let app = dir.join("MeltypeFlash.app");
        let extension = app.join("PlugIns/MeltypeFlashKeyboard.appex");
        fs::create_dir_all(&extension).unwrap();
        let mut app_info = base_info("com.example");
        let mut primary = Dictionary::new();
        primary.insert(
            "CFBundleIconName".to_string(),
            Value::String("AppIcon".to_string()),
        );
        let mut icons = Dictionary::new();
        icons.insert(
            "CFBundlePrimaryIcon".to_string(),
            Value::Dictionary(primary),
        );
        app_info.insert("CFBundleIcons".to_string(), Value::Dictionary(icons));
        write_info(&app, app_info);
        fs::write(app.join("Assets.car"), b"fixture").unwrap();
        let mut ext_info = base_info("com.example.keyboard");
        let mut attrs = Dictionary::new();
        attrs.insert("RequestsOpenAccess".to_string(), Value::Boolean(false));
        let mut ns = Dictionary::new();
        ns.insert(
            "NSExtensionPointIdentifier".to_string(),
            Value::String("com.apple.keyboard-service".to_string()),
        );
        ns.insert(
            "NSExtensionPrincipalClass".to_string(),
            Value::String("Keyboard.KeyboardViewController".to_string()),
        );
        ns.insert(
            "NSExtensionAttributes".to_string(),
            Value::Dictionary(attrs),
        );
        ext_info.insert("NSExtension".to_string(), Value::Dictionary(ns));
        write_info(&extension, ext_info);
        for bundle in [&app, &extension] {
            fs::write(
                bundle.join("binary"),
                [0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1],
            )
            .unwrap();
        }
        (app, extension)
    }

    // 旧 tools/test_flash_distributions.py の iOS 部分を移植したもの。
    #[test]
    fn ipa_requires_device_and_preserves_keyboard_extension() {
        let dir = tempfile::tempdir().unwrap();
        let (app, extension) = fixture(dir.path());
        let archive = dir.path().join("device.ipa");
        package(&app, &archive).unwrap();
        let check = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
        assert!(check.file_names().any(
            |name| name == "Payload/MeltypeFlash.app/PlugIns/MeltypeFlashKeyboard.appex/binary"
        ));
        let valid = load_info(&extension).unwrap();
        for (key, value, message) in [
            ("CFBundleVersion", "7", "versions must match"),
            ("CFBundleIdentifier", "com.unrelated", "bundle identifier"),
        ] {
            let mut broken = valid.clone();
            broken.insert(key.to_string(), Value::String(value.to_string()));
            write_info(&extension, broken);
            let error = package(&app, &dir.path().join(format!("{key}.ipa"))).unwrap_err();
            assert!(error.contains(message), "{error}");
        }
        write_info(&extension, valid);
        fs::remove_file(app.join("Assets.car")).unwrap();
        assert!(package(&app, &dir.path().join("no-icon.ipa"))
            .unwrap_err()
            .contains("icon asset catalog"));
        fs::write(app.join("Assets.car"), b"fixture").unwrap();
        fs::remove_file(extension.join("Info.plist")).unwrap();
        assert!(package(&app, &dir.path().join("no-extension.ipa")).is_err());
        let mut simulator = Dictionary::new();
        simulator.insert(
            "DTPlatformName".to_string(),
            Value::String("iphonesimulator".to_string()),
        );
        write_info(&extension, simulator);
        assert!(package(&app, &dir.path().join("simulator.ipa"))
            .unwrap_err()
            .contains("device build"));
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Meltype.appをビルドし、必要なら ~/Library/Input Methods へ導入する（旧mac/build.sh）。
//! 必要なもの: macOS 13以降、Xcode（またはコマンドラインツール）、.NET 10 SDK
//! （MELTYPE_NATIVE_LIBRARY指定時はRust製ライブラリを使い、.NETは不要）。

use crate::common::{
    copy_file, copy_tree, is_executable, output, remove_tree, repo_root, run, run_in,
};
use meltype_mac_register::{
    install_app, start_input_method, start_log_dir, CommandRunner, LSREGISTER,
};
use std::fs;
use std::path::{Path, PathBuf};

fn valid_version(version: &str) -> bool {
    // ^[0-9]+\.[0-9]+\.[0-9]+([.-][A-Za-z0-9.-]+)?$
    let (core, suffix) = match version.find(['-', '+']) {
        Some(index) => (&version[..index], Some(&version[index..])),
        None => (version, None),
    };
    // 旧スクリプトの正規表現は [.-] 区切りで、'+' は許さない。'.' 区切りは
    // 4つ目以降の数値部分として下で判定する。
    if suffix.is_some_and(|suffix| suffix.starts_with('+')) {
        return false;
    }
    let mut parts = core.split('.');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
    };
    if !numeric(parts.next()) || !numeric(parts.next()) {
        return false;
    }
    // 3つ目は数字のあとに [.-] 区切りの続きが付きうる（例: 1.2.3.4 / 1.2.3-pre.1）。
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return false;
    }
    if !numeric(Some(rest[0])) {
        return false;
    }
    let tail = rest[1..].join(".");
    let tail = match suffix {
        Some(suffix) if tail.is_empty() => suffix.to_string(),
        Some(suffix) => format!(".{tail}{suffix}"),
        None if tail.is_empty() => return true,
        None => format!(".{tail}"),
    };
    tail.len() > 1
        && tail[1..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn resolve_version(root: &Path) -> Result<String, String> {
    let mut version = match std::env::var("MELTYPE_VERSION") {
        Ok(version) if !version.is_empty() => version,
        _ => output(
            "dotnet",
            &[
                "msbuild",
                &root
                    .join("src/Meltype.Core/Meltype.Core.csproj")
                    .to_string_lossy(),
                "-nologo",
                "-getProperty:Version",
            ],
            None,
        )?
        .trim()
        .to_string(),
    };
    if std::env::var("GITHUB_REF").is_ok_and(|reference| reference.starts_with("refs/tags/v")) {
        if let Ok(name) = std::env::var("GITHUB_REF_NAME") {
            version = name.strip_prefix('v').unwrap_or(&name).to_string();
        }
    }
    if !valid_version(&version) {
        return Err(format!("版番号が不正です: {version}"));
    }
    Ok(version)
}

/// otool -L の出力から @rpath/ で始まるライブラリ名を取り出す。
fn rpath_libraries(otool_output: &str) -> Vec<String> {
    otool_output
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter_map(|lib| lib.strip_prefix("@rpath/").map(str::to_string))
        .collect()
}

/// otool -l の出力からLC_RPATHのpathを取り出す。
fn rpaths(otool_output: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut in_rpath = false;
    for line in otool_output.lines() {
        if line.contains("LC_RPATH") {
            in_rpath = true;
        } else if in_rpath {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.first() == Some(&"path") {
                if let Some(path) = fields.get(1) {
                    result.push(path.to_string());
                }
                in_rpath = false;
            }
        }
    }
    result
}

fn sorted_entries(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map(|read| {
            read.filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .is_some_and(|name| name.to_string_lossy().ends_with(suffix))
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    entries
}

pub fn run_mac_build(install: bool) -> Result<(), String> {
    let root = repo_root();
    let mac = root.join("mac");
    let rid = match std::env::consts::ARCH {
        "aarch64" => "osx-arm64",
        "x86_64" => "osx-x64",
        other => return Err(format!("対応していない CPU です: {other}")),
    };
    let version = resolve_version(&root)?;
    let build = mac.join("build");
    let app = build.join("Meltype.app");
    remove_tree(&build.join("native"))?;
    remove_tree(&app)?;
    fs::create_dir_all(&build)
        .map_err(|error| format!("{} を作れません: {error}", build.display()))?;

    println!("== 1/3 本体 (C#, NativeAOT) をビルド");
    if let Ok(library) = std::env::var("MELTYPE_NATIVE_LIBRARY") {
        if !library.is_empty() {
            copy_file(
                Path::new(&library),
                &build.join("native/MeltypeNative.dylib"),
            )?;
        } else {
            publish_native(&root, &mac, rid, &version)?;
        }
    } else {
        publish_native(&root, &mac, rid, &version)?;
    }

    println!("== 2/3 IME (Swift) をビルド (初回は azooKey の変換エンジンと辞書のダウンロードに時間がかかります)");
    let rust_core = std::env::var("MELTYPE_RUST_CORE").as_deref() == Ok("1");
    let mut swift_flags: Vec<String> = vec!["-c".into(), "release".into()];
    let mut register_helper = std::env::var("MELTYPE_RUST_REGISTER_HELPER").unwrap_or_default();
    let mut select_helper = std::env::var("MELTYPE_RUST_SELECT_HELPER").unwrap_or_default();
    if rust_core {
        swift_flags.extend([
            "--product".into(),
            "MeltypeIME".into(),
            "-Xswiftc".into(),
            "-DMELTYPE_RUST_CORE".into(),
        ]);
        if register_helper.is_empty() || select_helper.is_empty() {
            run(
                "cargo",
                &[
                    "build",
                    "--manifest-path",
                    &root.join("Cargo.toml").to_string_lossy(),
                    "--locked",
                    "--release",
                    "-p",
                    "meltype-mac-register",
                    "--target-dir",
                    &root.join("target").to_string_lossy(),
                ],
            )?;
            if register_helper.is_empty() {
                register_helper = root
                    .join("target/release/meltype-register-input-source")
                    .to_string_lossy()
                    .into_owned();
            }
            if select_helper.is_empty() {
                select_helper = root
                    .join("target/release/meltype-select-input-source")
                    .to_string_lossy()
                    .into_owned();
            }
        }
        if !is_executable(Path::new(&select_helper)) {
            return Err(format!(
                "Rust製入力ソース選択ツールがありません: {select_helper}"
            ));
        }
        if !is_executable(Path::new(&register_helper)) {
            return Err(format!(
                "Rust製入力ソース登録ツールがありません: {register_helper}"
            ));
        }
    }
    let mut swift_build: Vec<&str> = vec!["build"];
    swift_build.extend(swift_flags.iter().map(String::as_str));
    run_in("swift", &swift_build, Some(&mac), &[])?;

    println!("== 3/3 Meltype.app を組み立て");
    for dir in [
        "Contents/MacOS",
        "Contents/Resources",
        "Contents/Frameworks",
    ] {
        fs::create_dir_all(app.join(dir))
            .map_err(|error| format!("{} を作れません: {error}", app.join(dir).display()))?;
    }
    let mut show_bin: Vec<&str> = vec!["build"];
    show_bin.extend(swift_flags.iter().map(String::as_str));
    show_bin.push("--show-bin-path");
    let bin = PathBuf::from(output("swift", &show_bin, Some(&mac))?.trim());
    copy_file(&bin.join("MeltypeIME"), &app.join("Contents/MacOS/Meltype"))?;
    // 入力ソースの登録をやり直す小さな道具 (#134)。導入時に入れ替えたあとに呼ぶ。
    if rust_core {
        copy_file(
            Path::new(&register_helper),
            &app.join("Contents/MacOS/MeltypeRegisterInputSource"),
        )?;
        copy_file(
            Path::new(&select_helper),
            &app.join("Contents/MacOS/MeltypeSelectInputSource"),
        )?;
    } else {
        copy_file(
            &bin.join("RegisterInputSource"),
            &app.join("Contents/MacOS/MeltypeRegisterInputSource"),
        )?;
    }
    // azooKeyが使うllama.frameworkなどの動的なフレームワークも同梱する。
    // 入れていなかったため、1.0.0は起動できなかった (#13)。
    for framework in sorted_entries(&bin, ".framework") {
        let name = framework.file_name().unwrap().to_owned();
        copy_tree(&framework, &app.join("Contents/Frameworks").join(name))?;
    }
    let executable = app.join("Contents/MacOS/Meltype");
    // Swift 6.2以降は、古いmacOS向けの互換ライブラリを@rpathで読む。
    // macOS 26はOSに入っているが、13〜15では無いのでツールチェーンから同梱する (#20)。
    let swift_path = output("xcrun", &["--find", "swift"], None)?;
    let toolchain_libs = Path::new(swift_path.trim())
        .parent()
        .map(|parent| parent.join("../lib"))
        .unwrap_or_default();
    let libraries = rpath_libraries(&output(
        "otool",
        &["-L", &executable.to_string_lossy()],
        None,
    )?);
    for name in &libraries {
        if !name.starts_with("libswift")
            || !name.ends_with(".dylib")
            || app.join("Contents/Frameworks").join(name).exists()
        {
            continue;
        }
        let mut candidates: Vec<PathBuf> = sorted_entries(&toolchain_libs, "")
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|file| file.to_string_lossy().starts_with("swift-"))
            })
            .map(|dir| dir.join("macosx").join(name))
            .collect();
        candidates.push(toolchain_libs.join("swift/macosx").join(name));
        if let Some(found) = candidates.into_iter().find(|path| path.exists()) {
            copy_file(&found, &app.join("Contents/Frameworks").join(name))?;
        }
    }
    // 実行ファイルの隣だけでなく、Contents/Frameworksも探すようにする。
    let _ = run(
        "install_name_tool",
        &[
            "-add_rpath",
            "@executable_path/../Frameworks",
            &executable.to_string_lossy(),
        ],
    );
    // Xcodeのツールチェーン内のSwift互換ライブラリを先に見に行くと、配布・テスト環境で
    // XProtectに止められることがある。同梱済みなので絶対パスのrpathは消す。
    for rpath in rpaths(&output(
        "otool",
        &["-l", &executable.to_string_lossy()],
        None,
    )?) {
        if rpath.starts_with("/Applications/Xcode.app/") && rpath.contains("/usr/lib/swift") {
            let _ = run(
                "install_name_tool",
                &["-delete_rpath", &rpath, &executable.to_string_lossy()],
            );
        }
    }
    // @rpathで読み込むライブラリが全部Contents/Frameworksにあるか確かめる（無ければ配布しない）。
    let mut missing = false;
    for name in rpath_libraries(&output(
        "otool",
        &["-L", &executable.to_string_lossy()],
        None,
    )?) {
        if !app.join("Contents/Frameworks").join(&name).exists() {
            eprintln!("同梱されていないライブラリ: @rpath/{name}");
            missing = true;
        }
    }
    if missing {
        return Err("Meltype.app に必要なライブラリが足りません".into());
    }
    copy_file(
        &build.join("native/MeltypeNative.dylib"),
        &app.join("Contents/Frameworks/libMeltypeNative.dylib"),
    )?;
    copy_file(
        &mac.join("Resources/Info.plist"),
        &app.join("Contents/Info.plist"),
    )?;
    plist_set(&app, "CFBundleShortVersionString", &version)?;
    if rust_core {
        copy_file(
            &root.join("assets/branding/meltype-flash.tiff"),
            &app.join("Contents/Resources/icon.tiff"),
        )?;
    } else {
        copy_file(
            &mac.join("Resources/icon.tiff"),
            &app.join("Contents/Resources/icon.tiff"),
        )?;
    }
    // システム設定の入力ソースの一覧に出す名前。
    for language in ["ja.lproj", "en.lproj"] {
        copy_tree(
            &mac.join("Resources").join(language),
            &app.join("Contents/Resources").join(language),
        )?;
    }
    if rust_core {
        plist_set(&app, "CFBundleName", "Meltype-FLASH")?;
        plist_set(&app, "CFBundleDisplayName", "Meltype-FLASH")?;
        for language in ["ja", "en"] {
            let strings = app.join(format!(
                "Contents/Resources/{language}.lproj/InfoPlist.strings"
            ));
            let text = fs::read_to_string(&strings)
                .map_err(|error| format!("{} を読めません: {error}", strings.display()))?;
            fs::write(
                &strings,
                text.replace("= \"Meltype\";", "= \"Meltype-FLASH\";"),
            )
            .map_err(|error| format!("{} を書けません: {error}", strings.display()))?;
        }
    }
    // azooKeyの辞書などのリソース（Swift Packageのリソースバンドル）。
    for bundle in sorted_entries(&bin, ".bundle") {
        let name = bundle.file_name().unwrap().to_owned();
        copy_tree(&bundle, &app.join("Contents/Resources").join(name))?;
    }
    // 署名: MELTYPE_MAC_IDENTITY（Developer ID Applicationの証明書の名前）があれば
    // 配布用に署名する（Hardened Runtime・タイムスタンプ付き。公証は別工程）。
    // 無ければ自分のMacで使うための署名。
    match std::env::var("MELTYPE_MAC_IDENTITY") {
        Ok(identity) if !identity.is_empty() => {
            for item in sorted_entries(&app.join("Contents/Frameworks"), "") {
                run(
                    "codesign",
                    &[
                        "--force",
                        "--sign",
                        &identity,
                        "--options",
                        "runtime",
                        "--timestamp",
                        &item.to_string_lossy(),
                    ],
                )?;
            }
            run(
                "codesign",
                &[
                    "--force",
                    "--deep",
                    "--sign",
                    &identity,
                    "--options",
                    "runtime",
                    "--timestamp",
                    &app.to_string_lossy(),
                ],
            )?;
            println!("配布用に署名しました: {identity}");
        }
        _ => run(
            "codesign",
            &["--force", "--deep", "--sign", "-", &app.to_string_lossy()],
        )?,
    }
    println!("作成しました: {}", app.display());

    if install {
        install_built(&app)?;
    }
    Ok(())
}

fn publish_native(root: &Path, mac: &Path, rid: &str, version: &str) -> Result<(), String> {
    // リポジトリのnuget.configはNuGetを使わない設定（Windowsの開発環境用）なので、
    // NativeAOTのコンパイラを取るためにnuget.orgを指定する。
    run_in(
        "dotnet",
        &[
            "publish",
            &root
                .join("src/Meltype.Mac.Native/Meltype.Mac.Native.csproj")
                .to_string_lossy(),
            "-c",
            "Release",
            "-r",
            rid,
            "-p:PublishAot=true",
            "-p:NativeLib=Shared",
            "-p:StripSymbols=true",
            &format!("-p:Version={version}"),
            "--source",
            "https://api.nuget.org/v3/index.json",
            "-o",
            &mac.join("build/native").to_string_lossy(),
        ],
        Some(mac),
        &[],
    )
}

fn plist_set(app: &Path, key: &str, value: &str) -> Result<(), String> {
    run(
        "/usr/libexec/PlistBuddy",
        &[
            "-c",
            &format!("Set :{key} {value}"),
            &app.join("Contents/Info.plist").to_string_lossy(),
        ],
    )
}

fn install_built(app: &Path) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("HOME が設定されていません。")?;
    let target = home.join("Library/Input Methods/Meltype.app");
    install_app(&mut CommandRunner, app, &target)?;
    println!("インストールしました: {}", target.display());
    // 入力ソースの「+」の一覧にMeltypeが出ないMacがある (macOS 26、#21)。
    run(
        &target.join("Contents/MacOS/Meltype").to_string_lossy(),
        &["--register-input-source"],
    )?;
    println!("Meltype の入力ソースの登録処理を実行しました");
    // 入力ソースの登録をやり直す (#134)。
    let tool = target.join("Contents/MacOS/MeltypeRegisterInputSource");
    if run(&tool.to_string_lossy(), &[&target.to_string_lossy()]).is_err() {
        eprintln!("入力ソースに登録できませんでした。ログアウトしてログインし直すと直ります。");
    }
    run(LSREGISTER, &["-f", &target.to_string_lossy()])?;
    // ビルド側のコピーが入力ソース追加ダイアログに出ないようにする。
    let _ = run(LSREGISTER, &["-u", &app.to_string_lossy()]);
    if std::env::var("MELTYPE_SKIP_START").as_deref() != Ok("1") {
        start_input_method(
            &mut CommandRunner,
            &target,
            &start_log_dir(&home),
            &mut std::thread::sleep,
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        )?;
    }
    println!("初めてのときは、いったんログアウトしてログインし直してから、");
    println!("システム設定 → キーボード → 入力ソース →「編集…」→「+」→ 日本語 → Meltype を追加してください。");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_validation_matches_old_script() {
        for valid in ["1.2.3", "0.1.0-pre.3", "1.2.3.4", "10.20.30-rc-1"] {
            assert!(valid_version(valid), "{valid}");
        }
        for invalid in ["", "1.2", "v1.2.3", "1.2.x", "1.2.3+", "1.2.3-", "1.2.3 "] {
            assert!(!valid_version(invalid), "{invalid}");
        }
    }

    #[test]
    fn otool_parsing_extracts_rpath_libraries_and_rpaths() {
        let libraries = "Meltype:\n\t@rpath/libswiftCore.dylib (compatibility version 1.0.0)\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n\t@rpath/llama.framework/Versions/A/llama (compatibility version 0.0.0)\n";
        assert_eq!(
            rpath_libraries(libraries),
            ["libswiftCore.dylib", "llama.framework/Versions/A/llama"]
        );
        let load_commands = "Load command 10\n          cmd LC_RPATH\n      cmdsize 48\n         path /Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx (offset 12)\nLoad command 11\n          cmd LC_RPATH\n         path @executable_path/../Frameworks (offset 12)\n";
        assert_eq!(
            rpaths(load_commands),
            [
                "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx",
                "@executable_path/../Frameworks"
            ]
        );
    }
}

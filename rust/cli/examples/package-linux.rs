// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Rust IBusの配布フォルダーからZIP・deb・rpmを作る（旧rust/package-linux.py）。
//! 導入は同梱の meltype-flash --ibus-install で行うため、install.shは含めず、
//! deb/rpmの依存にもpython3・zenity（どちらも実行時に使わない）は入れない。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example package-linux -- \
//!     linux/build/Meltype-flash-linux linux/build --version 1.2.3 --arch amd64 --formats deb rpm

#[allow(dead_code)]
#[path = "shared/common.rs"]
mod common;

use common::{copy_tree, repo_root, shell_quote};
use std::collections::BTreeSet;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const TARGET: &str = "/usr/libexec/meltype-flash/ibus";
const EXECUTABLES: &[&str] = &["meltype-ibus", "meltype-flash", "meltype-rs"];
// GUIがdlopenするライブラリはELFの自動依存検出に現れない。
const DEB_DEPENDS: &str =
    "ibus, xdg-utils, libc6 (>= 2.39), libgcc-s1, libstdc++6, libibus-1.0-5, \
libglib2.0-0t64 | libglib2.0-0, libdbus-1-3, \
libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, \
libxkbcommon-x11-0, libegl1, libgl1, libwayland-client0, libwayland-egl1";
const RPM_DLOPEN: &[&str] = &[
    "libdbus-1.so.3",
    "libX11.so.6",
    "libX11-xcb.so.1",
    "libXcursor.so.1",
    "libXi.so.6",
    "libxkbcommon.so.0",
    "libxkbcommon-x11.so.0",
    "libEGL.so.1",
    "libGL.so.1",
    "libwayland-client.so.0",
    "libwayland-egl.so.1",
];

/// 外部コマンドの実行口。テストでは偽物に差し替えてdpkg-deb/rpmbuildを呼ばずに確かめる。
trait Runner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<(), String>;
    fn output(&mut self, program: &str, args: &[String]) -> Result<String, String>;
}

struct RealRunner;

impl Runner for RealRunner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<(), String> {
        let status = Command::new(program)
            .args(args)
            .status()
            .map_err(|error| format!("{program} を実行できません: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "{program} {} が失敗しました (終了コード {})",
                args.join(" "),
                status.code().unwrap_or(1)
            ))
        }
    }

    fn output(&mut self, program: &str, args: &[String]) -> Result<String, String> {
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(|error| format!("{program} を実行できません: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "{program} {} が失敗しました (終了コード {})",
                args.join(" "),
                output.status.code().unwrap_or(1)
            ));
        }
        String::from_utf8(output.stdout)
            .map_err(|_| format!("{program} の出力がUTF-8ではありません"))
    }
}

fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|error| format!("{} の権限を設定できません: {error}", path.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

fn file_mode(metadata: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        metadata.permissions().mode()
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        0o100644
    }
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("{} を作れません: {error}", parent.display()))?;
    }
    fs::write(path, text).map_err(|error| format!("{} を書けません: {error}", path.display()))?;
    // umaskが厳しい環境でも生成ファイルは644にする（desktop等は利用者が読む）。
    set_mode(path, 0o644)
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                result.push(path.clone());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    stack.push(path);
                }
            }
        }
    }
    result.sort();
    result
}

const METAINFO: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<component type=\"desktop-application\">\n\
<id>io.github.appipinopi.MeltypeFlash</id>\n\
<pkgname>meltype-flash</pkgname>\n\
<metadata_license>CC0-1.0</metadata_license>\n\
<project_license>GPL-3.0-or-later</project_license>\n\
<name>Meltype-FLASH</name>\n\
<name xml:lang=\"ja\">Meltype-FLASH</name>\n\
<summary>Japanese input method and settings</summary>\n\
<summary xml:lang=\"ja\">日本語入力とアプリごとの入力設定</summary>\n\
<description><p>Japanese input with automatic language detection and Mozc conversion.</p>\
<p xml:lang=\"ja\">入力言語の自動判定とMozc変換を備えた日本語入力です。アプリごとの設定や更新方法を選べます。</p></description>\n\
<icon type=\"stock\">meltype-flash</icon>\n\
<categories><category>Settings</category><category>Utility</category></categories>\n\
<launchable type=\"desktop-id\">meltype-flash.desktop</launchable>\n\
<url type=\"homepage\">https://github.com/appipinopi/Meltype-Flash</url>\n\
</component>\n";

/// DEP-11カタログ。旧Python版がElementTreeで組み立てた構造と同じにする
/// （日本語descriptionは段落ではなくdescription全体へ言語を付ける）。
const CATALOG: &str = "<?xml version='1.0' encoding='utf-8'?>\n\
<components version=\"1.0\" origin=\"meltype-flash\">\
<component type=\"desktop-application\">\
<id>io.github.appipinopi.MeltypeFlash</id>\
<pkgname>meltype-flash</pkgname>\
<metadata_license>CC0-1.0</metadata_license>\
<project_license>GPL-3.0-or-later</project_license>\
<name>Meltype-FLASH</name>\
<name xml:lang=\"ja\">Meltype-FLASH</name>\
<summary>Japanese input method and settings</summary>\
<summary xml:lang=\"ja\">日本語入力とアプリごとの入力設定</summary>\
<description><p>Japanese input with automatic language detection and Mozc conversion.</p></description>\
<icon type=\"stock\">meltype-flash</icon>\
<categories><category>Settings</category><category>Utility</category></categories>\
<launchable type=\"desktop-id\">meltype-flash.desktop</launchable>\
<url type=\"homepage\">https://github.com/appipinopi/Meltype-Flash</url>\
<icon type=\"remote\" width=\"256\" height=\"256\">https://raw.githubusercontent.com/appipinopi/Meltype-Flash/541ec617ecefe569730b9f26d43b1f22eb0b3833/assets/branding/meltype-flash-256.png</icon>\
<description xml:lang=\"ja\"><p>入力言語の自動判定とMozc変換を備えた日本語入力です。アプリごとの設定や更新方法を選べます。</p></description>\
</component></components>";

fn stage_payload(bundle: &Path, root: &Path, runner: &mut impl Runner) -> Result<(), String> {
    let app = root.join(TARGET.trim_start_matches('/'));
    copy_tree(bundle, &app)?;
    for path in walk(root) {
        let mode = if path.is_dir() { 0o755 } else { 0o644 };
        set_mode(&path, mode)?;
    }
    for name in EXECUTABLES {
        set_mode(&app.join(name), 0o755)?;
    }
    let helper = app.join("mozc/meltype_mozc_helper");
    if helper.exists() {
        set_mode(&helper, 0o755)?;
    }
    // ステージ先ではなく、導入後の絶対パスを埋め込む。
    let bundle_absolute = fs::canonicalize(bundle)
        .map_err(|error| format!("{} を解決できません: {error}", bundle.display()))?;
    let component = runner.output(
        &bundle_absolute.join("meltype-ibus").to_string_lossy(),
        &[
            "--print-component".into(),
            "--component-executable".into(),
            format!("{TARGET}/meltype-ibus"),
        ],
    )?;
    write_file(
        &root.join("usr/share/ibus/component/meltype-flash.xml"),
        &component,
    )?;
    let desktop_text = format!(
        "[Desktop Entry]\nType=Application\nName=Meltype-FLASH 設定\nExec={TARGET}/meltype-flash\nIcon=meltype-flash\nStartupWMClass=meltype-flash\nCategories=Settings;Utility;\nTerminal=false\n"
    );
    write_file(
        &root.join("usr/share/applications/meltype-flash.desktop"),
        &desktop_text,
    )?;
    let icon = root.join("usr/share/icons/hicolor/256x256/apps/meltype-flash.png");
    if let Some(parent) = icon.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::copy(app.join("icon.png"), &icon).map_err(|error| error.to_string())?;
    write_file(
        &root.join("usr/share/metainfo/meltype-flash.metainfo.xml"),
        METAINFO,
    )?;
    // ローカルdebには配布リポジトリーのDEP-11一覧がないため、同じ情報を
    // OS用カタログにも収める。App Centerの導入済み一覧はpkgnameで照合する。
    // Ubuntu App CenterのDartローダーはxml/配下ではなく直下を読む。
    // 標準配置も維持し、両方のソフトウェアセンターへ同じ情報を渡す。
    write_file(
        &root.join("usr/share/swcatalog/xml/meltype-flash.xml"),
        CATALOG,
    )?;
    write_file(&root.join("usr/share/swcatalog/meltype-flash.xml"), CATALOG)?;
    // GNOMEはIBus名からこの固定名を探す（upstream #489）。
    write_file(
        &root.join("usr/share/applications/ibus-setup-meltype-flash.desktop"),
        &format!("{desktop_text}NoDisplay=true\nX-Meltype-Flash-IBus=true\n"),
    )?;
    // umaskが厳しい環境でもディレクトリは755にそろえる（dpkg-debの要件）。
    for path in walk(root) {
        if path.is_dir() {
            set_mode(&path, 0o755)?;
        }
    }
    Ok(())
}

fn make_deb(
    root: &Path,
    destination: &Path,
    version: &str,
    arch: &str,
    repo: &Path,
    runner: &mut impl Runner,
) -> Result<(), String> {
    if arch == "amd64" {
        let key = root.join("usr/share/keyrings/meltype-flash-archive-key.asc");
        if let Some(parent) = key.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::copy(repo.join("rust/meltype-flash-archive-key.asc"), &key)
            .map_err(|error| error.to_string())?;
        set_mode(&key, 0o644)?;
        write_file(
            &root.join("etc/apt/sources.list.d/meltype-flash.sources"),
            "Types: deb\nURIs: https://appipinopi.github.io/Meltype-Flash/apt\nSuites: stable\nComponents: main\nArchitectures: amd64\nSigned-By: /usr/share/keyrings/meltype-flash-archive-key.asc\n",
        )?;
    }
    let control = root.join("DEBIAN");
    fs::create_dir_all(&control).map_err(|error| error.to_string())?;
    let deb_version = version.replace("-pre.", "~pre.");
    let installed_kib: u64 = walk(root)
        .iter()
        .filter(|path| path.is_file())
        .map(|path| {
            fs::metadata(path)
                .map(|m| m.len())
                .unwrap_or(0)
                .div_ceil(1024)
        })
        .sum();
    write_file(
        &control.join("control"),
        &format!(
            "Package: meltype-flash\nVersion: {deb_version}\nArchitecture: {arch}\nMaintainer: appipinopi <appipinopi@users.noreply.github.com>\nSection: utils\nPriority: optional\nInstalled-Size: {installed_kib}\nDepends: {DEB_DEPENDS}\nRecommends: fonts-noto-cjk, xdg-desktop-portal\nHomepage: https://github.com/appipinopi/Meltype-Flash\nDescription: Meltype-FLASH Rust Japanese input method\n Rust IBus engine and settings. Sign out and select Meltype-FLASH after installation.\n"
        ),
    )?;
    // プロセス・入力ソース・個人データを変更せず、システムのキャッシュだけを更新する。
    for name in ["postinst", "postrm"] {
        let script = control.join(name);
        write_file(
            &script,
            "#!/bin/sh\nset -e\nif command -v ibus >/dev/null 2>&1; then\n  ibus write-cache --system >/dev/null 2>&1 || true\nfi\nif command -v appstreamcli >/dev/null 2>&1; then\n  appstreamcli refresh-cache --force >/dev/null 2>&1 || true\nfi\nexit 0\n",
        )?;
        set_mode(&script, 0o755)?;
    }
    set_mode(&control, 0o755)?;
    for path in walk(root) {
        if path.is_dir() {
            set_mode(&path, 0o755)?;
        }
    }
    runner.run(
        "dpkg-deb",
        &[
            "--root-owner-group".into(),
            "-Zxz".into(),
            "--build".into(),
            root.to_string_lossy().into_owned(),
            destination.to_string_lossy().into_owned(),
        ],
    )
}

fn make_rpm(
    root: &Path,
    destination: &Path,
    version: &str,
    arch: &str,
    stage: &Path,
    runner: &mut impl Runner,
) -> Result<(), String> {
    let rpm_arch = match arch {
        "amd64" => "x86_64",
        _ => "aarch64",
    };
    let rpm_version = version.replace("-pre.", "~pre.");
    let mut files = Vec::new();
    for path in walk(root) {
        let relative = format!(
            "/{}",
            path.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        );
        if path.is_dir() {
            // 共有ディレクトリーはIBusやデスクトップ側のパッケージが所有する。
            if relative.starts_with("/usr/libexec/meltype-flash") {
                files.push(format!("%dir {relative}"));
            }
        } else {
            let license = if path.file_name().is_some_and(|name| name == "LICENSE") {
                "%license "
            } else {
                ""
            };
            files.push(format!("{license}{relative}"));
        }
    }
    let required = RPM_DLOPEN
        .iter()
        .map(|name| format!("{name}()(64bit)"))
        .collect::<Vec<_>>()
        .join(", ");
    let spec = stage.join("meltype-flash.spec");
    write_file(
        &spec,
        &format!(
            "%global debug_package %{{nil}}\n%global _build_id_links none\n# 公開済みのELFをstrip・書き換えせず、ELF依存の自動抽出は残す。\n%global __os_install_post %{{nil}}\nName: meltype-flash\nVersion: {rpm_version}\nRelease: 1\nSummary: Meltype-FLASH Rust Japanese input method\nLicense: GPL-3.0-or-later\nURL: https://github.com/appipinopi/Meltype-Flash\nRequires: ibus, xdg-utils, glibc >= 2.39, {required}\nRecommends: xdg-desktop-portal\n\n%description\nRust IBus engine and settings.\nSign out and select Meltype-FLASH after installation.\n\n%install\nmkdir -p %{{buildroot}}\ncp -a {}/. %{{buildroot}}/\n\n%files\n%defattr(-,root,root,-)\n{}\n",
            shell_quote(root),
            files.join("\n")
        ),
    )?;
    let rpm_output = stage.join("rpms");
    runner.run(
        "rpmbuild",
        &[
            "-bb".into(),
            "--target".into(),
            rpm_arch.into(),
            "--define".into(),
            "_rpmformat 4".into(),
            "--define".into(),
            format!("_topdir {}", stage.join("rpmbuild").display()),
            "--define".into(),
            format!("_rpmdir {}", rpm_output.display()),
            spec.to_string_lossy().into_owned(),
        ],
    )?;
    let produced: Vec<PathBuf> = walk(&rpm_output)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "rpm"))
        .collect();
    if produced.len() != 1 || produced[0].file_name() != destination.file_name() {
        return Err(format!("Unexpected RPM output: {produced:?}"));
    }
    fs::copy(&produced[0], destination).map_err(|error| error.to_string())?;
    Ok(())
}

/// CRC-32（ZIP用）。圧縮はせずstoredで収める（中身は旧Python版のZIPと同じ）。
fn crc32(bytes: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (index, entry) in table.iter_mut().enumerate() {
        let mut value = index as u32;
        for _ in 0..8 {
            value = if value & 1 != 0 {
                0xedb88320 ^ (value >> 1)
            } else {
                value >> 1
            };
        }
        *entry = value;
    }
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc = table[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    crc ^ 0xffff_ffff
}

/// Unix時刻（UTC）からZIPのDOS日付・時刻へ。
fn dos_datetime(unix_seconds: i64) -> (u16, u16) {
    let days = unix_seconds.div_euclid(86_400);
    let seconds = unix_seconds.rem_euclid(86_400);
    // 1970-01-01からの日数を年月日へ（Howard Hinnantのcivil_from_days）。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    if month <= 2 {
        year += 1;
    }
    let year = year.clamp(1980, 2107) as u16;
    let date = ((year - 1980) << 9) | ((month as u16) << 5) | day as u16;
    let time = (((seconds / 3600) as u16) << 11)
        | ((((seconds % 3600) / 60) as u16) << 5)
        | ((seconds % 60 / 2) as u16);
    (date, time)
}

fn write_zip(bundle: &Path, destination: &Path) -> Result<(), String> {
    let mut archive: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    let mut count = 0u16;
    for path in walk(bundle) {
        if !path.is_file() {
            continue;
        }
        let relative = path
            .strip_prefix(bundle)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let name = format!("Meltype-flash-linux/{relative}");
        let bytes =
            fs::read(&path).map_err(|error| format!("{} を読めません: {error}", path.display()))?;
        if bytes.len() >= u32::MAX as usize {
            return Err(format!("{} が大きすぎます", path.display()));
        }
        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let (date, time) = dos_datetime(modified);
        let crc = crc32(&bytes);
        let size = bytes.len() as u32;
        let flags: u16 = if name.is_ascii() { 0 } else { 0x800 };
        let offset = archive.len() as u32;
        let push = |target: &mut Vec<u8>, values: &[u8]| target.extend_from_slice(values);
        push(&mut archive, &0x0403_4b50u32.to_le_bytes());
        push(&mut archive, &20u16.to_le_bytes()); // version needed
        push(&mut archive, &flags.to_le_bytes());
        push(&mut archive, &0u16.to_le_bytes()); // stored
        push(&mut archive, &time.to_le_bytes());
        push(&mut archive, &date.to_le_bytes());
        push(&mut archive, &crc.to_le_bytes());
        push(&mut archive, &size.to_le_bytes());
        push(&mut archive, &size.to_le_bytes());
        push(&mut archive, &(name.len() as u16).to_le_bytes());
        push(&mut archive, &0u16.to_le_bytes()); // extra
        push(&mut archive, name.as_bytes());
        push(&mut archive, &bytes);

        push(&mut central, &0x0201_4b50u32.to_le_bytes());
        push(&mut central, &((3u16 << 8) | 20).to_le_bytes()); // made by unix, version 2.0
        push(&mut central, &20u16.to_le_bytes());
        push(&mut central, &flags.to_le_bytes());
        push(&mut central, &0u16.to_le_bytes());
        push(&mut central, &time.to_le_bytes());
        push(&mut central, &date.to_le_bytes());
        push(&mut central, &crc.to_le_bytes());
        push(&mut central, &size.to_le_bytes());
        push(&mut central, &size.to_le_bytes());
        push(&mut central, &(name.len() as u16).to_le_bytes());
        push(&mut central, &0u16.to_le_bytes()); // extra
        push(&mut central, &0u16.to_le_bytes()); // comment
        push(&mut central, &0u16.to_le_bytes()); // disk
        push(&mut central, &0u16.to_le_bytes()); // internal attrs
        push(&mut central, &(file_mode(&metadata) << 16).to_le_bytes());
        push(&mut central, &offset.to_le_bytes());
        push(&mut central, name.as_bytes());
        count += 1;
    }
    let central_offset = archive.len() as u32;
    let central_size = central.len() as u32;
    archive.extend_from_slice(&central);
    archive.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&central_size.to_le_bytes());
    archive.extend_from_slice(&central_offset.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    fs::write(destination, archive)
        .map_err(|error| format!("{} を書けません: {error}", destination.display()))
}

fn valid_version(version: &str) -> bool {
    // ^\d+\.\d+\.\d+(?:-pre\.\d+)?$
    let (core, pre) = match version.split_once("-pre.") {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let numeric = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| numeric(part)) && pre.is_none_or(numeric)
}

fn package(
    bundle: &Path,
    output: &Path,
    version: &str,
    arch: &str,
    formats: &[String],
    repo: &Path,
    runner: &mut impl Runner,
) -> Result<(), String> {
    if !matches!(arch, "amd64" | "arm64") || !valid_version(version) {
        return Err("Invalid architecture or version".into());
    }
    let format_set: BTreeSet<&str> = formats.iter().map(String::as_str).collect();
    if formats.is_empty()
        || format_set.len() != formats.len()
        || !format_set.is_subset(&BTreeSet::from(["zip", "deb", "rpm"]))
    {
        return Err("Invalid package formats".into());
    }
    for name in [
        "meltype-ibus",
        "meltype-flash",
        "meltype-rs",
        "icon.png",
        "LICENSE",
        "THIRD-PARTY-NOTICES.md",
    ] {
        if !bundle.join(name).is_file() {
            return Err(format!("Missing bundle member: {name}"));
        }
    }
    let machine: u16 = if arch == "amd64" { 62 } else { 183 };
    for name in EXECUTABLES {
        let header = fs::read(bundle.join(name))
            .map_err(|error| error.to_string())?
            .into_iter()
            .take(20)
            .collect::<Vec<_>>();
        if header.len() < 20
            || header[..6] != [0x7f, b'E', b'L', b'F', 2, 1]
            || u16::from_le_bytes([header[18], header[19]]) != machine
        {
            return Err(format!("Wrong ELF architecture: {name}"));
        }
    }
    let label = if arch == "amd64" { "x64" } else { "arm64" };
    let filename = |kind: &str| match kind {
        "zip" => format!("Meltype-flash-Linux-{label}.zip"),
        "deb" => format!("meltype-flash_{version}_{arch}.deb"),
        _ => format!(
            "meltype-flash-{}-1.{}.rpm",
            version.replace("-pre.", "~pre."),
            if arch == "amd64" { "x86_64" } else { "aarch64" }
        ),
    };
    for kind in formats {
        let destination = output.join(filename(kind));
        if destination.exists() {
            return Err(format!("File exists: {}", destination.display()));
        }
    }
    let stage = tempfile::Builder::new()
        .prefix("meltype-flash-package-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    let artifacts = stage.path().join("artifacts");
    fs::create_dir_all(&artifacts).map_err(|error| error.to_string())?;
    if format_set.contains("zip") {
        write_zip(bundle, &artifacts.join(filename("zip")))?;
    }
    if format_set.contains("deb") || format_set.contains("rpm") {
        let payload = stage.path().join("payload");
        fs::create_dir_all(&payload).map_err(|error| error.to_string())?;
        set_mode(&payload, 0o755)?;
        stage_payload(bundle, &payload, runner)?;
        if format_set.contains("rpm") {
            make_rpm(
                &payload,
                &artifacts.join(filename("rpm")),
                version,
                arch,
                stage.path(),
                runner,
            )?;
        }
        if format_set.contains("deb") {
            make_deb(
                &payload,
                &artifacts.join(filename("deb")),
                version,
                arch,
                repo,
                runner,
            )?;
        }
    }
    // 全形式の生成後に出力する。失敗した部分生成物を完成品として残さない。
    fs::create_dir_all(output)
        .map_err(|error| format!("{} を作れません: {error}", output.display()))?;
    for kind in formats {
        let name = filename(kind);
        let from = artifacts.join(&name);
        let to = output.join(&name);
        if fs::rename(&from, &to).is_err() {
            fs::copy(&from, &to).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

const USAGE: &str = "Usage: package-linux <bundle> <output> --version <version> --arch <amd64|arm64> [--formats zip deb rpm]";

fn parse_args(args: &[String]) -> Result<(PathBuf, PathBuf, String, String, Vec<String>), String> {
    let mut positional = Vec::new();
    let mut version = None;
    let mut arch = None;
    let mut formats = vec!["zip".to_string(), "deb".to_string()];
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--version" => {
                index += 1;
                version = Some(args.get(index).ok_or(USAGE)?.clone());
            }
            "--arch" => {
                index += 1;
                let value = args.get(index).ok_or(USAGE)?.clone();
                if !matches!(value.as_str(), "amd64" | "arm64") {
                    return Err(USAGE.into());
                }
                arch = Some(value);
            }
            "--formats" => {
                formats = Vec::new();
                while let Some(value) = args.get(index + 1) {
                    if value.starts_with("--") {
                        break;
                    }
                    if !matches!(value.as_str(), "zip" | "deb" | "rpm") {
                        return Err(USAGE.into());
                    }
                    formats.push(value.clone());
                    index += 1;
                }
                if formats.is_empty() {
                    return Err(USAGE.into());
                }
            }
            other if other.starts_with("--") => return Err(USAGE.into()),
            other => positional.push(other.to_string()),
        }
        index += 1;
    }
    if positional.len() != 2 {
        return Err(USAGE.into());
    }
    Ok((
        PathBuf::from(&positional[0]),
        PathBuf::from(&positional[1]),
        version.ok_or(USAGE)?,
        arch.ok_or(USAGE)?,
        formats,
    ))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = parse_args(&args).and_then(|(bundle, output, version, arch, formats)| {
        package(
            &bundle,
            &output,
            &version,
            &arch,
            &formats,
            &repo_root(),
            &mut RealRunner,
        )
    });
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeRunner {
        calls: Vec<String>,
        fail_native: bool,
        deb_control: String,
        rpm_spec: String,
    }

    impl Runner for FakeRunner {
        fn run(&mut self, program: &str, args: &[String]) -> Result<(), String> {
            self.calls.push(format!("{program} {}", args.join(" ")));
            if self.fail_native {
                return Err("build failed".into());
            }
            match program {
                "dpkg-deb" => {
                    let root = Path::new(&args[args.len() - 2]);
                    self.deb_control = fs::read_to_string(root.join("DEBIAN/control")).unwrap();
                    // payloadの中身もここで確かめる（ステージは生成後に消える）。
                    let app = root.join("usr/libexec/meltype-flash/ibus");
                    assert!(app.join("LICENSE").is_file());
                    assert!(!app.join("install.sh").exists());
                    let xml =
                        fs::read_to_string(root.join("usr/share/ibus/component/meltype-flash.xml"))
                            .unwrap();
                    assert!(xml.contains("/usr/libexec/meltype-flash/ibus/meltype-ibus"));
                    let setup = fs::read_to_string(
                        root.join("usr/share/applications/ibus-setup-meltype-flash.desktop"),
                    )
                    .unwrap();
                    assert!(setup.contains("Exec=/usr/libexec/meltype-flash/ibus/meltype-flash\n"));
                    assert!(setup.contains("NoDisplay=true\n"));
                    assert!(setup.contains("X-Meltype-Flash-IBus=true\n"));
                    assert_eq!(
                        fs::read(root.join("usr/share/swcatalog/xml/meltype-flash.xml")).unwrap(),
                        fs::read(root.join("usr/share/swcatalog/meltype-flash.xml")).unwrap()
                    );
                    let catalog =
                        fs::read_to_string(root.join("usr/share/swcatalog/xml/meltype-flash.xml"))
                            .unwrap();
                    assert!(catalog.contains("<pkgname>meltype-flash</pkgname>"));
                    assert!(catalog.contains("<description xml:lang=\"ja\"><p>"));
                    for hook in ["postinst", "postrm"] {
                        let script = fs::read_to_string(root.join("DEBIAN").join(hook)).unwrap();
                        assert!(script.contains("appstreamcli refresh-cache --force"));
                    }
                    fs::write(&args[args.len() - 1], "deb fixture").unwrap();
                    Ok(())
                }
                "rpmbuild" => {
                    assert_eq!(&args[..3], ["-bb", "--target", "x86_64"]);
                    assert!(args.iter().any(|arg| arg == "_rpmformat 4"));
                    let spec = Path::new(args.last().unwrap());
                    self.rpm_spec = fs::read_to_string(spec).unwrap();
                    let rpmdir = args
                        .iter()
                        .find_map(|arg| arg.strip_prefix("_rpmdir "))
                        .unwrap();
                    let produced =
                        Path::new(rpmdir).join("x86_64/meltype-flash-1.0.0-1.x86_64.rpm");
                    fs::create_dir_all(produced.parent().unwrap()).unwrap();
                    fs::write(produced, "rpm fixture").unwrap();
                    Ok(())
                }
                other => Err(format!("unexpected command: {other}")),
            }
        }

        fn output(&mut self, program: &str, args: &[String]) -> Result<String, String> {
            self.calls.push(format!("{program} {}", args.join(" ")));
            assert_eq!(
                args,
                [
                    "--print-component",
                    "--component-executable",
                    "/usr/libexec/meltype-flash/ibus/meltype-ibus"
                ]
            );
            Ok("<component><exec>/usr/libexec/meltype-flash/ibus/meltype-ibus --ibus</exec></component>".into())
        }
    }

    fn fixture_bundle(root: &Path, machine: u16) -> PathBuf {
        let bundle = root.join("bundle");
        fs::create_dir_all(&bundle).unwrap();
        let mut elf = vec![0x7f, b'E', b'L', b'F', 2, 1];
        elf.resize(18, 0);
        elf.extend_from_slice(&machine.to_le_bytes());
        for name in EXECUTABLES {
            fs::write(bundle.join(name), &elf).unwrap();
        }
        for name in ["icon.png", "LICENSE", "THIRD-PARTY-NOTICES.md"] {
            fs::write(bundle.join(name), "fixture").unwrap();
        }
        bundle
    }

    #[test]
    fn architecture_and_debian_contents() {
        let root = tempfile::tempdir().unwrap();
        let bundle = fixture_bundle(root.path(), 183);
        let output = root.path().join("output");
        let mut runner = FakeRunner::default();
        let error = package(
            &bundle,
            &output,
            "0.1.0-pre.2",
            "amd64",
            &["zip".into(), "deb".into()],
            root.path(),
            &mut runner,
        )
        .unwrap_err();
        assert!(error.contains("architecture"), "{error}");
        assert!(!output.exists());
        package(
            &bundle,
            &output,
            "0.1.0-pre.2",
            "arm64",
            &["zip".into(), "deb".into()],
            root.path(),
            &mut runner,
        )
        .unwrap();
        assert!(runner.deb_control.contains("Package: meltype-flash\n"));
        assert!(runner.deb_control.contains("Architecture: arm64\n"));
        assert!(runner.deb_control.contains("Version: 0.1.0~pre.2\n"));
        assert!(runner.deb_control.contains("libc6 (>= 2.39)"));
        assert!(runner.deb_control.contains("libx11-xcb1"));
        assert!(runner.deb_control.contains("libwayland-egl1"));
        assert!(!runner.deb_control.contains("python3"));
        assert!(!runner.deb_control.contains("zenity"));
        let zip = fs::read(output.join("Meltype-flash-Linux-arm64.zip")).unwrap();
        let text = String::from_utf8_lossy(&zip);
        assert!(text.contains("Meltype-flash-linux/meltype-flash"));
        assert!(!text.contains("install.sh"));
    }

    #[test]
    fn rpm_keeps_elf_dependencies_and_published_bytes() {
        let root = tempfile::tempdir().unwrap();
        let bundle = fixture_bundle(root.path(), 62);
        let output = root.path().join("output");
        let mut runner = FakeRunner::default();
        package(
            &bundle,
            &output,
            "1.0.0",
            "amd64",
            &["rpm".into()],
            root.path(),
            &mut runner,
        )
        .unwrap();
        assert!(runner
            .rpm_spec
            .contains("Name: meltype-flash\nVersion: 1.0.0\n"));
        assert!(runner.rpm_spec.contains("glibc >= 2.39"));
        assert!(runner.rpm_spec.contains("libX11-xcb.so.1()(64bit)"));
        assert!(runner.rpm_spec.contains("libEGL.so.1()(64bit)"));
        assert!(runner.rpm_spec.contains("%global __os_install_post %{nil}"));
        assert!(!runner.rpm_spec.contains("AutoReqProv: no"));
        assert!(!runner.rpm_spec.contains("python3"));
        assert!(!runner.rpm_spec.contains("zenity"));
        assert!(!runner.rpm_spec.contains("pkill"));
        assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
        assert!(package(
            &bundle,
            &output,
            "1.0.0",
            "amd64",
            &["rpm".into()],
            root.path(),
            &mut runner,
        )
        .is_err());
    }

    #[test]
    fn failed_native_build_leaves_no_partial_archive() {
        let root = tempfile::tempdir().unwrap();
        let bundle = fixture_bundle(root.path(), 62);
        let output = root.path().join("output");
        let mut runner = FakeRunner {
            fail_native: true,
            ..FakeRunner::default()
        };
        assert!(package(
            &bundle,
            &output,
            "1.0.0",
            "amd64",
            &["zip".into(), "deb".into()],
            root.path(),
            &mut runner,
        )
        .is_err());
        assert!(!output.exists());
    }

    #[test]
    fn crc32_and_dos_datetime_known_values() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(dos_datetime(0), (0x0021, 0)); // 1980-01-01 00:00 (下限)
                                                  // 2026-12-24 12:34:56 UTC
        let (date, time) = dos_datetime(1_798_115_696);
        assert_eq!(date, ((2026 - 1980) << 9) | (12 << 5) | 24);
        assert_eq!(time, (12 << 11) | (34 << 5) | 28);
    }
}

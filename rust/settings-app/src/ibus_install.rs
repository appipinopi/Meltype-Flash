// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Linux IBus版の明示導入。旧rust/ibus/install.shの置き換えで、配布フォルダーの
//! meltype-flash自身が `meltype-flash --ibus-install ...` で導入・削除を行う。
//! IBusの再起動や入力ソースの選択はしない。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const USAGE: &str = "Usage: meltype-flash --ibus-install [--system [--prefix /absolute/path]] [--keyboard-layout jp|us|default] [--uninstall]";
const FILES: &[&str] = &[
    "meltype-ibus",
    "meltype-flash",
    "meltype-rs",
    "LICENSE",
    "THIRD-PARTY-NOTICES.md",
    "README.md",
    "MIGRATION.md",
    "icon.png",
    ".meltype-flash-ibus",
    "mozc/meltype_mozc_helper",
    "mozc/MOZC-LICENSE.txt",
    "mozc/MOZC-CREDITS.html",
];
const EXECUTABLES: &[&str] = &[
    "meltype-ibus",
    "meltype-flash",
    "meltype-rs",
    "mozc/meltype_mozc_helper",
];
const COMPONENT_NAME: &str = "<name>org.freedesktop.IBus.MeltypeFlash</name>";
const DESKTOP_MARKER: &str = "X-Meltype-Flash-IBus=true";

#[derive(Debug, PartialEq)]
struct Options {
    system: bool,
    prefix: PathBuf,
    uninstall: bool,
    keyboard_layout: String,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        system: false,
        prefix: PathBuf::from("/usr"),
        uninstall: false,
        keyboard_layout: "jp".into(),
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--system" => options.system = true,
            "--uninstall" => options.uninstall = true,
            "--prefix" => {
                options.prefix = PathBuf::from(iter.next().ok_or(USAGE)?);
            }
            "--keyboard-layout" => {
                options.keyboard_layout = iter.next().ok_or(USAGE)?.clone();
            }
            _ => return Err(USAGE.into()),
        }
    }
    if !matches!(options.keyboard_layout.as_str(), "jp" | "us" | "default") {
        return Err("Keyboard layout must be jp, us or default.".into());
    }
    Ok(options)
}

/// 実行ファイルのある配布フォルダーを導入元として実行し、表示文を返す。
pub fn run(args: &[String]) -> Result<String, String> {
    let options = parse_args(args)?;
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let source = exe
        .parent()
        .ok_or("実行ファイルの場所が分かりません。")?
        .to_path_buf();
    let data = match std::env::var_os("XDG_DATA_HOME") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => {
            let home = std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .ok_or("HOME が設定されていません。")?;
            PathBuf::from(home).join(".local/share")
        }
    };
    install(&options, &source, &data, &mut |from, to| {
        fs::rename(from, to)
    })
}

type Rename<'a> = &'a mut dyn FnMut(&Path, &Path) -> std::io::Result<()>;

fn install(
    options: &Options,
    source: &Path,
    data: &Path,
    rename: Rename,
) -> Result<String, String> {
    if !data.is_absolute() {
        return Err("XDG_DATA_HOME must be absolute.".into());
    }
    let (target, components, applications) = if options.system {
        if !options.prefix.is_absolute() {
            return Err("Prefix must be absolute.".into());
        }
        (
            options.prefix.join("libexec/meltype-flash/ibus"),
            options.prefix.join("share/ibus/component"),
            options.prefix.join("share/applications"),
        )
    } else {
        (
            data.join("Meltype-flash/ibus"),
            data.join("ibus/component"),
            data.join("applications"),
        )
    };
    let component = components.join("meltype-flash.xml");
    let desktop = applications.join("ibus-setup-meltype-flash.desktop");

    check_directory(&target)?;
    check_directory(&target.join("mozc"))?;
    check_directory(&components)?;
    for file in FILES {
        check_file(&target.join(file))?;
    }
    check_file(&component)?;
    check_file(&desktop)?;
    if desktop.exists() && !file_has_line(&desktop, DESKTOP_MARKER) {
        return Err("Setup desktop file belongs to another application; keeping it.".into());
    }
    if component.exists() && !file_contains(&component, COMPONENT_NAME) {
        return Err("Component file belongs to another application; keeping it.".into());
    }

    if options.uninstall {
        return uninstall(&target, &component, &desktop);
    }

    for file in ["meltype-ibus", "meltype-flash", "meltype-rs", "icon.png"] {
        if !source.join(file).is_file() {
            return Err(format!("Missing {file}"));
        }
    }
    for dir in [&target, &components, &applications] {
        fs::create_dir_all(dir)
            .map_err(|error| format!("{} を作れません: {error}", dir.display()))?;
    }
    let stage = make_temp_dir(&target, ".meltype-flash-stage.")?;
    let mut state = State {
        stage: stage.clone(),
        changed: Vec::new(),
        temporary: None,
        desktop_temporary: None,
        desktop_backup: None,
        desktop_changed: false,
        complete: false,
    };
    let result = publish(
        options,
        source,
        &target,
        &components,
        &applications,
        &component,
        &desktop,
        &mut state,
        rename,
    );
    let cleanup = state.cleanup(&target, &desktop, rename);
    match (result, cleanup) {
        (Ok(message), Ok(())) => Ok(message),
        (Ok(_), Err(error)) => Err(error),
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(cleanup_error)) => Err(format!("{error}\n{cleanup_error}")),
    }
}

struct State {
    stage: PathBuf,
    changed: Vec<&'static str>,
    temporary: Option<PathBuf>,
    desktop_temporary: Option<PathBuf>,
    desktop_backup: Option<PathBuf>,
    desktop_changed: bool,
    complete: bool,
}

impl State {
    /// 旧install.shのEXITトラップ相当。未完了なら置き換えたファイルを旧版へ戻す。
    fn cleanup(&mut self, target: &Path, desktop: &Path, rename: Rename) -> Result<(), String> {
        let mut errors = Vec::new();
        let mut restore_failed = false;
        if !self.complete {
            for file in self.changed.iter().rev() {
                let old = self.stage.join("old").join(file);
                if old.is_file() {
                    if rename(&old, &target.join(file)).is_err() {
                        restore_failed = true;
                        errors.push(format!("Restore failed: {}", target.join(file).display()));
                    }
                } else {
                    let _ = fs::remove_file(target.join(file));
                }
            }
            if self.desktop_changed {
                if let Some(backup) = &self.desktop_backup {
                    if rename(backup, desktop).is_err() {
                        errors.push(format!(
                            "Setup backup retained for recovery: {}",
                            backup.display()
                        ));
                        self.desktop_backup = None;
                    }
                } else {
                    let _ = fs::remove_file(desktop);
                }
            }
        }
        for temporary in [
            self.desktop_temporary.take(),
            self.desktop_backup.take(),
            self.temporary.take(),
        ]
        .into_iter()
        .flatten()
        {
            let _ = fs::remove_file(temporary);
        }
        if restore_failed {
            // 旧版を復旧用に残す。新しい側だけ片付ける。
            let _ = fs::remove_dir_all(self.stage.join("new"));
            errors.push(format!(
                "Previous files retained for recovery: {}",
                self.stage.join("old").display()
            ));
        } else {
            let _ = fs::remove_dir_all(&self.stage);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn publish(
    options: &Options,
    source: &Path,
    target: &Path,
    components: &Path,
    applications: &Path,
    component: &Path,
    desktop: &Path,
    state: &mut State,
    rename: Rename,
) -> Result<String, String> {
    let stage = state.stage.clone();
    for dir in ["new/mozc", "old/mozc"] {
        fs::create_dir_all(stage.join(dir))
            .map_err(|error| format!("{} を作れません: {error}", stage.join(dir).display()))?;
    }
    let mut install_files: Vec<&'static str> = Vec::new();
    for file in FILES {
        let staged = stage.join("new").join(file);
        if *file == ".meltype-flash-ibus" {
            fs::write(&staged, "Meltype-FLASH IBus\n")
                .map_err(|error| format!("{} を書けません: {error}", staged.display()))?;
        } else if source.join(file).is_file() {
            fs::copy(source.join(file), &staged)
                .map_err(|error| format!("{file} を複写できません: {error}"))?;
        } else {
            continue;
        }
        let mode = if EXECUTABLES.contains(file) {
            0o755
        } else {
            0o644
        };
        fs::set_permissions(&staged, fs::Permissions::from_mode(mode))
            .map_err(|error| format!("{file} の権限を設定できません: {error}"))?;
        if target.join(file).is_file() {
            fs::copy(target.join(file), stage.join("old").join(file))
                .map_err(|error| format!("{file} を退避できません: {error}"))?;
        }
        install_files.push(file);
    }

    // 旧ファイルを置き換える前に新しい実行ファイルを検証する。登録内容には
    // ステージ先ではなく導入後の最終パスを埋め込む。
    let staged_engine = stage.join("new/meltype-ibus");
    let component_text = run_engine(
        &staged_engine,
        &[
            "--print-component",
            "--component-executable",
            &target.join("meltype-ibus").to_string_lossy(),
            "--keyboard-layout",
            &options.keyboard_layout,
        ],
    )?;
    if !component_text.contains("<component>") || !component_text.contains("</component>") {
        return Err("Invalid IBus component output.".into());
    }
    let temporary = write_temp_file(components, ".meltype-flash.", &component_text)?;
    state.temporary = Some(temporary.clone());
    let desktop_text = run_engine(
        &staged_engine,
        &[
            "--print-setup-desktop",
            "--component-executable",
            &target.join("meltype-ibus").to_string_lossy(),
        ],
    )?;
    if !desktop_text.lines().any(|line| line == DESKTOP_MARKER) {
        return Err("Invalid setup desktop output.".into());
    }
    let desktop_temporary = write_temp_file(applications, ".meltype-setup.", &desktop_text)?;
    state.desktop_temporary = Some(desktop_temporary.clone());
    if desktop.is_file() {
        let backup = make_temp_file(applications, ".meltype-setup-old.")?;
        // cp -p相当: 内容と権限を保つ。
        let permissions = fs::metadata(desktop)
            .map(|metadata| metadata.permissions())
            .map_err(|error| error.to_string())?;
        fs::copy(desktop, &backup).map_err(|error| error.to_string())?;
        fs::set_permissions(&backup, permissions).map_err(|error| error.to_string())?;
        state.desktop_backup = Some(backup);
    }

    // ステージ後に再確認し、実行中のELFを切り詰めないようrenameで置き換える。
    for file in &install_files {
        check_file(&target.join(file))?;
    }
    check_file(component)?;
    check_file(desktop)?;
    for file in &install_files {
        let destination = target.join(file);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("{} を作れません: {error}", parent.display()))?;
        }
        rename(&stage.join("new").join(file), &destination)
            .map_err(|error| format!("{file} を配置できません: {error}"))?;
        state.changed.push(file);
    }
    rename(&desktop_temporary, desktop)
        .map_err(|error| format!("設定用desktopを配置できません: {error}"))?;
    state.desktop_temporary = None;
    state.desktop_changed = true;
    rename(&temporary, component).map_err(|error| format!("IBus登録を配置できません: {error}"))?;
    state.temporary = None;
    state.complete = true;

    let flash = target.join("meltype-flash");
    if options.system {
        Ok(format!(
            "Installed. Sign out/in, then select Meltype-FLASH in IBus input sources.\nRemove with: sudo {} --ibus-install --system --prefix {} --uninstall\n",
            shell_quote(&flash),
            shell_quote(&options.prefix)
        ))
    } else {
        Ok(format!(
            "User files installed. IBus does not discover user components by default.\nConfigure IBUS_COMPONENT_PATH to include the following folder and the system component folders before starting IBus:\n{}\nRemove with: {} --ibus-install --uninstall\n",
            components.display(),
            shell_quote(&flash)
        ))
    }
}

fn uninstall(target: &Path, component: &Path, desktop: &Path) -> Result<String, String> {
    if !target.join(".meltype-flash-ibus").is_file() {
        return Err("No owned Rust IBus installation found.".into());
    }
    if component.exists() && !file_contains(component, COMPONENT_NAME) {
        return Err("Component file belongs to another application; keeping it.".into());
    }
    for path in [component, desktop] {
        let _ = fs::remove_file(path);
    }
    for file in FILES {
        let _ = fs::remove_file(target.join(file));
    }
    let _ = fs::remove_dir(target.join("mozc"));
    let _ = fs::remove_dir(target);
    Ok("Removed the Rust IBus program and component. Settings and learning data remain.\n".into())
}

fn check_directory(path: &Path) -> Result<(), String> {
    let mut current = path;
    loop {
        if current == Path::new("/") {
            return Ok(());
        }
        match fs::symlink_metadata(current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(format!(
                        "Refusing symlink in installation path: {}",
                        current.display()
                    ));
                }
                if !metadata.is_dir() {
                    return Err(format!("Not a directory: {}", current.display()));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{} を調べられません: {error}", current.display())),
        }
        match current.parent() {
            Some(parent) => current = parent,
            None => return Ok(()),
        }
    }
}

fn check_file(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        check_directory(parent)?;
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(format!(
                    "Not a regular installation file: {}",
                    path.display()
                ));
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{} を調べられません: {error}", path.display())),
    }
}

fn file_contains(path: &Path, needle: &str) -> bool {
    fs::read(path)
        .map(|bytes| {
            bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        })
        .unwrap_or(false)
}

fn file_has_line(path: &Path, line: &str) -> bool {
    fs::read_to_string(path)
        .map(|text| text.lines().any(|candidate| candidate == line))
        .unwrap_or(false)
}

fn run_engine(engine: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(engine)
        .args(args)
        .output()
        .map_err(|error| format!("{} を実行できません: {error}", engine.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            format!(
                "{} が失敗しました (終了コード {})",
                engine.display(),
                output.status.code().unwrap_or(1)
            )
        } else {
            stderr.to_owned()
        });
    }
    String::from_utf8(output.stdout)
        .map_err(|_| "IBusエンジンの出力がUTF-8ではありません。".to_string())
}

fn unique_suffix() -> u32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    (std::process::id() ^ nanos) % 1_000_000
}

fn make_temp_dir(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    for attempt in 0..100u32 {
        let path = parent.join(format!(
            "{prefix}{:06}",
            (unique_suffix() ^ attempt.wrapping_mul(0x9e37)) % 1_000_000
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{} を作れません: {error}", path.display())),
        }
    }
    Err(format!("一時フォルダーを作れません: {}", parent.display()))
}

fn make_temp_file(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    for attempt in 0..100u32 {
        let path = parent.join(format!(
            "{prefix}{:06}",
            (unique_suffix() ^ attempt.wrapping_mul(0x9e37)) % 1_000_000
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{} を作れません: {error}", path.display())),
        }
    }
    Err(format!("一時ファイルを作れません: {}", parent.display()))
}

fn write_temp_file(parent: &Path, prefix: &str, text: &str) -> Result<PathBuf, String> {
    let path = make_temp_file(parent, prefix)?;
    fs::write(&path, text).map_err(|error| format!("{} を書けません: {error}", path.display()))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))
        .map_err(|error| format!("{} の権限を設定できません: {error}", path.display()))?;
    Ok(path)
}

fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        root: tempfile::TempDir,
        bundle: PathBuf,
        data: PathBuf,
    }

    fn fixture() -> Fixture {
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("bundle");
        fs::create_dir_all(&bundle).unwrap();
        // --print-component / --print-setup-desktop の最小の偽エンジン。
        let engine = "#!/bin/sh\ncase \"$1\" in\n--print-component) printf '<component><name>org.freedesktop.IBus.MeltypeFlash</name><exec>%s</exec></component>\\n' \"$3\" ;;\n--print-setup-desktop) printf '[Desktop Entry]\\nExec=%s\\nX-Meltype-Flash-IBus=true\\n' \"${3%meltype-ibus}meltype-flash\" ;;\nesac\n";
        fs::write(bundle.join("meltype-ibus"), engine).unwrap();
        fs::set_permissions(
            bundle.join("meltype-ibus"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        for name in ["meltype-flash", "meltype-rs"] {
            fs::write(bundle.join(name), "fixture binary").unwrap();
        }
        fs::write(bundle.join("icon.png"), "png").unwrap();
        let data = root.path().join("日本語 & quoted' path");
        Fixture { root, bundle, data }
    }

    fn options(args: &[&str]) -> Options {
        parse_args(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>()).unwrap()
    }

    fn run_install(fixture: &Fixture, args: &[&str]) -> Result<String, String> {
        install(
            &options(args),
            &fixture.bundle,
            &fixture.data,
            &mut |from, to| fs::rename(from, to),
        )
    }

    #[test]
    fn parse_args_rejects_unknown_and_bad_layout() {
        assert!(parse_args(&["--bogus".into()]).is_err());
        assert!(parse_args(&["--keyboard-layout".into(), "bad".into()]).is_err());
        assert!(parse_args(&["--prefix".into()]).is_err());
        assert_eq!(
            options(&["--system", "--prefix", "/opt/x", "--keyboard-layout", "us"]),
            Options {
                system: true,
                prefix: PathBuf::from("/opt/x"),
                uninstall: false,
                keyboard_layout: "us".into(),
            }
        );
    }

    #[test]
    fn user_install_and_uninstall_preserves_user_data() {
        let fixture = fixture();
        let message = run_install(&fixture, &[]).unwrap();
        assert!(message.contains("--ibus-install --uninstall"));
        let target = fixture.data.join("Meltype-flash/ibus");
        let component = fixture.data.join("ibus/component/meltype-flash.xml");
        let desktop = fixture
            .data
            .join("applications/ibus-setup-meltype-flash.desktop");
        assert!(component.is_file() && desktop.is_file());
        assert!(fs::read_to_string(&component)
            .unwrap()
            .contains(&target.join("meltype-ibus").to_string_lossy().into_owned()));
        assert_eq!(
            fs::metadata(&desktop).unwrap().permissions().mode() & 0o777,
            0o644
        );
        assert_eq!(
            fs::metadata(target.join("meltype-flash"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        // 再導入は冪等。設定と無関係ファイルは削除後も残る。
        run_install(&fixture, &[]).unwrap();
        fs::write(fixture.data.join("Meltype-flash/config.json"), "{}").unwrap();
        fs::write(target.join("keep.txt"), "keep").unwrap();
        run_install(&fixture, &["--uninstall"]).unwrap();
        assert!(!component.exists() && !desktop.exists());
        assert!(!target.join("meltype-ibus").exists());
        assert!(fixture.data.join("Meltype-flash/config.json").is_file());
        assert!(target.join("keep.txt").is_file());
        // マーカーが無ければ二度目の削除は失敗する。
        assert!(run_install(&fixture, &["--uninstall"]).is_err());
    }

    #[test]
    fn system_prefix_install_and_uninstall_only_owned_files() {
        let fixture = fixture();
        let prefix = fixture.root.path().join("system prefix");
        fs::create_dir_all(fixture.bundle.join("mozc")).unwrap();
        fs::write(fixture.bundle.join("mozc/meltype_mozc_helper"), "helper").unwrap();
        fs::write(fixture.bundle.join("mozc/MOZC-LICENSE.txt"), "license").unwrap();
        let prefix_arg = prefix.to_string_lossy().into_owned();
        let message = run_install(&fixture, &["--system", "--prefix", &prefix_arg]).unwrap();
        assert!(message.contains("sudo"));
        assert!(message.contains("--system --prefix"));
        let binary = prefix.join("libexec/meltype-flash/ibus/meltype-ibus");
        assert!(binary.is_file());
        let helper = prefix.join("libexec/meltype-flash/ibus/mozc/meltype_mozc_helper");
        assert_eq!(
            fs::metadata(&helper).unwrap().permissions().mode() & 0o777,
            0o755
        );
        let other = prefix.join("share/ibus/component/meltype.xml");
        fs::write(&other, "upstream").unwrap();
        run_install(
            &fixture,
            &["--system", "--prefix", &prefix_arg, "--uninstall"],
        )
        .unwrap();
        assert!(!binary.exists() && !helper.exists());
        assert!(other.is_file());
    }

    #[test]
    fn symlinks_and_foreign_files_are_refused() {
        let first = fixture();
        let target = first.data.join("Meltype-flash/ibus");
        fs::create_dir_all(&target).unwrap();
        let outside = first.root.path().join("outside.txt");
        fs::write(&outside, "untouched").unwrap();
        for name in FILES {
            let leaf = target.join(name);
            fs::create_dir_all(leaf.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, &leaf).unwrap();
            assert!(run_install(&first, &[]).is_err(), "{name}");
            fs::remove_file(&leaf).unwrap();
        }
        assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
        run_install(&first, &[]).unwrap();
        let component = first.data.join("ibus/component/meltype-flash.xml");
        fs::write(&component, "<component><name>another</name></component>").unwrap();
        assert!(run_install(&first, &["--uninstall"]).is_err());
        assert!(target.join("meltype-ibus").is_file());
        // 他アプリのdesktopも上書きしない。
        let fixture = fixture();
        let desktop = fixture
            .data
            .join("applications/ibus-setup-meltype-flash.desktop");
        fs::create_dir_all(desktop.parent().unwrap()).unwrap();
        fs::write(&desktop, "foreign").unwrap();
        assert!(run_install(&fixture, &[]).is_err());
        assert_eq!(fs::read_to_string(&desktop).unwrap(), "foreign");
    }

    #[test]
    fn failed_publication_rolls_back_and_failed_restore_keeps_backup() {
        let fixture = fixture();
        run_install(&fixture, &[]).unwrap();
        let target = fixture.data.join("Meltype-flash/ibus");
        let originals: Vec<(PathBuf, Vec<u8>)> = FILES
            .iter()
            .map(|file| target.join(file))
            .filter(|path| path.is_file())
            .map(|path| {
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        fs::write(fixture.bundle.join("meltype-flash"), "new version").unwrap();
        // meltype-rsの公開で失敗させる。置き換え済みも旧版へ戻る。
        let mut rename = |from: &Path, to: &Path| {
            if from.to_string_lossy().contains("/new/meltype-rs") {
                return Err(std::io::Error::from_raw_os_error(1));
            }
            fs::rename(from, to)
        };
        assert!(install(&options(&[]), &fixture.bundle, &fixture.data, &mut rename).is_err());
        for (path, bytes) in &originals {
            assert_eq!(&fs::read(path).unwrap(), bytes, "{}", path.display());
        }
        assert_eq!(
            fs::read_dir(&target)
                .unwrap()
                .filter(|entry| entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".meltype-flash-stage."))
                .count(),
            0
        );
        // 復元も失敗したら旧版を残して場所を伝える。
        let old_flash = fs::read(target.join("meltype-flash")).unwrap();
        let mut rename = |from: &Path, to: &Path| {
            let text = from.to_string_lossy();
            if text.contains("/new/meltype-rs") || text.contains("/old/meltype-flash") {
                return Err(std::io::Error::from_raw_os_error(1));
            }
            fs::rename(from, to)
        };
        let error =
            install(&options(&[]), &fixture.bundle, &fixture.data, &mut rename).unwrap_err();
        assert!(error.contains("retained for recovery"), "{error}");
        let backups: Vec<PathBuf> = fs::read_dir(&target)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".meltype-flash-stage.")
            })
            .map(|stage| stage.join("old/meltype-flash"))
            .filter(|path| path.is_file())
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(&backups[0]).unwrap(), old_flash);
    }

    #[test]
    fn invalid_new_binary_and_desktop_failure_preserve_old_installation() {
        let fixture = fixture();
        run_install(&fixture, &[]).unwrap();
        let target = fixture.data.join("Meltype-flash/ibus");
        let desktop = fixture
            .data
            .join("applications/ibus-setup-meltype-flash.desktop");
        let previous_desktop = fs::read(&desktop).unwrap();
        let valid_engine = fs::read(fixture.bundle.join("meltype-ibus")).unwrap();
        fs::write(fixture.bundle.join("meltype-ibus"), "#!/bin/sh\nexit 1\n").unwrap();
        assert!(run_install(&fixture, &[]).is_err());
        fs::write(fixture.bundle.join("meltype-ibus"), &valid_engine).unwrap();
        fs::write(fixture.bundle.join("meltype-flash"), "new version").unwrap();
        // desktopの公開で失敗したらファイルもdesktopも旧版のまま。
        let desktop_dest = desktop.clone();
        let mut rename = |from: &Path, to: &Path| {
            if to == desktop_dest {
                return Err(std::io::Error::from_raw_os_error(1));
            }
            fs::rename(from, to)
        };
        assert!(install(&options(&[]), &fixture.bundle, &fixture.data, &mut rename).is_err());
        assert_eq!(fs::read(&desktop).unwrap(), previous_desktop);
        assert_eq!(
            fs::read_to_string(target.join("meltype-flash")).unwrap(),
            "fixture binary"
        );
    }
}

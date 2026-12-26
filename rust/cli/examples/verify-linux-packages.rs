// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 生成済みdeb/rpmの所属・依存・バイト列を元のIBus配布物と照合する
//! （旧tools/ci/verify-linux-packages.py）。導入はしない。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example verify-linux-packages -- \
//!     --bundle linux/build/Meltype-flash-linux --deb Meltype-flash-Linux-x64.deb \
//!     --rpm Meltype-flash-Linux-x64.rpm --version 1.2.3 --arch amd64

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TARGET: &str = "usr/libexec/meltype-flash/ibus";
const BINARIES: &[&str] = &["meltype-ibus", "meltype-flash", "meltype-rs"];
const DESKTOPS: &[&str] = &["meltype-flash.desktop", "ibus-setup-meltype-flash.desktop"];

fn command(args: &[&str]) -> Result<String, String> {
    let output = Command::new(args[0])
        .args(&args[1..])
        .output()
        .map_err(|error| format!("{} を実行できません: {error}", args[0]))?;
    if !output.status.success() {
        return Err(format!(
            "{} が失敗しました (終了コード {}): {}",
            args.join(" "),
            output.status.code().unwrap_or(1),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn sha256(path: &Path) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("{} を読めません: {error}", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => stack.push(path),
                    Ok(_) => result.push(path),
                    Err(_) => {}
                }
            }
        }
    }
    result.sort();
    result
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// XMLの単純な要素テキストを取り出す（属性付き開始タグにも対応）。
/// 名前空間や入れ子の同名要素は扱わない。照合対象の生成物は単純な形だけ。
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let mut search = xml;
    loop {
        let start = search.find(&open)?;
        let after = &search[start + open.len()..];
        let boundary = after.chars().next()?;
        if boundary != '>' && !boundary.is_whitespace() {
            search = after;
            continue;
        }
        let content_start = after.find('>')? + 1;
        if after[..content_start].ends_with("/>") {
            return Some(String::new());
        }
        let content = &after[content_start..];
        let end = content.find(&format!("</{tag}>"))?;
        return Some(xml_unescape(&content[..end]));
    }
}

/// `<engines><engine><name>` のように親を辿ってから要素テキストを取る。
fn xml_text_in(xml: &str, parents: &[&str], tag: &str) -> Option<String> {
    let mut scope = xml;
    for parent in parents {
        let open = format!("<{parent}");
        let start = scope.find(&open)?;
        let after = &scope[start + open.len()..];
        let content_start = after.find('>')? + 1;
        scope = &after[content_start..];
    }
    xml_text(scope, tag)
}

fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// readelf出力の GLIBC_x.y を全部取り出す。
fn glibc_versions(readelf_output: &str) -> Vec<(u32, u32)> {
    let mut result = Vec::new();
    let mut search = readelf_output;
    while let Some(index) = search.find("GLIBC_") {
        let rest = &search[index + "GLIBC_".len()..];
        let mut parts = rest.splitn(2, '.');
        let major = parts.next().unwrap_or("");
        let minor: String = parts
            .next()
            .unwrap_or("")
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let (Ok(major), Ok(minor)) = (major.parse(), minor.parse()) {
            result.push((major, minor));
        }
        search = rest;
    }
    result
}

fn check(condition: bool, message: impl Into<String>) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

struct PayloadReport {
    payload_files: usize,
    binaries: BTreeMap<String, String>,
}

fn check_payload(
    root: &Path,
    bundle: &Path,
    version: &str,
    kind: &str,
    arch: &str,
) -> Result<PayloadReport, String> {
    let original: BTreeMap<String, String> = walk_files(bundle)
        .iter()
        .map(|path| Ok((relative(bundle, path), sha256(path)?)))
        .collect::<Result<_, String>>()?;
    check(
        !original.contains_key("install.sh"),
        "bundle must not contain install.sh",
    )?;
    let mut expected: BTreeSet<String> = original
        .keys()
        .map(|name| format!("{TARGET}/{name}"))
        .collect();
    for extra in [
        "usr/share/ibus/component/meltype-flash.xml",
        "usr/share/metainfo/meltype-flash.metainfo.xml",
        "usr/share/swcatalog/xml/meltype-flash.xml",
        "usr/share/swcatalog/meltype-flash.xml",
        "usr/share/icons/hicolor/256x256/apps/meltype-flash.png",
    ] {
        expected.insert(extra.into());
    }
    for name in DESKTOPS {
        expected.insert(format!("usr/share/applications/{name}"));
    }
    if kind == "deb" && arch == "amd64" {
        expected.insert("etc/apt/sources.list.d/meltype-flash.sources".into());
        expected.insert("usr/share/keyrings/meltype-flash-archive-key.asc".into());
    }
    let actual: BTreeSet<String> = walk_files(root)
        .iter()
        .map(|path| relative(root, path))
        .collect();
    check(
        actual == expected,
        format!(
            "unexpected owned files: {:?}",
            actual.symmetric_difference(&expected).collect::<Vec<_>>()
        ),
    )?;
    for path in walk_files(root) {
        check(
            !fs::symlink_metadata(&path)
                .map(|metadata| metadata.file_type().is_symlink())
                .unwrap_or(false),
            "symlink in package",
        )?;
    }
    for (name, digest) in &original {
        check(
            &sha256(&root.join(TARGET).join(name))? == digest,
            format!("payload changed: {name}"),
        )?;
    }
    for name in BINARIES {
        let path = root.join(TARGET).join(name);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            check(
                fs::metadata(&path)
                    .map(|metadata| metadata.permissions().mode() & 0o777)
                    .unwrap_or(0)
                    == 0o755,
                format!("not executable: {name}"),
            )?;
        }
        let versions = glibc_versions(&command(&[
            "readelf",
            "--version-info",
            "--wide",
            &path.to_string_lossy(),
        ])?);
        check(
            versions.iter().all(|version| *version <= (2, 39)),
            format!("Ubuntu 24.04で使えないGLIBC依存: {name} {versions:?}"),
        )?;
    }
    let xml = fs::read_to_string(root.join("usr/share/ibus/component/meltype-flash.xml"))
        .map_err(|error| error.to_string())?;
    check(
        xml_text(&xml, "name").as_deref() == Some("org.freedesktop.IBus.MeltypeFlash"),
        "component name",
    )?;
    check(
        xml_text(&xml, "version").as_deref() == Some(version),
        "component version",
    )?;
    check(
        xml_text(&xml, "exec").as_deref()
            == Some(&format!(
                "'/{TARGET}/meltype-ibus' --ibus --keyboard-layout jp"
            )),
        "component exec",
    )?;
    check(
        xml_text_in(&xml, &["engines", "engine"], "name").as_deref() == Some("meltype-flash"),
        "engine name",
    )?;
    check(
        xml_text_in(&xml, &["engines", "engine"], "layout").as_deref() == Some("jp"),
        "engine layout",
    )?;
    check(
        xml_text_in(&xml, &["engines", "engine"], "icon").as_deref()
            == Some(&format!("/{TARGET}/icon.png")),
        "engine icon",
    )?;
    for name in DESKTOPS {
        let desktop = fs::read_to_string(root.join("usr/share/applications").join(name))
            .map_err(|error| error.to_string())?;
        check(
            desktop.contains(&format!("\nExec=/{TARGET}/meltype-flash\n")),
            format!("desktop Exec: {name}"),
        )?;
    }
    check(
        sha256(&root.join("usr/share/icons/hicolor/256x256/apps/meltype-flash.png"))?
            == original["icon.png"],
        "icon changed",
    )?;
    let setup =
        fs::read_to_string(root.join("usr/share/applications/ibus-setup-meltype-flash.desktop"))
            .map_err(|error| error.to_string())?;
    check(
        setup.contains("\nNoDisplay=true\n") && setup.contains("\nX-Meltype-Flash-IBus=true\n"),
        "setup desktop markers",
    )?;
    let metadata = fs::read_to_string(root.join("usr/share/metainfo/meltype-flash.metainfo.xml"))
        .map_err(|error| error.to_string())?;
    check(
        sha256(&root.join("usr/share/swcatalog/xml/meltype-flash.xml"))?
            == sha256(&root.join("usr/share/swcatalog/meltype-flash.xml"))?,
        "catalog copies differ",
    )?;
    let catalog = fs::read_to_string(root.join("usr/share/swcatalog/xml/meltype-flash.xml"))
        .map_err(|error| error.to_string())?;
    for tag in ["id", "pkgname", "launchable", "icon", "project_license"] {
        check(
            xml_text(&catalog, tag) == xml_text(&metadata, tag),
            format!("catalog {tag}"),
        )?;
    }
    check(
        xml_text(&catalog, "pkgname").as_deref() == Some("meltype-flash"),
        "catalog pkgname",
    )?;
    check(
        xml_text(&catalog, "launchable").as_deref() == Some(DESKTOPS[0]),
        "catalog launchable",
    )?;
    check(
        xml_text(&catalog, "icon").as_deref() == Some("meltype-flash"),
        "catalog icon",
    )?;
    Ok(PayloadReport {
        payload_files: original.len(),
        binaries: BINARIES
            .iter()
            .map(|name| (name.to_string(), original[*name].clone()))
            .collect(),
    })
}

fn json_escape(text: &str) -> String {
    let mut result = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if (c as u32) < 0x20 => result.push_str(&format!("\\u{:04x}", c as u32)),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}

fn payload_json(report: &PayloadReport) -> String {
    let binaries = report
        .binaries
        .iter()
        .map(|(name, digest)| format!("      {}: {}", json_escape(name), json_escape(digest)))
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\n    \"payload_files\": {},\n    \"binaries\": {{\n{}\n    }}\n  }}",
        report.payload_files, binaries
    )
}

fn verify(
    bundle: &Path,
    deb: &Path,
    rpm: &Path,
    version: &str,
    arch: &str,
) -> Result<String, String> {
    check(
        bundle.is_dir() && BINARIES.iter().all(|name| bundle.join(name).is_file()),
        "original bundle missing",
    )?;
    let normalized_version = version.replace("-pre.", "~pre.");
    let deb_arg = deb.to_string_lossy().into_owned();
    let rpm_arg = rpm.to_string_lossy().into_owned();
    check(
        command(&["dpkg-deb", "-f", &deb_arg, "Package"])? == "meltype-flash",
        "deb Package",
    )?;
    check(
        command(&["dpkg-deb", "-f", &deb_arg, "Version"])? == normalized_version,
        "deb Version",
    )?;
    check(
        command(&["dpkg-deb", "-f", &deb_arg, "Architecture"])? == arch,
        "deb Architecture",
    )?;
    let depends = command(&["dpkg-deb", "-f", &deb_arg, "Depends"])?;
    for required in [
        "ibus",
        "libc6 (>= 2.39)",
        "libstdc++6",
        "libibus-1.0-5",
        "libx11-xcb1",
        "libegl1",
        "libwayland-egl1",
    ] {
        check(
            depends.contains(required),
            format!("missing Debian runtime dependency: {required}"),
        )?;
    }
    // 導入はmeltype-flash自身が行い、実行時にも使わないため依存に入れない。
    for forbidden in ["python3", "zenity"] {
        check(
            !depends.split(", ").any(|entry| entry == forbidden),
            format!("unneeded Debian dependency: {forbidden}"),
        )?;
    }
    check(
        command(&["dpkg-deb", "--contents", &deb_arg])?
            .lines()
            .all(|line| line.split_whitespace().nth(1) == Some("root/root")),
        "deb owners",
    )?;
    let rpm_arch = if arch == "amd64" { "x86_64" } else { "aarch64" };
    // RPM 6で作成しても、RPM 4系が読める配布形式を使う。
    if command(&["rpm", "--querytags"])?
        .lines()
        .any(|line| line == "RPMFORMAT")
    {
        check(
            command(&["rpm", "-qp", "--queryformat", "%{RPMFORMAT}", &rpm_arg])? == "4",
            "RPM v4 format required",
        )?;
    }
    check(
        command(&[
            "rpm",
            "-qp",
            "--queryformat",
            "%{NAME}\n%{VERSION}\n%{RELEASE}\n%{ARCH}",
            &rpm_arg,
        ])?
        .lines()
        .collect::<Vec<_>>()
            == ["meltype-flash", normalized_version.as_str(), "1", rpm_arch],
        "rpm identity",
    )?;
    let requires = command(&["rpm", "-qp", "--requires", &rpm_arg])?;
    for required in [
        "ibus",
        "glibc >= 2.39",
        "libc.so.6(GLIBC_2.39)(64bit)",
        "libibus-1.0.so.5()(64bit)",
        "libX11-xcb.so.1()(64bit)",
        "libEGL.so.1()(64bit)",
    ] {
        check(
            requires.lines().any(|line| line == required),
            format!("missing RPM runtime dependency: {required}"),
        )?;
    }
    for forbidden in ["python3", "zenity"] {
        check(
            !requires.lines().any(|line| line == forbidden),
            format!("unneeded RPM dependency: {forbidden}"),
        )?;
    }
    check(
        command(&["rpm", "-qp", "--scripts", &rpm_arg])?.is_empty(),
        "unexpected privileged RPM script",
    )?;
    check(
        command(&[
            "rpm",
            "-qp",
            "--queryformat",
            "[%{FILEUSERNAME}\n%{FILEGROUPNAME}\n]",
            &rpm_arg,
        ])?
        .lines()
        .all(|line| line == "root"),
        "rpm owners",
    )?;
    command(&["rpm", "--checksig", "--nosignature", &rpm_arg])?;

    let stage = tempfile::Builder::new()
        .prefix("meltype-flash-package-check-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    let base = stage.path();
    let deb_root = base.join("deb");
    let rpm_root = base.join("rpm");
    fs::create_dir_all(&rpm_root).map_err(|error| error.to_string())?;
    command(&[
        "dpkg-deb",
        "--extract",
        &deb_arg,
        &deb_root.to_string_lossy(),
    ])?;
    command(&[
        "dpkg-deb",
        "--control",
        &deb_arg,
        &base.join("control").to_string_lossy(),
    ])?;
    for name in ["postinst", "postrm"] {
        let script = fs::read_to_string(base.join("control").join(name))
            .map_err(|error| error.to_string())?;
        check(
            script.contains("ibus write-cache --system"),
            "postinst cache",
        )?;
        check(
            script.contains("appstreamcli refresh-cache --force"),
            "postinst appstream",
        )?;
        check(
            !["pkill", "killall", "rm ", "$HOME", ".local/share"]
                .iter()
                .any(|text| script.contains(text)),
            "privileged script must not touch user data",
        )?;
    }
    let mut archive = Command::new("rpm2cpio")
        .arg(&rpm_arg)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("rpm2cpio を実行できません: {error}"))?;
    let archive_stdout = archive.stdout.take().expect("piped stdout");
    let cpio_status = Command::new("cpio")
        .args(["-idm", "--quiet", "--no-absolute-filenames"])
        .current_dir(&rpm_root)
        .stdin(archive_stdout)
        .status()
        .map_err(|error| format!("cpio を実行できません: {error}"))?;
    let archive_status = archive.wait().map_err(|error| error.to_string())?;
    check(cpio_status.success(), "cpio failed")?;
    check(archive_status.success(), "rpm2cpio failed")?;

    let deb_report = check_payload(&deb_root, bundle, version, "deb", arch)?;
    let rpm_report = check_payload(&rpm_root, bundle, version, "rpm", arch)?;
    Ok(format!(
        "{{\n  \"deb\": {},\n  \"rpm\": {},\n  \"version\": {},\n  \"arch\": {},\n  \"assets\": {{\n    {}: {},\n    {}: {}\n  }}\n}}\n",
        payload_json(&deb_report),
        payload_json(&rpm_report),
        json_escape(version),
        json_escape(arch),
        json_escape(&deb.file_name().unwrap_or_default().to_string_lossy()),
        json_escape(&sha256(deb)?),
        json_escape(&rpm.file_name().unwrap_or_default().to_string_lossy()),
        json_escape(&sha256(rpm)?),
    ))
}

const USAGE: &str = "Usage: verify-linux-packages --bundle <dir> --deb <file> --rpm <file> --version <version> --arch <amd64|arm64> [--output <file>]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    let mut index = 0;
    while index < args.len() {
        let key = args[index].clone();
        if !matches!(
            key.as_str(),
            "--bundle" | "--deb" | "--rpm" | "--version" | "--arch" | "--output"
        ) || index + 1 >= args.len()
        {
            eprintln!("{USAGE}");
            std::process::exit(1);
        }
        values.insert(key, args[index + 1].clone());
        index += 2;
    }
    let (Some(bundle), Some(deb), Some(rpm), Some(version), Some(arch)) = (
        values.get("--bundle"),
        values.get("--deb"),
        values.get("--rpm"),
        values.get("--version"),
        values.get("--arch"),
    ) else {
        eprintln!("{USAGE}");
        std::process::exit(1);
    };
    if !matches!(arch.as_str(), "amd64" | "arm64") {
        eprintln!("{USAGE}");
        std::process::exit(1);
    }
    let resolve = |path: &str| fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    match verify(
        &resolve(bundle),
        &resolve(deb),
        &resolve(rpm),
        version,
        arch,
    ) {
        Ok(serialized) => {
            if let Some(output) = values.get("--output") {
                if let Err(error) = fs::write(output, &serialized) {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
            print!("{serialized}");
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_text_handles_attributes_nesting_and_escapes() {
        let xml = "<component><name>org.example</name><exec>'/a &amp; b/meltype-ibus' --ibus</exec><engines><engine><name>meltype-flash</name><icon type=\"stock\">meltype-flash</icon></engine></engines></component>";
        assert_eq!(xml_text(xml, "name").as_deref(), Some("org.example"));
        assert_eq!(
            xml_text(xml, "exec").as_deref(),
            Some("'/a & b/meltype-ibus' --ibus")
        );
        assert_eq!(
            xml_text_in(xml, &["engines", "engine"], "name").as_deref(),
            Some("meltype-flash")
        );
        assert_eq!(xml_text(xml, "icon").as_deref(), Some("meltype-flash"));
        assert_eq!(xml_text(xml, "missing"), None);
        // <name>と<names>を取り違えない。
        assert_eq!(xml_text("<names>x</names>", "name"), None);
    }

    #[test]
    fn glibc_versions_are_extracted() {
        let output =
            "Name: GLIBC_2.34  Flags: none\nName: GLIBC_2.39  Flags: none\nName: GLIBC_PRIVATE";
        assert_eq!(glibc_versions(output), [(2, 34), (2, 39)]);
    }

    #[test]
    fn json_escape_quotes_special_characters() {
        assert_eq!(json_escape("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }
}

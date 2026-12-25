// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Build a signed CRX3 package and Chrome update manifest for the ChromeOS
//! extension. Chrome checks the update manifest at the extension's update_url and
//! then downloads the CRX; the extension ID comes from the signing key, so the
//! same key must be used for every release.
//!
//! 使い方: cargo run --locked -p meltype-cli --example make-chromeos-crx -- \
//!   --zip <ZIP> --key <RSA秘密鍵PEM> --version <版> --tag <タグ> --output <出力> [--base-url <URL>]

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const SIGNATURE_CONTEXT: &[u8] = b"CRX3 SignedData\0";

fn varint(mut value: u64) -> Vec<u8> {
    let mut output = Vec::new();
    loop {
        let part = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            output.push(part | 0x80);
        } else {
            output.push(part);
            return output;
        }
    }
}

fn field(number: u64, payload: &[u8]) -> Vec<u8> {
    let mut output = varint((number << 3) | 2);
    output.extend(varint(payload.len() as u64));
    output.extend(payload);
    output
}

/// Chrome's 32-character extension ID (a-p) for a DER public key.
fn crx_id(public_key: &[u8]) -> String {
    Sha256::digest(public_key)[..16]
        .iter()
        .flat_map(|byte| [(b'a' + (byte >> 4)) as char, (b'a' + (byte & 0x0F)) as char])
        .collect()
}

fn build_crx(archive: &[u8], public_key: &[u8], signature: &[u8]) -> Vec<u8> {
    let signed_data = field(1, &Sha256::digest(public_key)[..16]);
    let mut proof = field(1, public_key);
    proof.extend(field(2, signature));
    let mut header = field(2, &proof);
    header.extend(field(10000, &signed_data));
    let mut crx = b"Cr24".to_vec();
    crx.extend(3u32.to_le_bytes());
    crx.extend((header.len() as u32).to_le_bytes());
    crx.extend(header);
    crx.extend(archive);
    crx
}

fn signature_payload(signed_data: &[u8], archive: &[u8]) -> Vec<u8> {
    let mut payload = SIGNATURE_CONTEXT.to_vec();
    payload.extend((signed_data.len() as u32).to_le_bytes());
    payload.extend(signed_data);
    payload.extend(archive);
    payload
}

fn openssl(args: &[&str], data: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let mut child = Command::new("openssl")
        .args(args)
        .stdin(if data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(data) = data {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(data)
            .map_err(|e| e.to_string())?;
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!("openssl が失敗しました ({})", output.status))
    }
}

fn public_key(key: &Path) -> Result<Vec<u8>, String> {
    openssl(
        &[
            "rsa",
            "-in",
            &key.to_string_lossy(),
            "-pubout",
            "-outform",
            "DER",
        ],
        None,
    )
}

fn sign(key: &Path, data: &[u8]) -> Result<Vec<u8>, String> {
    openssl(
        &["dgst", "-sha256", "-sign", &key.to_string_lossy()],
        Some(data),
    )
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn update_manifest(app_id: &str, codebase: &str, version: &str) -> Vec<u8> {
    format!(
        "<?xml version='1.0' encoding='UTF-8'?>\n\
         <gupdate xmlns='http://www.google.com/update2/response' protocol='2.0'>\n\
         \x20 <app appid='{}'>\n\
         \x20   <updatecheck codebase='{}' version='{}' />\n\
         \x20 </app>\n\
         </gupdate>\n",
        escape_xml(app_id),
        escape_xml(codebase),
        escape_xml(version)
    )
    .into_bytes()
}

fn manifest_version(archive: &Path) -> Result<String, String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut package = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut text = String::new();
    package
        .by_name("manifest.json")
        .map_err(|e| e.to_string())?
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    let manifest: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    match manifest["version"].as_str() {
        Some(version) if !version.is_empty() => Ok(version.to_string()),
        _ => Err("ChromeOS ZIP の manifest.json に version がありません".to_string()),
    }
}

struct Args {
    zip: PathBuf,
    key: PathBuf,
    version: String,
    tag: String,
    output: PathBuf,
    base_url: String,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut zip = None;
    let mut key = None;
    let mut version = None;
    let mut tag = None;
    let mut output = None;
    let mut base_url = "https://github.com/appipinopi/Meltype-Flash/releases/download".to_string();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = || {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{arg} には値が必要です"))
        };
        match arg.as_str() {
            "--zip" => zip = Some(PathBuf::from(value()?)),
            "--key" => key = Some(PathBuf::from(value()?)),
            "--version" => version = Some(value()?),
            "--tag" => tag = Some(value()?),
            "--output" => output = Some(PathBuf::from(value()?)),
            "--base-url" => base_url = value()?,
            "--help" | "-h" => {
                return Err("使い方: make-chromeos-crx --zip <ZIP> --key <鍵> --version <版> --tag <タグ> --output <出力> [--base-url <URL>]".to_string())
            }
            other => return Err(format!("不明な引数です: {other}")),
        }
    }
    Ok(Args {
        zip: zip.ok_or("--zip が必要です")?,
        key: key.ok_or("--key が必要です")?,
        version: version.ok_or("--version が必要です")?,
        tag: tag.ok_or("--tag が必要です")?,
        output: output.ok_or("--output が必要です")?,
        base_url,
    })
}

fn run(args: Args) -> Result<(), String> {
    if manifest_version(&args.zip)? != args.version {
        return Err("--version と ZIP 内の manifest.json の版が一致しません".to_string());
    }
    let archive = fs::read(&args.zip).map_err(|e| e.to_string())?;
    let key = public_key(&args.key)?;
    let signed_data = field(1, &Sha256::digest(&key)[..16]);
    let crx = build_crx(
        &archive,
        &key,
        &sign(&args.key, &signature_payload(&signed_data, &archive))?,
    );
    fs::create_dir_all(&args.output).map_err(|e| e.to_string())?;
    fs::write(args.output.join("Meltype-flash-ChromeOS.crx"), &crx).map_err(|e| e.to_string())?;
    let codebase = format!(
        "{}/{}/Meltype-flash-ChromeOS.crx",
        args.base_url.trim_end_matches('/'),
        args.tag
    );
    fs::write(
        args.output.join("updates.xml"),
        update_manifest(&crx_id(&key), &codebase, &args.version),
    )
    .map_err(|e| e.to_string())?;
    println!(
        "{{\"extension_id\": \"{}\", \"version\": \"{}\", \"crx_bytes\": {}}}",
        crx_id(&key),
        args.version,
        crx.len()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args).and_then(run) {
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
    fn crx3_header_and_id() {
        let key = b"public-key-fixture";
        let crx = build_crx(b"PKzip", key, b"signature");
        assert_eq!(&crx[..4], b"Cr24");
        assert_eq!(u32::from_le_bytes(crx[4..8].try_into().unwrap()), 3);
        let header_len = u32::from_le_bytes(crx[8..12].try_into().unwrap()) as usize;
        assert_eq!(&crx[12 + header_len..], b"PKzip");
        let id = crx_id(key);
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| (b'a'..=b'p').contains(&b)));
        let manifest = String::from_utf8(update_manifest(
            &id,
            "https://example.invalid/x.crx",
            "1.2.3",
        ))
        .unwrap();
        assert!(manifest.contains(&format!("appid='{id}'")));
        assert!(manifest.contains("version='1.2.3'"));
    }

    #[test]
    fn manifest_version_is_read_from_zip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ext.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        writer
            .start_file("manifest.json", zip::write::FileOptions::default())
            .unwrap();
        writer.write_all(br#"{"version":"0.2.129"}"#).unwrap();
        writer.finish().unwrap();
        assert_eq!(manifest_version(&path).unwrap(), "0.2.129");
    }
}

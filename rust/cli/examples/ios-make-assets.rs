// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Regenerate the iOS asset catalog from the existing Flash mark.
//!
//! 使い方: cargo run --locked -p meltype-cli --example ios-make-assets

use image::imageops::FilterType;
use image::{DynamicImage, Rgba, RgbaImage};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn contents(folder: &Path, images: Option<&[serde_json::Value]>) -> Result<(), String> {
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    // Python版 json.dumps(indent=2) と同じキー順・字下げで書く。
    let mut text = String::from("{\n");
    if let Some(images) = images {
        text.push_str("  \"images\": [\n");
        for (index, item) in images.iter().enumerate() {
            text.push_str("    {\n");
            let keys: Vec<&str> = if item.get("size").is_some() {
                vec!["idiom", "size", "scale", "filename"]
            } else {
                vec!["idiom", "filename"]
            };
            for (position, key) in keys.iter().enumerate() {
                let comma = if position + 1 == keys.len() { "" } else { "," };
                text.push_str(&format!(
                    "      \"{key}\": \"{}\"{comma}\n",
                    item[key].as_str().unwrap()
                ));
            }
            text.push_str(if index + 1 == images.len() {
                "    }\n"
            } else {
                "    },\n"
            });
        }
        text.push_str("  ],\n");
    }
    text.push_str("  \"info\": {\n    \"version\": 1,\n    \"author\": \"xcode\"\n  }\n}\n");
    fs::write(folder.join("Contents.json"), text).map_err(|e| e.to_string())
}

fn generate(root: &Path) -> Result<(), String> {
    // root は ios/ ディレクトリ (旧 ios/make-assets.py の配置と同じ)。
    let catalog = root.join("Assets.xcassets");
    let source = image::open(root.join("../assets/branding/meltype-flash-mark.png"))
        .map_err(|e| e.to_string())?
        .to_rgba8();
    // iOS app icons must be opaque; preserve the supplied artwork on white.
    let mut mark =
        RgbaImage::from_pixel(source.width(), source.height(), Rgba([255, 255, 255, 255]));
    image::imageops::overlay(&mut mark, &source, 0, 0);
    let mark = DynamicImage::ImageRgba8(mark).to_rgb8();

    contents(&catalog, None)?;
    let icons = catalog.join("AppIcon.appiconset");
    let mut images = Vec::new();
    for (idiom, sizes, scales) in [
        ("iphone", vec![20.0, 29.0, 40.0, 60.0], vec![2, 3]),
        ("ipad", vec![20.0, 29.0, 40.0, 76.0], vec![1, 2]),
        ("ipad", vec![83.5], vec![2]),
        ("ios-marketing", vec![1024.0], vec![1]),
    ] {
        for size in sizes {
            for scale in &scales {
                let name = format!("icon-{}.png", (size * *scale as f64) as u32);
                let size_text = if size.fract() == 0.0 {
                    format!("{}", size as u32)
                } else {
                    format!("{size}")
                };
                images.push(serde_json::json!({
                    "idiom": idiom,
                    "size": format!("{size_text}x{size_text}"),
                    "scale": format!("{scale}x"),
                    "filename": name,
                }));
            }
        }
    }
    contents(&icons, Some(&images))?;
    for item in &images {
        let size: f64 = item["size"]
            .as_str()
            .unwrap()
            .split('x')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let scale: u32 = item["scale"]
            .as_str()
            .unwrap()
            .trim_end_matches('x')
            .parse()
            .unwrap();
        let pixels = (size * scale as f64) as u32;
        image::imageops::resize(&mark, pixels, pixels, FilterType::Lanczos3)
            .save(icons.join(item["filename"].as_str().unwrap()))
            .map_err(|e| e.to_string())?;
    }
    let brand = catalog.join("BrandMark.imageset");
    contents(
        &brand,
        Some(&[serde_json::json!({"idiom": "universal", "filename": "mark.png"})]),
    )?;
    image::imageops::resize(&mark, 264, 264, FilterType::Lanczos3)
        .save(brand.join("mark.png"))
        .map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    match generate(&repo_root().join("ios")) {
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
    fn catalog_contents_match_python_layout() {
        let dir = tempfile::tempdir().unwrap();
        let ios = dir.path().join("ios");
        let branding = dir.path().join("assets/branding");
        fs::create_dir_all(&ios).unwrap();
        fs::create_dir_all(&branding).unwrap();
        RgbaImage::from_pixel(64, 64, Rgba([10, 20, 30, 128]))
            .save(branding.join("meltype-flash-mark.png"))
            .unwrap();
        generate(&ios).unwrap();
        let icons: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(ios.join("Assets.xcassets/AppIcon.appiconset/Contents.json"))
                .unwrap(),
        )
        .unwrap();
        let images = icons["images"].as_array().unwrap();
        assert_eq!(images.len(), 18);
        assert_eq!(
            icons["info"],
            serde_json::json!({"version": 1, "author": "xcode"})
        );
        assert!(images
            .iter()
            .any(|i| i["filename"] == "icon-167.png" && i["size"] == "83.5x83.5"));
        for item in images {
            let path = ios
                .join("Assets.xcassets/AppIcon.appiconset")
                .join(item["filename"].as_str().unwrap());
            assert!(path.is_file(), "{}", path.display());
        }
        let brand = image::open(ios.join("Assets.xcassets/BrandMark.imageset/mark.png")).unwrap();
        assert_eq!((brand.width(), brand.height()), (264, 264));
    }
}

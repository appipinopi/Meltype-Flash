// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 設定画面のプラグイン一覧。同梱プラグインと追加プラグインを同じ一覧で切り替える。
use crate::{i18n, widgets};
use eframe::egui;
use meltype_core::{
    plugin::{self, Discovered, PluginInfo, SettingSpec},
    settings::Settings,
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

#[derive(Default)]
pub struct PluginPanel {
    discovered: Option<Discovered>,
    fingerprint: (bool, String, String),
    filter: String,
    expanded: HashSet<String>,
}

impl PluginPanel {
    pub fn mark_dirty(&mut self) {
        self.discovered = None;
    }

    fn current_fingerprint(settings: &Settings) -> (bool, String, String) {
        (
            settings.boolean("PluginsEnabled"),
            settings.text("PluginDirectory").to_owned(),
            settings.text("PluginDisabled").to_owned(),
        )
    }

    pub fn refresh(&mut self, settings: &Settings, directory: &Path) {
        plugin::configure(settings, directory);
        self.discovered = Some(plugin::discover(settings, directory));
        self.fingerprint = Self::current_fingerprint(settings);
    }

    pub fn refresh_if_needed(&mut self, settings: &Settings, directory: &Path) {
        if self.discovered.is_none() || self.fingerprint != Self::current_fingerprint(settings) {
            self.refresh(settings, directory);
        }
    }

    /// 一覧を描く。設定の下書きを変えたときは、画面下に出す案内を返す。
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        directory: &Path,
    ) -> Option<String> {
        self.refresh_if_needed(settings, directory);
        let mut status = None;
        ui.heading(i18n::t("プラグイン"));
        ui.weak(i18n::t(
            "同梱プラグインと、プラグインフォルダーに入れたJSON拡張パックを切り替えます。プラグインはコードを実行できません。変更は「OK」または閉じるボタンで保存します。",
        ));
        ui.add_space(6.);

        let mut master = settings.boolean("PluginsEnabled");
        ui.horizontal(|ui| {
            ui.label(i18n::t("プラグインを使う"));
            if widgets::toggle(ui, &mut master, i18n::t("プラグインを使う")).changed() {
                match settings.set("PluginsEnabled", json!(master)) {
                    Ok(()) => {
                        self.refresh(settings, directory);
                        status = Some(changed_message());
                    }
                    Err(error) => status = Some(error),
                }
            }
            if ui.button(i18n::t("読み直す")).clicked() {
                self.refresh(settings, directory);
                status = Some(i18n::t("プラグインを読み直しました。").to_owned());
            }
        });

        let Some(discovered) = self.discovered.clone() else {
            return status;
        };
        ui.weak(format!(
            "{}: {}",
            i18n::t("プラグインフォルダー"),
            discovered.directory
        ));
        ui.horizontal(|ui| {
            ui.label(i18n::t("検索"));
            ui.text_edit_singleline(&mut self.filter);
            ui.weak(format!(
                "{} {} / {} {}",
                discovered
                    .plugins
                    .iter()
                    .filter(|plugin| plugin.enabled)
                    .count(),
                i18n::t("件が有効"),
                discovered.plugins.len(),
                i18n::t("件")
            ));
        });
        ui.add_space(6.);

        let filter = self.filter.to_lowercase();
        let mut any = false;
        for info in &discovered.plugins {
            if !filter.is_empty()
                && ![
                    info.id.as_str(),
                    info.name.as_str(),
                    info.description.as_str(),
                    info.author.as_str(),
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(&filter))
            {
                continue;
            }
            any = true;
            if let Some(message) = self.plugin_card(ui, info, settings, directory) {
                status = Some(message);
            }
            ui.add_space(6.);
        }
        if !any {
            ui.weak(i18n::t("条件に合うプラグインがありません。"));
        }
        if !discovered.errors.is_empty() {
            ui.separator();
            ui.colored_label(
                egui::Color32::from_rgb(180, 40, 40),
                i18n::t("読み込めなかったプラグイン"),
            );
            for error in &discovered.errors {
                ui.weak(error);
            }
        }
        status
    }

    fn plugin_card(
        &mut self,
        ui: &mut egui::Ui,
        info: &PluginInfo,
        settings: &mut Settings,
        directory: &Path,
    ) -> Option<String> {
        let mut status = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let mut selected = info.selected;
                let toggle = ui.add_enabled_ui(info.manifest_enabled, |ui| {
                    widgets::toggle(ui, &mut selected, &info.name)
                });
                if toggle.inner.changed() {
                    let result = (|| -> Result<(), String> {
                        if selected {
                            settings.set("PluginsEnabled", json!(true))?;
                        }
                        plugin::set_enabled(settings, &info.id, selected)
                    })();
                    match result {
                        Ok(()) => {
                            self.refresh(settings, directory);
                            status = Some(changed_message());
                        }
                        Err(error) => status = Some(error),
                    }
                }
                ui.strong(&info.name);
                if !info.version.is_empty() {
                    ui.weak(format!("v{}", info.version));
                }
                ui.weak(if info.bundled {
                    i18n::t("同梱")
                } else {
                    i18n::t("追加")
                });
                if !info.manifest_enabled {
                    ui.weak(i18n::t("plugin.json で無効"));
                } else if info.selected && !info.enabled {
                    ui.weak(i18n::t("全体がオフのため未使用"));
                }
            });
            ui.weak(&info.id);
            if !info.description.is_empty() {
                ui.label(&info.description);
            }
            let mut credits = Vec::new();
            if !info.author.is_empty() {
                credits.push(info.author.clone());
            }
            if !info.license.is_empty() {
                credits.push(info.license.clone());
            }
            if !credits.is_empty() {
                ui.weak(credits.join(" / "));
            }
            if !info.homepage.is_empty() {
                ui.hyperlink_to(i18n::t("配布元"), &info.homepage);
            }
            ui.weak(counts_text(info));
            ui.weak(&info.source);

            let expanded = self.expanded.contains(&info.id);
            if ui
                .button(if expanded {
                    i18n::t("詳細を閉じる")
                } else {
                    i18n::t("詳細")
                })
                .clicked()
            {
                if expanded {
                    self.expanded.remove(&info.id);
                } else {
                    self.expanded.insert(info.id.clone());
                }
            }
            if self.expanded.contains(&info.id) {
                ui.separator();
                if !info.dictionaries.is_empty() {
                    ui.strong(i18n::t("辞書"));
                    for dictionary in &info.dictionaries {
                        ui.label(format!(
                            "{} ({}) - {} {}",
                            dictionary.name,
                            dictionary.id,
                            dictionary.entries,
                            i18n::t("語")
                        ));
                        if !dictionary.description.is_empty() {
                            ui.weak(&dictionary.description);
                        }
                    }
                }
                if !info.ai_models.is_empty() {
                    ui.strong(i18n::t("AIモデル"));
                    for model in &info.ai_models {
                        ui.label(format!(
                            "{} / {} / {}{}",
                            model.label,
                            model.family,
                            model.protocol,
                            if model.available {
                                ""
                            } else {
                                i18n::t("（利用不可）")
                            }
                        ));
                        ui.weak(format!(
                            "{} / {:.1} MB",
                            model.license,
                            model.files.iter().map(|file| file.size).sum::<u64>() as f64
                                / 1_000_000.
                        ));
                        ui.hyperlink_to(i18n::t("モデルの説明・配布元"), &model.source);
                    }
                    if info.enabled {
                        ui.weak(i18n::t(
                            "利用可能なモデルは「変換」のAIモデル一覧から選んでインストールできます。",
                        ));
                    }
                }
                if !info.settings.is_empty() {
                    ui.strong(i18n::t("プラグインの設定"));
                    for spec in &info.settings {
                        if let Some(message) = setting_editor(ui, spec, settings) {
                            status = Some(message);
                        }
                    }
                }
            }
        });
        status
    }
}

fn changed_message() -> String {
    i18n::t("変更は「OK」または閉じるボタンで保存します。").to_owned()
}

fn counts_text(info: &PluginInfo) -> String {
    let counts = &info.counts;
    format!(
        "{} {} / {} {} / {} {} / {} {} / {} {} ({} {}) / {} {} / {} {}",
        i18n::t("候補"),
        counts.candidates,
        i18n::t("絵文字"),
        counts.emoji,
        i18n::t("定型句"),
        counts.snippets,
        i18n::t("文脈"),
        counts.contexts,
        i18n::t("辞書"),
        counts.dictionaries,
        counts.dictionary_entries,
        i18n::t("語"),
        i18n::t("AIモデル"),
        counts.ai_models,
        i18n::t("設定"),
        counts.settings,
    )
}

fn setting_editor(
    ui: &mut egui::Ui,
    spec: &SettingSpec,
    settings: &mut Settings,
) -> Option<String> {
    let mut status = None;
    let value = settings
        .0
        .get(&spec.key)
        .cloned()
        .unwrap_or_else(|| spec.default.clone());
    ui.push_id(&spec.key, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(&spec.label)
                .on_hover_text(format!("{}\n{}", spec.description, spec.key));
            ui.weak(&spec.category);
            match spec.kind.as_str() {
                "Boolean" => {
                    let mut enabled = value.as_bool().unwrap_or(false);
                    if widgets::toggle(ui, &mut enabled, &spec.label).changed() {
                        status = set_setting(settings, spec, json!(enabled));
                    }
                }
                "Integer" => {
                    let mut number = value.as_i64().unwrap_or(0);
                    let mut editor = egui::DragValue::new(&mut number);
                    if let (Some(minimum), Some(maximum)) = (spec.minimum, spec.maximum) {
                        editor = editor.range(minimum..=maximum);
                    } else if let Some(minimum) = spec.minimum {
                        editor = editor.range(minimum..=i64::MAX);
                    } else if let Some(maximum) = spec.maximum {
                        editor = editor.range(i64::MIN..=maximum);
                    }
                    if ui.add(editor).changed() {
                        status = set_setting(settings, spec, json!(number));
                    }
                }
                "Choice" => {
                    let mut selected = value.as_str().unwrap_or_default().to_owned();
                    let previous = selected.clone();
                    egui::ComboBox::from_id_salt(&spec.key)
                        .selected_text(&selected)
                        .show_ui(ui, |ui| {
                            for choice in &spec.choices {
                                ui.selectable_value(&mut selected, choice.clone(), choice);
                            }
                        });
                    if selected != previous {
                        status = set_setting(settings, spec, json!(selected));
                    }
                }
                _ => {
                    let mut text = value.as_str().unwrap_or_default().to_owned();
                    if ui.text_edit_singleline(&mut text).changed() {
                        status = set_setting(settings, spec, Value::String(text));
                    }
                }
            }
        });
        if !spec.description.is_empty() {
            ui.weak(&spec.description);
        }
    });
    status
}

fn set_setting(settings: &mut Settings, spec: &SettingSpec, value: Value) -> Option<String> {
    match settings.set(&spec.key, value) {
        Ok(()) => Some(changed_message()),
        Err(error) => Some(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_refresh_lists_bundled_plugins() {
        let directory = std::env::temp_dir().join("meltype-settings-plugin-panel-none");
        let mut panel = PluginPanel::default();
        panel.refresh(&Settings::default(), &directory);
        let discovered = panel.discovered.unwrap();
        assert_eq!(discovered.plugins.len(), 4);
        assert!(discovered
            .plugins
            .iter()
            .all(|plugin| plugin.bundled && plugin.selected && !plugin.enabled));
    }
}

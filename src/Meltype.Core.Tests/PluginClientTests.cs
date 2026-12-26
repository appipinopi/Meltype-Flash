// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi

using System.Text.Json;
using Meltype.Config;
using Meltype.Plugins;

namespace Meltype.Tests;

internal static class PluginClientTests
{
    [Test]
    public static void PluginClient_ListsPluginsDictionariesModelsAndSettings()
    {
        string? request = null;
        var client = new PluginClient(json =>
        {
            request = json;
            return """
                {
                  "pluginsEnabled": true,
                  "directory": "/profile/plugins",
                  "plugins": [{
                    "id": "meltype.developer-terms",
                    "name": "開発ことば辞書",
                    "version": "1.0.0",
                    "description": "開発用語",
                    "author": "Meltype-FLASH",
                    "license": "GPL-3.0-or-later",
                    "homepage": "",
                    "bundled": true,
                    "source": "同梱",
                    "manifestEnabled": true,
                    "selected": true,
                    "enabled": true,
                    "counts": {
                      "candidates": 0, "emoji": 0, "snippets": 0, "contexts": 0,
                      "dictionaries": 1, "dictionaryEntries": 10,
                      "aiModels": 1, "settings": 2
                    },
                    "dictionaries": [{
                      "pluginId": "meltype.developer-terms", "id": "dev-terms",
                      "name": "開発ことば", "description": "", "entries": 10
                    }],
                    "aiModels": [],
                    "settings": [{
                      "pluginId": "meltype.developer-terms",
                      "key": "meltype.developer-terms.include-english",
                      "label": "英語も出す", "description": "", "category": "候補",
                      "type": "Boolean", "default": true, "choices": [],
                      "minimum": null, "maximum": null
                    }]
                  }],
                  "errors": ["bad.json: 壊れています"],
                  "dictionaryPacks": [{
                    "pluginId": "meltype.developer-terms", "id": "dev-terms",
                    "name": "開発ことば", "description": "", "entries": 10
                  }],
                  "aiModels": [{
                    "id": "example-model", "family": "Zenz", "label": "Example",
                    "protocol": "zenz-v3", "directory": "example-model",
                    "source": "https://example.com/model", "license": "MIT",
                    "available": true,
                    "files": [{
                      "name": "model.gguf", "url": "https://example.com/model.gguf",
                      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                      "size": 123
                    }]
                  }],
                  "settings": [{
                    "pluginId": "meltype.developer-terms",
                    "key": "meltype.developer-terms.include-english",
                    "label": "英語も出す", "description": "", "category": "プラグイン",
                    "type": "Boolean", "default": true, "choices": [],
                    "minimum": null, "maximum": null
                  }]
                }
                """;
        });

        var catalog = client.List();

        Assert.True(request?.Contains("\"plugins_list\"") == true, "plugins_list を送る");
        Assert.True(catalog.PluginsEnabled, "全体が有効");
        Assert.Equal(1, catalog.Plugins.Count);
        Assert.True(catalog.Plugins[0].Bundled && catalog.Plugins[0].Selected && catalog.Plugins[0].Enabled,
            "同梱・選択・実効状態を読む");
        Assert.Equal(10, catalog.Plugins[0].Counts.DictionaryEntries);
        Assert.Equal("dev-terms", catalog.Plugins[0].Dictionaries[0].Id);
        Assert.Equal("候補", catalog.Plugins[0].Settings[0].Category);
        Assert.Equal("dev-terms", catalog.DictionaryPacks[0].Id);
        Assert.Equal("example-model", catalog.AiModels[0].Id);
        Assert.Equal(123UL, catalog.AiModels[0].Files[0].Size);
        Assert.Equal("meltype.developer-terms.include-english", catalog.Settings[0].Key);
        Assert.True(catalog.Settings[0].Default.GetBoolean(), "設定の既定値を読む");
        Assert.Equal(1, catalog.Errors.Count);
    }

    [Test]
    public static void PluginClient_SetEnabledReloadAndError()
    {
        var requests = new List<string>();
        var client = new PluginClient(json =>
        {
            requests.Add(json);
            return json.Contains("plugin_set_enabled")
                ? """{"saved":true,"id":"meltype.kaomoji","enabled":false}"""
                : """{"plugins":4,"errors":[]}""";
        });

        var saved = client.SetEnabled("meltype.kaomoji", false);
        var reloaded = client.Reload();

        Assert.True(saved.Saved && !saved.Enabled, "無効化を保存する");
        Assert.Equal(4, reloaded.Plugins);
        Assert.True(requests[0].Contains("\"plugin_set_enabled\"")
                    && requests[0].Contains("\"meltype.kaomoji\""), "id を送る");
        Assert.True(requests[1].Contains("\"plugins_reload\""), "読み直しを送る");

        var failing = new PluginClient(_ => """{"error":"プラグイン id が正しくありません"}""");
        var threw = false;
        try { failing.SetEnabled("bad,id", true); }
        catch (PluginControlException error) { threw = error.Message.Contains("正しくありません"); }
        Assert.True(threw, "Rust側のエラーを例外にする");
    }

    [Test]
    public static void Settings_PreservesPluginSettings()
    {
        var directory = Path.Combine(Path.GetTempPath(), "meltype-plugin-settings-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        try
        {
            var path = Path.Combine(directory, "config.json");
            File.WriteAllText(path, """
                {
                  "PluginsEnabled": true,
                  "PluginDirectory": "D:/plugins",
                  "PluginDisabled": "meltype.emoji",
                  "meltype.developer-terms.include-english": false,
                  "meltype.developer-terms.style": "短い"
                }
                """);

            var loaded = Settings.Load(path);
            Assert.True(loaded.PluginsEnabled, "プラグイン全体の設定を読む");
            Assert.Equal("D:/plugins", loaded.PluginDirectory);
            Assert.Equal("meltype.emoji", loaded.PluginDisabled);
            Assert.True(loaded.AdditionalSettings.TryGetValue(
                "meltype.developer-terms.include-english", out var includeEnglish)
                && !includeEnglish.GetBoolean(), "プラグイン独自設定を読む");

            loaded.Save(path);
            var saved = File.ReadAllText(path);
            Assert.True(saved.Contains("\"meltype.developer-terms.include-english\": false"),
                "保存し直してもプラグイン独自設定を消さない");
            Assert.True(saved.Contains("\"meltype.developer-terms.style\""),
                "選択式のプラグイン独自設定も残す");

            var clone = loaded.Clone();
            clone.AdditionalSettings["meltype.developer-terms.include-english"] =
                JsonDocument.Parse("true").RootElement.Clone();
            Assert.True(!loaded.AdditionalSettings["meltype.developer-terms.include-english"].GetBoolean(),
                "Clone はプラグイン独自設定を共有しない");
        }
        finally { Directory.Delete(directory, recursive: true); }
    }
}

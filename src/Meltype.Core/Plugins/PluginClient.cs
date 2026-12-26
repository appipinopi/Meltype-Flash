// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi

using System.Text.Json;
using System.Text.Json.Nodes;

namespace Meltype.Plugins;

/// <summary>プラグインが足すものの件数。</summary>
public sealed record PluginCounts(
    int Candidates,
    int Emoji,
    int Snippets,
    int Contexts,
    int Dictionaries,
    int DictionaryEntries,
    int AiModels,
    int Settings);

/// <summary>見つかったプラグイン1件の表示用情報。</summary>
public sealed record PluginInfo(
    string Id,
    string Name,
    string Version,
    string Description,
    string Author,
    string License,
    string Homepage,
    bool Bundled,
    string Source,
    bool ManifestEnabled,
    bool Selected,
    bool Enabled,
    PluginCounts Counts,
    IReadOnlyList<PluginDictionaryPack> Dictionaries,
    IReadOnlyList<PluginAiModel> AiModels,
    IReadOnlyList<PluginSettingSpec> Settings);

/// <summary>有効なプラグインが足した辞書パックの概要。</summary>
public sealed record PluginDictionaryPack(
    string PluginId,
    string Id,
    string Name,
    string Description,
    int Entries);

/// <summary>プラグインが足したAIモデルのファイル1件。</summary>
public sealed record PluginAiModelFile(string Name, string Url, string Sha256, ulong Size);

/// <summary>有効なプラグインが足したAIモデル。</summary>
public sealed record PluginAiModel(
    string Id,
    string Family,
    string Label,
    string Protocol,
    string Directory,
    string Source,
    string License,
    bool Available,
    IReadOnlyList<PluginAiModelFile> Files);

/// <summary>プラグインが足した設定項目。Type は Boolean / String / Integer / Choice。</summary>
public sealed record PluginSettingSpec(
    string PluginId,
    string Key,
    string Label,
    string Description,
    string Category,
    string Type,
    JsonElement Default,
    IReadOnlyList<string> Choices,
    long? Minimum,
    long? Maximum);

/// <summary>プラグイン一覧と、有効なプラグインが足した辞書・AIモデル・設定。</summary>
public sealed record PluginCatalog(
    bool PluginsEnabled,
    string Directory,
    IReadOnlyList<PluginInfo> Plugins,
    IReadOnlyList<string> Errors,
    IReadOnlyList<PluginDictionaryPack> DictionaryPacks,
    IReadOnlyList<PluginAiModel> AiModels,
    IReadOnlyList<PluginSettingSpec> Settings);

/// <summary>プラグインの有効・無効を保存した結果。</summary>
public sealed record PluginSetEnabledResult(bool Saved, string Id, bool Enabled);

/// <summary>プラグインを読み直した結果。</summary>
public sealed record PluginReloadResult(int Plugins, IReadOnlyList<string> Errors);

/// <summary>Rust側のJSON制御がエラーを返したときの例外。</summary>
public sealed class PluginControlException(string message) : InvalidOperationException(message);

/// <summary>
/// Rust側のJSON制御 (meltype_control) を通してプラグインを扱うC# API。
/// Meltype.Core自体はネイティブライブラリを読まないため、ホストが
/// 「JSON文字列を渡すとJSON文字列が返る」入口を渡す。
/// 例: new PluginClient(json =&gt; NativeControl(json))
/// </summary>
public sealed class PluginClient(Func<string, string> control)
{
    private readonly Func<string, string> _control = control ?? throw new ArgumentNullException(nameof(control));

    /// <summary>同梱プラグインとユーザーフォルダーのプラグインを一覧する。</summary>
    public PluginCatalog List()
    {
        var root = Execute(new JsonObject { ["op"] = "plugins_list" });
        return new PluginCatalog(
            Bool(root, "pluginsEnabled"),
            Text(root, "directory"),
            Array(root, "plugins").Select(ParsePlugin).ToList(),
            Strings(root, "errors"),
            Array(root, "dictionaryPacks").Select(ParseDictionaryPack).ToList(),
            Array(root, "aiModels").Select(ParseAiModel).ToList(),
            Array(root, "settings").Select(ParseSettingSpec).ToList());
    }

    /// <summary>
    /// プラグイン1件の有効・無効を保存する。有効にしたときは全体の
    /// PluginsEnabledも有効になる。保存後すぐに読み直して反映する。
    /// </summary>
    public PluginSetEnabledResult SetEnabled(string id, bool enabled)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(id);
        var root = Execute(new JsonObject
        {
            ["op"] = "plugin_set_enabled",
            ["id"] = id,
            ["enabled"] = enabled,
        });
        return new PluginSetEnabledResult(Bool(root, "saved"), Text(root, "id"), Bool(root, "enabled"));
    }

    /// <summary>設定に従ってプラグインを読み直す。</summary>
    public PluginReloadResult Reload()
    {
        var root = Execute(new JsonObject { ["op"] = "plugins_reload" });
        return new PluginReloadResult(
            root.TryGetProperty("plugins", out var plugins) && plugins.TryGetInt32(out var count) ? count : 0,
            Strings(root, "errors"));
    }

    private JsonElement Execute(JsonObject request)
    {
        var response = _control(request.ToJsonString())
            ?? throw new PluginControlException("プラグイン制御から応答がありませんでした。");
        using var document = JsonDocument.Parse(response);
        var root = document.RootElement.Clone();
        if (root.ValueKind == JsonValueKind.Object
            && root.TryGetProperty("error", out var error)
            && error.ValueKind == JsonValueKind.String)
        {
            throw new PluginControlException(error.GetString() ?? "プラグインの操作に失敗しました。");
        }
        if (root.ValueKind != JsonValueKind.Object)
            throw new PluginControlException("プラグイン制御の応答が正しくありません。");
        return root;
    }

    private static PluginInfo ParsePlugin(JsonElement value) => new(
        Text(value, "id"),
        Text(value, "name"),
        Text(value, "version"),
        Text(value, "description"),
        Text(value, "author"),
        Text(value, "license"),
        Text(value, "homepage"),
        Bool(value, "bundled"),
        Text(value, "source"),
        Bool(value, "manifestEnabled", true),
        Bool(value, "selected"),
        Bool(value, "enabled"),
        ParseCounts(value.TryGetProperty("counts", out var counts) ? counts : default),
        Array(value, "dictionaries").Select(ParseDictionaryPack).ToList(),
        Array(value, "aiModels").Select(ParseAiModel).ToList(),
        Array(value, "settings").Select(ParseSettingSpec).ToList());

    private static PluginCounts ParseCounts(JsonElement value) => new(
        Int(value, "candidates"),
        Int(value, "emoji"),
        Int(value, "snippets"),
        Int(value, "contexts"),
        Int(value, "dictionaries"),
        Int(value, "dictionaryEntries"),
        Int(value, "aiModels"),
        Int(value, "settings"));

    private static PluginDictionaryPack ParseDictionaryPack(JsonElement value) => new(
        Text(value, "pluginId"),
        Text(value, "id"),
        Text(value, "name"),
        Text(value, "description"),
        Int(value, "entries"));

    private static PluginAiModel ParseAiModel(JsonElement value) => new(
        Text(value, "id"),
        Text(value, "family"),
        Text(value, "label"),
        Text(value, "protocol"),
        Text(value, "directory"),
        Text(value, "source"),
        Text(value, "license"),
        Bool(value, "available"),
        Array(value, "files").Select(file => new PluginAiModelFile(
            Text(file, "name"),
            Text(file, "url"),
            Text(file, "sha256"),
            file.TryGetProperty("size", out var size) && size.ValueKind == JsonValueKind.Number && size.TryGetUInt64(out var bytes) ? bytes : 0)).ToList());

    private static PluginSettingSpec ParseSettingSpec(JsonElement value) => new(
        Text(value, "pluginId"),
        Text(value, "key"),
        Text(value, "label"),
        Text(value, "description"),
        Text(value, "category"),
        Text(value, "type"),
        value.TryGetProperty("default", out var fallback) ? fallback.Clone() : default,
        Strings(value, "choices"),
        NullableInt64(value, "minimum"),
        NullableInt64(value, "maximum"));

    private static IEnumerable<JsonElement> Array(JsonElement value, string name) =>
        value.ValueKind == JsonValueKind.Object
        && value.TryGetProperty(name, out var array)
        && array.ValueKind == JsonValueKind.Array
            ? array.EnumerateArray().Select(item => item.Clone())
            : [];

    private static IReadOnlyList<string> Strings(JsonElement value, string name) =>
        Array(value, name)
            .Where(item => item.ValueKind == JsonValueKind.String)
            .Select(item => item.GetString() ?? "")
            .ToList();

    private static string Text(JsonElement value, string name) =>
        value.ValueKind == JsonValueKind.Object
        && value.TryGetProperty(name, out var text)
        && text.ValueKind == JsonValueKind.String
            ? text.GetString() ?? ""
            : "";

    private static bool Bool(JsonElement value, string name, bool fallback = false) =>
        value.ValueKind == JsonValueKind.Object
        && value.TryGetProperty(name, out var flag)
        && flag.ValueKind is JsonValueKind.True or JsonValueKind.False
            ? flag.GetBoolean()
            : fallback;

    private static int Int(JsonElement value, string name) =>
        value.ValueKind == JsonValueKind.Object
        && value.TryGetProperty(name, out var number)
        && number.ValueKind == JsonValueKind.Number
        && number.TryGetInt32(out var result)
            ? result
            : 0;

    private static long? NullableInt64(JsonElement value, string name) =>
        value.ValueKind == JsonValueKind.Object
        && value.TryGetProperty(name, out var number)
        && number.ValueKind == JsonValueKind.Number
        && number.TryGetInt64(out var result)
            ? result
            : null;
}

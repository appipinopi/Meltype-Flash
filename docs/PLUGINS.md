# プラグイン (変換の拡張パック)

プラグインは、変換の候補・絵文字・定型句・文脈の規則・辞書・AIモデル・設定項目を、外から足せるしくみです。
入れるのは JSON のファイル 1 つだけです。プラグインはコードを実行できず、入力の途中でネットワークにもつながりません。

対応する版: v1.1.31 以降。
設定画面のプラグイン一覧は、Windows・macOS・Linux の設定アプリと Android にあります。
ChromeOS 拡張 (WebAssembly 版) は、この版ではまだプラグインを読み込みません。

## 1. 同梱プラグインと追加プラグイン

最初から入っている同梱プラグインは 4 つです。

| id | 名前 | 内容 |
| --- | --- | --- |
| `meltype.kaomoji` | かおもじ | かおもじの候補と文脈 |
| `meltype.business-snippets` | ビジネス定型句 | 仕事の文面の予測候補 |
| `meltype.emoji` | えもじ | 絵文字の候補 |
| `meltype.developer-terms` | 開発ことば辞書 | 開発用語の辞書と設定項目の例 |

追加プラグインは、プロファイルの中の `plugins` フォルダーに置きます。

```
<プロファイル>/plugins/
  kaomoji/
    plugin.json
  my-words.json
```

- フォルダー 1 つに `plugin.json` を入れる形と、`名前.json` をそのまま置く形のどちらでも読めます。
- プロファイルの場所は OS ごとに決まっています。設定画面の「プラグインフォルダー」に別の場所を書けば、そちらを読みます。
- 設定画面の「読み直す」を押すと、ファイルを足したあとでも読み直せます。入力セッションも、設定の再読み込み時にプラグインを読み直します。

## 2. 有効にする

既定では読みません。設定の「1. 全般」にある「プラグインを使う」をオンにしてください。
同梱・追加プラグインは、同じ一覧で 1 つずつ切り替えられます。プラグインをオンにすると、全体の「プラグインを使う」もオンになります。

- 一覧では、名前・版・説明・作者・ライセンス・配布元・中身の件数・辞書・AIモデル・設定項目・読み込みの誤りを見られます。
- 「使わないプラグイン」に id をカンマで区切って書いても、フォルダーに置いたまま一部だけ止められます (例: `sample.kaomoji, sample.weather`)。
- `plugin.json` の中に `"enabled": false` と書くと、そのプラグインは一覧に出ますが切り替えられません。
- 全体がオフのときは、個別に選ばれていても実際には使いません。一覧では「全体がオフのため未使用」と表示します。

## 3. 書式

```json
{
  "id": "sample.kaomoji",
  "name": "かおもじ",
  "version": "1.0.0",
  "apiVersion": 1,
  "author": "自分の名前",
  "license": "CC0-1.0",
  "homepage": "https://example.com/kaomoji",
  "description": "よく使うかおもじを出します。",
  "contributions": {
    "candidates": { "やったー": ["ヽ(´▽`)/"] },
    "emoji": { "かおもじ": ["🙂"] },
    "snippets": [
      { "reading": "おせわになっております", "text": "お世話になっております。" }
    ],
    "contexts": [
      { "reading": "あか", "candidate": "朱", "context": ["色", "夕日"] }
    ]
  }
}
```

| 項目 | 必須 | 内容 |
| --- | --- | --- |
| `id` | ○ | 2〜64 文字の小文字・数字・`.`・`_`・`-`。プラグインを見分ける名前です。 |
| `apiVersion` | | この版は `1` だけです。書かないと `1` とみなします。 |
| `name` | | 表示する名前 (日本語でよい)。 |
| `version` | | 自分の管理用の版。 |
| `description` / `author` / `license` | | 説明・作者・ライセンス。表示に使います。 |
| `homepage` | | 配布元。`https://` で始まる URL だけ書けます。 |
| `enabled` | | `false` で使いません。一覧には出ます。 |
| `contributions` | ○ | 下の 7 つのどれか 1 つ以上。 |

### 候補 `candidates`

`{"読み": ["表記", …]}` の形で書きます。読みはひらがな (小書き・長音 `ー` も可) だけです。

- 打った読みの候補に、**同梱の辞書より先に**並びます。1 回目の Space で先頭に出ます。
- 文節に分けて変換するときも、プラグインの候補を先に並べます。
- 読み 1 つにつき 32 個までです。
- 同じ読みの同じ表記は 1 回だけになります。

### 絵文字 `emoji`

候補と同じ形です。「えもじ」のあとに出る絵文字の候補に、同梱の絵文字の後ろに足されます。

### 定型句 `snippets`

`[{"reading": "読み", "text": "出す文"}]` の形です。読みの途中まで打つと、予測変換に文が出ます。

- 同梱のあいさつの定型句の後ろに並びます。
- 2 文字以上打ったときから出ます (1 文字では出しません)。

### 文脈 `contexts`

`[{"reading": "読み", "candidate": "候補", "context": ["手がかりの語", …]}]` の形です。
前後の語に手がかりが 1 つでも入っていれば、その候補を先に出します。

- 同梱の文脈の規則 (`contexts.txt`) で決まらないときだけ使います。
- 読みは前方一致で見ます。`あけ` に `色` があれば「あけいろ」を「朱色」にします。

### 辞書 `dictionaries`

辞書パックをまとめて足します。候補と同じく、同梱の辞書より先に並びます。

```json
"dictionaries": [
  {
    "id": "dev-terms",
    "name": "開発ことば",
    "description": "開発で使うことばの辞書です。",
    "entries": {
      "でぷろい": ["デプロイ", "deploy"],
      "りぽじとり": ["リポジトリ", "repository"]
    }
  }
]
```

- `id` はほかのプラグインの辞書とも重ならないようにしてください。
- `name` は必須、`description` は任意です。
- 読みと表記の決まりは `candidates` と同じです。

### AIモデル `aiModels`

AIモデルの配布情報を足します。プラグイン自体はモデルをダウンロードしません。
有効にしたプラグインの利用可能なモデルは、設定画面のAIモデル一覧に出て、選んだときに通常のモデルと同じ手順でインストールします。
Android では Shunti 形式のモデルだけが一覧に出ます。

```json
"aiModels": [
  {
    "id": "example-zenz-v3-small",
    "label": "Example Zenz v3 small",
    "family": "Zenz",
    "protocol": "zenz-v3",
    "directory": "example-zenz-v3-small",
    "license": "Apache-2.0",
    "source": "https://example.com/models/example-zenz-v3-small",
    "available": true,
    "files": [
      {
        "name": "model.gguf",
        "url": "https://example.com/models/model.gguf",
        "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "size": 123456789
      }
    ]
  }
]
```

決まりは次のとおりです。

- `family` は `Zenz` / `Jinen` / `Kanakanji` / `Shunti` / `Gamma` / `Qwen` / `Shion` のどれかです。
- Shunti は `protocol` が `shunti`、`directory` が `shunti-` で始まり、ファイルが `kkc_lex.bin` と `kkc_model.bin` の 2 つだけです。
- Shunti 以外は `protocol` が `zenz-v1` / `zenz-v2` / `zenz-v3` / `jinen` のどれかで、ファイルは `model.gguf` 1 つだけです。
- `source` とファイルの `url` は `https://` で始まる URL です。
- `sha256` は 64 文字の 16 進数、`size` は 0 より大きく 4 GiB 以下です。インストール時に照合します。
- モデルの `id` と `directory` は、同梱モデルやほかのプラグインと重なりません。
- `"available": false` のモデルは一覧と詳細には出ますが、選んだりインストールしたりはできません。

### 設定項目 `settings`

プラグイン専用の設定項目を足します。設定画面のプラグイン詳細に表示され、値は通常の設定と同じファイルに保存されます。

```json
"settings": [
  {
    "key": "sample.kaomoji.include-english",
    "type": "Boolean",
    "label": "英語表記も出す",
    "description": "候補に英語表記も足します。",
    "category": "候補",
    "default": true
  },
  {
    "key": "sample.kaomoji.count",
    "type": "Integer",
    "label": "出す個数",
    "category": "候補",
    "default": 3,
    "minimum": 1,
    "maximum": 10
  }
]
```

- `key` は `<プラグインid>.` で始め、そのあとに小文字または数字で始まる名前を続けます。大文字は使えません。例: `sample.kaomoji.include-english`。
- `type` は `Boolean` / `String` / `Integer` / `Choice` のどれかです。
- `category` は任意です。書かないと「プラグイン」になります。
- `Choice` は `choices` に選べる文字列を書き、`default` はそのどれかにします。
- `Integer` は `minimum` と `maximum` で範囲を決められます。範囲外の値は保存できません。
- `String` は 512 文字までで、制御文字は保存できません。
- 辞書プラグインでは、決まった名前の設定だけ変換にも使います。`<id>.include-english` (Boolean) をオフにすると辞書の英語表記を出しません。`<id>.style` (Choice) は `標準` / `短い` / `かたかな` で、辞書候補の並びを変えます。ほかの設定は保存だけを行い、ホスト側で読むためのものです。

## 4. 制限と安全

- コードは実行しません。文字の一覧・規則・配布情報の入れ物だけです。
- 入力の途中でネットワークにつながりません。AIモデルは、設定画面で利用者が選んでインストールしたときだけダウンロードします。
- 1 つのファイルは 1 MiB まで、項目は 1 つのプラグインで 20000 個までです。
- 読めないファイル・書式の誤り・id の重複は、そのファイルだけを飛ばします。ほかのプラグインと通常の変換は止まりません。
- 読み込みの誤りは設定画面のプラグイン一覧に理由つきで表示します。
- 読み込みの結果に、入力した文字の内容は記録しません。

## 5. 見本

`docs/plugins/` に 2 つ置いてあります。`plugins` フォルダーにコピーして、「プラグインを使う」をオンにすると試せます。

- `docs/plugins/kaomoji.json`: かおもじの候補と、色の文脈で「朱」を先に出す例
- `docs/plugins/command-snippets.json`: 定型句の例

同梱プラグインの JSON は `rust/core/data/plugins/` にあります。辞書と設定項目の例は `developer-terms.json` を見てください。

## 6. 読み込みのしかた (開発者向け)

コア (Rust) にまとまっています。各 OS の層は、起動時や設定の再読み込み時に次を呼びます。

```rust
// 設定に従って読む (PluginsEnabled がオフなら中身は使わない)。
let dir = profile.join("plugins");
let loaded = meltype_core::plugin::configure(&settings, &dir);
for error in &loaded.errors {
    // 読めなかった理由 (ファイル名と理由) を設定画面やログに出す。
}
```

- `Session::open` と `Session::reload` は、これと同じ読み込みを自動で行います。
- 読み込んだ中身は `plugin::candidates(読み)` / `plugin::emoji(読み)` / `plugin::snippets(打ちかけ)` / `plugin::context(読み, 前後)` / `plugin::dictionaries()` / `plugin::models()` / `plugin::setting_specs()` で取り出します。
- 一覧表示には `plugin::discover(&settings, &dir)` を使います。同梱と追加の両方、個別に選ばれているか (`selected`)、全体設定まで含めて実際に使われるか (`enabled`)、誤りの一覧が入っています。
- `plugin::load_directory(&dir)` は追加フォルダーだけを読む下位の関数です。同梱も含める通常の読み込みには `configure` を使ってください。

### JSON 制御 API

C ABI の `meltype_control` から、次の操作を使えます。

```json
{"op":"plugins_list"}
{"op":"plugin_set_enabled","id":"meltype.kaomoji","enabled":true}
{"op":"plugins_reload"}
```

`plugins_list` は `pluginsEnabled` / `directory` / `plugins` / `errors` / `dictionaryPacks` / `aiModels` / `settings` を返します。
誤りは `{"error":"理由"}` の形で返ります。

### C# API

`Meltype.Core` の `Meltype.Plugins.PluginClient` で、型のある形で使えます。
`Meltype.Core` は OS に依存しないため、JSON の受け渡しはホスト側から渡します。
たとえば `meltype_control` を包んだ関数を渡してください。

```csharp
using Meltype.Plugins;

var client = new PluginClient(requestJson => CallMeltypeControl(requestJson));
PluginCatalog catalog = client.List();
client.SetEnabled("meltype.kaomoji", true);
client.Reload();
```

C# の `Settings` は `PluginsEnabled` / `PluginDirectory` / `PluginDisabled` と、プラグインが足した設定項目を保存・読み込みで保ちます。

## 7. うまくいかないとき

| 症状 | 見るところ |
| --- | --- |
| 候補が出ない | 「プラグインを使う」と、そのプラグインの両方がオンか。置き場所が `plugins` フォルダーか。「読み直す」を押したか。 |
| 一部だけ出ない | `id` に大文字や空白がないか。読みがカタカナ・漢字になっていないか。設定項目の `key` に大文字がないか。 |
| AIモデルが選べない | プラグインが有効か。`available` が `false` になっていないか。Android では Shunti 形式か。 |
| 順番が思いどおりでない | 候補と辞書は同梱より前、絵文字と定型句は同梱より後ろに並びます。文脈は同梱の規則で決まらないときだけ使います。 |

## 8. プラグインを使わない方法

自分の語を足すだけなら、プラグインを作るより辞書に書くほうが簡単です。

- 単語: プロファイルの `dictionaries/candidates.txt` に `読み 候補` の形で書きます。
- 住所・人名など: ユーザー辞書 (設定画面の「辞書」) に登録します。

プラグインは、配りたい・まとめて切り替えたい・辞書や定型句や文脈やAIモデルまで足したい、というときに使ってください。

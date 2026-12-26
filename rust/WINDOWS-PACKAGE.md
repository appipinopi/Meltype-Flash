<!-- meltype-flash-platform:start -->
<p align="center"><img src="../assets/branding/readme/logo.svg" alt="Meltype-FLASH" width="520"></p>
<a id="meltype-for-windows"></a>
<p align="center"><img src="../assets/branding/readme/windows/hero.svg" alt="Meltype-FLASH for Windows" width="1000"></p>
<p align="center"><b>稲妻のように、言葉の壁を駆け抜ける日本語入力。</b></p>
<p align="center"><a href="https://github.com/appipinopi/Meltype-Flash/releases/latest"><img src="https://img.shields.io/badge/Flash-v1.1.7-ffe34a" alt="Flash v1.1.7"></a> <img src="https://img.shields.io/badge/status-正式版-666973" alt="正式版"></p>
<p align="center"><a href="#インストール">ダウンロード・導入</a> · <a href="#使い方">使い方</a> · <a href="#困ったとき">困ったとき</a> · <a href="https://github.com/appipinopi/Meltype-Flash/issues/new/choose">不具合の報告・提案</a></p>
<p align="center">
  <a href="WINDOWS-PACKAGE.md"><img src="../assets/branding/readme/cards/os-windows-active.svg" alt="Windows" width="32%"></a>
  <a href="../linux/README.md"><img src="../assets/branding/readme/cards/os-linux.svg" alt="Linux" width="32%"></a>
  <a href="../mac/README.md"><img src="../assets/branding/readme/cards/os-mac.svg" alt="Mac" width="32%"></a>
</p>
<p align="center">
  <a href="../android/README.md"><img src="../assets/branding/readme/cards/os-android.svg" alt="Android" width="32%"></a>
  <a href="../chromeos/README.md"><img src="../assets/branding/readme/cards/os-chromeos.svg" alt="ChromeOS" width="32%"></a>
  <a href="../ios/README.md"><img src="../assets/branding/readme/cards/os-ios.svg" alt="iOS" width="32%"></a>
</p>
<p align="center"><a href="../README.md">トップのREADME</a></p>
<!-- meltype-flash-platform:end -->

Windowsの入力欄に直接入力するRust版IMEと、登録不要のポータブル入力を用意しています。
**Windowsへの登録と、各アプリでの実入力の検証は別に扱っています。確認範囲はリリース本文を参照してください。**

<a id="内容"></a>
<h2><img src="../assets/branding/readme/windows/headings/df8764ebcf5d.svg" alt="内容" width="1000"></h2>

- `meltype-flash.exe`：設定画面・管理トレイ。
- `MeltypeTip.dll` と `meltype-tip-worker.exe`：Windows TSF用IME。64bit用と32bitアプリ用を同梱します。
- `meltype-rs.exe`：共通Coreを確認するCLI。
- 管理・更新・ポータブル起動は設定アプリの隠しコマンド（`--manage-windows` / `--update-windows` / `--start-portable`）。辞書・ライセンス・チェックサム。

TSF向けZenzai接続は既定オフの試験実装です。使う場合は自分でモデルとllama-serverを用意します。配布物には同梱しません。実モデルの精度・速度と通常アプリでの入力確認は未実施です。[設定と制限](UPGRADE-1.4.0.md#windowsのzenzai)を参照してください。

[動く環境](#動く環境) · [インストール](#インストール) · [使い方](#使い方) · [困ったとき](#困ったとき) · [アンインストール](#アンインストール) · [開発者向け](#開発者向け)

<a id="動く環境"></a>
<h2><img src="../assets/branding/readme/windows/headings/f378dd1f4672.svg" alt="動く環境" width="1000"></h2>

- Windows 10 / 11 x64。32bitアプリ用のTIP / workerも同梱します。
- IMEを登録する場合は管理者権限。
- 設定画面にはOpenGL 2.0以上が必要です。

Windows ARM64向けのネイティブ配布を案内するものではありません。
本家C#版とは専用の登録ID・実行ファイル名・データ保存先を使います。[共存方針](BRANDING.md) を参照してください。

<a id="インストール"></a>
<h2><img src="../assets/branding/readme/windows/headings/4f36b3b314d8.svg" alt="インストール" width="1000"></h2>

インストールすると、スタートメニューとWinキーのアプリ一覧に「Meltype-FLASH」が登録されます。ZIPを展開して使う場合は、展開先で `.\meltype-flash.exe --start-portable --install-shortcut` を実行するとスタートメニューへ登録してから起動できます。

<a id="セットアップ版"></a>
<h3><img src="../assets/branding/readme/windows/headings/f361bd6b29a2.svg" alt="セットアップ版" width="1000"></h3>

[最新正式版](https://github.com/appipinopi/Meltype-Flash/releases/latest)の`Meltype-flash-Windows-x64-setup.exe`を実行し、管理者権限の確認後に導入します。公開済みZIPと同じ1.0.1バイナリを収めています。

この追加セットアップのインストール動作テストとベンチマーク再測定は未実施です。導入後はOSの入力ソースからMeltype-FLASHを選び、開いていたアプリを起動し直してください。

警告やセキュリティ製品の検出が出た場合は、配布元・ファイル名・チェックサムを確認し、保護機能の無効化を前提に進めないでください。

<a id="zipから登録する"></a>
<h3><img src="../assets/branding/readme/windows/headings/b7962eec4c15.svg" alt="ZIPから登録する" width="1000"></h3>

[最新正式版](https://github.com/appipinopi/Meltype-Flash/releases/latest)の`Meltype-flash-Windows-x64.zip`を全体展開します。
管理者PowerShellで、そのフォルダーから実行します。

```powershell
.\meltype-flash.exe --manage-windows Inspect | Out-Host
.\meltype-flash.exe --manage-windows Install | Out-Host
```

設定アプリはGUIサブシステムのため、PowerShellでは `| Out-Host` を付けると終了まで待ち、結果と終了コード（`$LASTEXITCODE`）を確認できます。

既存導入の更新は新しい配布フォルダーから `--manage-windows Update | Out-Host`。使用中のDLLと旧バージョンのファイルは保持します。
別の場所に登録されたFlashを置き換えるための `--replace-existing` を通常のFlash導入で指定する必要はありません。

<a id="登録不要で試す"></a>
<h3><img src="../assets/branding/readme/windows/headings/c0cbccf1a1d5.svg" alt="登録不要で試す" width="1000"></h3>

同じ`Meltype-flash-Windows-x64.zip`を全体展開し、PowerShellから次を使います。

```powershell
.\meltype-flash.exe --start-portable
# 管理トレイも起動する場合
.\meltype-flash.exe --start-portable --tray
# 設定画面だけを確認する場合
.\meltype-flash.exe --start-portable --settings-only
```

登録不要のバッファ入力です。OS側のIMEは英数入力へ切り替え、ほかの日本語入力と同時に処理しない状態で試してください。

<a id="使い方"></a>
<h2><img src="../assets/branding/readme/windows/headings/504586dee137.svg" alt="使い方" width="1000"></h2>

<a id="登録したime"></a>
<h3><img src="../assets/branding/readme/windows/headings/1d7ca330ed92.svg" alt="登録したIME" width="1000"></h3>

Win + Spaceで入力方法を選んでからテキスト欄へ入力します。設定・トレイの起動だけでは、OSの入力方法は切り替わりません。

| キー | 操作 |
| --- | --- |
| Space | 変換・候補切替 |
| Enter | 確定 |
| Esc | 取消 |
| ← / → | 変換中の文節選択 |
| F6〜F10 | ひらがな・カタカナ・英数などの字種切替 |

設定アプリの入力テストでは、通常の外部アプリへのIME登録と分けてCoreの動作を確認できます。

<a id="ポータブル入力"></a>
<h3><img src="../assets/branding/readme/windows/headings/c5082295d280.svg" alt="ポータブル入力" width="1000"></h3>

Ctrl + Alt + Jで入力をON / OFFにします。未確定文字と候補は別ウィンドウに表示し、確定時に文字を送ります。
通常のUI Automation対応入力欄が対象で、パスワード・読取専用・判別できない入力欄、管理者アプリへの入力は対象外です。
フォーカス移動やショートカットで未確定入力を取り消します。
OS辞書・ライブ変換・確定後訂正・学習の永続保存など、登録したIMEと同じ機能は保証しません。

<a id="プライバシー"></a>
<h2><img src="../assets/branding/readme/windows/headings/3f227be2ff9a.svg" alt="プライバシー" width="1000"></h2>

登録したIMEの既定データは `%LOCALAPPDATA%\Meltype-flash`、ポータブル起動は展開先の `data` を使います。
通常の入力と変換は端末内で処理します。更新確認・更新ファイルの取得や、自分で開く不具合報告は通信を伴います。
本家の個人データを自動で取り込む前提にはしていません。
初回起動の同意画面で同意したあと、Aptabaseへ匿名の利用回数（アプリの版・OSの版・起動回数）を送ります。入力内容・入力履歴・辞書・設定値は送りません。この送信は設定から停止できません。
「打鍵数」の画面で「打鍵を数える」を入れた場合だけ、合計と日ごとの打鍵数を端末内（`keycount.json`）に保存します。打った文字は残しません。同じ画面で「Discord のステータスに表示する」を入れた場合は、今日と合計の回数・1分あたりの回数・起動からの経過だけをDiscordのローカルIPCへ送ります（外のサーバーは通りません）。どちらも既定は有効で、この画面で切れます。

<a id="困ったとき"></a>
<h2><img src="../assets/branding/readme/windows/headings/ecff8916cc2a.svg" alt="困ったとき" width="1000"></h2>

<details>
<summary>設定画面は開くのに入力できない</summary>

IME登録済みか、Win + SpaceでFlashを選んだかを確認します。トレイの「Meltype IME」を選ぶ操作だけでは、Windowsへの登録は実行しません。
設定を変えた後はアプリを開き直し、ポータブル入力や本家プロセスと重なっていないかも確認してください。

</details>

<details>
<summary>アプリによって入力できない・候補が違う</summary>

TSF版とポータブル入力では対応する入力欄が異なります。どちらを使ったか、OS・アプリ名・入力例・期待する結果を [Issues](https://github.com/appipinopi/Meltype-Flash/issues/new/choose) に記載してください。
登録検査の成功は、すべての外部アプリでの入力成功を意味しません。

</details>

<details>
<summary>更新したい</summary>

セットアップ版は新しいセットアップの案内に従います。管理ZIP版は新しいZIPから `.\meltype-flash.exe --manage-windows Update | Out-Host` を実行します。
管理導入では `.\meltype-flash.exe --update-windows Check | Out-Host` で確認し、Stage / Applyは [管理・検証記録](WINDOWS-DEVELOPMENT.md) の対象条件を確認して使ってください。
ポータブル版は必要な `data` を保存してから、新しい配布を別フォルダーへ展開します。

</details>

<a id="アンインストール"></a>
<h2><img src="../assets/branding/readme/windows/headings/0f0d9bc7afc2.svg" alt="アンインストール" width="1000"></h2>

先にWin + Spaceで別の入力方法へ切り替え、Flashのトレイと設定画面を終了します。
セットアップ版はWindowsの「インストールされているアプリ」から削除します。
管理ZIP版は管理者PowerShellで導入に使った管理一式から実行します。

```powershell
.\meltype-flash.exe --manage-windows Uninstall | Out-Host
```

使用中のDLLなど、削除できない旧ファイルが残る場合は、関連アプリを閉じてから `.\meltype-flash.exe --manage-windows Cleanup | Out-Host` を使います。
ポータブル版は終了後、展開フォルダーを削除します。個人データの扱いは導入形式で異なるため、必要な設定・辞書を先に保存してください。

## 任意導入のAI変換

この修正を含むリリースでは、設定の「AI」にZenzaiとshuntiの導入ボタンがあります。未導入のAIを有効にするか「インストール」を押すと確認画面が開き、「はい」で専用環境・辞書・モデルを個人領域へ取得します。パス入力は不要です。両方を導入しておき、使うAIだけを切り替えられます。「OK」で選択を保存します。

shuntiはWindows x64用の別パッケージです。Python・Ollama・Docker・開発用コンパイラーは導入しません。本体ZIPとモデルは別配布で、ランタイムとモデルのSHA-256、起動と変換を検証してから有効にします。未公開のビルドでは、対応する公開ランタイムがない場合は導入できません。

上流は[shunti IME](https://github.com/shuntilettuce/Japanese-IME-for-HarmonyOS-next/tree/14801bffb90c9ea5f2dd0f594943a97ea35c8a1a)の固定ソースを使用します。モデル・辞書のライセンスと出典は任意パッケージの `THIRD_PARTY_NOTICES.md`・`DATA_SOURCES.md`・`UPSTREAM.txt` を参照してください。使用しないAIの設定パスは消去しません。

<a id="開発者向け"></a>
<h2><img src="../assets/branding/readme/windows/headings/f4832b647e65.svg" alt="開発者向け" width="1000"></h2>

Rust 1.88以上とMSVC Build Toolsが必要です。リポジトリのルートから実行します。

```powershell
cargo test -p meltype-core --locked
cargo run -p meltype-settings
cargo run --locked -p meltype-cli --example build-windows -- --with-tip
```

ソースから起動する設定アプリは `meltype-flash.exe` です。登録・更新・起動設定・COM検証の詳細は [Windows管理・検証記録](WINDOWS-DEVELOPMENT.md)、実装差分は [移行記録](MIGRATION.md) を参照してください。

<a id="ライセンス"></a>
<h2><img src="../assets/branding/readme/windows/headings/ce4422debab0.svg" alt="ライセンス" width="1000"></h2>

[GPL-3.0-or-later](../LICENSE)。ランタイムと辞書などの表示は [THIRD-PARTY-NOTICES.md](../THIRD-PARTY-NOTICES.md) を参照してください。

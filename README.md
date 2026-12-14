# report-formatter

読影レポートの記載を統一するための Windows 用ツールです。タスクトレイに常駐し、レポート欄にカーソルを置いてホットキーを押すと、その場でレポートを整形します。

[clipboard-formatter](https://github.com/radiol/clipboard-formatter) を作り直した後継のツールです。

ホットキー(既定は `Ctrl+Shift+F`)を押すと、次の操作を自動で行います。

1. `Ctrl+A` でレポート欄を全選択し、`Ctrl+C` でコピーする
2. 設定したルールで整形する
3. `Ctrl+V` で整形後のテキストを貼り付ける

コピーと貼り付けを手で行う必要はありません。整形の必要がなかった場合は何も貼り付けません。貼り付けは通常の編集として入るので、多くのエディタでは `Ctrl+Z` で元に戻せます。

## 整形の内容

整形は次の順で行います。

1. **重複行の削除**: 先頭から指定した行数の中に、条件に合う行が2つ以上あれば、最初の1行だけを残して残りを削除します。条件は「文言」と「で始まる / で終わる / を含む」の組み合わせで、複数設定できます。既定では「`前回` で始まる行」と「`と比較しました。` で終わる行」を、それぞれ先頭3行の範囲で対象にしています。
2. **置換ルール**: 上から順に1回ずつ適用します。ルールは前のルールの結果を対象にしますが、自分自身が置き換えた後の文字列をもう一度置換することはありません。
3. **半角変換**: 全角英数字・記号(`！`〜`～`)と全角スペースを半角にします。「半角にしない文字」に入れた文字はそのまま残します。

半角変換は最後に行うので、置換ルールは変換前の文字(全角のまま)で書きます。たとえば `，` → `, ` と書いておくと、全角カンマが「半角カンマ+スペース」になります。

置換ルールでは正規表現も使えます(例: `(\d+)\s*mm` → `${1}mm`)。改行は `\n` と書きます。既定のルールには、遠隔読影システムの依頼文に入る文字列 `CRLF` を改行に置き換える `CRLF` → `\n` が入っています。入力の改行コード(CRLF/LF)は、整形後もそのまま保たれます。

## インストール

[Release](https://github.com/radiol/report-formatter/releases) から `report-formatter-windows.exe` をダウンロードし、ダブルクリックで起動します。タスクトレイにアイコンが表示されます。

Windows の起動時に自動で起動したい場合は、`Win+R` で `shell:startup` を開き、exe へのショートカットを置いてください。

### ソースからビルド

```bash
git clone git@github.com:radiol/report-formatter.git
cd report-formatter
cargo build --release
```

## 使い方

| 操作 | 方法 |
| --- | --- |
| 整形する | レポート欄にカーソルを置いてホットキーを押す |
| 設定を変える | トレイアイコンの右クリックメニュー → 「設定...」(またはアイコンをダブルクリック) |
| ログを見る | メニュー → 「ログを開く」 |
| 終了する | メニュー → 「終了」 |

トレイアイコンにマウスを乗せると、前回の実行結果(整形した、変更なし、失敗)が表示されます。失敗したときは警告音が鳴ります。

### 設定画面

設定ファイルで変更できる項目は、すべて設定画面からも変更できます。保存するとすぐに反映され、再起動は不要です。

| タブ | 内容 |
| --- | --- |
| 置換ルール | 置換前と置換後の組の一覧(追加、削除、並べ替え、正規表現の使用、有効/無効の切り替え) |
| 半角変換 | 半角変換のオン/オフ、半角にしない文字の一覧(追加、削除) |
| 重複行の削除 | 文言、条件(で始まる / で終わる / を含む)、対象にする先頭の行数(0 ならすべての行)の一覧 |
| ホットキー・動作 | ホットキー、貼り付け後にクリップボードを戻すかどうか、キー操作の間隔、コピーを待つ時間の上限 |

画面下部のプレビューで、整形結果をその場で確かめられます。

### うまく動かないとき

- **貼り付けられない、古い内容が貼り付けられる**: 設定画面で「キー操作の間隔」を長くしてください(例: 100〜200 ms)。リモート環境ではクリップボードの反映が遅れることがあります。
- **「コピーされたテキストがありません」と出る**: ホットキーを押したときにレポート欄にカーソルがあるか確認してください。
- **ホットキーを登録できない**: 他のアプリが同じキーを使っています。設定画面で別のキーに変えてください。
- **書式が消える**: クリップボードを経由するのはプレーンテキストだけです。太字などの書式を使うエディタでは、書式が失われます。

## 設定ファイル

設定は `%APPDATA%\report-formatter\config.toml` に保存されます(`XDG_CONFIG_HOME` が設定されている場合は `$XDG_CONFIG_HOME/report-formatter/config.toml`)。設定画面で編集できますが、テキストエディタで直接編集しても自動で反映されます。

```toml
hotkey = "Ctrl+Shift+F"
restore_clipboard = false
key_delay_ms = 50
copy_timeout_ms = 1000

[format]
halfwidth = true
halfwidth_exclusions = "　！？〜～"

[[format.duplicate_lines]]
text = "前回"
position = "start"   # start / end / contains
lines = 3            # 0 ならすべての行
enabled = true

[[format.duplicate_lines]]
text = "と比較しました。"
position = "end"
lines = 3
enabled = true

[[format.rules]]
from = "CRLF"
to = "\n"
regex = false
enabled = true
```

前身の clipboard-formatter を使っていた場合は、初回起動時に `%APPDATA%\clipboard-formatter\config.toml` の内容を引き継ぎます(元のファイルはそのまま残ります)。

v0.2 以前の設定ファイル(`[replacements]` と `[exclusions]` を使う形式)は、初回起動時に自動で新しい形式へ変換されます。置換ルールはファイルに書かれていた順に並びます。重複行の削除は、旧設定の `remove_duplicate_previous_lines` に合わせて有効/無効が決まります。元のファイルは `config.toml.bak` として残ります。

ログは同じフォルダの `report-formatter.log` に出力されます。ログには処理の結果だけを記録し、レポートの本文は記録しません。

## コマンドライン

```
report-formatter            タスクトレイに常駐する (Windows)
report-formatter settings   設定画面を開く
report-formatter format     標準入力を整形して標準出力に書き出す
report-formatter --version  バージョンを表示する
```

`format` と `settings` は Linux や macOS でも動くので、ルールの確認に使えます。

## 開発

```bash
cargo test
cargo clippy --all-targets -- -D warnings
# Windows 専用コード (トレイ、キー送信) の型チェック
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
```

| ファイル | 内容 |
| --- | --- |
| `src/format.rs` | 整形処理 |
| `src/config.rs` | 設定ファイルの読み書きと旧形式からの変換 |
| `src/action.rs` | ホットキーを押したときの処理手順 (全選択、コピー、整形、貼り付け) |
| `src/gui.rs` | 設定画面 (egui) |
| `src/tray.rs` | タスクトレイ常駐、ホットキー、設定ファイルの監視 (Windows) |
| `src/win.rs` | Win32 API のラッパー (Windows) |

## ライセンス

このプロジェクトはMITライセンスの下で公開されています。詳細については`LICENSE`ファイルを参照してください。

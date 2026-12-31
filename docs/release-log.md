# 内部リリース配置ログ

`/Applications/Terminal Harbor.app` への配置記録。項目は
[`maintenance.md`](maintenance.md)「このMacでの内部リリース配置」が定めるもの。
新しい配置を先頭に追記する。

---

## 2026-12-31 12:11 — 接続先へ送る大きな要求が途中で切れる問題を修正（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `086e3f433`（11:59の配備と今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-31 12:11:12 JST（`wezterm-gui` の生成時刻） |
| `wezterm-gui`（配置後） | `c4da50b2bd0be5602232672a14779bad02240223be500f49f1eda4b4cf00743a` |
| `wezterm`（配置後） | `54494ec6d45585f9f3250ad14520f6b68402ec22d7c2d851d04e4b50a3b0f860` |
| `wezterm-mux-server`（配置後） | `73493c467f45c22a790775a49572cedcd789b7db6ffd78c063e2024df8e90bda` |
| `strip-ansi-escapes`（配置後） | `c21a574fbbe94ce65059251d11a309d93689c78fe3caf8b7a969ec4eac5d3a6e` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-31 12:11:18 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-install.uIKpCB/old/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

接続先への要求に `Content-Length` がなく、受け側が最初の読み取り分だけを本文と
みなしていた。約1.5KB以上の要求が、届き方によって失敗していた。送る側だけの修正で、
接続先は11:59の版のままで動く。

GUIのHarborテスト199件とリリースビルドが通過した。Full Accessを許可した接続先で、
コマンド実行、中止、ホーム内のファイルの読み取り、110MiBのファイルの往復（SHA-256一致）、
上書きの拒否、Codexの確認への返答と会話の継続を確認した。

---

## 2026-12-31 11:59 — ChatGPTアプリ同梱のCodexに対応（GUI、2台に配置）

| 項目 | 値 |
| --- | --- |
| source commit | `086e3f433`（11:52の配備と今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-31 11:57:52 JST（`wezterm-gui` の生成時刻） |
| `wezterm-gui`（配置後） | `387b09a2ec6434a4e76a9ae12275ee35e7a5d9d4e07dd74b4e0df5690ba34e40` |
| `wezterm`（配置後） | `54494ec6d45585f9f3250ad14520f6b68402ec22d7c2d851d04e4b50a3b0f860` |
| `wezterm-mux-server`（配置後） | `73493c467f45c22a790775a49572cedcd789b7db6ffd78c063e2024df8e90bda` |
| `strip-ansi-escapes`（配置後） | `c21a574fbbe94ce65059251d11a309d93689c78fe3caf8b7a969ec4eac5d3a6e` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | このMac 11:59:03、接続先のMac 12:01:04 JST |
| 旧バンドル退避先 | このMac `/private/tmp/terminal-harbor-install.C2T20I/old/`、接続先 `/private/tmp/terminal-harbor-install.bXZuFQ/old/`（接続先の従来版は `/private/tmp/terminal-harbor-install.9640MX/old/`） |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

ChatGPTアプリ内のCodexを、ほかに見つからない場合の候補に加えた。接続先のMacには
11:56:40に11:52の版を入れ、続けてこの版に更新した。

GUIのHarborテスト198件とリリースビルドが通過し、2台ともペイン数は変わらなかった。
接続先でCodexのサーバーが起動して応答することを確認した。Full Accessは2台ともOffで、
MCPからの操作は未確認。

---

## 2026-12-31 11:52 — 接続先の表示名をTailscaleのデバイス名に固定（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `086e3f433`（10:50の配備と今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-31 11:51:54 JST（`wezterm-gui` の生成時刻） |
| `wezterm-gui`（配置後） | `a875fe5747b0aa02fd81387307851fa77fbb56d7d5d8ea508792b201c67cca4a` |
| `wezterm`（配置後） | `54494ec6d45585f9f3250ad14520f6b68402ec22d7c2d851d04e4b50a3b0f860` |
| `wezterm-mux-server`（配置後） | `73493c467f45c22a790775a49572cedcd789b7db6ffd78c063e2024df8e90bda` |
| `strip-ansi-escapes`（配置後） | `c21a574fbbe94ce65059251d11a309d93689c78fe3caf8b7a969ec4eac5d3a6e` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-31 11:52:01 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-install.Ubs7LG/old/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

接続先がIPアドレスだけを返すと、表示名がMacの登録名に戻っていた。このMacの
`tailscale status` をIPアドレスで照合して補い、最後に分かった名前を保存する。

GUIのHarborテスト198件とリリースビルドが通過した。再起動後もペインは一致し、
IPアドレスだけを返す実際の接続先がTailscaleのデバイス名で表示されることを確認した。

---

## 2026-12-31 10:50 — ペアリング済みMacへのFull AccessとCodexとのやりとり（GUI・CLI）

| 項目 | 値 |
| --- | --- |
| source commit | `086e3f433`（前回と今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-31 10:50:21 JST（`wezterm-gui` の生成時刻） |
| `wezterm-gui`（配置後） | `643e00a033c94d901c1ab93348d85f98bd293500513d3ff14dda4113bbae2497` |
| `wezterm`（配置後） | `54494ec6d45585f9f3250ad14520f6b68402ec22d7c2d851d04e4b50a3b0f860` |
| `wezterm-mux-server`（配置後） | `73493c467f45c22a790775a49572cedcd789b7db6ffd78c063e2024df8e90bda` |
| `strip-ansi-escapes`（配置後） | `c21a574fbbe94ce65059251d11a309d93689c78fe3caf8b7a969ec4eac5d3a6e` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-31 10:50:43 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-install.MYy0Yb/old/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

接続される側のPairingメニューに、相手ごとの **Full Access**（初期値Off、Tailscale経由の
ペアリングのみ）を追加した。許可した相手はMCPから任意のコマンド、全ファイルの読み書きと
転送、Codexへの指示と返答を行える。範囲と注意点は [harbor-work.md](harbor-work.md) を参照。
このMacは誰にも許可していない。

型チェック、Harborの単体テスト（GUI 197件、CLI 18件、共通 7件）、リリースビルドが通過した。
実際のCodex（0.179.0）で、確認への返答と会話の継続を確認した。再起動後もペインは一致し、
bridgeは200を返した。接続先のMacを使った確認は未実施。

---

## 2026-12-30 15:37 — リモート画面の入力をリモートのカーソル位置に表示（GUI、API 1.14.0）

| 項目 | 値 |
| --- | --- |
| source commit | `086e3f433`（今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-30 15:37:11 JST（`wezterm-gui` の生成時刻） |
| `wezterm-gui`（配置後） | `ec4d6cf2bccd2de478313ced80222a7ff68241e256baa57b4a1c13fe5cbe1a29` |
| `wezterm`（配置後） | `8ba82d5b63c7d39c7a9bfaa34f4a824fe47f8b8b53c6f4d910ada000adf671a0` |
| `wezterm-mux-server`（配置後） | `fca86908fdd5389d25c74b30cfe3a2c9bed8ff57d202a9072802c3f7b56f9c12` |
| `strip-ansi-escapes`（配置後） | `b2753a921b36cb9e49f824372b5c85268920fa4243f338b86916c417013f5190` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-30 15:37:45 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-remote-cursor.FoTAXO/old/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

`/screen` に `cursor`、`/key` に `backspace` を追加し、リモート画面の下書きを相手の
カーソル位置に描く。IMEで確定した文字列と貼り付けも下書きに入る。接続先が1.14.0より
古い場合は従来どおり下部に入力する。

型チェック、再起動の単体テスト、GUIのHarborテスト182件、muxのテスト11件、
リリースビルドが通過した。リモート画面の実機確認は、接続先のMacが未更新のため未実施。

---

## 2026-12-20 17:32 — リモートのTab補完とローカルタブへの復帰（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `e89851138`（前回のペアリング修正と今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-20 17:31:50–17:32:14 JST |
| `wezterm-gui`（配置後） | `b22e73156e2e9d97b6da8e673c712c0d2a4378407ba205f9c986e605df498b06` |
| `wezterm`（配置後） | `de6812fe071325cc2e229f01b4514b9defda02ede655a4d1d746c5c8f84ecca2` |
| `wezterm-mux-server`（配置後） | `8dbee0fd890cab28a35d1861ad2a5ce6f4ab78308b61419a84ea0e71fdd839be` |
| `strip-ansi-escapes`（配置後） | `f8f689d4594623c60a15405963254646e7eb4159974a351691797010c61be5ac` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-20 17:32:55 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-remote-input.zEIZ4L/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

Tabの前に入力中の文字をリモートシェルへ送信する。ローカルタブまたはローカル
ワークスペースを明示的に選ぶと、リモート表示を閉じる。保持再起動後に同じmux
プロセスと11ペインが継続し、ローカルの `/v1/identity` はHTTP 200を返した。

型チェック、再起動の単体テスト、GUIのHarborテスト156件、リリースビルドが通過した。
既存のQR画像への書き込みを避けるためQRテスト1件を除外した。別のMacのzshで
`cd` のパスがTabで補完されることと、選択済みのローカルタブおよびワークスペースを
クリックすると元のシェルに戻ることを実機で確認した。

---

## 2026-12-20 16:48 — デスクトップ間ペアリングの要求を修正（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `e89851138`（今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-20 16:47:09–16:47:50 JST |
| `wezterm-gui`（配置後） | `23d9bead27d7d19173446645a7f12e358986fff72df07b90e41788be33d0e422` |
| `wezterm`（配置後） | `de6812fe071325cc2e229f01b4514b9defda02ede655a4d1d746c5c8f84ecca2` |
| `wezterm-mux-server`（配置後） | `8dbee0fd890cab28a35d1861ad2a5ce6f4ab78308b61419a84ea0e71fdd839be` |
| `strip-ansi-escapes`（配置後） | `f8f689d4594623c60a15405963254646e7eb4159974a351691797010c61be5ac` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-20 16:48:42 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-nonce.ptmdsX/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

Tailscale名とペアリングURIの両方で、送信するnonceを受信側が要求する32バイトに揃えた。
macOSアプリ内蔵のTailscale実行ファイルは明示的にCLIモードで起動する。
保持再起動後に同じmuxプロセスと8ペインが継続し、ローカルの `/v1/identity` はHTTP 200を返した。

型チェック、再起動の単体テスト、新しい要求の互換性テストを含むGUIのHarborテスト153件、
リリースビルドが通過した。既存のQR画像への書き込みを避けるためQRテスト1件を除外した。
実機では、CLI連携を有効にした別のMacへTailscale名でペアリングし、成功表示と相手の
ワークスペースがサイドバーに出ることを確認した。

---

## 2026-12-19 17:27 — Tailscaleペアリングの入力欄と結果表示（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `653e09d83`（今回の変更を含む working tree、dirty あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-19 17:24:55–17:26:10 JST |
| `wezterm-gui`（配置後） | `068257cd1100af7ce1485bd023de6da0a49b8908a87759661424aae6716ff0a0` |
| `wezterm`（配置後） | `f38033992d2078d4c8e401238d32a70680218bff818f91eafb43864e45dee433` |
| `wezterm-mux-server`（配置後） | `5a45c48e3886039771f0411d2d07576302ef8b681ee8a30f2c0a7c943ac53749` |
| `strip-ansi-escapes`（配置後） | `f8f689d4594623c60a15405963254646e7eb4159974a351691797010c61be5ac` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-19 17:27:02 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-pairing.FvMc1W/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

Pairingメニューとコマンドパレットから、接続先の入力、接続中、結果を表示する画面を開く。
GUIの操作変更のため保持再起動を使用した。配置後は新GUIがmuxに接続し、muxプロセスと
既存の7ペインのIDが継続した。ブリッジの `/v1/identity` はHTTP 200を返した。

型チェック、再起動の単体テスト、GUIのHarborテスト152件、リリースビルドが通過した。
既存のQR画像を使うテスト1件はサンドボックスの書き込み制限で失敗したため、既存画像を
保持して除外再実行した。インストール済みバイナリに新メニューと入力案内が含まれることを
確認した。実機のメニュー操作と別端末へのペアリング往復は未確認。

---

## 2026-12-16 12:21 — ワークスペースの保存ディレクトリ（last_cwd）を OSC 7 なしでも更新（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `2277313fa`（working tree クリーン、dirty なし） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-16 12:20–12:21 JST |
| `wezterm-gui`（配置後） | `d84ba67a2b10ad81f2d8c4381d542cb6f1fc6096c502c99821e1186455765835` |
| `wezterm`（配置後） | `09c92bb7f9f108df0e82ddae59800a3a5f8ff0d0a156f465356c7e9f560e9dab` |
| `wezterm-mux-server`（配置後） | `1aac1b6f5c6d875e4ec73730ebb1bea5893c629ca8c67338c514de344a83455b` |
| `strip-ansi-escapes`（配置後） | `588b153ee1dc6c77cb999b3b6635da5eab4a743fdc27adcf28e1119cfe21e291` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-16 12:21 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-previous-20261216d.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

変更は `wezterm-client`（GUI 側 `ClientPane`）と `wezterm-gui` のみ。mux サーバーは
無変更なので保持再起動で十分。

**撤回した配置（12:16）:** 同日 12:16 に配置した `e86445f07` は、render delta の処理中
（renderable ロック保持中）に cwd 変更 Alert を同期発行し、リスナーが同じロックを取りに行って
GUI メインスレッドがデッドロックした（`sample` で `apply_changes_to_surface` →
`get_current_working_dir` → `lock_slow` を確認）。12:17 に 12:05 版へ戻し、応答しない GUI
（pid 16084、実行ファイル名を確認）を終了して `open` で再起動。mux 51031 とペイン 12 件は継続。
該当コミットは未 push のまま修正して `fb96c5749` に置き換えた（Alert をメインスレッドへ遅延）。
退避先: `/private/tmp/Terminal-Harbor-deadlock-20261216.app`。

配置後の受け入れ確認:
- GUI 17097。mux 51031 とペイン 12 件は継続、port 7780 を新 GUI が listen。
- `sample` で GUI メインスレッドにロック待ちがないこと、ログにエラーがないことを確認。
- `workspaces-v1.json` の `last_cwd` が 12:21 に更新され、9 ワークスペースすべてで
  `wezterm cli list` の作業中ペインの cwd と一致（以前は全件 `/Users/example`）。

**未確認:** 実際に `cd` した直後の `last_cwd` 更新と、2 ウィンドウのワークスペースで
ウィンドウを切り替えたときの更新（ユーザーのペインへの入力を避けたため）。

---

## 2026-12-16 12:05 — 複数ウィンドウを持つワークスペースのディレクトリ表示（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `857ff4e50`（working tree クリーン、dirty なし） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-12-16 12:04–12:05 JST |
| `wezterm-gui`（配置後） | `ee542325925fe5f0379ae110f8d6616894cc17a94b1f61f20f5bf979283d212a` |
| `wezterm`（配置後） | `8c347115c894dfc08636e9e14a1697c10b1d0acaeda2ae4cd8ccf7efbde18815` |
| `wezterm-mux-server`（配置後） | `e0f43bb4267be2673cb3fc9fbae9217b19b2738b0e5452fe238eaa1b8afe9eb7` |
| `strip-ansi-escapes`（配置後） | `588b153ee1dc6c77cb999b3b6635da5eab4a743fdc27adcf28e1119cfe21e291` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-12-16 12:05 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-previous-20261216.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

変更は `wezterm-gui` のみ（サイドバー／モバイル bridge のディレクトリ解決が、ワークスペース内で
最後にフォーカスされたウィンドウを優先する）。mux・ワイヤプロトコル・HTTP 契約は無変更なので
保持再起動で十分。テンプレート由来の ANGLE dylib は `otool -L` で参照なしを確認して除外。

配置後の受け入れ確認:
- GUI 51024→14613。`wezterm cli list-clients` に新 GUI PID が接続し、mux 51031 と
  `wezterm cli list` のペイン 12 件は継続（セッション保持）。
- port 7780 を新 GUI PID が listen。

**未確認（実機操作が必要）:** 2 ウィンドウを持つワークスペースで作業側ウィンドウを
フォーカスしたとき、サイドバー行とモバイルの directory がそのウィンドウの cwd になること。
unit test はウィンドウ優先順の決定のみを検証している。

---

## 2026-11-23 18:05 — サイドバーのスクロール、Pairing メニュー、iPad (Sidecar) 移動（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `e0e356015`（working tree クリーン、dirty なし） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) |
| ビルド日時 | 2026-11-23 18:04–18:05 JST |
| `wezterm-gui`（配置後） | `57d49a3004bc023a1d4b3a9693d0b5623a873fc98c1f261d37f906e83a7a981e` |
| `wezterm`（配置後） | `9e877d1dbc1c584a97685ec1ebeaaf48e41b38b75c51dab28335cf3fe4036b91` |
| `wezterm-mux-server`（配置後） | `07d15a7e1ad448e2d349b912184cbd53c2116ced84ee2862f7ce5e8447f61f88` |
| `strip-ansi-escapes`（配置後） | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-11-23 18:05 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-previous-20261123.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

変更は `wezterm-gui` と `window` crate（`WindowOps::move_to_screen`）、`config` の
KeyAssignment 追加のみ。mux・ワイヤプロトコル・PTY・HTTP 契約は無変更なので保持再起動で
十分と判断した。ハッシュは strip + ad-hoc 署名後のインストール済みバンドル実測値で、
ステージ先と一致。テンプレート由来の ANGLE dylib は `otool -L` で参照なしを確認して除外。

配置後の受け入れ確認:
- GUI 1765→90558。`wezterm cli list-clients` に新 GUI PID が接続し、`wezterm cli list`
  のペイン 9 件は継続（セッション保持）。
- port 7780 を新 GUI PID が listen。
- 完成バンドルの `wezterm-gui` に新ラベル（`Move Window to iPad`、
  `Tailscale Auto-Pair: On`、サイドバーの LAN 案内行）が含まれることを strings で確認。

**未確認（実機操作が必要）:** サイドバーのホイールスクロールと選択行追従、Pairing
メニュー各項目と通知、iPad を Sidecar 接続した状態での往復移動と、その画面名が
`ipad`/`sidecar` 判定に合致すること。unit test は可視範囲計算と移動先判定のみを検証している。

---

## 2026-10-12 14:25 — Tailscale device id だけの peer pairing（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `948f2e76e`（working tree クリーン、dirty なし） |
| toolchain | rustc 1.89.0 (29483883e 2025-08-04) |
| ビルド日時 | 2026-10-12 14:19–14:23 JST |
| `wezterm-gui`（配置後） | `0497c1a5b7d56315ce59d2b2b7eed8c1970be26f4bd3284acdbdb1dab1c789f4` |
| `wezterm`（配置後） | `922233f058c37a110bc5683e93c61037b26a0f0d95e7109da6c40c455cf9a6cc` |
| `wezterm-mux-server`（配置後） | `bc9fb807bda3679c04fd4ce684a06a294c3c2e3a1c6f4ecd982d7eb55b1dd32b` |
| `strip-ansi-escapes`（配置後） | `d88dbb5b4736eda77b67361e040a162d7a54a4be96235c931c163cd49d758e73` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-10-12 14:24 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-previous-20261012.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

変更は `wezterm-gui` 内のみ（bridge の `POST /v1/pair/tailnet`、peer client の
Tailscale device id 解決、サイドバー2行、settings schema v2）。mux・ワイヤプロトコル
・PTY は無変更なので保持再起動で十分と判断した。ハッシュは strip + ad-hoc 署名後の
インストール済みバンドル実測値で、ステージ先の実測値と一致。テンプレート由来の
ANGLE dylib 3種は新 `wezterm-gui` が `otool -L` で参照しないことを確認した上で
完成バンドルへ含めていない。

`API_VERSION` は 1.12.0 のまま。mobile app が呼ぶ契約は無変更で、新 endpoint は
desktop peer 専用。mobile repo の OpenAPI 契約へ `/v1/pair/tailnet` と
`TailnetPairResponse` を追加したが、`info.version` は desktop が広告しない値を
書けないよう 1.11.0 のまま据え置いた（契約変更の都上げていく運用には見えない。
なお upstream は `POST /v1/pair/local` を既に文書化しているため、bridge 専用
endpoint を契約へ載せる做法とは矛盾しない）。mobile repo 側は別コミット・別 push。

配置後の受け入れ確認:
- GUI 48381→50465、mux 42003 は継続（保持再起動どおり）。
- port 7780 を新 GUI PID が listen、`/v1/identity` HTTP 200 かつ `server_id` は
  更新前と同一（既存 pairing 無傷）、`_terminal-harbor._tcp` 広告も継続。
- `POST /v1/pair/tailnet` を loopback から叩くと **403 `tailnet pairing is disabled`**。
  opt-in は既定 off で、設定チェックがアドレス判定より先に効く fail-closed を実機で確認。
  この要求は credential を残さない（`mobile-devices.json` は2件・tailscale tagged 0件のまま、
  本機に `paired-desktops.json` は未作成）。
- 完成バンドルの `wezterm-gui` バイナリに新ラベル（`Pair via Tailscale (clipboard)`、
  `Tailscale auto-pair: on/off`）と `/v1/pair/tailnet` が混入していることを strings で確認。

**未確認（実機2台が必要）:** 別マシンを MagicDNS name で実際にペアリングする
往復経路、およびサイドバー2行のクリック操作。unit test は同一 tailnet user 判定、
Tailscale アドレス範囲、device id 解決、pairing request 妥当性のみを検証しており、
実ネットワーク往復は検証していない。切りっぱなしの opt-in は「同じ Tailscale
ユーザーの全 device が無承認で操作可能」になるため、運用文書どおり pairing 後に
off へ戻すこと。

整形: 変更した6ファイルへ `cargo +nightly fmt` をかけたが、未変更行で formatter が
提案した既存の折り返し6箇所（mobile 5・sidebar import 1）は本次変更と無関係なので
HEAD の形に戻した。よって `cargo +nightly fmt --all -- --check` はこの6箇所について
は本次変更前と同じ失敗のまま（改善も悪化もさせていない）。

**追記（同一作業の後始末）:** 上記コミットのテスト fixture と doc 例に、この実機の
MagicDNS サフィックス・ノードID・tailnet user ID・ホスト名・CGNATアドレスを
そのまま書いていたため、後のコミットで全て合成値へ置換した（`tailnet-abc123.ts.net`、
`nSelfExample000`、`100.64.0.10` 等）。置換対象は `#[cfg(test)]` 内と markdown のみで、
配布バイナリのコードは無変更 → 上のハッシュと配置記録はそのまま有効。置換後も
`cargo +stable test -p wezterm-gui harbor` は136件合格。実機識別子の漏出は
`maintenance.md`「内容、バックアップ、pair URIをログ、issue、…コミットへ含めない」に
反するため、以後 fixture は合成値を使うこと。

## 2026-10-11 16:44 — origin/main の一括反映（peer pair・plan・transcript・日本語フォールバック等、mux込み）

| 項目 | 値 |
| --- | --- |
| source commit | `fef8ea189`（working tree クリーン、dirty なし） |
| toolchain | rustc 1.89.0 (29483883e 2025-08-04) |
| ビルド日時 | 2026-10-11 16:41–16:42 JST |
| `wezterm-gui`（配置後） | `fadbf2ed2ceb295e67473ad83c19e8715cea1fece70d0e1ccad3dc411f083333` |
| `wezterm`（配置後） | `4cc71949d776c0e95138d2d510eab6747db8fb73405d7b8483f36fba325699c8` |
| `wezterm-mux-server`（配置後） | `2cb63d0d7468aa94130300a90edaabb30626cfb0fc1f9dcb6f5111683cc6dea6` |
| `strip-ansi-escapes`（配置後） | `962073ef33c8d48536bf21593c752bf01b7bb7d0a22d73abf44b80553cf42af6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、ステージ先と配置後の `--verify --deep --strict` 双方合格 |
| 配置日時 | 2026-10-11 16:43 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-previous-20261011.app` |
| 必要な再起動方式 | 復元付きセッション再起動 (`wezterm restart --full`) |

`2fa5fb464` から `fef8ea189` までの16コミットを一括反映した。内訳は mobile bridge API
1.6.0〜1.12.0 系（2台目のHarbor pair、`/key` の space/tab/shift-tab/enter/left/right、
`/plan` と `/transcript`、色付き screen mirror、Cursor CLI 検出）、サイドバーのワーク
スペース番号表示、Hiragino Sans の日本語フォールバック、初回起動時のランタイムディ
レクトリ作成、`wezterm agent-session` フック系。

**`--full` を選んだ理由:** `wezterm-mux-server-impl/src/sessionhandler.rs`（client attach
時の1回描画プッシュ要求）と `mux/src/localpane.rs`、`procinfo` の変更が mux バイナリに
含まれるため、保持再起動では古いホストに残って無効化する。GUI/mux PID が両方変わる復元
型が必須と判断した（セッションは実行前に破棄了解済み）。

配置後の受け入れ確認: GUI 4059→41991、mux 42003 が `--harbor-session-host` で新バンドル
由来。`wezterm cli list` でペイン1件が復元。port 7780 listen、`/v1/identity` HTTP 200、
`_terminal-harbor._tcp` の mDNS 広告を確認（peers 側の広告も同時に見えており pair 状態
は無傷）。旧テンプレート由来の ANGLE dylib（libEGL/libGLESv2/libGLESv1_CM）は新バイナリ
が `otool -L` で参照しないことを確認した上で完成バンドルから除去した。

ハッシュは strip + ad-hoc 署名後のインストール済みバンドル実測値。target/release の
ビルド直後値とは署名再書き込みのため一致しない。`strip-ansi-escapes` は今回撤変がなく
cargo の再ビルド対象外だったが、内容ハッシュは従来配置と同一（d6f01dd2…）であることを
build ツリー側で確認済み。

未確認: peer pair の新規追加フローそのものと音声インテント（OpenRouter）は実機操作を
要するため、今回のデプロイ検証では identity と mDNS の範囲に留めた。

## 2026-09-23 17:41 — Codexのセッション特定をcwd照合に作り直し（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `47c50d8c6` + 本変更（別作業のG2要約切り詰めと`/key`の`left`/`right`は前回の配置でコミット済み） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30) |
| ビルド日時 | 2026-09-23 17:41 JST |
| `wezterm-gui` | `cff8d348071c31c3387efd921179a42489f3596ebb4de877d9ceb772154c648d` |
| `wezterm` | `96f3d4a873c48ff8577adf2e38fdd8ff865f4b18373cf81dde48fb984bccc2a8` |
| `wezterm-mux-server` | `2d27c17fc892d14f3db2f0143744faa81b6a55cfcd12d5a23d3e4d57f136fe75` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-23 17:41 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260923-174113.app`（同日 17:38 の中間配置分は `/private/tmp/Terminal Harbor.previous-20260923-173817.app`） |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

**API 1.12.0 初版のCodex特定は実機で動かなかった。** ペインのフォアグラウンドプロセスのpidを
前提にしていたが、`get_foreground_process_info`は`LocalPane`にしか実装がなく、GUIが持つ
`ClientPane`では常に`None`を返す。muxが送るのは`TH_PANE_PROCESS`のプロセス名文字列だけで
pidは流れていない（`wezterm-mux-server-impl/src/sessionhandler.rs`のコメントが明記している
とおり）。pidを流すにはmuxプロトコルの変更＝全ペインを落とす完全再起動が要るため採らず、
GUIが実際に持つ情報だけで特定する方式へ作り直した。

`codex`として起動している生きているプロセスを全列挙し（`proc_listallpids`）、それぞれの
開いているrolloutを集め（`PROC_PIDLISTFDS`）、各候補の`session_meta.cwd`とペインのcwdを
照合する。生きているプロセスが掴んでいるログだけが候補なので、同じディレクトリの古いログを
掴むことはない。0件は`session_unidentified`、2件以上は`ambiguous_session`で、同点は破らない。

あわせて、**Codexが`AGENTS.md`をuserのメッセージとして注入する**ことが実機で判明した
（`# AGENTS.md instructions for <path>`の見出しと`<INSTRUCTIONS>`本文）。他のuserターンと
区別する印が無いため見出しで判定して落とす。これを残すと、会話を開くたびにリポジトリの
指示文が本人の発言として先頭に並ぶ。

実機で確認した範囲: Codexのペインで会話が取得できること（`source: codex_rollout`、注入された
`AGENTS.md`が出ないこと、応答にtranscriptのパス・ファイル名・セッションidが出ないこと）、
Claudeのペインが引き続き取得できること、Android実機の会話ビューに「あなた / Codex」として
並ぶこと。なお検証の一時点で応答本文に`/Users/...`が現れたが、これは会話そのものがその
パスに言及していたためで、メタデータの漏洩ではない。
確認していない範囲: 同一ディレクトリで2つのCodexを動かしたときの`ambiguous_session`
（ユニットテストのみ）。

## 2026-09-23 07:44 — エージェント会話取得 API 1.12.0（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `74330dda4` + dirty tree（本変更に加え、別作業のG2要約切り詰めと`/key`の`left`/`right`が未コミットのまま含まれる） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30)。前回と違い Xcode のライセンスに同意済みのため、Command Line Tools ではなく Xcode の SDK でリンクしている |
| ビルド日時 | 2026-09-23 07:44 JST |
| `wezterm-gui` | `76d9db9f08632dce02450eb77dfffa8ba75ef42768025ba4a185bf67fed48e58` |
| `wezterm` | `b99196ebc8b9cb571e57772aee890ddac381a62b41a0177317d222ba949446cd` |
| `wezterm-mux-server` | `79023fcbe1953ccc30d1ac83c140ec98a26bce2857d2ad8bcf417178eed40bee` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-23 07:44 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260923-073748.app`（同日 07:37 の初回配置分は `/private/tmp/th-old-swap.app`、その差し替え分は `/private/tmp/th-old-swap2.app`） |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

`GET /v1/workspaces/{id}/transcript` を追加した。エージェント自身のセッションログから、
人の指示とエージェントの返答だけを返す。**AIエージェントのTUIは画面を描き直すため、
端末のスクロールバックに履歴が残らない**（実測: 同じ`lines=20000`でzshのペインが7,330行
返すのに対し、Claude Codeのペインは30行で`truncated: false`）。`/screen`では返答から
その指示まで遡れないという、行数では解決しない制約への対処。ツール呼び出し・ツール出力・
思考・注入された文脈は落とす。ページングは追記専用ログのバイト位置を不透明カーソルにした
もので、パスやセッションidは応答にもエラーにも出さない。設計と検証手順は
[`agent-transcripts.md`](agent-transcripts.md)。

Codexは登録hookを持たないため、ペインのフォアグラウンドプロセスが開いている
`<codex home>/sessions/**/rollout-*.jsonl`でセッションを特定する（`procinfo`に
`PROC_PIDLISTFDS` / `PROC_PIDFDVNODEPATHINFO` を使う`open_files`を追加）。cwdと時刻からの
推測はせず、候補0で`session_unidentified`、複数で`ambiguous_session`を返す。手書きの
`vnode_fdinfowithpath`レイアウトは、自プロセスが開いたファイルを検出できるかを見る
ユニットテストで実カーネルに対して検証している。

あわせて、ペインのエージェント判定に登録レコードへのフォールバックを足した
(`harbor_workspace::registered_agent_label`)。**保持再起動の直後、新GUIはユーザー変数を
持たず、再exec済みエージェントの実行ファイル名はバージョン文字列になるため、
エージェントのペインが「エージェントなし」と判定される**。この配置の1回目
(07:37) の直後に実測で確認しており、`/plan`（本変更前からのコード）も同じく
`no_agent`を返していた。判定はまず従来どおりプロセス検出、取れなければ
そのペインのhook登録を根拠にする。古い登録は従来どおり読み取り側で`stale_session`
として弾く。

muxは再起動していない（ソケットのmtimeは2026-08-28 12:39のまま）。保持再起動後、
6ペインのペインIDは変わらなかった。なお本作業の開始時点では7ペインあり、うち1つ
（`harbor/terminal-harbor`のClaude Codeセッション、ペイン2）が配置後の一覧から消えている。
そのペインの登録レコードもレジストリから消えており、これはSessionEnd hookが
セッション終了時に行う動作。配置がその終了を引き起こしたかどうかは確認できていない。

実機で確認した範囲（HMAC署名付き、Claude Codeのペインに対して）: 会話の取得、
`limit`のクランプ（1と9999）、8ページ40件を`next_before`で遡って重複・欠落・順序の破綻が
ないこと、応答本文に`/Users/...`・`.jsonl`・セッションidが現れないこと、シェルのペインが
`no_agent`、範囲外および不正なカーソルが`stale_cursor`を返すこと、そして**このセッションの
返答から、それを生成したユーザーの指示まで遡り着けること**（60件・2ページ）。
確認していない範囲: Codexのペインでの実取得と`ambiguous_session`（配置時点で稼働中の
Codexセッションが無かったため、ユニットテストのみ）。

| 項目 | 値 |
| --- | --- |
| source commit | `92a761ab6` + dirty tree（別作業のG2要約切り詰め、`/key`の`left`/`right`が未コミットのまま含まれる） |
| toolchain | rustc 1.97.1 / cargo 1.97.1（`DEVELOPER_DIR=/Library/Developer/CommandLineTools`。Xcodeのライセンス未同意のためCommand Line ToolsのSDKでリンク） |
| ビルド日時 | 2026-09-20 17:42 JST |
| `wezterm-gui` | `fb6aed91bbd1a584605d6f187f05fa245fab05f629666ce5a229fc6ae0e32e29` |
| `wezterm` | `f0837ffca76305a7b888fa2202e463c7a3cf36d87a53b98b0d0508c1b1b58a85` |
| `wezterm-mux-server` | `44610c362514755c653341c5c6ea70c7cd63588bc714fb1f5be5b1906953cfcd` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-20 17:48 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260920-174848.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

`GET /v1/workspaces/{id}/plan`を追加した。エージェントが自分で書いたプランファイルを
全文返し、`/screen`へはフォールバックしない。ペインとセッションの対応はエージェントの
hookが書く`agent-sessions/<pane id>.json`で取り、`ClientPane::remote_pane_id`で引く。
muxプロトコルとmux serverの挙動は変えていない（`wezterm-mux-server`は`wezterm-gui-subcommands`に
依存するため、そこへ新モジュールを足した分だけ再リンクされてハッシュが変わったが、mux側のコード経路は
使わない。稼働中のmuxは置き換えていない）。設計と検証手順は
[`agent-plans.md`](agent-plans.md)。

雛形`assets/macos/Terminal Harbor.app`が持つトップレベルの`libEGL.dylib`、
`libGLESv1_CM.dylib`、`libGLESv2.dylib`が残ったままだと、署名は成功してもstrict検証が
`unsealed contents present in the bundle root`で失敗した。どのバイナリも参照していない
ことを`otool -L`で確認し、ステージング側からだけ除去した（リポジトリの雛形は未変更）。

保持再起動の前後で、GUI PIDは`51951`から`66108`へ変わり、mux PID `23379`（起動
2026-08-28 12:39）、13ペインのペインIDとTTYは変わらなかった。新GUIがポート`7780`をlistenし、
未認証の`/v1/identity`が`version: 1.11.0`を返した。

実機で確認した範囲: 配置済みバンドルの`wezterm agent-session register|end|install-hooks`
（一時的な`HOME`と`CLAUDE_CONFIG_DIR`を使い、実際のレジストリとClaude設定には触れていない。
記録ファイルの権限`0600`/`0700`、別セッションIDのendで記録が残ること、Harborのペイン外での
無音のno-op、dry-runが何も書かないこと、`--apply`のバックアップとマージ、再実行がno-opであること）。
確認していない範囲: 認証付きの`/plan`呼び出し自体（実機の`ClientPane`経由の取得、`alt_screen`中の
取得、同一ディレクトリの複数セッション）。認証情報を用意しなかったため、ユニットテスト
（`harbor_plan`のパス検証・全文一致・CJK・ペイン分離）だけで検証している。Claude
Codeへのhook導入も未実施のため、実機では`session_unidentified`が返る想定。

## 2026-09-15 19:10 — 生transcript一致を切り替え発話に限定（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `b02f55c9e` + dirty tree（`harbor_mobile.rs` enter/return、音声インテント3件） |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-15 19:10 |
| `wezterm-gui` | `438cceb7108e9c2392339b83ac16fc0caf7dfadccbaacba557b4875428102150` |
| `wezterm` | `20f7198c27dbde3d7f30f9c87f6d8e1897f9152ef47c550546f09b14000105d5` |
| `wezterm-mux-server` | `22028056076f4a9a2ad952183c963f370a0314ec8368bf6426f9b2a6fe6d88de` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-15 19:10 |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-backup-20260915-191038` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。bridgeのみ・mux変更なし |

19:03 で残していた `Err` 分岐（モデル呼び出し失敗時）の `direct` 上書きを絞り込んだ。
`direct_switch_candidate` を追加し、生 transcript 一致を**発話がほぼワークスペース名そのもの**
のときだけ有効にした（一致フィールドを超える文字数が `VOICE_DIRECT_MAX_EXTRA_CHARS` = 12 以内）。
「terminal-harbor に移動」は通り、名前に言及しただけの長い指示は `not-a-switch` で落ちる。
これで OpenRouter が落ちている間も、指示が切り替えに化けない。

テスト: `direct_switch_candidate_accepts_a_name_with_a_short_switch_phrase` /
`direct_switch_candidate_rejects_an_instruction_that_merely_names_a_workspace`
（後者は実際に誤爆した端末送信文字列そのものを使用）。`-p wezterm-gui harbor` **79 passed**。

保持再起動後 GUI PID `31328`、bridge `*:7780` listen、`server_id` は再起動前と同一。

## 2026-09-15 19:03 — `unsupported` を生transcript一致で上書きしない（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `b02f55c9e` + dirty tree（`harbor_mobile.rs` enter/return、音声インテント2件） |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-15 19:02 |
| `wezterm-gui` | `c47903e41da23ff3f4f30d1cbc698c808716036b467cece58a3dec61e2ad991b` |
| `wezterm` | `20f7198c27dbde3d7f30f9c87f6d8e1897f9152ef47c550546f09b14000105d5` |
| `wezterm-mux-server` | `22028056076f4a9a2ad952183c963f370a0314ec8368bf6426f9b2a6fe6d88de` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-15 19:03 |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-backup-20260915-190306` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。bridgeのみ・mux変更なし |

`handle_voice_intent` は分類器が `unsupported` を返しても、生の transcript を
`resolve_voice_workspace` にかけた結果があれば**それで上書きしてワークスペースを切り替えて**いた。
指示文がワークスペース名に言及しているだけで一致するため（`target_score` は部分一致で加点）、
「voice-harness-even-g2 と terminal-harbor を整理してコミットして」のような指示が
切り替えに化け、**ユーザーが確認済みの指示が破棄される**。分類器の明示的な `unsupported` を
最終判断とし、この上書きを廃止した。

回帰テスト `voice_target_also_matches_a_name_merely_mentioned_in_an_instruction` を追加
（生transcript一致が指示文にも当たることを固定し、上書きしてはいけない理由を残す）。

**残存リスク**: モデル呼び出しが失敗する `Err` 分岐には同じ `direct` 上書きが残っている
（「分類器が落ちていても音声でフォルダ名を言えば切り替わる」ための意図的な縮退動作）。
OpenRouter が落ちている間は、名前を含む長い指示が切り替えに化ける可能性がある。

保持再起動後 GUI PID `30861`、bridge `*:7780` listen、`/v1/identity` version `1.9.0`、
`server_id` は再起動前と同一。

## 2026-09-15 18:45 — 音声インテントの `target` 欠落でパースが落ちる問題（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `b02f55c9e` + dirty tree（`harbor_mobile.rs` enter/return、音声インテント `target` 既定値） |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-15 18:44 |
| `wezterm-gui` | `d5c5cb996e4497dcb9a958f4c655c2fe8d6f440483d28af9e1ffa4558e015314` |
| `wezterm` | `20f7198c27dbde3d7f30f9c87f6d8e1897f9152ef47c550546f09b14000105d5` |
| `wezterm-mux-server` | `22028056076f4a9a2ad952183c963f370a0314ec8368bf6426f9b2a6fe6d88de` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-15 18:45 |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-backup-20260915-184507` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。bridgeのみ・mux変更なし |

`ModelVoiceIntent.target` に `#[serde(default)]` を付けた。ワークスペース切り替え以外の
すべての要求でモデルは `{"intent":"unsupported"}` を返し `target` を省くため、非 Option の
`String` ではパース全体が失敗し、`POST /v1/voice/intent` が `unsupported` ではなく
`model_unavailable`（「応答を解析できません」）を返していた。
`deepseek/deepseek-v4-flash-0731` に同一リクエストを 6 回投げて 6/6 で `target` 欠落を確認済み。
システムプロンプトにも「unsupported のときは target を空文字にせよ」を明記した。

保持再起動後 GUI PID `29877`、bridge `*:7780` listen、`/v1/identity` version `1.9.0`、
`server_id` は再起動前と同一（セッション保持を確認）。

## 2026-09-10 16:24 — mobile `/key` enter 対応（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `b02f55c9e` + dirty tree（`harbor_mobile.rs` enter/return） |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-10 16:23 |
| `wezterm-gui` | `2de0678bd15d9aeaa11543b34db63f040449c23d01f3b32e68987a558d6c9421` |
| `wezterm` | `79890eade2abbc35b6c45a66f93313e50c2c984b4f1cd8f6244956d1e4347957` |
| `wezterm-mux-server` | `2378734307a6801b6d5f1ad24bfb074f8a678a528d45f904c8663581c71a4841` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-10 16:24 |
| 旧バンドル退避先 | `/private/tmp/Terminal-Harbor-backup-20260910-162419` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。bridgeのみ・mux変更なし |

`POST /v1/workspaces/{id}/key` で `enter` / `return` を `KeyCode::Enter` として送れるようにした。
保持再起動後 GUI PID `99017`、bridge `*:7780` listen、`/v1/identity` version `1.9.0`。

## 2026-09-07 22:25 — サイドバーワークスペース番号（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `a01a2d643` + dirty tree（sidebar番号 + 既存の mux/client/workspace 差分） |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-07 22:11 |
| `wezterm-gui` | `13791baa921cbac29a67ff6164a86a28b98d18f13747961dc157abd0549a0676` |
| `wezterm` | `4dabeec3801898179de0f72972682c644860b8a97aba51bb5a101c8cde9b2712` |
| `wezterm-mux-server` | `ad1aae3b714d3ee6f07853bea128fe94146621567faa19b5baf43936a9ef85b6` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-07 22:25 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260907-222535.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。mux変更なし |

ローカルワークスペース行の左端に、表示順の1始まり番号を付けた。`⌘1`〜`⌘9`と同じ並び。
リモート行は番号なし。GUI PID `6063`から`49129`へ保持再起動した。

## 2026-09-07 07:55 — Even G2入力待ち要約 API 1.9.0（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `301443d7a` + dirty tree（既存OpenRouter voice/local-pair差分 + G2要約） |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-07 07:54 |
| `wezterm-gui` | `b0b2e3b59e8d2e3a7ed807f621705166ad8e2bab16dede58538d487673fa50fb` |
| `wezterm` | `e59e26ac24965c1f0b8906f13637b06638eb3cf00f2c6555782b85b6a4ab5fb4` |
| `wezterm-mux-server` | `c38f1aff0fe54d0346803c85f37644c5f5a1eba1f89a2b19b8ca5c0e03b633eb` |
| `strip-ansi-escapes` | `5a27815b24032707e261517dd0c5d9e7d347e191364e960ba8b720a61deb8531` |
| 署名 | ad-hoc、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-07 07:55 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260907-075417.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。mux変更なし |

認証済み`POST /v1/workspaces/{id}/g2-view`を追加した。変化中は空白・罫線・点線行を
除いたライブ出力を返し、2秒停止後は設定済みOpenRouterモデルが入力待ちを判定する。
入力待ち時だけ直前の指示以降を日本語で要約し、質問・選択肢は元行を原文コピーする。
失敗時はライブ表示へ戻り、端末本文とモデル入出力はログ・永続化しない。GUI PID
`83475`から`6063`へ保持再起動し、port 7780とAPI `1.9.0`を確認した。

## 2026-09-06 11:52 — OpenRouter voice POST の Content-Length 修正（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | dirty tree（`harbor_mobile.rs` Content-Length / prompt / エラー文言） |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260906-1152.app` |

`http_req` が Content-Length を付けず OpenRouter が 4xx になる問題を修正。失敗時は HTTP 状態などを文言に含める。Handy Harbor HTTP timeout を 20s に延長。

## 2026-09-05 18:16 — 音声 intent を OpenRouter に切替（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | `301443d7a` + 未コミット OpenRouter voice（`harbor_mobile.rs` / `harbor_settings.rs` / `docs/mobile-bridge.md`） |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-05 16:10（wezterm-gui） |
| `wezterm-gui` | `4d6172485bf6c1c7b2e544a93cb2d3be1d8ec0ca3b0625a7fc3f76ae29b7eeda` |
| `wezterm` | `d49d12e175b27cdfb2e1a7b5d79d2eb7f31913363254d698c468c9322b6884ff` |
| `wezterm-mux-server` | `728a037ffb86b7a23285025a0bec17e5228b9fd257b9c97f0577d52749f7d75e` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-05 18:16 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260905-1816.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。mux 変更なし |

`POST /v1/voice/intent` の意図解析をローカル Ollama から OpenRouter（既定 `deepseek/deepseek-v4-flash-0731`）へ切替。キーは `OPENROUTER_API_KEY`（env / launchctl / ~/.zshrc）→ `settings-v1.json`。

## 2026-09-01 19:52 — 音声のディレクトリ名解決強化（GUI）

| 項目 | 値 |
| --- | --- |
| source commit | dirty tree（voice directory resolve + Handy STT labels） |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260901-1952.app` |

発話全文からのディレクトリ basename 一意解決、ハイフン区切り名の正規化を追加。
Handy 側はワークスペース語彙を Whisper initial_prompt / custom words に注入。

## 2026-09-01 19:04 — 同一 Mac ローカルペア API 1.8.0

| 項目 | 値 |
| --- | --- |
| source commit | `301443d7a` + 未コミット voice/local-pair 一式 |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| ビルド日時 | 2026-09-01 19:04 |
| `wezterm-gui` | `e2a50938443bf5b551f5b9697bc98b5f6217d80d4ec06b3bba118e7a34783a0f` |
| 署名 | ad-hoc、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-01 19:04 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260901-1904.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

`POST /v1/pair/local`（loopback のみ）を追加。curl で 200 + `local_pair_token` を確認。identity は `1.8.0`。

## 2026-09-01 17:12 — 音声 intent API 1.7.0（GUI bridge）

| 項目 | 値 |
| --- | --- |
| source commit | `301443d7a` + 未コミット `harbor_mobile.rs` / `harbor_settings.rs` / `docs/mobile-bridge.md` / 本配置記録 |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-09-01 17:12 |
| `wezterm-gui` | `ed2ba46fed74c02e71b3aa1f9b8043bafe697600b72ded8298ee86b9a5dcc4a4` |
| `wezterm` | `d49d12e175b27cdfb2e1a7b5d79d2eb7f31913363254d698c468c9322b6884ff` |
| `wezterm-mux-server` | `728a037ffb86b7a23285025a0bec17e5228b9fd257b9c97f0577d52749f7d75e` |
| `strip-ansi-escapes` | `622f552a89bdc5ee20c0a29063b120d43a1b6de7d9732a95dbada53a104e2b38` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-01 17:12 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260901-1712.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)。mux 変更なし |

`POST /v1/voice/intent`（API 1.7.0）とローカル Ollama `lfm2.5:latest` による
ワークスペース切替を GUI bridge に追加。voice 関連単体テスト 4 件と
`harbor_settings` 4 件に合格。Handy Harbor Control Mode からの接続試験前に配置。

## 2026-08-24 16:25 — macOSの日本語フォールバック修正

| 項目 | 値 |
| --- | --- |
| source commit | `c83b756be`（ブランチ `main`、`config/src/font.rs`・`docs/faq.md`・本配置記録に未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-24 16:22 |
| `wezterm-gui` | `b41a209b0dc5e7c4e2660b94b39f6177f07f75a812630653b3c1d343d9a614ff` |
| `wezterm` | `ce56ef0ded3f3d1a164a90354c256365fefc295f39e8fba02f8a725619642af5` |
| `wezterm-mux-server` | `f319cda3bbf47bfe77dbce811203e694f08f89bdb7953e2970dd6e91782e2d18` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-24 16:25 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260824-162423.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `32193` → `50919`。mux PID `45605` を維持 |

macOSの暗黙フォールバック末尾に`Hiragino Sans`を追加し、CoreTextが日本語を
韓国語向け`.Apple SD Gothic NeoI`へ解決していた問題を修正した。設定クレート10件、
GUI subcommand 2件、再起動CLI 4件、再起動制御5件、Harbor 59件、3クレートcheck、
release build、`git diff --check`、配置前後の署名検証に合格した。インストール済み
`wezterm ls-fonts`で「日本語の句読点。、読」の全字が`Hiragino Sans`に解決され、
欠落glyphがないことを確認した。全体nightly fmt checkは今回未変更の4ファイルにある
既存のimport順だけを報告したため、それらは変更していない。

## 2026-08-24 15:13 — main最新（ランタイムディレクトリ修正＋Cursor/API 1.6.0）の配置

| 項目 | 値 |
| --- | --- |
| source commit | `78b2d61fc`（ブランチ `main`、clean） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-24 14:56 |
| `wezterm-gui` | `58e5265339ea65219a76d196c88a2fbbb93727bddf27906ec860caad33964a1c` |
| `wezterm` | `0102a89265e9ab60a8bcb9f1ca9adc5ca43dae92a612d2d92b1c6d0dc2dfb925` |
| `wezterm-mux-server` | `dc16c0de5946fffb24be021946fc3ded265442c4420a88e1f15c4ff70556d87c` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-24 15:13 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260824-151342.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `45601` → `32193`。mux PID `45605` を維持。mux のプロセス検出は 2026-08-19 配置で既に入っており、今回の差分は GUI 側のランタイムディレクトリ作成修正が中心 |

この Mac の `/Applications` が 2026-08-19 ビルドのままだったため、origin に入っていた初回起動時のランタイムディレクトリ作成修正（PR #1）と、コミット済みの Cursor CLI 検出・モバイル API 1.6.0 を含む `main` 最新を release ビルドして差し替えた。pre-build gate（3 クレート check、harbor_tests 2、re起動 CLI/制御、Harbor 59、mux-server-impl 6、`git diff --check`）、release build、配置前後の署名検証と `wezterm restart --help` に合格した。保持再起動後に GUI PID が変わり、mux PID と既存ペインが存続し、identity は `1.6.0`、bridge は `*:7780` で listen している。

## 2026-08-23 18:48 — 初回起動時のランタイムディレクトリ作成

| 項目 | 値 |
| --- | --- |
| source commit | `7f6e10fcc1`（ブランチ `main`、`harbor_restart.rs`・`maintenance.md`・本配置記録に未コミット変更あり） |
| toolchain | rustc 1.98.0 (88d9e12ae 2026-08-18) / cargo 1.98.0 |
| ビルド日時 | 2026-08-23 18:47 |
| `wezterm-gui` | `40cfe0d8d1f327693387ed959818f8789b7222087df5c7735cfaf3b8509b2a8a` |
| `wezterm` | `77b3a7b50a294eb3edba8a5ac7e081bc7fc6488d734a08d7ea50630caecdd5d8` |
| `wezterm-mux-server` | `bdd796a0ee07d46ab4c3ee148aa3a9aca5b8559de3a3700a4b7d3324cf8ea1fc` |
| `strip-ansi-escapes` | `39dadfef0ee79c883267e9ceb60bd7f3f91dcf5f3d9b2cec180a377bbecba8ad` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-23 18:48 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260823-184737.app` |
| 必要な再起動方式 | GUIのみの変更なので保持再起動 (`wezterm restart`)。今回は起動不能な初回配置の差し替え後に通常起動した |

初回配置では`~/.local/share/wezterm`が存在せず、GUIが制御ソケットのbindに
`No such file or directory`で失敗して終了していた。制御サーバー開始前に親ディレクトリを
作成するよう修正し、初回起動の回帰テストを追加した。再起動制御5件、変更ファイルの
nightly rustfmt、release build、`git diff --check`、配置前後の署名・ハッシュ・CLI helpに
合格した。配置後はGUI PID `27406`、mux PID `27419`が稼働し、制御ソケットはmode `0600`、
bridgeは`*:7780`でlistenし、`wezterm cli list`で初期ペインを確認した。

## 2026-08-23 16:57 — mainのクリーンビルド配置

| 項目 | 値 |
| --- | --- |
| source commit | `7f6e10fcc1`（ブランチ `main`、配置時点でclean） |
| toolchain | rustc 1.98.0 (88d9e12ae 2026-08-18) / cargo 1.98.0 |
| ビルド日時 | 2026-08-23 16:57 |
| `wezterm-gui` | `efdba071a79a30108495923393fda635c702034fdcc80fcfc4892ac338b2caf8` |
| `wezterm` | `77b3a7b50a294eb3edba8a5ac7e081bc7fc6488d734a08d7ea50630caecdd5d8` |
| `wezterm-mux-server` | `bdd796a0ee07d46ab4c3ee148aa3a9aca5b8559de3a3700a4b7d3324cf8ea1fc` |
| `strip-ansi-escapes` | `39dadfef0ee79c883267e9ceb60bd7f3f91dcf5f3d9b2cec180a377bbecba8ad` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-23 16:57 |
| 旧バンドル退避先 | なし（配置前に `/Applications/Terminal Harbor.app` は存在しなかった） |
| 必要な再起動方式 | 初回配置のため再起動不要。起動時から新しいGUIとmuxサーバーを使用する |

対象3クレートのcheck、GUI subcommand 2件、再起動CLI 4件、再起動制御4件、
Harbor 51件、release build、`git diff --check`、配置前後の署名・ハッシュ・CLI helpに
合格した。nightly rustfmtの全体checkは、今回未変更の`harbor_mobile.rs`にある既存の
import順と改行の整形差分だけを報告した。ビルド前にRustが未導入だったためHomebrewの
rustupとstable/nightlyツールチェーンを導入し、容量確保のため再生成可能なdev profileの
成果物を`cargo clean --profile dev`で削除した。

## 2026-08-19 20:32 — 非フォーカス／Cursor CLI のエージェント検出を修正

| 項目 | 値 |
| --- | --- |
| source commit | `7f6e10fc`（ブランチ `main`、GUI・mux・ドキュメントに未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-19 20:32 |
| `wezterm-gui` | `4619dc405ad0e60915a64662585da88960b469580bcbce8c25f9ab88595f3c60` |
| `wezterm` | `437977e46bab5b7ab1bb276fb40e9abb9d89bb789a068f648d26293fb496fe59` |
| `wezterm-mux-server` | `3ece47a7a9c1d634bcd18d5acf8393eac09047fb0886b66d0df7febfdc6af8b5` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-19 20:32 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260819-2032.app` |
| 必要な再起動方式 | セッション再起動 (`wezterm restart --full`)。mux のプロセス検出を変えたため保持再起動では届かない |

選択中ワークスペースで Cursor CLI がサイドバーに出ない件。tty のフォアグラウンド名が取れないとき、シェル配下のプロセス木から `agent` / `cursor-agent` を拾う。GUI はアタッチ時に全ペインへ一度 push を要求し、背面ワークスペースにも `TH_PANE_PROCESS` が届くようにした。モバイル一覧は同じ `agent` を描くので APK は不要。

Harbor 58件、mux-server-impl のプロセス検出テスト、release build、配置前後の署名検証と `wezterm restart --help` に合格した。

## 2026-08-19 20:10 — Cursor CLI をサイドバーの既知エージェントに追加

| 項目 | 値 |
| --- | --- |
| source commit | `7f6e10fcc1`（ブランチ `main`、GUI・ドキュメントに未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-19 20:10 |
| `wezterm-gui` | `c95b0a6e17fe034f58bed89d535134e159b01dbd6a20e340acd68600f81b1c0d` |
| `wezterm` | `b43323a7637b1ab8aca4b52c8d8860e5a382f475a503614f0c61d3b026d03ab3` |
| `wezterm-mux-server` | `68e2b3aece54c48f510185e54ab4075f1ecee554c3639c9bde81adab729cd058` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-19 20:10 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260819-2010.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `666` → `2333`。mux は未変更のため `--full` 不要 |

`KNOWN_AGENTS` に Cursor CLI の `agent` と `cursor-agent` を追加し、表示名を `Cursor` にした。エディタ CLI の `cursor` は対象外。タイトルがプロセス名だけのときはサマリ行を出さない。モバイル一覧は既存の `agent` / `summary` を描くので APK は不要。

Harbor 57件、release build、配置前後の署名検証と `wezterm restart --help` に合格した。保持再起動後に GUI PID が変わり、identity は `1.6.0`、bridge は `*:7780` で listen している。

## 2026-08-19 19:37 — モバイル一覧をサイドバー契約に、画面ミラーに色（API 1.6.0）

| 項目 | 値 |
| --- | --- |
| source commit | `7f6e10fcc1`（ブランチ `main`、GUI・OpenAPI・ドキュメントに未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-19 19:37 |
| `wezterm-gui` | `28fc693e754e6cd7d53c0658f12b9773ac458a2027f06dde2231cab552b08ac2` |
| `wezterm` | `b43323a7637b1ab8aca4b52c8d8860e5a382f475a503614f0c61d3b026d03ab3` |
| `wezterm-mux-server` | `68e2b3aece54c48f510185e54ab4075f1ecee554c3639c9bde81adab729cd058` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-19 19:37 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260819-1937.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `86948` → `666`。mux は未変更のため `--full` 不要 |

ワークスペース JSON にサイドバーと同じ `agent` / `summary` を足し、画面ミラーにペインパレットから解決した `foreground` / `background` / `runs` を載せた（API 1.6.0）。Android 一覧はグリフ＋ディレクトリ、エージェント時だけ詳細行。ターミナルは `Text.rich` で ANSI 色を描く。

Harbor 57件、`flutter analyze` と `flutter test` 46件、release build、配置前後の署名検証と `wezterm restart --help` に合格した。保持再起動後に GUI PID が変わり、identity は `1.6.0`、bridge は `*:7780` で listen している。arm64 デバッグ APK は Tailscale ADB `100.64.30.64:5555` へ `pm install -r`（`versionCode` 4016、`lastUpdateTime` 2026-08-19 19:51:02）。

## 2026-08-19 16:17 — 修飾なし Tab キー（API 1.5.0）

| 項目 | 値 |
| --- | --- |
| source commit | `2903ab5976`（ブランチ `main`、GUI・OpenAPI・ドキュメントに未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-19 16:17 |
| `wezterm-gui` | `5337fa50641b003a78f153120a79a77b59441b0224d02ad1a8cc5d3ef8202043` |
| `wezterm` | `ff4f3d784f1c18794dbc5a5e735a364693f076ea44fcbecd7165083d37710768` |
| `wezterm-mux-server` | `5ce0bb9e57b74f5591f0f35679bac738e4990fc7057ca0d455a72c1ff48eab70` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-19 16:17 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260819-1617.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `76906` → `86948`。mux は未変更のため `--full` 不要 |

モバイル橋の `/key` に修飾なし `tab` を追加した（API 1.5.0）。Mac 同士オーバーレイは物理 Tab を同じ名前で送る。Android は SPC と ⇧⇥ の間に Tab ボタンを置く。

Harbor 50件、`flutter analyze` と `flutter test` 39件、release build、配置前後の署名検証と `wezterm restart --help` に合格した。保持再起動後に GUI PID が変わり、identity は `1.5.0`、bridge は `*:7780` で listen している。arm64 デバッグ APK は Tailscale ADB `100.64.30.64:5555` へ `pm install -r`（`versionCode` 4016、`lastUpdateTime` 2026-08-19 16:45:02）。

## 2026-08-19 09:53 — Space/Shift+Tab と Harbor 同士のワークスペース連携

| 項目 | 値 |
| --- | --- |
| source commit | `2903ab5976`（ブランチ `main`、GUI・OpenAPI・ドキュメントに未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-19 09:51 |
| `wezterm-gui` | `d81dd7c6f1d8ddeeadc0387902a2601b70274280fb9453995ad6f7455d0af401` |
| `wezterm` | `b321a45efe0fbf48de04e8e776aea4e3e69b18c0cb1599938ec8272df3d38fd5` |
| `wezterm-mux-server` | `417c3c21cf33193179ed8988021b478a84d21d7a80ec494297b14639bcd3d11e` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-19 09:53 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260819-0953.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `65503` → `76906`。mux は未変更のため `--full` 不要 |

モバイル橋の `/key` に `space` と `shift-tab` を追加し、Workspace JSON にディレクトリ basename `directory` を足した（API 1.4.0）。デスクトップは同じ HMAC 契約のクライアントになり、クリップボードの pair URI から別 Mac をペアできる。経路は Tailscale HTTPS → Tailscale 直接 →（確認後）LAN。リモート行はローカル `SwitchToWorkspace` せず、画面ミラーオーバーレイと instruction/key 送信で操作する。

対象3クレートのcheck、Harbor 50件（新規ピア経路テスト3件とキー許可リスト拡張を含む）、release build、`git diff --check`、配置前後の署名検証と `wezterm restart --help` に合格した。保持再起動後に GUI PID が変わり、bridge は `*:7780` で listen している。

## 2026-08-10 20:56 — 新規ワークスペースをホームから開始

| 項目 | 値 |
| --- | --- |
| source commit | `1e9e0cae85`（ブランチ `sidebar-agent-activity`、`wezterm-gui/src/termwindow/harbor_sidebar.rs`・`wezterm-gui/src/commands.rs`・`docs/config/lua/keyassignment/CreateWorkspace.md`・本配置記録に未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-10 20:29 |
| `wezterm-gui` | `328cd98c947bbee8615f26a8f0b37b123f62f7c42f8718f651131f0e355af87d` |
| `wezterm` | `962a0278603959b407d77e4b80293429e6fb839820e7f55c1ae210b6a553dd9b` |
| `wezterm-mux-server` | `272f5ab0ea543a91bff014d6f90695e09d27118cb803a35e5cda2702930ff2f8` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-10 20:56 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260810-2031.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `23708` → `60119`、mux PID `23715` を維持 |

⌘Nの`CreateWorkspace`はアクティブペインのCWDではなくユーザーのホームをrootと初期CWDに
使うよう変更した。ホームを解決できない、または存在しない場合は相対パスへフォールバック
せず作成を中止する。新規タブは従来どおりCWD未指定でmuxへ渡し、アクティブペインのCWDを
継承する経路を維持した。コマンド説明とLuaアクション文書も新しい挙動に合わせた。

対象3クレートのcheck、GUI subcommand 2件、再起動CLI 4件、再起動制御4件、Harbor 47件
（新規回帰テスト2件を含む）、release build、`git diff --check`、配置前後の署名・ハッシュ・
CLI helpに合格した。nightly rustfmtの全体checkは今回未変更の`harbor_mobile.rs`にある既存
整形差分だけを報告した。保持再起動後にGUI PIDが変わり、mux PIDとペインID `0` / `1` /
`2`、TTY `/dev/ttys000` / `/dev/ttys001` / `/dev/ttys002`が存続した。⌘Nの自動実機操作は
macOSが`osascript`のキー送信をアクセシビリティ権限で拒否したため未実施。

## 2026-08-09 22:14 — セッションホストの初期ウィンドウ生成を停止

| 項目 | 値 |
| --- | --- |
| source commit | `4705d98f4`（ブランチ `sidebar-agent-activity`、`wezterm-mux-server/src/main.rs`・`docs/restarting.md`・本配置記録に未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 22:13 |
| `wezterm-gui` | `c3865647deaf2f029f8c2b483577c677015f83d5bd101b6c8cd2d59be22dfc03` |
| `wezterm` | `962a0278603959b407d77e4b80293429e6fb839820e7f55c1ae210b6a553dd9b` |
| `wezterm-mux-server` | `272f5ab0ea543a91bff014d6f90695e09d27118cb803a35e5cda2702930ff2f8` |
| `strip-ansi-escapes` | `bc5c0b5ac092522a99c108e705c4f490fa3cb67d2f0cc95e1467be75a3bb83a6` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 22:14 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-2214.app` |
| 必要な再起動方式 | 復元付きセッション再起動 (`wezterm restart --full`) または `--reset-workspaces`。muxサーバー自体の変更のため保持再起動では反映されない |

`Reset All Workspaces` がワークスペースを2件生成していた。リセットは一覧をホーム1件へ
置換してからセッションホストを停止するが、再起動後のセッションホストは起動時に
mux既定ワークスペース `default` へ自前の初期ウィンドウを作っていた。GUIはドメインに
ペインが既にあると自分ではspawnしないため、その `default` ペインを採用し、意図した
`harbor-<id>-<name>` ワークスペースはペインなしのまま残り、サイドバー描画が `default`
を2行目として登録していた。`--harbor-session-host` の場合は初期ウィンドウを作らず、
ワークスペース名と起動ディレクトリを知っているGUIのspawnに委ねるよう変更した。単体の
`wezterm-mux-server` の挙動は従来どおり。初期ウィンドウ生成条件の回帰テストを3件追加し、
`docs/restarting.md` に責任分担を追記した。

対象3クレートのcheck、mux-server harbor 3件、再起動CLI 4件、再起動制御4件、
Harbor 45件、GUI subcommand 2件、release build、`git diff --check`、
`cargo +nightly fmt -p wezterm-mux-server -- --check`、配置前後の署名検証と
`wezterm restart --help` に合格した。配置時点では実行中のGUIとmuxが旧バイナリのため、
`wezterm restart --full` 実行後の受け入れ確認（リセット後にワークスペースが1件だけ、
かつホームディレクトリで開くこと）は未実施。

## 2026-08-09 21:03 — ワークスペースリセットの二重生成防止

| 項目 | 値 |
| --- | --- |
| source commit | `01c72dbb2`（ブランチ `sidebar-agent-activity`、`wezterm-gui/src/harbor_workspace.rs` と本配置記録に未コミット変更あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 20:47 |
| `wezterm-gui` | `13f6989e9e8ff9a37c26c4339b17bd47724e846e25ce738fa2d756df8a51d957` |
| `wezterm` | `b321a45efe0fbf48de04e8e776aea4e3e69b18c0cb1599938ec8272df3d38fd5` |
| `wezterm-mux-server` | `d664283582a0e858fa9f1dfa1341ff4a87c22a587584d597c41a569506a2b737` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、配置前後の `--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 21:03 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-2102.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `10517` → `13886`、mux PID `10523` を維持 |

ワークスペース一覧をホーム1件へ置換してから旧GUIが終了するまでの間にサイドバー描画が
走ると、生存中の旧muxワークスペースを未登録行として再追加していた。リセット準備中は
現在ワークスペースの自動登録を凍結し、再起動準備が失敗して旧一覧を復元するときだけ
解除するよう変更した。リセット中の旧ワークスペース再登録を防ぐ回帰テストを追加した。

対象3クレートのcheck、再起動CLI 4件、再起動制御4件、Harbor 45件、
GUI subcommand 2件、release build、`git diff --check`、配置前後の署名・ハッシュ・
CLI helpに合格した。保持再起動後もmux PID、ペインID `0` / `1`、TTY
`/dev/ttys000` / `/dev/ttys001` が維持された。nightly rustfmtの全体checkは今回
未変更の `harbor_mobile.rs` と `harbor_sidebar.rs` にある既存整形差分だけを報告した。

## 2026-08-09 20:36 — 全ワークスペースのリセット再起動

| 項目 | 値 |
| --- | --- |
| source commit | `7e164b4a26`（ブランチ `sidebar-agent-activity`、配置時点で本変更は未コミット） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 20:31 |
| `wezterm-gui` | `d5e66a9e2d37e6a22a2a87d68ada7656a44b187277fa740f66cd81eecbe7e747` |
| `wezterm` | `b321a45efe0fbf48de04e8e776aea4e3e69b18c0cb1599938ec8272df3d38fd5` |
| `wezterm-mux-server` | `d664283582a0e858fa9f1dfa1341ff4a87c22a587584d597c41a569506a2b737` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 20:36 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-2033.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `3529` → `8464` |

アプリメニューを **Restart GUI (Keep Sessions)**、
**Restart Sessions (Restore Workspaces)**、**Reset All Workspaces** の3操作に整理した。
新しいリセット操作は確認後に全セッションと永続ワークスペース一覧を破棄し、ホームを
ルートとする新規ワークスペース1件だけで再開する。CLIには非対話の
`wezterm restart --reset-workspaces`、Luaには
`RestartApplicationResetWorkspaces`を追加した。

対象3クレートのcheck、再起動CLI 4件、再起動制御4件、Harbor 44件、release build、
配置前後の署名・ハッシュ・CLI help、保持再起動後のGUI PID変更を確認した。
nightly rustfmtの変更ファイルは整形済み。リポジトリ全体のformat checkは今回未変更の
`harbor_mobile.rs`と`harbor_sidebar.rs`に既存差分があるため不合格で、無関係な整形は
本変更へ含めていない。

## 2026-08-09 14:42 — 閉じた既定ワークスペースの再生成防止

| 項目 | 値 |
| --- | --- |
| source commit | `d6d79deb83`（ブランチ `sidebar-agent-activity`、配置時点で本変更は未コミット） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 14:36 |
| `wezterm-gui` | `ff8852747357bd70dc4473da80d433c1a26e7b782c02a13a6c3f9c928a2f0a22` |
| `wezterm` | `b6d3045d222fbae4cc11b231f1983cc1b0467bd81e19c4486d6f22c90157b900` |
| `wezterm-mux-server` | `ae6b01411a84d635d829ed781a04e5ccebdcf35bc1982b02c28080cd8761555c` |
| `strip-ansi-escapes` | `588b153ee1dc6c77cb999b3b6635da5eab4a743fdc27adcf28e1119cfe21e291` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 14:42 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-1437.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`)、GUI PID `80794` → `84866` |

完全再起動で空になったmuxが設定上の既定名を無条件に生成し、削除済みの既定
ワークスペースを次のサイドバー描画が再登録していた。永続レジストリにワークスペースが
残る場合、設定上の既定名はまだ登録されているときだけ選び、削除済みなら最初の存続行を
起動先にするよう変更した。明示的な`--workspace`と初回起動の既存挙動は維持する。
nightly rustfmtの変更ファイル確認、対象3クレートのcheck、Harbor 41件と再起動4件を
含むテスト、releaseビルド、配置後の署名・ハッシュ確認に合格した。

## 2026-08-09 14:04 — 最終タブとワークスペースの即時クローズ

| 項目 | 値 |
| --- | --- |
| source commit | `6f25c0179`（ブランチ `sidebar-agent-activity`、配置時点で本変更は未コミット） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 13:57 |
| `wezterm-gui` | `01fd437f443de2be0f81bdd75079b767da3a1bd3fbbef8663d1e6863286388ea` |
| `wezterm` | `c47f2573a70e4d492cc6ffac730ee45c415f73d1bee0ce6191917af3dba85b89` |
| `wezterm-mux-server` | `b87592db2a1d33577b710c99bb996756d8b208d3b8e801e6bfd9ac2b9fcf0916` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 14:04 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-1400.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

タブのクローズ確認を廃止し、最後のタブでは永続化登録も削除するようにした。
削除中の空muxワークスペースを再登録せず、物理ウィンドウが隣接ワークスペースへ
切り替わる際にサイドバーキャッシュを破棄することで、削除済み行の復活と残存行の
表示欠落を防いだ。変更箇所のnightly rustfmt、対象3クレートのcheck、
Harbor 39件と再起動4件を含むテスト、releaseビルドに合格した。

## 2026-08-09 13:17 — エージェント名の`argv[0]`判定と起動時CWD復元

| 項目 | 値 |
| --- | --- |
| source commit | `b39f50c28`（ブランチ `sidebar-agent-activity`、配置時点で未コミットの修正あり） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 09:50 |
| `wezterm-gui` | `91477a4871da5b02aa3781b3b794a3785c968275f07039d5e6b87eac22c770cf` |
| `wezterm` | `aff51e6e6d560b364f9836aeac49225a9065fcb8321f94550ba83e4e04ac0f74` |
| `wezterm-mux-server` | `fcdc3bc6ad51bf5c044a9a9230ab7ac6ec32272f9e81243f0353cbdd8b3b2acd` |
| `strip-ansi-escapes` | `f8f689d4594623c60a15405963254646e7eb4159974a351691797010c61be5ac` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 13:17 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-1317.app` |
| 必要な再起動方式 | **完全再起動** (`wezterm restart --full`) |

前回配置した2件が実機で動作しなかったため、その原因を修正した。

サイドバーのエージェント判定を実行ファイル名から`argv[0]`へ変更した。Claude Codeは
`~/.local/share/claude/versions/<version>`を実行しており、実行ファイル名も
カーネルの`p_comm`もバージョン文字列になるため、`agent_label()`が一致せず
何も表示されなかった。`LocalProcessInfo::command_name()`と
`Pane::get_foreground_process_command_name`を追加し、mux serverが
`TH_PANE_PROCESS`へ送る値を`argv[0]`優先にした。

完全再起動後にアプリが開くワークスペースは、サイドバーではなく起動経路が
ウィンドウを作るため`resume_cwd()`を通らず、CWDが復元されないままだった。
`startup_cwd()`を追加して起動時の最初のペインへ渡すようにした。

Codexの作業内容が出ないのはHarbor側ではなくCodexの設定で、`[tui] terminal_title`
未設定のためタイトルを送っていないことが原因（`docs/harbor-sidebar.md`に記載）。

## 2026-08-09 08:59 — ワークスペースCWDの完全再起動復元

| 項目 | 値 |
| --- | --- |
| source commit | `b39f50c28`（ブランチ `sidebar-agent-activity`、配置時点では `AGENTS.md` と本ログがdirty） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 08:58 |
| `wezterm-gui` | `d00da5117bbaecdd53a6abd6756f5ff532ce2968f9f16a2adb3456be3b5267b8` |
| `wezterm` | `d43f1c54b33c587e9c009889d91d690ad8fe2a1445ad8a41934ae74ba8edad98` |
| `wezterm-mux-server` | `4f9fc6cdbd0b9a80b0a2cd6536a350aa407c2ceaa8ed782dada29d2ac338f00e` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 08:59 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-0859.app` |
| 必要な再起動方式 | **完全再起動** (`wezterm restart --full`) |

完全再起動前に各ワークスペースのactive paneのCWDを保存し、再起動後にそのCWDで
最初のターミナルを開く変更を配置した。アプリ変更時の完全バンドル配置を必須とする
運用ルールも`AGENTS.md`へ追記した。雛形由来で実行ファイルが参照しない旧ANGLE
ライブラリは完成バンドルから除外した。

## 2026-08-09 08:02 — サイドバーのエージェント表示

| 項目 | 値 |
| --- | --- |
| source commit | `413e1d91d`（ブランチ `sidebar-agent-activity`、配置時点ではdirty tree） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 |
| ビルド日時 | 2026-08-09 08:01 |
| `wezterm-gui` | `f067778d072bf2d95a930a81a8caf72947eabaed010469b7b929ca2a2a76b327` |
| `wezterm-mux-server` | `4f9fc6cdbd0b9a80b0a2cd6536a350aa407c2ceaa8ed782dada29d2ac338f00e` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-08-09 08:02 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260809-0802.app` |
| 必要な再起動方式 | **完全再起動** (`wezterm restart --full`) |

muxサーバーに `TH_PANE_PROCESS` の配信を追加したため、保持再起動では反映されない。
詳細は [`restarting.md`](restarting.md)「Releases that require a full restart」。

SHA-256は署名後のバンドル内バイナリの値。`codesign`が署名を埋め込むため
`target/release`の同名バイナリとは一致しない。

## 2026-08-08 13:44 — サイドバー3行表示（GUIのみ）

| 項目 | 値 |
| --- | --- |
| source commit | `10fc6816b` + 未コミット5ファイル |
| toolchain | rustc 1.97.1 / cargo 1.97.1 |
| `wezterm-gui` | `d0ed5ae184944bed399c68eb9f9fe1340cdcb2f56b3e6956b7eee77788ccde3e` |
| 署名 | ad-hoc、`--verify --deep --strict` 合格 |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260808-1344.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

この配置以前は、GUIバイナリだけをバンドル内で個別上書きした痕跡
(`.harbor-gui-backup/`) があり、4バイナリの版が混在していた。この配置で
同一ソースツリー由来の4バイナリに揃えた。個別上書きは
[`maintenance.md`](maintenance.md) が禁じている。
# 2026-09-20 16:32 — scrollback-aware mobile screen snapshots

| 項目 | 値 |
| --- | --- |
| source commit | `4e3d2e3cf`（配置時点ではscreen取得修正と既存のG2要約・左右キー変更がdirty） |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30) |
| ビルド日時 | 2026-09-20 16:31 JST |
| `wezterm-gui` | `317b9993414fddec89f872df2d7d4cc2a8c686e58b8285bbf5ac9dd07024d684` |
| `wezterm` | `070816d452ed8b75d61912bd03af58b7ad6e76ba3f3bfbe3e6b0a20f04ad5756` |
| `wezterm-mux-server` | `6540685d23b1c0f1de4922a85a70ec7d58578be388f8b41026a3bb018f42ccf5` |
| `strip-ansi-escapes` | `e5ba85a11a22b10e02a4cf49e98e9ae7218ee2647a1e4b592ac61abdcc5a6f0d` |
| 署名 | ad-hoc (`codesign --force --deep --sign -`)、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-09-20 16:32 JST |
| 旧バンドル退避先 | `/private/tmp/Terminal Harbor.previous-20260920-163142.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

`/v1/workspaces/{id}/screen`がGUIの`ClientPane`キャッシュミス時に空行を返さず、muxの
line RPCを待ってから応答するようにした。要求範囲は`scrollback_top`からlive bottomの
間に制限し、古い行が要求範囲外に残る場合は`truncated: true`を返す。muxプロトコルと
mux serverは変更していないため、配置後はセッションを維持するGUI再起動を実施した。
再起動後の実機確認では、全workspaceに`lines=500`を要求し、最大500行の本文とcolor
runsを取得できた。500行より古いscrollbackが残るworkspaceは`truncated: true`、全履歴が
収まるworkspaceは`false`を返した。端末本文とworkspace識別子は検証ログへ出力していない。

## 2026-12-21 19:09 — Harbor MCP remote project work

| 項目 | 値 |
| --- | --- |
| source commit | `fa86b5308` + リモート作業機能の未コミット差分 |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30) |
| ビルド日時 | 2026-12-21 19:08 JST |
| `wezterm-gui` | `f545fcae5b070e2a1afa4271e61781699f8264acde0469caaf8691266bb6bc6a` |
| `wezterm` | `2dd48f66329c5a79ace6514b79ed9e52c40806cf503bc2e384645b1500964c1c` |
| `wezterm-mux-server` | `ddc2ebd5d0e9923962ea9938cd3aedb72d6c34b621aad40aef3e5ec5c1e58d2e` |
| `strip-ansi-escapes` | `588b153ee1dc6c77cb999b3b6635da5eab4a743fdc27adcf28e1119cfe21e291` |
| 署名 | ad-hoc、`--verify --deep --strict` 合格 |
| 配置日時 | 2026-12-21 19:09:55 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-work.r39HIi/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

このMacでGUIの再起動後にmuxのPIDとペイン一覧の維持を確認した。
バンドル内のCLIでMCP初期化、ツール一覧、および既存のデスクトップペアを取得した。
プロジェクト単位の設定と運用手順は [Harbor remote project work](harbor-work.md) を参照。
macstudioにも同じバンドルを21:47 JSTに配置し、旧バンドルは
`/private/tmp/terminal-harbor-work.5Qpoen/Terminal Harbor.app` に退避した。
隔離したGit作業ツリーで一覧、検索、読み取り、版指定の編集、古い版での編集拒否、
許可範囲外の拒否、および承認済みコマンドの出力取得を確認した。

## 2026-12-21 21:56 — Codex App Server WebSocket transport

| 項目 | 値 |
| --- | --- |
| source commit | `fa86b5308` + リモート作業機能の未コミット差分 |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30) |
| ビルド日時 | 2026-12-21 21:55:28 JST |
| `wezterm-gui` | `2028f8cab1c0f92d15ae88f9db0f4aa1dcd50c9192cecfb3a0c34ebfad415165` |
| `wezterm` | `64aa031191604ee1bd0221cb661218999abf020334ba36fe3fed7cf6c7de21eb` |
| `wezterm-mux-server` | `66fee708d8e19052ab12966bc78d6e4e1da756345438e8fd713f70b1b6fa2da1` |
| `strip-ansi-escapes` | `6e1f47442bae136ed7411bbfacfcfa4370da30c397859d6204cee763a2fa24da` |
| 署名 | ad-hoc、両Macで `--verify --deep --strict` 合格 |
| 配置日時 | このMac 21:56:35 JST、macstudio 21:57:06 JST |
| 旧バンドル退避先 | このMac `/private/tmp/terminal-harbor-work.1SwkIy/Terminal Harbor.app`、macstudio `/private/tmp/terminal-harbor-work.Di7Nzy/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

App Serverへの接続をUnixソケット上のWebSocketに変更した。
macstudioではCodexが生成したソケットの実体を設定して委任の応答を確認した。

## 2026-12-21 22:04 — Codex socket alias and cancellation

| 項目 | 値 |
| --- | --- |
| source commit | `fa86b5308` + リモート作業機能の未コミット差分 |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30) |
| ビルド日時 | 2026-12-21 22:03:32 JST |
| `wezterm-gui` | `d04ec5b64de452d74683ec0fb3f422a900a307cb57ba15eaa5784ef1538ff3eb` |
| `wezterm` | `64aa031191604ee1bd0221cb661218999abf020334ba36fe3fed7cf6c7de21eb` |
| `wezterm-mux-server` | `66fee708d8e19052ab12966bc78d6e4e1da756345438e8fd713f70b1b6fa2da1` |
| `strip-ansi-escapes` | `6e1f47442bae136ed7411bbfacfcfa4370da30c397859d6204cee763a2fa24da` |
| 署名 | ad-hoc、両Macで `--verify --deep --strict` 合格 |
| 配置日時 | このMac 22:04:16 JST、macstudio 22:04:59 JST |
| 旧バンドル退避先 | このMac `/private/tmp/terminal-harbor-work.0mAZxQ/Terminal Harbor.app`、macstudio `/private/tmp/terminal-harbor-work.AL5yrm/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

両MacでmuxのPIDと既存ペインの維持を確認した。
macstudioではCodexが生成した通常のソケットパスで委任を2回実行した。
同一スレッドの再利用、同じ要求IDを再送したときの再実行防止、キャンセルを確認した。
検証完了後に検証用のプロジェクト許可を解除し、専用App Serverと検証用ワークスペースを終了した。

## 2026-12-30 Tailscale のデバイス名をリモート見出しに表示

| 項目 | 値 |
| --- | --- |
| source commit | `2e05948cf` + 表示名変更の未コミット差分 |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30) |
| ビルド日時 | 2026-12-30 14:57:01 JST |
| `wezterm-gui` | `01c3dd343cd5370d2e25920f6daf9156d347c22d74d40ee2dba3f9deb735f807` |
| `wezterm` | `26980148ae4859cba669a06e83c4bfd4db9ac2a77634861a948a233881ebf59c` |
| `wezterm-mux-server` | `8064004cbe070c9ffab6ac551ccab5522fbe3e180a6d70dc7798e593d7784156` |
| `strip-ansi-escapes` | `89ee51ec6927719048127e3e0f1d518504f9ae45158973ab2c6df8fc020adb41` |
| 署名 | ad-hoc、配置前後に `codesign --verify --deep --strict` 合格 |
| 配置日時 | このMac 2026-12-30 14:57:10 JST |
| 旧バンドル退避先 | `/private/tmp/terminal-harbor-label.lpd7bT/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

mux PID と既存ペインの維持、同じペアリング ID の表示名が MagicDNS の先頭ラベルに変わったことを
稼働中 GUI の `harbor-work peers` で確認した。

## 2026-12-30 操作中の Mac のホームにワークスペースを作成

| 項目 | 値 |
| --- | --- |
| source commit | `c3f42fbcb` + リモート新規作成の未コミット差分 |
| toolchain | rustc 1.97.1 (8bab26f4f 2026-07-14) / cargo 1.97.1 (c980f4866 2026-06-30) |
| ビルド日時 | 2026-12-30 15:14:54 JST |
| `strip-ansi-escapes` | `89ee51ec6927719048127e3e0f1d518504f9ae45158973ab2c6df8fc020adb41` |
| `wezterm` | `f5f89323ecb63b7d39b6b9689b17c804cfc614d1a2a909d360a544c131ddf60c` |
| `wezterm-gui` | `f50e5839bc04ed9592db34cbbf92308287d4bb3ef524ed8805fe42ed5e21788d` |
| `wezterm-mux-server` | `3d3c5aea95b3caa54d30b62579e5b950c8144c1f99ca6570317bf74c4e5308ec` |
| 署名 | ad-hoc、両 Mac で配置前後に `codesign --verify --deep --strict` 合格 |
| 配置日時 | 2026-12-30 リモート 15:17:14 JST、この Mac 15:17:29 JST |
| 旧バンドル退避先 | 両 Mac とも `/private/tmp/harbor-new.4giWLa/Terminal Harbor.app` |
| 必要な再起動方式 | 保持再起動 (`wezterm restart`) |

両 Mac で mux PID と既存ペインを維持した。GUI の Harbor テスト 166 件が合格。
リモートでホーム以外を選択し、署名付き API でホームを指定して作成した。
新しいワークスペースが選択され、タブが 1 つで、`pwd` がホームに一致することを確認した。
検証用ワークスペースは終了した。画面操作サービスが起動せず、⌘N とボタンの実操作は未検証。

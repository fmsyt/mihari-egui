# AGENTS.md

## このリポジトリの位置づけ

mihari は CPU・メモリ・swap を小さな常駐ウィンドウに表示するシステムモニター。
旧 Tauri 版を **Rust + egui（eframe）で置き換えた**ものが現在の本体で、UI・計測・設定の全部が Rust 側にある。フロントエンド（JS/TS）は存在しない。

旧 Tauri 版は「流用できるものは使ってよい」程度の参照先で、互換は設計制約ではない。設定ファイルも型も、より良い形に変えて構わない。ただし変えると既存の `config.json` が読み込めなくなるので、変えるときはその旨を明確にすること。

- 設定ファイル: 現状は `config.json` を OS のユーザー設定ディレクトリ**直下**に置いている（旧版の `BaseDirectory::Config/config.json` をそのまま流用しているため）。パス解決は `src/config.rs::Config::path()` のみ。アプリ専用のサブディレクトリに移すなら、旧ファイルから引っ越すか、読み替えるかを決めてから変えること。
- `config.rs` のフィールドは `rename_all = "camelCase"` で旧版の JSON と一致している。`#[serde(default)]` があるので新フィールドは必ずデフォルトを伴うこと。構造を変えてもよいが、その場合は変換か移行を用意する。
- `CpuConfig.show_aggregated` と `CpuConfig.exclude_idle` は**読み書きされるだけで UI に反映されていない**（旧版から流用した未実装フィールド）。使うか消すかを選べる。残すなら理由をコメントで示すこと。
- `icons/` の `StoreLogo.png` / `Square*.png` は旧 Tauri 版の名残。トレイアイコンが使うのは `icons/icon.png`、Linux パッケージが使うのは `icons/128x128.png`。

## 動作環境

優先対象は **Windows と Linux（CachyOS の KDE Plasma）**。クロスプラットフォームは嬉しいが必須ではなく、macOS は `#[cfg]` の分岐と CI のビルド対象として残しているだけで動作確認はしていない。新しい機能は「Windows と KDE Plasma で動く」を基準にし、macOS の分岐は壊さない範囲で放置してよい。

- Linux 側は **Wayland セッション上の XWayland** で動いている可能性が高い。CachyOS は 2025-07 以降 KDE Plasma インストールの既定が Wayland（2026-01 ISO は Plasma Login Manager + Wayland）で、Arch も Plasma 6.8 で `plasma-x11-session` がリポジトリから消えて Wayland 専用になった。ただしインストールが 2025-07 より前で X11 を選んでいた場合はそのまま残っていることもあるので、実機で確認する: デスクトップのターミナルで `echo $XDG_SESSION_TYPE`（`wayland` か `x11` が返る）。
- つまり既定（`Backend::X11` / `Auto`）は「X11 セッション」ではなく「XWayland」を選んでいる。`_NET_WM_STATE_SKIP_TASKBAR` や `X11WindowType::Utility` は XWayland 窓に対して KWin がヒントを尊重するので機能する。透過も XWayland では問題にならない。
- トレイは `tray-icon` の **`ksni` feature**（`default-features = false`）。pure-Rust の StatusNotifierItem 実装で、KDE のシステムトレイに対応し、表示サーバの種別によらず D-Bus で動く。Windows と macOS のトレイは feature と無関係（target 別の `windows-sys` / `objc2`）。`libappindicator` に切り替えると GTK 依存が増える。
- Wayland ネイティブは `config.json` の `window.backend: "wayland"`（`auto` のときは `WINIT_UNIX_BACKEND=wayland` でも可）で選択できるが、まだ実機未検証。選択経路は `main.rs` で `EventLoopBuilderExtWayland::with_wayland()` を呼ぶだけ。winit 0.30.13 は Wayland でも `drag_window` / `drag_resize_window` を `xdg_toplevel.resize` / `move` で実装済み（`platform_impl/linux/wayland/window/state.rs`）で、egui の `StartDrag` / `BeginResize` はそのまま通る（`app.rs` のドラッグ検出は非 Windows 自前経路だがコマンドの送り先は共通）。残る問題はタスクバー扱い（Wayland に skip-taskbar の概念がなく、`set_x11_skip_taskbar()` は非 X11 ハンドルで no-op）と、枠なし・透過がクライアント側装飾になること。動作確認は CachyOS 実機で行うこと。
- Linux のランタイム依存は `PKGBUILD` に列挙されている（`libx11` / `libxcb` / `libxkbcommon` / `wayland` / `noto-fonts-cjk` など）。CI はビルド用の dev パッケージのみ入れる（`libx11-dev` / `libxkbcommon-dev` / `libwayland-dev`）。新しい依存を増やしたら `PKGBUILD` の `depends` も更新すること。

## コマンド

```sh
cargo run              # 開発起動
cargo fmt              # フォーマット（通っている）
cargo clippy --all-targets -- -D warnings
cargo build --release
```

- テストは無い（`#[test]` は 0 件）。検証は `cargo run` での手動確認になる。確認するのは最低限これ:
  1. ウィンドウが透明・枠なしで出る（右クリックメニューが開く）
  2. 本体をドラッグして動き、縁 6px を掴んでリサイズできる
  3. タスクバーにアイコンが出ない
  4. トレイアイコンが出、左クリックでウィンドウが戻る
  5. × を押すとトレイに格納され、トレイ／右クリックメニューの「終了」でプロセスが消える
  6. テーマ・最前面表示・ウィンドウ枠の切り替えが `config.json` に保存され、再起動後も残る
- `cargo clippy -D warnings` は**現状失敗する**（計 6 件: `main.rs` の `unused_mut` ×2、`config.rs` の `derivable_impls` ×2 と `redundant_pattern_matching` ×2）。全て機械的な修正なので、掃除するなら機能変更と**別コミット**に分けること。
- Linux ではビルド前に `libx11-dev libxkbcommon-dev libwayland-dev` が必要（`.github/workflows/publish.yaml` と同じ）。

## ソース構成

- `src/main.rs` — ビューポート構築（透明・タスクバー非表示・最前面）と winit の X11 強制。
- `src/app.rs` — egui の描画、トレイ、履歴、ウィンドウ操作（ドラッグ／リサイズ／テーマ）。大部分はここ。
- `src/config.rs` — 設定の型・デフォルト・読み書きとパス解決。
- `src/resource.rs` — `systemstat`（CPU）と `sysinfo`（メモリ／swap）の計測。

## 壊しやすい箇所（変更前に読む）

プラットフォーム依存の挙動が `#[cfg]` で分岐しており、Windows か KDE の片方で直すともう片方が壊れる。変更後の確認は少なくとも **Windows と KDE Plasma の両方**で行うこと（macOS は壊さない範囲でよい）。

- **ウィンドウドラッグ**: Windows は `Sense::click_and_drag()` + `StartDrag`、それ以外は `Sense::click()` で自前検出（X11 は drag イベントが不安定なため）。非枠ウィンドウでは `resize_direction()` が縁 6px をリサイズ、それ以外をドラッグに割り当てている。
- **リサイズ**: 非枠ウィンドウでは `BeginResize` を使うため `vsync: false` が必須（X11 で vsync 待ちによる黒領域が出る）。
- **タスクバー非表示**: `with_taskbar(false)` は Windows 専用。Linux は `X11WindowType::Utility` + `_NET_WM_STATE_SKIP_TASKBAR`（`set_x11_skip_taskbar()`、x11rb で窓ハンドルを直接操作）で対応する。XWayland 窓なら KWin がヒントを尊重して効くが、Wayland ネイティブ窓には equivalent がない。
- **バックエンド選択**: `main.rs` が `config.window.backend` で `with_x11()` / `with_wayland()` を選ぶ。既定は X11（Wayland セッションでは XWayland）で、X11 ドラッグの安定とタスクバー非表示のため。`auto` では `WINIT_UNIX_BACKEND=wayland` が上書きとして効く。winit 自体の既定（Wayland 優先）は上書きしているので、戻すときはタスクバー扱いが変わることを前提にすること。
- **閉じる＝トレイ格納**: `close_requested` を `CancelClose` + `Visible(false)` で握りつぶしている。終了は `quitting` フラグを立ててから `Close`（トレイメニュー／右クリックメニュー）。握りつぶし条件を変更すると終了できない、または閉じられなくなる。
- **日本語フォント**: `install_japanese_font()` が OS のシステムフォントを読み込んで `FontDefinitions` に追加する。同梱はしない。見つからない場合は eprintln して egui 既定フォントにフォールバック（日本語メニューが化ける）。候補パスの追加／削除はプラットフォーム別の `CANDIDATES` に対して行う。
- **計測スレッド**: 別スレッドが `sync_channel(1)` で `Sample` を送り、`update()` が `try_recv` で吸収する。深さ 1 は「最新の 1 本だけ残して古いサンプルを捨てる」ためのものなので、深さを増やすと遅延サンプルが溜まってチャートが時刻からずれる。main スレッドで計測するとブロックする（`measure_cpu_state()` は `interval` 分 `sleep` する）。停止は `Drop for MihariApp` の `running` フラグに依存している。
- **履歴**: `HISTORY_LENGTH = 60`、`History::push` は CPUコア数分のラインを保持する。コア数は起動時 `available_parallelism()` で `History::new(cpu_count)` により決まる。

## 規約

- コメント・コミットメッセージ・README・UI ラベルは日本語。コミットは `feat:` / `fix:` 接頭辞（例: `fix: always on top が起動時に反映されていない問題を修正`）。
- `cargo fmt` 済みであることを前提にする（`rustfmt.toml` は無い＝既定設定）。
- egui の描画は immediate mode。状態を保持するものは `MihariApp` のフィールドに置き、`update()` 内で `ctx.request_repaint_after(Duration::from_millis(100))` によって再描画を駆動している。 repaint 間隔を変えると体感の更新速度が変わる。
- ラベルやラベル表示の有無は設定（`monitor.resource.*.label` / `.show`）から来る。ハードコードしない。

## リリース

- 公開ビルドは **`release` ブランチへの push** で `.github/workflows/publish.yaml` が走る（linux x86_64 / windows x86_64 / macos aarch64+x86_64 の artifact を upload するのみ。GitHub Release は作らない）。macos の 2 ターゲットもビルドされるが、動作確認はしていない。
- バージョンは `Cargo.toml` の `version` と `PKGBUILD` の `pkgver` を**両方**上げる（現在は 1.0.7）。片方だけ上げると Arch パッケージのバージョンが本体とずれる。
- macOS のクロスビルドは `--target` を付けた `target/<triple>/release/` に出力される。

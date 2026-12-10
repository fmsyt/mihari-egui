# mihari

CPU、メモリ、swap の使用率を小さな常駐ウィンドウに表示する、Rust + egui 製のシステムモニターです。

## 開発

```sh
cargo run
```

右クリックメニューからテーマ、最前面表示、ウィンドウ枠を変更できます。設定は従来の Tauri 版と同じ `config.json`（OS のユーザー設定ディレクトリ直下）を使用します。

Linux ではウィンドウドラッグを安定させるため、既定で X11/XWayland バックエンドを使用します。Wayland を明示的に使用する場合は `WINIT_UNIX_BACKEND=wayland cargo run` で起動できます。

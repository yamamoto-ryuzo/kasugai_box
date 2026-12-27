# kasugai_box

**Rust × axum** で実装された **KASUGAI 用 API サイドカー** です。  
Box フォルダ内の画像を一覧し、Box サーバー側の埋め込みメタデータから緯度・経度・撮影日を取得して、CSV・GeoJSON 出力を行います。

## ドキュメント

詳細なドキュメント、セットアップ手順、API 仕様は **GitHub Pages** を参照してください。

**[→ kasugai_box ドキュメントを開く](https://yamamoto-ryuzo.github.io/kasugai_box/)**

- [index.md](./index.md) — GitHub Pages のトップページ（詳細ドキュメント）
- [INSTALLER_SPEC.md](./INSTALLER_SPEC.md) — Windows インストーラー・ショートカット仕様
- [CHANGELOG.md](./CHANGELOG.md) — リリース履歴
- [openapi.yaml](./openapi.yaml) — REST API / MCP 仕様

## 外部 AI 制御

`POST /mcp`（既定 `http://127.0.0.1:8410/mcp`）で MCP / JSON-RPC 2.0 を提供します。Box 写真処理や Box API チャットに加え、ジョブ状態/キャンセル、サーバー状態/停止/再起動、将来の REST 追加に追従する loopback 限定 `box_rest_request` を外部 AI から呼び出せます。ツール名は `box_<操作>` 規約で、旧名（接頭辞なし）での呼び出しも受理します。

実プロセス疎通テストは `python scripts/test_mcp.py` で実行できます。

## ライセンス

- `kasugai_box` 本体: [MIT License](./LICENSE)
- サードパーティーライブラリのライセンス: [THIRD-PARTY-LICENSES.md](./THIRD-PARTY-LICENSES.md)

## 免責事項

本システムは個人のPCで作成・テストされたものです。  
ご利用によるいかなる損害も責任を負いません。

<p align="center">
  <a href="https://giphy.com/explore/free-gif" target="_blank">
    <img src="https://github.com/yamamoto-ryuzo/QGIS_portable_3x/raw/master/imgs/giphy.gif" width="500" title="avvio QGIS">
  </a>
</p>

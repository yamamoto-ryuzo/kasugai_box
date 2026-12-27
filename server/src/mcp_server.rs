//! kasugai_box 自身の MCP サーバー（POST /mcp、Streamable HTTP / JSON-RPC 2.0）。
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::box_api::{
    box_api_get, create_shared_link, ensure_access_token, run_box_api_chat, search_box,
};
use crate::config::load_config;
use crate::AppState;

const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

fn rpc_result(id: Value, result: Value) -> Json<Value> {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn rpc_error(id: Value, code: i64, message: &str) -> Json<Value> {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    }))
}

fn tool_text(id: Value, text: String, is_error: bool) -> Json<Value> {
    rpc_result(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": is_error
        }),
    )
}

fn tools_definition() -> Value {
    json!([
        {
            "name": "box_whoami",
            "description": "Box にログイン中のユーザー情報を取得します。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "box_search",
            "description": "Box 標準検索（ファイル名・メタデータ・文書内テキスト）を実行し、パスとリンクの一覧を返します。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "検索語" },
                    "limit": { "type": "integer", "description": "取得件数（1〜200、既定 100）" },
                    "offset": { "type": "integer", "description": "取得開始位置（既定 0）" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "box_list_folder",
            "description": "Box フォルダ内のアイテムを一覧します。folder_id 省略時はルート（0）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folder_id": { "type": "string", "description": "Box フォルダ ID（既定 0）" }
                }
            }
        },
        {
            "name": "box_create_shared_link",
            "description": "Box のファイルまたはフォルダの共有リンクを作成します。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item_type": { "type": "string", "enum": ["file", "folder"] },
                    "id": { "type": "string", "description": "ファイルまたはフォルダの ID" }
                },
                "required": ["item_type", "id"]
            }
        },
        {
            "name": "box_photos_process",
            "description": "Box フォルダ内の画像のサーバー側埋め込みメタデータから緯度経度・撮影日を取得し CSV/GeoJSON を出力するジョブを開始します。job_status で進捗を確認してください。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folder_url": { "type": "string", "description": "Box フォルダ URL または ID" },
                    "output_dir": { "type": "string", "description": "出力フォルダ（既定 c:/kasugai/box/photo）" }
                },
                "required": ["folder_url"]
            }
        },
        {
            "name": "box_job_status",
            "description": "photos_process などの長時間ジョブの進捗・結果を取得します。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" }
                },
                "required": ["job_id"]
            }
        },
        {
            "name": "box_job_cancel",
            "description": "実行中の長時間ジョブをキャンセルします。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" }
                },
                "required": ["job_id"]
            }
        },
        {
            "name": "box_server_info",
            "description": "kasugai_box のバージョン、API/MCP エンドポイント、認証・設定・ジョブ API の場所を取得します。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "box_server_status",
            "description": "kasugai_box API サーバーの稼働状態・バージョン・ポートを取得します。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "box_server_stop",
            "description": "kasugai_box API サーバーを graceful shutdown します。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "box_server_restart",
            "description": "kasugai_box API サーバーを再起動します。レスポンス後に現在のプロセスは終了し、新しいプロセスが起動します。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "box_rest_request",
            "description": "kasugai_box の公開 REST API を実行します。path は同一サーバー内の / 始まりのパスのみ指定できます。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "method": { "type": "string", "enum": ["GET", "POST"], "description": "HTTP メソッド（既定 GET）" },
                    "path": { "type": "string", "description": "/api/v1/server/status や /api/v1/config など、同一サーバー内のパス" },
                    "body": { "description": "POST JSON ボディ" },
                    "query": { "type": "object", "description": "URL クエリ" }
                },
                "required": ["path"]
            }
        }
    ])
}

fn validate_local_path(path: &str) -> Result<(), String> {
    if !path.starts_with('/') || path.starts_with("//") || path.contains("://") {
        return Err("path は同一サーバー内の / 始まりのパスを指定してください".into());
    }
    Ok(())
}

async fn rest_request(state: &Arc<AppState>, args: &Value) -> Result<String, String> {
    let method = args
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    if method != "GET" && method != "POST" {
        return Err("method には GET または POST を指定してください".into());
    }
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or("path は必須です")?;
    validate_local_path(path)?;

    let url = format!("http://127.0.0.1:{}{}", state.port, path);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client.request(
        if method == "POST" {
            reqwest::Method::POST
        } else {
            reqwest::Method::GET
        },
        url,
    );
    if let Some(query) = args.get("query").and_then(Value::as_object) {
        let pairs: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| {
                let value = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                (k.clone(), value)
            })
            .collect();
        request = request.query(&pairs);
    }
    if let Some(body) = args.get("body") {
        if method != "POST" {
            return Err("body を指定するときは method=POST にしてください".into());
        }
        request = request.json(body);
    } else if method == "POST" {
        request = request.json(&json!({}));
    }

    let response = request.send().await.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let text = response.text().await.map_err(|e| e.to_string())?;
    let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
    serde_json::to_string_pretty(&json!({ "status": status, "body": body }))
        .map_err(|e| e.to_string())
}

/// `box_<操作>` 規約の公開名を内部（旧）名へ写像する。
/// tools/list では `box_` 接頭の正規名だけを公開し、旧名での呼び出しも受理する
/// （破壊的変更を避ける段階的移行）
fn resolve_tool_alias(name: &str) -> &str {
    match name {
        "box_photos_process" => "photos_process",
        "box_job_status" => "job_status",
        "box_job_cancel" => "job_cancel",
        "box_server_info" => "server_info",
        "box_server_status" => "server_status",
        "box_server_stop" => "server_stop",
        "box_server_restart" => "server_restart",
        "box_rest_request" => "rest_request",
        // 旧名および従来から box_ 接頭のツール名はそのまま通す
        other => other,
    }
}

async fn call_tool(state: &Arc<AppState>, name: &str, args: &Value) -> Result<String, String> {
    match resolve_tool_alias(name) {
        "box_whoami" => {
            let mut config = load_config();
            let token = ensure_access_token(&mut config).await.map_err(|e| e.to_string())?;
            box_api_get(&token, "https://api.box.com/2.0/users/me")
                .await
                .map_err(|e| e.to_string())
        }
        "box_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .ok_or("query は必須です")?;
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100).clamp(1, 200) as usize;
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let mut config = load_config();
            let token = ensure_access_token(&mut config).await.map_err(|e| e.to_string())?;
            let result = search_box(&token, query, offset, limit)
                .await
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "{}\n\n{}-{}/{} 件",
                result.reply,
                result.offset + 1,
                result.display_end,
                result.total_count
            ))
        }
        "box_list_folder" => {
            let folder_id = args.get("folder_id").and_then(Value::as_str).unwrap_or("0");
            run_box_api_chat(format!("folder {}", folder_id), None)
                .await
                .map(|r| r.reply)
                .map_err(|e| e.to_string())
        }
        "box_create_shared_link" => {
            let item_type = args
                .get("item_type")
                .and_then(Value::as_str)
                .ok_or("item_type は必須です")?;
            let id = args.get("id").and_then(Value::as_str).ok_or("id は必須です")?;
            if item_type != "file" && item_type != "folder" {
                return Err("item_type には file または folder を指定してください".into());
            }
            let mut config = load_config();
            let token = ensure_access_token(&mut config).await.map_err(|e| e.to_string())?;
            create_shared_link(&token, item_type, id)
                .await
                .map_err(|e| e.to_string())
        }
        "photos_process" => {
            let folder_url = args
                .get("folder_url")
                .and_then(Value::as_str)
                .ok_or("folder_url は必須です")?
                .to_string();
            let output_dir = args
                .get("output_dir")
                .and_then(Value::as_str)
                .unwrap_or("c:/kasugai/box/photo")
                .to_string();
            let job_id = crate::start_photos_job(state.clone(), vec![folder_url], output_dir)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "jobId": job_id, "status": "queued" }).to_string())
        }
        "job_status" => {
            let job_id = args.get("job_id").and_then(Value::as_str).ok_or("job_id は必須です")?;
            let job = state.jobs.get(job_id).ok_or("ジョブが見つかりません")?;
            serde_json::to_string_pretty(&job).map_err(|e| e.to_string())
        }
        "job_cancel" => {
            let job_id = args.get("job_id").and_then(Value::as_str).ok_or("job_id は必須です")?;
            rest_request(state, &json!({
                "method": "POST",
                "path": format!("/api/v1/jobs/{}/cancel", job_id)
            })).await
        }
        "server_info" => serde_json::to_string_pretty(&json!({
            "name": "kasugai_box",
            "version": env!("CARGO_PKG_VERSION"),
            "apiBase": format!("http://127.0.0.1:{}/api/v1", state.port),
            "mcp": format!("http://127.0.0.1:{}/mcp", state.port),
            "ui": format!("http://127.0.0.1:{}/ui", state.port),
            "notes": [
                "box_rest_request を使うと認証・設定・更新・ジョブなど公開 REST API を個別ツール化なしに実行できる",
                "Box 認証が必要な API は先に REST の auth 系エンドポイントでログインまたは developer token を設定する",
                "ツール名は box_<操作> 規約。旧名（接頭辞なし）も引き続き呼び出せます"
            ]
        }))
        .map_err(|e| e.to_string()),
        "server_status" => {
            rest_request(state, &json!({ "method": "GET", "path": "/api/v1/server/status" })).await
        }
        "server_restart" => {
            rest_request(state, &json!({ "method": "POST", "path": "/api/v1/server/restart" })).await
        }
        "server_stop" => {
            state.shutdown.notify_one();
            Ok(json!({ "message": "kasugai_box を停止します" }).to_string())
        }
        "rest_request" => rest_request(state, args).await,
        _ => Err(format!("未知のツールです: {}", name)),
    }
}

pub async fn handle(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> Response {
    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
    let id = body.get("id").cloned();

    // 通知（id なし）は 202 Accepted で受理する
    let Some(id) = id else {
        return StatusCode::ACCEPTED.into_response();
    };

    match method {
        "initialize" => rpc_result(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "kasugai_box",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )
        .into_response(),
        "ping" => rpc_result(id, json!({})).into_response(),
        "tools/list" => rpc_result(id, json!({ "tools": tools_definition() })).into_response(),
        "tools/call" => {
            let params = body.get("params").cloned().unwrap_or(json!({}));
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let default_args = json!({});
            let args = params.get("arguments").unwrap_or(&default_args);
            match call_tool(&state, name, args).await {
                Ok(text) => tool_text(id, text, false).into_response(),
                Err(err) => tool_text(id, err, true).into_response(),
            }
        }
        _ => rpc_error(id, -32601, &format!("Method not found: {}", method)).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_include_rest_bridge_and_server_operations() {
        let tools = tools_definition();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str))
            .collect();
        for expected in [
            "box_whoami",
            "box_search",
            "box_photos_process",
            "box_job_status",
            "box_job_cancel",
            "box_server_info",
            "box_server_status",
            "box_server_restart",
            "box_server_stop",
            "box_rest_request",
        ] {
            assert!(names.contains(&expected), "missing tool: {}", expected);
        }
        // 全ツールが app_<操作> 規約（snake_case + box_ 接頭）に従う
        for n in &names {
            assert!(n.starts_with("box_"), "non-conforming tool name: {}", n);
        }
    }

    #[test]
    fn tool_aliases_resolve_legacy_and_canonical_names() {
        assert_eq!(resolve_tool_alias("box_job_status"), "job_status");
        assert_eq!(resolve_tool_alias("box_rest_request"), "rest_request");
        // 旧名はそのまま通る
        assert_eq!(resolve_tool_alias("job_status"), "job_status");
        // 従来から box_ 接頭のツール名もそのまま
        assert_eq!(resolve_tool_alias("box_whoami"), "box_whoami");
        // 未知名は変換しない（呼び出し側で「未知のツール」になる）
        assert_eq!(resolve_tool_alias("box_nope"), "box_nope");
    }

    #[test]
    fn local_path_validation_rejects_external_urls() {
        assert!(validate_local_path("/api/v1/server/status").is_ok());
        assert!(validate_local_path("https://example.com/api").is_err());
        assert!(validate_local_path("//example.com/api").is_err());
    }
}

//! 本地 Streamable HTTP MCP 服务（仅绑定 127.0.0.1，零 tokio 依赖）。
//!
//! 默认监听 `127.0.0.1:17325`（可通过环境变量 `WIND_MCP_PORT` 覆盖，设为 `0` 时禁用）。
//! 暴露输入法状态查询、模式切换、配置读写、自启动管理、按键模拟测试与安全退出工具。
//! 可选访问令牌：设置 `WIND_MCP_TOKEN` 或 `localdata/mcp_token` 后，`POST /mcp` 需要
//! `Authorization: Bearer <token>`；`GET /health` 保持开放。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use serde_json::{Value, json};
use tracing::{info, warn};
use wind_bridge::handler::{KeyAction, KeyEventData, MessageHandler};
use wind_coordinator::Coordinator;
use wind_webdata::WebDataRpc;

use crate::autostart;

const DEFAULT_MCP_PORT: u16 = 17325;
const PROTOCOL_VERSION: &str = "2024-11-05";
const TOKEN_FILE_NAME: &str = "mcp_token";

pub struct McpContext {
    pub coord: Arc<Coordinator>,
    pub pipe_suffix: String,
    pub shutdown_tx: mpsc::Sender<()>,
}

/// 启动后台 MCP HTTP 监听线程。返回实际绑定地址（若禁用或绑定失败返回 `None`）。
pub fn start(ctx: Arc<McpContext>) -> Option<String> {
    let port = match std::env::var("WIND_MCP_PORT") {
        Ok(raw) => match raw.trim().parse::<u16>() {
            Ok(0) => {
                info!("WIND_MCP_PORT=0，已禁用本地 MCP 服务");
                return None;
            }
            Ok(p) => p,
            Err(_) => {
                warn!("WIND_MCP_PORT={raw:?} 无效，回退默认端口 {DEFAULT_MCP_PORT}");
                DEFAULT_MCP_PORT
            }
        },
        Err(_) => DEFAULT_MCP_PORT,
    };

    let bind_addr = format!("127.0.0.1:{port}");
    let listener = match TcpListener::bind(&bind_addr) {
        Ok(l) => l,
        Err(e) => {
            warn!("本地 MCP 服务绑定 {bind_addr} 失败: {e}");
            return None;
        }
    };
    let actual = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or(bind_addr);
    info!("本地 MCP Streamable HTTP 服务已监听 http://{actual}/mcp");
    let token = load_token();
    if token.is_some() {
        info!("本地 MCP 访问令牌校验已启用");
    }

    let _ = std::thread::Builder::new()
        .name("mcp-http".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(s) => {
                        let ctx = ctx.clone();
                        let token = token.clone();
                        let _ = std::thread::Builder::new()
                            .name("mcp-conn".into())
                            .spawn(move || handle_connection(s, &ctx, token.as_deref()));
                    }
                    Err(e) => {
                        warn!("MCP accept 失败: {e}");
                    }
                }
            }
        });

    Some(actual)
}

fn load_token() -> Option<String> {
    if let Ok(t) = std::env::var("WIND_MCP_TOKEN") {
        let t = t.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let path = wind_config::Config::local_dir()?.join(TOKEN_FILE_NAME);
    let t = std::fs::read_to_string(path).ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn bearer_matches(header: Option<&str>, expected: &str) -> bool {
    let Some(header) = header else { return false };
    let Some((scheme, value)) = header.split_once(' ') else {
        return false;
    };
    scheme.eq_ignore_ascii_case("Bearer")
        && constant_time_eq(value.trim().as_bytes(), expected.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn handle_connection(mut stream: TcpStream, ctx: &McpContext, token: Option<&str>) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(10)));

    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        write_http(
            &mut stream,
            400,
            "Bad Request",
            &json!({"error": "无效请求行"}),
        );
        return;
    }
    let method = parts[0];
    let path = parts[1];

    let mut content_length: usize = 0;
    let mut authorization: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("authorization") {
                authorization = Some(v.trim().to_string());
            }
        }
    }

    if method == "GET" && path == "/health" {
        write_http(
            &mut stream,
            200,
            "OK",
            &json!({
                "ok": true,
                "name": "TypeInput",
                "version": env!("WIND_APP_VERSION"),
            }),
        );
        return;
    }

    if method != "POST" || (path != "/mcp" && path != "/") {
        write_http(
            &mut stream,
            404,
            "Not Found",
            &json!({"error": "仅支持 POST /mcp 或 GET /health"}),
        );
        return;
    }

    if let Some(token) = token
        && !bearer_matches(authorization.as_deref(), token)
    {
        warn!("拒绝未授权的 MCP 请求");
        write_http(
            &mut stream,
            401,
            "Unauthorized",
            &json!({"error": "未授权：请在 Authorization 头提供 Bearer 令牌"}),
        );
        return;
    }

    if content_length > 2 * 1024 * 1024 {
        write_http(
            &mut stream,
            413,
            "Payload Too Large",
            &json!({"error": "请求体超过 2 MiB 限制"}),
        );
        return;
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        write_http(
            &mut stream,
            400,
            "Bad Request",
            &json!({"error": "读取请求体失败"}),
        );
        return;
    }

    let req: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            write_http(
                &mut stream,
                200,
                "OK",
                &json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("JSON 解析失败: {e}") }
                }),
            );
            return;
        }
    };

    let id = req.get("id").cloned();
    let rpc_method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    // 通知类消息（无 id）直接返回 202 Accepted
    if id.is_none() && rpc_method.starts_with("notifications/") {
        write_http_empty(&mut stream, 202, "Accepted");
        return;
    }

    let resp = dispatch_mcp(id.unwrap_or(Value::Null), rpc_method, &params, ctx);
    write_http(&mut stream, 200, "OK", &resp);
}

fn dispatch_mcp(id: Value, method: &str, params: &Value, ctx: &McpContext) -> Value {
    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "wind-input-ime",
                    "title": "TypeInput 本地服务",
                    "version": env!("WIND_APP_VERSION")
                }
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": tool_definitions()
            }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = call_tool(name, &args, ctx);
            if is_audited_tool(name) {
                match &result {
                    Ok(_) => info!(tool = name, ok = true, "MCP 工具调用"),
                    Err(_) => warn!(tool = name, ok = false, "MCP 工具调用失败"),
                }
            }
            match result {
                Ok(data) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&data).unwrap_or_default()
                        }],
                        "structuredContent": data,
                        "isError": false
                    }
                }),
                Err(msg) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": msg
                        }],
                        "isError": true
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("未知 MCP 方法: {method}")
            }
        }),
    }
}

/// 不可撤销或会影响用户数据/服务生命周期的工具，要求显式确认。
fn requires_confirm(name: &str) -> bool {
    matches!(
        name,
        "ime_dict_delete_word" | "ime_dict_clear_user_words" | "ime_shutdown"
    )
}

/// 写操作记录审计日志；只记录工具名与成败，不记录参数或用户输入。
fn is_audited_tool(name: &str) -> bool {
    matches!(
        name,
        "ime_set_mode"
            | "ime_set_config"
            | "ime_set_autostart"
            | "ime_rerank_config"
            | "ime_dict_delete_word"
            | "ime_dict_clear_user_words"
            | "ime_dict_set_enabled"
            | "ime_shutdown"
    )
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "ime_get_status",
            "description": "查询 TypeInput 当前运行状态，包括版本号、活跃方案、双拼布局、中英/全半角/标点/简繁开关、自启动状态、TSF 管道名及进程内存占用。",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "ime_set_mode",
            "description": "切换输入法运行模式（中英、全半角、简繁、工具栏）或切换活跃方案/双拼布局。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chinese_mode": { "type": "boolean", "description": "是否启用中文模式（true=中文，false=英文）" },
                    "full_width": { "type": "boolean", "description": "是否启用全角模式" },
                    "s2t": { "type": "boolean", "description": "是否启用简入繁出" },
                    "t2s": { "type": "boolean", "description": "是否启用繁入简出" },
                    "toolbar": { "type": "boolean", "description": "是否显示状态工具栏" },
                    "schema": { "type": "string", "description": "切换活跃方案 ID（如 shuangpin、pinyin）" },
                    "shuangpin_layout": { "type": "string", "description": "切换双拼方案（如 xiaohe、ziranma、ms、sogou）" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ime_get_config",
            "description": "读取输入法配置（支持按点分键名查询，如 schema.active、ui.theme.name、schema.dict_cache_policy；不传 key 返回核心配置摘要）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "可选点分配置键名" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ime_set_config",
            "description": "修改输入法配置项并持久化写入用户 config.toml，随后自动热重载生效。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "点分配置键名（如 schema.active、ui.theme.name）" },
                    "value": { "description": "要写入的配置值（字符串、布尔、整数或数组）" }
                },
                "required": ["key", "value"],
                "additionalProperties": false
            }
        },
        {
            "name": "ime_set_autostart",
            "description": "开启或关闭登录时自动启动（通过 Windows 启动文件夹快捷方式 .lnk 实现，不写入注册表）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean", "description": "true 为开启登录自启动，false 为关闭" }
                },
                "required": ["enabled"],
                "additionalProperties": false
            }
        },
        {
            "name": "ime_test_input",
            "description": "向输入法协调器发送模拟按键序列（支持 a-z 字母、空格选首词、1-9 选词、Escape 清空、Backspace 退格），返回组合串、动作轨迹与最终上屏文本，用于自动化测试。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "keys": { "type": "string", "description": "要模拟输入的 ASCII 按键序列，例如 \"nihc \" 或 \"pinb 1\"" },
                    "reset_after": { "type": "boolean", "description": "执行完毕后是否发送 Escape 清空未上屏组合（默认 true）" }
                },
                "required": ["keys"],
                "additionalProperties": false
            }
        },
        {
            "name": "ime_rerank_config",
            "description": "查询或修改外置 Transformer 整句重排配置（enabled、min_syllables、warmup_syllables、timeout_ms、idle_unload_secs），修改自动持久化。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean", "description": "是否启用外置 Transformer 整句重排" },
                    "min_syllables": { "type": "integer", "description": "触发重排的最少连续音节数（默认 6，短词 0ms 直通）" },
                    "warmup_syllables": { "type": "integer", "description": "触发异步预热的最少音节数（默认 4；0 表示关闭预热）" },
                    "timeout_ms": { "type": "integer", "description": "提交等待硬超时毫秒数（默认 300，超时兜底直通首选）" },
                    "idle_unload_secs": { "type": "integer", "description": "worker 闲置自动退出卸载秒数（默认 120）" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ime_rerank_test",
            "description": "直接调用外置 Transformer 重排 worker 对给定候选句做 Logprobs 打分重排，返回最优索引、各候选得分与耗时。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pinyin_syllables": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "可选标准全拼音节数组"
                    },
                    "candidates": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "待重排的候选中文句子列表（至少 2 条）"
                    },
                    "left_context": { "type": "string", "description": "可选前文语境（最多 20 字）" },
                    "timeout_ms": { "type": "integer", "description": "可选超时毫秒数（默认 3000，含首次冷启动加载）" }
                },
                "required": ["candidates"],
                "additionalProperties": false
            }
        },
        {
            "name": "ime_dict_status",
            "description": "查询当前方案或指定方案的词库概况：用户词数、临时词数、隐藏规则数与系统词库列表及启用状态。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "description": "可选方案 id，缺省使用当前活跃方案" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ime_dict_user_words",
            "description": "分页查询指定方案的用户词库，可按编码或词语前缀搜索。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "description": "可选方案 id，缺省使用当前活跃方案" },
                    "query": { "type": "string", "description": "可选搜索关键字（编码或词语前缀）" },
                    "offset": { "type": "integer", "description": "起始偏移，默认 0" },
                    "limit": { "type": "integer", "description": "返回条数上限，默认 50，最大 200" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ime_dict_delete_word",
            "description": "从指定方案的用户词库删除一条用户词（需要 confirm=true）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "description": "可选方案 id，缺省使用当前活跃方案" },
                    "code": { "type": "string", "description": "用户词编码" },
                    "text": { "type": "string", "description": "用户词词语" },
                    "confirm": { "type": "boolean", "description": "必须为 true 才会执行删除" }
                },
                "required": ["code", "text"],
                "additionalProperties": false
            }
        },
        {
            "name": "ime_dict_clear_user_words",
            "description": "清空指定方案下的全部用户词（不可撤销，需要 confirm=true）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "description": "可选方案 id，缺省使用当前活跃方案" },
                    "confirm": { "type": "boolean", "description": "必须为 true 才会执行清空" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "ime_dict_set_enabled",
            "description": "启用或停用指定方案的某个可开关系统词库。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "description": "可选方案 id，缺省使用当前活跃方案" },
                    "dict_id": { "type": "string", "description": "词库 id（来自 ime_dict_status 的系统词库列表）" },
                    "enabled": { "type": "boolean", "description": "true 为启用，false 为停用" }
                },
                "required": ["dict_id", "enabled"],
                "additionalProperties": false
            }
        },
        {
            "name": "ime_shutdown",
            "description": "安全落盘用户数据并优雅退出输入法后台服务（需要 confirm=true）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "confirm": { "type": "boolean", "description": "必须为 true 才会执行退出" }
                },
                "additionalProperties": false
            }
        }
    ])
}

fn call_tool(name: &str, args: &Value, ctx: &McpContext) -> Result<Value, String> {
    if requires_confirm(name)
        && !args
            .get("confirm")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return Err(format!("危险操作需要显式传入 confirm=true：{name}"));
    }
    match name {
        "ime_get_status" => {
            let coord = &ctx.coord;
            let schemas: Vec<Value> = coord
                .schema_entries()
                .into_iter()
                .map(|(id, label, icon)| json!({ "id": id, "name": label, "icon": icon }))
                .collect();
            let working_set_mb = query_working_set_mb();
            Ok(json!({
                "product_name": "TypeInput",
                "version": env!("WIND_APP_VERSION"),
                "active_schema": coord.active_schema_id(),
                "shuangpin_layout": coord.active_shuangpin_layout(),
                "available_schemas": schemas,
                "chinese_mode": coord.is_chinese_mode(),
                "chinese_punct": coord.is_chinese_punct(),
                "full_width": coord.ime_state_get("fullshape").unwrap_or(false),
                "s2t": coord.ime_state_get("s2t").unwrap_or(false),
                "t2s": coord.ime_state_get("t2s").unwrap_or(false),
                "toolbar_visible": coord.ime_state_get("toolbar").unwrap_or(false),
                "autostart_enabled": autostart::is_enabled(),
                "autostart_shortcut": autostart::shortcut_path().ok().map(|p| p.display().to_string()),
                "pipe_name": format!("\\\\.\\pipe\\wind_input{}", ctx.pipe_suffix),
                "working_set_mb": working_set_mb,
                "rerank": wind_coordinator::rerank::service().status(),
            }))
        }
        "ime_set_mode" => {
            let coord = &ctx.coord;
            if let Some(v) = args.get("chinese_mode").and_then(Value::as_bool) {
                coord
                    .ime_state_set("cn-en", v, false)
                    .map_err(|e| format!("设置中英模式失败: {e}"))?;
            }
            if let Some(v) = args.get("full_width").and_then(Value::as_bool) {
                coord
                    .ime_state_set("fullshape", v, false)
                    .map_err(|e| format!("设置全半角失败: {e}"))?;
            }
            if let Some(v) = args.get("s2t").and_then(Value::as_bool) {
                coord
                    .ime_state_set("s2t", v, false)
                    .map_err(|e| format!("设置简入繁出失败: {e}"))?;
            }
            if let Some(v) = args.get("t2s").and_then(Value::as_bool) {
                coord
                    .ime_state_set("t2s", v, false)
                    .map_err(|e| format!("设置繁入简出失败: {e}"))?;
            }
            if let Some(v) = args.get("toolbar").and_then(Value::as_bool) {
                if v {
                    return Err("精简版已移除悬浮工具栏，无法显示工具栏".to_string());
                }
            }
            if let Some(schema) = args.get("schema").and_then(Value::as_str) {
                let res = coord
                    .web_data_rpc("schema.setActive", &json!({ "id": schema }))
                    .map_err(|e| format!("切换方案 {schema:?} 失败: {e}"))?;
                let _ = res;
            }
            if let Some(layout) = args.get("shuangpin_layout").and_then(Value::as_str) {
                if !coord.set_shuangpin_layout(layout) {
                    return Err(format!("不支持的双拼布局: {layout}"));
                }
            }
            call_tool("ime_get_status", &json!({}), ctx)
        }
        "ime_get_config" => {
            let cfg = wind_config::Config::load(wind_config::Config::data_dir().as_deref())
                .map_err(|e| format!("读取配置失败: {e}"))?;
            let val = serde_json::to_value(&cfg).map_err(|e| format!("序列化配置失败: {e}"))?;
            if let Some(key) = args.get("key").and_then(Value::as_str) {
                let mut cur = &val;
                for seg in key.split('.') {
                    cur = cur.get(seg).ok_or_else(|| format!("未找到配置项: {key}"))?;
                }
                Ok(json!({ "key": key, "value": cur }))
            } else {
                Ok(json!({
                    "schema.active": cfg.schema.active,
                    "schema.available": cfg.schema.available,
                    "schema.keep_all_loaded": cfg.schema.keep_all_loaded,
                    "schema.dict_cache_policy": cfg.schema.dict_cache_policy,
                    "ui.theme.name": cfg.ui.theme.name,
                    "ui.theme.animation": cfg.ui.theme.animation,
                    "user_config_dir": wind_config::Config::user_config_dir().map(|p| p.display().to_string()),
                }))
            }
        }
        "ime_set_config" => {
            let key = args
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必需参数 key".to_string())?;
            let value = args
                .get("value")
                .ok_or_else(|| "缺少必需参数 value".to_string())?;
            let toml_val = json_to_toml(value)?;
            let path_segs: Vec<&str> = key.split('.').collect();
            wind_config::Config::set_user_value(&path_segs, toml_val)
                .map_err(|e| format!("写入配置项 {key} 失败: {e}"))?;
            let reloaded = ctx.coord.reload_user_config();
            Ok(json!({
                "key": key,
                "value": value,
                "reloaded": reloaded
            }))
        }
        "ime_set_autostart" => {
            let enabled = args
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| "缺少布尔参数 enabled".to_string())?;
            let now = autostart::set_enabled(enabled).map_err(|e| format!("{e:#}"))?;
            Ok(json!({
                "enabled": now,
                "shortcut_path": autostart::shortcut_path().ok().map(|p| p.display().to_string())
            }))
        }
        "ime_test_input" => {
            let keys = args
                .get("keys")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少字符串参数 keys".to_string())?;
            let reset_after = args
                .get("reset_after")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let started = Instant::now();
            let mut committed = String::new();
            let mut last_composition = String::new();
            let mut steps = Vec::new();
            let mut seq: u16 = 1;

            for ch in keys.chars() {
                let vk = match char_to_vk(ch) {
                    Some(vk) => vk,
                    None => return Err(format!("不支持的模拟按键字符: {ch:?}")),
                };
                let ev = KeyEventData {
                    key_code: vk,
                    scan_code: 0,
                    modifiers: 0,
                    event_type: 0, // keydown
                    toggles: 0,
                    event_seq: seq,
                    prev_char: 0,
                    seq_char: 0,
                };
                seq = seq.wrapping_add(1);
                let action = ctx.coord.handle_key_event_policed(&ev);
                match &action {
                    KeyAction::InsertText {
                        text,
                        new_composition,
                        ..
                    } => {
                        committed.push_str(text);
                        last_composition = new_composition.clone().unwrap_or_default();
                    }
                    KeyAction::UpdateComposition { text, .. } => {
                        last_composition = text.clone();
                    }
                    KeyAction::ClearComposition | KeyAction::ClearCompositionThenPassThrough => {
                        last_composition.clear();
                    }
                    KeyAction::InsertTextWithCursor { text, .. } => {
                        committed.push_str(text);
                        last_composition.clear();
                    }
                    KeyAction::CommitThenDeferComposition {
                        commit_text,
                        deferred_composition,
                        ..
                    } => {
                        committed.push_str(commit_text);
                        last_composition = deferred_composition.clone();
                    }
                    _ => {}
                }
                steps.push(json!({
                    "key": ch.to_string(),
                    "action": format!("{action:?}")
                }));
            }

            if reset_after {
                let esc = KeyEventData {
                    key_code: 0x1B,
                    scan_code: 0,
                    modifiers: 0,
                    event_type: 0,
                    toggles: 0,
                    event_seq: seq,
                    prev_char: 0,
                    seq_char: 0,
                };
                let _ = ctx.coord.handle_key_event_policed(&esc);
            }

            Ok(json!({
                "active_schema": ctx.coord.active_schema_id(),
                "committed_text": committed,
                "last_composition": last_composition,
                "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
                "steps": steps,
            }))
        }
        "ime_rerank_config" => {
            let svc = wind_coordinator::rerank::service();
            let has_updates = args.get("enabled").is_some()
                || args.get("min_syllables").is_some()
                || args.get("warmup_syllables").is_some()
                || args.get("timeout_ms").is_some()
                || args.get("idle_unload_secs").is_some();
            if has_updates {
                svc.update_config(|c| {
                    if let Some(v) = args.get("enabled").and_then(Value::as_bool) {
                        c.enabled = v;
                    }
                    if let Some(v) = args.get("min_syllables").and_then(Value::as_u64) {
                        c.min_syllables = (v as usize).max(2);
                    }
                    if let Some(v) = args.get("warmup_syllables").and_then(Value::as_u64) {
                        c.warmup_syllables = v as usize;
                    }
                    if let Some(v) = args.get("timeout_ms").and_then(Value::as_u64) {
                        c.timeout_ms = v.clamp(50, 10_000);
                    }
                    if let Some(v) = args.get("idle_unload_secs").and_then(Value::as_u64) {
                        c.idle_unload_secs = v.max(5);
                    }
                })
                .map_err(|e| format!("保存重排配置失败: {e}"))?;
            }
            Ok(serde_json::to_value(svc.status()).unwrap_or(Value::Null))
        }
        "ime_rerank_test" => {
            let candidates: Vec<String> = args
                .get("candidates")
                .and_then(Value::as_array)
                .ok_or_else(|| "缺少字符串数组参数 candidates".to_string())?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            let syllables: Vec<String> = args
                .get("pinyin_syllables")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let left_context = args
                .get("left_context")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let timeout_ms = args
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(3000);
            let decision = wind_coordinator::rerank::service().rerank_direct(
                syllables,
                candidates,
                left_context,
                timeout_ms,
            )?;
            Ok(serde_json::to_value(decision).unwrap_or(Value::Null))
        }
        "ime_dict_status" => {
            let schema = args
                .get("schema")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| ctx.coord.active_schema_id());
            let stats = ctx
                .coord
                .web_data_rpc("dict.stats", &json!({}))
                .map_err(|e| format!("读取词库统计失败: {e}"))?;
            let overview = stats
                .as_array()
                .and_then(|arr| {
                    arr.iter().find(|r| {
                        r.get("schemaId").and_then(Value::as_str) == Some(schema.as_str())
                    })
                })
                .cloned()
                .unwrap_or(Value::Null);
            let dicts = ctx
                .coord
                .web_data_rpc("sysDict.categories", &json!({ "schema": schema }))
                .map_err(|e| format!("读取系统词库列表失败: {e}"))?;
            Ok(json!({
                "schema": schema,
                "schema_name": mcp_schema_name(&ctx.coord, &schema),
                "stats": overview,
                "system_dicts": dicts,
            }))
        }
        "ime_dict_user_words" => {
            let schema = args
                .get("schema")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| ctx.coord.active_schema_id());
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 200);
            let out = ctx
                .coord
                .web_data_rpc(
                    "dict.listPaged",
                    &json!({ "schemaId": schema, "query": query, "offset": offset, "limit": limit }),
                )
                .map_err(|e| format!("查询用户词失败: {e}"))?;
            let mut out = out;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("schema".to_string(), json!(schema));
            }
            Ok(out)
        }
        "ime_dict_delete_word" => {
            let schema = args
                .get("schema")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| ctx.coord.active_schema_id());
            let code = args
                .get("code")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少字符串参数 code".to_string())?;
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少字符串参数 text".to_string())?;
            ctx.coord
                .web_data_rpc(
                    "dict.remove",
                    &json!({ "schemaId": schema, "code": code, "text": text }),
                )
                .map_err(|e| format!("删除用户词失败: {e}"))?;
            Ok(json!({ "ok": true, "schema": schema, "code": code, "text": text }))
        }
        "ime_dict_clear_user_words" => {
            let schema = args
                .get("schema")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| ctx.coord.active_schema_id());
            let removed = ctx
                .coord
                .web_data_rpc("dict.clear", &json!({ "schemaId": schema }))
                .map_err(|e| format!("清空用户词失败: {e}"))?;
            Ok(json!({ "ok": true, "schema": schema, "removed": removed }))
        }
        "ime_dict_set_enabled" => {
            let schema = args
                .get("schema")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| ctx.coord.active_schema_id());
            let dict_id = args
                .get("dict_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少字符串参数 dict_id".to_string())?;
            let enabled = args
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| "缺少布尔参数 enabled".to_string())?;
            let out = ctx
                .coord
                .web_data_rpc(
                    "schema.setDictEnabled",
                    &json!({ "id": schema, "dictId": dict_id, "enabled": enabled }),
                )
                .map_err(|e| format!("切换词库状态失败: {e}"))?;
            Ok(
                json!({ "ok": true, "schema": schema, "dict_id": dict_id, "enabled": enabled, "detail": out }),
            )
        }
        "ime_shutdown" => {
            let _ = ctx.shutdown_tx.send(());
            Ok(json!({ "ok": true, "message": "已收到安全退出指令，服务正在落盘并退出" }))
        }
        other => Err(format!("未知工具名: {other}")),
    }
}

fn mcp_schema_name(coord: &wind_coordinator::Coordinator, id: &str) -> String {
    coord
        .web_data_rpc("schema.list", &json!({}))
        .ok()
        .and_then(|v| {
            v.as_array()?.iter().find_map(|it| {
                (it.get("id")?.as_str()? == id)
                    .then(|| it.get("name").and_then(Value::as_str).map(str::to_string))
                    .flatten()
            })
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.to_string())
}

fn char_to_vk(ch: char) -> Option<u32> {
    match ch {
        'a'..='z' => Some((ch as u8 - b'a' + 0x41) as u32),
        'A'..='Z' => Some((ch as u8 - b'A' + 0x41) as u32),
        '0'..='9' => Some((ch as u8 - b'0' + 0x30) as u32),
        ' ' => Some(0x20),
        '\n' | '\r' => Some(0x0D),
        '\x08' => Some(0x08),
        '\x1B' => Some(0x1B),
        ';' => Some(0xBA),
        '\'' => Some(0xDE),
        ',' => Some(0xBC),
        '.' => Some(0xBE),
        '-' => Some(0xBD),
        '=' => Some(0xBB),
        _ => None,
    }
}

fn json_to_toml(v: &Value) -> Result<toml::Value, String> {
    match v {
        Value::Bool(b) => Ok(toml::Value::Boolean(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(toml::Value::Integer(i))
            } else if let Some(f) = n.as_f64() {
                Ok(toml::Value::Float(f))
            } else {
                Err("不支持的数值类型".to_string())
            }
        }
        Value::String(s) => Ok(toml::Value::String(s.clone())),
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(json_to_toml(item)?);
            }
            Ok(toml::Value::Array(out))
        }
        _ => Err("仅支持写入布尔、数字、字符串或数组类型的配置值".to_string()),
    }
}

#[cfg(windows)]
fn query_working_set_mb() -> f64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS::default();
        let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, cb).is_ok() {
            (pmc.WorkingSetSize as f64 / (1024.0 * 1024.0) * 100.0).round() / 100.0
        } else {
            0.0
        }
    }
}

#[cfg(not(windows))]
fn query_working_set_mb() -> f64 {
    0.0
}

fn write_http(stream: &mut TcpStream, status: u16, reason: &str, body: &Value) {
    let payload = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let www_authenticate = if status == 401 {
        "WWW-Authenticate: Bearer\r\n"
    } else {
        ""
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n{www_authenticate}Content-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&payload);
    let _ = stream.flush();
}

fn write_http_empty(stream: &mut TcpStream, status: u16, reason: &str) {
    let header =
        format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
#[path = "mcp_server_tests.rs"]
mod tests;

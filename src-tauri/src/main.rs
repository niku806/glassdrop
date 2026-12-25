#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod parser;
mod state;
mod tools;
mod mcp;

use serde_json::{json, Value};
use state::AppState;
use std::sync::Arc;
use tauri::{Manager, State, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::Mutex;

const INJECTED_JS: &str = include_str!("injected.js");

struct Shared {
    state: Arc<AppState>,
    mcp: Arc<Mutex<mcp::McpManager>>,
}

impl Clone for Shared {
    fn clone(&self) -> Self {
        Self { state: self.state.clone(), mcp: self.mcp.clone() }
    }
}

#[tauri::command]
async fn run_core_tool(tool: String, args: Value, shared: State<'_, Shared>) -> Result<Value, String> {
    let wd = shared.state.work_dir().await;
    let r = tools::dispatch(&tool, &args, &wd).await;
    let mut tc = shared.state.tool_calls.write().await;
    *tc += 1;
    Ok(r)
}

#[tauri::command]
async fn run_mcp_tool(tool: String, args: Value, server: Option<String>, shared: State<'_, Shared>) -> Result<Value, String> {
    let m = shared.mcp.lock().await;
    let r = m.call(server.as_deref(), &tool, args).await;
    Ok(r)
}

#[tauri::command]
async fn mcp_tool_list(shared: State<'_, Shared>) -> Result<Value, String> {
    let m = shared.mcp.lock().await;
    Ok(m.tool_list().await)
}

#[tauri::command]
async fn mcp_reload(shared: State<'_, Shared>, config_path: String) -> Result<Value, String> {
    let mut m = shared.mcp.lock().await;
    *m = mcp::McpManager::new();
    m.load_from_config(&config_path).await;
    let tools = m.tool_list().await.get("tools").cloned().unwrap_or(Value::Array(vec![]));
    let status = m.status.clone();
    Ok(json!({"servers": status, "tools": tools}))
}

#[tauri::command]
async fn get_config(shared: State<'_, Shared>) -> Result<Value, String> {
    let cfg = shared.state.config.read().await.clone();
    serde_json::to_value(cfg).map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_config(new_cfg: Value, shared: State<'_, Shared>) -> Result<Value, String> {
    let cfg: state::AppConfig = serde_json::from_value(new_cfg).map_err(|e| e.to_string())?;
    let mut w = shared.state.config.write().await;
    *w = cfg;
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn parse_tool_call_text(text: String) -> Result<Value, String> {
    match parser::parse_tool_call(&text) {
        Some(tc) => serde_json::to_value(tc).map_err(|e| e.to_string()),
        None => Ok(json!({"found": false})),
    }
}

#[tauri::command]
async fn health(shared: State<'_, Shared>) -> Result<Value, String> {
    let m = shared.mcp.lock().await;
    Ok(json!({
        "ok": true,
        "workDir": shared.state.work_dir().await,
        "mcpServers": m.status,
        "toolCalls": *shared.state.tool_calls.read().await
    }))
}

#[tauri::command]
async fn pause_agent(shared: State<'_, Shared>, paused: bool) -> Result<Value, String> {
    *shared.state.paused.write().await = paused;
    Ok(json!({"paused": paused}))
}

fn main() {
    tracing_subscriber::fmt().with_env_filter("info").init();

    let shared = Shared {
        state: AppState::new(),
        mcp: Arc::new(Mutex::new(mcp::McpManager::new())),
    };

    let shared_for_setup = shared.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .manage(shared)
        .setup(move |app| {
            let handle = app.handle().clone();
            let shared_setup = shared_for_setup.clone();

            // Create the DeepSeek webview with our injected script.
            // initialization_script runs on every navigation, so the panel
            // survives page reloads.
            let injected = INJECTED_JS.to_string();
            let ds_window = WebviewWindowBuilder::new(
                app,
                "deepseek",
                WebviewUrl::External("https://chat.deepseek.com".parse().unwrap()),
            )
            .title("DeepSeek Chat")
            .inner_size(1100.0, 800.0)
            .initialization_script(&injected)
            .build();

            if let Err(e) = ds_window {
                tracing::error!("Failed to build deepseek window: {}", e);
            }

            // Load MCP config in background
            tauri::async_runtime::spawn(async move {
                let cfg_path = handle
                    .path()
                    .app_data_dir()
                    .map(|d| d.join("mcp-config.json"))
                    .unwrap_or_else(|_| std::path::PathBuf::from("mcp-config.json"));
                let path_str = cfg_path.to_string_lossy().to_string();
                let exists = std::path::Path::new(&path_str).exists();
                if !exists {
                    let fallback = std::path::PathBuf::from("backend-v2/mcp-config.json");
                    if fallback.exists() {
                        if let Ok(s) = std::fs::read_to_string(&fallback) {
                            let _ = std::fs::create_dir_all(cfg_path.parent().unwrap_or(std::path::Path::new(".")));
                            let _ = std::fs::write(&cfg_path, s);
                        }
                    }
                }
                let mut m = shared_setup.mcp.lock().await;
                m.load_from_config(&path_str).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            run_core_tool,
            run_mcp_tool,
            mcp_tool_list,
            mcp_reload,
            get_config,
            set_config,
            parse_tool_call_text,
            health,
            pause_agent,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

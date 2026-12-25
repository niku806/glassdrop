use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    #[serde(rename = "type", default = "default_transport")]
    pub transport: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool { true }
fn default_timeout() -> u64 { 240000 }
fn default_transport() -> String { "stdio".to_string() }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpConfigFile {
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    pub servers: HashMap<String, McpServerConfig>,
}

pub struct McpServer {
    pub name: String,
    pub tools: Vec<String>,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>>,
    _child: Arc<Mutex<Child>>,
    next_id: Arc<Mutex<i64>>,
}

impl McpServer {
    pub async fn spawn(name: &str, cfg: &McpServerConfig) -> anyhow::Result<Self> {
        let mut cmd = Command::new(&cfg.command);
        cmd.args(&cfg.args);
        for (k, v) in &cfg.env { cmd.env(k, v); }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow::anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("no stdout"))?;
        let pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>> = Arc::new(Mutex::new(HashMap::new()));
        let pending_clone = pending.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let line = line.trim().to_string();
                if line.is_empty() { continue; }
                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                    if let Some(id) = msg.get("id").and_then(|v| v.as_i64()) {
                        let mut map = pending_clone.lock().await;
                        if let Some(tx) = map.remove(&id) { let _ = tx.send(msg); }
                    }
                }
            }
        });
        Ok(Self {
            name: name.to_string(), tools: Vec::new(),
            stdin: Arc::new(Mutex::new(stdin)), pending,
            _child: Arc::new(Mutex::new(child)), next_id: Arc::new(Mutex::new(1)),
        })
    }

    async fn rpc(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let id = { let mut n = self.next_id.lock().await; let cur = *n; *n += 1; cur };
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let line = format!("{}\n", serde_json::to_string(&req)?);
        { let mut stdin = self.stdin.lock().await; stdin.write_all(line.as_bytes()).await?; stdin.flush().await?; }
        let (tx, rx) = oneshot::channel();
        { let mut map = self.pending.lock().await; map.insert(id, tx); }
        match tokio::time::timeout(std::time::Duration::from_secs(240), rx).await {
            Ok(Ok(msg)) => {
                if let Some(err) = msg.get("error") { return Err(anyhow::anyhow!("MCP error: {}", err)); }
                Ok(msg.get("result").cloned().unwrap_or(Value::Null))
            }
            Ok(Err(_)) => Err(anyhow::anyhow!("MCP channel closed")),
            Err(_) => Err(anyhow::anyhow!("MCP timeout")),
        }
    }

    pub async fn initialize(&mut self) -> anyhow::Result<()> {
        let _ = self.rpc("initialize", json!({"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "deepseek-agent", "version": "2.0.0"}})).await?;
        let _ = self.rpc("notifications/initialized", json!({})).await;
        let tools_resp = self.rpc("tools/list", json!({})).await?;
        if let Some(arr) = tools_resp.get("tools").and_then(|v| v.as_array()) {
            self.tools = arr.iter().filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(|s| s.to_string())).collect();
        }
        Ok(())
    }

    pub async fn call_tool(&self, tool: &str, args: Value) -> anyhow::Result<Value> {
        self.rpc("tools/call", json!({"name": tool, "arguments": args})).await
    }
}

pub struct McpManager {
    pub servers: HashMap<String, Arc<Mutex<McpServer>>>,
    pub status: HashMap<String, String>,
}

impl McpManager {
    pub fn new() -> Self { Self { servers: HashMap::new(), status: HashMap::new() } }

    pub async fn load_from_config(&mut self, config_path: &str) {
        let raw = match std::fs::read_to_string(config_path) {
            Ok(s) => s,
            Err(e) => { tracing::warn!("MCP config not found at {}: {}", config_path, e); return; }
        };
        let cfg: McpConfigFile = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => { tracing::error!("MCP config parse error: {}", e); return; }
        };
        for (name, def) in cfg.servers {
            if !def.enabled { self.status.insert(name, "disabled".to_string()); continue; }
            match McpServer::spawn(&name, &def).await {
                Ok(mut srv) => match srv.initialize().await {
                    Ok(_) => {
                        let count = srv.tools.len();
                        tracing::info!("MCP {}: {} tools", name, count);
                        self.status.insert(name.clone(), "connected".to_string());
                        self.servers.insert(name, Arc::new(Mutex::new(srv)));
                    }
                    Err(e) => { tracing::error!("MCP {} init failed: {}", name, e); self.status.insert(name, format!("error: {}", e)); }
                },
                Err(e) => { tracing::error!("MCP {} spawn failed: {}", name, e); self.status.insert(name, format!("error: {}", e)); }
            }
        }
    }

    pub async fn call(&self, server: Option<&str>, tool: &str, args: Value) -> Value {
        if let Some(sname) = server {
            if let Some(srv) = self.servers.get(sname) {
                match srv.lock().await.call_tool(tool, args).await {
                    Ok(r) => return json!({"stdout": r.to_string(), "exitCode": 0}),
                    Err(e) => return json!({"stdout": "", "stderr": e.to_string(), "exitCode": 1}),
                }
            }
        }
        for (sname, srv) in &self.servers {
            let has = srv.lock().await.tools.iter().any(|t| t == tool);
            if has {
                match srv.lock().await.call_tool(tool, args).await {
                    Ok(r) => return json!({"stdout": r.to_string(), "exitCode": 0, "server": sname}),
                    Err(e) => return json!({"stdout": "", "stderr": e.to_string(), "exitCode": 1}),
                }
            }
        }
        json!({"stdout": "", "stderr": format!("MCP tool not found: {}", tool), "exitCode": 1})
    }

    pub async fn tool_list(&self) -> Value {
        let mut all = Vec::new();
        for (sname, srv) in &self.servers {
            let s = srv.lock().await;
            for t in &s.tools { all.push(json!({"name": t, "_server": sname})); }
        }
        json!({"servers": self.status, "tools": all})
    }
}

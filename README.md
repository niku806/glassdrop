# DeepSeek Agent v2 (Rust / Tauri)

Rust + Tauri v2 app jo DeepSeek web chat ko WebView2 mein kholta hai aur
agent tool-call loop chalata hai. Chrome extension + Node backend ki jagah
ab ek hi lightweight desktop app.

## Kya badla (Chrome se)

- Koi Chrome tab / renderer process nahi — WebView2 OS-level, ~80MB
- Koi MV3 service worker nahi (30s death khatam)
- Koi alag Node backend nahi — tool calls Tauri IPC se seedha Rust ko
- 34 core tools Rust mein native (file, process, network, zip, hash, etc.)
- MCP servers Rust stdio client se (mcp-config.json same format)
- Human-like delays + rate limit + session cap + captcha pause built-in
- Log DOM cap (500 entries) — purana leak fix

## Structure

```
deepseek_agent/
├── src-tauri/
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   ├── build.rs
│   ├── capabilities/default.json
│   └── src/
│       ├── main.rs          # Tauri app + IPC commands
│       ├── parser.rs        # tool_call JSON extractor
│       ├── state.rs         # AppConfig + shared state
│       ├── injected.js      # Panel + auto-detect (WebView mein inject)
│       ├── tools/mod.rs     # 34 core tools (Rust native)
│       └── mcp/mod.rs       # MCP stdio JSON-RPC client
├── src/index.html           # Control panel UI
├── .github/workflows/build.yml
└── backend-v2/mcp-config.json  # same MCP config (reference)
```

## Build (local)

```
cd src-tauri
cargo tauri build
```

Windows exe: `src-tauri/target/release/deepseek-agent.exe`

## Build (GitHub Actions)

Push to `main` or `release` branch, ya manually trigger karo.
Artifact: `deepseek-agent-windows` (exe).

## Run

1. `deepseek-agent.exe` chalao
2. `main` window = control panel
3. `deepseek` window = chat.deepseek.com (panel inject ho jayega)
4. DeepSeek window mein **Prompt** button dabao (system prompt inject)
5. DeepSeek reply mein tool_call aayega → auto detect → Rust execute → result wapas

## Safety controls (ban risk kam karne ke liye)

| Control | Default |
|---|---|
| Message delay | 15–30 sec random |
| Rate limit | 10 tool calls / min |
| Session cap | 200 tool calls, phir auto-pause |
| Human-like Enter | 1–3 sec random after typing |
| Log cap | 500 entries (DOM leak fix) |
| Observer debounce | 1.5s |
| Pause/Stop buttons | Panel mein |

**Note**: Ye measures risk kam karte hain, lekin DeepSeek ka automated
risk control behavior dekhta hai (browser nahi). Account ban ka risk
zero nahi hai. API use karna safest hai.

## MCP config

Same `mcp-config.json` format as before. App start par load hota hai.
Reload button se re-read. Naya server add karne ke liye JSON edit karo.

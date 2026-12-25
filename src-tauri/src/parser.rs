use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub name: String,
    pub args: Value,
    #[serde(default)]
    pub mcp: bool,
    #[serde(default)]
    pub server: Option<String>,
}

/// Extract tool_call JSON from a DeepSeek reply text.
/// Looks for fenced ```json ... ``` blocks or raw JSON with "name" and "args".
pub fn parse_tool_call(text: &str) -> Option<ToolCall> {
    // Try fenced code blocks first
    let mut rest = text;
    while let Some(start) = rest.find("```") {
        let after = &rest[start + 3..];
        let after = after.trim_start_matches(|c: char| c.is_alphabetic() || c == '\n' || c == ' ');
        if let Some(end) = after.find("```") {
            let block = &after[..end];
            if let Some(tc) = try_parse_block(block) {
                return Some(tc);
            }
        }
        rest = &rest[start + 3..];
    }
    // Fallback: scan for raw JSON objects
    try_parse_block(text)
}

fn try_parse_block(block: &str) -> Option<ToolCall> {
    let start = block.find('{')?;
    let end = block.rfind('}')?;
    if end <= start {
        return None;
    }
    let js = &block[start..=end];
    let v: Value = serde_json::from_str(js).ok()?;
    let name = v.get("name")?.as_str()?.to_string();
    let args = v.get("args")?.clone();
    if name == "mcp_call" {
        let tool = args.get("tool")?.as_str()?.to_string();
        let tool_args = args.get("args").cloned().unwrap_or(Value::Null);
        let server = args.get("server").and_then(|s| s.as_str()).map(|s| s.to_string());
        return Some(ToolCall {
            name: tool,
            args: tool_args,
            mcp: true,
            server,
        });
    }
    Some(ToolCall {
        name,
        args,
        mcp: v.get("_mcp").and_then(|b| b.as_bool()).unwrap_or(false),
        server: v.get("server").and_then(|s| s.as_str()).map(|s| s.to_string()),
    })
}

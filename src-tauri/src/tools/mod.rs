use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::timeout;

pub fn resolve(work_dir: &str, p: &str) -> PathBuf {
    let pb = Path::new(p);
    if pb.is_absolute() { pb.to_path_buf() } else { Path::new(work_dir).join(pb) }
}

fn ok(stdout: String) -> Value { json!({ "stdout": stdout, "exitCode": 0 }) }
fn err(msg: String) -> Value { json!({ "stdout": "", "stderr": msg, "exitCode": 1 }) }

pub async fn dispatch(tool: &str, args: &Value, work_dir: &str) -> Value {
    match tool {
        "read_file" => read_file(args, work_dir),
        "write_file" => write_file(args, work_dir),
        "append_file" => append_file(args, work_dir),
        "replace_in_file" => replace_in_file(args, work_dir),
        "patch_file" => patch_file(args, work_dir),
        "delete_file" => delete_file(args, work_dir),
        "move_file" => move_file(args, work_dir),
        "copy_file" => copy_file(args, work_dir),
        "file_info" => file_info(args, work_dir),
        "list_directory" => list_directory(args, work_dir),
        "create_directory" => create_directory(args, work_dir),
        "search_files" => search_files(args, work_dir),
        "grep_files" => grep_files(args, work_dir),
        "count_lines" => count_lines(args, work_dir),
        "disk_usage" => disk_usage(args, work_dir),
        "find_duplicates" => find_duplicates(args, work_dir),
        "read_json" => read_json(args, work_dir),
        "write_json" => write_json(args, work_dir),
        "read_csv" => read_csv(args, work_dir),
        "write_csv" => write_csv(args, work_dir),
        "hash_file" => hash_file(args, work_dir),
        "diff_text" => diff_text(args),
        "base64_encode" => base64_encode(args),
        "base64_decode" => base64_decode(args),
        "http_request" => http_request(args).await,
        "download_file" => download_file(args, work_dir).await,
        "run_command" => run_command(args, work_dir).await,
        "run_background" => run_background(args, work_dir).await,
        "kill_process" => kill_process(args),
        "list_processes" => list_processes().await,
        "system_info" => system_info(work_dir),
        "screenshot_url" => screenshot_url(args, work_dir).await,
        "zip" => zip_dir(args, work_dir).await,
        "unzip" => unzip_dir(args, work_dir).await,
        other => err(format!("Unknown core tool: {}", other)),
    }
}

fn read_file(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    match std::fs::read_to_string(&abs) {
        Ok(content) => {
            let lines: Vec<&str> = content.split('\n').collect();
            let first = args.get("start_line").and_then(|v| v.as_u64()).unwrap_or(1).max(1) as usize;
            let last = args.get("end_line").and_then(|v| v.as_u64()).unwrap_or(lines.len() as u64).min(lines.len() as u64) as usize;
            let out: String = lines[first.saturating_sub(1)..last].iter().enumerate().map(|(i, l)| format!("{}: {}", first + i, l)).collect::<Vec<_>>().join("\n");
            ok(out)
        }
        Err(e) => err(format!("read_file failed: {}", e)),
    }
}

fn write_file(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    if let Some(parent) = abs.parent() { let _ = std::fs::create_dir_all(parent); }
    match std::fs::write(&abs, content) {
        Ok(_) => ok(format!("Wrote {} bytes -> {}", content.len(), p)),
        Err(e) => err(format!("write_file failed: {}", e)),
    }
}

fn append_file(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    if let Some(parent) = abs.parent() { let _ = std::fs::create_dir_all(parent); }
    use std::io::Write;
    match std::fs::OpenOptions::new().create(true).append(true).open(&abs).and_then(|mut f| f.write_all(content.as_bytes())) {
        Ok(_) => ok(format!("Appended {} bytes -> {}", content.len(), p)),
        Err(e) => err(format!("append_file failed: {}", e)),
    }
}

fn replace_in_file(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let find = args.get("find").and_then(|v| v.as_str()).unwrap_or("");
    let replace = args.get("replace").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    match std::fs::read_to_string(&abs) {
        Ok(content) => {
            if !content.contains(find) { return err("Find text not found".to_string()); }
            let nc = content.replace(find, replace);
            match std::fs::write(&abs, nc) { Ok(_) => ok(format!("Replaced text in {}", p)), Err(e) => err(format!("write failed: {}", e)) }
        }
        Err(e) => err(format!("read failed: {}", e)),
    }
}

fn patch_file(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    let mut content = match std::fs::read_to_string(&abs) { Ok(c) => c, Err(e) => return err(format!("read failed: {}", e)) };
    let hunks = args.get("hunks").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut applied = 0;
    for h in &hunks {
        let find = h.get("find").and_then(|v| v.as_str()).unwrap_or("");
        let replace = h.get("replace").and_then(|v| v.as_str()).unwrap_or("");
        if !find.is_empty() && content.contains(find) { content = content.replace(find, replace); applied += 1; }
    }
    match std::fs::write(&abs, &content) { Ok(_) => ok(format!("Applied {}/{} hunks to {}", applied, hunks.len(), p)), Err(e) => err(format!("write failed: {}", e)) }
}

fn delete_file(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    if !abs.exists() { return err(format!("Not found: {}", p)); }
    let res = if abs.is_dir() { std::fs::remove_dir_all(&abs) } else { std::fs::remove_file(&abs) };
    match res { Ok(_) => ok(format!("Deleted {}", p)), Err(e) => err(format!("delete failed: {}", e)) }
}

fn move_file(args: &Value, wd: &str) -> Value {
    let from = args.get("from").and_then(|v| v.as_str()).unwrap_or("");
    let to = args.get("to").and_then(|v| v.as_str()).unwrap_or("");
    let a = resolve(wd, from); let b = resolve(wd, to);
    if let Some(parent) = b.parent() { let _ = std::fs::create_dir_all(parent); }
    match std::fs::rename(&a, &b) { Ok(_) => ok(format!("Moved {} -> {}", from, to)), Err(e) => err(format!("move failed: {}", e)) }
}

fn copy_file(args: &Value, wd: &str) -> Value {
    let from = args.get("from").and_then(|v| v.as_str()).unwrap_or("");
    let to = args.get("to").and_then(|v| v.as_str()).unwrap_or("");
    let a = resolve(wd, from); let b = resolve(wd, to);
    if let Some(parent) = b.parent() { let _ = std::fs::create_dir_all(parent); }
    if a.is_dir() {
        match copy_dir_recursive(&a, &b) { Ok(_) => ok(format!("Copied dir {} -> {}", from, to)), Err(e) => err(format!("copy failed: {}", e)) }
    } else {
        match std::fs::copy(&a, &b) { Ok(_) => ok(format!("Copied {} -> {}", from, to)), Err(e) => err(format!("copy failed: {}", e)) }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let sp = entry.path(); let dp = dst.join(entry.file_name());
        if ty.is_dir() { copy_dir_recursive(&sp, &dp)?; } else { std::fs::copy(&sp, &dp)?; }
    }
    Ok(())
}

fn file_info(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    match std::fs::metadata(&abs) {
        Ok(md) => {
            let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            ok(json!({"path": p, "type": if md.is_dir() {"directory"} else {"file"}, "size": md.len(), "mtime_unix": mtime}).to_string())
        }
        Err(e) => err(format!("file_info failed: {}", e)),
    }
}

fn list_directory(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
    let abs = resolve(wd, p);
    match std::fs::read_dir(&abs) {
        Ok(rd) => {
            let mut items: Vec<String> = Vec::new();
            for e in rd.flatten() {
                let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                items.push(format!("{} {}", if is_dir {"[DIR]"} else {"[FILE]"}, e.file_name().to_string_lossy()));
            }
            items.sort();
            ok(items.join("\n"))
        }
        Err(e) => err(format!("list_directory failed: {}", e)),
    }
}

fn create_directory(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    match std::fs::create_dir_all(&abs) { Ok(_) => ok(format!("Created directory {}", p)), Err(e) => err(format!("mkdir failed: {}", e)) }
}

fn search_files(args: &Value, wd: &str) -> Value {
    let root = resolve(wd, args.get("path").and_then(|v| v.as_str()).unwrap_or("."));
    let pattern = args.get("pattern").and_then(|v| v.as_str()).unwrap_or("*");
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(200) as usize;
    let recursive = args.get("recursive").and_then(|v| v.as_bool()).unwrap_or(true);
    let regex_str = format!("^{}$", pattern.replace('.', "\\.").replace('*', ".*").replace('?', "."));
    let re = match regex::Regex::new(&regex_str) { Ok(r) => r, Err(_) => return err("Invalid pattern".to_string()) };
    let mut results = Vec::new();
    let max_depth = if recursive { 10 } else { 1 };
    for entry in walkdir::WalkDir::new(&root).max_depth(max_depth).into_iter().filter_entry(|e| {
        !matches!(e.file_name().to_str(), Some("node_modules") | Some(".git"))
    }).flatten() {
        if results.len() >= limit { break; }
        let path = entry.path();
        if path.is_file() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if re.is_match(name) { results.push(path.strip_prefix(&root).unwrap_or(path).to_string_lossy().to_string()); }
        }
    }
    if results.is_empty() { ok("No matches".to_string()) } else { ok(results.join("\n")) }
}

fn grep_files(args: &Value, wd: &str) -> Value {
    let root = resolve(wd, args.get("path").and_then(|v| v.as_str()).unwrap_or("."));
    let needle = args.get("query").and_then(|v| v.as_str()).or_else(|| args.get("pattern").and_then(|v| v.as_str())).unwrap_or("");
    if needle.is_empty() { return err("query required".to_string()); }
    let flags = args.get("flags").and_then(|v| v.as_str()).unwrap_or("i");
    let re = match regex::RegexBuilder::new(needle).case_insensitive(flags.contains('i')).build() { Ok(r) => r, Err(e) => return err(format!("bad regex: {}", e)) };
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
    let mut results = Vec::new();
    for entry in walkdir::WalkDir::new(&root).max_depth(10).into_iter().filter_entry(|e| {
        !matches!(e.file_name().to_str(), Some("node_modules") | Some(".git"))
    }).flatten() {
        if results.len() >= limit { break; }
        let path = entry.path();
        if !path.is_file() { continue; }
        let content = match std::fs::read_to_string(path) { Ok(c) => c, Err(_) => continue };
        for (i, line) in content.lines().enumerate() {
            if results.len() >= limit { break; }
            if re.is_match(line) {
                let rel = path.strip_prefix(&root).unwrap_or(path).to_string_lossy();
                let trimmed: String = line.trim().chars().take(200).collect();
                results.push(format!("{}:{}: {}", rel, i + 1, trimmed));
            }
        }
    }
    if results.is_empty() { ok("No matches".to_string()) } else { ok(results.join("\n")) }
}

fn count_lines(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
    let abs = resolve(wd, p);
    let mut total = 0usize; let mut per: Vec<String> = Vec::new();
    let files: Vec<PathBuf> = if abs.is_dir() {
        walkdir::WalkDir::new(&abs).max_depth(10).into_iter().flatten().filter(|e| e.path().is_file()).filter(|e| !matches!(e.file_name().to_str(), Some("node_modules") | Some(".git"))).map(|e| e.path().to_path_buf()).collect()
    } else { vec![abs.clone()] };
    for f in files {
        if let Ok(c) = std::fs::read_to_string(&f) {
            let n = c.split('\n').count(); total += n;
            per.push(format!("{} : {}", f.strip_prefix(wd).unwrap_or(&f).to_string_lossy(), n));
        }
    }
    ok(format!("Total lines: {}\n{}", total, per.join("\n")))
}

fn disk_usage(args: &Value, wd: &str) -> Value {
    let abs = resolve(wd, args.get("path").and_then(|v| v.as_str()).unwrap_or("."));
    let mut total = 0u64; let mut count = 0usize; let mut top: Vec<(String, u64)> = Vec::new();
    for entry in walkdir::WalkDir::new(&abs).into_iter().flatten() {
        let p = entry.path();
        if p.is_file() { if let Ok(md) = entry.metadata() { total += md.len(); count += 1; top.push((p.strip_prefix(&abs).unwrap_or(p).to_string_lossy().to_string(), md.len())); } }
    }
    top.sort_by(|a, b| b.1.cmp(&a.1));
    let top_str: String = top.iter().take(20).map(|(f, s)| format!("  {}  {}", s, f)).collect::<Vec<_>>().join("\n");
    ok(format!("Total: {} bytes across {} files\nTop 20:\n{}", total, count, top_str))
}

fn find_duplicates(args: &Value, wd: &str) -> Value {
    let abs = resolve(wd, args.get("path").and_then(|v| v.as_str()).unwrap_or("."));
    use std::collections::HashMap;
    let mut hashes: HashMap<String, Vec<String>> = HashMap::new();
    for entry in walkdir::WalkDir::new(&abs).max_depth(10).into_iter().filter_entry(|e| !matches!(e.file_name().to_str(), Some("node_modules") | Some(".git"))).flatten() {
        let p = entry.path();
        if p.is_file() { if let Ok(buf) = std::fs::read(p) {
            use md5::Digest;
            let mut h = md5::Md5::new(); h.update(&buf);
            let digest = format!("{:x}", h.finalize());
            hashes.entry(digest).or_default().push(p.strip_prefix(&abs).unwrap_or(p).to_string_lossy().to_string());
        } }
    }
    let dups: Vec<Vec<String>> = hashes.into_values().filter(|v| v.len() > 1).collect();
    if dups.is_empty() { ok("No duplicates".to_string()) } else { ok(dups.iter().map(|v| v.join("\n")).collect::<Vec<_>>().join("\n---\n")) }
}

fn read_json(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    match std::fs::read_to_string(&abs).and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))) {
        Ok(v) => ok(serde_json::to_string_pretty(&v).unwrap_or_default()),
        Err(e) => err(format!("read_json failed: {}", e)),
    }
}

fn write_json(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    if let Some(parent) = abs.parent() { let _ = std::fs::create_dir_all(parent); }
    let data = args.get("data").cloned().unwrap_or(Value::Null);
    let s = serde_json::to_string_pretty(&data).unwrap_or_default();
    match std::fs::write(&abs, s) { Ok(_) => ok(format!("Wrote JSON -> {}", p)), Err(e) => err(format!("write_json failed: {}", e)) }
}

fn read_csv(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    let sep = args.get("separator").and_then(|v| v.as_str()).unwrap_or(",");
    match std::fs::read_to_string(&abs) {
        Ok(content) => {
            let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
            if lines.is_empty() { return ok("{}".to_string()); }
            let headers: Vec<String> = lines[0].split(sep).map(|s| s.trim().to_string()).collect();
            let rows: Vec<Value> = lines[1..].iter().map(|l| {
                let vals: Vec<&str> = l.split(sep).collect();
                let mut obj = serde_json::Map::new();
                for (i, h) in headers.iter().enumerate() { obj.insert(h.clone(), Value::String(vals.get(i).unwrap_or(&"").trim().to_string())); }
                Value::Object(obj)
            }).collect();
            ok(json!({"headers": headers, "rowCount": rows.len(), "rows": rows}).to_string())
        }
        Err(e) => err(format!("read_csv failed: {}", e)),
    }
}

fn write_csv(args: &Value, wd: &str) -> Value {
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    let sep = args.get("separator").and_then(|v| v.as_str()).unwrap_or(",");
    let rows = args.get("rows").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if rows.is_empty() { return err("rows required".to_string()); }
    let headers: Vec<String> = rows[0].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let mut out = vec![headers.join(sep)];
    for r in &rows {
        let line: Vec<String> = headers.iter().map(|h| r.get(h).and_then(|v| v.as_str()).unwrap_or("").to_string()).collect();
        out.push(line.join(sep));
    }
    if let Some(parent) = abs.parent() { let _ = std::fs::create_dir_all(parent); }
    match std::fs::write(&abs, out.join("\n")) { Ok(_) => ok(format!("Wrote {} rows -> {}", rows.len(), p)), Err(e) => err(format!("write_csv failed: {}", e)) }
}

fn hash_file(args: &Value, wd: &str) -> Value {
    use sha2::Digest;
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let abs = resolve(wd, p);
    let algo = args.get("algo").and_then(|v| v.as_str()).unwrap_or("sha256");
    match std::fs::read(&abs) {
        Ok(buf) => {
            let hex = match algo {
                "md5" => { let mut h = md5::Md5::new(); h.update(&buf); format!("{:x}", h.finalize()) }
                "sha1" => { use sha1::Sha1; let mut h = Sha1::new(); h.update(&buf); format!("{:x}", h.finalize()) }
                _ => { let mut h = sha2::Sha256::new(); h.update(&buf); format!("{:x}", h.finalize()) }
            };
            ok(format!("{}:{}", algo, hex))
        }
        Err(e) => err(format!("hash_file failed: {}", e)),
    }
}

fn diff_text(args: &Value) -> Value {
    let a = args.get("a").and_then(|v| v.as_str()).unwrap_or("").split('\n').collect::<Vec<_>>();
    let b = args.get("b").and_then(|v| v.as_str()).unwrap_or("").split('\n').collect::<Vec<_>>();
    let max = a.len().max(b.len());
    let mut out = Vec::new();
    for i in 0..max {
        if a.get(i) != b.get(i) { out.push(format!("L{}:\n  - {}\n  + {}", i + 1, a.get(i).unwrap_or(&""), b.get(i).unwrap_or(&""))); }
    }
    if out.is_empty() { ok("identical".to_string()) } else { ok(out.join("\n")) }
}

fn base64_encode(args: &Value) -> Value {
    use base64::Engine;
    let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
    ok(base64::engine::general_purpose::STANDARD.encode(text.as_bytes()))
}

fn base64_decode(args: &Value) -> Value {
    use base64::Engine;
    let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
    match base64::engine::general_purpose::STANDARD.decode(text) {
        Ok(b) => ok(String::from_utf8_lossy(&b).to_string()),
        Err(e) => err(format!("base64_decode failed: {}", e)),
    }
}

async fn http_request(args: &Value) -> Value {
    let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("");
    if url.is_empty() { return err("url required".to_string()); }
    let method = args.get("method").and_then(|v| v.as_str()).unwrap_or("GET");
    let client = reqwest::Client::new();
    let mut req = client.request(method.parse().unwrap_or(reqwest::Method::GET), url);
    if let Some(headers) = args.get("headers").and_then(|v| v.as_object()) {
        for (k, v) in headers { if let Some(s) = v.as_str() { req = req.header(k, s); } }
    }
    if let Some(body) = args.get("body") {
        let s = if body.is_string() { body.as_str().unwrap_or("").to_string() } else { body.to_string() };
        req = req.body(s);
    }
    match req.send().await {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            let max_chars = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(20000) as usize;
            let truncated: String = text.chars().take(max_chars).collect();
            ok(format!("HTTP {} {}\n{}", status.as_u16(), status.canonical_reason().unwrap_or(""), truncated))
        }
        Err(e) => err(format!("http_request failed: {}", e)),
    }
}

async fn download_file(args: &Value, wd: &str) -> Value {
    let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("download.bin");
    let abs = resolve(wd, p);
    if let Some(parent) = abs.parent() { let _ = std::fs::create_dir_all(parent); }
    match reqwest::get(url).await {
        Ok(resp) => {
            if !resp.status().is_success() { return err(format!("HTTP {}", resp.status())); }
            match resp.bytes().await {
                Ok(b) => { let len = b.len(); match std::fs::write(&abs, b) { Ok(_) => ok(format!("Downloaded {} bytes -> {}", len, p)), Err(e) => err(format!("write failed: {}", e)) } }
                Err(e) => err(format!("read body failed: {}", e)),
            }
        }
        Err(e) => err(format!("download failed: {}", e)),
    }
}

async fn run_command(args: &Value, wd: &str) -> Value {
    let cmd_str = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
    if cmd_str.is_empty() { return err("command required".to_string()); }
    let timeout_secs = args.get("timeout_secs").and_then(|v| v.as_u64()).unwrap_or(900);
    let result = timeout(Duration::from_secs(timeout_secs), async {
        #[cfg(target_os = "windows")]
        { Command::new("cmd").args(["/C", cmd_str]).current_dir(wd).stdout(Stdio::piped()).stderr(Stdio::piped()).output().await }
        #[cfg(not(target_os = "windows"))]
        { Command::new("sh").args(["-c", cmd_str]).current_dir(wd).stdout(Stdio::piped()).stderr(Stdio::piped()).output().await }
    }).await;
    match result {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            let code = out.status.code().unwrap_or(-1);
            json!({ "stdout": format!("{}{}", stdout, stderr), "exitCode": if code == 0 { 0 } else { 1 } })
        }
        Ok(Err(e)) => err(format!("run_command failed: {}", e)),
        Err(_) => err(format!("Command timed out after {}s", timeout_secs)),
    }
}

async fn run_background(args: &Value, wd: &str) -> Value {
    let cmd_str = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
    if cmd_str.is_empty() { return err("command required".to_string()); }
    #[cfg(target_os = "windows")]
    {
        match Command::new("cmd").args(["/C", "start", "", cmd_str]).current_dir(wd).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(child) => ok(format!("Started background PID {} : {}", child.id().unwrap_or(0), cmd_str)),
            Err(e) => err(format!("spawn failed: {}", e)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        match Command::new("sh").args(["-c", cmd_str]).current_dir(wd).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(child) => ok(format!("Started background PID {} : {}", child.id().unwrap_or(0), cmd_str)),
            Err(e) => err(format!("spawn failed: {}", e)),
        }
    }
}

fn kill_process(args: &Value) -> Value {
    let pid = args.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if pid == 0 { return err("pid required".to_string()); }
    #[cfg(target_os = "windows")]
    {
        match std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output() {
            Ok(o) if o.status.success() => ok(format!("Killed PID {} (tree)", pid)),
            Ok(o) => err(format!("taskkill failed: {}", String::from_utf8_lossy(&o.stderr))),
            Err(e) => err(format!("taskkill error: {}", e)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        match std::process::Command::new("kill").args(["-9", &pid.to_string()]).output() {
            Ok(_) => ok(format!("Killed PID {}", pid)),
            Err(e) => err(format!("kill error: {}", e)),
        }
    }
}

async fn list_processes() -> Value {
    #[cfg(target_os = "windows")]
    {
        match Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().await {
            Ok(o) => ok(String::from_utf8_lossy(&o.stdout).to_string()),
            Err(e) => err(format!("tasklist failed: {}", e)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        match Command::new("ps").args(["aux"]).output().await {
            Ok(o) => ok(String::from_utf8_lossy(&o.stdout).to_string()),
            Err(e) => err(format!("ps failed: {}", e)),
        }
    }
}

fn system_info(wd: &str) -> Value {
    let os_info = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let hostname = hostname::get().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|_| "unknown".to_string());
    ok(json!({
        "platform": os_info,
        "arch": arch,
        "hostname": hostname,
        "workDir": wd,
        "rustVersion": option_env!("RUSTC_VERSION").unwrap_or("unknown")
    }).to_string())
}

async fn screenshot_url(args: &Value, wd: &str) -> Value {
    let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("screenshot.png");
    if url.is_empty() { return err("url required".to_string()); }
    let abs = resolve(wd, p);
    if let Some(parent) = abs.parent() { let _ = std::fs::create_dir_all(parent); }
    // Use a headless Chrome/Edge if available
    #[cfg(target_os = "windows")]
    {
        let edge = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let browser = if Path::new(edge).exists() { edge } else if Path::new(chrome).exists() { chrome } else { return err("No Chrome/Edge found for screenshot".to_string()); };
        let abs_str = abs.to_string_lossy().to_string();
        match Command::new(browser).arg("--headless=new").arg("--disable-gpu").arg(format!("--screenshot={}", abs_str)).arg(url).output().await {
            Ok(o) if o.status.success() => ok(format!("Screenshot saved -> {}", p)),
            Ok(o) => err(format!("screenshot failed: {}", String::from_utf8_lossy(&o.stderr))),
            Err(e) => err(format!("screenshot error: {}", e)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (url, abs);
        err("screenshot_url not implemented on this platform".to_string())
    }
}

async fn zip_dir(args: &Value, wd: &str) -> Value {
    let src = resolve(wd, args.get("path").and_then(|v| v.as_str()).unwrap_or(""));
    let out = resolve(wd, args.get("out").and_then(|v| v.as_str()).unwrap_or(&format!("{}.zip", src.display())));
    let src_str = src.to_string_lossy().to_string();
    let out_str = out.to_string_lossy().to_string();
    #[cfg(target_os = "windows")]
    {
        let ps = format!("Compress-Archive -Path '{}'\\* -DestinationPath '{}' -Force", src_str.replace('\'', "''"), out_str.replace('\'', "''"));
        match Command::new("powershell").arg("-NoProfile").arg("-Command").arg(&ps).output().await {
            Ok(o) if o.status.success() => ok(format!("Zipped -> {}", out_str)),
            Ok(o) => err(format!("zip failed: {}", String::from_utf8_lossy(&o.stderr))),
            Err(e) => err(format!("zip error: {}", e)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (src_str, out_str);
        err("zip not implemented on this platform".to_string())
    }
}

async fn unzip_dir(args: &Value, wd: &str) -> Value {
    let src = resolve(wd, args.get("path").and_then(|v| v.as_str()).unwrap_or(""));
    let dst = resolve(wd, args.get("out").and_then(|v| v.as_str()).unwrap_or(&format!("{}_extracted", src.display())));
    let _ = std::fs::create_dir_all(&dst);
    let src_str = src.to_string_lossy().to_string();
    let dst_str = dst.to_string_lossy().to_string();
    #[cfg(target_os = "windows")]
    {
        let ps = format!("Expand-Archive -Path '{}' -DestinationPath '{}' -Force", src_str.replace('\'', "''"), dst_str.replace('\'', "''"));
        match Command::new("powershell").arg("-NoProfile").arg("-Command").arg(&ps).output().await {
            Ok(o) if o.status.success() => ok(format!("Unzipped -> {}", dst_str)),
            Ok(o) => err(format!("unzip failed: {}", String::from_utf8_lossy(&o.stderr))),
            Err(e) => err(format!("unzip error: {}", e)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (src_str, dst_str);
        err("unzip not implemented on this platform".to_string())
    }
}

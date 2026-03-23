/// Session Reader: reads Claude Code JSONL files and formats as HTML for the frontend.
///
/// Architecture:
/// - Maintains read position per session (bytes read so far)
/// - Reads new JSONL lines incrementally
/// - Formats as HTML with CSS classes (no ANSI codes)
/// - Returns only NEW content (delta) for efficient updates

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

// ── Types ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct SessionInfo {
    pub session_id: String,
    pub pid: u32,
    pub cwd: String,
    pub project_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub name: String,
    pub directory: String,
    pub is_claude: bool,
    pub claude_status: String,
    pub pid: u32,
    pub terminal_group: u32,
    pub output_len: usize,
    pub has_new_content: bool,
}

/// State held in memory for all sessions
pub struct ReaderState {
    pub positions: HashMap<String, u64>,
    pub outputs: HashMap<String, String>,
    pub files: HashMap<String, PathBuf>,
    pub infos: HashMap<String, SessionInfo>,
}

impl ReaderState {
    pub fn new() -> Self {
        Self {
            positions: HashMap::new(),
            outputs: HashMap::new(),
            files: HashMap::new(),
            infos: HashMap::new(),
        }
    }
}

// ── Session Discovery ──────────────────────────────────────────────────────

/// Get all running PIDs in one call (hidden, no window)
fn get_running_pids() -> std::collections::HashSet<u32> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("tasklist")
            .args(["/NH", "/FO", "CSV"])
            .creation_flags(0x08000000)
            .output();
        match output {
            Ok(o) => String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|line| {
                    let parts: Vec<&str> = line.split(',').collect();
                    parts.get(1).and_then(|p| p.trim_matches('"').parse::<u32>().ok())
                })
                .collect(),
            Err(_) => std::collections::HashSet::new(),
        }
    }
    #[cfg(not(windows))]
    { std::collections::HashSet::new() }
}

/// Discover all active Claude sessions
pub fn discover_sessions() -> Vec<SessionInfo> {
    let home = match std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        Ok(h) => h,
        Err(_) => return vec![],
    };

    let running_pids = get_running_pids();
    let sessions_dir = PathBuf::from(&home).join(".claude").join("sessions");
    let mut results = Vec::new();

    if let Ok(entries) = std::fs::read_dir(&sessions_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map(|e| e == "json").unwrap_or(false) {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    if let Ok(val) = serde_json::from_str::<Value>(&content) {
                        let pid = val.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        let session_id = val.get("sessionId").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let cwd = val.get("cwd").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let project_name = cwd.replace('\\', "/").split('/').filter(|s| !s.is_empty())
                            .last().unwrap_or("").to_string();

                        if !session_id.is_empty() && running_pids.contains(&pid) {
                            results.push(SessionInfo { session_id, pid, cwd, project_name });
                        }
                    }
                }
            }
        }
    }
    results
}

/// Read the last user prompt from a JSONL file (for display name)
pub fn get_last_user_prompt(session_id: &str) -> Option<String> {
    let path = find_jsonl(session_id)?;
    let content = std::fs::read_to_string(&path).ok()?;

    let mut last_prompt = None;
    for line in content.lines().rev() {
        if let Ok(val) = serde_json::from_str::<Value>(line) {
            if val.get("type").and_then(|v| v.as_str()) == Some("user") {
                if let Some(Value::String(text)) = val.get("message").and_then(|m| m.get("content")) {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        // Take first 60 chars
                        let short = if trimmed.len() > 60 {
                            format!("{}...", &trimmed[..57])
                        } else {
                            trimmed.to_string()
                        };
                        last_prompt = Some(short);
                        break;
                    }
                }
            }
        }
    }
    last_prompt
}

/// Find the JSONL file for a session
pub fn find_jsonl(session_id: &str) -> Option<PathBuf> {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok()?;
    let projects_dir = PathBuf::from(&home).join(".claude").join("projects");

    if let Ok(entries) = std::fs::read_dir(&projects_dir) {
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let jsonl = entry.path().join(format!("{}.jsonl", session_id));
                if jsonl.exists() { return Some(jsonl); }
            }
        }
    }
    None
}

// ── Delta Reading ──────────────────────────────────────────────────────────

/// Read new lines from JSONL, format as HTML, return (html_delta, new_position)
pub fn read_delta(path: &PathBuf, position: u64) -> Result<(String, u64), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("Open: {}", e))?;
    let file_len = file.metadata().map_err(|e| format!("Meta: {}", e))?.len();

    if file_len <= position {
        return Ok((String::new(), position));
    }

    // First read: skip to last 1MB for large files (JSONL lines can be very long)
    if position == 0 && file_len > 1_000_000 {
        file.seek(SeekFrom::Start(file_len - 1_000_000)).map_err(|e| format!("Seek: {}", e))?;
        let mut buf = [0u8; 1];
        loop {
            if file.read(&mut buf).unwrap_or(0) == 0 { break; }
            if buf[0] == b'\n' { break; }
        }
    } else {
        file.seek(SeekFrom::Start(position)).map_err(|e| format!("Seek: {}", e))?;
    }

    let mut raw = String::new();
    file.read_to_string(&mut raw).map_err(|e| format!("Read: {}", e))?;

    let mut html = String::new();

    for line in raw.lines() {
        if line.trim().is_empty() { continue; }
        let val: Value = match serde_json::from_str(line) { Ok(v) => v, Err(_) => continue };
        let msg_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if matches!(msg_type, "file-history-snapshot" | "queue-operation" | "progress") { continue; }

        let message = match val.get("message") { Some(m) => m, None => continue };
        let role = message.get("role").and_then(|v| v.as_str()).unwrap_or("");

        match role {
            "user" => format_user(message.get("content"), &mut html),
            "assistant" => format_assistant(message.get("content"), &mut html),
            _ => {}
        }
    }

    Ok((html, file_len))
}

// ── HTML Formatting ────────────────────────────────────────────────────────

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn format_user(content: Option<&Value>, out: &mut String) {
    match content {
        Some(Value::String(text)) => {
            out.push_str(&format!(
                "<div class=\"user-prompt\"><span class=\"prompt-icon\">❯</span> {}</div>\n",
                escape_html(text)
            ));
        }
        Some(Value::Array(blocks)) => {
            for block in blocks {
                if block.get("type").and_then(|v| v.as_str()) == Some("tool_result") {
                    let text = extract_text(block.get("content"));
                    if !text.is_empty() {
                        let is_error = block.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false);
                        let class = if is_error { "tool-error" } else { "tool-result" };
                        let lines: Vec<&str> = text.lines().collect();
                        let show = lines.len().min(25);
                        let mut result = String::new();
                        for l in &lines[..show] {
                            result.push_str(&escape_html(l));
                            result.push('\n');
                        }
                        if lines.len() > 25 {
                            result.push_str(&format!("... ({} more lines)\n", lines.len() - 25));
                        }
                        out.push_str(&format!("<pre class=\"{}\">{}</pre>\n", class, result.trim_end()));
                    }
                }
            }
        }
        _ => {}
    }
}

fn format_assistant(content: Option<&Value>, out: &mut String) {
    let blocks = match content { Some(Value::Array(b)) => b, _ => return };

    for block in blocks {
        let bt = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match bt {
            "text" => {
                let text = block.get("text").and_then(|v| v.as_str()).unwrap_or("");
                if !text.is_empty() {
                    out.push_str(&format!("<div class=\"assistant-text\">{}</div>\n", escape_html(text)));
                }
            }
            "tool_use" => {
                let name = block.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                let input = block.get("input").unwrap_or(&Value::Null);

                let detail = match name {
                    "Bash" => {
                        let desc = input.get("description").and_then(|v| v.as_str()).unwrap_or("");
                        let cmd = input.get("command").and_then(|v| v.as_str()).unwrap_or("");
                        let header = if desc.is_empty() { name.to_string() } else { format!("{} ({})", name, desc) };
                        let body = if cmd.is_empty() { String::new() }
                            else { format!("<pre class=\"tool-cmd\">$ {}</pre>", escape_html(cmd)) };
                        (header, body)
                    }
                    "Read" | "Edit" | "Write" => {
                        let path = input.get("file_path").and_then(|v| v.as_str()).unwrap_or("");
                        (format!("{} {}", name, shorten_path(path)), String::new())
                    }
                    "Grep" => {
                        let pat = input.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
                        (format!("{} /{}/", name, pat), String::new())
                    }
                    "Glob" => {
                        let pat = input.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
                        (format!("{} {}", name, pat), String::new())
                    }
                    "Agent" => {
                        let desc = input.get("description").and_then(|v| v.as_str()).unwrap_or("");
                        (format!("{} {}", name, desc), String::new())
                    }
                    _ => (name.to_string(), String::new()),
                };

                out.push_str(&format!(
                    "<div class=\"tool-header\"><span class=\"tool-icon\">⏵</span> {}</div>\n{}\n",
                    escape_html(&detail.0), detail.1
                ));
            }
            "thinking" => {} // skip
            _ => {}
        }
    }
}

fn extract_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr.iter()
            .filter_map(|v| v.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<&str>>().join(""),
        _ => String::new(),
    }
}

fn shorten_path(path: &str) -> String {
    let n = path.replace('\\', "/");
    let parts: Vec<&str> = n.split('/').collect();
    if parts.len() > 3 { format!(".../{}", parts[parts.len()-3..].join("/")) } else { n }
}

/// Detect session status from the last few JSONL entries.
/// Returns: "idle", "busy", "waiting" (for user input/permission)
pub fn detect_status(session_id: &str) -> String {
    let path = match find_jsonl(session_id) {
        Some(p) => p,
        None => return "idle".to_string(),
    };

    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(_) => return "idle".to_string(),
    };

    // Check the last few lines for status indicators
    let mut last_role = "";
    let mut _last_type = "";
    let mut has_tool_use_without_result = false;

    for line in content.lines().rev().take(20) {
        if let Ok(val) = serde_json::from_str::<Value>(line) {
            let msg_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");

            // Check for explicit status types
            if msg_type == "input_request" || msg_type == "permission_request" {
                return "waiting".to_string();
            }

            if let Some(message) = val.get("message") {
                let role = message.get("role").and_then(|v| v.as_str()).unwrap_or("");
                if last_role.is_empty() {
                    last_role = match role {
                        "assistant" => "assistant",
                        "user" => "user",
                        _ => "",
                    };
                    _last_type = if msg_type.is_empty() { "" } else { "has_type" };
                }

                // If last message is assistant with a tool_use, it's likely busy or waiting
                if role == "assistant" {
                    if let Some(Value::Array(blocks)) = message.get("content") {
                        for block in blocks {
                            let bt = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                            if bt == "tool_use" {
                                has_tool_use_without_result = true;
                            }
                        }
                    }
                    // If assistant sent text ending with "?" it might be asking a question
                    if let Some(Value::Array(blocks)) = message.get("content") {
                        for block in blocks {
                            if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                                let text = block.get("text").and_then(|v| v.as_str()).unwrap_or("");
                                if text.trim().ends_with('?') {
                                    return "waiting".to_string();
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if has_tool_use_without_result {
        "busy".to_string()
    } else if last_role == "assistant" {
        "idle".to_string()
    } else {
        "idle".to_string()
    }
}

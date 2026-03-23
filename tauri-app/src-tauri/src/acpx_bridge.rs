/// acpx Bridge: Communicates with coding agents via the Agent Client Protocol (ACP)
/// through the acpx CLI. Supports Claude, Codex, Gemini, Cursor, Copilot, etc.
///
/// This replaces direct JSONL reading with structured ACP messages.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

// ── Types ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcpSession {
    pub name: String,
    pub agent: String,          // claude, codex, gemini, etc.
    pub directory: String,
    pub status: String,         // running, idle, dead, closed
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcpEvent {
    #[serde(rename = "type")]
    pub event_type: String,     // thinking, text, tool_call, done, error
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub output: String,
    #[serde(rename = "sessionId", default)]
    pub session_id: String,
}

/// State for tracking acpx sessions
pub struct AcpxState {
    pub sessions: HashMap<String, AcpSession>,
    pub outputs: HashMap<String, String>,       // HTML output per session name
    pub event_buffers: HashMap<String, Vec<AcpEvent>>,
}

impl AcpxState {
    pub fn new() -> Self {
        Self {
            sessions: HashMap::new(),
            outputs: HashMap::new(),
            event_buffers: HashMap::new(),
        }
    }
}

// ── acpx CLI wrappers ──────────────────────────────────────────────────────

/// List all acpx sessions for a given agent
pub fn list_sessions(agent: &str) -> Vec<AcpSession> {
    let output = run_acpx(&["--format", "json", agent, "sessions", "list"]);
    match output {
        Ok(stdout) => {
            // Try parsing as JSON array
            if let Ok(sessions) = serde_json::from_str::<Vec<AcpSession>>(&stdout) {
                return sessions;
            }
            // Try parsing line by line (NDJSON)
            stdout.lines()
                .filter_map(|line| serde_json::from_str::<AcpSession>(line).ok())
                .collect()
        }
        Err(_) => vec![],
    }
}

/// Get status of a specific session
pub fn get_status(agent: &str, session_name: &str) -> Option<AcpSession> {
    let output = run_acpx(&["--format", "json", agent, "-s", session_name, "status"]);
    match output {
        Ok(stdout) => serde_json::from_str(&stdout).ok(),
        Err(_) => None,
    }
}

/// Create a new session
pub fn create_session(agent: &str, session_name: &str, cwd: &str) -> Result<String, String> {
    let args = if session_name.is_empty() {
        vec!["--cwd", cwd, agent, "sessions", "new"]
    } else {
        vec!["--cwd", cwd, agent, "sessions", "new", "--name", session_name]
    };
    run_acpx(&args)
}

/// Ensure a session exists (idempotent)
pub fn ensure_session(agent: &str, session_name: &str, cwd: &str) -> Result<String, String> {
    let args = if session_name.is_empty() {
        vec!["--cwd", cwd, agent, "sessions", "ensure"]
    } else {
        vec!["--cwd", cwd, agent, "sessions", "ensure", "--name", session_name]
    };
    run_acpx(&args)
}

/// Send a prompt to a session (fire-and-forget with --no-wait)
pub fn send_prompt_nowait(agent: &str, session_name: &str, prompt: &str) -> Result<(), String> {
    let args = vec![
        "--approve-all", "--no-wait",
        agent, "-s", session_name, prompt,
    ];
    run_acpx(&args)?;
    Ok(())
}

/// Send a prompt and stream JSON events (blocking, returns all events)
pub fn send_prompt_json(agent: &str, session_name: &str, prompt: &str, cwd: &str) -> Result<Vec<AcpEvent>, String> {
    let args = vec![
        "--format", "json", "--approve-all",
        "--cwd", cwd,
        agent, "-s", session_name, prompt,
    ];
    let stdout = run_acpx(&args)?;

    let events: Vec<AcpEvent> = stdout.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();

    Ok(events)
}

/// Close a session
pub fn close_session(agent: &str, session_name: &str) -> Result<(), String> {
    run_acpx(&[agent, "-s", session_name, "sessions", "close"])?;
    Ok(())
}

// ── HTML rendering of ACP events ───────────────────────────────────────────

/// Convert ACP events to HTML (same CSS classes as session_reader)
pub fn events_to_html(events: &[AcpEvent]) -> String {
    let mut html = String::new();

    for event in events {
        match event.event_type.as_str() {
            "thinking" => {
                // Skip thinking blocks (same as session_reader)
            }
            "text" => {
                if !event.text.is_empty() {
                    html.push_str(&format!(
                        "<div class=\"assistant-text\">{}</div>\n",
                        escape_html(&event.text)
                    ));
                }
            }
            "tool_call" => {
                let status_badge = match event.status.as_str() {
                    "running" => " <span style=\"color:#fbbf24\">(running)</span>",
                    "completed" => " <span style=\"color:#34d399\">(done)</span>",
                    "failed" => " <span style=\"color:#f87171\">(failed)</span>",
                    _ => "",
                };
                html.push_str(&format!(
                    "<div class=\"tool-header\"><span class=\"tool-icon\">⏵</span> {}{}</div>\n",
                    escape_html(&event.title), status_badge
                ));
                if !event.output.is_empty() {
                    let lines: Vec<&str> = event.output.lines().collect();
                    let show = lines.len().min(25);
                    let mut result = String::new();
                    for l in &lines[..show] {
                        result.push_str(&escape_html(l));
                        result.push('\n');
                    }
                    if lines.len() > 25 {
                        result.push_str(&format!("... ({} more lines)\n", lines.len() - 25));
                    }
                    html.push_str(&format!("<pre class=\"tool-result\">{}</pre>\n", result.trim_end()));
                }
            }
            "user_prompt" => {
                html.push_str(&format!(
                    "<div class=\"user-prompt\"><span class=\"prompt-icon\">❯</span> {}</div>\n",
                    escape_html(&event.text)
                ));
            }
            "done" | "end_turn" => {
                // Turn boundary — add a subtle separator
                html.push_str("<div style=\"border-top:1px solid rgba(255,255,255,0.05);margin:12px 0\"></div>\n");
            }
            "error" => {
                html.push_str(&format!(
                    "<pre class=\"tool-error\">{}</pre>\n",
                    escape_html(&event.text)
                ));
            }
            _ => {
                // Unknown event type — render as dimmed text
                if !event.text.is_empty() {
                    html.push_str(&format!(
                        "<div style=\"color:#6b7280;font-size:11px\">[{}] {}</div>\n",
                        escape_html(&event.event_type), escape_html(&event.text)
                    ));
                }
            }
        }
    }

    html
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ── Helper ─────────────────────────────────────────────────────────────────

/// Run an acpx command and return stdout
fn run_acpx(args: &[&str]) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("acpx")
            .args(args)
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .output()
            .map_err(|e| format!("acpx: {}", e))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("acpx failed: {}", stderr));
        }

        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    #[cfg(not(windows))]
    {
        let output = std::process::Command::new("acpx")
            .args(args)
            .output()
            .map_err(|e| format!("acpx: {}", e))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("acpx failed: {}", stderr));
        }

        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

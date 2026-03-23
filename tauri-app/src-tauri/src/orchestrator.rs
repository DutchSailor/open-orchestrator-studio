/// Orchestrator: uses a local AI model (Ollama / Qwen 2.5 7B) to coordinate Claude Code sessions.
///
/// Architecture:
/// - Polls session state every N seconds
/// - Sends state summary to local model
/// - Model responds with a JSON action (send_prompt, wait, etc.)
/// - Executes the action

use serde::{Deserialize, Serialize};

// ── Types ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchestratorConfig {
    pub enabled: bool,
    pub endpoint: String,      // e.g. "http://localhost:11434"
    pub model: String,         // e.g. "qwen2.5:7b"
    pub interval_secs: u64,    // polling interval
    pub goal: String,          // user's high-level goal
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://localhost:11434".to_string(),
            model: String::new(),
            interval_secs: 10,
            goal: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub id: String,
    pub name: String,
    pub directory: String,
    pub status: String,
    pub last_output_lines: Vec<String>,
    pub html_output: String,  // raw HTML for mirror display
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchestratorAction {
    pub action: String,           // "send_prompt" | "wait" | "done"
    #[serde(default)]
    pub session_id: String,       // target session (for send_prompt)
    #[serde(default)]
    pub prompt: String,           // prompt text (for send_prompt)
    #[serde(default)]
    pub reason: String,           // explanation
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchestratorStatus {
    pub running: bool,
    pub last_action: Option<OrchestratorAction>,
    pub last_error: Option<String>,
    pub cycle_count: u64,
}

// ── Ollama API types ───────────────────────────────────────────────────────

#[derive(Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<ChatMessage>,
    stream: bool,
    format: serde_json::Value,
}

#[derive(Serialize, Deserialize, Clone)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Deserialize)]
struct ChatResponse {
    message: Option<ChatMessage>,
}

// ── Core Logic ─────────────────────────────────────────────────────────────

/// Check if Ollama is reachable and list available models
pub async fn check_ollama(endpoint: &str) -> Result<Vec<String>, String> {
    let url = format!("{}/api/tags", endpoint);
    let resp = reqwest::get(&url)
        .await
        .map_err(|e| format!("Cannot reach Ollama at {}: {}", endpoint, e))?;

    let body: serde_json::Value = resp.json()
        .await
        .map_err(|e| format!("Invalid response: {}", e))?;

    let models = body.get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    Ok(models)
}

/// Build the system prompt for the orchestrator
fn build_system_prompt(goal: &str) -> String {
    format!(
r#"You are an orchestrator managing multiple Claude Code sessions. Your job is to coordinate them toward the user's goal.

USER'S GOAL: {goal}

You will receive a snapshot of all active sessions. Based on the current state, decide what to do next.

Respond with ONLY a JSON object (no markdown, no explanation outside JSON):
{{
  "action": "send_prompt" | "wait" | "done",
  "session_id": "target session ID (only for send_prompt)",
  "prompt": "the prompt to send (only for send_prompt)",
  "reason": "brief explanation of your decision"
}}

Rules:
- Only send prompts to sessions with status "idle"
- If all sessions are busy, respond with "wait"
- If the goal is achieved, respond with "done"
- Keep prompts clear and specific
- Coordinate work so sessions don't duplicate effort
- If a session had an error, adjust your approach"#
    )
}

/// Build a user message describing current session state
fn build_state_message(sessions: &[SessionSnapshot]) -> String {
    if sessions.is_empty() {
        return "No active sessions. Respond with \"wait\".".to_string();
    }

    let mut msg = String::from("Current sessions:\n\n");
    for s in sessions {
        msg.push_str(&format!("SESSION: {} (id: {})\n", s.name, s.id));
        msg.push_str(&format!("  Directory: {}\n", s.directory));
        msg.push_str(&format!("  Status: {}\n", s.status));
        if !s.last_output_lines.is_empty() {
            msg.push_str("  Recent output:\n");
            for line in &s.last_output_lines {
                msg.push_str(&format!("    {}\n", line));
            }
        }
        msg.push('\n');
    }
    msg.push_str("What should happen next?");
    msg
}

/// Call the local model and get an action
pub async fn get_next_action(
    config: &OrchestratorConfig,
    sessions: &[SessionSnapshot],
) -> Result<OrchestratorAction, String> {
    let client = reqwest::Client::new();
    let url = format!("{}/api/chat", config.endpoint);

    let system_prompt = build_system_prompt(&config.goal);
    let state_message = build_state_message(sessions);

    let request = ChatRequest {
        model: config.model.clone(),
        messages: vec![
            ChatMessage { role: "system".to_string(), content: system_prompt },
            ChatMessage { role: "user".to_string(), content: state_message },
        ],
        stream: false,
        format: serde_json::json!("json"),
    };

    let resp = client
        .post(&url)
        .json(&request)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("Ollama request failed: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("Ollama returned {}: {}", status, body));
    }

    let chat_resp: ChatResponse = resp.json()
        .await
        .map_err(|e| format!("Parse response: {}", e))?;

    let content = chat_resp.message
        .map(|m| m.content)
        .unwrap_or_default();

    // Parse the JSON action from the model's response
    let action: OrchestratorAction = serde_json::from_str(&content)
        .map_err(|e| format!("Model returned invalid JSON: {} — raw: {}", e, content))?;

    Ok(action)
}

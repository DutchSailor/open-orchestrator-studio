mod acpx_bridge;
mod orchestrator;
mod session_reader;

use orchestrator::{OrchestratorConfig, OrchestratorStatus};
use session_reader::{ReaderState, SessionSummary};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{Emitter, State};

// ── Types ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionConfig {
    pub id: String,
    pub name: String,
    pub directory: String,
    pub prompt: String,
    pub allowed_tools: String,
    pub max_turns: u32,
}

// ── State ──────────────────────────────────────────────────────────────────

struct AppState {
    reader: std::sync::Mutex<ReaderState>,
    orchestrator_config: std::sync::Mutex<OrchestratorConfig>,
    orchestrator_status: std::sync::Mutex<OrchestratorStatus>,
}

// ── Commands ───────────────────────────────────────────────────────────────

/// Get the full accumulated HTML output for a session
#[tauri::command]
fn get_session_output(state: State<'_, Arc<AppState>>, session_id: String) -> Result<String, String> {
    let reader = state.reader.lock().map_err(|e| format!("Lock: {}", e))?;
    Ok(reader.outputs.get(&session_id).cloned().unwrap_or_default())
}

/// Send a prompt to an existing Claude session via `claude -p --resume <session_id>`
#[tauri::command]
async fn send_prompt(state: State<'_, Arc<AppState>>, session_id: String, prompt: String, _cwd: String) -> Result<(), String> {
    // Find the cwd for this session
    let cwd = {
        let reader = state.reader.lock().map_err(|e| format!("Lock: {}", e))?;
        reader.infos.get(&session_id).map(|i| i.cwd.clone())
    };
    let cwd = cwd.unwrap_or_else(|| ".".to_string());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("claude")
            .args(["-p", &prompt, "--resume", &session_id, "--output-format", "stream-json"])
            .current_dir(&cwd)
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .spawn()
            .map_err(|e| format!("Failed to send prompt: {}", e))?;
    }
    #[cfg(not(windows))]
    {
        tokio::process::Command::new("claude")
            .args(["-p", &prompt, "--resume", &session_id, "--output-format", "stream-json"])
            .current_dir(&cwd)
            .spawn()
            .map_err(|e| format!("Failed to send prompt: {}", e))?;
    }
    Ok(())
}

/// Write text + Enter to a console process.
/// Strategy: Try WriteConsoleInput first, fall back to PowerShell SendKeys.
#[cfg(windows)]
fn send_to_console(pid: u32, text: &str) -> Result<(), String> {
    // Try direct console input first
    match send_via_console_input(pid, text) {
        Ok(()) => return Ok(()),
        Err(e) => {
            eprintln!("WriteConsoleInput failed ({}), trying PowerShell fallback", e);
        }
    }

    // Fallback: use PowerShell to find the window and send keystrokes
    send_via_powershell(pid, text)
}

/// Direct console input via AttachConsole + WriteConsoleInputW
#[cfg(windows)]
fn send_via_console_input(pid: u32, text: &str) -> Result<(), String> {
    use windows::Win32::System::Console::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    use std::sync::Mutex;
    static CONSOLE_LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    let _guard = CONSOLE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|e| format!("Console lock: {}", e))?;

    unsafe {
        let _ = FreeConsole();
        AttachConsole(pid).map_err(|e| format!("AttachConsole({}): {}", pid, e))?;

        let handle = GetStdHandle(STD_INPUT_HANDLE)
            .map_err(|e| format!("GetStdHandle: {}", e))?;

        let mut records: Vec<INPUT_RECORD> = Vec::new();

        for ch in text.encode_utf16() {
            let mut rec = INPUT_RECORD::default();
            rec.EventType = KEY_EVENT as u16;
            rec.Event.KeyEvent.bKeyDown = true.into();
            rec.Event.KeyEvent.wRepeatCount = 1;
            rec.Event.KeyEvent.uChar.UnicodeChar = ch;
            records.push(rec);

            let mut rec_up = INPUT_RECORD::default();
            rec_up.EventType = KEY_EVENT as u16;
            rec_up.Event.KeyEvent.bKeyDown = false.into();
            rec_up.Event.KeyEvent.wRepeatCount = 1;
            rec_up.Event.KeyEvent.uChar.UnicodeChar = ch;
            records.push(rec_up);
        }

        // Enter key
        let mut enter_down = INPUT_RECORD::default();
        enter_down.EventType = KEY_EVENT as u16;
        enter_down.Event.KeyEvent.bKeyDown = true.into();
        enter_down.Event.KeyEvent.wRepeatCount = 1;
        enter_down.Event.KeyEvent.wVirtualKeyCode = VK_RETURN.0;
        enter_down.Event.KeyEvent.wVirtualScanCode = 0x1C;
        enter_down.Event.KeyEvent.uChar.UnicodeChar = 0x0D;
        records.push(enter_down);

        let mut enter_up = INPUT_RECORD::default();
        enter_up.EventType = KEY_EVENT as u16;
        enter_up.Event.KeyEvent.bKeyDown = false.into();
        enter_up.Event.KeyEvent.wRepeatCount = 1;
        enter_up.Event.KeyEvent.wVirtualKeyCode = VK_RETURN.0;
        enter_up.Event.KeyEvent.wVirtualScanCode = 0x1C;
        enter_up.Event.KeyEvent.uChar.UnicodeChar = 0x0D;
        records.push(enter_up);

        let mut written = 0u32;
        WriteConsoleInputW(handle, &records, &mut written)
            .map_err(|e| format!("WriteConsoleInputW: {}", e))?;

        let _ = FreeConsole();
    }

    Ok(())
}

/// Fallback: use PowerShell to find the parent conhost/terminal and send keystrokes
#[cfg(windows)]
fn send_via_powershell(pid: u32, text: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    // Escape text for PowerShell string (single quotes)
    let escaped = text.replace('\'', "''");
    let ps_script = format!(
        r#"
Add-Type -AssemblyName System.Windows.Forms

# Find the parent conhost window for the given PID
$proc = Get-Process -Id {pid} -ErrorAction SilentlyContinue
if (-not $proc) {{ Write-Error "Process {pid} not found"; exit 1 }}

# Walk up process tree to find the terminal window
$current = $proc
$hwnd = $null
for ($i = 0; $i -lt 10; $i++) {{
    if ($current.MainWindowHandle -ne 0) {{
        $hwnd = $current.MainWindowHandle
        break
    }}
    try {{
        $parentId = (Get-CimInstance Win32_Process -Filter "ProcessId=$($current.Id)").ParentProcessId
        $current = Get-Process -Id $parentId -ErrorAction Stop
    }} catch {{ break }}
}}

if (-not $hwnd) {{ Write-Error "No window found for PID {pid}"; exit 1 }}

# Bring window to front and send keys
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class Win32 {{
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
}}
"@
[Win32]::ShowWindow($hwnd, 9)  # SW_RESTORE
Start-Sleep -Milliseconds 100
[Win32]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 200

# Send the text followed by Enter
[System.Windows.Forms.SendKeys]::SendWait('{escaped}')
Start-Sleep -Milliseconds 50
[System.Windows.Forms.SendKeys]::SendWait('{{ENTER}}')
"#
    );

    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| format!("PowerShell: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("PowerShell SendKeys failed: {}", stderr));
    }

    Ok(())
}

/// Write text + newline to a Linux terminal process via /proc/<pid>/fd/0
#[cfg(not(windows))]
fn send_to_terminal_linux(pid: u32, text: &str) -> Result<(), String> {
    use std::fs::OpenOptions;
    use std::io::Write;

    // Open the stdin fd of the target process
    let fd_path = format!("/proc/{}/fd/0", pid);
    let mut file = OpenOptions::new()
        .write(true)
        .open(&fd_path)
        .map_err(|e| format!("Open {}: {}", fd_path, e))?;

    // Write prompt text followed by newline
    file.write_all(text.as_bytes())
        .map_err(|e| format!("Write to {}: {}", fd_path, e))?;
    file.write_all(b"\n")
        .map_err(|e| format!("Write newline: {}", e))?;
    file.flush()
        .map_err(|e| format!("Flush: {}", e))?;

    Ok(())
}

// ── Save State Commands ───────────────────────────────────────────────────

/// Open a native Save File dialog via PowerShell and return the chosen path
#[tauri::command]
async fn pick_save_path() -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ps_script = r#"
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.SaveFileDialog
$dlg.Filter = "JSON files (*.json)|*.json"
$dlg.Title = "Save Session State"
$dlg.DefaultExt = "json"
if ($dlg.ShowDialog() -eq 'OK') { $dlg.FileName }
"#;
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps_script])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .output()
            .map_err(|e| format!("PowerShell: {}", e))?;

        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if path.is_empty() {
            return Err("Cancelled".to_string());
        }
        Ok(path)
    }
    #[cfg(not(windows))]
    {
        Err("Save dialog not implemented for this platform".to_string())
    }
}

/// Serialize the full app state (sessions, outputs, orchestrator config) to a JSON file
#[tauri::command]
fn save_state_as(state: State<'_, Arc<AppState>>, path: String) -> Result<(), String> {
    let reader = state.reader.lock().map_err(|e| format!("Lock reader: {}", e))?;
    let config = state.orchestrator_config.lock().map_err(|e| format!("Lock config: {}", e))?;

    let snapshot = serde_json::json!({
        "sessions": reader.infos.values().map(|info| {
            serde_json::json!({
                "session_id": info.session_id,
                "pid": info.pid,
                "cwd": info.cwd,
                "project_name": info.project_name,
                "output": reader.outputs.get(&info.session_id).cloned().unwrap_or_default(),
            })
        }).collect::<Vec<_>>(),
        "orchestrator_config": serde_json::json!({
            "enabled": config.enabled,
            "endpoint": config.endpoint,
            "model": config.model,
            "interval_secs": config.interval_secs,
            "goal": config.goal,
        }),
    });

    let json = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| format!("Serialize: {}", e))?;

    std::fs::write(&path, json)
        .map_err(|e| format!("Write file: {}", e))?;

    Ok(())
}

// ── Orchestrator Commands ──────────────────────────────────────────────────

/// Check if Ollama is reachable and return available models
#[tauri::command]
async fn check_ollama(endpoint: String) -> Result<Vec<String>, String> {
    orchestrator::check_ollama(&endpoint).await
}

/// Get the current orchestrator config
#[tauri::command]
fn get_orchestrator_config(state: State<'_, Arc<AppState>>) -> Result<OrchestratorConfig, String> {
    let config = state.orchestrator_config.lock().map_err(|e| format!("Lock: {}", e))?;
    Ok(config.clone())
}

/// Update the orchestrator config (enable/disable, change model, set goal, etc.)
#[tauri::command]
fn set_orchestrator_config(state: State<'_, Arc<AppState>>, config: OrchestratorConfig) -> Result<(), String> {
    let mut current = state.orchestrator_config.lock().map_err(|e| format!("Lock: {}", e))?;
    *current = config;
    Ok(())
}

/// Get the current orchestrator status
#[tauri::command]
fn get_orchestrator_status(state: State<'_, Arc<AppState>>) -> Result<OrchestratorStatus, String> {
    let status = state.orchestrator_status.lock().map_err(|e| format!("Lock: {}", e))?;
    Ok(status.clone())
}

/// Get session snapshots for the orchestrator panel (plain text summaries)
#[tauri::command]
fn get_session_snapshots(state: State<'_, Arc<AppState>>) -> Result<Vec<orchestrator::SessionSnapshot>, String> {
    let reader = state.reader.lock().map_err(|e| format!("Lock: {}", e))?;
    let mut snapshots = Vec::new();

    for info in reader.infos.values() {
        let output = reader.outputs.get(&info.session_id).cloned().unwrap_or_default();
        let plain = html_to_plain(&output);
        let last_lines: Vec<String> = plain.lines()
            .filter(|l| !l.trim().is_empty())
            .rev().take(50)
            .collect::<Vec<&str>>()
            .into_iter().rev()
            .map(|s| s.to_string())
            .collect();

        snapshots.push(orchestrator::SessionSnapshot {
            id: info.session_id.clone(),
            name: info.project_name.clone(),
            directory: info.cwd.clone(),
            status: "idle".to_string(),
            last_output_lines: last_lines,
            html_output: String::new(), // Frontend uses sessionStore for full HTML
        });
    }

    Ok(snapshots)
}

/// Strip HTML tags and decode entities for plain text display
fn html_to_plain(html: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;

    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                // Add newline after closing block tags
                result.push('\n');
            }
            _ if !in_tag => result.push(ch),
            _ => {}
        }
    }

    result
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("\n\n\n", "\n\n")
}

/// Create a new Claude Code session in Windows Terminal
/// If directory is empty, show a folder picker dialog first.
#[tauri::command]
async fn create_session(directory: String) -> Result<String, String> {
    let dir = if directory.trim().is_empty() {
        // Show folder picker via PowerShell
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let ps = r#"
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.FolderBrowserDialog
$dlg.Description = "Select project folder"
if ($dlg.ShowDialog() -eq 'OK') { $dlg.SelectedPath }
"#;
            let output = std::process::Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps])
                .creation_flags(0x08000000) // CREATE_NO_WINDOW
                .output()
                .map_err(|e| format!("PowerShell: {}", e))?;
            let selected = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if selected.is_empty() {
                return Err("No folder selected".to_string());
            }
            selected
        }
        #[cfg(not(windows))]
        {
            return Err("Folder picker not supported on this platform".to_string());
        }
    } else {
        directory
    };

    // Spawn: wt -d <dir> -- claude
    tokio::process::Command::new("wt")
        .args(["-d", &dir, "--", "claude"])
        .spawn()
        .map_err(|e| format!("Failed to launch Windows Terminal: {}", e))?;

    Ok(dir)
}

// ── acpx Commands ─────────────────────────────────────────────────────────

/// Create or ensure an acpx session
#[tauri::command]
async fn acpx_ensure_session(agent: String, name: String, cwd: String) -> Result<String, String> {
    let cwd = if cwd.is_empty() { ".".to_string() } else { cwd };
    acpx_bridge::ensure_session(&agent, &name, &cwd)
}

/// Send a prompt to an acpx session (fire-and-forget)
#[tauri::command]
async fn acpx_send_prompt(agent: String, name: String, prompt: String) -> Result<(), String> {
    acpx_bridge::send_prompt_nowait(&agent, &name, &prompt)
}

/// Send a prompt and get structured JSON events back
#[tauri::command]
async fn acpx_send_prompt_json(agent: String, name: String, prompt: String, cwd: String) -> Result<String, String> {
    let cwd = if cwd.is_empty() { ".".to_string() } else { cwd };
    let events = acpx_bridge::send_prompt_json(&agent, &name, &prompt, &cwd)?;
    let html = acpx_bridge::events_to_html(&events);
    Ok(html)
}

/// List acpx sessions for an agent
#[tauri::command]
async fn acpx_list_sessions(agent: String) -> Result<Vec<acpx_bridge::AcpSession>, String> {
    Ok(acpx_bridge::list_sessions(&agent))
}

/// Close an acpx session
#[tauri::command]
async fn acpx_close_session(agent: String, name: String) -> Result<(), String> {
    acpx_bridge::close_session(&agent, &name)
}

/// Start a Claude Code orchestrator session with auto-accept permissions
#[tauri::command]
async fn start_orchestrator_session() -> Result<String, String> {
    // Use the user's home directory as the working directory for the orchestrator
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());

    // Launch Claude Code with --dangerously-skip-permissions to auto-accept
    tokio::process::Command::new("wt")
        .args([
            "-d", &home,
            "--title", "Orchestrator",
            "--",
            "claude",
            "--dangerously-skip-permissions",
        ])
        .spawn()
        .map_err(|e| format!("Failed to launch orchestrator: {}", e))?;

    Ok(home)
}

/// Open Windows Terminal in a directory
#[tauri::command]
async fn open_terminal(directory: String) -> Result<(), String> {
    tokio::process::Command::new("wt")
        .args(["-d", &directory])
        .spawn()
        .map_err(|e| format!("Failed: {}", e))?;
    Ok(())
}

/// Open folder in Explorer
#[tauri::command]
async fn open_folder(directory: String) -> Result<(), String> {
    tokio::process::Command::new("explorer")
        .arg(&directory)
        .spawn()
        .map_err(|e| format!("Failed: {}", e))?;
    Ok(())
}

// ── Hidden PowerShell helper ───────────────────────────────────────────────

/// Read all Windows Terminal tab names via UI Automation (hidden, no window)
fn read_terminal_tabs_hidden() -> Vec<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ps = r#"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::RootElement
$procs = Get-Process -Name 'WindowsTerminal' -ErrorAction SilentlyContinue
$result = @()
foreach ($p in $procs) {
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $p.Id)
    $elements = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $cond)
    foreach ($el in $elements) {
        $tabCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::TabItem)
        $tabs = $el.FindAll([System.Windows.Automation.TreeScope]::Descendants, $tabCond)
        foreach ($tab in $tabs) { $result += $tab.Current.Name }
    }
}
$result | ConvertTo-Json -Depth 2
"#;
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps])
            .creation_flags(0x08000000)
            .output();

        match output {
            Ok(o) => {
                let stdout = String::from_utf8_lossy(&o.stdout);
                let trimmed = stdout.trim();
                if trimmed.is_empty() { return vec![]; }
                match serde_json::from_str::<serde_json::Value>(trimmed) {
                    Ok(serde_json::Value::Array(arr)) => {
                        arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect()
                    }
                    Ok(serde_json::Value::String(s)) => vec![s],
                    _ => vec![],
                }
            }
            Err(_) => vec![],
        }
    }
    #[cfg(not(windows))]
    { vec![] }
}

// ── App Init ───────────────────────────────────────────────────────────────

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let state = Arc::new(AppState {
        reader: std::sync::Mutex::new(ReaderState::new()),
        orchestrator_config: std::sync::Mutex::new(OrchestratorConfig::default()),
        orchestrator_status: std::sync::Mutex::new(OrchestratorStatus {
            running: false,
            last_action: None,
            last_error: None,
            cycle_count: 0,
        }),
    });

    let state_for_setup = Arc::clone(&state);
    let state_for_orchestrator = Arc::clone(&state);

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_shell::init())
        .manage(state)
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let state_ref = state_for_setup;

            // Background thread: discover sessions, read JSONL deltas, emit events
            std::thread::spawn(move || {
                // Wait for frontend to initialize
                std::thread::sleep(std::time::Duration::from_secs(1));

                // Read tab names once on startup (slow call, ~2s)
                let _tab_names = read_terminal_tabs_hidden();

                loop {
                    // 1. Discover active Claude sessions from session files
                    let sessions = session_reader::discover_sessions();

                    // 2. Register new sessions & read deltas
                    let mut summaries: Vec<SessionSummary> = Vec::new();
                    {
                        let mut reader = match state_ref.reader.lock() {
                            Ok(r) => r,
                            Err(_) => { std::thread::sleep(std::time::Duration::from_millis(500)); continue; }
                        };

                        // Register new sessions (even without JSONL)
                        for s in &sessions {
                            if !reader.infos.contains_key(&s.session_id) {
                                reader.infos.insert(s.session_id.clone(), s.clone());
                                reader.outputs.insert(s.session_id.clone(), String::new());
                                if let Some(path) = session_reader::find_jsonl(&s.session_id) {
                                    reader.files.insert(s.session_id.clone(), path);
                                    reader.positions.insert(s.session_id.clone(), 0);
                                }
                            }
                        }

                        // Read deltas for sessions that have JSONL files
                        let file_ids: Vec<String> = reader.files.keys().cloned().collect();
                        for sid in &file_ids {
                            let path = match reader.files.get(sid) { Some(p) => p.clone(), None => continue };
                            let pos = *reader.positions.get(sid).unwrap_or(&0);

                            match session_reader::read_delta(&path, pos) {
                                Ok((delta, new_pos)) => {
                                    if !delta.is_empty() {
                                        if let Some(output) = reader.outputs.get_mut(sid) {
                                            output.push_str(&delta);
                                        }
                                        reader.positions.insert(sid.clone(), new_pos);
                                        let _ = app_handle.emit(&format!("session-content-{}", sid), &delta);
                                    }
                                }
                                Err(_) => {}
                            }
                        }

                        // Build summaries for ALL known sessions
                        let all_ids: Vec<String> = reader.infos.keys().cloned().collect();
                        for sid in &all_ids {
                            let info = reader.infos.get(sid);
                            let output_len = reader.outputs.get(sid).map(|s| s.len()).unwrap_or(0);

                            // Get session name: last user prompt or project name
                            let last_prompt = session_reader::get_last_user_prompt(sid);
                            let project = info.map(|i| i.project_name.clone()).unwrap_or_default();
                            let display_name = if let Some(prompt) = last_prompt {
                                format!("{} — {}", project, prompt)
                            } else {
                                project
                            };

                            let status = session_reader::detect_status(sid);

                            summaries.push(SessionSummary {
                                id: sid.clone(),
                                name: display_name,
                                directory: info.map(|i| i.cwd.clone()).unwrap_or_default(),
                                is_claude: true,
                                claude_status: status,
                                pid: info.map(|i| i.pid).unwrap_or(0),
                                terminal_group: 0,
                                output_len,
                                has_new_content: false,
                            });
                        }
                    }

                    // 3. Emit session list to frontend
                    let _ = app_handle.emit("sessions-update", &summaries);

                    // 4. Sleep
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            });

            // Orchestrator loop (async via tokio)
            let orch_handle = app.handle().clone();
            let orch_state = state_for_orchestrator;
            tauri::async_runtime::spawn(async move {
                loop {
                    // Read config (lock must be dropped before any .await)
                    let config = orch_state.orchestrator_config.lock().ok().map(|c| c.clone());
                    let config = match config {
                        Some(c) => c,
                        None => { tokio::time::sleep(std::time::Duration::from_secs(5)).await; continue; }
                    };

                    if !config.enabled || config.goal.is_empty() {
                        // Update status: not running
                        if let Ok(mut status) = orch_state.orchestrator_status.lock() {
                            status.running = false;
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        continue;
                    }

                    // Update status: running
                    if let Ok(mut status) = orch_state.orchestrator_status.lock() {
                        status.running = true;
                    }

                    // Gather session snapshots (lock is dropped at end of block)
                    let snapshots = orch_state.reader.lock().ok().map(|reader| {
                        reader.infos.values().map(|info| {
                            let output = reader.outputs.get(&info.session_id).cloned().unwrap_or_default();
                            // Extract last few lines of plain text from HTML output
                            let plain: String = output.replace("<br>", "\n")
                                .split('<').map(|s| {
                                    if let Some(pos) = s.find('>') { &s[pos+1..] } else { s }
                                }).collect::<Vec<&str>>().join("");
                            let last_lines: Vec<String> = plain.lines()
                                .rev().take(10).collect::<Vec<&str>>()
                                .into_iter().rev().map(|s| s.to_string()).collect();

                            orchestrator::SessionSnapshot {
                                id: info.session_id.clone(),
                                name: info.project_name.clone(),
                                directory: info.cwd.clone(),
                                status: "idle".to_string(),
                                last_output_lines: last_lines,
                                html_output: String::new(),
                            }
                        }).collect::<Vec<_>>()
                    }).unwrap_or_default();

                    // Ask the local model
                    match orchestrator::get_next_action(&config, &snapshots).await {
                        Ok(action) => {
                            // Emit action to frontend
                            let _ = orch_handle.emit("orchestrator-action", &action);

                            // Execute the action
                            if action.action == "send_prompt" && !action.session_id.is_empty() {
                                let pid = {
                                    let reader = orch_state.reader.lock().ok();
                                    reader.and_then(|r| r.infos.get(&action.session_id).map(|i| i.pid))
                                };
                                if let Some(pid) = pid {
                                    #[cfg(windows)]
                                    { let _ = send_to_console(pid, &action.prompt); }
                                    #[cfg(not(windows))]
                                    { let _ = send_to_terminal_linux(pid, &action.prompt); }
                                }
                            }

                            // Update status
                            if let Ok(mut status) = orch_state.orchestrator_status.lock() {
                                status.last_action = Some(action);
                                status.last_error = None;
                                status.cycle_count += 1;
                            }
                        }
                        Err(e) => {
                            let _ = orch_handle.emit("orchestrator-error", &e);
                            if let Ok(mut status) = orch_state.orchestrator_status.lock() {
                                status.last_error = Some(e);
                                status.cycle_count += 1;
                            }
                        }
                    }

                    tokio::time::sleep(std::time::Duration::from_secs(config.interval_secs)).await;
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_session_output,
            send_prompt,
            create_session,
            start_orchestrator_session,
            acpx_ensure_session,
            acpx_send_prompt,
            acpx_send_prompt_json,
            acpx_list_sessions,
            acpx_close_session,
            open_terminal,
            open_folder,
            pick_save_path,
            save_state_as,
            check_ollama,
            get_orchestrator_config,
            set_orchestrator_config,
            get_orchestrator_status,
            get_session_snapshots,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

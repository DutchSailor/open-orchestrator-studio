/// Console monitor module: reads terminal buffers and auto-approves permission prompts.
///
/// Uses Windows Console API to:
/// 1. Enumerate console windows running Claude Code
/// 2. Read their screen buffer content
/// 3. Detect permission prompts
/// 4. Send "y" + Enter keystroke to approve

use serde::Serialize;



#[derive(Debug, Clone, Serialize)]
pub struct ClaudeWindow {
    pub pid: u32,
    pub title: String,
    pub console_text: String,
    pub has_prompt: bool,
    pub prompt_text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorStatus {
    pub active: bool,
    pub windows_found: usize,
    pub prompts_approved: u64,
    pub last_scan: String,
}

/// Permission prompt patterns that Claude Code shows
const PROMPT_PATTERNS: &[&str] = &[
    "Allow",
    "allow this",
    "Do you want to",
    "approve",
    "(y/n)",
    "(Y/n)",
    "yes/no",
    "Press enter to",
    "permission",
    "Continue?",
];

/// Check if text contains a permission prompt
pub fn detect_prompt(text: &str) -> Option<String> {
    // Look at the last ~500 chars (most recent output)
    let recent = if text.len() > 500 {
        &text[text.len() - 500..]
    } else {
        text
    };

    for pattern in PROMPT_PATTERNS {
        if recent.contains(pattern) {
            // Extract the line containing the prompt
            for line in recent.lines().rev() {
                if line.contains(pattern) {
                    return Some(line.trim().to_string());
                }
            }
            return Some(pattern.to_string());
        }
    }
    None
}

// ── Windows-specific implementation ────────────────────────────────────────

#[cfg(windows)]
pub mod win {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::core::BOOL;
    use windows::Win32::System::Console::{
        AttachConsole, FreeConsole, GetConsoleScreenBufferInfo, ReadConsoleOutputCharacterW,
        CONSOLE_SCREEN_BUFFER_INFO, COORD,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_RETURN, VK_Y,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        SetForegroundWindow,
    };

    /// Get all visible windows with their PIDs and titles
    pub fn enumerate_windows() -> Vec<(u32, String)> {
        let mut results: Vec<(u32, String)> = Vec::new();

        unsafe {
            let results_ptr = &mut results as *mut Vec<(u32, String)> as isize;
            let _ = EnumWindows(Some(enum_callback), LPARAM(results_ptr));
        }

        results
    }

    unsafe extern "system" fn enum_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1); // continue
        }

        let mut title_buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut title_buf);
        if len == 0 {
            return BOOL(1);
        }

        let title = OsString::from_wide(&title_buf[..len as usize])
            .to_string_lossy()
            .to_string();

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));

        let results = &mut *(lparam.0 as *mut Vec<(u32, String)>);
        results.push((pid, title));

        BOOL(1) // continue enumeration
    }

    /// Find windows that are likely Claude Code sessions
    pub fn find_claude_windows() -> Vec<ClaudeWindow> {
        let windows = enumerate_windows();
        let mut claude_windows = Vec::new();

        for (pid, title) in &windows {
            let title_lower = title.to_lowercase();
            if title_lower.contains("claude")
                || title_lower.contains("claude code")
                || (title_lower.contains("terminal") && title_lower.contains("claude"))
            {
                claude_windows.push(ClaudeWindow {
                    pid: *pid,
                    title: title.clone(),
                    console_text: String::new(),
                    has_prompt: false,
                    prompt_text: String::new(),
                });
            }
        }

        claude_windows
    }

    /// Try to read console buffer of a process by PID
    pub fn read_console_buffer(pid: u32) -> Result<String, String> {
        unsafe {
            // Detach from our own console first
            let _ = FreeConsole();

            // Attach to target process console
            AttachConsole(pid).map_err(|e| format!("Cannot attach to console {}: {}", pid, e))?;

            // Get console handle
            let handle = windows::Win32::System::Console::GetStdHandle(
                windows::Win32::System::Console::STD_OUTPUT_HANDLE,
            )
            .map_err(|e| {
                let _ = FreeConsole();
                format!("Cannot get console handle: {}", e)
            })?;

            // Get buffer info
            let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
            GetConsoleScreenBufferInfo(handle, &mut info).map_err(|e| {
                let _ = FreeConsole();
                format!("Cannot get buffer info: {}", e)
            })?;

            let width = info.dwSize.X as usize;
            let height = info.dwSize.Y as usize;

            // Read last 50 lines (or less if buffer is smaller)
            let lines_to_read = 50.min(height);
            let start_y = if height > lines_to_read {
                (info.dwCursorPosition.Y as usize).saturating_sub(lines_to_read)
            } else {
                0
            };

            let mut output = String::new();
            for y in start_y..start_y + lines_to_read {
                let mut buf = vec![0u16; width];
                let mut chars_read: u32 = 0;
                let coord = COORD {
                    X: 0,
                    Y: y as i16,
                };

                let _ = ReadConsoleOutputCharacterW(
                    handle,
                    &mut buf,
                    coord,
                    &mut chars_read,
                );

                let line = OsString::from_wide(&buf[..chars_read as usize])
                    .to_string_lossy()
                    .trim_end()
                    .to_string();
                output.push_str(&line);
                output.push('\n');
            }

            // Detach and re-attach to our own console
            let _ = FreeConsole();
            let own_pid = GetCurrentProcessId();
            let _ = AttachConsole(own_pid);

            Ok(output)
        }
    }

    /// Send "y" + Enter to a window by activating it and sending keystrokes
    pub fn send_approval(hwnd_pid: u32) -> Result<(), String> {
        // Find the window handle for this PID
        let windows = enumerate_windows();
        let target = windows
            .iter()
            .find(|(pid, title)| {
                *pid == hwnd_pid
                    && (title.to_lowercase().contains("claude")
                        || title.to_lowercase().contains("terminal"))
            });

        if target.is_none() {
            return Err("Window not found".to_string());
        }

        // Use SendInput to send keystrokes globally after setting foreground
        unsafe {
            // Find the actual HWND
            let mut target_hwnd: Option<HWND> = None;
            let search_pid = hwnd_pid;

            // Re-enumerate to get HWND
            let _ = EnumWindows(
                Some(find_hwnd_callback),
                LPARAM(&(search_pid, &mut target_hwnd as *mut Option<HWND>) as *const _ as isize),
            );

            if let Some(hwnd) = target_hwnd {
                let _ = SetForegroundWindow(hwnd);
                std::thread::sleep(std::time::Duration::from_millis(100));

                // Send 'y' key down + up
                let inputs = [
                    INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_Y,
                                wScan: 0,
                                dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0),
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    },
                    INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_Y,
                                wScan: 0,
                                dwFlags: KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    },
                    // Enter key down + up
                    INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_RETURN,
                                wScan: 0,
                                dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0),
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    },
                    INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_RETURN,
                                wScan: 0,
                                dwFlags: KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    },
                ];

                let sent = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
                if sent == 0 {
                    return Err("SendInput failed".to_string());
                }
            } else {
                return Err("Could not find window handle".to_string());
            }
        }

        Ok(())
    }

    unsafe extern "system" fn find_hwnd_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let data = &*(lparam.0 as *const (u32, *mut Option<HWND>));
        let search_pid = data.0;
        let result_ptr = data.1;

        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));

        if pid == search_pid {
            let mut title_buf = [0u16; 512];
            let len = GetWindowTextW(hwnd, &mut title_buf);
            if len > 0 {
                let title = OsString::from_wide(&title_buf[..len as usize])
                    .to_string_lossy()
                    .to_string();
                let t = title.to_lowercase();
                if t.contains("claude") || t.contains("terminal") {
                    *result_ptr = Some(hwnd);
                    return BOOL(0); // stop
                }
            }
        }

        BOOL(1)
    }
}

#[cfg(not(windows))]
pub mod win {
    use super::*;

    pub fn find_claude_windows() -> Vec<ClaudeWindow> {
        vec![]
    }

    pub fn read_console_buffer(_pid: u32) -> Result<String, String> {
        Err("Not supported on this platform".to_string())
    }

    pub fn send_approval(_pid: u32) -> Result<(), String> {
        Err("Not supported on this platform".to_string())
    }
}

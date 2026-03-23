/// UI Automation module: reads text content from Windows Terminal windows in real-time.
/// Uses PowerShell with .NET UI Automation as a reliable cross-version approach.

#[cfg(windows)]
pub mod win {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::process::Command;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// Select a specific tab in Windows Terminal and read its text content
    pub fn read_tab_content(tab_name: &str) -> Result<String, String> {
        let ps_script = format!(
            r#"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$root = [System.Windows.Automation.AutomationElement]::RootElement
$proc = Get-Process -Name 'WindowsTerminal' -ErrorAction SilentlyContinue

foreach ($p in $proc) {{
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $p.Id)
    $elements = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $cond)

    foreach ($wt in $elements) {{
        $tabCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::TabItem)
        $tabs = $wt.FindAll([System.Windows.Automation.TreeScope]::Descendants, $tabCond)

        foreach ($tab in $tabs) {{
            if ($tab.Current.Name -eq '{tab_name}') {{
                # Select this tab
                try {{
                    $selectPattern = $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
                    $selectPattern.Select()
                    Start-Sleep -Milliseconds 200
                }} catch {{}}

                # Now read the text content from the terminal
                $textCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
                $textEls = $wt.FindAll([System.Windows.Automation.TreeScope]::Descendants, $textCond)

                $allText = ''
                foreach ($el in $textEls) {{
                    $name = $el.Current.Name
                    if ($name) {{ $allText += $name + "`n" }}
                }}

                if (-not $allText) {{
                    # Try TextPattern on the whole window
                    try {{
                        $tp = $wt.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
                        $allText = $tp.DocumentRange.GetText(-1)
                    }} catch {{}}
                }}

                Write-Output $allText
                exit
            }}
        }}
    }}
}}
Write-Output "Tab not found"
"#,
            tab_name = tab_name.replace("'", "''").replace('"', "\"\"")
        );

        let output = {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                Command::new("powershell")
                    .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
                    .creation_flags(0x08000000)
                    .output()
                    .map_err(|e| format!("PowerShell failed: {}", e))?
            }
            #[cfg(not(windows))]
            {
                return Err("Not supported".to_string());
            }
        };

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        if stdout.trim().is_empty() || stdout.trim() == "Tab not found" {
            return Err("Tab not found or no content".to_string());
        }
        Ok(stdout)
    }

    /// Read text from a terminal window by PID using PowerShell + .NET UIAutomation
    pub fn read_window_text_by_pid(target_pid: u32) -> Result<String, String> {
        let ps_script = format!(
            r#"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$auto = [System.Windows.Automation.AutomationElement]
$root = $auto::RootElement

# Find window by process ID
$proc = Get-Process -Id {pid} -ErrorAction SilentlyContinue
if (-not $proc) {{ Write-Output "Process not found"; exit }}

$condition = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::ProcessIdProperty, {pid}
)
$element = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, $condition)

if (-not $element) {{
    # Try descendants
    $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}}

if (-not $element) {{ Write-Output "Window element not found"; exit }}

# Try TextPattern first (best for terminals)
$textPattern = $null
try {{
    $textPattern = $element.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
}} catch {{}}

if ($textPattern) {{
    $range = $textPattern.DocumentRange
    $text = $range.GetText(-1)
    Write-Output $text
    exit
}}

# Fallback: walk children and collect text
function Get-AllText($el, $depth) {{
    if ($depth -gt 8) {{ return "" }}
    $result = ""
    $name = $el.Current.Name
    if ($name -and $name.Length -gt 0) {{
        $result += $name + "`n"
    }}

    $children = $el.FindAll([System.Windows.Automation.TreeScope]::Children,
        [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($child in $children) {{
        $result += Get-AllText $child ($depth + 1)
    }}
    return $result
}}

$text = Get-AllText $element 0
Write-Output $text
"#,
            pid = target_pid
        );

        let output = {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                Command::new("powershell")
                    .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
                    .creation_flags(0x08000000)
                    .output()
                    .map_err(|e| format!("PowerShell failed: {}", e))?
            }
            #[cfg(not(windows))]
            {
                return Err("Not supported".to_string());
            }
        };

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        if stdout.trim().is_empty() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("No text found. stderr: {}", stderr));
        }

        Ok(stdout)
    }

    /// Find all visible windows and read text from terminal-like ones
    pub fn read_all_claude_terminals() -> Vec<(u32, String, String)> {
        let windows = enumerate_windows_with_titles();
        let mut results = Vec::new();

        for (pid, _hwnd, title) in &windows {
            let t = title.to_lowercase();
            // Only read terminal-like windows
            if !t.contains("claude") && !t.contains("terminal") && !t.contains("cmd")
                && !t.contains("powershell") && !t.contains("bash")
                && !t.contains("mintty") && !t.contains("git")
            {
                continue;
            }

            // Skip our own orchestrator
            if t.contains("orchestrator") {
                continue;
            }

            if let Ok(text) = read_window_text_by_pid(*pid) {
                let trimmed = text.trim().to_string();
                if !trimmed.is_empty() && trimmed != "Process not found" && trimmed != "Window element not found" {
                    results.push((*pid, title.clone(), trimmed));
                }
            }
        }

        results
    }

    /// Enumerate all visible windows
    fn enumerate_windows_with_titles() -> Vec<(u32, HWND, String)> {
        let mut results: Vec<(u32, HWND, String)> = Vec::new();

        unsafe {
            let results_ptr = &mut results as *mut Vec<(u32, HWND, String)> as isize;
            let _ = EnumWindows(
                Some(enum_cb),
                windows::Win32::Foundation::LPARAM(results_ptr),
            );
        }

        results
    }

    unsafe extern "system" fn enum_cb(
        hwnd: HWND,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> windows::core::BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return windows::core::BOOL(1);
        }

        let mut title_buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut title_buf);
        if len == 0 {
            return windows::core::BOOL(1);
        }

        let title = OsString::from_wide(&title_buf[..len as usize])
            .to_string_lossy()
            .to_string();

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));

        let results = &mut *(lparam.0 as *mut Vec<(u32, HWND, String)>);
        results.push((pid, hwnd, title));

        windows::core::BOOL(1)
    }
}

#[cfg(not(windows))]
pub mod win {
    pub fn read_window_text_by_pid(_pid: u32) -> Result<String, String> {
        Err("Not supported".to_string())
    }

    pub fn read_all_claude_terminals() -> Vec<(u32, String, String)> {
        vec![]
    }
}

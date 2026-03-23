"""
Open Orchestrator Studio
========================
A modern GUI application to manage and orchestrate multiple Claude Code sessions.

Features:
- Detect running Claude Code sessions on the system
- Launch new sessions with custom prompts and working directories
- Auto-approve tool permissions via --allowedTools
- Live output streaming per session
- Open Windows Terminal tabs and folders
- Modern dark UI with customtkinter
"""

import customtkinter as ctk
from tkinter import filedialog, messagebox
import subprocess
import threading
import json
import os
import signal
import re
from datetime import datetime
from pathlib import Path

# ── Config ──────────────────────────────────────────────────────────────────

DEFAULT_ALLOWED_TOOLS = "Read,Edit,Write,Bash,Grep,Glob,Agent"
CLAUDE_CMD = "claude"
CONFIG_FILE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "sessions.json")

# ── Theme ───────────────────────────────────────────────────────────────────

COLORS = {
    "bg":          "#0f0f17",
    "surface":     "#1a1a2e",
    "surface2":    "#232340",
    "border":      "#2d2d50",
    "text":        "#e2e2f0",
    "text_dim":    "#8888a8",
    "accent":      "#7c6ff7",
    "accent_hover":"#9589ff",
    "green":       "#4ade80",
    "green_dim":   "#1a3a2a",
    "red":         "#f87171",
    "red_dim":     "#3a1a1a",
    "yellow":      "#fbbf24",
    "yellow_dim":  "#3a3010",
    "blue":        "#60a5fa",
}

ctk.set_appearance_mode("dark")
ctk.set_default_color_theme("dark-blue")


# ── Session Model ───────────────────────────────────────────────────────────

class Session:
    def __init__(self, name="", directory="", prompt="", allowed_tools=DEFAULT_ALLOWED_TOOLS,
                 max_turns=0, source="manual"):
        self.name = name
        self.directory = directory
        self.prompt = prompt
        self.allowed_tools = allowed_tools
        self.max_turns = max_turns
        self.process = None
        self.pid = None
        self.status = "stopped"  # stopped, running, finished, error, detected
        self.output = ""
        self.thread = None
        self.source = source  # "manual" or "detected"

    def to_dict(self):
        return {
            "name": self.name,
            "directory": self.directory,
            "prompt": self.prompt,
            "allowed_tools": self.allowed_tools,
            "max_turns": self.max_turns,
        }

    @classmethod
    def from_dict(cls, d):
        return cls(
            name=d.get("name", ""),
            directory=d.get("directory", ""),
            prompt=d.get("prompt", ""),
            allowed_tools=d.get("allowed_tools", DEFAULT_ALLOWED_TOOLS),
            max_turns=d.get("max_turns", 0),
        )


# ── Status Badge ────────────────────────────────────────────────────────────

STATUS_CONFIG = {
    "stopped":  {"label": "Stopped",  "fg": COLORS["text_dim"], "bg": COLORS["surface2"]},
    "running":  {"label": "Running",  "fg": COLORS["green"],    "bg": COLORS["green_dim"]},
    "finished": {"label": "Done",     "fg": COLORS["blue"],     "bg": COLORS["surface2"]},
    "error":    {"label": "Error",    "fg": COLORS["red"],      "bg": COLORS["red_dim"]},
    "detected": {"label": "Live",     "fg": COLORS["yellow"],   "bg": COLORS["yellow_dim"]},
}


# ── Session Card Widget ────────────────────────────────────────────────────

class SessionCard(ctk.CTkFrame):
    def __init__(self, master, session: Session, index: int, on_select=None, selected=False, **kwargs):
        super().__init__(
            master,
            fg_color=COLORS["surface2"] if selected else COLORS["surface"],
            border_color=COLORS["accent"] if selected else COLORS["border"],
            border_width=2 if selected else 1,
            corner_radius=10,
            height=72,
            **kwargs,
        )
        self.session = session
        self.index = index
        self.on_select = on_select

        self.pack_propagate(False)
        self.bind("<Button-1>", self._click)

        # Left: status indicator dot
        status_cfg = STATUS_CONFIG.get(session.status, STATUS_CONFIG["stopped"])

        dot = ctk.CTkLabel(self, text="\u25cf", font=("Segoe UI", 16),
                           text_color=status_cfg["fg"], width=24)
        dot.pack(side="left", padx=(12, 4))
        dot.bind("<Button-1>", self._click)

        # Center: name + directory
        info = ctk.CTkFrame(self, fg_color="transparent")
        info.pack(side="left", fill="both", expand=True, padx=4, pady=8)
        info.bind("<Button-1>", self._click)

        name_label = ctk.CTkLabel(info, text=session.name or "Unnamed",
                                   font=("Segoe UI Semibold", 13), text_color=COLORS["text"],
                                   anchor="w")
        name_label.pack(anchor="w")
        name_label.bind("<Button-1>", self._click)

        dir_text = session.directory if len(session.directory) < 50 else "..." + session.directory[-47:]
        dir_label = ctk.CTkLabel(info, text=dir_text,
                                  font=("Segoe UI", 11), text_color=COLORS["text_dim"],
                                  anchor="w")
        dir_label.pack(anchor="w")
        dir_label.bind("<Button-1>", self._click)

        # Right: status badge
        badge = ctk.CTkLabel(self, text=status_cfg["label"],
                              font=("Segoe UI Semibold", 11),
                              text_color=status_cfg["fg"],
                              fg_color=status_cfg["bg"],
                              corner_radius=6, width=64, height=26)
        badge.pack(side="right", padx=12)
        badge.bind("<Button-1>", self._click)

        if session.pid and session.source == "detected":
            pid_label = ctk.CTkLabel(self, text=f"PID {session.pid}",
                                      font=("Segoe UI", 10), text_color=COLORS["text_dim"])
            pid_label.pack(side="right", padx=(0, 8))
            pid_label.bind("<Button-1>", self._click)

    def _click(self, event=None):
        if self.on_select:
            self.on_select(self.index)


# ── Main Application ───────────────────────────────────────────────────────

class OrchestratorApp(ctk.CTk):
    def __init__(self):
        super().__init__()

        self.title("Open Orchestrator Studio")
        self.geometry("1280x820")
        self.minsize(1000, 650)
        self.configure(fg_color=COLORS["bg"])

        self.sessions: list[Session] = []
        self.selected_index = None
        self.tab_textboxes: dict[int, ctk.CTkTextbox] = {}  # index -> textbox per tab
        self.tab_buttons: dict[int, ctk.CTkButton] = {}     # index -> tab button

        self._build_ui()
        self._load_sessions()
        self._rebuild_session_list()
        # Detect running sessions in background after UI is visible
        self.after(500, lambda: threading.Thread(target=self._detect_running_sessions, daemon=True).start())

    # ── UI Layout ───────────────────────────────────────────────────────

    def _build_ui(self):
        # ── Header ──────────────────────────────────────────────────────
        header = ctk.CTkFrame(self, fg_color=COLORS["surface"], corner_radius=0, height=56)
        header.pack(fill="x")
        header.pack_propagate(False)

        ctk.CTkLabel(header, text="Open Orchestrator Studio",
                     font=("Segoe UI Bold", 18), text_color=COLORS["text"]
                     ).pack(side="left", padx=20)

        # Header buttons
        btn_frame = ctk.CTkFrame(header, fg_color="transparent")
        btn_frame.pack(side="right", padx=16)

        ctk.CTkButton(btn_frame, text="Scan Sessions", width=120, height=32,
                       font=("Segoe UI Semibold", 12),
                       fg_color=COLORS["surface2"], hover_color=COLORS["border"],
                       text_color=COLORS["yellow"], border_width=1, border_color=COLORS["border"],
                       command=self._detect_running_sessions
                       ).pack(side="left", padx=4)

        ctk.CTkButton(btn_frame, text="Stop All", width=90, height=32,
                       font=("Segoe UI Semibold", 12),
                       fg_color=COLORS["red_dim"], hover_color="#4a2020",
                       text_color=COLORS["red"], border_width=1, border_color=COLORS["red"],
                       command=self._stop_all
                       ).pack(side="left", padx=4)

        ctk.CTkButton(btn_frame, text="Start All", width=90, height=32,
                       font=("Segoe UI Semibold", 12),
                       fg_color=COLORS["green_dim"], hover_color="#1a4a2a",
                       text_color=COLORS["green"], border_width=1, border_color=COLORS["green"],
                       command=self._start_all
                       ).pack(side="left", padx=4)

        # ── Main Content ────────────────────────────────────────────────
        content = ctk.CTkFrame(self, fg_color="transparent")
        content.pack(fill="both", expand=True, padx=16, pady=(12, 0))

        # Left sidebar: session list
        self.sidebar = ctk.CTkFrame(content, fg_color=COLORS["surface"], corner_radius=12,
                                     width=380, border_width=1, border_color=COLORS["border"])
        self.sidebar.pack(side="left", fill="y", padx=(0, 12))
        self.sidebar.pack_propagate(False)

        # Sidebar header
        sb_header = ctk.CTkFrame(self.sidebar, fg_color="transparent", height=48)
        sb_header.pack(fill="x", padx=12, pady=(12, 4))
        sb_header.pack_propagate(False)

        ctk.CTkLabel(sb_header, text="Sessions",
                     font=("Segoe UI Semibold", 14), text_color=COLORS["text"]
                     ).pack(side="left")

        ctk.CTkButton(sb_header, text="+  Add", width=80, height=30,
                       font=("Segoe UI Semibold", 12),
                       fg_color=COLORS["accent"], hover_color=COLORS["accent_hover"],
                       command=self._add_session_dialog
                       ).pack(side="right")

        # Scrollable session list
        self.session_list = ctk.CTkScrollableFrame(
            self.sidebar, fg_color="transparent",
            scrollbar_button_color=COLORS["surface2"],
            scrollbar_button_hover_color=COLORS["border"],
        )
        self.session_list.pack(fill="both", expand=True, padx=8, pady=(0, 8))

        # Right panel
        self.right_panel = ctk.CTkFrame(content, fg_color=COLORS["surface"], corner_radius=12,
                                         border_width=1, border_color=COLORS["border"])
        self.right_panel.pack(side="left", fill="both", expand=True)

        # Right panel header with action buttons
        rp_header = ctk.CTkFrame(self.right_panel, fg_color="transparent", height=52)
        rp_header.pack(fill="x", padx=16, pady=(12, 0))
        rp_header.pack_propagate(False)

        self.output_title = ctk.CTkLabel(rp_header, text="Select a session",
                                          font=("Segoe UI Semibold", 14),
                                          text_color=COLORS["text"])
        self.output_title.pack(side="left")

        self.action_frame = ctk.CTkFrame(rp_header, fg_color="transparent")
        self.action_frame.pack(side="right")

        btn_style = {"width": 36, "height": 30, "corner_radius": 8, "font": ("Segoe UI", 18),
                     "fg_color": COLORS["surface2"], "hover_color": COLORS["border"],
                     "border_width": 1, "border_color": COLORS["border"]}

        ctk.CTkButton(self.action_frame, text="\u25b6", text_color=COLORS["green"],
                       command=self._start_selected, **btn_style).pack(side="left", padx=2)
        ctk.CTkButton(self.action_frame, text="\u25a0", text_color=COLORS["red"],
                       command=self._stop_selected, **btn_style).pack(side="left", padx=2)
        ctk.CTkButton(self.action_frame, text=">_", text_color=COLORS["text"],
                       command=self._open_terminal, width=36, height=30, corner_radius=8,
                       font=("Cascadia Code", 12), fg_color=COLORS["surface2"],
                       hover_color=COLORS["border"], border_width=1,
                       border_color=COLORS["border"]).pack(side="left", padx=2)
        ctk.CTkButton(self.action_frame, text="Dir", text_color=COLORS["yellow"],
                       command=self._open_folder, width=40, height=30, corner_radius=8,
                       font=("Segoe UI Semibold", 12), fg_color=COLORS["surface2"],
                       hover_color=COLORS["border"], border_width=1,
                       border_color=COLORS["border"]).pack(side="left", padx=2)
        ctk.CTkButton(self.action_frame, text="Edit", text_color=COLORS["accent"],
                       command=self._edit_session_dialog, width=50, height=30, corner_radius=8,
                       font=("Segoe UI Semibold", 12), fg_color=COLORS["surface2"],
                       hover_color=COLORS["border"], border_width=1,
                       border_color=COLORS["border"]).pack(side="left", padx=2)
        ctk.CTkButton(self.action_frame, text="Remove", text_color=COLORS["red"],
                       command=self._remove_session, width=70, height=30, corner_radius=8,
                       font=("Segoe UI Semibold", 12), fg_color=COLORS["surface2"],
                       hover_color=COLORS["red_dim"], border_width=1,
                       border_color=COLORS["border"]).pack(side="left", padx=2)

        # ── Tab bar ─────────────────────────────────────────────────────
        self.tab_bar = ctk.CTkScrollableFrame(
            self.right_panel, fg_color=COLORS["bg"], height=40, orientation="horizontal",
            scrollbar_button_color=COLORS["surface2"],
        )
        self.tab_bar.pack(fill="x", padx=12, pady=(8, 0))

        # ── Tab content area (stacked frames) ──────────────────────────
        self.tab_content = ctk.CTkFrame(self.right_panel, fg_color="transparent")
        self.tab_content.pack(fill="both", expand=True, padx=12, pady=(4, 12))

        # Placeholder when no tab is open
        self.placeholder = ctk.CTkLabel(self.tab_content,
                                         text="Select or start a session to see output here",
                                         font=("Segoe UI", 13), text_color=COLORS["text_dim"])
        self.placeholder.place(relx=0.5, rely=0.5, anchor="center")

        # ── Bottom Bar: Quick Prompt ────────────────────────────────────
        bottom = ctk.CTkFrame(self, fg_color=COLORS["surface"], corner_radius=0, height=56)
        bottom.pack(fill="x", side="bottom")
        bottom.pack_propagate(False)

        inner = ctk.CTkFrame(bottom, fg_color="transparent")
        inner.pack(fill="x", padx=16, pady=10)

        self.quick_prompt = ctk.CTkEntry(
            inner, placeholder_text="Type a prompt and send to selected or all sessions...",
            font=("Segoe UI", 13), height=36,
            fg_color=COLORS["surface2"], border_color=COLORS["border"],
            text_color=COLORS["text"],
        )
        self.quick_prompt.pack(side="left", fill="x", expand=True, padx=(0, 8))
        self.quick_prompt.bind("<Return>", lambda e: self._run_quick_prompt())

        ctk.CTkButton(inner, text="Send to selected", width=130, height=36,
                       font=("Segoe UI Semibold", 12),
                       fg_color=COLORS["accent"], hover_color=COLORS["accent_hover"],
                       command=self._run_quick_prompt
                       ).pack(side="left", padx=2)

        ctk.CTkButton(inner, text="Send to all", width=100, height=36,
                       font=("Segoe UI Semibold", 12),
                       fg_color=COLORS["surface2"], hover_color=COLORS["border"],
                       text_color=COLORS["accent"], border_width=1, border_color=COLORS["accent"],
                       command=self._run_quick_prompt_all
                       ).pack(side="left", padx=2)

    # ── Session List ────────────────────────────────────────────────────

    def _rebuild_session_list(self):
        for widget in self.session_list.winfo_children():
            widget.destroy()

        if not self.sessions:
            ctk.CTkLabel(self.session_list, text="No sessions yet.\nClick '+  Add' to create one.",
                         font=("Segoe UI", 12), text_color=COLORS["text_dim"],
                         justify="center").pack(pady=40)
            return

        for i, session in enumerate(self.sessions):
            card = SessionCard(self.session_list, session, i,
                               on_select=self._select_session,
                               selected=(i == self.selected_index))
            card.pack(fill="x", pady=3)

        self._rebuild_tab_bar()

    def _rebuild_tab_bar(self):
        """Rebuild the tab buttons in the tab bar."""
        for widget in self.tab_bar.winfo_children():
            widget.destroy()
        self.tab_buttons.clear()

        for i, session in enumerate(self.sessions):
            status_cfg = STATUS_CONFIG.get(session.status, STATUS_CONFIG["stopped"])
            is_active = (i == self.selected_index)

            tab_btn = ctk.CTkButton(
                self.tab_bar,
                text=f"{status_cfg['label'][0]}  {session.name or 'Unnamed'}",
                width=140, height=30, corner_radius=8,
                font=("Segoe UI Semibold", 11),
                fg_color=COLORS["surface2"] if is_active else "transparent",
                hover_color=COLORS["surface2"],
                text_color=COLORS["text"] if is_active else COLORS["text_dim"],
                border_width=1 if is_active else 0,
                border_color=COLORS["accent"] if is_active else COLORS["border"],
                command=lambda idx=i: self._select_session(idx),
            )
            tab_btn.pack(side="left", padx=2, pady=4)
            self.tab_buttons[i] = tab_btn

    def _ensure_tab_textbox(self, index):
        """Create a textbox for a session tab if it doesn't exist yet."""
        if index not in self.tab_textboxes:
            tb = ctk.CTkTextbox(
                self.tab_content, font=("Cascadia Code", 12), text_color=COLORS["text"],
                fg_color=COLORS["bg"], corner_radius=8,
                border_width=0, wrap="word", state="disabled",
                scrollbar_button_color=COLORS["surface2"],
            )
            self.tab_textboxes[index] = tb
        return self.tab_textboxes[index]

    def _select_session(self, index):
        self.selected_index = index
        session = self.sessions[index]
        self.output_title.configure(text=session.name or "Unnamed")

        # Hide placeholder
        self.placeholder.place_forget()

        # Hide all tab textboxes, show the selected one
        for tb in self.tab_textboxes.values():
            tb.pack_forget()

        tb = self._ensure_tab_textbox(index)
        tb.pack(fill="both", expand=True)
        self._refresh_output()
        self._rebuild_session_list()

    def _refresh_output(self):
        if self.selected_index is not None and self.selected_index < len(self.sessions):
            session = self.sessions[self.selected_index]
            tb = self._ensure_tab_textbox(self.selected_index)
            tb.configure(state="normal")
            tb.delete("1.0", "end")
            tb.insert("1.0", session.output or "(No output yet)")
            tb.see("end")
            tb.configure(state="disabled")

    # ── Detect Running Sessions ─────────────────────────────────────────

    def _detect_running_sessions(self):
        """Find claude processes running on the system and add them."""
        try:
            result = subprocess.run(
                ["powershell.exe", "-Command",
                 "Get-CimInstance Win32_Process | "
                 "Where-Object { $_.Name -like '*claude*' -or $_.CommandLine -like '*claude*' } | "
                 "Select-Object ProcessId, Name, CommandLine, ExecutablePath | "
                 "ConvertTo-Json -Depth 3"],
                capture_output=True, text=True, timeout=10,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            if not result.stdout.strip():
                self._rebuild_session_list()
                return

            data = json.loads(result.stdout)
            if isinstance(data, dict):
                data = [data]

            # Will remove previously detected sessions on the main thread

            new_detected = []
            for proc in data:
                pid = proc.get("ProcessId")
                name = proc.get("Name", "")
                cmd = proc.get("CommandLine", "") or ""

                # Skip this orchestrator and non-claude processes
                if "orchestrator" in cmd.lower():
                    continue
                if "claude" not in name.lower() and "claude" not in cmd.lower():
                    continue

                # Try to extract working directory from command line
                cwd = self._extract_cwd_from_proc(pid)

                session = Session(
                    name=f"Claude [{pid}]",
                    directory=cwd or "",
                    source="detected",
                )
                session.pid = pid
                session.status = "detected"
                session.output = f"Detected running process\nPID: {pid}\nCommand: {cmd}\nDirectory: {cwd or 'unknown'}\n"
                new_detected.append(session)

            def _apply():
                self.sessions = [s for s in self.sessions if s.source != "detected"]
                self.sessions.extend(new_detected)
                self._rebuild_session_list()

            self.after(0, _apply)

        except Exception as e:
            print(f"Detection error: {e}")

    def _extract_cwd_from_proc(self, pid):
        """Try to get the working directory of a process by PID."""
        try:
            result = subprocess.run(
                ["powershell.exe", "-Command",
                 f"(Get-CimInstance Win32_Process -Filter \"ProcessId={pid}\").CommandLine"],
                capture_output=True, text=True, timeout=5,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            cmd = result.stdout.strip()
            # Try to extract directory from common patterns like --cwd or -d
            for flag in ["--cwd", "-d", "--directory"]:
                if flag in cmd:
                    parts = cmd.split(flag)
                    if len(parts) > 1:
                        path = parts[1].strip().strip('"').strip("'").split()[0]
                        if os.path.isdir(path):
                            return path
        except Exception:
            pass
        return None

    # ── Add/Edit/Remove Sessions ────────────────────────────────────────

    def _add_session_dialog(self):
        self._session_dialog("Add Session")

    def _edit_session_dialog(self):
        if self.selected_index is None:
            return
        self._session_dialog("Edit Session", self.sessions[self.selected_index])

    def _session_dialog(self, title, session=None):
        dlg = ctk.CTkToplevel(self)
        dlg.title(title)
        dlg.geometry("560x480")
        dlg.configure(fg_color=COLORS["bg"])
        dlg.transient(self)
        dlg.grab_set()
        dlg.after(100, dlg.lift)

        # Center the dialog
        dlg.update_idletasks()
        x = self.winfo_x() + (self.winfo_width() - 560) // 2
        y = self.winfo_y() + (self.winfo_height() - 480) // 2
        dlg.geometry(f"+{x}+{y}")

        pad = {"padx": 24, "pady": (0, 12)}

        ctk.CTkLabel(dlg, text=title, font=("Segoe UI Bold", 16),
                     text_color=COLORS["text"]).pack(pady=(20, 16))

        # Name
        ctk.CTkLabel(dlg, text="Session name", font=("Segoe UI Semibold", 12),
                     text_color=COLORS["text_dim"], anchor="w").pack(fill="x", **pad)
        name_entry = ctk.CTkEntry(dlg, font=("Segoe UI", 13), height=36,
                                   fg_color=COLORS["surface"], border_color=COLORS["border"],
                                   text_color=COLORS["text"])
        name_entry.pack(fill="x", **pad)
        if session:
            name_entry.insert(0, session.name)

        # Directory
        ctk.CTkLabel(dlg, text="Working directory", font=("Segoe UI Semibold", 12),
                     text_color=COLORS["text_dim"], anchor="w").pack(fill="x", **pad)
        dir_frame = ctk.CTkFrame(dlg, fg_color="transparent")
        dir_frame.pack(fill="x", **pad)
        dir_entry = ctk.CTkEntry(dir_frame, font=("Segoe UI", 13), height=36,
                                  fg_color=COLORS["surface"], border_color=COLORS["border"],
                                  text_color=COLORS["text"])
        dir_entry.pack(side="left", fill="x", expand=True, padx=(0, 8))
        if session:
            dir_entry.insert(0, session.directory)

        def browse():
            d = filedialog.askdirectory(parent=dlg)
            if d:
                dir_entry.delete(0, "end")
                dir_entry.insert(0, d)

        ctk.CTkButton(dir_frame, text="Browse", width=80, height=36,
                       fg_color=COLORS["surface2"], hover_color=COLORS["border"],
                       text_color=COLORS["text"], border_width=1, border_color=COLORS["border"],
                       command=browse).pack(side="left")

        # Prompt
        ctk.CTkLabel(dlg, text="Prompt", font=("Segoe UI Semibold", 12),
                     text_color=COLORS["text_dim"], anchor="w").pack(fill="x", **pad)
        prompt_text = ctk.CTkTextbox(dlg, font=("Segoe UI", 13), height=80,
                                      fg_color=COLORS["surface"], border_color=COLORS["border"],
                                      text_color=COLORS["text"], border_width=1, corner_radius=8)
        prompt_text.pack(fill="x", **pad)
        if session:
            prompt_text.insert("1.0", session.prompt)

        # Allowed tools
        ctk.CTkLabel(dlg, text="Allowed tools", font=("Segoe UI Semibold", 12),
                     text_color=COLORS["text_dim"], anchor="w").pack(fill="x", **pad)
        tools_entry = ctk.CTkEntry(dlg, font=("Segoe UI", 12), height=32,
                                    fg_color=COLORS["surface"], border_color=COLORS["border"],
                                    text_color=COLORS["text_dim"])
        tools_entry.pack(fill="x", **pad)
        tools_entry.insert(0, session.allowed_tools if session else DEFAULT_ALLOWED_TOOLS)

        # Buttons
        btn_frame = ctk.CTkFrame(dlg, fg_color="transparent")
        btn_frame.pack(fill="x", padx=24, pady=(8, 20))

        def save():
            n = name_entry.get().strip()
            d = dir_entry.get().strip()
            p = prompt_text.get("1.0", "end").strip()
            t = tools_entry.get().strip()
            if not n:
                messagebox.showwarning("Warning", "Name is required.", parent=dlg)
                return
            if session:
                session.name = n
                session.directory = d
                session.prompt = p
                session.allowed_tools = t
            else:
                self.sessions.append(Session(n, d, p, t))
            self._rebuild_session_list()
            self._save_sessions()
            dlg.destroy()

        ctk.CTkButton(btn_frame, text="Save", width=120, height=38,
                       font=("Segoe UI Semibold", 13),
                       fg_color=COLORS["accent"], hover_color=COLORS["accent_hover"],
                       command=save).pack(side="right", padx=(8, 0))

        ctk.CTkButton(btn_frame, text="Cancel", width=100, height=38,
                       font=("Segoe UI Semibold", 13),
                       fg_color=COLORS["surface2"], hover_color=COLORS["border"],
                       text_color=COLORS["text_dim"],
                       command=dlg.destroy).pack(side="right")

    def _remove_session(self):
        if self.selected_index is None:
            return
        session = self.sessions[self.selected_index]
        if session.status == "running":
            messagebox.showwarning("Warning", "Stop the session before removing it.")
            return
        idx = self.selected_index
        self.sessions.pop(idx)
        # Clean up tab textbox
        if idx in self.tab_textboxes:
            self.tab_textboxes[idx].destroy()
            del self.tab_textboxes[idx]
        # Rebuild textbox index mapping
        new_map = {}
        for k, v in self.tab_textboxes.items():
            new_key = k if k < idx else k - 1
            new_map[new_key] = v
        self.tab_textboxes = new_map
        self.selected_index = None
        self._rebuild_session_list()
        self._save_sessions()
        self.output_title.configure(text="Select a session")
        self.placeholder.place(relx=0.5, rely=0.5, anchor="center")

    # ── Running Sessions ────────────────────────────────────────────────

    def _build_command(self, session: Session) -> list[str]:
        cmd = [CLAUDE_CMD, "-p", session.prompt, "--output-format", "stream-json"]
        if session.allowed_tools:
            cmd.extend(["--allowedTools", session.allowed_tools])
        if session.max_turns > 0:
            cmd.extend(["--max-turns", str(session.max_turns)])
        return cmd

    def _run_session(self, session: Session, index: int):
        cmd = self._build_command(session)
        ts = datetime.now().strftime("%H:%M:%S")
        session.output = f"[{ts}] Starting session...\n[{ts}] Directory: {session.directory}\n"
        session.output += "\u2500" * 60 + "\n"
        session.status = "running"
        self.after(0, self._rebuild_session_list)

        try:
            process = subprocess.Popen(
                cmd,
                cwd=session.directory or None,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                bufsize=1,
                creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
            )
            session.process = process
            session.pid = process.pid

            for line in process.stdout:
                line_stripped = line.strip()
                if line_stripped:
                    try:
                        data = json.loads(line_stripped)
                        msg_type = data.get("type", "")
                        if msg_type == "assistant" and "message" in data:
                            content = data["message"].get("content", [])
                            for block in content:
                                if isinstance(block, dict):
                                    if block.get("type") == "text":
                                        session.output += block["text"] + "\n"
                                    elif block.get("type") == "tool_use":
                                        tool = block.get("name", "?")
                                        session.output += f"\n[\u2192 {tool}]\n"
                        elif msg_type == "result":
                            result_text = data.get("result", "")
                            session.output += f"\n{'━' * 60}\n{result_text}\n"
                    except json.JSONDecodeError:
                        session.output += line
                else:
                    session.output += "\n"

                if self.selected_index == index:
                    self.after(0, self._refresh_output)

            process.wait()
            exit_code = process.returncode
            ts = datetime.now().strftime("%H:%M:%S")
            session.output += f"\n{'━' * 60}\n[{ts}] Finished (exit code: {exit_code})\n"
            session.status = "finished" if exit_code == 0 else "error"

        except FileNotFoundError:
            session.output += "\n[ERROR] 'claude' not found on PATH\n"
            session.status = "error"
        except Exception as e:
            session.output += f"\n[ERROR] {e}\n"
            session.status = "error"
        finally:
            session.process = None
            self.after(0, self._rebuild_session_list)
            if self.selected_index == index:
                self.after(0, self._refresh_output)

    def _start_session(self, index):
        session = self.sessions[index]
        if session.status == "running":
            return
        if not session.prompt:
            messagebox.showwarning("Warning", f"Session '{session.name}' has no prompt.")
            return
        session.thread = threading.Thread(target=self._run_session, args=(session, index), daemon=True)
        session.thread.start()

    def _stop_session(self, index):
        session = self.sessions[index]
        if session.process and session.status == "running":
            ts = datetime.now().strftime("%H:%M:%S")
            session.output += f"\n[{ts}] Stopping...\n"
            try:
                session.process.terminate()
            except (ProcessLookupError, OSError):
                pass
            session.status = "stopped"
            self._rebuild_session_list()
            if self.selected_index == index:
                self._refresh_output()

    def _start_selected(self):
        if self.selected_index is not None:
            self._start_session(self.selected_index)

    def _stop_selected(self):
        if self.selected_index is not None:
            self._stop_session(self.selected_index)

    def _start_all(self):
        for i in range(len(self.sessions)):
            if self.sessions[i].status != "running" and self.sessions[i].source != "detected":
                self._start_session(i)

    def _stop_all(self):
        for i in range(len(self.sessions)):
            if self.sessions[i].status == "running":
                self._stop_session(i)

    # ── Quick Prompt ────────────────────────────────────────────────────

    def _run_quick_prompt(self):
        prompt = self.quick_prompt.get().strip()
        if not prompt or self.selected_index is None:
            return
        session = self.sessions[self.selected_index]
        session.prompt = prompt
        self._start_session(self.selected_index)
        self.quick_prompt.delete(0, "end")

    def _run_quick_prompt_all(self):
        prompt = self.quick_prompt.get().strip()
        if not prompt:
            return
        for i, session in enumerate(self.sessions):
            if session.source != "detected":
                session.prompt = prompt
                if session.status != "running":
                    self._start_session(i)
        self.quick_prompt.delete(0, "end")

    # ── Open Terminal / Folder ──────────────────────────────────────────

    def _open_terminal(self):
        if self.selected_index is None:
            return
        session = self.sessions[self.selected_index]
        if session.directory:
            subprocess.Popen(["wt", "-d", session.directory],
                             creationflags=subprocess.CREATE_NO_WINDOW)

    def _open_folder(self):
        if self.selected_index is None:
            return
        session = self.sessions[self.selected_index]
        if session.directory:
            os.startfile(session.directory)

    # ── Persistence ─────────────────────────────────────────────────────

    def _save_sessions(self):
        data = [s.to_dict() for s in self.sessions if s.source == "manual"]
        with open(CONFIG_FILE, "w", encoding="utf-8") as f:
            json.dump(data, f, indent=2, ensure_ascii=False)

    def _load_sessions(self):
        if os.path.exists(CONFIG_FILE):
            try:
                with open(CONFIG_FILE, "r", encoding="utf-8") as f:
                    data = json.load(f)
                self.sessions = [Session.from_dict(d) for d in data]
            except (json.JSONDecodeError, KeyError):
                self.sessions = []


# ── Entry Point ─────────────────────────────────────────────────────────────

if __name__ == "__main__":
    app = OrchestratorApp()
    app.mainloop()

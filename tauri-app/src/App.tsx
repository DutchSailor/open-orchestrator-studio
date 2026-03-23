import { useState, useEffect, useCallback, useRef } from "react";
import { Terminal, FolderOpen, Code, Send, Plus, ChevronDown, ChevronRight, Bot } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import TitleBar from "./components/TitleBar";
import Ribbon from "./components/ribbon/Ribbon";
import StatusBar from "./components/StatusBar";
import Backstage from "./components/backstage/Backstage";
import SettingsDialog, { applyTheme } from "./components/settings/SettingsDialog";
import FeedbackDialog from "./components/feedback/FeedbackDialog";
import OutputPanel from "./components/sessions/OutputPanel";
import OrchestratorPanel from "./components/orchestrator/OrchestratorPanel";
import { useStore } from "./state/sessionStore";
import type { SessionSummary } from "./state/sessionStore";
import { getSetting } from "./store";
import type { ViewMode } from "./components/ribbon/HomeTab";
import "./themes.css";
import "./App.css";

function App() {
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [backstageOpen, setBackstageOpen] = useState(false);
  const [feedbackOpen, setFeedbackOpen] = useState(false);
  const [theme, setTheme] = useState("openaec");
  const [sidebarWidth, setSidebarWidth] = useState(340);
  const isResizing = useRef(false);

  const [promptInput, setPromptInput] = useState("");
  const [viewMode, setViewMode] = useState<ViewMode>("terminal");
  const [orchestratorExpanded, setOrchestratorExpanded] = useState(true);
  const [sessionsExpanded, setSessionsExpanded] = useState(true);
  const { sessions, sessionList, selectedId, init, selectSession, sendPrompt, openTerminal, openFolder } = useStore();

  const selectedSession = selectedId ? sessions.get(selectedId) : undefined;

  useEffect(() => {
    getSetting("theme", "openaec").then((saved) => {
      setTheme(saved); applyTheme(saved);
    }).catch(() => applyTheme("openaec"));

    import("@tauri-apps/api/window").then(({ getCurrentWindow }) => {
      getCurrentWindow().show();
    }).catch(() => {});

    init().catch(console.error);
  }, []);

  const handleSidebarResize = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    isResizing.current = true;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
    const onMove = (ev: MouseEvent) => {
      if (isResizing.current) setSidebarWidth(Math.max(240, Math.min(600, ev.clientX)));
    };
    const onUp = () => {
      isResizing.current = false;
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("mouseup", onUp);
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp);
  }, []);

  return (
    <>
      <TitleBar onSettingsClick={() => setSettingsOpen(true)} onFeedbackClick={() => setFeedbackOpen(true)} />
      <Ribbon
        onFileTabClick={() => setBackstageOpen(true)}
        onSettingsClick={() => setSettingsOpen(true)}
        viewMode={viewMode}
        onViewModeChange={setViewMode}
      />

      <div className="flex flex-1 min-h-0 overflow-hidden">
        {/* ── Left Sidebar: Orchestrator + Sessions ──────── */}
        <aside
          className="flex flex-col border-r border-white/5 bg-[#0f0f1a] relative shrink-0 min-w-0"
          style={{ width: sidebarWidth, maxWidth: "45vw" }}
        >
          {/* Orchestrator section */}
          <div className="border-b border-white/5">
            <button
              onClick={() => setOrchestratorExpanded(!orchestratorExpanded)}
              className="flex items-center gap-2 w-full px-3 py-2 text-left hover:bg-white/[0.03] transition-colors"
            >
              {orchestratorExpanded
                ? <ChevronDown className="w-3 h-3 text-gray-500" />
                : <ChevronRight className="w-3 h-3 text-gray-500" />
              }
              <Bot className="w-3.5 h-3.5 text-purple-400" />
              <span className="text-[12px] font-semibold text-gray-300">Orchestrator</span>
            </button>
            {orchestratorExpanded && (
              <div className="max-h-[50vh] overflow-y-auto">
                <OrchestratorPanel />
              </div>
            )}
          </div>

          {/* Sessions section */}
          <div className="flex items-center justify-between px-3 py-2 border-b border-white/5">
            <button
              onClick={() => setSessionsExpanded(!sessionsExpanded)}
              className="flex items-center gap-2 hover:text-gray-200 transition-colors"
            >
              {sessionsExpanded
                ? <ChevronDown className="w-3 h-3 text-gray-500" />
                : <ChevronRight className="w-3 h-3 text-gray-500" />
              }
              <span className="text-[12px] font-semibold text-gray-300">Sessions</span>
              <span className="text-[10px] text-gray-600">{sessionList.length}</span>
            </button>
            <button
              onClick={() => invoke("create_session", { directory: "" }).catch(console.error)}
              className="p-1 rounded-md hover:bg-white/10 text-gray-400 hover:text-gray-200 transition-colors"
              title="New Claude Code session"
            >
              <Plus className="w-3.5 h-3.5" />
            </button>
          </div>

          {sessionsExpanded && (
            <div className="flex-1 overflow-y-auto px-2 py-1.5 space-y-0.5">
              {sessionList.length === 0 ? (
                <div className="flex flex-col items-center justify-center h-full text-gray-600 text-[11px] text-center px-4">
                  <p className="mb-1">Waiting for sessions...</p>
                  <p className="text-[10px]">Claude Code sessions will appear automatically</p>
                </div>
              ) : (
                sessionList.map((s) => (
                  <SessionItem
                    key={s.id}
                    summary={s}
                    selected={s.id === selectedId}
                    onSelect={() => selectSession(s.id)}
                    onTerminal={() => openTerminal(s.id)}
                    onFolder={() => openFolder(s.id)}
                  />
                ))
              )}
            </div>
          )}

          {/* Resize handle */}
          <div onMouseDown={handleSidebarResize}
               className="absolute top-0 right-0 bottom-0 w-[5px] cursor-col-resize z-10
                          hover:bg-indigo-500/30 active:bg-indigo-500/40 transition-colors" />
        </aside>

        {/* ── Main Panel ───────────────────────────────── */}
        <div className="flex-1 flex flex-col bg-[#12121f] min-w-0">
          <div className="flex items-center justify-between px-3 py-2 border-b border-white/5 gap-2">
            <div className="flex items-center gap-2 min-w-0 flex-1">
              <h3 className="text-[13px] font-semibold text-gray-200 truncate">
                {selectedSession?.summary.name || "Select a session"}
              </h3>
              {selectedSession?.summary.directory && (
                <span className="text-[10px] text-gray-600 truncate hidden sm:inline">{selectedSession.summary.directory}</span>
              )}
            </div>
            <div className="flex items-center gap-0.5 shrink-0">
              {selectedSession && (
                <>
                  <button onClick={() => openTerminal(selectedId!)}
                          className="p-1.5 rounded-md hover:bg-white/10 text-gray-400" title="Open Terminal">
                    <Terminal className="w-3.5 h-3.5" />
                  </button>
                  <button onClick={() => openFolder(selectedId!)}
                          className="p-1.5 rounded-md hover:bg-white/10 text-gray-400" title="Open Folder">
                    <FolderOpen className="w-3.5 h-3.5" />
                  </button>
                </>
              )}
            </div>
          </div>

          <OutputPanel
            output={selectedSession?.output || ""}
            sessionName={selectedSession?.summary.name}
            viewMode={viewMode}
          />

          {/* Prompt input */}
          {selectedId && (
            <div className="flex items-center gap-2 px-3 py-2 border-t border-white/5 bg-[#0f0f1a]">
              <input
                type="text"
                value={promptInput}
                onChange={(e) => setPromptInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && promptInput.trim()) {
                    sendPrompt(selectedId, promptInput.trim());
                    setPromptInput("");
                  }
                }}
                placeholder="Send a prompt to this session..."
                className="flex-1 min-w-0 px-3 py-1.5 rounded-lg bg-white/[0.05] border border-white/10 text-[12px] text-gray-200
                           placeholder:text-gray-600 focus:outline-none focus:ring-1 focus:ring-indigo-500/40"
              />
              <button
                onClick={() => {
                  if (promptInput.trim()) {
                    sendPrompt(selectedId, promptInput.trim());
                    setPromptInput("");
                  }
                }}
                disabled={!promptInput.trim()}
                className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-[11px] font-semibold shrink-0
                           bg-indigo-600 hover:bg-indigo-500 text-white transition-colors
                           disabled:opacity-40 disabled:cursor-not-allowed"
              >
                <Send className="w-3 h-3" /> Send
              </button>
            </div>
          )}
        </div>
      </div>

      <StatusBar />
      <Backstage open={backstageOpen} onClose={() => setBackstageOpen(false)} onOpenSettings={() => setSettingsOpen(true)} />
      <SettingsDialog open={settingsOpen} onClose={() => setSettingsOpen(false)} theme={theme} onThemeChange={setTheme} />
      <FeedbackDialog open={feedbackOpen} onClose={() => setFeedbackOpen(false)} />
    </>
  );
}

// ── Session Item Component ─────────────────────────────────────────────────

function SessionItem({ summary, selected, onSelect, onTerminal, onFolder }: {
  summary: SessionSummary;
  selected: boolean;
  onSelect: () => void;
  onTerminal: () => void;
  onFolder: () => void;
}) {
  const shortDir = summary.directory.length > 35
    ? "..." + summary.directory.slice(-32)
    : summary.directory;

  return (
    <div
      onClick={onSelect}
      className={`
        group flex items-center gap-2 px-2.5 py-1.5 rounded-lg cursor-pointer transition-all duration-150
        ${selected ? "bg-white/[0.08] ring-1 ring-indigo-500/50" : "bg-white/[0.03] hover:bg-white/[0.06]"}
      `}
    >
      <Code className={`w-3.5 h-3.5 shrink-0 ${
        summary.claude_status === "waiting" ? "text-amber-400 animate-pulse" :
        summary.claude_status === "busy" ? "text-emerald-400" :
        "text-indigo-400"
      }`} />

      <div className="flex-1 min-w-0">
        <div className="flex items-center gap-1.5">
          <span className="text-[12px] font-medium text-gray-100 truncate">{summary.name}</span>
          {summary.claude_status === "waiting" && (
            <span className="text-[9px] text-amber-400 bg-amber-500/10 px-1.5 py-0.5 rounded animate-pulse shrink-0">WAITING</span>
          )}
          {summary.claude_status === "busy" && (
            <span className="text-[9px] text-emerald-400 bg-emerald-500/10 px-1.5 py-0.5 rounded shrink-0">BUSY</span>
          )}
          {summary.claude_status === "idle" && summary.output_len > 0 && (
            <span className="w-1.5 h-1.5 rounded-full bg-emerald-400 shrink-0" />
          )}
        </div>
        {shortDir && <div className="text-[10px] text-gray-600 truncate">{shortDir}</div>}
      </div>

      {/* Hover actions */}
      <div className="flex items-center gap-0.5 opacity-0 group-hover:opacity-100 transition-opacity shrink-0">
        <button onClick={(e) => { e.stopPropagation(); onTerminal(); }}
                className="p-1 rounded hover:bg-white/10 text-gray-400" title="Terminal">
          <Terminal className="w-3 h-3" />
        </button>
        <button onClick={(e) => { e.stopPropagation(); onFolder(); }}
                className="p-1 rounded hover:bg-white/10 text-gray-400" title="Folder">
          <FolderOpen className="w-3 h-3" />
        </button>
      </div>
    </div>
  );
}

export default App;

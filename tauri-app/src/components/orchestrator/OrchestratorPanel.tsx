import { useEffect, useRef, useState } from "react";
import { Play, Square, Send, Cpu, ChevronDown, ChevronRight, MessageSquare } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { useOrchestratorStore } from "../../state/orchestratorStore";
import { useStore } from "../../state/sessionStore";

/** Mini mirror of a session's output — same HTML + CSS as the main panel */
function SessionMirror({ sessionId, directory }: { sessionId: string; directory: string }) {
  const output = useStore((s) => s.sessions.get(sessionId)?.output || "");
  const loaded = useStore((s) => s.sessions.get(sessionId)?.loaded || false);
  const divRef = useRef<HTMLDivElement>(null);

  // Auto-scroll to bottom when output changes
  useEffect(() => {
    if (divRef.current) {
      divRef.current.scrollTop = divRef.current.scrollHeight;
    }
  }, [output]);

  return (
    <div className="border-t border-white/5">
      <div className="text-[9px] text-gray-600 px-3 mt-1 truncate">{directory}</div>
      {!loaded ? (
        <div className="text-[10px] text-gray-500 px-3 py-2">Loading...</div>
      ) : output ? (
        <div
          ref={divRef}
          className="max-h-[300px] overflow-y-auto session-output"
          style={{ padding: "8px 10px", fontSize: "11px", lineHeight: "1.6" }}
          dangerouslySetInnerHTML={{ __html: output }}
        />
      ) : (
        <div className="text-[10px] text-gray-600 italic px-3 py-2">No output yet</div>
      )}
    </div>
  );
}

export default function OrchestratorPanel() {
  const { sessionSnapshots, init, pollSnapshots } = useOrchestratorStore();
  const { sessionList, sessions, selectSession, sendPrompt } = useStore();

  const [orchestratorSessionId, setOrchestratorSessionId] = useState<string | null>(null);
  const [goal, setGoal] = useState("");
  const [showSessions, setShowSessions] = useState(true);
  const [expandedSessions, setExpandedSessions] = useState<Set<string>>(new Set());

  useEffect(() => { init(); }, []);

  // Find the orchestrator session (marked by name containing "orchestrator")
  const orchestratorSession = orchestratorSessionId
    ? sessions.get(orchestratorSessionId)
    : undefined;

  const toggleSession = (id: string) => {
    setExpandedSessions((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id); else next.add(id);
      return next;
    });
  };

  const startOrchestrator = async () => {
    try {
      await invoke<string>("start_orchestrator_session");
      // Mark as pending — will auto-detect the newest session
      setOrchestratorSessionId("pending");
    } catch (e) {
      console.error("Failed to start orchestrator session:", e);
    }
  };

  // Auto-start orchestrator on first mount if none active
  useEffect(() => {
    if (!orchestratorSessionId && sessionList.length === 0) {
      // Don't auto-start, wait for user
    }
  }, []);

  // Auto-detect: if orchestratorSessionId is "pending", pick the newest session
  useEffect(() => {
    if (orchestratorSessionId === "pending" && sessionList.length > 0) {
      const newest = sessionList[sessionList.length - 1];
      setOrchestratorSessionId(newest.id);
    }
  }, [sessionList, orchestratorSessionId]);

  const sendGoal = () => {
    if (!orchestratorSessionId || !goal.trim()) return;

    // Build a prompt that includes session state
    const sessionContext = sessionSnapshots.map((s) => {
      const lines = s.last_output_lines.slice(-5).join("\n");
      return `SESSION "${s.name}" (id: ${s.id.slice(0, 8)}, dir: ${s.directory})\n  Status: ${s.status}\n  Recent:\n${lines}`;
    }).join("\n\n");

    const prompt = `You are an orchestrator managing multiple Claude Code sessions.

ACTIVE SESSIONS:
${sessionContext || "(no sessions yet)"}

USER'S GOAL: ${goal}

Analyze the sessions and tell me what prompts to send to which sessions. Be specific.`;

    sendPrompt(orchestratorSessionId, prompt);
  };

  const sendInstruction = (instruction: string) => {
    if (!orchestratorSessionId || !instruction.trim()) return;
    sendPrompt(orchestratorSessionId, instruction);
  };

  return (
    <div className="flex flex-col text-[12px]">
      {/* ── Orchestrator Session ──────────────────────────── */}
      <div className="border-b border-white/5 px-3 py-2 space-y-2">
        {!orchestratorSessionId || orchestratorSessionId === "pending" ? (
          <button
            onClick={startOrchestrator}
            className="flex items-center justify-center gap-1.5 w-full px-3 py-2 rounded-lg text-[11px] font-semibold
                       bg-purple-600 hover:bg-purple-500 text-white transition-colors"
          >
            <Play className="w-3 h-3" /> Start Orchestrator Session
          </button>
        ) : (
          <>
            <div className="flex items-center gap-2">
              <span className="w-2 h-2 rounded-full bg-emerald-400" />
              <span className="text-[11px] text-gray-400">
                Claude Code orchestrator active
              </span>
              <button
                onClick={() => { setOrchestratorSessionId(null); }}
                className="ml-auto p-1 rounded hover:bg-white/10 text-gray-500"
                title="Disconnect orchestrator"
              >
                <Square className="w-3 h-3" />
              </button>
            </div>

            {/* Assign to existing session */}
            <select
              value={orchestratorSessionId}
              onChange={(e) => {
                setOrchestratorSessionId(e.target.value);
                selectSession(e.target.value);
              }}
              className="w-full px-2 py-1 rounded bg-white/[0.05] border border-white/10 text-gray-200
                         text-[11px] focus:outline-none focus:ring-1 focus:ring-purple-500/40"
            >
              {sessionList.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name || s.id.slice(0, 12)}
                </option>
              ))}
            </select>
          </>
        )}

        {/* Goal input */}
        <div className="space-y-1">
          <label className="text-[10px] text-gray-600 uppercase tracking-wider">Goal</label>
          <textarea
            value={goal}
            onChange={(e) => setGoal(e.target.value)}
            placeholder="What should the orchestrator coordinate across sessions?"
            rows={2}
            className="w-full px-2 py-1 rounded bg-white/[0.05] border border-white/10 text-gray-200
                       text-[11px] resize-none focus:outline-none focus:ring-1 focus:ring-purple-500/40
                       placeholder:text-gray-600"
          />
          <button
            onClick={sendGoal}
            disabled={!orchestratorSessionId || orchestratorSessionId === "pending" || !goal.trim()}
            className="flex items-center justify-center gap-1.5 w-full px-3 py-1.5 rounded-lg text-[11px] font-semibold
                       bg-indigo-600 hover:bg-indigo-500 text-white transition-colors
                       disabled:opacity-40 disabled:cursor-not-allowed"
          >
            <Send className="w-3 h-3" /> Send Goal to Orchestrator
          </button>
        </div>

        {/* Quick actions */}
        {orchestratorSessionId && orchestratorSessionId !== "pending" && (
          <div className="flex flex-wrap gap-1">
            <button
              onClick={() => sendInstruction("Give me a status update on all sessions.")}
              className="px-2 py-1 rounded bg-white/[0.04] border border-white/10 text-[10px] text-gray-400
                         hover:bg-white/[0.08] hover:text-gray-200 transition-colors"
            >
              Status update
            </button>
            <button
              onClick={() => sendInstruction("Send the next instructions to all idle sessions.")}
              className="px-2 py-1 rounded bg-white/[0.04] border border-white/10 text-[10px] text-gray-400
                         hover:bg-white/[0.08] hover:text-gray-200 transition-colors"
            >
              Push all
            </button>
            <button
              onClick={() => sendInstruction("Summarize what has been accomplished so far.")}
              className="px-2 py-1 rounded bg-white/[0.04] border border-white/10 text-[10px] text-gray-400
                         hover:bg-white/[0.08] hover:text-gray-200 transition-colors"
            >
              Summary
            </button>
          </div>
        )}
      </div>

      {/* ── Sessions Overview ───────────────────────────── */}
      <div className="border-b border-white/5">
        <button
          onClick={() => { setShowSessions(!showSessions); pollSnapshots(); }}
          className="flex items-center gap-2 w-full px-3 py-2 text-left hover:bg-white/[0.03] transition-colors"
        >
          {showSessions ? <ChevronDown className="w-3 h-3 text-gray-500" /> : <ChevronRight className="w-3 h-3 text-gray-500" />}
          <MessageSquare className="w-3.5 h-3.5 text-blue-400" />
          <span className="text-[10px] text-gray-400 uppercase tracking-wider font-semibold">
            Sessions ({sessionSnapshots.length})
          </span>
        </button>

        {showSessions && (
          <div className="px-2 pb-2 space-y-1">
            {sessionSnapshots.length === 0 ? (
              <div className="px-3 py-2 text-[11px] text-gray-600">
                No active sessions detected
              </div>
            ) : (
              sessionSnapshots.map((s) => (
                <div key={s.id} className="rounded-md bg-white/[0.02] border border-white/5 overflow-hidden">
                  <button
                    onClick={() => toggleSession(s.id)}
                    className="flex items-center gap-2 w-full px-3 py-1.5 text-left hover:bg-white/[0.03] transition-colors"
                  >
                    {expandedSessions.has(s.id)
                      ? <ChevronDown className="w-3 h-3 text-gray-500 shrink-0" />
                      : <ChevronRight className="w-3 h-3 text-gray-500 shrink-0" />
                    }
                    <Cpu className="w-3 h-3 text-indigo-400 shrink-0" />
                    <span className="text-[11px] text-gray-300 font-medium truncate">{s.name || s.id.slice(0, 8)}</span>
                    {s.id === orchestratorSessionId && (
                      <span className="text-[9px] text-purple-400 bg-purple-500/10 px-1.5 py-0.5 rounded shrink-0">ORCH</span>
                    )}
                  </button>

                  {expandedSessions.has(s.id) && (
                    <SessionMirror sessionId={s.id} directory={s.directory} />
                  )}
                </div>
              ))
            )}
          </div>
        )}
      </div>
    </div>
  );
}

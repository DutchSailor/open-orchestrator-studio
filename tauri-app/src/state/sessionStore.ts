import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// ── Types ──────────────────────────────────────────────────────────────────

export interface SessionSummary {
  id: string;
  name: string;
  directory: string;
  is_claude: boolean;
  claude_status: string;
  pid: number;
  terminal_group: number;
  output_len: number;
  has_new_content: boolean;
}

export interface SessionState {
  summary: SessionSummary;
  output: string;       // accumulated HTML output
  loaded: boolean;      // has full output been loaded?
}

// ── Store ──────────────────────────────────────────────────────────────────

interface Store {
  sessions: Map<string, SessionState>;
  sessionList: SessionSummary[];  // ordered list for sidebar
  selectedId: string | null;

  // Actions
  init: () => Promise<void>;
  selectSession: (id: string) => void;
  getOutput: (id: string) => string;

  // Actions
  sendPrompt: (id: string, prompt: string) => Promise<void>;

  // Utilities
  openTerminal: (id: string) => Promise<void>;
  openFolder: (id: string) => Promise<void>;
}

let initialized = false;

export const useStore = create<Store>((set, get) => ({
  sessions: new Map(),
  sessionList: [],
  selectedId: null,

  init: async () => {
    if (initialized) return;
    initialized = true;

    // 1. Listen for session list updates from backend
    await listen<SessionSummary[]>("sessions-update", (event) => {
      const summaries = event.payload;

      set((state) => {
        const newMap = new Map(state.sessions);

        for (const s of summaries) {
          const existing = newMap.get(s.id);
          if (existing) {
            // Update summary, keep output
            newMap.set(s.id, { ...existing, summary: s });
          } else {
            // New session
            newMap.set(s.id, { summary: s, output: "", loaded: false });
          }
        }

        return { sessions: newMap, sessionList: summaries };
      });
    });

    // 2. Listen for content deltas — we need to listen per session
    //    But we don't know session IDs yet. Use a wildcard approach:
    //    The backend emits "session-content-{id}". We'll register listeners
    //    dynamically when sessions appear.

    // Poll for new session IDs, register content listeners, and auto-load output
    const registeredListeners = new Set<string>();

    setInterval(() => {
      const { sessionList } = get();
      for (const s of sessionList) {
        if (registeredListeners.has(s.id)) continue;
        registeredListeners.add(s.id);

        // Auto-load full output for ALL sessions (not just selected)
        const session = get().sessions.get(s.id);
        if (session && !session.loaded) {
          invoke<string>("get_session_output", { sessionId: s.id })
            .then((output) => {
              set((state) => {
                const newMap = new Map(state.sessions);
                const existing = newMap.get(s.id);
                if (existing && !existing.loaded) {
                  newMap.set(s.id, { ...existing, output, loaded: true });
                }
                return { sessions: newMap };
              });
            })
            .catch(() => {});
        }

        // Listen for new content deltas
        listen<string>(`session-content-${s.id}`, (event) => {
          const delta = event.payload;
          if (!delta) return;

          set((state) => {
            const newMap = new Map(state.sessions);
            const existing = newMap.get(s.id);
            if (existing) {
              newMap.set(s.id, {
                ...existing,
                output: existing.output + delta,
                loaded: true,
              });
            }
            return { sessions: newMap };
          });
        });
      }
    }, 500);
  },

  selectSession: (id) => {
    set({ selectedId: id });

    // Load full output if not loaded yet
    const session = get().sessions.get(id);
    if (session && !session.loaded) {
      invoke<string>("get_session_output", { sessionId: id })
        .then((output) => {
          set((state) => {
            const newMap = new Map(state.sessions);
            const existing = newMap.get(id);
            if (existing) {
              newMap.set(id, { ...existing, output, loaded: true });
            }
            return { sessions: newMap };
          });
        })
        .catch(() => {});
    }
  },

  getOutput: (id) => {
    return get().sessions.get(id)?.output || "";
  },

  sendPrompt: async (id, prompt) => {
    const session = get().sessions.get(id);
    if (!session) return;
    try {
      await invoke("send_prompt", {
        sessionId: session.summary.id,
        prompt,
        cwd: session.summary.directory,
      });
    } catch (e) {
      console.error("Failed to send prompt:", e);
    }
  },

  openTerminal: async (id) => {
    const session = get().sessions.get(id);
    if (session?.summary.directory) {
      await invoke("open_terminal", { directory: session.summary.directory });
    }
  },

  openFolder: async (id) => {
    const session = get().sessions.get(id);
    if (session?.summary.directory) {
      await invoke("open_folder", { directory: session.summary.directory });
    }
  },
}));

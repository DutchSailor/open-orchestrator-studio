import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface OrchestratorConfig {
  enabled: boolean;
  endpoint: string;
  model: string;
  interval_secs: number;
  goal: string;
}

export interface OrchestratorAction {
  action: string;
  session_id: string;
  prompt: string;
  reason: string;
}

export interface OrchestratorStatus {
  running: boolean;
  last_action: OrchestratorAction | null;
  last_error: string | null;
  cycle_count: number;
}

export interface SessionSnapshot {
  id: string;
  name: string;
  directory: string;
  status: string;
  last_output_lines: string[];
  html_output: string;
}

interface OrchestratorStore {
  config: OrchestratorConfig;
  status: OrchestratorStatus;
  ollamaModels: string[];
  ollamaConnected: boolean;
  actionLog: OrchestratorAction[];
  sessionSnapshots: SessionSnapshot[];

  init: () => Promise<void>;
  loadConfig: () => Promise<void>;
  saveConfig: (config: OrchestratorConfig) => Promise<void>;
  checkOllama: () => Promise<void>;
  pollStatus: () => Promise<void>;
  pollSnapshots: () => Promise<void>;
}

let initialized = false;

export const useOrchestratorStore = create<OrchestratorStore>((set, get) => ({
  config: {
    enabled: false,
    endpoint: "http://localhost:11434",
    model: "",
    interval_secs: 10,
    goal: "",
  },
  status: {
    running: false,
    last_action: null,
    last_error: null,
    cycle_count: 0,
  },
  ollamaModels: [],
  ollamaConnected: false,
  actionLog: [],
  sessionSnapshots: [],

  init: async () => {
    if (initialized) return;
    initialized = true;

    // Listen for orchestrator actions
    await listen<OrchestratorAction>("orchestrator-action", (event) => {
      set((state) => ({
        actionLog: [...state.actionLog.slice(-49), event.payload],
      }));
    });

    // Listen for errors
    await listen<string>("orchestrator-error", (event) => {
      set((state) => ({
        status: { ...state.status, last_error: event.payload },
      }));
    });

    // Load config from backend
    await get().loadConfig();
    await get().checkOllama();

    // Poll status and snapshots every 3s
    setInterval(() => {
      get().pollStatus();
      get().pollSnapshots();
    }, 3000);

    // Initial snapshot load
    await get().pollSnapshots();
  },

  loadConfig: async () => {
    try {
      const config = await invoke<OrchestratorConfig>("get_orchestrator_config");
      set({ config });
    } catch {}
  },

  saveConfig: async (config) => {
    try {
      await invoke("set_orchestrator_config", { config });
      set({ config });
    } catch (e) {
      console.error("Failed to save orchestrator config:", e);
    }
  },

  checkOllama: async () => {
    try {
      const endpoint = get().config.endpoint;
      const models = await invoke<string[]>("check_ollama", { endpoint });
      set({ ollamaModels: models, ollamaConnected: true });
    } catch {
      set({ ollamaModels: [], ollamaConnected: false });
    }
  },

  pollStatus: async () => {
    try {
      const status = await invoke<OrchestratorStatus>("get_orchestrator_status");
      set({ status });
    } catch {}
  },

  pollSnapshots: async () => {
    try {
      const snapshots = await invoke<SessionSnapshot[]>("get_session_snapshots");
      set({ sessionSnapshots: snapshots });
    } catch {}
  },
}));

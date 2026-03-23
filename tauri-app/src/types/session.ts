export interface SessionConfig {
  id: string;
  name: string;
  directory: string;
  prompt: string;
  allowed_tools: string;
  max_turns: number;
}

export type SessionStatus = "stopped" | "running" | "finished" | "error" | "detected";

export interface Session {
  config: SessionConfig;
  status: SessionStatus;
  output: string;
  pid?: number;
  source: "manual" | "detected";
  terminalWindow?: string;
  terminalTitle?: string;
  windowIndex?: number;
  tabIndex?: number;
  isClaude?: boolean;
  claudeStatus?: string;    // "busy" | "idle" | "waiting" | ""
}

export interface DetectedProcess {
  pid: number;
  name: string;
  command: string;
}

export interface DetectedTerminal {
  pid: number;
  parent_pid: number;
  name: string;
  command_line: string;
  working_directory: string;
  terminal_type: string; // "claude" | "powershell" | "cmd" | "bash" | "node" | "terminal" | "python" | "other"
  is_claude: boolean;
  children: DetectedTerminal[];
}

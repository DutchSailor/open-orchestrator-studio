import { useEffect, useRef } from "react";
import type { ViewMode } from "../ribbon/HomeTab";

interface Props {
  output: string;
  sessionName?: string;
  viewMode?: ViewMode;
}

export default function OutputPanel({ output, sessionName, viewMode = "terminal" }: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  const autoScroll = useRef(true);
  const prevLen = useRef(0);

  useEffect(() => {
    if (!containerRef.current) return;
    if (output.length > prevLen.current && autoScroll.current) {
      containerRef.current.scrollTop = containerRef.current.scrollHeight;
    }
    prevLen.current = output.length;
  }, [output]);

  const handleScroll = () => {
    if (!containerRef.current) return;
    const { scrollTop, scrollHeight, clientHeight } = containerRef.current;
    autoScroll.current = scrollHeight - scrollTop - clientHeight < 50;
  };

  if (!output) {
    return (
      <div className="flex-1 flex flex-col items-center justify-center text-gray-600 gap-3">
        <svg className="w-12 h-12 opacity-20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1">
          <rect x="2" y="3" width="20" height="18" rx="2" />
          <path d="M8 9l3 3-3 3M13 15h3" />
        </svg>
        <span className="text-[13px]">
          {sessionName ? `Loading ${sessionName}...` : "Select a session to view output"}
        </span>
      </div>
    );
  }

  if (viewMode === "chat") {
    return (
      <div
        ref={containerRef}
        onScroll={handleScroll}
        className="flex-1 overflow-auto m-3 rounded-lg bg-[#0a0a14] session-output chat-view"
        style={{ userSelect: "text", WebkitUserSelect: "text" }}
        dangerouslySetInnerHTML={{ __html: output }}
      />
    );
  }

  return (
    <div
      ref={containerRef}
      onScroll={handleScroll}
      className="flex-1 overflow-auto m-3 rounded-lg bg-[#0a0a14] session-output"
      style={{ userSelect: "text", WebkitUserSelect: "text" }}
      dangerouslySetInnerHTML={{ __html: output }}
    />
  );
}

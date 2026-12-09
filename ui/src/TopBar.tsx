import type { RefObject } from "react";
import {
  IconCalendarWeek,
  IconPencilPlus,
  IconSearch,
  IconSettings,
  IconX,
} from "@tabler/icons-react";

export function TopBar({
  query,
  setQuery,
  searchRef,
  recording,
  hotkey,
  onRecord,
  onNote,
  onSettings,
  onDigest,
}: {
  query: string;
  setQuery: (q: string) => void;
  searchRef: RefObject<HTMLInputElement | null>;
  recording: boolean;
  hotkey?: string;
  onRecord: () => void;
  onNote: () => void;
  onSettings: () => void;
  onDigest: () => void;
}) {
  return (
    <header className="topbar">
      <div className="brand">
        <span className="logo" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
        Mnemo
      </div>
      <label className="search">
        <IconSearch size={16} aria-hidden="true" />
        <input
          ref={searchRef}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search your thoughts"
          aria-label="Search memos"
          spellCheck={false}
        />
        {query ? (
          <button
            className="icon-btn clear"
            onClick={() => setQuery("")}
            aria-label="Clear search"
          >
            <IconX size={14} />
          </button>
        ) : (
          <kbd>Ctrl K</kbd>
        )}
      </label>
      <button
        className="btn note"
        onClick={onNote}
        title="New typed note (Ctrl+N)"
      >
        <IconPencilPlus size={16} aria-hidden="true" />
        Note
      </button>
      <button
        className={`btn record ${recording ? "on" : ""}`}
        onClick={onRecord}
        title={`Or press ${hotkey ?? "the hotkey"} anywhere`}
      >
        <span className="dot" />
        {recording ? "Stop" : "Record"}
      </button>
      <button
        className="icon-btn"
        onClick={onDigest}
        aria-label="Your week"
        title="Your week"
      >
        <IconCalendarWeek size={18} />
      </button>
      <button
        className="icon-btn"
        onClick={onSettings}
        aria-label="Settings"
        title="Settings"
      >
        <IconSettings size={18} />
      </button>
    </header>
  );
}

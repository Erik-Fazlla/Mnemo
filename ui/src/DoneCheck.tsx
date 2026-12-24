import { IconCheck } from "@tabler/icons-react";
import type { DoneFilter } from "./api";

/** Round check that marks a memo as done. `label` shows the text next to it (open memo). */
export function DoneCheck({
  done,
  onToggle,
  name,
  label,
}: {
  done: boolean;
  onToggle: () => void;
  /** Which memo, for screen readers. */
  name: string;
  label?: string;
}) {
  return (
    <button
      className={`done-check ${label ? "with-label" : ""}`}
      aria-pressed={done}
      aria-label={`Done: ${name}`}
      title={done ? "Mark as not done" : "Mark as done"}
      onClick={onToggle}
    >
      <span className="done-ring" aria-hidden="true">
        <IconCheck size={13} stroke={3} />
      </span>
      {label}
    </button>
  );
}

const FILTERS: [DoneFilter, string][] = [
  ["all", "All"],
  ["open", "Open"],
  ["done", "Done"],
];

export function DoneFilterBar({
  value,
  onChange,
}: {
  value: DoneFilter;
  onChange: (f: DoneFilter) => void;
}) {
  return (
    <div className="done-filter" role="group" aria-label="Show memos">
      {FILTERS.map(([id, text]) => (
        <button
          key={id}
          aria-pressed={value === id}
          onClick={() => onChange(id)}
        >
          {text}
        </button>
      ))}
    </div>
  );
}

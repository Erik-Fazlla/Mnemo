import { IconBell, IconBook, IconKeyboard, IconMicrophone, IconPencil } from "@tabler/icons-react";
import type { DoneFilter } from "./api";
import type { Tab as SettingsTab } from "./Settings";
import { Waveform } from "./Waveform";

const DEMO_WAVE = [40, 120, 200, 150, 90, 220, 130, 60, 170, 110, 70, 190, 140, 80];

export function EmptyState({
  searching,
  filter,
  hotkey,
  openSettings,
}: {
  searching: boolean;
  filter: DoneFilter;
  hotkey?: string;
  openSettings: (tab: SettingsTab) => void;
}) {
  if (filter === "open") return <div className="empty-search">Nothing open here. All done.</div>;
  if (filter === "done")
    return <div className="empty-search">Nothing marked as done yet. Click the circle on a memo when you finish it.</div>;
  if (searching) return <div className="empty-search">No memos match your search.</div>;
  return (
    <div className="empty">
      <div className="empty-card card">
        <Waveform peaks={DEMO_WAVE} bars={14} height={28} className="empty-wave" />
        <h2>Your thought inbox is empty</h2>
        <ol className="start-steps">
          <li>
            <IconKeyboard size={18} aria-hidden="true" />
            <div>
              <strong>Talk.</strong> Press <kbd>{hotkey ?? "Ctrl+Alt+Space"}</kbd> in any app: hold it while you talk, or
              tap once to start and again to stop.
            </div>
          </li>
          <li>
            <IconMicrophone size={18} aria-hidden="true" />
            <div>
              <strong>Check your mic.</strong> A quiet microphone makes mistakes.{" "}
              <button className="link" onClick={() => openSettings("mic")}>
                Test it
              </button>
            </div>
          </li>
          <li>
            <IconBook size={18} aria-hidden="true" />
            <div>
              <strong>Teach it your words.</strong> Names and made-up words go in the{" "}
              <button className="link" onClick={() => openSettings("dictionary")}>
                Dictionary
              </button>
              .
            </div>
          </li>
          <li>
            <IconBell size={18} aria-hidden="true" />
            <div>
              <strong>Ask for a reminder.</strong> Say "remind me tomorrow at 9 to call Nikos" and Mnemo will notify you.
            </div>
          </li>
          <li>
            <IconPencil size={18} aria-hidden="true" />
            <div>
              <strong>Can't talk?</strong> <kbd>Ctrl+N</kbd> writes a note instead.
            </div>
          </li>
        </ol>
      </div>
    </div>
  );
}

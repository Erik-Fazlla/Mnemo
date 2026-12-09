import { IconDownload, IconSparkles } from "@tabler/icons-react";
import type { AppStatus, ModelProgress, UpdateInfo } from "./api";
import { bytes } from "./format";

/** Update-available and speech-model banners above the panes. */
export function Banners({
  update,
  installing,
  onLater,
  onInstall,
  status,
  progress,
  onDownload,
}: {
  update: UpdateInfo | null;
  installing: boolean;
  onLater: () => void;
  onInstall: () => void;
  status: AppStatus | null;
  progress: ModelProgress | null;
  onDownload: () => void;
}) {
  const modelMissing = !!status && !status.model.installed;
  const downloading = progress?.state === "downloading" || progress?.state === "verifying" || status?.model.downloading;
  return (
    <>
      {update && (
        <div className="banner card">
          <IconSparkles size={20} className="banner-icon" aria-hidden="true" />
          <div className="banner-text">
            <strong>Mnemo {update.version} is available.</strong>
            <span>
              {installing
                ? "Downloading… Mnemo restarts by itself when the update is installed."
                : "It installs in a few seconds and keeps all your memos and settings."}
            </span>
          </div>
          <button className="btn" onClick={onLater} disabled={installing}>
            Later
          </button>
          <button className="btn primary" disabled={installing} onClick={onInstall}>
            Install and restart
          </button>
        </div>
      )}

      {modelMissing && (
        <div className="banner card">
          <IconDownload size={20} className="banner-icon" aria-hidden="true" />
          <div className="banner-text">
            <strong>One more step: download the speech model.</strong>
            <span>
              {status.model.selected.label}. It downloads once, then Mnemo works fully offline. Recordings made before it
              finishes are kept and transcribed afterwards.
            </span>
            {downloading && progress && (
              <div className="progress-row">
                <div className="progress" aria-label="Download progress">
                  <div style={{ width: `${(100 * progress.downloaded) / Math.max(1, progress.total)}%` }} />
                </div>
                <span className="num">
                  {progress.state === "verifying" ? "Verifying…" : `${bytes(progress.downloaded)} of ${bytes(progress.total)}`}
                </span>
              </div>
            )}
          </div>
          {!downloading && (
            <button className="btn primary" onClick={onDownload}>
              Download
            </button>
          )}
        </div>
      )}
    </>
  );
}

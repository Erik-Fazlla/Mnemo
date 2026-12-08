import { useEffect, useState } from "react";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { open } from "@tauri-apps/plugin-dialog";
import { getVersion } from "@tauri-apps/api/app";
import { api, type AppStatus, type Settings, type UpdateInfo } from "./api";
import { acceleratorFrom, hotkeyLabel, mouseHotkeyFrom, type Capture } from "./hotkey";

export function SettingsDialog({
  onClose,
  onSaved,
  status,
}: {
  onClose: () => void;
  onSaved: () => void;
  status: AppStatus | null;
}) {
  const [s, setS] = useState<Settings | null>(null);
  const [autostart, setAutostart] = useState(false);
  const [capturing, setCapturing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [exportMsg, setExportMsg] = useState<string | null>(null);
  const [hotkeyHint, setHotkeyHint] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [update, setUpdate] = useState<UpdateInfo | null | undefined>(undefined);
  const [updateMsg, setUpdateMsg] = useState<string | null>(null);
  const [updating, setUpdating] = useState(false);

  useEffect(() => {
    api.settings().then(setS);
    isEnabled().then(setAutostart).catch(() => setAutostart(false));
    getVersion().then(setVersion).catch(() => setVersion(""));
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !capturing) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [capturing, onClose]);

  if (!s) return null;
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => setS({ ...s, [k]: v });
  const apply = (c: Capture, input: HTMLInputElement) => {
    if (!c) return;
    if ("error" in c) {
      setHotkeyHint(c.error);
      return;
    }
    setHotkeyHint(null);
    set("hotkey", c.hotkey);
    input.blur();
  };

  const checkNow = async () => {
    setUpdating(true);
    setUpdateMsg(null);
    try {
      const u = await api.checkUpdate();
      setUpdate(u);
      if (!u) setUpdateMsg("Mnemo is up to date.");
    } catch (e) {
      setUpdateMsg(String(e));
    } finally {
      setUpdating(false);
    }
  };

  const installNow = async () => {
    setUpdating(true);
    setUpdateMsg("Downloading the update… Mnemo restarts when it is installed.");
    try {
      await api.installUpdate();
    } catch (e) {
      setUpdateMsg(String(e));
      setUpdating(false);
    }
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.saveSettings(s);
      const on = await isEnabled().catch(() => false);
      if (autostart && !on) await enable();
      if (!autostart && on) await disable();
      if (status && s.model !== status.model.selected.id) await api.downloadModel();
      onSaved();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <h2 id="settings-title">Settings</h2>

        <label className="field">
          <span>Record hotkey</span>
          <input
            readOnly
            className={`hotkey ${capturing ? "capturing" : ""}`}
            value={capturing ? "Press a key combo or a mouse button…" : hotkeyLabel(s.hotkey)}
            onFocus={() => {
              setCapturing(true);
              setHotkeyHint(null);
            }}
            onBlur={() => setCapturing(false)}
            onKeyDown={(e) => {
              e.preventDefault();
              if (e.key === "Escape") {
                (e.target as HTMLInputElement).blur();
                return;
              }
              apply(acceleratorFrom(e.nativeEvent), e.target as HTMLInputElement);
            }}
            onMouseDown={(e) => {
              if (!capturing || e.button === 0 || e.button === 2) return;
              e.preventDefault();
              apply(mouseHotkeyFrom(e.nativeEvent), e.target as HTMLInputElement);
            }}
            onMouseUp={(e) => e.button !== 0 && e.preventDefault()}
            onAuxClick={(e) => e.preventDefault()}
          />
          {hotkeyHint && <small className="form-error">{hotkeyHint}</small>}
          <small>Hold it while you talk, or tap to start and tap again to stop. Esc cancels a recording. Mouse side buttons and the middle button work too; click here, then press one.</small>
        </label>

        <label className="field">
          <span>Language</span>
          <select value={s.language} onChange={(e) => set("language", e.target.value as Settings["language"])}>
            <option value="auto">Automatic (Greek, English or mixed)</option>
            <option value="el">Always Greek</option>
            <option value="en">Always English</option>
          </select>
          <small>Automatic works best if you switch languages.</small>
        </label>

        <label className="field">
          <span>Names and terms</span>
          <textarea
            rows={2}
            value={s.vocabulary}
            maxLength={500}
            onChange={(e) => set("vocabulary", e.target.value)}
            placeholder="e.g. Νίκος, Mnemo, Obsidian, deadline"
          />
          <small>Words you use often that should be spelled this way.</small>
        </label>

        <label className="field">
          <span>Speech model</span>
          <select value={s.model} onChange={(e) => set("model", e.target.value)}>
            {status?.model.options.map((m) => (
              <option key={m.id} value={m.id}>
                {m.label}
              </option>
            ))}
          </select>
          <small>{status?.model.gpu ? "Runs on your NVIDIA GPU." : "Runs on the CPU."} Changing it downloads the new model.</small>
        </label>

        <fieldset className="group">
          <legend>Export to Obsidian / Markdown</legend>
          <div className="folder-row">
            <input
              readOnly
              value={s.exportFolder}
              placeholder="Off: choose a folder, e.g. inside your Obsidian vault"
              aria-label="Export folder"
            />
            <button
              className="ghost"
              onClick={async () => {
                const dir = await open({ directory: true, multiple: false, title: "Export notes to…" });
                if (typeof dir === "string") set("exportFolder", dir);
              }}
            >
              Choose…
            </button>
            {s.exportFolder && (
              <button className="ghost" onClick={() => set("exportFolder", "")} title="Turn export off">
                Off
              </button>
            )}
          </div>
          <small>One note per memo, with date, length, the app you were in and the transcript. Notes you edit in Obsidian are never overwritten.</small>
          <label className="check">
            <input type="checkbox" checked={s.exportAuto} onChange={(e) => set("exportAuto", e.target.checked)} />
            <span>Keep notes updated automatically</span>
          </label>
          <label className="check">
            <input type="checkbox" checked={s.exportAudio} onChange={(e) => set("exportAudio", e.target.checked)} />
            <span>Copy the audio into the folder and embed it (about 2 MB per minute)</span>
          </label>
          <div className="folder-row">
            <button
              className="ghost"
              disabled={!s.exportFolder || busy}
              onClick={async () => {
                setBusy(true);
                setExportMsg(null);
                try {
                  await api.saveSettings(s);
                  const r = await api.exportAll();
                  setExportMsg(
                    `Exported ${r.written + r.unchanged} notes` +
                      (r.keptUserEdits ? `, left ${r.keptUserEdits} you edited` : "") +
                      (r.failed ? `, ${r.failed} failed (see log)` : "") +
                      ".",
                  );
                } catch (e) {
                  setExportMsg(String(e));
                } finally {
                  setBusy(false);
                }
              }}
            >
              Export all now
            </button>
            {exportMsg && <small>{exportMsg}</small>}
          </div>
        </fieldset>

        <label className="check">
          <input type="checkbox" checked={s.chime} onChange={(e) => set("chime", e.target.checked)} />
          <span>Play a short sound when recording starts and stops</span>
        </label>

        <label className="check">
          <input type="checkbox" checked={s.captureContext} onChange={(e) => set("captureContext", e.target.checked)} />
          <span>Remember which app and window I was in when recording</span>
        </label>

        <label className="check">
          <input type="checkbox" checked={autostart} onChange={(e) => setAutostart(e.target.checked)} />
          <span>Start Mnemo with Windows (quietly, in the tray)</span>
        </label>

        <fieldset className="group">
          <legend>Updates{version && <span className="muted"> · you have Mnemo {version}</span>}</legend>
          <label className="check">
            <input type="checkbox" checked={s.checkUpdates} onChange={(e) => set("checkUpdates", e.target.checked)} />
            <span>Check for new versions automatically (fetches a small file from GitHub; nothing about your memos is sent)</span>
          </label>
          <div className="folder-row">
            {update ? (
              <button className="primary" onClick={installNow} disabled={updating}>
                Install Mnemo {update.version} and restart
              </button>
            ) : (
              <button className="ghost" onClick={checkNow} disabled={updating}>
                {updating ? "Checking…" : "Check for updates now"}
              </button>
            )}
            {updateMsg && <small>{updateMsg}</small>}
          </div>
        </fieldset>

        {error && <p className="form-error">{error}</p>}

        <div className="modal-actions">
          <button className="link" onClick={() => api.openDataFolder()}>
            Open data folder
          </button>
          <span className="spacer" />
          <button className="ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="primary" onClick={save} disabled={busy}>
            Save
          </button>
        </div>
      </div>
    </div>
  );
}

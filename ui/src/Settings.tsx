import { useEffect, useState } from "react";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { getVersion } from "@tauri-apps/api/app";
import {
  api,
  type AppStatus,
  type RestorePreview,
  type Settings,
  type UpdateInfo,
} from "./api";
import { bytes, fullDate } from "./format";
import { sameHotkey } from "./hotkey";
import { HotkeyField } from "./HotkeyField";
import { DictionaryPanel, MeaningPanel, MicPanel } from "./SettingsPanels";
import type { ReactNode } from "react";
import {
  IconAdjustments,
  IconBook,
  IconDatabase,
  IconMicrophone,
} from "@tabler/icons-react";

const TABS = [
  ["general", "General"],
  ["mic", "Microphone"],
  ["dictionary", "Dictionary"],
  ["data", "Data and updates"],
] as const;
export type Tab = (typeof TABS)[number][0];
const TAB_ICONS: Record<Tab, ReactNode> = {
  general: <IconAdjustments size={18} aria-hidden="true" />,
  mic: <IconMicrophone size={18} aria-hidden="true" />,
  dictionary: <IconBook size={18} aria-hidden="true" />,
  data: <IconDatabase size={18} aria-hidden="true" />,
};
const MODEL_NAMES: Record<string, [string, string]> = {
  "large-v3-turbo-q8_0": ["Recommended", "Best balance of size and speed"],
  "large-v3-turbo-q5_0": ["Compact", "Smallest download, nearly as good"],
  "large-v3-turbo": ["Full precision", "Largest; no more accurate in tests"],
};

/** A labelled on/off row with a switch. */
function Toggle({
  title,
  help,
  checked,
  onChange,
}: {
  title: string;
  help?: string;
  checked: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <label className="setting-row">
      <span>
        {title}
        {help && <small>{help}</small>}
      </span>
      <input
        type="checkbox"
        className="switch"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

export function SettingsDialog({
  onClose,
  onSaved,
  status,
  initialTab = "general",
}: {
  onClose: () => void;
  onSaved: () => void;
  status: AppStatus | null;
  initialTab?: Tab;
}) {
  const [s, setS] = useState<Settings | null>(null);
  const [autostart, setAutostart] = useState(false);
  const [capturing, setCapturing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [exportMsg, setExportMsg] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [update, setUpdate] = useState<UpdateInfo | null | undefined>(
    undefined,
  );
  const [updateMsg, setUpdateMsg] = useState<string | null>(null);
  const [updating, setUpdating] = useState(false);
  const [backupBusy, setBackupBusy] = useState(false);
  const [backupMsg, setBackupMsg] = useState<string | null>(null);
  const [restore, setRestore] = useState<RestorePreview | null>(null);
  const [tab, setTab] = useState<Tab>(initialTab);

  useEffect(() => {
    api.settings().then(setS);
    isEnabled()
      .then((v) => setAutostart(!!v))
      .catch(() => setAutostart(false));
    getVersion()
      .then(setVersion)
      .catch(() => setVersion(""));
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !capturing) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [capturing, onClose]);

  if (!s) return null;
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) =>
    setS({ ...s, [k]: v });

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
    setUpdateMsg(
      "Downloading the update… Mnemo restarts when it is installed.",
    );
    try {
      await api.installUpdate();
    } catch (e) {
      setUpdateMsg(String(e));
      setUpdating(false);
    }
  };

  const backupNow = async () => {
    const day = new Date().toISOString().slice(0, 10);
    const path = await saveDialog({
      title: "Save a backup of Mnemo",
      defaultPath: `Mnemo backup ${day}.zip`,
      filters: [{ name: "Mnemo backup", extensions: ["zip"] }],
    });
    if (!path) return;
    setBackupBusy(true);
    setBackupMsg("Backing up…");
    try {
      const r = await api.backupNow(path);
      setBackupMsg(
        `Saved ${r.memos} memos and ${r.recordings} recordings${r.attachments ? ` and ${r.attachments} attached files` : ""} (${bytes(r.bytes)}) to ${r.path}`,
      );
    } catch (e) {
      setBackupMsg(String(e));
    } finally {
      setBackupBusy(false);
    }
  };

  const pickRestore = async () => {
    const path = await open({
      title: "Restore Mnemo from a backup",
      multiple: false,
      directory: false,
      filters: [{ name: "Mnemo backup", extensions: ["zip"] }],
    });
    if (typeof path !== "string") return;
    setBackupBusy(true);
    setBackupMsg("Checking the backup…");
    try {
      setRestore(await api.restoreBackup(path));
      setBackupMsg(null);
    } catch (e) {
      setBackupMsg(String(e));
    } finally {
      setBackupBusy(false);
    }
  };

  const cancelRestore = async () => {
    setRestore(null);
    await api.cancelRestore();
  };

  const confirmRestore = async () => {
    setBackupBusy(true);
    setBackupMsg("Restarting Mnemo…");
    try {
      await api.confirmRestore();
    } catch (e) {
      setBackupMsg(String(e));
      setBackupBusy(false);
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
      if (status && s.model !== status.model.selected.id)
        await api.downloadModel();
      onSaved();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div
        className="modal settings"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-title"
      >
        <nav
          className="settings-nav"
          role="tablist"
          aria-orientation="vertical"
          aria-label="Settings sections"
        >
          <h2 id="settings-title">Settings</h2>
          {TABS.map(([id, label]) => (
            <button
              key={id}
              role="tab"
              aria-selected={tab === id}
              className={tab === id ? "on" : ""}
              onClick={() => setTab(id)}
            >
              {TAB_ICONS[id]}
              <span>{label}</span>
              {id === "dictionary" && s.dictionary.length > 0 && (
                <span className="chip">{s.dictionary.length}</span>
              )}
            </button>
          ))}
        </nav>

        <div className="settings-body" role="tabpanel">
          {tab === "general" && (
            <>
              <section className="group card">
                <h3 className="label">Recording</h3>
                <HotkeyField
                  label="Record hotkey"
                  value={s.hotkey}
                  onChange={(h) => set("hotkey", h)}
                  onCapturing={setCapturing}
                  validate={(h) =>
                    sameHotkey(h, s.dictationHotkey)
                      ? "That's the dictation hotkey. Pick another one."
                      : null
                  }
                >
                  Hold it while you talk, or tap to start and tap again to stop.
                  Esc cancels a recording. Mouse side buttons and the middle
                  button work too; click here, then press one.
                </HotkeyField>
                <HotkeyField
                  label="Dictation hotkey"
                  value={s.dictationHotkey}
                  onChange={(h) => set("dictationHotkey", h)}
                  onCapturing={setCapturing}
                  onClear={() => set("dictationHotkey", "")}
                  validate={(h) =>
                    sameHotkey(h, s.hotkey)
                      ? "That's the record hotkey. Pick another one."
                      : null
                  }
                >
                  Types what you say into the app you're in (a chat, an email,
                  your editor) instead of saving a memo. Hold or tap it the same
                  way.
                </HotkeyField>
                <Toggle
                  title="Also save dictations"
                  help="Keep each dictation as a memo in your library too."
                  checked={s.dictationSave}
                  onChange={(v) => set("dictationSave", v)}
                />
                <Toggle
                  title="Start and stop sound"
                  help="A short chime when recording starts and stops."
                  checked={s.chime}
                  onChange={(v) => set("chime", v)}
                />
                <Toggle
                  title="Remember where I was"
                  help="Saves the app and window you were in when you recorded."
                  checked={s.captureContext}
                  onChange={(v) => set("captureContext", v)}
                />
                <Toggle
                  title="Add screenshots automatically"
                  help="A screenshot you take while recording a memo is added to it. So is any other picture you copy meanwhile."
                  checked={s.autoScreenshots}
                  onChange={(v) => set("autoScreenshots", v)}
                />
              </section>

              <section className="group card">
                <h3 className="label">Looking back</h3>
                <Toggle
                  title="Remember this?"
                  help="Shows a memo from about a week, a month and a year ago above your list."
                  checked={s.rememberThis}
                  onChange={(v) => set("rememberThis", v)}
                />
                <Toggle
                  title="Weekly summary notification"
                  help="On Sunday evening: how many memos, the main topics and reminders. The full summary is under the calendar button."
                  checked={s.weeklyDigest}
                  onChange={(v) => set("weeklyDigest", v)}
                />
              </section>

              <section className="group card">
                <h3 className="label">Language and model</h3>
                <label className="field">
                  <span>Language</span>
                  <select
                    className="select"
                    value={s.language}
                    onChange={(e) =>
                      set("language", e.target.value as Settings["language"])
                    }
                  >
                    <option value="auto">
                      Automatic (Greek, English or mixed)
                    </option>
                    <option value="el">Always Greek</option>
                    <option value="en">Always English</option>
                  </select>
                  <small>Automatic works best if you switch languages.</small>
                </label>
                <div className="field">
                  <span>Speech model</span>
                  <div
                    className="model-cards"
                    role="radiogroup"
                    aria-label="Speech model"
                  >
                    {status?.model.options.map((o) => {
                      const [name, note] = MODEL_NAMES[o.id] ?? [o.label, ""];
                      return (
                        <label
                          key={o.id}
                          className={`model-card card ${s.model === o.id ? "on" : ""}`}
                        >
                          <input
                            type="radio"
                            name="model"
                            value={o.id}
                            checked={s.model === o.id}
                            onChange={() => set("model", o.id)}
                          />
                          <strong>{name}</strong>
                          <span className="num size">{bytes(o.size)}</span>
                          {note && <small>{note}</small>}
                        </label>
                      );
                    })}
                  </div>
                  <small>
                    All three are the same Whisper model stored at different
                    precision; in tests on real Greek and English memos the
                    recommended one was as accurate as full precision.{" "}
                    {status?.model.gpu
                      ? "Runs on your NVIDIA GPU."
                      : "Runs on the CPU."}{" "}
                    Changing it downloads the new model.
                  </small>
                </div>
              </section>

              <section className="group card">
                <h3 className="label">Startup</h3>
                <Toggle
                  title="Start with Windows"
                  help="Quietly, in the tray."
                  checked={autostart}
                  onChange={setAutostart}
                />
              </section>
            </>
          )}

          {tab === "mic" && <MicPanel s={s} set={set} />}
          {tab === "dictionary" && <DictionaryPanel s={s} set={set} />}

          {tab === "data" && (
            <>
              <section className="group card">
                <h3 className="label">Export to Obsidian / Markdown</h3>
                <div className="folder-row">
                  <input
                    readOnly
                    className="input"
                    value={s.exportFolder}
                    placeholder="Off: choose a folder, e.g. inside your Obsidian vault"
                    aria-label="Export folder"
                  />
                  <button
                    className="btn"
                    onClick={async () => {
                      const dir = await open({
                        directory: true,
                        multiple: false,
                        title: "Export notes to…",
                      });
                      if (typeof dir === "string") set("exportFolder", dir);
                    }}
                  >
                    Choose…
                  </button>
                  {s.exportFolder && (
                    <button
                      className="btn"
                      onClick={() => set("exportFolder", "")}
                      title="Turn export off"
                    >
                      Off
                    </button>
                  )}
                </div>
                <small className="help">
                  One note per memo, with date, length, the app you were in and
                  the transcript. Notes you edit in Obsidian are never
                  overwritten.
                </small>
                <Toggle
                  title="Keep notes updated automatically"
                  checked={s.exportAuto}
                  onChange={(v) => set("exportAuto", v)}
                />
                <Toggle
                  title="Copy the audio into the folder"
                  help={`Embeds it in the note, about ${s.compressAudio ? "0.2" : "2"} MB per minute.`}
                  checked={s.exportAudio}
                  onChange={(v) => set("exportAudio", v)}
                />
                <div className="folder-row">
                  <button
                    className="btn"
                    disabled={!s.exportFolder || busy}
                    onClick={async () => {
                      setBusy(true);
                      setExportMsg(null);
                      try {
                        await api.saveSettings(s);
                        const r = await api.exportAll();
                        setExportMsg(
                          `Exported ${r.written + r.unchanged} notes` +
                            (r.keptUserEdits
                              ? `, left ${r.keptUserEdits} you edited`
                              : "") +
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
                  {exportMsg && <small className="help">{exportMsg}</small>}
                </div>
              </section>

              <MeaningPanel />

              <section className="group card">
                <h3 className="label">Recordings and backup</h3>
                <Toggle
                  title="Compress recordings"
                  help="After transcription: about 0.2 MB per minute instead of 1.9 MB. Older recordings are compressed too."
                  checked={s.compressAudio}
                  onChange={(v) => set("compressAudio", v)}
                />
                <div className="folder-row">
                  <button
                    className="btn"
                    onClick={backupNow}
                    disabled={backupBusy || !!restore}
                  >
                    Back up now…
                  </button>
                  <button
                    className="btn"
                    onClick={pickRestore}
                    disabled={backupBusy || !!restore}
                  >
                    Restore from backup…
                  </button>
                </div>
                <small className="help">
                  A backup is one .zip file with all memos, recordings,
                  attached files and settings. Keep it on a USB stick or in cloud storage. Speech
                  models are not included; they download again.
                </small>
                {restore && (
                  <div className="confirm" role="alert">
                    <p>
                      <strong>
                        Restore the backup from{" "}
                        {fullDate(restore.backup.createdAt)} (
                        {restore.backup.memos} memos)?
                      </strong>{" "}
                      It replaces your current {restore.currentMemos} memos,
                      recordings, attached files and settings. They are not deleted: Mnemo keeps
                      them in the <em>before-restore</em> folder inside its data
                      folder. Mnemo restarts.
                    </p>
                    <div className="folder-row">
                      <button
                        className="btn primary"
                        onClick={confirmRestore}
                        disabled={backupBusy}
                      >
                        Restore and restart
                      </button>
                      <button
                        className="btn"
                        onClick={cancelRestore}
                        disabled={backupBusy}
                      >
                        Cancel
                      </button>
                    </div>
                  </div>
                )}
                {backupMsg && (
                  <small className="help backup-msg">{backupMsg}</small>
                )}
              </section>

              <section className="group card">
                <h3 className="label">
                  Updates
                  {version && (
                    <span className="version"> · you have Mnemo {version}</span>
                  )}
                </h3>
                <Toggle
                  title="Check for new versions"
                  help="Fetches a small file from GitHub; nothing about your memos is sent."
                  checked={s.checkUpdates}
                  onChange={(v) => set("checkUpdates", v)}
                />
                <div className="folder-row">
                  {update ? (
                    <button
                      className="btn primary"
                      onClick={installNow}
                      disabled={updating}
                    >
                      Install Mnemo {update.version} and restart
                    </button>
                  ) : (
                    <button
                      className="btn"
                      onClick={checkNow}
                      disabled={updating}
                    >
                      {updating ? "Checking…" : "Check for updates now"}
                    </button>
                  )}
                  {updateMsg && <small className="help">{updateMsg}</small>}
                </div>
              </section>
            </>
          )}
        </div>

        <footer className="settings-foot">
          <button className="link" onClick={() => api.openDataFolder()}>
            Open data folder
          </button>
          {error && <p className="form-error">{error}</p>}
          <span className="spacer" />
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" onClick={save} disabled={busy}>
            Save
          </button>
        </footer>
      </div>
    </div>
  );
}

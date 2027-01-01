# Attachments (0.9.0)

Plans often need the picture or file they are about. A memo can now hold screenshots and files.

- **Adding:** `Ctrl+V` in the open memo (screenshot or files copied in Explorer), drag files onto the window, or the
  Attach button. If the clipboard also holds text, the paste stays a normal text paste.
- **Mnemo keeps its own copy** in `attachments/<attachment id>/<file name>`, so moving or deleting the original is
  safe. The copy is made without holding the database lock, so a recording that starts meanwhile never waits.
  Above 50 MB Mnemo asks first.
- **Never during recording:** a memo that is being recorded takes no attachments (audio first).
- **Schema v8:** table `attachments`; `removed_at` lets Undo work, and the file is deleted at the first start more
  than a day later. `exports.files` lists the images copied into the notes folder.
- **Trash:** attachments go and come back with the memo, and are deleted with it after 30 days.
- **Backup and restore** include the `attachments` folder. Backups from before 0.9.0 still restore.
  Windows refuses to move a folder while a file in it is open in an app, so a restore that can't move everything puts
  it all back and says so; one that was interrupted is finished at the next start.
- **Opening:** images enlarge in Mnemo; other files open in their normal app. Programs and scripts are never started,
  they are shown in their folder instead.
- **Export:** images are copied next to the note and embedded; other files are linked, not copied, so a large file
  doesn't end up in a synced vault. Notes edited outside Mnemo are still never touched.
- **Typed notes** with an attachment but no text are kept and exported.
- **Not included:** searching text inside images or PDFs; attaching screenshots automatically while recording (added in 0.9.3).

## Screenshots while recording (0.9.3)

- While a memo records, a separate thread watches the clipboard (`shots.rs`). Windows' screenshot keys put the
  picture there; a tool that only saves a file is not seen. Nothing in the recording path waits for it. Pictures are
  set aside in `screenshots/<memo id>` and added after the audio is saved, or at the next start if Mnemo was closed.
- Counts: pictures copied after recording started, until 0.7 s after it ended, at most 30.
- Doesn't count: what was copied before, text that also comes as a picture (Excel cells), the same picture twice in a
  row, the old clipboard Mnemo puts back after a dictation, and anything marked as off limits to clipboard tools.
- A cancelled recording goes to Trash without its pictures. Dictation is not watched.
- Esc still cancels the recording, also while Windows' screenshot selection is open (Mnemo holds that key while it
  records). The cancelled memo is in Trash.
- The pill says "Screenshot added". Setting: "Add screenshots automatically", on by default.

// After a CPU-only `tauri build`, rename the installer so it can sit next to the GPU one.
import { readdirSync, renameSync } from "node:fs";
import { join } from "node:path";

const dir = `${process.env.CARGO_TARGET_DIR ?? "target"}/release/bundle/nsis`;
for (const f of readdirSync(dir)) {
  // The installer and its updater signature (.sig).
  if (/-setup\.exe(\.sig)?$/.test(f) && !f.includes("-cpu-") && f.includes(process.env.npm_package_version)) {
    const to = f.replace("-setup.exe", "-cpu-setup.exe");
    renameSync(join(dir, f), join(dir, to));
    console.log(`CPU installer: ${join(dir, to)}`);
  }
}

// Collect the signed GPU and CPU installers of the current version into release/<version>/ and
// write the auto-update manifests next to them:
//   latest.json      -> GPU build (Mnemo_<v>_x64-setup.exe)
//   latest-cpu.json  -> CPU build (Mnemo_<v>_x64-cpu-setup.exe)
// Upload everything in that folder to a GitHub release tagged v<version>.
//
// Usage: node scripts/release.mjs "Release notes text"
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const version = JSON.parse(readFileSync("package.json", "utf8")).version;
const notes = process.argv[2] ?? `Mnemo ${version}`;
const repo = "https://github.com/Erik-Fazlla/mnemo/releases/download";
const out = join("release", version);
mkdirSync(out, { recursive: true });

const builds = [
  { manifest: "latest.json", dir: "target/release/bundle/nsis", file: `Mnemo_${version}_x64-setup.exe` },
  { manifest: "latest-cpu.json", dir: "target-cpu/release/bundle/nsis", file: `Mnemo_${version}_x64-cpu-setup.exe` },
];

for (const b of builds) {
  const exe = join(b.dir, b.file);
  const sig = `${exe}.sig`;
  if (!existsSync(exe) || !existsSync(sig)) {
    console.error(`missing ${exe} or its .sig: build with the signing key set (see README, "Releasing")`);
    process.exit(1);
  }
  copyFileSync(exe, join(out, b.file));
  const manifest = {
    version,
    notes,
    pub_date: new Date().toISOString(),
    platforms: {
      "windows-x86_64": { signature: readFileSync(sig, "utf8").trim(), url: `${repo}/v${version}/${b.file}` },
    },
  };
  writeFileSync(join(out, b.manifest), JSON.stringify(manifest, null, 2));
  console.log(`${b.manifest} -> ${b.file}`);
}
console.log(`release files in ${out}`);

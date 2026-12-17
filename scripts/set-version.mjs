import { readFileSync, writeFileSync } from "node:fs";

const rawVersion = process.argv[2];
// CJK input methods commonly emit "。" (and sometimes "．") for ".". Accept
// them so a hand-typed version cannot leak into Tauri's bundle names.
const version = rawVersion?.trim().replace(/[。．]/g, ".");
const semverPattern =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;

if (!version || !semverPattern.test(version)) {
  console.error("Usage: npm run version:set -- <major.minor.patch>");
  process.exit(1);
}

const packagePath = new URL("../package.json", import.meta.url);
const packageLockPath = new URL("../package-lock.json", import.meta.url);
const workspaceManifestPath = new URL("../Cargo.toml", import.meta.url);
const workspaceCargoLockPath = new URL("../Cargo.lock", import.meta.url);
const coreManifestPath = new URL(
  "../crates/edgeterm-core/Cargo.toml",
  import.meta.url,
);
const cargoManifestPath = new URL("../src-tauri/Cargo.toml", import.meta.url);
const cargoLockPath = new URL("../src-tauri/Cargo.lock", import.meta.url);

const packageJson = JSON.parse(readFileSync(packagePath, "utf8"));
packageJson.version = version;
writeFileSync(packagePath, `${JSON.stringify(packageJson, null, 2)}\n`);

const packageLock = JSON.parse(readFileSync(packageLockPath, "utf8"));
packageLock.version = version;
if (packageLock.packages?.[""]) {
  packageLock.packages[""].version = version;
}
writeFileSync(packageLockPath, `${JSON.stringify(packageLock, null, 2)}\n`);

function updateManifest(path, sectionPattern, label) {
  const source = readFileSync(path, "utf8");
  const pattern = new RegExp(
    `(${sectionPattern}[\\s\\S]*?^version\\s*=\\s*")[^"]+(".*$)`,
    "m",
  );
  if (!pattern.test(source)) {
    throw new Error(`Could not update the package version in ${label}`);
  }
  writeFileSync(path, source.replace(pattern, `$1${version}$2`));
}

function updateLockfile(path, names, label) {
  let source = readFileSync(path, "utf8");
  for (const name of names) {
    const pattern = new RegExp(
      `(\\[\\[package\\]\\]\\r?\\nname = "${name}"\\r?\\nversion = ")[^"]+("\\r?\\n)`,
    );
    if (!pattern.test(source)) {
      throw new Error(`Could not update ${name} in ${label}`);
    }
    source = source.replace(pattern, `$1${version}$2`);
  }
  writeFileSync(path, source);
}

updateManifest(
  workspaceManifestPath,
  "\\[workspace\\.package\\]",
  "the root Cargo.toml",
);
updateManifest(
  coreManifestPath,
  "\\[package\\]",
  "crates/edgeterm-core/Cargo.toml",
);
updateManifest(cargoManifestPath, "\\[package\\]", "src-tauri/Cargo.toml");
updateLockfile(
  workspaceCargoLockPath,
  ["edgeterm-core", "edgeterm-gui"],
  "the root Cargo.lock",
);
updateLockfile(
  cargoLockPath,
  ["edgeterm", "edgeterm-core"],
  "src-tauri/Cargo.lock",
);

console.log(`EdgeTerm version set to ${version}`);

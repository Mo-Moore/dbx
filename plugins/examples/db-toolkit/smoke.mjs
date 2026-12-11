import { access } from "node:fs/promises";
import { spawnSync } from "node:child_process";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

// Package-only smoke. The shared plugin_package_smoke example is hard-coded to
// dbx.example.hello (connection provider + filesystem), so it cannot validate
// this workbench-only toolkit plugin.

const root = path.dirname(fileURLToPath(import.meta.url));
const packagePath = process.argv[2]
  ? path.resolve(process.argv[2])
  : path.join(root, "dist", `dbx.example.db-toolkit-1.0.1-${platformTarget()}.dbxp`);

if (!process.argv[2]) {
  run(process.execPath, [path.join(root, "package.mjs")]);
}
await access(packagePath);
console.log(`db-toolkit smoke ok: ${packagePath}`);
console.log("Install in DBX Plugin Center with “Allow unsigned development packages” enabled.");

function run(command, args) {
  const result = spawnSync(command, args, {
    cwd: root,
    env: process.env,
    stdio: "inherit",
    shell: process.platform === "win32",
  });
  if (result.status !== 0) process.exit(result.status ?? 1);
}

function platformTarget() {
  const osName = { darwin: "darwin", linux: "linux", win32: "windows" }[process.platform];
  const arch = { arm64: "arm64", x64: "x64" }[process.arch];
  if (!osName || !arch) throw new Error(`Unsupported plugin target: ${process.platform}-${process.arch}`);
  return `${osName}-${arch}`;
}

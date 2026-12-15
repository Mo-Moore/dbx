import { cp, mkdir, mkdtemp, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const root = path.dirname(fileURLToPath(import.meta.url));
const dist = process.env.DBX_PLUGIN_OUTPUT_DIR ? path.resolve(process.env.DBX_PLUGIN_OUTPUT_DIR) : path.join(root, "dist");
const buildRoot = await mkdtemp(path.join(os.tmpdir(), "dbx-db-toolkit-package-"));
const stage = path.join(buildRoot, "stage");
const detectedTarget = platformTarget();
const target = process.env.DBX_PLUGIN_TARGET || detectedTarget;
if (target !== detectedTarget) throw new Error(`DBX_PLUGIN_TARGET ${target} does not match native build host ${detectedTarget}`);
const executableName = process.platform === "win32" ? "dbx-example-db-toolkit.exe" : "dbx-example-db-toolkit";
const cargoTarget = process.env.DBX_PLUGIN_CARGO_TARGET?.trim() || "";
const backendTarget = path.join(buildRoot, "backend-target");
const packagerTarget = path.join(buildRoot, "packager-target");
const output = path.join(dist, `dbx.example.db-toolkit-1.0.10-${target}.dbxp`);
const artifactMetadata = output.replace(/\.dbxp$/, ".artifact.json");

if (process.env.DBX_PLUGIN_SIGNING_KEY || process.env.DBX_PLUGIN_SIGNING_KEY_ID) {
  throw new Error("package.mjs only builds unsigned review candidates");
}

try {
  await mkdir(path.join(stage, "bin", target), { recursive: true });
  await mkdir(dist, { recursive: true });
  const backendBuildArgs = ["build", "--release", "--manifest-path", path.join(root, "backend", "Cargo.toml")];
  const backendBuildEnv = { CARGO_TARGET_DIR: backendTarget };
  if (cargoTarget) {
    backendBuildArgs.push("--target", cargoTarget);
    if (cargoTarget.endsWith("-musl")) {
      backendBuildEnv.RUSTFLAGS = [process.env.RUSTFLAGS, "-C target-feature=+crt-static"].filter(Boolean).join(" ");
    }
  }
  run("cargo", backendBuildArgs, backendBuildEnv);
  const builtExecutable = cargoTarget
    ? path.join(backendTarget, cargoTarget, "release", executableName)
    : path.join(backendTarget, "release", executableName);
  await cp(builtExecutable, path.join(stage, "bin", target, executableName));
  const manifest = JSON.parse(await readFile(path.join(root, "manifest.json"), "utf8"));
  manifest.entrypoints.backend = { executable: `bin/${target}/${executableName}` };
  await writeFile(path.join(stage, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  await cp(path.join(root, "assets"), path.join(stage, "assets"), { recursive: true });
  await cp(path.join(root, "ui"), path.join(stage, "ui"), { recursive: true });
  await bundleUi(path.join(root, "ui"), path.join(stage, "ui"));

  const packagerArgs = [
    "run",
    "--locked",
    "--release",
    "--manifest-path",
    path.join(root, "..", "..", "sdk", "packager", "Cargo.toml"),
    "--",
    stage,
    output,
    "--artifact-metadata",
    artifactMetadata,
    "--target",
    target,
    "--artifact-url",
    path.basename(output),
  ];
  run("cargo", packagerArgs, { CARGO_TARGET_DIR: packagerTarget });
  console.log(`Built unsigned candidate ${output}`);
} finally {
  await rm(buildRoot, { recursive: true, force: true });
}

function run(command, args, extraEnv = {}) {
  const result = spawnSync(command, args, {
    cwd: root,
    env: { ...process.env, ...extraEnv },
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

async function bundleUi(sourceUiDir, stageUiDir) {
  const entry = path.join(sourceUiDir, "js", "main.js");
  const outFile = path.join(stageUiDir, "js", "main.js");
  // Remove individual ES module files before writing the single IIFE bundle so
  // DBX Web's srcdoc sandbox never hits CSP failures on relative ES imports.
  await removeJsFiles(stageUiDir);
  await mkdir(path.dirname(outFile), { recursive: true });
  const esbuildBin = resolveEsbuildBin();
  run(esbuildBin, [entry, "--bundle", "--format=iife", "--target=es2020", `--outfile=${outFile}`]);
  const indexPath = path.join(stageUiDir, "index.html");
  const indexHtml = await readFile(indexPath, "utf8");
  const patchedHtml = indexHtml.replace(
    /<script\s+type=["']module["']\s+src=["']js\/main\.js["']\s*><\/script>/i,
    '<script defer src="js/main.js"></script>',
  );
  await writeFile(indexPath, patchedHtml);
}

async function removeJsFiles(dir) {
  const entries = await readdir(dir, { withFileTypes: true });
  for (const entry of entries) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      await removeJsFiles(full);
    } else if (entry.isFile() && entry.name.endsWith(".js")) {
      await rm(full);
    }
  }
}

function resolveEsbuildBin() {
  if (process.env.DBX_ESBUILD_BIN) return process.env.DBX_ESBUILD_BIN;
  const repoRoot = path.resolve(root, "..", "..", "..");
  const binName = process.platform === "win32" ? "esbuild.cmd" : "esbuild";
  const candidates = [
    path.join(repoRoot, "node_modules", ".bin", binName),
    path.join(repoRoot, "node_modules", ".pnpm", "node_modules", ".bin", binName),
  ];
  for (const candidate of candidates) {
    if (existsSync(candidate)) return candidate;
  }
  return binName;
}

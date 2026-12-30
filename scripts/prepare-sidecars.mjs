// Build (unless --no-build) and place native tools where Tauri's externalBin
// bundler expects them. The target triple suffix is part of Tauri's contract.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";

const profile = process.argv[2] === "release" ? "release" : "debug";
const noBuild = process.argv.includes("--no-build");
const root = resolve(import.meta.dirname, "..");
const isWindows = process.platform === "win32";
const exe = isWindows ? ".exe" : "";

function hostTriple() {
  const output = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const line = output.split(/\r?\n/).find((entry) => entry.startsWith("host: "));
  if (!line) throw new Error("could not determine rustc host triple");
  return line.slice("host: ".length).trim();
}

const triple = process.env.NCT_TARGET_TRIPLE || hostTriple();
const packages = ["nct-studio-monitor", "nct-test-patterns", "nct-access-manager"];
if (isWindows) packages.push("nct-screen-capture");

if (!noBuild) {
  const args = ["build", ...packages.flatMap((name) => ["-p", name])];
  if (profile === "release") args.push("--release");
  execFileSync("cargo", args, { cwd: root, stdio: "inherit" });
}

const targetRoot = process.env.CARGO_TARGET_DIR
  ? resolve(process.env.CARGO_TARGET_DIR)
  : join(root, "target");
const sourceDir = join(targetRoot, profile);
const destination = join(root, "apps", "launcher", "src-tauri", "binaries");
mkdirSync(destination, { recursive: true });

for (const name of packages) {
  const source = join(sourceDir, `${name}${exe}`);
  if (!existsSync(source)) {
    throw new Error(`missing tool binary: ${source}. Build it before preparing sidecars.`);
  }
  const target = join(destination, `${name}-${triple}${exe}`);
  copyFileSync(source, target);
  console.log(`sidecar: ${name} -> ${target}`);
}

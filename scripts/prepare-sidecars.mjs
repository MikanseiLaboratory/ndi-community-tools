// Build (unless --no-build) and place native tools where Tauri's externalBin
// bundler expects them. The target triple suffix is part of Tauri's contract.
//
// Usage:
//   bun scripts/prepare-sidecars.mjs [debug|release] [--no-build]
//       [--target <triple>]
//
// --target accepts a Rust target triple (for example x86_64-apple-darwin) or
// the special value universal-apple-darwin. A universal build compiles both
// Apple architectures, keeps the per-architecture sidecars that tauri-build
// resolves during its own target builds, and also writes a lipo-merged
// -universal-apple-darwin sidecar for the final bundling pass.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";

const argv = process.argv.slice(2);
const profile = argv.includes("release") ? "release" : "debug";
const noBuild = argv.includes("--no-build");

function optionValue(name) {
  const index = argv.indexOf(name);
  if (index === -1) return undefined;
  const value = argv[index + 1];
  if (!value || value.startsWith("--")) {
    throw new Error(`${name} requires a value`);
  }
  return value;
}

const requestedTarget = optionValue("--target") || process.env.NCT_TARGET_TRIPLE || null;
const isUniversal = requestedTarget === "universal-apple-darwin";
const isWindowsHost = process.platform === "win32";
const root = resolve(import.meta.dirname, "..");

function hostTriple() {
  const output = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const line = output.split(/\r?\n/).find((entry) => entry.startsWith("host: "));
  if (!line) throw new Error("could not determine rustc host triple");
  return line.slice("host: ".length).trim();
}

const host = hostTriple();
if (isUniversal && process.platform !== "darwin") {
  throw new Error("universal-apple-darwin can only be built on macOS");
}
const targets = isUniversal
  ? ["aarch64-apple-darwin", "x86_64-apple-darwin"]
  : [requestedTarget || host];
const explicitTarget = requestedTarget !== null;

const packages = ["nct-studio-monitor", "nct-test-patterns", "nct-access-manager"];
// Screen Capture is Windows-only and is only staged when building for Windows.
if (isWindowsHost || targets.some((target) => target.includes("windows"))) {
  packages.push("nct-screen-capture");
}

const targetRoot = process.env.CARGO_TARGET_DIR
  ? resolve(process.env.CARGO_TARGET_DIR)
  : join(root, "target");

function extensionFor(target) {
  return target.includes("windows") ? ".exe" : "";
}

function binaryName(name, target) {
  return `${name}${extensionFor(target)}`;
}

if (!noBuild) {
  for (const target of targets) {
    const args = [
      "build",
      ...packages.flatMap((name) => ["-p", name]),
    ];
    if (explicitTarget) args.push("--target", target);
    if (profile === "release") args.push("--release");
    execFileSync("cargo", args, { cwd: root, stdio: "inherit" });
  }
}

const destination = join(root, "apps", "launcher", "src-tauri", "binaries");
mkdirSync(destination, { recursive: true });

const staged = new Map();

for (const target of targets) {
  const sourceDir = explicitTarget
    ? join(targetRoot, target, profile)
    : join(targetRoot, profile);
  for (const name of packages) {
    const source = join(sourceDir, binaryName(name, target));
    if (!existsSync(source)) {
      throw new Error(`missing tool binary: ${source}. Build it before preparing sidecars.`);
    }
    const targetPath = join(destination, `${name}-${target}${extensionFor(target)}`);
    copyFileSync(source, targetPath);
    staged.set(`${name}:${target}`, targetPath);
    console.log(`sidecar: ${name} -> ${targetPath}`);
  }
}

if (isUniversal) {
  for (const name of packages) {
    const merged = join(destination, `${name}-universal-apple-darwin`);
    const inputs = targets.map((target) => staged.get(`${name}:${target}`));
    rmSync(merged, { force: true });
    execFileSync("lipo", ["-create", ...inputs, "-output", merged], { stdio: "inherit" });
    console.log(`sidecar: ${name} -> ${merged}`);
  }
}

// macOS local network privacy attaches to an app identity, not to a child
// process of the launcher. Package the tools as small .app bundles so each one
// has its own Info.plist and can be launched through LaunchServices.
if (process.platform === "darwin") {
  const macosApps = [
    {
      package: "nct-studio-monitor",
      name: "NCT Studio Monitor",
      identifier: "lab.mikansei.nct-studio-monitor",
      plist: "apps/studio-monitor/Info.plist",
    },
    {
      package: "nct-test-patterns",
      name: "NCT Test Patterns",
      identifier: "lab.mikansei.nct-test-patterns",
      plist: "apps/test-patterns/Info.plist",
    },
    {
      package: "nct-access-manager",
      name: "NCT Access Manager",
      identifier: "lab.mikansei.nct-access-manager",
      plist: "apps/access-manager/Info.plist",
    },
  ];
  for (const app of macosApps) {
    const source = isUniversal
      ? join(destination, `${app.package}-universal-apple-darwin`)
      : staged.get(`${app.package}:${targets[0]}`);
    if (!source || !existsSync(source)) {
      throw new Error(`missing macOS tool binary for ${app.package}`);
    }
    const bundle = join(destination, `${app.name}.app`);
    const macosDir = join(bundle, "Contents", "MacOS");
    rmSync(bundle, { recursive: true, force: true });
    mkdirSync(macosDir, { recursive: true });
    const executable = join(macosDir, app.package);
    copyFileSync(source, executable);
    copyFileSync(resolve(root, app.plist), join(bundle, "Contents", "Info.plist"));
    execFileSync(
      "codesign",
      ["--force", "--sign", "-", "--identifier", app.identifier, executable],
      { stdio: "inherit" },
    );
    execFileSync(
      "codesign",
      ["--force", "--sign", "-", "--identifier", app.identifier, bundle],
      { stdio: "inherit" },
    );
    console.log(`macos app: ${bundle}`);
  }
}

import { realpathSync } from "node:fs";
import {
  chmod,
  copyFile,
  mkdir,
  mkdtemp,
  readFile,
  realpath,
  rename,
  rm,
  stat,
  symlink,
  writeFile,
} from "node:fs/promises";
import {
  basename,
  delimiter,
  dirname,
  join,
  relative,
  resolve,
} from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

import { packageRelease } from "./package-release.ts";
import { facadePackageName, platformPackages } from "./packages.ts";
import { isolateTreebootPath, treebootShims } from "./path-isolation.ts";
import { verifyPackages } from "./verify-package.ts";

const root = fileURLToPath(new URL("../..", import.meta.url));

if (!import.meta.main) {
  throw new Error("smoke-host.ts is a command, not an importable module");
}

const binaryArgument = process.argv[2];
if (binaryArgument === undefined) {
  throw new Error("Usage: smoke-host.ts PATH_TO_HOST_TREEBOOT_BINARY");
}
const binaryPath = resolve(root, binaryArgument);
const platformPackage = platformPackages.find(
  ({ os, arch }) => os === process.platform && arch === process.arch,
);
if (platformPackage === undefined) {
  throw new Error(
    `No npm package for host ${process.platform}/${process.arch}`,
  );
}
const installedBinary = join(
  "node_modules",
  platformPackage.npmName,
  "bin",
  platformPackage.executableName,
);
const cargoContents = await readFile(join(root, "Cargo.toml"), "utf8");
const version = cargoContents.match(/^version = "([^"]+)"/m)?.[1];
if (version === undefined) {
  throw new Error("Could not read Cargo package version");
}

const binaryVersionOutput = (
  await runWithOutput([binaryPath, "--version"], root, process.env)
).trim();

const temporaryDirectory = await mkdtemp(join(tmpdir(), "treeboot-npm-smoke-"));
try {
  const assetsDirectory = join(temporaryDirectory, "assets");
  const outputDirectory = join(temporaryDirectory, "packages");
  await mkdir(assetsDirectory);
  for (const definition of platformPackages) {
    const target = join(assetsDirectory, definition.assetName);
    if (definition === platformPackage) {
      await copyFile(binaryPath, target);
    } else {
      await writeFile(target, "cross-platform fixture\n");
    }
  }
  await packageRelease({
    assetsDirectory,
    outputDirectory,
    placeholder: false,
    version,
  });
  await verifyPackages(outputDirectory, {
    checkUnixModes: process.platform !== "win32",
  });

  const manifest = JSON.parse(
    await readFile(join(outputDirectory, "manifest.json"), "utf8"),
  ) as {
    packages: { filename: string; name: string }[];
  };
  const facade = tarballFor(
    manifest.packages,
    facadePackageName,
    outputDirectory,
  );
  const platform = tarballFor(
    manifest.packages,
    platformPackage.npmName,
    outputDirectory,
  );

  await smokeInstall("npm", [
    "install",
    "--ignore-scripts",
    "--no-audit",
    "--no-fund",
    platform,
    facade,
  ]);
  // Where this version is published, `bun add` alone also installs the registry
  // copy of the platform package under the facade, which resolves that copy. The
  // override makes the staged tarball satisfy the facade's dependency too.
  await smokeInstall("bun", ["add", "--ignore-scripts", platform, facade], {
    [platformPackage.npmName]: platform,
  });
  await smokeMissingOptional(facade);
  console.log(
    `Host npm smoke passed for ${platformPackage.npmName} using ${basename(binaryPath)}`,
  );
} finally {
  await rm(temporaryDirectory, { force: true, recursive: true });
}

async function smokeInstall(
  manager: "bun" | "npm",
  installArguments: readonly string[],
  tarballOverrides: Readonly<Record<string, string>> = {},
): Promise<void> {
  const directory = join(temporaryDirectory, `install-${manager}`);
  await mkdir(directory);
  // Relative specifiers with forward slashes keep Windows drive letters and
  // backslashes out of the `file:` references.
  const overrides = Object.fromEntries(
    Object.entries(tarballOverrides).map(([name, tarball]) => [
      name,
      `file:${relative(directory, tarball).replaceAll("\\", "/")}`,
    ]),
  );
  await writeFile(
    join(directory, "package.json"),
    `${JSON.stringify({ name: "treeboot-smoke", private: true, type: "module", overrides })}\n`,
  );
  await run([manager, ...installArguments], directory);
  await assertNodeApiRunsStagedBinary(manager, directory);
  if (manager === "npm") {
    await writeFile(
      join(directory, "consumer.cts"),
      'import treeboot = require("treeboot");\n' +
        "const binaryPath: string = treeboot.getBinaryPath();\n" +
        "treeboot.spawnTreeboot([binaryPath]);\n",
    );
    await run(
      [
        "node",
        join(root, "node_modules", "typescript", "bin", "tsc"),
        "--noEmit",
        "--strict",
        "--module",
        "NodeNext",
        "--moduleResolution",
        "NodeNext",
        "--target",
        "ES2022",
        "--types",
        "node",
        "--typeRoots",
        join(root, "node_modules", "@types"),
        "consumer.cts",
      ],
      directory,
    );
  }
  const localBinDirectory = join(directory, "node_modules", ".bin");
  const localShims = treebootShims(localBinDirectory);
  if (localShims.length === 0) {
    throw new Error(`${manager} installed no local treeboot executable shim`);
  }
  assertNoAncestorTreebootShims(directory);
  if (process.platform !== "win32") {
    await assertLocalShimRunsFacadeBin(directory, localBinDirectory);
  }
  const launcherDirectory = join(temporaryDirectory, `${manager}-launcher`);
  const runtimeDirectory =
    process.platform === "win32"
      ? undefined
      : await linkNodeRuntime(directory, join(launcherDirectory, "runtime"));
  const launch =
    manager === "npm"
      ? await isolatedNpmLauncher(
          localBinDirectory,
          launcherDirectory,
          runtimeDirectory,
        )
      : {
          command: [process.execPath, "x", "--no-install", "treeboot"],
          environment: await isolatedBunEnvironment(
            localBinDirectory,
            launcherDirectory,
            runtimeDirectory,
          ),
        };
  const versionOutput = await runWithOutput(
    [...launch.command, "--version"],
    directory,
    launch.environment,
  );
  if (!/^treeboot \S+/m.test(versionOutput)) {
    throw new Error(
      `${manager} installed treeboot shim returned no version output`,
    );
  }
  if (versionOutput.trim() !== binaryVersionOutput) {
    throw new Error(
      `${manager} launcher printed '${versionOutput.trim()}', not the staged ` +
        `binary's '${binaryVersionOutput}'`,
    );
  }
  console.log(versionOutput.trim());

  if (manager === "bun") {
    await assertMissingLocalBunInstallFails(
      directory,
      localShims,
      launch.environment,
    );
  } else if (process.platform !== "win32") {
    // Windows has no executable bit to break the local shim with.
    await assertBrokenLocalNpmShimFails(
      directory,
      localBinDirectory,
      launcherDirectory,
      runtimeDirectory,
    );
  }
}

// A published binary can print the same version as the staged one, so each
// facade entry point must resolve the binary of the top-level platform package,
// which the staged tarball was installed as, and its contents must match the
// staged binary. The local launcher resolves it the same way.
async function assertNodeApiRunsStagedBinary(
  manager: "bun" | "npm",
  directory: string,
): Promise<void> {
  const esmBinaryPath = await runWithOutput(
    [
      "node",
      "--input-type=module",
      "--eval",
      'import { getBinaryPath } from "treeboot"; ' +
        "process.stdout.write(getBinaryPath());",
    ],
    directory,
    process.env,
  );
  const commonJsBinaryPath = await runWithOutput(
    [
      "node",
      "--eval",
      "process.stdout.write(require('treeboot').getBinaryPath());",
    ],
    directory,
    process.env,
  );
  const stagedBinary = await readFile(binaryPath);
  const expectedPath = await realpath(join(directory, installedBinary));
  for (const [entryPoint, resolvedPath] of [
    ["ESM", esmBinaryPath],
    ["CommonJS", commonJsBinaryPath],
  ] as const) {
    if ((await realpath(resolvedPath)) !== expectedPath) {
      throw new Error(
        `${manager} install: the ${entryPoint} facade resolves ${resolvedPath}, ` +
          `not the staged platform package's ${expectedPath}`,
      );
    }
    if (!stagedBinary.equals(await readFile(resolvedPath))) {
      throw new Error(
        `${manager} install: the ${entryPoint} facade resolves ${resolvedPath}, ` +
          `whose contents differ from the staged binary ${binaryPath}`,
      );
    }
  }

  const spawnOutput = await runWithOutput(
    [
      "node",
      "--input-type=module",
      "--eval",
      'import { spawnTreebootSync } from "treeboot"; ' +
        "const result = spawnTreebootSync(['--version'], { encoding: 'utf8' }); " +
        "process.stdout.write(result.stdout ?? ''); " +
        "process.exitCode = result.status ?? 1;",
    ],
    directory,
    process.env,
  );
  if (spawnOutput.trim() !== binaryVersionOutput) {
    throw new Error(
      `${manager} install: spawnTreebootSync printed '${spawnOutput.trim()}', ` +
        `not the staged binary's '${binaryVersionOutput}'`,
    );
  }
}

// npm and Bun put every ancestor's `node_modules/.bin` on the launcher PATH,
// where PATH isolation cannot remove a treeboot shim. npm walks the physical
// working directory, so a symlinked temp directory adds physical ancestors.
function assertNoAncestorTreebootShims(directory: string): void {
  for (const start of new Set([directory, realpathSync(directory)])) {
    let ancestor = start;
    while (dirname(ancestor) !== ancestor) {
      ancestor = dirname(ancestor);
      const shims = treebootShims(join(ancestor, "node_modules", ".bin"));
      if (shims.length > 0) {
        throw new Error(
          `Launcher checks cannot be isolated from ancestor treeboot shims: ${shims.join(", ")}`,
        );
      }
    }
  }
}

// The launcher checks run, and the npm negative check changes the mode of,
// whatever the local shim points at, so it must be the facade's own bin entry.
async function assertLocalShimRunsFacadeBin(
  directory: string,
  localBinDirectory: string,
): Promise<void> {
  const facadeDirectory = join(directory, "node_modules", facadePackageName);
  const facadeManifest = JSON.parse(
    await readFile(join(facadeDirectory, "package.json"), "utf8"),
  ) as { bin?: Record<string, string> };
  const declaredBin = facadeManifest.bin?.treeboot;
  if (declaredBin === undefined) {
    throw new Error(`${facadePackageName} declares no treeboot bin entry`);
  }
  const shim = join(localBinDirectory, "treeboot");
  const [shimTarget, facadeBin] = await Promise.all([
    realpath(shim),
    realpath(join(facadeDirectory, declaredBin)),
  ]);
  if (shimTarget !== facadeBin) {
    throw new Error(
      `Local treeboot shim ${shim} resolves to ${shimTarget}, not the facade bin ${facadeBin}`,
    );
  }
}

type Environment = Record<string, string | undefined>;

function inheritedPath(): string {
  return (
    Object.keys(process.env)
      .filter((key) => key.toLowerCase() === "path")
      .map((key) => process.env[key])
      .find((value) => value !== undefined) ?? ""
  );
}

// A runtime directory goes right after the local bin; it holds no treeboot, so
// the isolation keeps it.
function isolatedEnvironment(
  localBinDirectory: string,
  searchPath: string,
  runtimeDirectory: string | undefined,
): { environment: Environment; path: string } {
  const environment = { ...process.env };
  const path = isolateTreebootPath(
    localBinDirectory,
    runtimeDirectory === undefined
      ? searchPath
      : `${runtimeDirectory}${delimiter}${searchPath}`,
  );
  replaceVariable(
    environment,
    process.platform === "win32" ? "Path" : "PATH",
    path,
  );
  return { environment, path };
}

// `npx --no-install` falls back to the npm global prefix and the npx cache,
// and its shell resolves the bin name from PATH, so a broken local shim could
// otherwise pass through any global treeboot.
async function isolatedNpmLauncher(
  localBinDirectory: string,
  privateDirectory: string,
  runtimeDirectory: string | undefined,
  searchPath = inheritedPath(),
): Promise<{ command: string[]; environment: Environment }> {
  const { environment, path } = isolatedEnvironment(
    localBinDirectory,
    searchPath,
    runtimeDirectory,
  );
  const prefixDirectory = join(privateDirectory, "prefix");
  const cacheDirectory = join(privateDirectory, "cache");
  await mkdir(prefixDirectory, { recursive: true });
  await mkdir(cacheDirectory, { recursive: true });
  replaceVariable(environment, "npm_config_prefix", prefixDirectory);
  replaceVariable(environment, "npm_config_cache", cacheDirectory);

  // Launch npx from the isolated PATH so no removed entry starts it, and keep
  // node there for the shim's `node` lookup. On POSIX the private runtime
  // directory comes first; Windows cannot relink the runtime because `npx.cmd`
  // finds node through its own directory.
  const npx = Bun.which("npx", { PATH: path });
  const node = Bun.which("node", { PATH: path });
  if (npx === null || node === null) {
    throw new Error(
      "npm launcher check cannot be isolated: node and npx were not found on " +
        "the isolated PATH, either because they are missing or because they " +
        "only sit next to a treeboot executable",
    );
  }
  return {
    command: [npx, "--no-install", "treeboot"],
    environment,
  };
}

// node and npx often share a directory with a global treeboot, which PATH
// isolation drops, and both launchers run the facade's `#!/usr/bin/env node`
// CLI. Link the real executables into a private directory instead: asking node
// for its own path sees through version-manager shims, which could re-add tool
// directories to PATH if linked themselves. An npx installed elsewhere stays
// reachable through the isolated PATH.
async function linkNodeRuntime(
  cwd: string,
  runtimeDirectory: string,
): Promise<string> {
  const node = await realpath(
    (
      await runWithOutput(
        ["node", "--print", "process.execPath"],
        cwd,
        process.env,
      )
    ).trim(),
  );
  await mkdir(runtimeDirectory, { recursive: true });
  await symlink(node, join(runtimeDirectory, "node"));
  const npx = await realpath(join(dirname(node), "npx")).catch(() => undefined);
  if (npx !== undefined) {
    await symlink(npx, join(runtimeDirectory, "npx"));
  }
  return runtimeDirectory;
}

async function isolatedBunEnvironment(
  localBinDirectory: string,
  privateDirectory: string,
  runtimeDirectory: string | undefined,
): Promise<Environment> {
  const { environment } = isolatedEnvironment(
    localBinDirectory,
    inheritedPath(),
    runtimeDirectory,
  );

  // `bun x --no-install` also runs a tree that an earlier `bunx` left in its
  // cache: under the install cache, or the temp directory as a fallback and on
  // Windows. Private directories keep those trees out of both launcher checks.
  const cacheDirectory = join(privateDirectory, "cache");
  const tempDirectory = join(privateDirectory, "tmp");
  await mkdir(cacheDirectory, { recursive: true });
  await mkdir(tempDirectory, { recursive: true });
  replaceVariable(environment, "BUN_INSTALL_CACHE_DIR", cacheDirectory);
  for (const name of ["TMPDIR", "TMP", "TEMP"]) {
    replaceVariable(environment, name, tempDirectory);
  }
  return environment;
}

function replaceVariable(
  environment: Environment,
  name: string,
  value: string,
): void {
  for (const key of Object.keys(environment)) {
    if (key.toLowerCase() === name.toLowerCase()) {
      delete environment[key];
    }
  }
  environment[name] = value;
}

async function assertMissingLocalBunInstallFails(
  directory: string,
  localShims: readonly string[],
  environment: Environment,
): Promise<void> {
  // On POSIX, Bun 1.4.4 and later run an installed package's `bin` entry when
  // its `.bin` shim is missing, so hide the facade package along with the
  // shims.
  const localInstall = [
    ...localShims,
    join(directory, "node_modules", facadePackageName),
  ];
  const hidden: string[] = [];
  try {
    for (const path of localInstall) {
      await rename(path, `${path}.disabled`);
      hidden.push(path);
    }
    const child = Bun.spawn(
      [process.execPath, "x", "--no-install", "treeboot", "--version"],
      { cwd: directory, env: environment, stderr: "pipe", stdout: "pipe" },
    );
    const status = await child.exited;
    if (status === 0) {
      throw new Error(
        "Bun launcher resolved treeboot with the local install hidden",
      );
    }
    console.log(
      "Bun launcher rejected global fallback with the local install hidden",
    );
  } finally {
    for (const path of hidden) {
      await rename(`${path}.disabled`, path);
    }
  }
}

async function assertBrokenLocalNpmShimFails(
  directory: string,
  localBinDirectory: string,
  privateDirectory: string,
  runtimeDirectory: string | undefined,
): Promise<void> {
  // A decoy ahead of the inherited PATH stands in for a global treeboot; the
  // launcher must fail rather than fall through to it.
  const decoyDirectory = join(temporaryDirectory, "npm-decoy");
  await mkdir(decoyDirectory);
  await writeFile(
    join(decoyDirectory, "treeboot"),
    "#!/bin/sh\necho 'treeboot decoy'\n",
    { mode: 0o755 },
  );
  const launch = await isolatedNpmLauncher(
    localBinDirectory,
    privateDirectory,
    runtimeDirectory,
    `${decoyDirectory}${delimiter}${inheritedPath()}`,
  );

  // chmod and stat follow the `.bin` symlink to the facade's CLI script.
  const shim = join(localBinDirectory, "treeboot");
  const { mode } = await stat(shim);
  try {
    await chmod(shim, mode & 0o7666);
    const child = Bun.spawn([...launch.command, "--version"], {
      cwd: directory,
      env: launch.environment,
      stderr: "pipe",
      stdout: "pipe",
    });
    const [status, stdout] = await Promise.all([
      child.exited,
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
    ]);
    if (status === 0) {
      throw new Error(
        `npm launcher resolved treeboot with the local shim non-executable: ${stdout.trim()}`,
      );
    }
    console.log(
      "npm launcher rejected a decoy treeboot with the local shim non-executable",
    );
  } finally {
    await chmod(shim, mode & 0o7777);
  }
}

async function smokeMissingOptional(facade: string): Promise<void> {
  const directory = join(temporaryDirectory, "install-missing-optional");
  await mkdir(directory);
  await writeFile(
    join(directory, "package.json"),
    '{"name":"treeboot-missing-smoke","private":true,"type":"module"}\n',
  );
  await run(
    [
      "npm",
      "install",
      "--ignore-scripts",
      "--no-audit",
      "--no-fund",
      "--omit=optional",
      facade,
    ],
    directory,
  );
  await run(
    [
      "node",
      "--input-type=module",
      "--eval",
      'import { getBinaryPath, MissingPlatformPackageError } from "treeboot"; ' +
        "try { getBinaryPath(); process.exit(1); } " +
        "catch (error) { if (!(error instanceof MissingPlatformPackageError)) process.exit(1); }",
    ],
    directory,
  );
}

async function run(command: readonly string[], cwd: string): Promise<void> {
  const child = Bun.spawn([...command], {
    cwd,
    stderr: "inherit",
    stdout: "inherit",
  });
  const status = await child.exited;
  if (status !== 0) {
    throw new Error(`${command[0]} failed with status ${status}`);
  }
}

async function runWithOutput(
  command: readonly string[],
  cwd: string,
  env: Environment,
): Promise<string> {
  const child = Bun.spawn([...command], {
    cwd,
    env,
    stderr: "pipe",
    stdout: "pipe",
  });
  const [status, stderr, stdout] = await Promise.all([
    child.exited,
    new Response(child.stderr).text(),
    new Response(child.stdout).text(),
  ]);
  if (status !== 0) {
    throw new Error(
      `${command[0]} failed with status ${status}: ${stderr.trim()}`,
    );
  }
  return stdout;
}

function tarballFor(
  packages: readonly { filename: string; name: string }[],
  name: string,
  outputDirectory: string,
): string {
  const artifact = packages.find((candidate) => candidate.name === name);
  if (artifact === undefined) {
    throw new Error(`Missing staged tarball for ${name}`);
  }
  return join(outputDirectory, "tarballs", artifact.filename);
}

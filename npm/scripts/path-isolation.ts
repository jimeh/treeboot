import { existsSync } from "node:fs";
import { posix, win32 } from "node:path";

const shimNames = [
  "treeboot",
  "treeboot.cmd",
  "treeboot.exe",
  "treeboot.bat",
  "treeboot.com",
  "treeboot.ps1",
];

type PathPlatform = "posix" | "win32";

// Joins without normalizing, so the OS resolves a `link/..` entry through the
// symlink exactly as a launcher's shell does.
function shimPath(
  binDirectory: string,
  name: string,
  platform: PathPlatform,
): string {
  const trailingSeparator = platform === "win32" ? /[\\/]$/ : /\/$/;
  const separator = platform === "win32" ? win32.sep : posix.sep;
  return trailingSeparator.test(binDirectory)
    ? `${binDirectory}${name}`
    : `${binDirectory}${separator}${name}`;
}

// A Windows entry without a drive letter or UNC share, such as `\tools`,
// resolves against the launcher's current drive, which may differ from ours.
function isRootedEntry(entry: string, platform: PathPlatform): boolean {
  return platform === "win32"
    ? /^(?:[A-Za-z]:[\\/]|[\\/]{2}[^\\/])/.test(entry)
    : posix.isAbsolute(entry);
}

export function treebootShims(
  binDirectory: string,
  platform: PathPlatform = process.platform === "win32" ? "win32" : "posix",
  pathExists: (path: string) => boolean = existsSync,
): string[] {
  return shimNames
    .map((name) => shimPath(binDirectory, name, platform))
    .filter(pathExists);
}

export function isolateTreebootPath(
  localBinDirectory: string,
  originalPath: string,
  platform: PathPlatform = process.platform === "win32" ? "win32" : "posix",
  pathExists: (path: string) => boolean = existsSync,
): string {
  const paths = platform === "win32" ? win32 : posix;
  const unquote = (entry: string): string => entry.replace(/^"(.*)"$/, "$1");
  const normalize = (entry: string): string => {
    const normalized = paths.normalize(unquote(entry));
    return platform === "win32" ? normalized.toLowerCase() : normalized;
  };
  const localBin = normalize(localBinDirectory);
  // A launcher resolves relative entries from its own working directory, not
  // from where this filter would check them, so they are never kept.
  const safeEntries = originalPath
    .split(paths.delimiter)
    .filter((entry) => entry.length > 0)
    .filter((entry) => isRootedEntry(unquote(entry), platform))
    .filter((entry) => normalize(entry) !== localBin)
    .filter(
      (entry) =>
        treebootShims(unquote(entry), platform, pathExists).length === 0,
    );

  return [localBinDirectory, ...safeEntries].join(paths.delimiter);
}

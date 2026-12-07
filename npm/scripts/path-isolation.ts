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

export function treebootShims(
  binDirectory: string,
  platform: PathPlatform = process.platform === "win32" ? "win32" : "posix",
  pathExists: (path: string) => boolean = existsSync,
): string[] {
  const paths = platform === "win32" ? win32 : posix;
  return shimNames
    .map((name) => paths.join(binDirectory, name))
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
    .filter((entry) => paths.isAbsolute(unquote(entry)))
    .filter((entry) => normalize(entry) !== localBin)
    .filter(
      (entry) =>
        !shimNames.some((name) => pathExists(paths.join(unquote(entry), name))),
    );

  return [localBinDirectory, ...safeEntries].join(paths.delimiter);
}

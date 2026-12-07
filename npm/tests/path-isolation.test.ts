import { describe, expect, test } from "bun:test";

import {
  isolateTreebootPath,
  treebootShims,
} from "../scripts/path-isolation.ts";

describe("Bun launcher PATH isolation", () => {
  test("keeps the local bin first and removes POSIX entries with treeboot", () => {
    const existing = new Set(["/mise/bin/treeboot"]);

    expect(
      isolateTreebootPath(
        "/project/node_modules/.bin",
        "/usr/bin:/mise/bin:/project/node_modules/.bin:/opt/bin",
        "posix",
        (path) => existing.has(path),
      ),
    ).toBe("/project/node_modules/.bin:/usr/bin:/opt/bin");
  });

  test("handles Windows shims, separators, quoting, and casing", () => {
    const existing = new Set(["C:\\mise\\bin\\treeboot.cmd"]);

    expect(
      isolateTreebootPath(
        "C:\\project\\node_modules\\.bin",
        'C:\\Windows;"C:\\mise\\bin";c:\\PROJECT\\node_modules\\.bin;D:\\tools',
        "win32",
        (path) => existing.has(path),
      ),
    ).toBe("C:\\project\\node_modules\\.bin;C:\\Windows;D:\\tools");
  });

  test("removes relative POSIX entries", () => {
    expect(
      isolateTreebootPath(
        "/project/node_modules/.bin",
        "/usr/bin:./node_modules/.bin:bin:../tools:/opt/bin",
        "posix",
        () => false,
      ),
    ).toBe("/project/node_modules/.bin:/usr/bin:/opt/bin");
  });

  test("removes relative and drive-relative Windows entries", () => {
    expect(
      isolateTreebootPath(
        "C:\\project\\node_modules\\.bin",
        'C:\\Windows;.\\node_modules\\.bin;"bin";C:tools;D:\\tools',
        "win32",
        () => false,
      ),
    ).toBe("C:\\project\\node_modules\\.bin;C:\\Windows;D:\\tools");
  });

  test("removes Windows entries with batch and command shims", () => {
    const existing = new Set([
      "C:\\mise\\bin\\treeboot.bat",
      "D:\\legacy\\treeboot.com",
    ]);

    expect(
      isolateTreebootPath(
        "C:\\project\\node_modules\\.bin",
        "C:\\Windows;C:\\mise\\bin;D:\\legacy;D:\\tools",
        "win32",
        (path) => existing.has(path),
      ),
    ).toBe("C:\\project\\node_modules\\.bin;C:\\Windows;D:\\tools");
  });

  test("finds all local executable and wrapper forms", () => {
    const existing = new Set([
      "C:\\project\\node_modules\\.bin\\treeboot.exe",
      "C:\\project\\node_modules\\.bin\\treeboot.bat",
      "C:\\project\\node_modules\\.bin\\treeboot.com",
      "C:\\project\\node_modules\\.bin\\treeboot.ps1",
    ]);

    expect(
      treebootShims("C:\\project\\node_modules\\.bin", "win32", (path) =>
        existing.has(path),
      ),
    ).toEqual([...existing]);
  });
});

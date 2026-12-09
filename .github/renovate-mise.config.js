const monthlySchedule = ["* 0-5 1 * *"];
const updateSchedule =
  process.env.RENOVATE_BYPASS_SCHEDULE === "true" ? null : monthlySchedule;

module.exports = {
  allowedCommands: ["^mise trust mise\\.toml$", "^mise lock rust$"],
  allowedUnsafeExecutions: ["mise"],
  branchPrefix: "renovate-mise/",
  customManagers: [
    {
      customType: "regex",
      datasourceTemplate: "github-releases",
      depNameTemplate: "jdx/mise",
      extractVersionTemplate: "^v(?<version>.+)$",
      managerFilePatterns: ["/^\\.github/workflows/[^/]+\\.ya?ml$/"],
      matchStrings: ['CI_MISE_VERSION: "(?<currentValue>[^"]+)"'],
    },
    {
      // Keeps packageManager on the Bun that the mise manager updates; the
      // datasource and version extraction mirror Renovate's mise mapping. The
      // leading newline and two-space indent match only the root key.
      customType: "regex",
      datasourceTemplate: "github-releases",
      depNameTemplate: "bun",
      extractVersionTemplate: "^bun-v(?<version>\\S+)$",
      managerFilePatterns: ["/^package\\.json$/"],
      matchStrings: ['\\n  "packageManager": "bun@(?<currentValue>[^"]+)"'],
      packageNameTemplate: "oven-sh/bun",
    },
  ],
  dependencyDashboard: { enabled: false },
  enabledManagers: ["custom.regex", "mise", "rust-toolchain"],
  extends: ["config:recommended", ":disableDependencyDashboard"],
  lockFileMaintenance: {
    enabled: true,
    groupName: "mise lockfile",
    schedule: updateSchedule,
  },
  minimumReleaseAge: "7 days",
  onboarding: false,
  packageRules: [
    {
      groupName: "mise tools",
      groupSlug: "mise-tools",
      matchManagers: ["custom.regex", "mise"],
    },
    {
      description: "MSRV changes are deliberate; never bump the msrv task's Rust",
      enabled: false,
      matchDepTypes: ["task-msrv-tools"],
      matchManagers: ["mise"],
    },
    {
      extractVersion: "^v?(?<version>.+)$",
      matchDepNames: [
        "github:colbymchenry/codegraph",
        "github:jdx/jactionlint",
        "github:jimeh/treeboot",
      ],
      matchManagers: ["mise"],
    },
    {
      groupName: "Rust toolchain",
      groupSlug: "rust-toolchain",
      matchManagers: ["rust-toolchain"],
      postUpgradeTasks: {
        commands: ["mise trust mise.toml", "mise lock rust"],
        executionMode: "update",
        fileFilters: ["mise.lock"],
        installTools: {
          mise: {},
        },
      },
    },
  ],
  requireConfig: "optional",
  prCreation: "immediate",
  schedule: updateSchedule,
  semanticCommitScope: "deps",
  semanticCommitType: "chore",
  semanticCommits: "enabled",
  timezone: "UTC",
};

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::{self, MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Serialize};
use toml::Spanned;

use crate::context;
use crate::discovery;
use crate::path_filter::{IncludePatternIssue, invalid_include_pattern};
use crate::paths::{self, UnsupportedPath};
use crate::validation::include_issue_message;
use crate::{EnvironmentInput, Error, Result, Worktree, WorktreeOptions};

/// Options for inspecting a treeboot config.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigOptions {
    /// Directory from which config discovery starts.
    pub cwd: Option<PathBuf>,
    /// Overrides the root checkout used for resolved source paths.
    pub root: Option<PathBuf>,
    /// Explicit environment input used for compatibility discovery.
    pub environment: EnvironmentInput,
    /// Uses one specific config file instead of discovery.
    pub config: Option<PathBuf>,
}

/// Loaded treeboot config selected for a worktree.
///
/// ```compile_fail
/// # use treeboot_core::{Config, LoadedConfig};
/// let _ = LoadedConfig {
///     context: todo!(),
///     path: std::path::PathBuf::new(),
///     config: Config::default(),
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LoadedConfig {
    /// Runtime context used while resolving config paths.
    pub context: Worktree,
    /// Config file path.
    pub path: PathBuf,
    /// Parsed and normalized config.
    pub config: Config,
}

/// Result summary for a `treeboot config` invocation.
pub type ConfigReport = LoadedConfig;

/// Parsed and normalized treeboot config.
///
/// ```compile_fail
/// # use treeboot_core::Config;
/// let _ = Config { ..Config::default() };
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Config {
    /// Runtime options declared by the config.
    #[serde(flatten)]
    pub options: ConfigRuntimeOptions,
    /// Settings for the stable worktree ID passed to commands.
    pub worktree_id: WorktreeIdConfig,
    /// Settings for the readable worktree slug passed to commands.
    pub worktree_slug: WorktreeSlugConfig,
    /// Ordered file operations.
    pub files: Vec<FileOperation>,
    /// Ordered command operations.
    pub commands: Vec<CommandOperation>,
    /// Ordered teardown command operations.
    pub teardown_commands: Vec<CommandOperation>,
}

/// Validated settings for the stable worktree ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct WorktreeIdConfig {
    length: usize,
}

impl WorktreeIdConfig {
    /// Creates validated worktree ID settings.
    ///
    /// # Errors
    ///
    /// Returns an error when the length is outside `1..=52`.
    pub fn new(length: usize) -> std::result::Result<Self, WorktreeIdConfigError> {
        validate_worktree_id_length(length)?;
        Ok(Self { length })
    }

    /// Returns the number of encoded digest characters in the ID.
    #[must_use]
    pub const fn length(&self) -> usize {
        self.length
    }
}

impl Default for WorktreeIdConfig {
    fn default() -> Self {
        Self { length: 6 }
    }
}

/// Validation error returned by [`WorktreeIdConfig::new`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct WorktreeIdConfigError {
    message: String,
}

fn validate_worktree_id_length(length: usize) -> std::result::Result<(), WorktreeIdConfigError> {
    if (1..=52).contains(&length) {
        Ok(())
    } else {
        Err(WorktreeIdConfigError {
            message: format!("`worktree_id.length` must be between 1 and 52, got {length}"),
        })
    }
}

/// Validated presentation settings for the readable worktree slug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct WorktreeSlugConfig {
    max_length: usize,
    separator: char,
}

impl WorktreeSlugConfig {
    /// Creates validated worktree slug settings.
    ///
    /// # Errors
    ///
    /// Returns an error when the maximum length cannot hold the shortest
    /// possible slug or the separator is not `-` or `_`.
    pub fn new(
        max_length: usize,
        separator: char,
    ) -> std::result::Result<Self, WorktreeSlugConfigError> {
        if max_length < 3 {
            return Err(WorktreeSlugConfigError {
                kind: WorktreeSlugConfigErrorKind::MaxLength,
                message: format!("`worktree_slug.max_length` must be at least 3, got {max_length}"),
            });
        }
        if !matches!(separator, '-' | '_') {
            return Err(WorktreeSlugConfigError {
                kind: WorktreeSlugConfigErrorKind::Separator,
                message: format!(
                    "`worktree_slug.separator` must be exactly `-` or `_`, got {separator:?}"
                ),
            });
        }
        Ok(Self {
            max_length,
            separator,
        })
    }

    /// Returns the maximum complete slug length.
    #[must_use]
    pub const fn max_length(&self) -> usize {
        self.max_length
    }

    /// Returns the readable-name and ID separator.
    #[must_use]
    pub const fn separator(&self) -> char {
        self.separator
    }
}

impl Default for WorktreeSlugConfig {
    fn default() -> Self {
        Self {
            max_length: 48,
            separator: '-',
        }
    }
}

/// Validation error returned by [`WorktreeSlugConfig::new`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct WorktreeSlugConfigError {
    kind: WorktreeSlugConfigErrorKind,
    message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorktreeSlugConfigErrorKind {
    MaxLength,
    Separator,
    IdentityLength,
}

impl WorktreeSlugConfigError {
    const fn is_separator(&self) -> bool {
        matches!(self.kind, WorktreeSlugConfigErrorKind::Separator)
    }
}

impl Config {
    /// Loads and parses a treeboot config from disk.
    ///
    /// Relative paths inside the config are normalized against the supplied
    /// worktree context.
    ///
    /// # Errors
    ///
    /// Returns an error if the config cannot be read or TOML parsing and
    /// normalization fails.
    pub fn load(path: &Path, context: &Worktree) -> Result<Self> {
        let content = std::fs::read_to_string(path).map_err(|source| Error::ConfigIo {
            path: path.to_path_buf(),
            source,
        })?;

        Self::parse(path, &content, context)
    }

    /// Parses a treeboot config string.
    ///
    /// The path is used for diagnostics. Relative paths inside the config are
    /// normalized against the supplied worktree context.
    ///
    /// # Errors
    ///
    /// Returns an error if TOML parsing or normalization fails.
    pub fn parse(path: &Path, content: &str, context: &Worktree) -> Result<Self> {
        parse_config(path, content, context)
    }

    /// Discovers the selected treeboot config path for a worktree.
    ///
    /// When `requested_config` is provided, it is resolved relative to the
    /// worktree path and must exist. When omitted, standard treeboot config
    /// paths are searched in precedence order.
    ///
    /// # Errors
    ///
    /// Returns an error when a requested config path does not exist.
    pub fn discover_path(
        context: &Worktree,
        requested_config: Option<&Path>,
    ) -> Result<Option<PathBuf>> {
        discovery::discover_config(&context.worktree_path, requested_config)
    }

    /// Discovers, loads, and parses the selected treeboot config.
    ///
    /// Returns `Ok(None)` when no config was requested and no standard config
    /// path exists.
    ///
    /// # Errors
    ///
    /// Returns an error if a requested config path does not exist, the selected
    /// config cannot be read, or TOML parsing and normalization fails.
    pub fn load_discovered(
        context: &Worktree,
        requested_config: Option<&Path>,
    ) -> Result<Option<LoadedConfig>> {
        let Some(path) = Self::discover_path(context, requested_config)? else {
            return Ok(None);
        };
        let config = Self::load(&path, context)?;
        let context = context::with_worktree_identity_config(
            context,
            &config.worktree_id,
            &config.worktree_slug,
        );

        Ok(Some(LoadedConfig {
            context,
            path,
            config,
        }))
    }
}

/// A normalized file operation.
///
/// ```compile_fail
/// # use treeboot_core::{
/// #     FileOperation, FileOperationKind, SourceSpan, SymlinkMode,
/// # };
/// let _ = FileOperation {
///     operation: FileOperationKind::Copy,
///     source: "source".into(),
///     target: "target".into(),
///     source_path: "/root/source".into(),
///     target_path: "/worktree/target".into(),
///     required: false,
///     compare: None,
///     delete: None,
///     symlinks: Some(SymlinkMode::Preserve),
///     include: Vec::new(),
///     ignore: Vec::new(),
///     ignore_metadata: Vec::new(),
///     declaration: SourceSpan::new(0, 0, 1, 1),
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FileOperation {
    /// File operation kind.
    pub operation: FileOperationKind,
    /// Declared source path.
    pub source: PathBuf,
    /// Declared target path.
    pub target: PathBuf,
    /// Source path resolved from the root checkout.
    ///
    /// Planning a `copy` or `sync` resolves [`Self::source`] again instead of
    /// using this path.
    pub source_path: PathBuf,
    /// Target path resolved from the current worktree.
    pub target_path: PathBuf,
    /// Whether a missing source should fail validation.
    pub required: bool,
    /// Sync comparison mode.
    pub compare: Option<SyncCompare>,
    /// Whether sync should delete target-only files.
    pub delete: Option<bool>,
    /// How copy and sync should treat source symlinks.
    pub symlinks: Option<SymlinkMode>,
    /// Source-relative path patterns that narrow copy and sync directory
    /// traversal to matching source paths. Empty means no include filtering.
    pub include: Vec<String>,
    /// Source-relative path patterns ignored by copy and sync.
    pub ignore: Vec<String>,
    /// Metadata fields ignored by copy and sync.
    pub ignore_metadata: Vec<MetadataField>,
    /// Source location for the operation declaration.
    pub declaration: SourceSpan,
}

impl FileOperation {
    /// Creates a normalized copy operation with operation defaults.
    ///
    /// # Errors
    ///
    /// Returns an error when a declared path is unsupported or cannot be
    /// normalized.
    pub fn copy(
        context: &Worktree,
        source: impl Into<PathBuf>,
        target: impl Into<PathBuf>,
        declaration: SourceSpan,
    ) -> Result<Self> {
        Self::new(
            FileOperationKind::Copy,
            context,
            source.into(),
            target.into(),
            declaration,
        )
    }

    /// Creates a normalized symlink operation with operation defaults.
    ///
    /// # Errors
    ///
    /// Returns an error when a declared path is unsupported or cannot be
    /// normalized.
    pub fn symlink(
        context: &Worktree,
        source: impl Into<PathBuf>,
        target: impl Into<PathBuf>,
        declaration: SourceSpan,
    ) -> Result<Self> {
        Self::new(
            FileOperationKind::Symlink,
            context,
            source.into(),
            target.into(),
            declaration,
        )
    }

    /// Creates a normalized sync operation with operation defaults.
    ///
    /// # Errors
    ///
    /// Returns an error when a declared path is unsupported or cannot be
    /// normalized.
    pub fn sync(
        context: &Worktree,
        source: impl Into<PathBuf>,
        target: impl Into<PathBuf>,
        declaration: SourceSpan,
    ) -> Result<Self> {
        Self::new(
            FileOperationKind::Sync,
            context,
            source.into(),
            target.into(),
            declaration,
        )
    }

    fn new(
        operation: FileOperationKind,
        context: &Worktree,
        source: PathBuf,
        target: PathBuf,
        declaration: SourceSpan,
    ) -> Result<Self> {
        let settings =
            normalize_file_operation_settings(operation, FileOperationSettingsInput::default())
                .map_err(|invalid| Error::FileOperationInvalid {
                    operation: operation.as_str(),
                    message: invalid.builder_message(),
                })?;
        build_file_operation(
            operation,
            context,
            &source,
            &target,
            false,
            settings,
            &[],
            declaration,
            FileOperationPathNormalization::ExistingAware,
        )
        .map_err(|error| Error::FileOperationInvalid {
            operation: operation.as_str(),
            message: error.to_string(),
        })
    }

    /// Sets whether a missing source is a validation error.
    #[must_use]
    pub const fn with_required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    /// Sets sync comparison behavior.
    ///
    /// # Errors
    ///
    /// Returns an error when used on a non-sync operation.
    pub fn with_compare(mut self, compare: SyncCompare) -> Result<Self> {
        let mut input = self.settings_input();
        input.compare = Some(compare);
        self.apply_settings(input)?;
        Ok(self)
    }

    /// Sets sync target deletion behavior.
    ///
    /// # Errors
    ///
    /// Returns an error when used on a non-sync operation or combined with a
    /// non-empty include list.
    pub fn with_delete(mut self, delete: bool) -> Result<Self> {
        let mut input = self.settings_input();
        input.delete = Some(delete);
        self.apply_settings(input)?;
        Ok(self)
    }

    /// Sets copy or sync source-symlink behavior.
    ///
    /// # Errors
    ///
    /// Returns an error when used on a symlink operation.
    pub fn with_symlinks(mut self, symlinks: SymlinkMode) -> Result<Self> {
        let mut input = self.settings_input();
        input.symlinks = Some(symlinks);
        self.apply_settings(input)?;
        Ok(self)
    }

    /// Sets copy or sync include patterns.
    ///
    /// # Errors
    ///
    /// Returns an error for an incompatible operation, invalid pattern, or
    /// combination with sync deletion.
    pub fn with_include(mut self, include: Vec<String>) -> Result<Self> {
        let mut input = self.settings_input();
        input.include = include;
        self.apply_settings(input)?;
        Ok(self)
    }

    /// Sets copy or sync ignore patterns.
    ///
    /// # Errors
    ///
    /// Returns an error when used on a symlink operation.
    pub fn with_ignore(mut self, ignore: Vec<String>) -> Result<Self> {
        let mut input = self.settings_input();
        input.ignore = ignore;
        self.apply_settings(input)?;
        Ok(self)
    }

    /// Sets copy or sync ignored metadata fields.
    ///
    /// # Errors
    ///
    /// Returns an error when used on a symlink operation.
    pub fn with_ignore_metadata(mut self, fields: Vec<MetadataField>) -> Result<Self> {
        let mut input = self.settings_input();
        input.ignore_metadata = fields.into_iter().map(raw_metadata_field).collect();
        self.apply_settings(input)?;
        Ok(self)
    }

    fn settings_input(&self) -> FileOperationSettingsInput {
        FileOperationSettingsInput {
            compare: self.compare,
            delete: self.delete,
            symlinks: self.symlinks,
            include: self.include.clone(),
            ignore: self.ignore.clone(),
            ignore_metadata: self
                .ignore_metadata
                .iter()
                .copied()
                .map(raw_metadata_field)
                .collect(),
        }
    }

    fn apply_settings(&mut self, input: FileOperationSettingsInput) -> Result<()> {
        let settings =
            normalize_file_operation_settings(self.operation, input).map_err(|invalid| {
                Error::FileOperationInvalid {
                    operation: self.operation.as_str(),
                    message: invalid.builder_message(),
                }
            })?;
        self.compare = settings.compare;
        self.delete = settings.delete;
        self.symlinks = settings.symlinks;
        self.include = settings.include;
        self.ignore = settings.ignore;
        self.ignore_metadata = settings.ignore_metadata;
        Ok(())
    }
}

const fn raw_metadata_field(field: MetadataField) -> RawMetadataField {
    match field {
        MetadataField::Permissions => RawMetadataField::Permissions,
        MetadataField::Owner => RawMetadataField::Owner,
        MetadataField::Group => RawMetadataField::Group,
    }
}

/// File operation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOperationKind {
    /// Copy source content to the target.
    Copy,
    /// Create a target symlink to the source.
    Symlink,
    /// Reconcile target content with source content.
    Sync,
}

impl FileOperationKind {
    /// Returns the stable lowercase operation name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Symlink => "symlink",
            Self::Sync => "sync",
        }
    }
}

impl fmt::Display for FileOperationKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Sync comparison mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncCompare {
    /// Compare size and modified time.
    Metadata,
    /// Compare file contents.
    Checksum,
}

/// Copy or sync symlink handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymlinkMode {
    /// Recreate safe source symlinks as symlinks.
    Preserve,
}

/// Metadata field ignored by copy and sync operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataField {
    /// Ignore file and directory permissions.
    Permissions,
    /// Ignore file and directory owner.
    Owner,
    /// Ignore file and directory group.
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RawMetadataField {
    Permissions,
    Owner,
    Group,
    Ownership,
}

impl RawMetadataField {
    const fn expanded(self) -> &'static [MetadataField] {
        match self {
            Self::Permissions => &[MetadataField::Permissions],
            Self::Owner => &[MetadataField::Owner],
            Self::Group => &[MetadataField::Group],
            Self::Ownership => &[MetadataField::Owner, MetadataField::Group],
        }
    }
}

/// A normalized command operation.
///
/// ```compile_fail
/// # use treeboot_core::{CommandKind, CommandOperation, SourceSpan};
/// let _ = CommandOperation {
///     name: None,
///     command: CommandKind::Shell { run: "true".into() },
///     cwd: None,
///     cwd_path: None,
///     env: std::collections::BTreeMap::new(),
///     allow_failure: false,
///     declaration: SourceSpan::new(0, 0, 1, 1),
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CommandOperation {
    /// Optional display name.
    pub name: Option<String>,
    /// Command invocation.
    pub command: CommandKind,
    /// Declared working directory.
    pub cwd: Option<PathBuf>,
    /// Working directory resolved from the current worktree.
    pub cwd_path: Option<PathBuf>,
    /// Extra environment variables for this command.
    pub env: BTreeMap<String, String>,
    /// Whether a non-zero exit status should be non-fatal.
    pub allow_failure: bool,
    /// Source location for the command declaration.
    pub declaration: SourceSpan,
}

impl CommandOperation {
    /// Creates a shell command operation with default metadata.
    #[must_use]
    pub fn shell(run: impl Into<String>, declaration: SourceSpan) -> Self {
        Self {
            name: None,
            command: CommandKind::Shell { run: run.into() },
            cwd: None,
            cwd_path: None,
            env: BTreeMap::new(),
            allow_failure: false,
            declaration,
        }
    }

    /// Creates a direct command operation with default metadata.
    #[must_use]
    pub fn direct(
        program: impl Into<String>,
        args: impl IntoIterator<Item = impl Into<String>>,
        declaration: SourceSpan,
    ) -> Self {
        Self {
            name: None,
            command: CommandKind::Direct {
                program: program.into(),
                args: args.into_iter().map(Into::into).collect(),
            },
            cwd: None,
            cwd_path: None,
            env: BTreeMap::new(),
            allow_failure: false,
            declaration,
        }
    }

    /// Sets the optional display name.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets both the declared and normalized working directory.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>, cwd_path: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self.cwd_path = Some(cwd_path.into());
        self
    }

    /// Replaces the per-command environment.
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// Sets whether command failure is non-fatal.
    #[must_use]
    pub const fn with_allow_failure(mut self, allow_failure: bool) -> Self {
        self.allow_failure = allow_failure;
        self
    }
}

/// Command invocation kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommandKind {
    /// Shell command invocation.
    Shell {
        /// Shell command string.
        run: String,
    },
    /// Direct program invocation.
    Direct {
        /// Program executable.
        program: String,
        /// Program arguments.
        args: Vec<String>,
    },
}

/// Runtime options declared by a config file.
///
/// ```compile_fail
/// # use treeboot_core::ConfigRuntimeOptions;
/// let _ = ConfigRuntimeOptions {
///     ..ConfigRuntimeOptions::default()
/// };
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ConfigRuntimeOptions {
    /// Enables strict declarative validation and conflict handling.
    pub strict: bool,
    /// Default path ignore patterns prepended to copy and sync operations.
    pub default_ignore: Vec<String>,
    /// Allows file operation sources outside the root checkout.
    pub dangerously_allow_sources_outside_root: bool,
    /// Allows file operation targets outside the current worktree.
    pub dangerously_allow_targets_outside_worktree: bool,
}

/// Byte and line location for a declaration in a config file.
///
/// ```compile_fail
/// # use treeboot_core::SourceSpan;
/// let _ = SourceSpan {
///     start: 0,
///     end: 0,
///     line: 1,
///     column: 1,
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SourceSpan {
    /// Starting byte offset.
    pub start: usize,
    /// Ending byte offset.
    pub end: usize,
    /// One-based starting line.
    pub line: usize,
    /// One-based starting column.
    pub column: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileOperationSettingsInput {
    pub(crate) compare: Option<SyncCompare>,
    pub(crate) delete: Option<bool>,
    pub(crate) symlinks: Option<SymlinkMode>,
    pub(crate) include: Vec<String>,
    pub(crate) ignore: Vec<String>,
    pub(crate) ignore_metadata: Vec<RawMetadataField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileOperationSettings {
    pub(crate) compare: Option<SyncCompare>,
    pub(crate) delete: Option<bool>,
    pub(crate) symlinks: Option<SymlinkMode>,
    pub(crate) include: Vec<String>,
    pub(crate) ignore: Vec<String>,
    pub(crate) ignore_metadata: Vec<MetadataField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InvalidFileOperationSettings {
    Field(InvalidFileOperationField),
    IncludeWithDelete,
    IncludePattern {
        pattern: String,
        issue: IncludePatternIssue,
    },
}

impl InvalidFileOperationSettings {
    /// Returns the message for settings read from a config file.
    pub(crate) fn config_message(&self) -> String {
        match self {
            Self::Field(field) => format!(
                "`{}` is only valid for {} file operations",
                field.name(),
                field.allowed_operations()
            ),
            Self::IncludeWithDelete => include_with_delete_message(),
            Self::IncludePattern { pattern, issue } => {
                include_issue_message(*issue, pattern, false)
            }
        }
    }

    /// Returns the message for settings given as manual command-line options,
    /// naming pattern lists by their flags.
    pub(crate) fn manual_message(&self) -> String {
        self.unconfigured_message(true)
    }

    /// Returns the message for settings applied through the public
    /// [`FileOperation`] constructors and builder methods, naming pattern
    /// lists by their fields.
    pub(crate) fn builder_message(&self) -> String {
        self.unconfigured_message(false)
    }

    fn unconfigured_message(&self, manual: bool) -> String {
        match self {
            Self::Field(field) => format!(
                "`{}` is only valid for {}",
                field.name(),
                field.allowed_operations()
            ),
            Self::IncludeWithDelete => include_with_delete_message(),
            Self::IncludePattern { pattern, issue } => {
                include_issue_message(*issue, pattern, manual)
            }
        }
    }
}

pub(crate) fn include_with_delete_message() -> String {
    "`include` cannot be combined with `delete = true`; \
     drop `delete` or narrow the operation source instead"
        .to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InvalidFileOperationField {
    Compare,
    Delete,
    Symlinks,
    Include,
    Ignore,
    IgnoreMetadata,
}

impl InvalidFileOperationField {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Compare => "compare",
            Self::Delete => "delete",
            Self::Symlinks => "symlinks",
            Self::Include => "include",
            Self::Ignore => "ignore",
            Self::IgnoreMetadata => "ignore_metadata",
        }
    }

    pub(crate) const fn allowed_operations(self) -> &'static str {
        match self {
            Self::Compare | Self::Delete => "sync",
            Self::Symlinks | Self::Include | Self::Ignore | Self::IgnoreMetadata => "copy and sync",
        }
    }
}

pub(crate) fn normalize_file_operation_settings(
    operation: FileOperationKind,
    input: FileOperationSettingsInput,
) -> std::result::Result<FileOperationSettings, InvalidFileOperationSettings> {
    let compare = match operation {
        FileOperationKind::Sync => Some(input.compare.unwrap_or(SyncCompare::Metadata)),
        FileOperationKind::Copy | FileOperationKind::Symlink => {
            if input.compare.is_some() {
                return Err(InvalidFileOperationSettings::Field(
                    InvalidFileOperationField::Compare,
                ));
            }
            None
        }
    };
    let delete = match operation {
        FileOperationKind::Sync => Some(input.delete.unwrap_or(false)),
        FileOperationKind::Copy | FileOperationKind::Symlink => {
            if input.delete.is_some() {
                return Err(InvalidFileOperationSettings::Field(
                    InvalidFileOperationField::Delete,
                ));
            }
            None
        }
    };
    let symlinks = match operation {
        FileOperationKind::Copy | FileOperationKind::Sync => {
            Some(input.symlinks.unwrap_or(SymlinkMode::Preserve))
        }
        FileOperationKind::Symlink => {
            if input.symlinks.is_some() {
                return Err(InvalidFileOperationSettings::Field(
                    InvalidFileOperationField::Symlinks,
                ));
            }
            None
        }
    };
    let include = match operation {
        FileOperationKind::Copy | FileOperationKind::Sync => {
            for pattern in &input.include {
                if let Some(issue) = invalid_include_pattern(pattern) {
                    return Err(InvalidFileOperationSettings::IncludePattern {
                        pattern: pattern.clone(),
                        issue,
                    });
                }
            }
            input.include
        }
        FileOperationKind::Symlink => {
            if !input.include.is_empty() {
                return Err(InvalidFileOperationSettings::Field(
                    InvalidFileOperationField::Include,
                ));
            }
            Vec::new()
        }
    };
    if operation == FileOperationKind::Sync && delete == Some(true) && !include.is_empty() {
        return Err(InvalidFileOperationSettings::IncludeWithDelete);
    }
    let ignore = match operation {
        FileOperationKind::Copy | FileOperationKind::Sync => input.ignore,
        FileOperationKind::Symlink => {
            if !input.ignore.is_empty() {
                return Err(InvalidFileOperationSettings::Field(
                    InvalidFileOperationField::Ignore,
                ));
            }
            Vec::new()
        }
    };
    let ignore_metadata = match operation {
        FileOperationKind::Copy | FileOperationKind::Sync => {
            normalize_ignored_metadata(input.ignore_metadata)
        }
        FileOperationKind::Symlink => {
            if !input.ignore_metadata.is_empty() {
                return Err(InvalidFileOperationSettings::Field(
                    InvalidFileOperationField::IgnoreMetadata,
                ));
            }
            Vec::new()
        }
    };

    Ok(FileOperationSettings {
        compare,
        delete,
        symlinks,
        include,
        ignore,
        ignore_metadata,
    })
}

pub(crate) fn effective_ignore_patterns(
    operation: FileOperationKind,
    default_ignore: &[String],
    ignore: Vec<String>,
) -> Vec<String> {
    match operation {
        FileOperationKind::Copy | FileOperationKind::Sync => {
            let mut effective = Vec::with_capacity(default_ignore.len() + ignore.len());
            effective.extend(default_ignore.iter().cloned());
            effective.extend(ignore);
            effective
        }
        FileOperationKind::Symlink => ignore,
    }
}

pub(crate) fn normalize_ignored_metadata(fields: Vec<RawMetadataField>) -> Vec<MetadataField> {
    let mut normalized = Vec::new();
    for field in fields {
        for expanded in field.expanded() {
            if !normalized.contains(expanded) {
                normalized.push(*expanded);
            }
        }
    }
    normalized
}

/// Parses, normalizes, and returns the selected config file.
///
/// # Errors
///
/// Returns an error if context discovery fails, no config exists, the requested
/// config path does not exist, the config cannot be read, or TOML parsing and
/// normalization fails.
pub fn inspect_config(options: ConfigOptions) -> Result<ConfigReport> {
    let worktree_options = WorktreeOptions {
        cwd: options.cwd,
        root: options.root,
        environment: options.environment,
    };
    let context = context::resolve(&worktree_options)?;
    Config::load_discovered(&context, options.config.as_deref())?
        .ok_or(Error::NoConfigDetectedStrict)
}

fn parse_config(path: &Path, content: &str, context: &Worktree) -> Result<Config> {
    let raw: RawConfig = toml::from_str(content).map_err(|source| {
        let message = parse_error_message(content, &source);
        Error::ConfigParse {
            path: path.to_path_buf(),
            message,
        }
    })?;

    let identity_constraint_span = raw
        .worktree_slug
        .as_ref()
        .map(|entry| worktree_config_declaration_span(content, entry, "worktree_slug"))
        .or_else(|| {
            raw.worktree_id
                .as_ref()
                .map(|entry| worktree_id_declaration_span(content, entry))
        })
        .unwrap_or_else(|| SourceSpan::from_range(content, 0..content.len()));
    let worktree_id = normalize_worktree_id_config(path, content, raw.worktree_id)?;
    let worktree_slug = normalize_worktree_slug_config(path, content, raw.worktree_slug)?;
    validate_worktree_identity_config(
        path,
        content,
        identity_constraint_span,
        &worktree_id,
        &worktree_slug,
    )?;
    let default_ignore = raw.default_ignore;
    let mut files = Vec::new();
    normalize_file_group(
        path,
        content,
        context,
        &mut files,
        FileOperationKind::Copy,
        raw.copy,
        &default_ignore,
    )?;
    normalize_file_group(
        path,
        content,
        context,
        &mut files,
        FileOperationKind::Symlink,
        raw.symlink,
        &default_ignore,
    )?;
    normalize_file_group(
        path,
        content,
        context,
        &mut files,
        FileOperationKind::Sync,
        raw.sync,
        &default_ignore,
    )?;
    normalize_mixed_files(
        path,
        content,
        context,
        &mut files,
        raw.files,
        &default_ignore,
    )?;
    normalize_file_tables(
        path,
        content,
        context,
        &mut files,
        raw.file,
        &default_ignore,
    )?;

    let mut commands = Vec::new();
    normalize_command_entries(path, content, context, &mut commands, raw.commands)?;
    normalize_command_tables(path, content, context, &mut commands, raw.command)?;
    let mut teardown_commands = Vec::new();
    normalize_command_entries(
        path,
        content,
        context,
        &mut teardown_commands,
        raw.teardown_commands,
    )?;
    normalize_command_tables(
        path,
        content,
        context,
        &mut teardown_commands,
        raw.teardown_command,
    )?;

    Ok(Config {
        options: ConfigRuntimeOptions {
            strict: raw.strict,
            default_ignore,
            dangerously_allow_sources_outside_root: raw.dangerously_allow_sources_outside_root,
            dangerously_allow_targets_outside_worktree: raw
                .dangerously_allow_targets_outside_worktree,
        },
        worktree_id,
        worktree_slug,
        files,
        commands,
        teardown_commands,
    })
}

fn normalize_worktree_id_config(
    path: &Path,
    content: &str,
    raw: Option<Spanned<RawWorktreeIdConfig>>,
) -> Result<WorktreeIdConfig> {
    let Some(raw) = raw else {
        return Ok(WorktreeIdConfig::default());
    };
    let span = worktree_id_declaration_span(content, &raw);
    let raw = raw.into_inner();
    let defaults = WorktreeIdConfig::default();
    let length = raw.length.unwrap_or(defaults.length());

    WorktreeIdConfig::new(length)
        .map_err(|error| invalid_config_error(path, content, span, error.to_string()))
}

fn normalize_worktree_slug_config(
    path: &Path,
    content: &str,
    raw: Option<Spanned<RawWorktreeSlugConfig>>,
) -> Result<WorktreeSlugConfig> {
    let Some(raw) = raw else {
        return Ok(WorktreeSlugConfig::default());
    };
    let span = worktree_config_declaration_span(content, &raw, "worktree_slug");
    let raw = raw.into_inner();
    let defaults = WorktreeSlugConfig::default();
    let max_length = raw.max_length.unwrap_or(defaults.max_length());
    let separator_value = raw.separator.as_deref();
    let separator = match separator_value {
        Some(value) => match single_char(value) {
            Some(separator) => separator,
            None => {
                return Err(invalid_config_error(
                    path,
                    content,
                    span,
                    format!("`worktree_slug.separator` must be exactly `-` or `_`, got {value:?}"),
                ));
            }
        },
        None => defaults.separator(),
    };

    WorktreeSlugConfig::new(max_length, separator).map_err(|error| {
        let message = if error.is_separator() {
            format!(
                "`worktree_slug.separator` must be exactly `-` or `_`, got {:?}",
                separator_value.unwrap_or_default()
            )
        } else {
            error.to_string()
        };
        invalid_config_error(path, content, span, message)
    })
}

fn validate_worktree_identity_config(
    path: &Path,
    content: &str,
    span: SourceSpan,
    id: &WorktreeIdConfig,
    slug: &WorktreeSlugConfig,
) -> Result<()> {
    validate_worktree_identity_settings(id, slug)
        .map_err(|error| invalid_config_error(path, content, span, error.to_string()))
}

pub(crate) fn validate_worktree_identity_settings(
    id: &WorktreeIdConfig,
    slug: &WorktreeSlugConfig,
) -> std::result::Result<(), WorktreeSlugConfigError> {
    let minimum = id.length() + 2;
    if slug.max_length() >= minimum {
        return Ok(());
    }

    Err(WorktreeSlugConfigError {
        kind: WorktreeSlugConfigErrorKind::IdentityLength,
        message: format!(
            "`worktree_slug.max_length` {} cannot hold `worktree_id.length` {}; \
             max_length must be at least {minimum}",
            slug.max_length(),
            id.length()
        ),
    })
}

fn single_char(value: &str) -> Option<char> {
    let mut chars = value.chars();
    let character = chars.next()?;
    chars.next().is_none().then_some(character)
}

fn worktree_id_declaration_span(content: &str, entry: &Spanned<RawWorktreeIdConfig>) -> SourceSpan {
    worktree_config_declaration_span(content, entry, "worktree_id")
}

fn worktree_config_declaration_span<T>(content: &str, entry: &Spanned<T>, key: &str) -> SourceSpan {
    let range = entry.span();
    let line_start = content[..range.start]
        .rfind('\n')
        .map_or(0, |position| position + 1);
    let key_start = content[line_start..range.start]
        .find(key)
        .map_or(range.start, |position| line_start + position);
    SourceSpan::from_range(content, key_start..range.end)
}

fn normalize_file_group(
    path: &Path,
    content: &str,
    context: &Worktree,
    files: &mut Vec<FileOperation>,
    operation: FileOperationKind,
    entries: Vec<Spanned<RawFileEntry>>,
    default_ignore: &[String],
) -> Result<()> {
    for entry in entries {
        let span = entry_span(content, &entry);
        let entry = entry.into_inner();
        let object = match entry {
            RawFileEntry::Path(source) => RawFileObject {
                operation: None,
                source: Some(source),
                target: None,
                required: false,
                compare: None,
                delete: None,
                symlinks: None,
                include: Vec::new(),
                ignore: Vec::new(),
                ignore_metadata: Vec::new(),
            },
            RawFileEntry::Object(object) => object,
        };

        if object.operation.is_some() {
            return invalid_config(
                path,
                content,
                span,
                "`operation` is only valid in `files` and `[[file]]` entries",
            );
        }

        files.push(normalize_file_object(
            path,
            content,
            context,
            operation,
            object,
            span,
            default_ignore,
        )?);
    }

    Ok(())
}

fn normalize_mixed_files(
    path: &Path,
    content: &str,
    context: &Worktree,
    files: &mut Vec<FileOperation>,
    entries: Vec<Spanned<RawFileObject>>,
    default_ignore: &[String],
) -> Result<()> {
    for entry in entries {
        let span = entry_span(content, &entry);
        let object = entry.into_inner();
        let operation = required_operation(path, content, span, object.operation)?;
        files.push(normalize_file_object(
            path,
            content,
            context,
            operation,
            object,
            span,
            default_ignore,
        )?);
    }

    Ok(())
}

fn normalize_file_tables(
    path: &Path,
    content: &str,
    context: &Worktree,
    files: &mut Vec<FileOperation>,
    entries: Vec<Spanned<RawFileObject>>,
    default_ignore: &[String],
) -> Result<()> {
    normalize_mixed_files(path, content, context, files, entries, default_ignore)
}

fn normalize_file_object(
    path: &Path,
    content: &str,
    context: &Worktree,
    operation: FileOperationKind,
    object: RawFileObject,
    span: SourceSpan,
    default_ignore: &[String],
) -> Result<FileOperation> {
    let source = object.source.ok_or_else(|| {
        invalid_config_error(
            path,
            content,
            span,
            "file operation is missing required `source`",
        )
    })?;
    let target = object.target.unwrap_or_else(|| source.clone());
    let settings = normalize_file_operation_settings(
        operation,
        FileOperationSettingsInput {
            compare: object.compare,
            delete: object.delete,
            symlinks: object.symlinks,
            include: object.include,
            ignore: object.ignore,
            ignore_metadata: object.ignore_metadata,
        },
    )
    .map_err(|invalid| invalid_config_error(path, content, span, invalid.config_message()))?;

    let source = PathBuf::from(source);
    let target = PathBuf::from(target);
    build_file_operation(
        operation,
        context,
        &source,
        &target,
        object.required,
        settings,
        default_ignore,
        span,
        FileOperationPathNormalization::ExistingAware,
    )
    .map_err(|error| invalid_config_error(path, content, span, error.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileOperationPathNormalization {
    ExistingAware,
    PreserveIdentity,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_file_operation(
    operation: FileOperationKind,
    context: &Worktree,
    source: &Path,
    target: &Path,
    required: bool,
    settings: FileOperationSettings,
    default_ignore: &[String],
    declaration: SourceSpan,
    path_normalization: FileOperationPathNormalization,
) -> std::result::Result<FileOperation, NormalizedFileOperationError> {
    let source_path = resolve_operation_path(
        FileOperationPathRole::Source,
        &context.root_path,
        source,
        false,
        path_normalization,
    )?;
    let target_path = resolve_operation_path(
        FileOperationPathRole::Target,
        &context.worktree_path,
        target,
        true,
        path_normalization,
    )?;

    Ok(FileOperation {
        operation,
        source: source.to_path_buf(),
        target: target.to_path_buf(),
        source_path,
        target_path,
        required,
        compare: settings.compare,
        delete: settings.delete,
        symlinks: settings.symlinks,
        include: settings.include,
        ignore: effective_ignore_patterns(operation, default_ignore, settings.ignore),
        ignore_metadata: settings.ignore_metadata,
        declaration,
    })
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FileOperationPathRole {
    Source,
    Target,
}

impl FileOperationPathRole {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Target => "target",
        }
    }
}

#[derive(Debug)]
pub(crate) struct NormalizedFileOperationError {
    role: FileOperationPathRole,
    path: PathBuf,
    issue: FileOperationPathIssue,
}

#[derive(Debug)]
pub(crate) enum FileOperationPathIssue {
    Unsupported(&'static str),
    Normalize(std::io::Error),
}

impl NormalizedFileOperationError {
    pub(crate) const fn role(&self) -> FileOperationPathRole {
        self.role
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) const fn issue(&self) -> &FileOperationPathIssue {
        &self.issue
    }
}

impl fmt::Display for NormalizedFileOperationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.issue {
            FileOperationPathIssue::Unsupported(reason) => write!(
                formatter,
                "{} path `{}`: unsupported path: {reason}",
                self.role.as_str(),
                self.path.display(),
            ),
            FileOperationPathIssue::Normalize(error) => write!(
                formatter,
                "{} path `{}`: failed to normalize: {error}",
                self.role.as_str(),
                self.path.display(),
            ),
        }
    }
}

fn resolve_operation_path(
    role: FileOperationPathRole,
    base: &Path,
    path: &Path,
    preserve_final: bool,
    path_normalization: FileOperationPathNormalization,
) -> std::result::Result<PathBuf, NormalizedFileOperationError> {
    let resolved =
        paths::resolve_path(base, path).map_err(|source| NormalizedFileOperationError {
            role,
            path: path.to_path_buf(),
            issue: FileOperationPathIssue::Unsupported(source.reason()),
        })?;
    if path_normalization == FileOperationPathNormalization::PreserveIdentity {
        return Ok(resolved);
    }
    if !preserve_final {
        return paths::normalize_maybe_existing(&resolved).map_err(|source| {
            NormalizedFileOperationError {
                role,
                path: path.to_path_buf(),
                issue: FileOperationPathIssue::Normalize(source),
            }
        });
    }

    let Some(name) = resolved.file_name() else {
        return paths::normalize_maybe_existing(&resolved).map_err(|source| {
            NormalizedFileOperationError {
                role,
                path: path.to_path_buf(),
                issue: FileOperationPathIssue::Normalize(source),
            }
        });
    };
    let parent = resolved.parent().unwrap_or_else(|| Path::new("."));
    let mut normalized =
        paths::normalize_maybe_existing(parent).map_err(|source| NormalizedFileOperationError {
            role,
            path: path.to_path_buf(),
            issue: FileOperationPathIssue::Normalize(source),
        })?;
    normalized.push(name);
    Ok(paths::normalize_lexical(&normalized))
}

fn required_operation(
    path: &Path,
    content: &str,
    span: SourceSpan,
    operation: Option<FileOperationKind>,
) -> Result<FileOperationKind> {
    operation.ok_or_else(|| {
        invalid_config_error(
            path,
            content,
            span,
            "file operation is missing required `operation`",
        )
    })
}

fn normalize_command_entries(
    path: &Path,
    content: &str,
    context: &Worktree,
    commands: &mut Vec<CommandOperation>,
    entries: Vec<Spanned<RawCommandEntry>>,
) -> Result<()> {
    for entry in entries {
        let span = entry_span(content, &entry);
        let object = match entry.into_inner() {
            RawCommandEntry::Run(run) => RawCommandObject {
                name: None,
                run: Some(run),
                program: None,
                args: None,
                cwd: None,
                env: BTreeMap::new(),
                allow_failure: false,
            },
            RawCommandEntry::Object(object) => object,
        };

        commands.push(normalize_command_object(
            path, content, context, object, span,
        )?);
    }

    Ok(())
}

fn normalize_command_tables(
    path: &Path,
    content: &str,
    context: &Worktree,
    commands: &mut Vec<CommandOperation>,
    entries: Vec<Spanned<RawCommandObject>>,
) -> Result<()> {
    for entry in entries {
        let span = entry_span(content, &entry);
        commands.push(normalize_command_object(
            path,
            content,
            context,
            entry.into_inner(),
            span,
        )?);
    }

    Ok(())
}

fn normalize_command_object(
    path: &Path,
    content: &str,
    context: &Worktree,
    object: RawCommandObject,
    span: SourceSpan,
) -> Result<CommandOperation> {
    let command = match (object.run, object.program) {
        (Some(_), Some(_)) => {
            return invalid_config(
                path,
                content,
                span,
                "`run` and `program` are mutually exclusive",
            );
        }
        (Some(_), None) if object.args.is_some() => {
            return invalid_config(path, content, span, "`args` requires `program`");
        }
        (Some(run), None) => CommandKind::Shell { run },
        (None, Some(program)) => CommandKind::Direct {
            program,
            args: object.args.unwrap_or_default(),
        },
        (None, None) => {
            return invalid_config(
                path,
                content,
                span,
                "command is missing required `run` or `program`",
            );
        }
    };
    let cwd_path = object
        .cwd
        .as_ref()
        .map(|cwd| resolve_path(path, content, span, &context.worktree_path, Path::new(cwd)))
        .transpose()?;

    Ok(CommandOperation {
        name: object.name,
        command,
        cwd: object.cwd.map(PathBuf::from),
        cwd_path,
        env: object.env,
        allow_failure: object.allow_failure,
        declaration: span,
    })
}

fn resolve_path(
    config_path: &Path,
    content: &str,
    span: SourceSpan,
    base: &Path,
    path: &Path,
) -> Result<PathBuf> {
    let resolved = paths::resolve_path(base, path).map_err(|source| {
        invalid_config_error(
            config_path,
            content,
            span,
            unsupported_path_message(path, source),
        )
    })?;

    paths::normalize_maybe_existing(&resolved).map_err(|source| {
        invalid_config_error(
            config_path,
            content,
            span,
            normalize_path_message(path, source),
        )
    })
}

fn unsupported_path_message(path: &Path, source: UnsupportedPath) -> String {
    format!("unsupported path `{}`: {}", path.display(), source.reason())
}

fn normalize_path_message(path: &Path, source: std::io::Error) -> String {
    format!("failed to normalize path `{}`: {}", path.display(), source)
}

fn parse_error_message(content: &str, error: &toml::de::Error) -> String {
    match error.span() {
        Some(span) => format!("{} {}", error.message(), location_suffix(content, &span)),
        None => error.message().to_owned(),
    }
}

fn invalid_config<T>(
    path: &Path,
    content: &str,
    span: SourceSpan,
    message: impl Into<String>,
) -> Result<T> {
    Err(invalid_config_error(path, content, span, message))
}

fn invalid_config_error(
    path: &Path,
    content: &str,
    span: SourceSpan,
    message: impl Into<String>,
) -> Error {
    Error::ConfigInvalid {
        path: path.to_path_buf(),
        message: format!(
            "{} {}",
            message.into(),
            location_suffix(content, &(span.start..span.end))
        ),
    }
}

fn entry_span<T>(content: &str, entry: &Spanned<T>) -> SourceSpan {
    SourceSpan::from_range(content, entry.span())
}

fn location_suffix(content: &str, range: &std::ops::Range<usize>) -> String {
    let span = SourceSpan::from_range(content, range.clone());
    format!("at line {}, column {}", span.line, span.column)
}

impl SourceSpan {
    /// Creates source attribution from byte and line coordinates.
    #[must_use]
    pub const fn new(start: usize, end: usize, line: usize, column: usize) -> Self {
        Self {
            start,
            end,
            line,
            column,
        }
    }

    fn from_range(content: &str, range: std::ops::Range<usize>) -> Self {
        let (line, column) = line_column(content, range.start);

        Self {
            start: range.start,
            end: range.end,
            line,
            column,
        }
    }
}

fn line_column(content: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;

    for character in content[..offset.min(content.len())].chars() {
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }

    (line, column)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawConfig {
    strict: bool,
    default_ignore: Vec<String>,
    worktree_id: Option<Spanned<RawWorktreeIdConfig>>,
    worktree_slug: Option<Spanned<RawWorktreeSlugConfig>>,
    dangerously_allow_sources_outside_root: bool,
    dangerously_allow_targets_outside_worktree: bool,
    copy: Vec<Spanned<RawFileEntry>>,
    symlink: Vec<Spanned<RawFileEntry>>,
    sync: Vec<Spanned<RawFileEntry>>,
    files: Vec<Spanned<RawFileObject>>,
    file: Vec<Spanned<RawFileObject>>,
    commands: Vec<Spanned<RawCommandEntry>>,
    command: Vec<Spanned<RawCommandObject>>,
    teardown_commands: Vec<Spanned<RawCommandEntry>>,
    teardown_command: Vec<Spanned<RawCommandObject>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawWorktreeIdConfig {
    length: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawWorktreeSlugConfig {
    max_length: Option<usize>,
    separator: Option<String>,
}

#[derive(Debug)]
enum RawFileEntry {
    Path(String),
    Object(RawFileObject),
}

impl<'de> Deserialize<'de> for RawFileEntry {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct RawFileEntryVisitor;

        impl<'de> Visitor<'de> for RawFileEntryVisitor {
            type Value = RawFileEntry;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a path string or file operation object")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(RawFileEntry::Path(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(RawFileEntry::Path(value))
            }

            fn visit_map<M>(self, map: M) -> std::result::Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                RawFileObject::deserialize(MapAccessDeserializer::new(map))
                    .map(RawFileEntry::Object)
            }
        }

        deserializer.deserialize_any(RawFileEntryVisitor)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawFileObject {
    operation: Option<FileOperationKind>,
    source: Option<String>,
    target: Option<String>,
    required: bool,
    compare: Option<SyncCompare>,
    delete: Option<bool>,
    symlinks: Option<SymlinkMode>,
    include: Vec<String>,
    ignore: Vec<String>,
    ignore_metadata: Vec<RawMetadataField>,
}

#[derive(Debug)]
enum RawCommandEntry {
    Run(String),
    Object(RawCommandObject),
}

impl<'de> Deserialize<'de> for RawCommandEntry {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct RawCommandEntryVisitor;

        impl<'de> Visitor<'de> for RawCommandEntryVisitor {
            type Value = RawCommandEntry;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a shell command string or command object")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(RawCommandEntry::Run(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(RawCommandEntry::Run(value))
            }

            fn visit_map<M>(self, map: M) -> std::result::Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                RawCommandObject::deserialize(MapAccessDeserializer::new(map))
                    .map(RawCommandEntry::Object)
            }
        }

        deserializer.deserialize_any(RawCommandEntryVisitor)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawCommandObject {
    name: Option<String>,
    run: Option<String>,
    program: Option<String>,
    args: Option<Vec<String>>,
    cwd: Option<String>,
    env: BTreeMap<String, String>,
    allow_failure: bool,
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use crate::test_support::symlink_dir;

    use super::*;

    fn context() -> Worktree {
        Worktree::from_parts(
            PathBuf::from("/repo"),
            PathBuf::from("/repo-worktree"),
            "main".to_owned(),
            BTreeMap::from([("TREEBOOT_ROOT_PATH".to_owned(), OsString::from("/repo"))]),
        )
    }

    fn parse(content: &str) -> Config {
        parse_config(Path::new(".treeboot.toml"), content, &context()).expect("config should parse")
    }

    fn parse_error(content: &str) -> String {
        parse_config(Path::new(".treeboot.toml"), content, &context())
            .expect_err("config should fail")
            .to_string()
    }

    fn assert_parse_error_contains(content: &str, expected: &str) {
        let error = parse_error(content);

        assert!(
            error.contains(expected),
            "expected error to contain {expected:?}, got {error:?}"
        );
    }

    #[test]
    fn parse_config_should_default_worktree_id_settings() {
        let config = parse("");

        assert_eq!(config.worktree_id.length(), 6);
        assert_eq!(config.worktree_slug.max_length(), 48);
        assert_eq!(config.worktree_slug.separator(), '-');
    }

    #[test]
    fn parse_config_should_default_omitted_worktree_identity_fields() {
        let config = parse(r#"worktree_slug = { separator = "_" }"#);

        assert_eq!(config.worktree_id.length(), 6);
        assert_eq!(config.worktree_slug.max_length(), 48);
        assert_eq!(config.worktree_slug.separator(), '_');
    }

    #[test]
    fn parse_config_should_reject_partial_identity_with_incompatible_defaults() {
        let error = parse_error(r#"worktree_id = { length = 50 }"#);

        assert!(error.contains("max_length` 48"));
        assert!(error.contains("length` 50"));
        assert!(error.contains("line 1, column 1"));
    }

    #[test]
    fn parse_config_should_serialize_normalized_identity_settings() {
        let config = parse(
            r#"
worktree_id = { length = 10 }
worktree_slug = { max_length = 64, separator = "_" }
"#,
        );
        let value = serde_json::to_value(config).expect("config should serialize");

        assert_eq!(value["worktree_id"], serde_json::json!({ "length": 10 }));
        assert_eq!(
            value["worktree_slug"],
            serde_json::json!({ "max_length": 64, "separator": "_" })
        );
    }

    #[test]
    fn parse_config_should_reject_worktree_id_length_outside_digest() {
        for length in [0, 53] {
            assert_parse_error_contains(
                &format!("worktree_id = {{ length = {length} }}"),
                "must be between 1 and 52",
            );
        }
    }

    #[test]
    fn parse_config_should_reject_insufficient_worktree_slug_max_length() {
        let error = parse_error(
            r#"
strict = true

worktree_id = { length = 6 }

worktree_slug = { max_length = 7 }
"#,
        );

        assert!(error.contains("max_length must be at least 8"), "{error}");
        assert!(error.contains("line 6, column 1"), "{error}");
    }

    #[test]
    fn parse_config_should_attribute_default_slug_constraint_to_declared_worktree_id() {
        let error = parse_error(
            r#"
strict = true

worktree_id = { length = 50 }
"#,
        );

        assert!(error.contains("max_length must be at least 52"), "{error}");
        assert!(error.contains("line 4, column 1"), "{error}");
    }

    #[test]
    fn parse_config_should_accept_exact_worktree_slug_length_boundary() {
        let config = parse(r#"worktree_slug = { max_length = 8 }"#);

        assert_eq!(config.worktree_slug.max_length(), 8);
    }

    #[test]
    fn parse_config_should_reject_invalid_worktree_slug_separators() {
        for separator in ["", "--", "x", ".", "é"] {
            let error = parse_error(&format!("worktree_slug = {{ separator = {separator:?} }}"));

            assert!(
                error.contains("must be exactly `-` or `_`"),
                "unexpected error: {error}"
            );
            assert!(
                error.contains(&format!("got {separator:?}")),
                "expected actual separator value in {error:?}"
            );
            assert!(error.contains("line 1, column 1"), "{error}");
        }
    }

    #[test]
    fn parse_config_should_locate_invalid_worktree_slug_table_declaration() {
        let error = parse_error(
            r#"strict = true
commands = ["mise install"]

[worktree_slug]
separator = "--"
"#,
        );

        assert!(error.contains(r#"got "--""#), "{error}");
        assert!(error.contains("line 4, column 1"), "{error}");
    }

    #[test]
    fn parse_config_should_reject_unreleased_composite_worktree_id_fields() {
        for field in ["max_length", "hash_length", "separator"] {
            assert_parse_error_contains(
                &format!("worktree_id = {{ {field} = 1 }}"),
                "unknown field",
            );
        }
    }

    fn toml_basic_string_path(path: &Path) -> String {
        path.display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    }

    #[test]
    fn parse_config_should_normalize_file_operations_in_spec_order() {
        let config = parse(
            r#"
sync = ["sync-dir"]
copy = [".env"]
symlink = [{ source = "shared/bin", target = "bin" }]
files = [{ operation = "copy", source = ".npmrc" }]

[[file]]
operation = "sync"
source = "editor"
target = ".editor"
"#,
        );

        let operations = config
            .files
            .iter()
            .map(|operation| (operation.operation, operation.source.as_path()))
            .collect::<Vec<_>>();

        assert_eq!(
            operations,
            vec![
                (FileOperationKind::Copy, Path::new(".env")),
                (FileOperationKind::Symlink, Path::new("shared/bin")),
                (FileOperationKind::Sync, Path::new("sync-dir")),
                (FileOperationKind::Copy, Path::new(".npmrc")),
                (FileOperationKind::Sync, Path::new("editor")),
            ]
        );
    }

    #[test]
    fn parse_config_should_apply_file_defaults() {
        let config = parse(
            r#"
copy = [{ source = ".env.local" }]
sync = ["shared/config"]
"#,
        );

        let copy = &config.files[0];
        let sync = &config.files[1];

        assert_eq!(copy.target, PathBuf::from(".env.local"));
        assert!(!copy.required);
        assert_eq!(copy.symlinks, Some(SymlinkMode::Preserve));
        assert!(copy.ignore.is_empty());
        assert!(copy.ignore_metadata.is_empty());
        assert_eq!(sync.compare, Some(SyncCompare::Metadata));
        assert_eq!(sync.delete, Some(false));
        assert!(sync.ignore.is_empty());
        assert!(sync.ignore_metadata.is_empty());
    }

    #[test]
    fn parse_config_should_preserve_explicit_sync_options() {
        let config = parse(
            r#"
sync = [{
  source = "shared/config",
  compare = "checksum",
  delete = true,
  symlinks = "preserve",
}]
"#,
        );

        let sync = &config.files[0];

        assert_eq!(sync.compare, Some(SyncCompare::Checksum));
        assert_eq!(sync.delete, Some(true));
        assert_eq!(sync.symlinks, Some(SymlinkMode::Preserve));
    }

    #[test]
    fn parse_config_should_normalize_ignored_metadata() {
        let config = parse(
            r#"
copy = [{ source = ".env", ignore_metadata = ["ownership", "permissions", "owner"] }]
sync = [{ source = "shared", ignore_metadata = ["group"] }]
"#,
        );

        assert_eq!(
            config.files[0].ignore_metadata,
            vec![
                MetadataField::Owner,
                MetadataField::Group,
                MetadataField::Permissions,
            ]
        );
        assert_eq!(config.files[1].ignore_metadata, vec![MetadataField::Group]);
    }

    #[test]
    fn parse_config_should_preserve_explicit_include_patterns() {
        let config = parse(
            r#"
copy = [{ source = "shared", include = ["docs/**", "*.toml"] }]
sync = [{ source = "editor", include = ["settings/**"] }]
"#,
        );

        assert_eq!(config.files[0].include, vec!["docs/**", "*.toml"]);
        assert_eq!(config.files[1].include, vec!["settings/**"]);
    }

    #[test]
    fn parse_config_should_default_include_to_empty() {
        let config = parse("copy = [\"shared\"]\n");

        assert!(config.files[0].include.is_empty());
    }

    #[test]
    fn parse_config_should_reject_include_on_symlink_file_operations() {
        assert_parse_error_contains(
            "symlink = [{ source = \"shared\", include = [\"docs/**\"] }]\n",
            "`include` is only valid for copy and sync file operations",
        );
        assert_parse_error_contains(
            r#"
[[file]]
operation = "symlink"
source = "shared"
include = ["docs/**"]
"#,
            "`include` is only valid for copy and sync file operations",
        );
    }

    #[test]
    fn parse_config_should_reject_include_with_sync_delete() {
        assert_parse_error_contains(
            "sync = [{ source = \"shared\", include = [\"docs/**\"], delete = true }]\n",
            "`include` cannot be combined with `delete = true`",
        );
        assert_parse_error_contains(
            r#"
files = [{ operation = "sync", source = "shared", include = ["docs/**"], delete = true }]
"#,
            "`include` cannot be combined with `delete = true`",
        );
    }

    #[test]
    fn parse_config_should_allow_empty_include_with_sync_delete() {
        let config = parse("sync = [{ source = \"shared\", include = [], delete = true }]\n");

        assert!(config.files[0].include.is_empty());
        assert_eq!(config.files[0].delete, Some(true));
    }

    #[test]
    fn parse_config_should_reject_inert_include_patterns() {
        assert_parse_error_contains(
            "copy = [{ source = \"shared\", include = [\"!docs\"] }]\n",
            "include pattern `!docs` uses `!` negation; use `ignore` to exclude paths",
        );
        assert_parse_error_contains(
            "copy = [{ source = \"shared\", include = [\"  \"] }]\n",
            "include pattern \"  \" is blank",
        );
        assert_parse_error_contains(
            "copy = [{ source = \"shared\", include = [\"# docs\"] }]\n",
            "include pattern `# docs` is a gitignore comment",
        );
    }

    #[test]
    fn parse_config_should_report_inert_include_entries_before_other_invalid_entries() {
        // `x[z-a]` is invalid too, but the inert-entry check covers the whole
        // list during parsing, before any pattern is compiled.
        assert_parse_error_contains(
            "copy = [{ source = \"shared\", include = [\"x[z-a]\", \"!docs\"] }]\n",
            "include pattern `!docs` uses `!` negation",
        );
    }

    #[test]
    fn parse_config_should_accept_escaped_include_prefixes() {
        let config =
            parse(r#"copy = [{ source = "shared", include = ['\!literal', '\#literal'] }]"#);

        assert_eq!(config.files[0].include, vec![r"\!literal", r"\#literal"]);
    }

    #[test]
    fn parse_config_should_keep_comment_and_blank_patterns_valid_in_ignore() {
        let config =
            parse("copy = [{ source = \"shared\", ignore = [\"# comment\", \"\", \"!keep\"] }]\n");

        assert_eq!(config.files[0].ignore, vec!["# comment", "", "!keep"]);
    }

    #[test]
    fn parse_config_should_preserve_explicit_ignore_patterns() {
        let config = parse(
            r#"
copy = [{ source = ".env", ignore = ["**/vendor/**", "!**/vendor/keep/**"] }]
sync = [{ source = "shared", ignore = ["cache/", "!cache/keep"] }]
"#,
        );

        assert_eq!(
            config.files[0].ignore,
            vec!["**/vendor/**", "!**/vendor/keep/**"]
        );
        assert_eq!(config.files[1].ignore, vec!["cache/", "!cache/keep"]);
    }

    #[test]
    fn parse_config_should_prepend_default_ignore_to_copy_and_sync() {
        let config = parse(
            r#"
default_ignore = [".DS_Store", "Thumbs.db"]
copy = [{ source = ".env", ignore = ["!.DS_Store"] }]
sync = [{ source = "shared", ignore = ["cache/"] }]
"#,
        );

        assert_eq!(
            config.options.default_ignore,
            vec![".DS_Store", "Thumbs.db"]
        );
        assert_eq!(
            config.files[0].ignore,
            vec![".DS_Store", "Thumbs.db", "!.DS_Store"]
        );
        assert_eq!(
            config.files[1].ignore,
            vec![".DS_Store", "Thumbs.db", "cache/"]
        );
    }

    #[test]
    fn parse_config_should_prepend_default_ignore_to_mixed_file_entries() {
        let config = parse(
            r#"
default_ignore = [".DS_Store"]
files = [
  { operation = "copy", source = ".env", ignore = ["!.DS_Store"] },
  { operation = "symlink", source = "bin" },
]

[[file]]
operation = "sync"
source = "shared"
ignore = ["cache/"]
"#,
        );

        assert_eq!(config.files[0].ignore, vec![".DS_Store", "!.DS_Store"]);
        assert!(config.files[1].ignore.is_empty());
        assert_eq!(config.files[2].ignore, vec![".DS_Store", "cache/"]);
    }

    #[test]
    fn parse_config_should_not_apply_default_ignore_to_symlink() {
        let config = parse(
            r#"
default_ignore = [".DS_Store"]
symlink = ["shared/bin"]
"#,
        );

        assert!(config.files[0].ignore.is_empty());
    }

    #[test]
    fn parse_config_should_reject_ignore_on_symlink_file_operations() {
        assert_parse_error_contains(
            r#"
symlink = [{ source = "link", ignore = ["**/tmp/**"] }]
"#,
            "`ignore` is only valid for copy and sync",
        );
    }

    #[test]
    fn parse_config_should_reject_ignored_metadata_on_symlink_file_operations() {
        assert_parse_error_contains(
            r#"
symlink = [{ source = "link", ignore_metadata = ["ownership"] }]
"#,
            "`ignore_metadata` is only valid for copy and sync",
        );
    }

    #[test]
    fn parse_config_should_apply_runtime_options() {
        let config = parse(
            r#"
strict = true
default_ignore = [".DS_Store"]
dangerously_allow_sources_outside_root = true
dangerously_allow_targets_outside_worktree = true
"#,
        );

        assert!(config.options.strict);
        assert_eq!(config.options.default_ignore, vec![".DS_Store"]);
        assert!(config.options.dangerously_allow_sources_outside_root);
        assert!(config.options.dangerously_allow_targets_outside_worktree);
    }

    #[test]
    fn parse_config_should_reject_nested_validation_options() {
        assert_parse_error_contains(
            r#"
[validation]
dangerously_allow_sources_outside_root = true
"#,
            "unknown field",
        );
    }

    #[test]
    fn parse_config_should_resolve_absolute_paths_without_rebasing() {
        let temp = std::env::temp_dir().join("treeboot-config-absolute-paths");
        let source = temp.join("shared").join("..").join(".env");
        let target = temp.join("worktree").join("..").join("worktree/.env");
        let cwd = temp.join("worktree").join("..").join("worktree/app");
        let config = parse(&format!(
            r#"
copy = [{{ source = "{}", target = "{}" }}]
commands = [{{ program = "make", cwd = "{}" }}]
"#,
            toml_basic_string_path(&source),
            toml_basic_string_path(&target),
            toml_basic_string_path(&cwd),
        ));

        assert_eq!(
            config.files[0].source_path,
            paths::normalize_maybe_existing(&temp.join(".env")).expect("source should normalize")
        );
        assert_eq!(
            config.files[0].target_path,
            paths::normalize_maybe_existing(&temp.join("worktree/.env"))
                .expect("target should normalize")
        );
        assert_eq!(
            config.commands[0].cwd_path,
            Some(
                paths::normalize_maybe_existing(&temp.join("worktree/app"))
                    .expect("cwd should normalize")
            )
        );
    }

    #[test]
    fn parse_config_should_normalize_relative_paths_through_existing_aliases() {
        let temp = tempfile::TempDir::new().expect("tempdir should be created");
        let actual = temp.path().join("actual");
        let root = actual.join("root");
        let worktree = actual.join("worktree");
        let alias = temp.path().join("alias");
        let alias_root = alias.join("root");
        let alias_worktree = alias.join("worktree");
        std::fs::create_dir_all(root.join("shared")).expect("root source dir should be created");
        std::fs::create_dir_all(worktree.join("app")).expect("worktree app dir should be created");
        std::fs::create_dir_all(&alias).expect("alias dir should be created");
        symlink_dir(&root, &alias_root).expect("root alias should be created");
        symlink_dir(&worktree, &alias_worktree).expect("worktree alias should be created");

        let context = Worktree::from_parts(
            alias_root,
            alias_worktree,
            "main".to_owned(),
            BTreeMap::new(),
        );
        let config = parse_config(
            Path::new(".treeboot.toml"),
            r#"
copy = [{ source = "shared/.env", target = ".env" }]
commands = [{ program = "make", cwd = "app" }]
"#,
            &context,
        )
        .expect("config should parse");

        assert_eq!(
            config.files[0].source_path,
            paths::normalize_maybe_existing(&root.join("shared/.env"))
                .expect("source should normalize through alias")
        );
        assert_eq!(
            config.files[0].target_path,
            paths::normalize_maybe_existing(&worktree.join(".env"))
                .expect("target should normalize through alias")
        );
        assert_eq!(
            config.commands[0].cwd_path,
            Some(
                paths::normalize_maybe_existing(&worktree.join("app"))
                    .expect("cwd should normalize through alias")
            )
        );
    }

    #[cfg(windows)]
    #[test]
    fn parse_config_should_reject_drive_relative_windows_paths() {
        assert_parse_error_contains(
            r#"copy = [{ source = 'C:shared/.env' }]"#,
            "drive-relative paths are not supported",
        );
    }

    #[cfg(windows)]
    #[test]
    fn parse_config_should_reject_root_relative_windows_paths() {
        assert_parse_error_contains(
            r#"commands = [{ program = "git", cwd = '\app' }]"#,
            "root-relative paths without a drive or share are not supported",
        );
    }

    #[test]
    fn parse_config_should_normalize_command_forms() {
        let config = parse(
            r#"
commands = [
  "mise install",
  { run = "bundle install" },
]

[[command]]
program = "npm"
args = ["install"]
cwd = "web"
allow_failure = true
"#,
        );

        assert_eq!(config.commands.len(), 3);
        assert_eq!(
            config.commands[0].command,
            CommandKind::Shell {
                run: "mise install".to_owned()
            }
        );
        assert_eq!(
            config.commands[2].command,
            CommandKind::Direct {
                program: "npm".to_owned(),
                args: vec!["install".to_owned()]
            }
        );
        assert_eq!(
            config.commands[2].cwd_path,
            Some(
                paths::normalize_maybe_existing(&context().worktree_path.join("web"))
                    .expect("expected cwd should normalize")
            )
        );
    }

    #[test]
    fn parse_config_should_normalize_teardown_command_forms_in_order() {
        let config = parse(
            r#"
teardown_commands = [
  "mise run stop",
  { name = "Drop database", program = "mise", args = ["run", "db:drop"] },
]

[[teardown_command]]
run = "rm -f marker"
allow_failure = true
"#,
        );

        assert!(config.commands.is_empty());
        assert_eq!(config.teardown_commands.len(), 3);
        assert_eq!(
            config.teardown_commands[0].command,
            CommandKind::Shell {
                run: "mise run stop".to_owned()
            }
        );
        assert_eq!(
            config.teardown_commands[1].name.as_deref(),
            Some("Drop database")
        );
        assert!(config.teardown_commands[2].allow_failure);
    }

    #[test]
    fn parse_config_should_default_teardown_commands_to_empty() {
        assert!(parse("").teardown_commands.is_empty());
    }

    #[test]
    fn config_default_should_be_empty() {
        let config = Config::default();
        assert_eq!(config.options, ConfigRuntimeOptions::default());
        assert!(config.files.is_empty());
        assert!(config.commands.is_empty());
        assert!(config.teardown_commands.is_empty());
    }

    #[test]
    fn stable_operation_constructors_should_install_defaults() {
        let context = context();
        let span = SourceSpan::new(0, 0, 1, 1);
        let copy =
            FileOperation::copy(&context, "source", "target", span).expect("copy should normalize");
        let symlink = FileOperation::symlink(&context, "source", "target", span)
            .expect("symlink should normalize");
        let sync =
            FileOperation::sync(&context, "source", "target", span).expect("sync should normalize");

        assert_eq!(copy.symlinks, Some(SymlinkMode::Preserve));
        assert_eq!(symlink.symlinks, None);
        assert_eq!(sync.compare, Some(SyncCompare::Metadata));
        assert_eq!(sync.delete, Some(false));
    }

    #[test]
    fn file_operation_builders_should_name_include_fields_in_pattern_errors() {
        let copy = FileOperation::copy(&context(), "source", "target", SourceSpan::new(0, 0, 1, 1))
            .expect("copy should normalize");

        let error = copy
            .with_include(vec!["!docs".to_owned()])
            .expect_err("negated include should fail");

        assert_eq!(
            error.to_string(),
            "invalid copy file operation: include pattern `!docs` uses `!` negation; \
             use `ignore` to exclude paths"
        );
    }

    #[test]
    fn stable_command_constructors_should_apply_modifiers() {
        let command =
            CommandOperation::direct("mise", ["run", "db:drop"], SourceSpan::new(0, 0, 1, 1))
                .with_name("Drop database")
                .with_cwd("app", "/repo-worktree/app")
                .with_env(BTreeMap::from([("MODE".to_owned(), "test".to_owned())]))
                .with_allow_failure(true);

        assert_eq!(command.name.as_deref(), Some("Drop database"));
        assert_eq!(command.cwd.as_deref(), Some(Path::new("app")));
        assert_eq!(
            command.cwd_path.as_deref(),
            Some(Path::new("/repo-worktree/app"))
        );
        assert!(command.allow_failure);
    }

    #[test]
    fn parse_config_should_normalize_command_metadata_and_defaults() {
        let config = parse(
            r#"
commands = [{
  name = "Install",
  program = "npm",
  env = { NODE_ENV = "development" },
}]
"#,
        );

        let command = &config.commands[0];

        assert_eq!(command.name.as_deref(), Some("Install"));
        assert_eq!(command.env["NODE_ENV"], "development");
        assert!(!command.allow_failure);
    }

    #[test]
    fn parse_config_should_reject_async_command_field() {
        assert_parse_error_contains(
            r#"commands = [{ run = "npm install", async = true }]"#,
            "unknown field",
        );
        assert_parse_error_contains(
            r#"commands = [{ run = "npm install", async = false }]"#,
            "unknown field",
        );
    }

    #[test]
    fn parse_config_should_allow_program_without_args() {
        let config = parse(r#"commands = [{ program = "mise" }]"#);

        assert_eq!(
            config.commands[0].command,
            CommandKind::Direct {
                program: "mise".to_owned(),
                args: Vec::new()
            }
        );
    }

    #[test]
    fn parse_config_should_reject_mutually_exclusive_command_fields() {
        assert_parse_error_contains(
            r#"commands = [{ run = "npm install", program = "npm" }]"#,
            "mutually exclusive",
        );
    }

    #[test]
    fn parse_config_should_reject_args_without_program() {
        assert_parse_error_contains(
            r#"commands = [{ run = "npm install", args = [] }]"#,
            "`args` requires `program`",
        );
    }

    #[test]
    fn parse_config_should_reject_missing_command_invocation() {
        assert_parse_error_contains(
            r#"commands = [{ name = "Install" }]"#,
            "missing required `run` or `program`",
        );
    }

    #[test]
    fn parse_config_should_reject_unknown_fields() {
        assert_parse_error_contains(
            r#"copy = [{ source = ".env", unknown = true }]"#,
            "unknown field",
        );
    }

    #[test]
    fn parse_config_should_reject_missing_file_operation() {
        assert_parse_error_contains(
            r#"files = [{ source = ".env" }]"#,
            "missing required `operation`",
        );
    }

    #[test]
    fn parse_config_should_reject_missing_file_source() {
        assert_parse_error_contains(
            r#"copy = [{ target = ".env" }]"#,
            "missing required `source`",
        );
    }

    #[test]
    fn parse_config_should_reject_operation_in_specific_file_groups() {
        assert_parse_error_contains(
            r#"copy = [{ operation = "copy", source = ".env" }]"#,
            "`operation` is only valid in `files` and `[[file]]` entries",
        );
    }

    #[test]
    fn parse_config_should_reject_compare_on_copy_file_operations() {
        assert_parse_error_contains(
            r#"copy = [{ source = ".env", compare = "checksum" }]"#,
            "`compare` is only valid for sync file operations",
        );
    }

    #[test]
    fn parse_config_should_reject_delete_on_symlink_file_operations() {
        assert_parse_error_contains(
            r#"symlink = [{ source = ".env", delete = true }]"#,
            "`delete` is only valid for sync file operations",
        );
    }

    #[test]
    fn parse_config_should_reject_legacy_delete_extra_field() {
        assert_parse_error_contains(
            r#"sync = [{ source = "shared", delete_extra = true }]"#,
            "unknown field `delete_extra`",
        );
    }

    #[test]
    fn parse_config_should_reject_symlinks_on_symlink_file_operations() {
        assert_parse_error_contains(
            r#"symlink = [{ source = ".env", symlinks = "preserve" }]"#,
            "`symlinks` is only valid for copy and sync file operations",
        );
    }

    #[test]
    fn parse_config_should_report_invalid_toml_location() {
        assert_parse_error_contains("commands = [\n", "line 1, column");
    }
}

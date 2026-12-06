//! On-disk plugin registry.
//!
//! Layout:
//!
//! ```text
//! <root>/                      # typically <platform>/plugins
//!   state.json                 # host-owned enabled/installed_at/last_error
//!   <plugin-id>/manifest.json  # copied plugin tree
//!   <plugin-id>/...
//! ```
//!
//! Installing a plugin copies the whole source directory into `<root>/<id>`
//! after validating the manifest and walking the tree. Links are rejected, the
//! tree is size-limited, and the new version is staged in a hidden sibling
//! directory before it replaces the old one.
//!
//! `state.json` is host state, never plugin code. Enabled flags survive a
//! reinstall of the same id; `installed_at` is refreshed and `last_error` is
//! cleared. Replacing a plugin is atomic for readers in the sense that the
//! published `<root>/<id>` directory is always either the old complete tree or
//! the new complete tree; there is a brief moment between the two renames where
//! the directory is absent. (Neither Windows nor Unix can exchange two
//! non-empty directories in a single syscall.)

use std::collections::BTreeMap;
use std::fs::{self, File, Metadata};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{PluginError, PluginResult};
use crate::manifest::{PluginKind, PluginManifest, is_valid_plugin_id, validate_plugin_id};

/// Maximum number of regular files in one plugin tree.
pub const MAX_PLUGIN_FILES: usize = 4_096;
/// Maximum number of directories in one plugin tree.
pub const MAX_PLUGIN_DIRS: usize = 2_048;
/// Maximum size of a single file in a plugin tree (32 MiB).
pub const MAX_PLUGIN_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum total size of a plugin tree (64 MiB).
pub const MAX_PLUGIN_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum directory nesting depth of a plugin tree.
pub const MAX_PLUGIN_DEPTH: usize = 32;

const STATE_FILE: &str = "state.json";

/// A plugin known to the registry, merged from its manifest and host state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub enabled: bool,
    pub installed_at: i64,
    pub path: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PluginState {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    installed_at: i64,
    #[serde(default)]
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RegistryState {
    #[serde(default = "state_version")]
    version: u32,
    #[serde(default)]
    plugins: BTreeMap<String, PluginState>,
}

fn state_version() -> u32 {
    1
}

impl Default for RegistryState {
    fn default() -> Self {
        Self {
            version: state_version(),
            plugins: BTreeMap::new(),
        }
    }
}

/// Handle to a plugin registry directory.
///
/// The handle is cheap to keep for the life of the process and serialises
/// mutations with an internal mutex. It is not cloneable on purpose: separate
/// handles to the same directory are not coordinated across processes.
#[derive(Debug)]
pub struct PluginRegistry {
    root: PathBuf,
    state: Mutex<RegistryState>,
}

impl PluginRegistry {
    /// Open (or create) a registry rooted at `root`.
    pub fn open(root: impl Into<PathBuf>) -> PluginResult<Self> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(|error| {
            PluginError::Io(format!("create registry {}: {error}", root.display()))
        })?;
        let root = fs::canonicalize(&root).map_err(|error| {
            PluginError::Io(format!("resolve registry {}: {error}", root.display()))
        })?;
        let state_path = root.join(STATE_FILE);
        let state = match fs::read(&state_path) {
            Ok(bytes) => serde_json::from_slice::<RegistryState>(&bytes).map_err(|error| {
                PluginError::Json(format!(
                    "parse registry state {}: {error}",
                    state_path.display()
                ))
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => RegistryState::default(),
            Err(error) => {
                return Err(PluginError::Io(format!(
                    "read registry state {}: {error}",
                    state_path.display()
                )));
            }
        };
        Ok(Self {
            root,
            state: Mutex::new(state),
        })
    }

    /// Canonical registry root (where plugin directories live).
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn lock_state(&self) -> MutexGuard<'_, RegistryState> {
        // A panic while holding the lock cannot corrupt the filesystem: every
        // write is staged and renamed. Recovering the inner state keeps the
        // registry usable after a bug elsewhere.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// All valid installed plugins, sorted by plugin id.
    ///
    /// Directories that are not valid plugin ids, have no readable manifest, or
    /// declare a different id than their directory name are skipped. This keeps
    /// the return type simple and never invents a manifest for broken on-disk
    /// state.
    pub fn list(&self) -> Vec<InstalledPlugin> {
        let state = self.lock_state();
        let mut plugins = Vec::new();
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(_) => return plugins,
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !is_valid_plugin_id(&name) {
                continue;
            }
            if let Some(plugin) = self.load_plugin(&name, &state) {
                plugins.push(plugin);
            }
        }
        plugins.sort_by(|left, right| left.manifest.id.cmp(&right.manifest.id));
        plugins
    }

    /// Fetch one plugin by id.
    pub fn get(&self, id: &str) -> Option<InstalledPlugin> {
        if !is_valid_plugin_id(id) {
            return None;
        }
        let state = self.lock_state();
        self.load_plugin(id, &state)
    }

    /// Install or atomically replace the plugin described by `source_dir`.
    ///
    /// The entire source tree is copied. Installing an id that is already
    /// present replaces it; the previous enabled flag is preserved, while
    /// `installed_at` is refreshed and `last_error` cleared. If `source_dir` is
    /// already the registry directory for its own id (the scaffold flow), it is
    /// validated and enabled in place rather than copied onto itself.
    pub fn install(&self, source_dir: &Path) -> PluginResult<InstalledPlugin> {
        let mut state = self.lock_state();

        let source_meta = fs::symlink_metadata(source_dir).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                PluginError::NotFound(format!("plugin source {}", source_dir.display()))
            } else {
                PluginError::Io(format!(
                    "inspect plugin source {}: {error}",
                    source_dir.display()
                ))
            }
        })?;
        if is_link_like(&source_meta) {
            return Err(PluginError::UnsafePath(format!(
                "plugin source {} is a symlink or reparse point",
                source_dir.display()
            )));
        }
        if !source_meta.is_dir() {
            return Err(PluginError::InvalidSource(format!(
                "plugin source {} is not a directory",
                source_dir.display()
            )));
        }
        let source = fs::canonicalize(source_dir).map_err(|error| {
            PluginError::Io(format!(
                "resolve plugin source {}: {error}",
                source_dir.display()
            ))
        })?;

        // Read the manifest first, but never follow a linked manifest.json.
        let manifest_path = source.join("manifest.json");
        match fs::symlink_metadata(&manifest_path) {
            Ok(meta) if meta.is_file() && !is_link_like(&meta) => {}
            Ok(_) => {
                return Err(PluginError::InvalidSource(format!(
                    "{} is not a regular file",
                    manifest_path.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(PluginError::InvalidSource(format!(
                    "{} is required",
                    manifest_path.display()
                )));
            }
            Err(error) => {
                return Err(PluginError::Io(format!(
                    "inspect {}: {error}",
                    manifest_path.display()
                )));
            }
        }
        let manifest = PluginManifest::load_dir(&source)?;
        validate_plugin_id(&manifest.id)?;
        let id = manifest.id.clone();
        let target = self.root.join(&id);

        if let Ok(meta) = fs::symlink_metadata(&target) {
            if is_link_like(&meta) {
                return Err(PluginError::UnsafePath(format!(
                    "registry entry {} is a symlink or reparse point",
                    target.display()
                )));
            }
            if !meta.is_dir() {
                return Err(PluginError::UnsafePath(format!(
                    "registry entry {} is not a directory",
                    target.display()
                )));
            }
        }

        // Scaffolded plugins already live in the registry. "Install" then means
        // "validate and enable in place".
        let target_canonical = fs::canonicalize(&target).ok();
        if target_canonical.as_deref() == Some(source.as_path()) {
            inspect_tree(&source)?;
            state.plugins.insert(
                id.clone(),
                PluginState {
                    enabled: true,
                    installed_at: now(),
                    last_error: None,
                },
            );
            save_state(&self.root, &state)?;
            return self
                .load_plugin(&id, &state)
                .ok_or_else(|| PluginError::NotFound(format!("plugin {id}")));
        }

        // Never allow an install to copy the registry (or an ancestor) into
        // itself, or to copy a source tree into a directory that contains it.
        if target.starts_with(&source) || source.starts_with(&target) {
            return Err(PluginError::UnsafePath(format!(
                "plugin source {} overlaps registry destination {}",
                source.display(),
                target.display()
            )));
        }

        inspect_tree(&source)?;

        let staging = self
            .root
            .join(format!(".install-{}", Uuid::new_v4().simple()));
        fs::create_dir(&staging).map_err(|error| {
            PluginError::Io(format!("create staging {}: {error}", staging.display()))
        })?;
        if let Err(error) = copy_tree(&source, &staging, &source) {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }

        let previous = self.root.join(format!(".old-{}", Uuid::new_v4().simple()));
        let had_target = fs::symlink_metadata(&target).is_ok();
        if had_target {
            fs::rename(&target, &previous).map_err(|error| {
                let _ = fs::remove_dir_all(&staging);
                PluginError::Io(format!(
                    "stage existing plugin {}: {error}",
                    target.display()
                ))
            })?;
        }
        if let Err(error) = fs::rename(&staging, &target) {
            if had_target {
                let _ = fs::rename(&previous, &target);
            }
            let _ = fs::remove_dir_all(&staging);
            return Err(PluginError::Io(format!(
                "publish plugin {}: {error}",
                target.display()
            )));
        }
        if had_target {
            // Best effort: a leftover .old-* directory is ignored by list().
            let _ = fs::remove_dir_all(&previous);
        }

        let enabled = state
            .plugins
            .get(&id)
            .map(|entry| entry.enabled)
            .unwrap_or(true);
        state.plugins.insert(
            id.clone(),
            PluginState {
                enabled,
                installed_at: now(),
                last_error: None,
            },
        );
        // The plugin is already published. Do not attempt a destructive
        // rollback; report the persistence failure so the operator can repair
        // the registry state.
        save_state(&self.root, &state)?;
        self.load_plugin(&id, &state)
            .ok_or_else(|| PluginError::NotFound(format!("plugin {id}")))
    }

    /// Enable or disable an installed plugin.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> PluginResult<InstalledPlugin> {
        validate_plugin_id(id)?;
        let mut state = self.lock_state();
        let target = self.plugin_dir(id);
        let meta = fs::symlink_metadata(&target).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                PluginError::NotFound(format!("plugin {id}"))
            } else {
                PluginError::Io(format!("inspect {}: {error}", target.display()))
            }
        })?;
        if is_link_like(&meta) || !meta.is_dir() {
            return Err(PluginError::UnsafePath(format!(
                "registry entry {} is not a directory",
                target.display()
            )));
        }
        let manifest_path = target.join("manifest.json");
        match fs::symlink_metadata(&manifest_path) {
            Ok(meta) if meta.is_file() && !is_link_like(&meta) => {}
            _ => {
                return Err(PluginError::InvalidManifest(format!(
                    "{} must be a regular file",
                    manifest_path.display()
                )));
            }
        }
        PluginManifest::load_dir(&target)?;
        state
            .plugins
            .entry(id.to_string())
            .or_insert_with(|| PluginState {
                enabled,
                installed_at: now(),
                last_error: None,
            })
            .enabled = enabled;
        save_state(&self.root, &state)?;
        self.load_plugin(id, &state)
            .ok_or_else(|| PluginError::NotFound(format!("plugin {id}")))
    }

    /// Record the most recent call failure for an installed plugin.
    ///
    /// The host does not mutate the registry itself (it receives a snapshot),
    /// so Studio or another caller can persist the error shown in the UI.
    pub fn set_last_error(&self, id: &str, error: Option<&str>) -> PluginResult<InstalledPlugin> {
        validate_plugin_id(id)?;
        let mut state = self.lock_state();
        if !self.plugin_dir(id).is_dir() {
            return Err(PluginError::NotFound(format!("plugin {id}")));
        }
        state
            .plugins
            .entry(id.to_string())
            .or_insert_with(|| PluginState {
                enabled: false,
                installed_at: now(),
                last_error: None,
            })
            .last_error = error.map(str::to_string);
        save_state(&self.root, &state)?;
        self.load_plugin(id, &state)
            .ok_or_else(|| PluginError::NotFound(format!("plugin {id}")))
    }

    /// Remove a plugin directory and its host state.
    pub fn remove(&self, id: &str) -> PluginResult<()> {
        validate_plugin_id(id)?;
        let mut state = self.lock_state();
        let target = self.plugin_dir(id);
        let meta = fs::symlink_metadata(&target).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                PluginError::NotFound(format!("plugin {id}"))
            } else {
                PluginError::Io(format!("inspect {}: {error}", target.display()))
            }
        })?;
        if is_link_like(&meta) || !meta.is_dir() {
            return Err(PluginError::UnsafePath(format!(
                "refusing to remove non-directory registry entry {}",
                target.display()
            )));
        }
        fs::remove_dir_all(&target).map_err(|error| {
            PluginError::Io(format!("remove plugin {}: {error}", target.display()))
        })?;
        state.plugins.remove(id);
        save_state(&self.root, &state)?;
        Ok(())
    }

    /// Write a runnable starter plugin into `<root>/<id>` and return its path.
    ///
    /// The scaffold is disabled until [`PluginRegistry::install`] (which
    /// validates and enables in place) or [`PluginRegistry::set_enabled`] is
    /// called.
    pub fn scaffold(&self, id: &str, kind: PluginKind) -> PluginResult<PathBuf> {
        validate_plugin_id(id)?;
        let mut state = self.lock_state();
        let dir = crate::scaffold::write_scaffold(&self.root, id, kind)?;
        state.plugins.insert(
            id.to_string(),
            PluginState {
                enabled: false,
                installed_at: now(),
                last_error: None,
            },
        );
        save_state(&self.root, &state)?;
        Ok(display_path(&dir))
    }

    /// Load one plugin by id, requiring that directory name and manifest id
    /// agree. Returns `None` for missing or invalid entries.
    fn load_plugin(&self, id: &str, state: &RegistryState) -> Option<InstalledPlugin> {
        let target = self.plugin_dir(id);
        let meta = fs::symlink_metadata(&target).ok()?;
        if is_link_like(&meta) || !meta.is_dir() {
            return None;
        }
        let manifest_path = target.join("manifest.json");
        let manifest_meta = fs::symlink_metadata(&manifest_path).ok()?;
        if !manifest_meta.is_file() || is_link_like(&manifest_meta) {
            return None;
        }
        let manifest = PluginManifest::load_dir(&target).ok()?;
        if manifest.id != id {
            return None;
        }
        let entry = state.plugins.get(id);
        Some(InstalledPlugin {
            manifest,
            enabled: entry.map(|value| value.enabled).unwrap_or(false),
            installed_at: entry.map(|value| value.installed_at).unwrap_or(0),
            path: display_path(&target).to_string_lossy().into_owned(),
            last_error: entry.and_then(|value| value.last_error.clone()),
        })
    }

    fn plugin_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }
}

#[derive(Debug, Default)]
struct TreeStats {
    files: usize,
    dirs: usize,
    bytes: u64,
}

/// Walk a source tree without following links, enforcing security and size
/// limits. `manifest.json` must be a regular file at the root.
fn inspect_tree(root: &Path) -> PluginResult<TreeStats> {
    let canonical_root = fs::canonicalize(root).map_err(|error| {
        PluginError::Io(format!("resolve plugin tree {}: {error}", root.display()))
    })?;
    let manifest = root.join("manifest.json");
    let manifest_meta = fs::symlink_metadata(&manifest).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            PluginError::InvalidSource(format!("{} is required", manifest.display()))
        } else {
            PluginError::Io(format!("inspect {}: {error}", manifest.display()))
        }
    })?;
    if !manifest_meta.is_file() || is_link_like(&manifest_meta) {
        return Err(PluginError::InvalidSource(format!(
            "{} must be a regular file",
            manifest.display()
        )));
    }

    let mut stats = TreeStats::default();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_PLUGIN_DEPTH {
            return Err(PluginError::LimitExceeded(format!(
                "{} exceeds maximum directory depth {MAX_PLUGIN_DEPTH}",
                root.display()
            )));
        }
        let entries = fs::read_dir(&dir).map_err(|error| {
            PluginError::Io(format!("read directory {}: {error}", dir.display()))
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                PluginError::Io(format!("read directory {}: {error}", dir.display()))
            })?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)
                .map_err(|error| PluginError::Io(format!("inspect {}: {error}", path.display())))?;
            if is_link_like(&meta) {
                return Err(PluginError::UnsafePath(format!(
                    "{} is a symlink or reparse point",
                    path.display()
                )));
            }
            let canonical = fs::canonicalize(&path)
                .map_err(|error| PluginError::Io(format!("resolve {}: {error}", path.display())))?;
            if !canonical.starts_with(&canonical_root) {
                return Err(PluginError::UnsafePath(format!(
                    "{} escapes the plugin source directory",
                    path.display()
                )));
            }
            if meta.is_dir() {
                stats.dirs += 1;
                if stats.dirs > MAX_PLUGIN_DIRS {
                    return Err(PluginError::LimitExceeded(format!(
                        "plugin has more than {MAX_PLUGIN_DIRS} directories"
                    )));
                }
                stack.push((path, depth + 1));
            } else if meta.is_file() {
                stats.files += 1;
                if stats.files > MAX_PLUGIN_FILES {
                    return Err(PluginError::LimitExceeded(format!(
                        "plugin has more than {MAX_PLUGIN_FILES} files"
                    )));
                }
                if meta.len() > MAX_PLUGIN_FILE_BYTES {
                    return Err(PluginError::LimitExceeded(format!(
                        "{} is larger than {MAX_PLUGIN_FILE_BYTES} bytes",
                        path.display()
                    )));
                }
                stats.bytes = stats.bytes.checked_add(meta.len()).ok_or_else(|| {
                    PluginError::LimitExceeded("plugin size overflow".to_string())
                })?;
                if stats.bytes > MAX_PLUGIN_BYTES {
                    return Err(PluginError::LimitExceeded(format!(
                        "plugin tree is larger than {MAX_PLUGIN_BYTES} bytes"
                    )));
                }
            } else {
                return Err(PluginError::UnsafePath(format!(
                    "{} is not a regular file or directory",
                    path.display()
                )));
            }
        }
    }
    Ok(stats)
}

fn copy_tree(source: &Path, destination: &Path, source_root: &Path) -> PluginResult<()> {
    fs::create_dir_all(destination).map_err(|error| {
        PluginError::Io(format!(
            "create directory {}: {error}",
            destination.display()
        ))
    })?;
    let mut entries = fs::read_dir(source)
        .map_err(|error| PluginError::Io(format!("read {}: {error}", source.display())))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| PluginError::Io(format!("read {}: {error}", source.display())))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let from = entry.path();
        let to = destination.join(entry.file_name());
        // Re-check at copy time: the tree was inspected before staging, but a
        // concurrent change must not turn a regular entry into a link.
        let meta = fs::symlink_metadata(&from)
            .map_err(|error| PluginError::Io(format!("inspect {}: {error}", from.display())))?;
        if is_link_like(&meta) {
            return Err(PluginError::UnsafePath(format!(
                "{} is a symlink or reparse point",
                from.display()
            )));
        }
        let canonical = fs::canonicalize(&from)
            .map_err(|error| PluginError::Io(format!("resolve {}: {error}", from.display())))?;
        if !canonical.starts_with(source_root) {
            return Err(PluginError::UnsafePath(format!(
                "{} escapes the plugin source directory",
                from.display()
            )));
        }
        if meta.is_dir() {
            copy_tree(&from, &to, source_root)?;
        } else if meta.is_file() {
            fs::copy(&from, &to).map_err(|error| {
                PluginError::Io(format!(
                    "copy {} -> {}: {error}",
                    from.display(),
                    to.display()
                ))
            })?;
        } else {
            return Err(PluginError::UnsafePath(format!(
                "refusing to copy non-regular entry {}",
                from.display()
            )));
        }
    }
    Ok(())
}

fn save_state(root: &Path, state: &RegistryState) -> PluginResult<()> {
    let bytes = serde_json::to_vec_pretty(state)?;
    atomic_write(&root.join(STATE_FILE), &bytes)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> PluginResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| PluginError::Io(format!("{} has no parent directory", path.display())))?;
    let temporary = parent.join(format!(".state-{}.tmp", Uuid::new_v4().simple()));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(PluginError::Io(format!(
            "write {}: {error}",
            temporary.display()
        )));
    }

    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(error)
            if cfg!(windows)
                && matches!(
                    error.kind(),
                    std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::PermissionDenied
                ) =>
        {
            // Windows cannot rename over an existing file. Remove and retry;
            // the replace window is one syscall wide and state is small.
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(remove_error) if remove_error.kind() == std::io::ErrorKind::NotFound => {}
                Err(remove_error) => {
                    let _ = fs::remove_file(&temporary);
                    return Err(PluginError::Io(format!(
                        "replace {}: {remove_error}",
                        path.display()
                    )));
                }
            }
            match fs::rename(&temporary, path) {
                Ok(()) => Ok(()),
                Err(error) => {
                    let _ = fs::remove_file(&temporary);
                    Err(PluginError::Io(format!(
                        "publish {}: {error}",
                        path.display()
                    )))
                }
            }
        }
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(PluginError::Io(format!(
                "publish {}: {error}",
                path.display()
            )))
        }
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Windows reparse points (including junctions) are not always reported as
/// symlinks by `FileType::is_symlink`, so inspect attributes as well.
pub(crate) fn is_link_like(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// Turn a canonical Windows path (`\\?\C:\...`, `\\?\UNC\...`) into the
/// ordinary form operators expect to see in an API response.
pub(crate) fn display_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.as_os_str().to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

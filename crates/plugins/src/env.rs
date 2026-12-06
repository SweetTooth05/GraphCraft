//! Environment allow-list for plugin processes.
//!
//! Plugins do **not** inherit the platform's environment. The host starts every
//! plugin with `Command::env_clear()` and then adds:
//!
//! 1. a small, documented allow-list of operating-system variables needed to
//!    start an interpreter and load TLS roots (`PATH`, `SystemRoot`, `TEMP`,
//!    `PYTHONPATH`, ...);
//! 2. the `GRAPHCRAFT_*` context variables;
//! 3. only the secrets declared by the manifest.
//!
//! In particular, tokens belonging to the platform or other plugins are never
//! visible just because they happen to be in the server's environment.

/// Variables allowed to pass through from the platform process to the plugin.
/// Names are compared case-insensitively because Windows environment names are.
pub const PRESERVED_ENV_NAMES: &[&str] = &[
    // Process and loader basics (Windows needs these to find and start python).
    "PATH",
    "PATHEXT",
    "SystemRoot",
    "WINDIR",
    "COMSPEC",
    "SystemDrive",
    "HOMEDRIVE",
    "HOMEPATH",
    "TEMP",
    "TMP",
    "TMPDIR",
    "USERPROFILE",
    "HOME",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "CommonProgramFiles",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
    // Python.
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONUTF8",
    "PYTHONIOENCODING",
    "PYTHONNOUSERSITE",
    // Node.
    "NODE_PATH",
    "NODE_EXTRA_CA_CERTS",
    // Locale / time.
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    // TLS trust stores used by stdlib HTTP clients.
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
];

pub fn is_preserved_env_name(name: &str) -> bool {
    PRESERVED_ENV_NAMES
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

/// Names the host owns. A manifest must not smuggle a secret into one of these.
pub fn is_reserved_env_name(name: &str) -> bool {
    name.to_ascii_uppercase().starts_with("GRAPHCRAFT_") || is_preserved_env_name(name)
}

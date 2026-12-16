//! Where module source text comes from.
//!
//! A [`ModuleSource`] turns an import path into a canonical module key and
//! reads the text behind a key. [`FsSource`] reads files from disk and the
//! embedded standard library; [`MemorySource`] keeps files in memory for tests
//! and embedders.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Prefix of the keys of embedded standard-library modules.
pub(super) const STD_PREFIX: &str = "std:";

/// Key of the embedded prelude. Every module outside the standard library
/// imports it implicitly (by this key) unless one of its own imports
/// resolves to this key.
pub const PRELUDE_KEY: &str = "std:prelude.par";

/// Source text of the embedded prelude.
pub const PRELUDE_SOURCE: &str = include_str!("../../std/prelude.par");

/// Source text of the embedded finite-map module, imported as `"map.par"`.
pub const MAP_SOURCE: &str = include_str!("../../std/map.par");

/// The embedded standard library as `(path, source)` pairs.
pub const STD_MODULES: &[(&str, &str)] =
    &[("prelude.par", PRELUDE_SOURCE), ("map.par", MAP_SOURCE)];

/// Resolves import paths to module keys and reads module text.
pub trait ModuleSource {
    /// Resolve `path` (as written in an import) for the importer with key
    /// `importer` (`None` is the root or REPL context, resolved against the
    /// base directory) to a canonical module key, trying the importer's
    /// directory, then the search path, then the standard library.
    fn resolve(&self, importer: Option<&str>, path: &str) -> Option<String>;

    /// Read the source text of a resolved module.
    ///
    /// # Errors
    ///
    /// Returns the error text when the module cannot be read.
    fn read(&self, key: &str) -> Result<String, String>;
}

/// In-memory module files keyed by normalised `/`-separated paths such as
/// `lib/a.par`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemorySource {
    /// Module text by key.
    files: BTreeMap<String, String>,
    /// Directories tried after the importer's directory.
    search_path: Vec<String>,
}

impl MemorySource {
    /// An empty source.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the file at `path` (normalised lexically) with text `text`.
    #[must_use]
    pub fn with_file(mut self, path: &str, text: &str) -> Self {
        if let Some(key) = normalise(path) {
            self.files.insert(key, text.to_string());
        }
        self
    }

    /// Replace the search path with `dirs`, tried in order.
    #[must_use]
    pub fn with_search_path<I, D>(mut self, dirs: I) -> Self
    where
        I: IntoIterator<Item = D>,
        D: Into<String>,
    {
        self.search_path = dirs.into_iter().map(Into::into).collect();
        self
    }
}

impl ModuleSource for MemorySource {
    fn resolve(&self, importer: Option<&str>, path: &str) -> Option<String> {
        let dir = importer.map_or("", parent_dir);
        std::iter::once(dir)
            .chain(self.search_path.iter().map(String::as_str))
            .filter_map(|base| normalise(&join(base, path)))
            .find(|key| self.files.contains_key(key))
    }

    fn read(&self, key: &str) -> Result<String, String> {
        self.files
            .get(key)
            .cloned()
            .ok_or_else(|| format!("no in-memory module {key}"))
    }
}

/// Module files on disk plus an embedded standard library. File keys are
/// canonical paths; standard-library keys are `std:<path>`.
#[derive(Debug, Clone)]
pub struct FsSource {
    /// Directory the root (importer `None`) resolves against.
    base_dir: PathBuf,
    /// Directories tried after the importer's directory.
    search_path: Vec<PathBuf>,
    /// The embedded standard library.
    std: &'static [(&'static str, &'static str)],
}

impl FsSource {
    /// A source rooted at `base_dir` with the given search path and the
    /// default [`STD_MODULES`].
    pub fn new(base_dir: impl Into<PathBuf>, search_path: Vec<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
            search_path,
            std: STD_MODULES,
        }
    }

    /// A source rooted at `base_dir` whose search path comes from the
    /// `PARLANG_PATH` environment variable.
    pub fn from_env(base_dir: impl Into<PathBuf>) -> Self {
        let search_path = search_path_from(std::env::var_os("PARLANG_PATH").as_deref());
        Self::new(base_dir, search_path)
    }

    /// Replace the embedded standard library with `std`.
    #[must_use]
    pub fn with_std(mut self, std: &'static [(&'static str, &'static str)]) -> Self {
        self.std = std;
        self
    }

    /// The `std:` key of the standard module at `path`, if it exists.
    fn std_key(&self, path: &str) -> Option<String> {
        let name = normalise(path)?;
        self.std
            .iter()
            .any(|(entry, _)| *entry == name)
            .then(|| format!("{STD_PREFIX}{name}"))
    }

    /// The canonical key of `candidate` when it is an existing file whose
    /// canonical path is valid UTF-8.
    fn file_key(candidate: &Path) -> Option<String> {
        if candidate.is_file() {
            fs::canonicalize(candidate)
                .ok()
                .and_then(|path| path.to_str().map(str::to_string))
        } else {
            None
        }
    }
}

impl ModuleSource for FsSource {
    fn resolve(&self, importer: Option<&str>, path: &str) -> Option<String> {
        if let Some(std_path) = importer.and_then(|key| key.strip_prefix(STD_PREFIX)) {
            return self.std_key(&join(parent_dir(std_path), path));
        }
        let dir = importer
            .and_then(|key| Path::new(key).parent())
            .unwrap_or(self.base_dir.as_path());
        std::iter::once(dir)
            .chain(self.search_path.iter().map(PathBuf::as_path))
            .find_map(|base| Self::file_key(&base.join(path)))
            .or_else(|| self.std_key(path))
    }

    fn read(&self, key: &str) -> Result<String, String> {
        if let Some(name) = key.strip_prefix(STD_PREFIX) {
            return self
                .std
                .iter()
                .find(|(entry, _)| *entry == name)
                .map(|(_, text)| (*text).to_string())
                .ok_or_else(|| format!("unknown standard module {name}"));
        }
        read_source_file(Path::new(key))
    }
}

/// Largest program or module file, in bytes, that [`read_source_file`]
/// accepts (8 MiB).
pub const MAX_MODULE_BYTES: u64 = 8 * 1024 * 1024;

/// Read the program or module file at `path` as UTF-8 text.
///
/// The file must be a regular file of at most [`MAX_MODULE_BYTES`] bytes.
/// The path is checked before it is opened (so a FIFO is never opened), the
/// opened handle is checked again, and the read itself stops one byte past
/// the limit, so a file that grows after the checks is still rejected.
///
/// # Errors
///
/// Returns the error text when the file cannot be opened or read, is not a
/// regular file, is larger than [`MAX_MODULE_BYTES`] or is not valid UTF-8.
pub fn read_source_file(path: &Path) -> Result<String, String> {
    let not_regular = || "not a regular file".to_string();
    let too_large = || format!("file exceeds the size limit of {MAX_MODULE_BYTES} bytes");
    if !fs::metadata(path).map_err(|err| err.to_string())?.is_file() {
        return Err(not_regular());
    }
    let file = fs::File::open(path).map_err(|err| err.to_string())?;
    let metadata = file.metadata().map_err(|err| err.to_string())?;
    if !metadata.is_file() {
        return Err(not_regular());
    }
    if metadata.len() > MAX_MODULE_BYTES {
        return Err(too_large());
    }
    let mut text = String::new();
    let read = file
        .take(MAX_MODULE_BYTES.saturating_add(1))
        .read_to_string(&mut text)
        .map_err(|err| err.to_string())?;
    if u64::try_from(read).unwrap_or(u64::MAX) > MAX_MODULE_BYTES {
        return Err(too_large());
    }
    Ok(text)
}

/// Split a `PARLANG_PATH`-style value into directories, skipping empty
/// entries.
pub fn search_path_from(value: Option<&OsStr>) -> Vec<PathBuf> {
    let Some(paths) = value else {
        return Vec::new();
    };
    std::env::split_paths(paths)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect()
}

/// The directory part of a `/`-separated key (`""` at the top level).
fn parent_dir(key: &str) -> &str {
    key.rfind('/').map_or("", |end| &key[..end])
}

/// Join a `/`-separated directory and a relative path.
fn join(dir: &str, path: &str) -> String {
    if dir.is_empty() || path.starts_with('/') {
        path.to_string()
    } else {
        format!("{dir}/{path}")
    }
}

/// Normalise `.` and `..` segments lexically; `None` when the path escapes
/// its top level or is empty.
fn normalise(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_STD: &[(&str, &str)] = &[
        ("list.par", "let len = 0;"),
        ("data/util.par", "let u = 1;"),
    ];

    #[test]
    fn memory_source_resolves_relative_to_the_importer() {
        let source = MemorySource::new()
            .with_file("lib/a.par", "1")
            .with_file("lib/sub/b.par", "2")
            .with_file("top.par", "3");
        assert_eq!(
            source.resolve(None, "lib/a.par").as_deref(),
            Some("lib/a.par")
        );
        assert_eq!(
            source.resolve(Some("lib/a.par"), "sub/b.par").as_deref(),
            Some("lib/sub/b.par")
        );
        assert_eq!(
            source.resolve(Some("lib/sub/b.par"), "../a.par").as_deref(),
            Some("lib/a.par")
        );
        assert_eq!(
            source
                .resolve(Some("lib/sub/b.par"), "../../top.par")
                .as_deref(),
            Some("top.par")
        );
        assert_eq!(
            source
                .resolve(Some("lib/a.par"), "./sub/../a.par")
                .as_deref(),
            Some("lib/a.par")
        );
        assert_eq!(source.read("top.par"), Ok("3".to_string()));
    }

    #[test]
    fn memory_source_prefers_the_importer_directory_over_the_search_path() {
        let source = MemorySource::new()
            .with_file("app/util.par", "local")
            .with_file("vendor/util.par", "vendored")
            .with_file("vendor/extra.par", "x")
            .with_search_path(["vendor"]);
        assert_eq!(
            source.resolve(Some("app/main.par"), "util.par").as_deref(),
            Some("app/util.par")
        );
        assert_eq!(
            source.resolve(Some("app/main.par"), "extra.par").as_deref(),
            Some("vendor/extra.par")
        );
    }

    #[test]
    fn memory_source_misses_return_none() {
        let source = MemorySource::new().with_file("a.par", "1");
        assert_eq!(source.resolve(None, "b.par"), None);
        assert_eq!(source.resolve(Some("a.par"), "../../a.par"), None);
        assert!(source.read("b.par").is_err());
    }

    #[test]
    fn search_path_from_skips_empty_entries() {
        let joined = std::env::join_paths(["a", "b", "", "c"]).unwrap();
        assert_eq!(
            search_path_from(Some(joined.as_os_str())),
            vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")]
        );
        assert!(search_path_from(None).is_empty());
    }

    #[test]
    fn fs_source_rejects_oversized_modules_and_directories() {
        let root =
            std::env::temp_dir().join(format!("parlang-modules-{}-limits", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let big = root.join("big.par");
        fs::File::create(&big)
            .unwrap()
            .set_len(MAX_MODULE_BYTES + 1)
            .unwrap();
        fs::write(root.join("small.par"), "1").unwrap();
        let source = FsSource::new(root.clone(), Vec::new());
        let too_large = Err(format!(
            "file exceeds the size limit of {MAX_MODULE_BYTES} bytes"
        ));

        let big_key = source.resolve(None, "big.par").unwrap();
        assert_eq!(source.read(&big_key), too_large);
        assert_eq!(read_source_file(&big), too_large);
        let small_key = source.resolve(None, "small.par").unwrap();
        assert_eq!(source.read(&small_key), Ok("1".to_string()));
        assert_eq!(
            source.read(root.to_str().unwrap()),
            Err("not a regular file".to_string())
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn fs_source_resolves_files_search_path_and_std() {
        let root = std::env::temp_dir().join(format!("parlang-modules-{}-fs", std::process::id()));
        let lib = root.join("lib");
        let extra = root.join("extra");
        fs::create_dir_all(&lib).unwrap();
        fs::create_dir_all(&extra).unwrap();
        fs::write(root.join("main.par"), "1").unwrap();
        fs::write(lib.join("a.par"), "2").unwrap();
        fs::write(extra.join("b.par"), "3").unwrap();
        let source = FsSource::new(root.clone(), vec![extra]).with_std(TEST_STD);

        let main_key = source.resolve(None, "main.par").unwrap();
        assert_eq!(source.read(&main_key), Ok("1".to_string()));
        let lib_key = source.resolve(Some(&main_key), "lib/a.par").unwrap();
        assert_eq!(source.read(&lib_key), Ok("2".to_string()));
        let extra_key = source.resolve(Some(&lib_key), "b.par").unwrap();
        assert_eq!(source.read(&extra_key), Ok("3".to_string()));
        let list_key = source.resolve(Some(&lib_key), "list.par").unwrap();
        assert_eq!(list_key, "std:list.par");
        assert_eq!(source.read(&list_key), Ok("let len = 0;".to_string()));
        assert_eq!(source.resolve(None, "missing.par"), None);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_prelude_is_embedded_under_its_key() {
        assert_eq!(PRELUDE_KEY, format!("{STD_PREFIX}prelude.par"));
        let source = FsSource::new(std::env::temp_dir(), Vec::new());
        assert_eq!(source.read(PRELUDE_KEY), Ok(PRELUDE_SOURCE.to_string()));
        assert_eq!(
            source
                .resolve(Some("std:other.par"), "prelude.par")
                .as_deref(),
            Some(PRELUDE_KEY)
        );
    }

    #[test]
    fn the_map_module_is_embedded_under_its_key() {
        let source = FsSource::new(std::env::temp_dir(), Vec::new());
        let key = source.resolve(Some("std:other.par"), "map.par");
        assert_eq!(key.as_deref(), Some("std:map.par"));
        assert_eq!(source.read("std:map.par"), Ok(MAP_SOURCE.to_string()));
    }

    #[test]
    fn fs_source_resolves_std_imports_relative_to_the_std_module() {
        let source = FsSource::new(std::env::temp_dir(), Vec::new()).with_std(TEST_STD);
        assert_eq!(
            source
                .resolve(Some("std:data/list.par"), "util.par")
                .as_deref(),
            Some("std:data/util.par")
        );
    }
}

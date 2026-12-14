use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct Import {
    pub marked: HashSet<PathBuf>,
    pub ignored: Vec<String>,
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> Option<&Path> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    Some(Path::new(OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> Option<&Path> {
    std::str::from_utf8(bytes).ok().map(Path::new)
}

fn match_paths(contents: &[u8], loaded: &[PathBuf]) -> Import {
    let exact: HashMap<_, _> = loaded
        .iter()
        .map(|path| (path.as_os_str().as_encoded_bytes(), path.as_path()))
        .collect();
    let mut canonical: Option<HashMap<_, _>> = None;
    let mut marked = HashSet::new();
    let mut ignored = Vec::new();
    for (index, raw) in contents.split(|&byte| byte == b'\n').enumerate() {
        if let Some(&path) = exact.get(raw) {
            marked.insert(path.to_path_buf());
            continue;
        }
        let without_bom = if index == 0 {
            raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw)
        } else {
            raw
        };
        let line = without_bom.strip_suffix(b"\r").unwrap_or(without_bom);
        if line.is_empty() {
            continue;
        }
        let found = exact.get(line).copied().or_else(|| {
            let path = dunce::canonicalize(path_from_bytes(line)?).ok()?;
            canonical
                .get_or_insert_with(|| {
                    loaded
                        .iter()
                        .rev()
                        .filter_map(|path| Some((dunce::canonicalize(path).ok()?, path.as_path())))
                        .collect()
                })
                .get(&path)
                .copied()
        });
        if let Some(path) = found {
            marked.insert(path.to_path_buf());
        } else {
            ignored.push(String::from_utf8_lossy(line).into_owned());
        }
    }
    Import { marked, ignored }
}

pub fn read(path: &Path, loaded: &[PathBuf]) -> Result<Import> {
    let contents = std::fs::read(path)
        .with_context(|| format!("failed to read marks from {}", path.display()))?;
    Ok(match_paths(&contents, loaded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_import_matches_only_loaded_paths() {
        let loaded = ["README.md", "Cargo.toml", "strict whitespace.jpg"].map(PathBuf::from);
        let absolute = dunce::canonicalize("README.md").unwrap();
        let contents = format!(
            "\u{feff}{}\r\nCargo.toml\nREADME.md\n\nstrict whitespace.jpg\nsrc/main.rs\n missing.jpg \n",
            absolute.display()
        );
        let import = match_paths(contents.as_bytes(), &loaded);
        assert_eq!(import.marked, loaded.into_iter().collect());
        assert_eq!(import.ignored, ["src/main.rs", " missing.jpg "]);
    }

    #[cfg(unix)]
    #[test]
    fn test_import_non_utf8_paths() {
        let name = b"image\xff.jpg\r";
        let loaded = [path_from_bytes(name).unwrap().to_path_buf()];
        let import = match_paths(name, &loaded);
        assert_eq!(import.marked, loaded.into_iter().collect());
        assert!(import.ignored.is_empty());
    }
}

use anyhow::{ensure, Result};
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const IMAGE_EXTS: [&str; 4] = ["jpg", "jpeg", "png", "arw"];

pub struct FileList {
    list: Vec<PathBuf>,
    cur: usize,
    marked: HashSet<PathBuf>,
    mark_unlisted: bool,
    pub is_listing: bool,
    pending_go_to: Option<usize>,
    pending_steps: Vec<isize>,
    pending_removed: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    Moved,
    Unchanged,
    Deferred,
}

fn has_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| IMAGE_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

fn list_dir(dir: &Path, max_depth: usize) -> Vec<PathBuf> {
    if max_depth == 0 {
        return Vec::new();
    }

    let mut pending = vec![(dir.to_path_buf(), max_depth)];
    let mut paths = Vec::new();
    while let Some((dir, depth_left)) = pending.pop() {
        let readable = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &dir
        };
        let entries = match std::fs::read_dir(readable) {
            Ok(entries) => entries,
            Err(err) => {
                eprintln!("failed to list {}: {err}", dir.display());
                continue;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(ty) = entry.file_type() else {
                continue;
            };
            // Keep paths relative to the argument even when read_dir needed ".".
            let path = dir.join(entry.file_name());
            if ty.is_dir() {
                if depth_left > 1 {
                    pending.push((path, depth_left - 1));
                }
            } else if has_image_ext(&path) && (ty.is_file() || ty.is_symlink() && path.is_file()) {
                paths.push(path);
            }
        }
    }
    paths.sort_unstable();
    paths
}

pub fn expand_args(args: &[PathBuf], max_depth: Option<usize>) -> Vec<PathBuf> {
    let max_depth = max_depth.unwrap_or(usize::MAX);
    if let [file] = args {
        if file.is_dir() {
            return list_dir(file, max_depth);
        }
        if max_depth == 0 {
            return vec![file.clone()];
        }
        let mut paths = list_dir(file.parent().unwrap_or(Path::new("")), 1);
        if !paths.contains(file) {
            paths.push(file.clone());
            paths.sort_unstable();
        }
        return paths;
    }
    args.iter()
        .flat_map(|arg| {
            if arg.is_dir() {
                list_dir(arg, max_depth)
            } else {
                vec![arg.clone()]
            }
        })
        .collect()
}

#[cfg(windows)]
fn try_trash(path: &Path) -> Result<bool> {
    use windows_sys::Win32::UI::Shell::{
        COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_FORCE_NUKE,
    };

    match trash::delete(path) {
        Ok(()) => Ok(true),
        Err(trash::Error::Os {
            code: COPYENGINE_E_RECYCLE_BIN_NOT_FOUND | COPYENGINE_E_RECYCLE_FORCE_NUKE,
            ..
        }) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

#[cfg(target_os = "linux")]
fn try_trash(path: &Path) -> Result<bool> {
    let has_home = ["XDG_DATA_HOME", "HOME"]
        .iter()
        .any(|var| std::env::var_os(var).is_some_and(|value| !value.is_empty()));
    if !has_home {
        return Ok(false);
    }
    trash::delete(path)?;
    Ok(true)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn try_trash(_: &Path) -> Result<bool> {
    Ok(false)
}

fn delete_file(path: &Path) -> Result<()> {
    let ty = path.symlink_metadata()?.file_type();
    ensure!(ty.is_file() || ty.is_symlink(), "not a file");
    if !try_trash(path)? {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

pub fn delete(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Option<anyhow::Error>) {
    let mut gone = Vec::new();
    let mut first_err = None;
    let mut nr_failed = 0;
    for path in paths {
        match delete_file(&path) {
            Ok(()) => gone.push(path),
            Err(_)
                if path
                    .symlink_metadata()
                    .is_err_and(|err| err.kind() == ErrorKind::NotFound) =>
            {
                gone.push(path);
            }
            Err(err) => {
                let err = err.context(format!("failed to delete {}", path.display()));
                eprintln!("{err:#}");
                first_err.get_or_insert(err);
                nr_failed += 1;
            }
        }
    }
    let err = first_err.map(|err| {
        if nr_failed > 1 {
            err.context(format!("{nr_failed} deletions failed"))
        } else {
            err
        }
    });
    (gone, err)
}

impl FileList {
    pub fn new(args: &[PathBuf]) -> Self {
        let list = args
            .first()
            .filter(|arg| has_image_ext(arg) && !arg.is_dir())
            .map(|arg| vec![arg.clone()])
            .unwrap_or_default();
        Self {
            list,
            cur: 0,
            marked: HashSet::new(),
            mark_unlisted: false,
            is_listing: true,
            pending_go_to: None,
            pending_steps: Vec::new(),
            pending_removed: Vec::new(),
        }
    }

    pub fn set_list(&mut self, list: Vec<PathBuf>) {
        let removed = std::mem::take(&mut self.pending_removed);
        let current = self.list.get(self.cur).or(removed.first());
        let cur = current.and_then(|cur| list.iter().position(|p| p == cur));
        if std::mem::take(&mut self.mark_unlisted) {
            self.marked
                .extend(list.iter().filter(|&path| Some(path) != current).cloned());
        }
        self.cur = cur.unwrap_or(0);
        self.list = list;
        self.is_listing = false;
        if !removed.is_empty() {
            self.remove(&removed);
        }
        if let Some(idx) = self.pending_go_to.take() {
            self.go_to(idx);
        }
        for step in std::mem::take(&mut self.pending_steps) {
            self.step(step);
        }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn index(&self) -> usize {
        self.cur
    }

    pub fn get(&self, idx: usize) -> Option<&PathBuf> {
        self.list.get(idx)
    }

    pub fn position(&self, hint: usize, path: &Path) -> Option<usize> {
        if self.current().is_some_and(|p| p == path) {
            return Some(self.cur);
        }
        if self.get(hint).is_some_and(|p| p == path) {
            return Some(hint);
        }
        self.list.iter().position(|p| p == path)
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.list.get(self.cur)
    }

    pub fn go_to(&mut self, idx: usize) -> Navigation {
        if self.is_listing {
            self.pending_go_to = Some(idx);
            self.pending_steps.clear();
            return Navigation::Deferred;
        }
        let idx = idx.min(self.list.len().saturating_sub(1));
        if idx == self.cur {
            return Navigation::Unchanged;
        }
        self.cur = idx;
        Navigation::Moved
    }

    pub fn step(&mut self, delta: isize) -> Navigation {
        if self.is_listing {
            self.pending_steps.push(delta);
            return Navigation::Deferred;
        }
        self.go_to(self.cur.saturating_add_signed(delta))
    }

    pub fn is_marked(&self, idx: usize) -> bool {
        self.get(idx).is_some_and(|path| self.marked.contains(path))
    }

    pub fn has_marks(&self) -> bool {
        !self.marked.is_empty()
    }

    pub fn mark(&mut self) {
        if let Some(path) = self.current().cloned() {
            self.marked.insert(path);
        }
    }

    pub fn unmark(&mut self) {
        if let Some(path) = self.list.get(self.cur) {
            self.marked.remove(path);
        }
    }

    pub fn clear_marks(&mut self) {
        self.marked.clear();
        self.mark_unlisted = false;
    }

    pub fn invert_marks(&mut self) {
        self.marked = self
            .list
            .iter()
            .filter(|path| !self.marked.contains(*path))
            .cloned()
            .collect();
        if self.is_listing {
            self.mark_unlisted = !self.mark_unlisted;
        }
    }

    pub fn marked(&self) -> Vec<PathBuf> {
        self.list
            .iter()
            .filter(|path| self.marked.contains(*path))
            .cloned()
            .collect()
    }

    pub fn step_marked(&mut self, n: isize) -> Navigation {
        let marked = (0..self.list.len()).filter(|idx| self.is_marked(*idx));
        let nr_skipped = n.unsigned_abs().saturating_sub(1);
        let target = match n {
            0 => None,
            1.. => marked.filter(|idx| *idx > self.cur).nth(nr_skipped),
            _ => marked.filter(|idx| *idx < self.cur).rev().nth(nr_skipped),
        };
        match target {
            Some(idx) => self.go_to(idx),
            None => Navigation::Unchanged,
        }
    }

    pub fn remove(&mut self, paths: &[PathBuf]) {
        if self.is_listing {
            self.pending_removed.extend_from_slice(paths);
        }
        let nr_kept_before = self.list[..self.cur.min(self.list.len())]
            .iter()
            .filter(|path| !paths.contains(path))
            .count();
        self.list.retain(|path| !paths.contains(path));
        self.marked.retain(|path| !paths.contains(path));
        self.cur = nr_kept_before.min(self.list.len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str], cur: usize) -> FileList {
        let mut files = FileList::new(&[]);
        files.set_list(names.iter().map(PathBuf::from).collect());
        files.go_to(cur);
        files
    }

    fn mark(files: &mut FileList, idxs: &[usize]) {
        let cur = files.index();
        for idx in idxs {
            files.go_to(*idx);
            files.mark();
        }
        files.go_to(cur);
    }

    #[test]
    fn test_expand_args() {
        let dir = std::env::temp_dir().join(format!("fela-test-{}", std::process::id()));
        let album = dir.join("album.jpg");
        std::fs::create_dir_all(album.join("more")).unwrap();
        for name in [
            "b.jpg",
            "a.png",
            "c.ARW",
            "notes.txt",
            "album.jpg/clip.mp4",
            "album.jpg/d.ARW",
            "album.jpg/more/e.jpeg",
        ] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, album.join("loop")).unwrap();

        let images = [dir.join("a.png"), dir.join("b.jpg"), dir.join("c.ARW")];
        let tree = std::slice::from_ref(&dir);

        assert_eq!(expand_args(&[dir.join("b.jpg")], None), images);
        assert_eq!(
            expand_args(&[dir.join("b.jpg")], Some(0)),
            [dir.join("b.jpg")]
        );
        assert!(expand_args(tree, Some(0)).is_empty());
        assert_eq!(expand_args(tree, Some(1)), images);
        assert_eq!(
            expand_args(tree, Some(2)),
            [
                dir.join("a.png"),
                album.join("d.ARW"),
                dir.join("b.jpg"),
                dir.join("c.ARW")
            ]
        );
        assert_eq!(
            expand_args(tree, None),
            [
                dir.join("a.png"),
                album.join("d.ARW"),
                album.join("more/e.jpeg"),
                dir.join("b.jpg"),
                dir.join("c.ARW"),
            ]
        );
        assert_eq!(
            expand_args(std::slice::from_ref(&album), None),
            [album.join("d.ARW"), album.join("more/e.jpeg")]
        );
        let several = [dir.join("c.ARW"), dir.join("a.png")];
        assert_eq!(expand_args(&several, None), several);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_mark_and_unmark_are_idempotent() {
        let mut files = files(&["a"], 0);
        files.mark();
        files.mark();
        assert!(files.is_marked(0));
        files.unmark();
        files.unmark();
        assert!(!files.is_marked(0));
    }

    #[test]
    fn test_step_marked() {
        let mut files = files(&["a", "b", "c", "d", "e"], 2);
        mark(&mut files, &[0, 1, 3, 4]);
        assert_eq!(files.step_marked(2), Navigation::Moved);
        assert_eq!(files.index(), 4);
        assert_eq!(files.step_marked(1), Navigation::Unchanged);
        assert_eq!(files.step_marked(-3), Navigation::Moved);
        assert_eq!(files.index(), 0);
        assert_eq!(files.step_marked(0), Navigation::Unchanged);
    }

    #[test]
    fn test_marked_is_in_list_order() {
        let mut files = files(&["a", "b", "c"], 0);
        mark(&mut files, &[2, 0]);
        assert_eq!(files.marked(), [PathBuf::from("a"), PathBuf::from("c")]);
    }

    #[test]
    fn test_invert_marks() {
        let mut files = files(&["a", "b", "a", "c"], 0);
        files.mark();
        files.invert_marks();
        assert_eq!(files.marked(), ["b", "c"].map(PathBuf::from));
        files.invert_marks();
        assert_eq!(files.marked(), ["a", "a"].map(PathBuf::from));
    }

    #[test]
    fn test_invert_marks_while_listing() {
        let current = [PathBuf::from("b.jpg")];
        let list = ["a.jpg", "b.jpg", "c.jpg"].map(PathBuf::from).to_vec();
        let mut files = FileList::new(&current);
        files.mark();
        files.invert_marks();
        files.set_list(list.clone());
        assert_eq!(files.marked(), ["a.jpg", "c.jpg"].map(PathBuf::from));

        let mut files = FileList::new(&current);
        files.invert_marks();
        files.clear_marks();
        files.set_list(list);
        assert!(!files.has_marks());
    }

    #[test]
    fn test_remove_keeps_current() {
        let mut files = files(&["a", "b", "c", "d"], 2);
        files.remove(&[PathBuf::from("a"), PathBuf::from("d")]);
        assert_eq!(files.current(), Some(&PathBuf::from("c")));
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn test_remove_current_moves_to_next() {
        let mut files = files(&["a", "b", "c", "d"], 1);
        mark(&mut files, &[1]);
        files.remove(&[PathBuf::from("b")]);
        assert_eq!(files.current(), Some(&PathBuf::from("c")));
        assert!(files.marked().is_empty());

        files.go_to(2);
        files.remove(&[PathBuf::from("d")]);
        assert_eq!(files.current(), Some(&PathBuf::from("c")));
    }

    #[test]
    fn test_remove_while_listing() {
        let first = PathBuf::from("b.jpg");
        let mut files = FileList::new(std::slice::from_ref(&first));
        files.remove(std::slice::from_ref(&first));
        assert!(files.current().is_none());

        files.set_list(["a.jpg", "b.jpg", "c.jpg"].map(PathBuf::from).to_vec());
        assert_eq!(files.current(), Some(&PathBuf::from("c.jpg")));
        assert_eq!(files.position(1, &first), None);
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn test_delete_continues_after_failure() {
        let dir = std::env::temp_dir().join(format!("fela-delete-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let missing = dir.join("missing.jpg");
        let (gone, err) = delete(vec![dir.clone(), missing.clone()]);
        assert_eq!(gone, [missing]);
        assert!(err.is_some());
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn test_steps_while_listing_clamp_each_step() {
        let mut files = FileList::new(&[PathBuf::from("b.jpg")]);
        assert_eq!(files.step(-2), Navigation::Deferred);
        assert_eq!(files.step(1), Navigation::Deferred);
        assert_eq!(files.current(), Some(&PathBuf::from("b.jpg")));
        let list = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"];
        files.set_list(list.iter().map(PathBuf::from).collect());
        assert_eq!(files.current(), Some(&PathBuf::from("b.jpg")));
    }

    #[test]
    fn test_go_to_while_listing_applies_afterwards() {
        let mut files = FileList::new(&[PathBuf::from("b.jpg")]);
        assert_eq!(files.step(1), Navigation::Deferred);
        assert_eq!(files.go_to(usize::MAX), Navigation::Deferred);
        assert_eq!(files.step(1), Navigation::Deferred);
        assert_eq!(files.step(-1), Navigation::Deferred);
        let list = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"];
        files.set_list(list.iter().map(PathBuf::from).collect());
        assert_eq!(files.current(), Some(&PathBuf::from("d.jpg")));
    }

    #[test]
    fn test_set_list_keeps_current() {
        let mut files = FileList::new(&[PathBuf::from("dir/c.jpg")]);
        assert_eq!(files.index(), 0);
        let list = ["dir/a.jpg", "dir/b.png", "dir/c.jpg", "dir/d.ARW"];
        files.set_list(list.iter().map(PathBuf::from).collect());
        assert_eq!(files.index(), 2);
        assert_eq!(files.len(), 4);
    }

    #[test]
    fn test_position_prefers_current_duplicate() {
        let files = files(&["a", "b", "a"], 2);
        assert_eq!(files.position(0, Path::new("a")), Some(2));
        assert_eq!(files.position(0, Path::new("b")), Some(1));
    }
}

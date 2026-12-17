//! Small shared helpers: sessions-dir enumeration and path-component rules.

use std::fs;
use std::path::Path;

/// Recurse `dir` for `*.jsonl` files, calling `visit` for each.
///
/// Enumeration rules (P6): hidden files included, symlinked directories not
/// followed, symlinks skipped, unreadable entries skipped, missing dir → no
/// calls. Shared by the pi reader and watcher so both enumerate identically.
pub fn walk_jsonl(dir: &Path, visit: &mut impl FnMut(&Path)) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk_jsonl(&path, visit);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        visit(&path);
    }
}

/// `NSString.lastPathComponent` semantics (P8): trailing `/` ignored, `"/"`
/// stays `"/"`, empty stays empty.
pub fn last_path_component(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    trimmed.rsplit('/').next().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::last_path_component;

    #[test]
    fn last_path_component_follows_nsstring_rules() {
        assert_eq!(last_path_component("/Users/me/project"), "project");
        assert_eq!(last_path_component("/Users/me/project/"), "project");
        assert_eq!(last_path_component("/"), "/");
        assert_eq!(last_path_component("///"), "/");
        assert_eq!(last_path_component(""), "");
        assert_eq!(last_path_component("project"), "project");
    }
}

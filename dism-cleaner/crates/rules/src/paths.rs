//! Path resolution for `RootPath` values.
//!
//! `Data.xml` uses a richer syntax than plain environment variables:
//!
//! * `%0%`             — directory of this executable
//! * `%System%`        — `C:\Windows\System32`
//! * `%Documents%`     — current user's Documents folder
//! * `%ProgramFilesX86%`
//! * wildcards inside the path, e.g. `%ProgramData%\Avira\*`
//!
//! [`expand_env`] turns the tokens into a concrete string, [`resolve_roots`]
//! then turns wildcard segments into a list of existing directories.

use std::path::{Path, PathBuf};

use crate::wildcard;

/// Can an ordinary user (not an administrator) write into the folder that
/// holds `path`?
///
/// This is the difference between "the program may run this file" and "someone
/// can replace the file and the program will run their copy instead". Folders of
/// the current account, the shared profile areas and the temp folders all count
/// as writable; everything else (Program Files, Windows, a fixed folder at the
/// root of a drive) needs administrator rights.
pub fn is_user_writable(path: &Path) -> bool {
    !is_admin_only(path)
}

/// Opposite of [`is_user_writable`]: the folder can only be changed by an
/// administrator or the system.
pub fn is_admin_only(path: &Path) -> bool {
    !under_any(&fold_normalise(&path.to_string_lossy()), &user_writable_roots())
}

/// Folders that belong to the account: anything there can be replaced without
/// administrator rights.
fn user_writable_roots() -> Vec<String> {
    let mut roots = Vec::new();
    for key in ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP", "PUBLIC"] {
        if let Ok(value) = std::env::var(key) {
            if !value.trim().is_empty() {
                roots.push(value);
            }
        }
    }
    if let Ok(system_drive) = std::env::var("SystemDrive") {
        roots.push(format!("{system_drive}\\Users"));
    }
    roots
}

/// Is `path` inside one of `roots`? Whole folder names are compared, so
/// `C:\Users\Annette` is not treated as `C:\Users\Ann`.
fn under_any(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|raw| {
        let root = fold_normalise(raw);
        if root.len() < 2 {
            return false;
        }
        let with_sep = if root.ends_with('\\') {
            root.clone()
        } else {
            format!("{root}\\")
        };
        path == root || path.starts_with(&with_sep)
    })
}

/// Lower-case, backslash-normalised form for comparisons.
pub fn fold_normalise(text: &str) -> String {
    let mut lowered = text.replace('/', "\\").to_lowercase();
    for prefix in ["\\\\?\\", "\\\\.\\"] {
        if let Some(rest) = lowered.strip_prefix(prefix) {
            lowered = rest.to_string();
        }
    }
    while lowered.len() > 3 && lowered.ends_with('\\') {
        lowered.pop();
    }
    lowered
}

/// Expand Dism++-specific tokens first, then let Windows expand `%VAR%`.
pub fn expand_env(input: &str, app_dir: &Path) -> String {
    let mut s = input.trim().to_string();

    if let Some(rest) = s.strip_prefix("%0%") {
        let base = app_dir.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
        s = format!("{}{}", base, rest);
    }

    let replacements: [(&str, Option<String>); 6] = [
        ("%System%", crate::winapi::system_directory()),
        ("%Documents%", crate::winapi::documents_directory()),
        ("%ProgramFilesX86%", std::env::var("ProgramFiles(x86)").ok()),
        ("%ProgramFiles%", std::env::var("ProgramFiles").ok()),
        ("%SystemDrive%", std::env::var("SystemDrive").ok()),
        ("%USERPROFILE%", std::env::var("USERPROFILE").ok()),
    ];
    for (token, value) in replacements {
        if s.to_lowercase().contains(&token.to_lowercase()) {
            if let Some(v) = value {
                s = replace_ci(&s, token, v.trim_end_matches(['\\', '/']));
            }
        }
    }

    crate::winapi::expand_env_strings(&s)
}

/// Case-insensitive string replace (ASCII-safe, which is what env names are).
fn replace_ci(hay: &str, needle: &str, with: &str) -> String {
    let h = hay.to_lowercase();
    let n = needle.to_lowercase();
    let mut out = String::with_capacity(hay.len());
    let mut i = 0;
    while let Some(pos) = h[i..].find(&n) {
        let abs = i + pos;
        out.push_str(&hay[i..abs]);
        out.push_str(with);
        i = abs + n.len();
    }
    out.push_str(&hay[i..]);
    out
}

/// Split a path into segments, tolerating `\` and `/`.
fn segments(s: &str) -> Vec<&str> {
    s.split(['\\', '/']).filter(|p| !p.is_empty()).collect()
}

/// Resolve a (already expanded) path that may contain wildcards into the set of
/// existing directories it denotes.
pub fn resolve_roots(expanded: &str) -> Vec<PathBuf> {
    let segs = segments(expanded);
    if segs.is_empty() {
        return Vec::new();
    }

    // The first segment is a drive letter, a wildcard (meaning "every fixed
    // drive", used by rules such as `*\System Volume Information`) or a literal.
    let mut current: Vec<PathBuf> = Vec::new();
    let first = segs[0];
    if wildcard::has_wildcard(first) {
        for d in crate::winapi::fixed_drives() {
            current.push(PathBuf::from(d));
        }
        if current.is_empty() {
            return Vec::new();
        }
    } else {
        let base = if first.len() == 2 && first.ends_with(':') {
            PathBuf::from(format!("{first}\\"))
        } else {
            PathBuf::from(first)
        };
        current.push(base);
    }

    const LIMIT: usize = 4096;
    for seg in &segs[1..] {
        let mut next: Vec<PathBuf> = Vec::new();
        if wildcard::has_wildcard(seg) {
            for dir in &current {
                let Ok(rd) = std::fs::read_dir(dir) else { continue };
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !wildcard::matches(seg, &name) {
                        continue;
                    }
                    // Only real directories can be roots: a junction or symlink
                    // segment would silently move the rule to another volume.
                    if entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
                        && !crate::winapi::file_info(&entry.path())
                            .map(|i| i.is_reparse)
                            .unwrap_or(false)
                    {
                        next.push(entry.path());
                        if next.len() >= LIMIT {
                            break;
                        }
                    }
                }
                if next.len() >= LIMIT {
                    break;
                }
            }
        } else {
            for dir in &current {
                let p = dir.join(seg);
                // As above: a link here is not a folder the rule may enter.
                match crate::winapi::file_info(&p) {
                    Some(info) if info.is_dir && !info.is_reparse => next.push(p),
                    _ => {}
                }
            }
        }
        if next.is_empty() {
            return Vec::new();
        }
        current = next;
    }
    current
}

/// Substitute `%Root%` (with a trailing separator) inside an `Excluded` entry.
pub fn subst_root(pattern: &str, root: &Path) -> String {
    if !pattern.to_lowercase().contains("%root%") {
        return pattern.to_string();
    }
    let mut base = root.to_string_lossy().to_string();
    if !base.ends_with('\\') {
        base.push('\\');
    }
    replace_ci(pattern, "%Root%", &base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_split_both_separators() {
        assert_eq!(segments(r"C:\a/b\\c"), vec!["C:", "a", "b", "c"]);
        assert_eq!(segments(""), Vec::<&str>::new());
    }

    #[test]
    fn root_substitution_keeps_separator() {
        let p = subst_root(r"?GetFileVersion(%Root%360se.exe)", Path::new(r"C:\App"));
        assert_eq!(p, r"?GetFileVersion(C:\App\360se.exe)");
    }

    #[test]
    fn replace_is_case_insensitive() {
        assert_eq!(replace_ci("%system%\\a", "%System%", r"C:\Win"), r"C:\Win\a");
    }
}

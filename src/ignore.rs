//! Ignoring untracked files: the `.gitignore` line for a file, a folder or
//! every file with an extension, and adding it to the repository's root
//! `.gitignore`. UI-free.

use std::path::Path;

use anyhow::{Context, Result};

/// The line that ignores just this path, from the root of the repository:
/// `/build/out.log`, or `/build/` for a folder. Characters that mean
/// something in a pattern are escaped.
pub fn path_pattern(path: &str, folder: bool) -> String {
    let path = path.trim_end_matches('/');
    format!("/{}{}", escape(path), if folder { "/" } else { "" })
}

/// The line that ignores every file with this one's extension, anywhere:
/// `*.log`; `None` without an extension (`Makefile`, `.env`).
pub fn extension_pattern(path: &str) -> Option<String> {
    let ext = Path::new(path).extension()?.to_str()?;
    Some(format!("*.{}", escape(ext)))
}

/// A backslash before what a pattern would read as a wildcard, and before a
/// space at the end, which git would drop.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '?' | '[' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    let spaces = out.len() - out.trim_end_matches(' ').len();
    if spaces > 0 {
        out.truncate(out.len() - spaces);
        out.push_str(&"\\ ".repeat(spaces));
    }
    out
}

/// Add `pattern` as a line of `.gitignore` at `root`, made if there is none,
/// in the line endings the file has. `false` when it has the line already.
pub fn add(root: &Path, pattern: &str) -> Result<bool> {
    let file = root.join(".gitignore");
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("reading {}", file.display())),
    };
    if text.lines().any(|line| line.trim_end_matches('\r') == pattern) {
        return Ok(false);
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut more = String::new();
    if !text.is_empty() && !text.ends_with('\n') {
        more.push_str(newline);
    }
    more.push_str(pattern);
    more.push_str(newline);
    std::fs::write(&file, text + &more).with_context(|| format!("writing {}", file.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    #[test]
    fn makes_patterns() {
        assert_eq!(path_pattern("build/out.log", false), "/build/out.log");
        assert_eq!(path_pattern("build", true), "/build/");
        assert_eq!(path_pattern("build/", true), "/build/");
        assert_eq!(path_pattern("#notes [draft]*.txt", false), "/#notes \\[draft]\\*.txt");
        assert_eq!(path_pattern("odd ", false), "/odd\\ ");
        assert_eq!(extension_pattern("build/out.log").as_deref(), Some("*.log"));
        assert_eq!(extension_pattern("a.tar.gz").as_deref(), Some("*.gz"));
        assert_eq!(extension_pattern("Makefile"), None);
        assert_eq!(extension_pattern(".env"), None);
    }

    fn ignored(repo: &Path, path: &str) -> bool {
        // `git check-ignore` says nothing for a path it does not ignore.
        std::process::Command::new("git").args(["check-ignore", "-q", "--", path]).current_dir(repo).status().unwrap().success()
    }

    #[test]
    fn adds_lines_git_reads() {
        let (_tmp, repo) = temp_repo();
        for path in ["out.log", "keep.txt", "sub/out.log", "sub/[x] y.txt", "build/a.o"] {
            let file = repo.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "x").unwrap();
        }
        assert!(add(&repo, &path_pattern("sub/[x] y.txt", false)).unwrap());
        assert!(add(&repo, &path_pattern("build", true)).unwrap());
        assert!(add(&repo, &extension_pattern("out.log").unwrap()).unwrap());
        assert!(!add(&repo, "*.log").unwrap(), "a line it has already");
        assert_eq!(std::fs::read_to_string(repo.join(".gitignore")).unwrap(), "/sub/\\[x] y.txt\n/build/\n*.log\n");
        for (path, is) in [("out.log", true), ("sub/out.log", true), ("sub/[x] y.txt", true), ("build/a.o", true), ("keep.txt", false)] {
            assert_eq!(ignored(&repo, path), is, "{path}");
        }
        let status = git(&repo, &["status", "--porcelain", "--untracked-files=all"]);
        assert_eq!(status, "?? .gitignore\n?? keep.txt\n");
    }

    #[test]
    fn keeps_the_line_endings_and_a_last_line_without_one() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join(".gitignore"), "target/\r\n*.tmp").unwrap();
        assert!(add(&repo, "/a.txt").unwrap());
        assert_eq!(std::fs::read_to_string(repo.join(".gitignore")).unwrap(), "target/\r\n*.tmp\r\n/a.txt\r\n");
    }
}

//! Help with a commit message: git's `commit.template`, and the people who
//! can be named as co-authors, with the `Co-authored-by:` line that names
//! one. No UI code here.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;

use crate::worktree::run_git;

/// How many of the newest commits the co-authors are taken from: enough for
/// the people working on it now, quick in a large repository.
const RECENT: usize = 3000;

/// The text of the file `commit.template` names, as git would put it in the
/// editor. `None` without one, or when it cannot be read. A relative path is
/// taken from the working copy's top, where DoGit runs git.
pub fn template(repo: &gix::Repository) -> Option<String> {
    let config = repo.config_snapshot();
    let path = config.trusted_path("commit.template").ok()??;
    let path = match repo.workdir() {
        Some(top) if path.is_relative() => top.join(path),
        _ => path,
    };
    let text = std::fs::read_to_string(path).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

/// The message without git's comment lines and the space around it, as
/// `git commit --cleanup=strip` keeps it.
fn stripped(message: &str) -> String {
    let lines: Vec<&str> = message.lines().filter(|line| !line.starts_with('#')).map(str::trim_end).collect();
    lines.join("\n").trim().to_string()
}

/// Whether the message still is the template, with nothing written in it.
pub fn untouched(message: &str, template: &str) -> bool {
    stripped(message) == stripped(template)
}

/// Someone who made commits in the repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    pub email: String,
    /// Of the newest commits read.
    pub commits: usize,
}

impl Author {
    /// The line that names them in a message.
    pub fn trailer(&self) -> String {
        format!("Co-authored-by: {} <{}>", self.name, self.email)
    }

    /// Whether a search, in lower case, finds them by name or email.
    pub fn matches(&self, query: &str) -> bool {
        self.name.to_lowercase().contains(query) || self.email.to_lowercase().contains(query)
    }
}

/// The authors of the newest commits on any branch, most commits first,
/// without the user (`user.email`). Names and emails as the repository's
/// `.mailmap` gives them.
pub fn authors(repo: &Path) -> Result<Vec<Author>> {
    let me = run_git(repo, &["config", "user.email"], None).unwrap_or_default().trim().to_lowercase();
    let out = run_git(repo, &["log", "--all", "-n", &RECENT.to_string(), "--format=%aN%x00%aE"], None)?;
    Ok(count(&out, &me))
}

fn count(log: &str, me: &str) -> Vec<Author> {
    let mut by_email: HashMap<String, Author> = HashMap::new();
    for line in log.lines() {
        let Some((name, email)) = line.split_once('\0') else { continue };
        let (name, email) = (name.trim(), email.trim());
        if email.is_empty() || email.eq_ignore_ascii_case(me) {
            continue;
        }
        let author = by_email.entry(email.to_lowercase()).or_insert_with(|| Author { name: name.into(), email: email.into(), commits: 0 });
        author.commits += 1;
    }
    let mut authors: Vec<Author> = by_email.into_values().collect();
    authors.sort_by(|a, b| b.commits.cmp(&a.commits).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    authors
}

/// A line of the last paragraph of a message that is a trailer: `Token: value`.
fn is_trailer(line: &str) -> bool {
    line.split_once(": ").is_some_and(|(token, value)| {
        !value.trim().is_empty() && token.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

/// The message with `author` named as a co-author: in the trailers at its
/// end, after a blank line when there are none yet, and before the comment
/// lines of a template. One already named is not named again.
pub fn with_coauthor(message: &str, author: &Author) -> String {
    let lines: Vec<&str> = message.lines().collect();
    // The comment lines (and blank ones) at the end stay after it.
    let mut end = lines.len();
    while end > 0 && (lines[end - 1].starts_with('#') || lines[end - 1].trim().is_empty()) {
        end -= 1;
    }
    let (body, tail) = lines.split_at(end);
    let email = format!("<{}>", author.email.to_lowercase());
    if body.iter().any(|line| line.to_lowercase().starts_with("co-authored-by:") && line.to_lowercase().contains(&email)) {
        return message.to_string();
    }
    let last_paragraph = body.iter().rposition(|line| line.trim().is_empty()).map_or(0, |blank| blank + 1);
    let has_trailers = body.len() > 1 && last_paragraph > 0 && body[last_paragraph..].iter().all(|line| is_trailer(line));
    let mut out: Vec<String> = body.iter().map(|line| line.to_string()).collect();
    if body.is_empty() {
        // No summary yet: room for it on the first line.
        out.push(String::new());
    }
    if !has_trailers {
        out.push(String::new());
    }
    out.push(author.trailer());
    if !tail.is_empty() {
        out.push(String::new());
        out.extend(tail.iter().skip_while(|line| line.trim().is_empty()).map(|line| line.to_string()));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    fn ann() -> Author {
        Author { name: "Ann Lee".into(), email: "ann@example.com".into(), commits: 1 }
    }

    #[test]
    fn names_a_coauthor_in_the_trailers() {
        let line = "Co-authored-by: Ann Lee <ann@example.com>";
        assert_eq!(with_coauthor("Fix it", &ann()), format!("Fix it\n\n{line}"));
        assert_eq!(with_coauthor("Fix it\n\nWhy it broke.\n", &ann()), format!("Fix it\n\nWhy it broke.\n\n{line}"));
        // After other trailers, in their paragraph.
        assert_eq!(with_coauthor("Fix it\n\nSigned-off-by: Me <me@x>", &ann()), format!("Fix it\n\nSigned-off-by: Me <me@x>\n{line}"));
        // Not twice.
        let named = with_coauthor("Fix it", &ann());
        assert_eq!(with_coauthor(&named, &ann()), named);
        // An empty message keeps its first line for the summary.
        assert_eq!(with_coauthor("", &ann()), format!("\n\n{line}"));
        // Before a template's comments.
        assert_eq!(with_coauthor("Fix it\n\n# Why?\n# Tests?\n", &ann()), format!("Fix it\n\n{line}\n\n# Why?\n# Tests?"));
    }

    #[test]
    fn counts_the_authors_without_the_user() {
        let log = "Ann Lee\0ann@example.com\nBo\0bo@example.com\nAnn Lee\0ANN@example.com\nMe\0me@example.com\n";
        let authors = count(log, "me@example.com");
        assert_eq!(authors.iter().map(|a| (a.name.as_str(), a.commits)).collect::<Vec<_>>(), [("Ann Lee", 2), ("Bo", 1)]);
        assert!(authors[0].matches("lee") && authors[1].matches("bo@") && !authors[1].matches("ann"));
    }

    #[test]
    fn reads_the_template_and_the_authors() {
        let (_tmp, repo) = temp_repo();
        let open = || gix::open(&repo).unwrap();
        assert_eq!(template(&open()), None);
        std::fs::write(repo.join(".gitmessage"), "Summary\n\n# Why was it needed?\n").unwrap();
        git(&repo, &["config", "commit.template", ".gitmessage"]);
        let text = template(&open()).unwrap();
        assert!(untouched(&text, &text) && untouched("Summary\n", &text) && !untouched("Fix the crash\n\n# Why was it needed?", &text));

        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["-c", "user.name=Ann Lee", "-c", "user.email=ann@example.com", "commit", "-q", "-m", "one"]);
        std::fs::write(repo.join("a.txt"), "b\n").unwrap();
        git(&repo, &["commit", "-q", "-am", "two"]);
        let authors = authors(&repo).unwrap();
        assert_eq!(authors, [Author { name: "Ann Lee".into(), email: "ann@example.com".into(), commits: 1 }], "not the user");
    }
}

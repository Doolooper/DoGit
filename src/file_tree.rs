//! Turns a flat list of changed paths into the rows of a folder tree.
//! UI-free, so it is kept when the UI moves to another toolkit.

use std::collections::{BTreeMap, HashSet};

/// One visible row of the tree.
#[derive(Debug, PartialEq, Eq)]
pub enum TreeRow {
    Folder {
        /// Full folder path, e.g. `src/ui`; the key for collapsing.
        key: String,
        /// Shown name: one folder, or a chain with a single subfolder, e.g. `src/ui`.
        name: String,
        depth: usize,
        /// Indices (into the input) of every file below this folder.
        files: Vec<usize>,
        expanded: bool,
    },
    File {
        index: usize,
        depth: usize,
        /// File name without its folder.
        name: String,
    },
}

#[derive(Default)]
struct Node {
    folders: BTreeMap<String, Node>,
    files: Vec<(String, usize)>,
}

impl Node {
    fn all_files(&self, out: &mut Vec<usize>) {
        for folder in self.folders.values() {
            folder.all_files(out);
        }
        out.extend(self.files.iter().map(|(_, i)| *i));
    }
}

/// Rows for `paths` (`/`-separated), folders before files, both by name.
/// Folders in `collapsed` (by key) are shown closed; all others are open.
pub fn rows(paths: &[&str], collapsed: &HashSet<String>) -> Vec<TreeRow> {
    let mut root = Node::default();
    for (index, path) in paths.iter().enumerate() {
        let mut node = &mut root;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                node.files.push((part.to_string(), index));
            } else {
                node = node.folders.entry(part.to_string()).or_default();
            }
        }
    }
    let mut out = Vec::new();
    push_rows(&root, "", 0, collapsed, &mut out);
    out
}

fn push_rows(node: &Node, prefix: &str, depth: usize, collapsed: &HashSet<String>, out: &mut Vec<TreeRow>) {
    for (name, folder) in &node.folders {
        // Merge a chain of folders that each hold just one subfolder.
        let mut name = name.clone();
        let mut folder = folder;
        while folder.files.is_empty() && folder.folders.len() == 1 {
            let (child_name, child) = folder.folders.iter().next().expect("one subfolder");
            name = format!("{name}/{child_name}");
            folder = child;
        }
        let key = format!("{prefix}{name}");
        let mut files = Vec::new();
        folder.all_files(&mut files);
        files.sort_unstable();
        let expanded = !collapsed.contains(&key);
        out.push(TreeRow::Folder { key: key.clone(), name, depth, files, expanded });
        if expanded {
            push_rows(folder, &format!("{key}/"), depth + 1, collapsed, out);
        }
    }
    let mut files = node.files.clone();
    files.sort();
    for (name, index) in files {
        out.push(TreeRow::File { index, depth, name });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(rows: &[TreeRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                TreeRow::Folder { name, depth, files, expanded, .. } => {
                    format!("{}{}{} ({})", "  ".repeat(*depth), if *expanded { "v " } else { "> " }, name, files.len())
                }
                TreeRow::File { name, depth, .. } => format!("{}{}", "  ".repeat(*depth), name),
            })
            .collect()
    }

    #[test]
    fn builds_folders_before_files_and_merges_single_chains() {
        let paths = ["src/app.rs", "README.md", "src/ui/a/b.rs", "src/main.rs", "docs/x/y/z.md", "Cargo.toml"];
        let rows = rows(&paths, &HashSet::new());
        assert_eq!(
            labels(&rows),
            vec![
                "v docs/x/y (1)",
                "  z.md",
                "v src (3)",
                "  v ui/a (1)",
                "    b.rs",
                "  app.rs",
                "  main.rs",
                "Cargo.toml",
                "README.md",
            ]
        );
        // A folder lists every file below it, by input index.
        let TreeRow::Folder { files, key, .. } = &rows[2] else { panic!("folder") };
        assert_eq!(key, "src");
        assert_eq!(files, &vec![0, 2, 3]);
        let TreeRow::Folder { key, .. } = &rows[3] else { panic!("folder") };
        assert_eq!(key, "src/ui/a");
    }

    #[test]
    fn collapsed_folders_hide_their_rows() {
        let paths = ["src/app.rs", "src/ui/b.rs", "top.rs"];
        let collapsed = HashSet::from(["src".to_string()]);
        assert_eq!(labels(&rows(&paths, &collapsed)), vec!["> src (2)", "top.rs"]);
    }
}

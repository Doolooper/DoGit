//! The ways to fetch that the menu beside Fetch offers, the git command of
//! each, and their names in the config. UI-free.

/// A way to fetch that can be the default (`fetch` in the config).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FetchKind {
    /// `git fetch`: the current branch's remote, or origin.
    Current,
    /// Every remote, keeping remote branches deleted there.
    All,
    /// Every remote, forgetting remote branches deleted there.
    #[default]
    AllPrune,
    /// As `AllPrune`, and every tag of the remotes.
    AllPruneTags,
}

impl FetchKind {
    pub const ALL: [FetchKind; 4] = [FetchKind::Current, FetchKind::All, FetchKind::AllPrune, FetchKind::AllPruneTags];

    /// Its name in the config.
    pub fn key(self) -> &'static str {
        match self {
            FetchKind::Current => "current",
            FetchKind::All => "all",
            FetchKind::AllPrune => "all-prune",
            FetchKind::AllPruneTags => "all-prune-tags",
        }
    }

    pub fn from_key(key: &str) -> Option<FetchKind> {
        FetchKind::ALL.into_iter().find(|kind| kind.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            FetchKind::Current => "Fetch",
            FetchKind::All => "Fetch all remotes",
            FetchKind::AllPrune => "Fetch all and prune",
            FetchKind::AllPruneTags => "Fetch all, prune and tags",
        }
    }

    /// What it does, for a tooltip.
    pub fn about(self) -> &'static str {
        match self {
            FetchKind::Current => "from the current branch's remote, or origin",
            FetchKind::All => "from every remote",
            FetchKind::AllPrune => "from every remote, and forget branches deleted there",
            FetchKind::AllPruneTags => "from every remote with all their tags, and forget branches deleted there",
        }
    }

    /// Its options to git, after `fetch`.
    fn options(self) -> &'static [&'static str] {
        match self {
            FetchKind::Current => &[],
            FetchKind::All => &["--all"],
            FetchKind::AllPrune => &["--all", "--prune"],
            FetchKind::AllPruneTags => &["--all", "--prune", "--tags"],
        }
    }
}

/// One fetch: a kind, or a single remote (pruned).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetch {
    Kind(FetchKind),
    Remote(String),
}

impl Fetch {
    pub fn label(&self) -> String {
        match self {
            Fetch::Kind(kind) => kind.label().into(),
            Fetch::Remote(name) => format!("Fetch {name}"),
        }
    }

    /// The command as it is shown: `git fetch --all --prune`.
    pub fn command(&self) -> String {
        std::iter::once("git fetch".to_string()).chain(self.options()).collect::<Vec<_>>().join(" ")
    }

    fn options(&self) -> Vec<String> {
        match self {
            Fetch::Kind(kind) => kind.options().iter().map(|o| o.to_string()).collect(),
            Fetch::Remote(name) => vec!["--prune".into(), name.clone()],
        }
    }

    /// What is given to git, with progress lines to show.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["fetch".to_string(), "--progress".to_string()];
        args.extend(self.options());
        args
    }
}

/// The menu: the kinds, then each remote when there are several.
pub fn menu(remotes: &[String]) -> Vec<Fetch> {
    let mut items: Vec<Fetch> = FetchKind::ALL.into_iter().map(Fetch::Kind).collect();
    if remotes.len() > 1 {
        items.extend(remotes.iter().map(|name| Fetch::Remote(name.clone())));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_commands_and_keys() {
        let commands: Vec<String> = FetchKind::ALL.map(|kind| Fetch::Kind(kind).command()).into();
        assert_eq!(commands, ["git fetch", "git fetch --all", "git fetch --all --prune", "git fetch --all --prune --tags"]);
        assert_eq!(Fetch::Remote("upstream".into()).command(), "git fetch --prune upstream");
        assert_eq!(Fetch::Remote("upstream".into()).args(), ["fetch", "--progress", "--prune", "upstream"]);
        assert_eq!(Fetch::Kind(FetchKind::Current).args(), ["fetch", "--progress"]);
        for kind in FetchKind::ALL {
            assert_eq!(FetchKind::from_key(kind.key()), Some(kind));
        }
        assert_eq!((FetchKind::default(), FetchKind::from_key("everything")), (FetchKind::AllPrune, None));
    }

    #[test]
    fn remotes_are_offered_when_there_are_several() {
        assert_eq!(menu(&["origin".into()]).len(), 4);
        let several = menu(&["origin".into(), "upstream".into()]);
        assert_eq!(several[4..], [Fetch::Remote("origin".into()), Fetch::Remote("upstream".into())]);
    }
}

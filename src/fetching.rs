//! The ways to fetch that the menu beside Fetch offers, the git command of
//! each, and their names in the config; and the fetch that runs by itself
//! (`auto_fetch`), with when it is due. UI-free.

use std::ops::RangeInclusive;
use std::time::Duration;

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

/// What fetches by itself every `auto_fetch_minutes` (`auto_fetch` in the
/// config). It never prunes: what was deleted on a remote stays until a
/// fetch asked for forgets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoFetch {
    #[default]
    Off,
    /// `git fetch`: the current branch's remote, or origin.
    Current,
    /// `git fetch --all`.
    All,
}

/// How often it can be, in minutes, and what it is at first.
pub const AUTO_MINUTES: RangeInclusive<u32> = 1..=120;
pub const AUTO_DEFAULT_MINUTES: u32 = 10;
/// The settings window offers these, and the one in the config.
const AUTO_CHOICES: [u32; 6] = [1, 5, 10, 15, 30, 60];

impl AutoFetch {
    pub const ALL: [AutoFetch; 3] = [AutoFetch::Off, AutoFetch::Current, AutoFetch::All];

    /// Its name in the config.
    pub fn key(self) -> &'static str {
        match self {
            AutoFetch::Off => "off",
            AutoFetch::Current => "current",
            AutoFetch::All => "all",
        }
    }

    pub fn from_key(key: &str) -> Option<AutoFetch> {
        AutoFetch::ALL.into_iter().find(|auto| auto.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            AutoFetch::Off => "Off",
            AutoFetch::Current => "Current remote",
            AutoFetch::All => "All remotes",
        }
    }

    /// What it runs, for a tooltip.
    pub fn about(self) -> &'static str {
        match self {
            AutoFetch::Off => "Fetch only when asked",
            AutoFetch::Current => "git fetch --no-prune: the current branch's remote, or origin",
            AutoFetch::All => "git fetch --all --no-prune: every remote",
        }
    }

    /// What is given to git; `None` when off. `--no-prune` wins over
    /// `fetch.prune` in the user's config, and a credential manager that
    /// would ask in a window of its own is told not to: nobody asked for
    /// this fetch, so it fails instead, to be seen in the Git commands.
    pub fn args(self) -> Option<Vec<String>> {
        let all = match self {
            AutoFetch::Off => return None,
            AutoFetch::Current => false,
            AutoFetch::All => true,
        };
        let mut args: Vec<String> = ["-c", "credential.interactive=never", "fetch", "--progress", "--no-prune"].map(String::from).into();
        if all {
            args.push("--all".into());
        }
        Some(args)
    }
}

/// The minutes the settings window offers: the usual ones and `now`.
pub fn minute_choices(now: u32) -> Vec<u32> {
    let mut choices = AUTO_CHOICES.to_vec();
    if !choices.contains(&now) {
        choices.push(now);
        choices.sort_unstable();
    }
    choices
}

/// Whether the next one is due, `since` the last fetch ended (or the
/// repository was opened).
pub fn due(auto: AutoFetch, since: Duration, minutes: u32) -> bool {
    auto != AutoFetch::Off && since >= Duration::from_secs(u64::from(minutes) * 60)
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
    fn auto_fetch_never_prunes_and_waits_its_minutes() {
        assert_eq!(AutoFetch::Off.args(), None);
        let current = AutoFetch::Current.args().unwrap();
        assert_eq!(current, ["-c", "credential.interactive=never", "fetch", "--progress", "--no-prune"]);
        assert_eq!(AutoFetch::All.args().unwrap()[2..], ["fetch", "--progress", "--no-prune", "--all"]);
        for auto in AutoFetch::ALL {
            assert_eq!(AutoFetch::from_key(auto.key()), Some(auto));
            assert!(!auto.args().unwrap_or_default().iter().any(|arg| arg.contains("--prune")));
        }
        assert_eq!((AutoFetch::default(), AutoFetch::from_key("all-prune")), (AutoFetch::Off, None));
        let minutes = |m: u64| Duration::from_secs(m * 60);
        assert!(!due(AutoFetch::All, minutes(9), 10) && due(AutoFetch::All, minutes(10), 10) && due(AutoFetch::Current, minutes(11), 10));
        assert!(!due(AutoFetch::Off, minutes(600), 10));
        assert_eq!(minute_choices(10), [1, 5, 10, 15, 30, 60]);
        assert_eq!(minute_choices(7), [1, 5, 7, 10, 15, 30, 60]);
    }

    #[test]
    fn remotes_are_offered_when_there_are_several() {
        assert_eq!(menu(&["origin".into()]).len(), 4);
        let several = menu(&["origin".into(), "upstream".into()]);
        assert_eq!(several[4..], [Fetch::Remote("origin".into()), Fetch::Remote("upstream".into())]);
    }
}

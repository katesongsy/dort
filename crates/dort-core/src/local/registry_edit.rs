use super::*;
use crate::{
    adoption::same,
    journal,
    observation::{self, Entry},
    sync::{LinkChange, LiveSwitches},
};

#[derive(Clone)]
pub enum Change {
    Startup(PathBuf),
    Forget(PathBuf),
    Reconnect {
        previous: PathBuf,
        destination: PathBuf,
    },
}

pub struct Preview {
    change: Change,
    repository_id: String,
    previous: Entry,
    effects: Effects,
}

enum Effects {
    Manifest(Entry),
    Forget(Box<LiveSwitches>),
}

#[derive(serde::Serialize)]
pub struct ForgetReview<'a> {
    pub unregistered_checkout: &'a Path,
    pub switches_to_live: Vec<&'a LinkChange>,
}

pub struct Approval(Preview);

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}

impl Change {
    fn label(&self) -> &'static str {
        match self {
            Self::Forget(_) => "Forget repository",
            _ => "Save repository change",
        }
    }

    fn root(&self) -> &Path {
        match self {
            Self::Startup(root) | Self::Forget(root) => root,
            Self::Reconnect { previous, .. } => previous,
        }
    }

    fn checked_manifest(&self, host: &HostContext, config: &LocalConfig) -> Result<Entry> {
        match self {
            Self::Startup(root) => {
                if inspect_repository(host, root)? != *root {
                    return Err(invalid(
                        "Reconnect the repository before making it the startup default.",
                    ));
                }
                Ok(observation::read_manifest(&root.join("dort.toml"))?
                    .1
                    .stable_parents())
            }
            Self::Reconnect {
                previous,
                destination,
            } => {
                observation::validate_output_path(previous)?;
                observation::validate_output_path(destination)?;
                if observation::inspect(previous, false)?.kind != observation::Kind::Missing {
                    return Err(invalid(
                        "The previous repository path still exists. Reconnect only after a move.",
                    ));
                }
                if inspect_repository(host, destination)? != *destination
                    || config
                        .repositories
                        .values()
                        .any(|record| record.root == *destination)
                {
                    return Err(invalid(
                        "Choose a physical path to a repository that is not registered.",
                    ));
                }
                Ok(observation::read_manifest(&destination.join("dort.toml"))?
                    .1
                    .stable_parents())
            }
            Self::Forget(_) => unreachable!("forget does not require a manifest without pins"),
        }
    }
}

impl Preview {
    pub fn prepare(host: &HostContext, change: Change) -> Result<Self> {
        let (config, previous) = LocalConfig::load_bound(host)?;
        let previous = previous.stable_parents();
        let root = change.root();
        let repository_id = config
            .repository_id(root)
            .ok_or_else(|| invalid("Enter the exact path of a registered repository."))?
            .to_owned();
        let effects = match &change {
            Change::Forget(_) => Effects::Forget(Box::new(LiveSwitches::prepare(
                host,
                root,
                &repository_id,
                &previous,
            )?)),
            _ => Effects::Manifest(change.checked_manifest(host, &config)?),
        };
        Ok(Self {
            change,
            repository_id,
            previous,
            effects,
        })
    }

    pub fn label(&self) -> &'static str {
        self.change.label()
    }

    pub fn forget_review(&self) -> Option<ForgetReview<'_>> {
        let Effects::Forget(switches) = &self.effects else {
            return None;
        };
        Some(ForgetReview {
            unregistered_checkout: self.change.root(),
            switches_to_live: switches.links().collect(),
        })
    }

    pub fn human(&self) -> String {
        let message = match &self.change {
            Change::Startup(root) => {
                format!("Startup repository: {root:?}.\nDort will open here next time.")
            }
            Change::Forget(root) => {
                let mut message = format!(
                    "Forget registration for {root:?}.\nKeep the repository, Home files, profile choices and history. Clear the startup choice if it points here."
                );
                if let Effects::Forget(switches) = &self.effects
                    && switches.links().len() != 0
                {
                    use std::fmt::Write as _;
                    message.push_str("\n\nSwitch these pinned Home links to live sources in the checkout. The links will keep pointing into the checkout after it is unregistered.");
                    for link in switches.links() {
                        let _ = write!(
                            message,
                            "\n{}: {:?} → {:?}",
                            link.id, link.target, link.after
                        );
                        if link.contents_or_mode_change {
                            message.push_str(" (content or executable permission changes)");
                        }
                    }
                    message.push_str("\n\nIf a switch fails, Dort keeps the registration and any completed switches.");
                    return message;
                }
                message
            }
            Change::Reconnect {
                previous,
                destination,
            } => format!(
                "Reconnect {previous:?} at {destination:?}.\nKeep the repository ID, saved choices and history. Existing Home links may still point to the old folder."
            ),
        };
        format!("{message}\n\nOnly local registration changes.")
    }

    pub fn approve(self) -> Approval {
        Approval(self)
    }
}

impl Approval {
    pub fn label(&self) -> &'static str {
        self.0.label()
    }

    pub fn execute(self, host: &HostContext) -> Result<Option<PathBuf>> {
        let lock = WriterLock::acquire(host)?;
        journal::ensure_writable(host)?;
        let p = self.0;
        crate::history::repository(p.change.root());
        if let Change::Reconnect { destination, .. } = &p.change {
            crate::history::affected(crate::history::Item::Path(destination.clone()));
        }
        let checked_config = || {
            let (config, entry) = LocalConfig::load_bound(host)?;
            if config.repository_id(p.change.root()) != Some(p.repository_id.as_str())
                || p.previous != entry.stable_parents()
            {
                return Err(invalid("Registration changed. Review again."));
            }
            Ok(config)
        };
        let mut config = checked_config()?;
        match &p.effects {
            Effects::Manifest(expected) => {
                let fresh = p.change.checked_manifest(host, &config)?;
                if !same(expected, &fresh, true) || expected.parents != fresh.parents {
                    return Err(invalid("Repository changed. Review again."));
                }
            }
            Effects::Forget(switches) => {
                switches.execute(host, &lock, p.change.root(), &p.repository_id, &p.previous)?;
                config = checked_config()?;
            }
        }
        let new_selection = match p.change {
            Change::Startup(root) => {
                config.active_repository = Some(p.repository_id);
                Some(root)
            }
            Change::Forget(_) => {
                config.repositories.remove(&p.repository_id);
                if config.active_repository.as_ref() == Some(&p.repository_id) {
                    config.active_repository = None;
                }
                None
            }
            Change::Reconnect { destination, .. } => {
                config.repositories.insert(
                    p.repository_id,
                    RepositoryRecord {
                        root: destination.clone(),
                    },
                );
                Some(destination)
            }
        };
        if let Err(error) = config.save(host, &lock) {
            if matches!(&p.effects, Effects::Forget(switches) if switches.links().len() != 0) {
                crate::history::outcome(crate::history::Outcome::Partial);
            }
            return Err(error);
        }
        Ok(new_selection)
    }
}

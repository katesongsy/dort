use super::*;

pub(crate) struct LiveSwitches {
    record: Entry,
    manifest: Option<Entry>,
    switches: Vec<ReviewedSwitch>,
}

struct ReviewedSwitch {
    link: LinkChange,
    target: Entry,
    watched: Vec<Entry>,
    transition: pin_journal::Transition,
}

fn blocked(id: &str, target: &Path, error: Error) -> Error {
    invalid(format!(
        "Could not switch {id:?} ({target:?}) to live. The repository is still registered. {error}"
    ))
}

impl LiveSwitches {
    pub(crate) fn prepare(
        host: &HostContext,
        repository: &Path,
        repository_id: &str,
        config: &Entry,
    ) -> Result<Self> {
        let (group, record) = pins::active(host, repository_id)?;
        let mut manifest = None;
        let mut switches = Vec::new();
        if let Some(group) = group {
            for (id, pin) in group.pins {
                let mut preview = Preview::switch_to_live(host, repository, &id)
                    .map_err(|error| blocked(&id, &pin.target, error))?;
                if preview.repository_id != repository_id
                    || preview.facts.config != *config
                    || !same_record(&preview.facts.record, &record)
                    || manifest
                        .as_ref()
                        .is_some_and(|entry| *entry != preview.facts.manifest)
                {
                    return Err(invalid("Repository or pins changed. Review again."));
                }
                manifest.get_or_insert(preview.facts.manifest);
                switches.push(ReviewedSwitch {
                    link: preview
                        .report
                        .pinned_links
                        .pop()
                        .expect("one reviewed link"),
                    target: preview.facts.targets.pop().expect("one reviewed target").1,
                    watched: preview.facts.watched,
                    transition: preview.facts.transition,
                });
            }
        }
        Ok(Self {
            record,
            manifest,
            switches,
        })
    }

    pub(crate) fn links(&self) -> impl ExactSizeIterator<Item = &LinkChange> {
        self.switches.iter().map(|switch| &switch.link)
    }

    pub(crate) fn execute(
        &self,
        host: &HostContext,
        lock: &WriterLock,
        repository: &Path,
        repository_id: &str,
        config: &Entry,
    ) -> Result<()> {
        let (group, mut record) = pins::active(host, repository_id)?;
        if !same_record(&self.record, &record) || group.is_none() != self.switches.is_empty() {
            return Err(invalid("Active pins changed. Review again."));
        }
        let Some(manifest) = &self.manifest else {
            return Ok(());
        };
        let mut applied = Vec::with_capacity(self.switches.len());
        let result = (|| {
            for switch in &self.switches {
                let link = &switch.link;
                let receipt = (|| {
                    let fresh = Preview::switch_to_live(host, repository, &link.id)?;
                    if fresh.repository_id != repository_id
                        || fresh.facts.config != *config
                        || fresh.facts.manifest != *manifest
                        || !same_record(&fresh.facts.record, &record)
                        || fresh.facts.targets.first().map(|(_, entry)| entry)
                            != Some(&switch.target)
                        || fresh.facts.watched != switch.watched
                        || fresh.facts.transition != switch.transition
                        || fresh.report.pinned_links.as_slice() != std::slice::from_ref(link)
                    {
                        return Err(invalid(
                            "The reviewed link or repository changed. Review again.",
                        ));
                    }
                    fresh
                        .apply(lock, |_| Ok(()))?
                        .ok_or_else(|| invalid("No switch to live was recorded."))
                })()
                .map_err(|error| blocked(&link.id, &link.target, error))?;
                record = receipt.active;
                applied.push(receipt.links.into_iter().next().expect("one switched link"));
                crate::history::affected(crate::history::Item::Path(link.target.clone()));
            }
            let scope = scope(host, repository)?;
            let (group, current) = pins::active(host, repository_id)?;
            if scope.id != repository_id
                || scope.config != *config
                || scope.declaration != *manifest
                || group.is_some()
                || !same_record(&record, &current)
            {
                return Err(invalid("Repository or pins changed. Review again."));
            }
            for (switch, placement) in self.switches.iter().zip(&applied) {
                let link = &switch.link;
                (|| {
                    if target_entry(&link.target)? != *placement {
                        return Err(invalid("The Home link changed. Review again."));
                    }
                    switch.transition.recheck_source(host, repository)
                })()
                .map_err(|error| blocked(&link.id, &link.target, error))?;
            }
            Ok(())
        })();
        if result.is_err() && !applied.is_empty() {
            crate::history::outcome(crate::history::Outcome::Partial);
        }
        result
    }
}

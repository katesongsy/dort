use super::{DestinationStatus, Mode, Preview, find_file, record};
#[cfg(target_os = "macos")]
use crate::observation::acl;
pub(super) use crate::observation::checked_parent;
use crate::observation::trusted_parents;
use crate::{
    Error, Manifest, Result, adoption,
    context::HostContext,
    error::io_error,
    journal,
    local::LocalConfig,
    manifest::paths_overlap,
    model::{FileMode, ManagedFile},
    observation::{self, Entry, Parent, ParentHandle},
    profiles,
    state::WriterLock,
};
use rustix::{fs, io::Errno};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

pub struct Deployment {
    host: HostContext,
    explicit: Option<PathBuf>,
    temporary_profiles: Vec<String>,
    prepared: RenderedDeclaration,
}

pub(super) struct RenderedDeclaration {
    pub(super) repository: PathBuf,
    pub(super) scope: Scope,
    pub(super) record: record::Slot,
    pub(super) preview: Preview,
    pub(super) mode: Mode,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scope {
    pub(super) repository_id: String,
    pub(super) profiles: BTreeSet<String>,
    local: Entry,
    manifest: Entry,
    source: Option<Entry>,
    pub(super) destination_parents: Vec<Parent>,
}
pub(super) struct Declaration {
    pub(super) repository: PathBuf,
    scope: Scope,
    pub(super) record: record::Slot,
    pub(super) destination: PathBuf,
    pub(super) handle: ParentHandle,
    pub(super) manifest: Manifest,
    pub(super) mode: Mode,
    file: ManagedFile,
}

#[derive(Serialize)]
pub struct DeploymentReview<'a> {
    pub repository: &'a Path,
    pub active_profiles: &'a BTreeSet<String>,
    pub id: &'a str,
    pub source: Option<&'a Path>,
    pub destination: &'a Path,
    pub resolved_inputs: &'a super::ResolvedInputs,
    pub rendered: &'a str,
    pub permissions: String,
}

pub struct Approval(Deployment);

#[derive(Serialize)]
pub struct Published {
    pub destination: PathBuf,
    pub permissions: String,
    pub directory_synced: bool,
    pub record_warning: Option<&'static str>,
}

impl Published {
    fn after_publish(
        destination: PathBuf,
        mode: Mode,
        directory_synced: bool,
        record: record::Slot,
        rendered: &[u8],
    ) -> Self {
        let saved = directory_synced && record.save(record::Stamp::new(rendered, mode)).is_ok();
        Self {
            destination,
            permissions: mode.label(),
            directory_synced,
            record_warning: (!saved).then_some(
                "Dort could not save a reliable deployment record. Future previews may not be able to verify this file.",
            ),
        }
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

impl Deployment {
    pub fn prepare(
        host: &HostContext,
        explicit: Option<&Path>,
        id: &str,
        temporary_profiles: &[String],
    ) -> Result<Self> {
        Ok(Self {
            host: host.clone(),
            explicit: explicit.map(Path::to_owned),
            temporary_profiles: temporary_profiles.to_vec(),
            prepared: prepare(host, explicit, id, temporary_profiles)?,
        })
    }

    pub fn review(&self) -> DeploymentReview<'_> {
        let p = &self.prepared;
        DeploymentReview {
            repository: &p.repository,
            active_profiles: &p.scope.profiles,
            id: &p.preview.id,
            source: p.preview.source.as_deref(),
            destination: &p.preview.destination,
            resolved_inputs: &p.preview.resolved_inputs,
            rendered: &p.preview.rendered,
            permissions: p.mode.label(),
        }
    }

    pub fn approve(self) -> Approval {
        Approval(self)
    }
}

impl Approval {
    pub fn execute(self) -> Result<Published> {
        let deployment = self.0;
        let p = deployment.prepared;
        crate::history::repository(&p.repository);
        crate::history::affected(crate::history::Item::Id(p.preview.id.clone()));
        crate::history::affected(crate::history::Item::Path(p.preview.destination.clone()));
        let _lock = WriterLock::acquire(&deployment.host)?;
        journal::ensure_writable(&deployment.host)?;
        let path = &p.preview.destination;
        let reviewed_parent = || {
            let handle = checked_parent(path)?;
            require_missing(path, &handle, false, &p.preview.id)?;
            if !observation::same_parent_identity_and_access(
                &handle.parents,
                &p.scope.destination_parents,
            ) {
                return Err(stale(path));
            }
            Ok(handle)
        };
        let handle = reviewed_parent()?;
        let verify_review = || {
            let current = prepare(
                &deployment.host,
                deployment.explicit.as_deref(),
                &p.preview.id,
                &deployment.temporary_profiles,
            )
            .map_err(|_| stale(path))?;
            if current.scope != p.scope
                || current.mode != p.mode
                || current.preview.destination != *path
                || !current.preview.same_render(&p.preview)
            {
                return Err(stale(path));
            }
            Ok(())
        };
        verify_review()?;
        let directory_synced =
            publish(&handle, path, p.mode, p.preview.rendered.as_bytes(), || {
                verify_review()?;
                reviewed_parent()?;
                Ok(())
            })?;
        Ok(Published::after_publish(
            p.preview.destination,
            p.mode,
            directory_synced,
            p.record,
            p.preview.rendered.as_bytes(),
        ))
    }
}

fn stale(path: &Path) -> Error {
    invalid(format!(
        "The deployment for {path:?} no longer matches your review. Dort did not write the file. Open a new review."
    ))
}

fn prepare(
    host: &HostContext,
    explicit: Option<&Path>,
    id: &str,
    temporary_profiles: &[String],
) -> Result<RenderedDeclaration> {
    let declaration = read_declaration(host, explicit, id, temporary_profiles)?;
    let recorded = declaration
        .record
        .load()
        .map_err(|_| record::invalid())?
        .is_some();
    require_missing(&declaration.destination, &declaration.handle, recorded, id)?;
    let prepared = declaration.render(host)?;
    if prepared.preview.destination_status != DestinationStatus::Missing {
        return Err(stale(&prepared.preview.destination));
    }
    Ok(prepared)
}

pub(super) fn read_declaration(
    host: &HostContext,
    explicit: Option<&Path>,
    id: &str,
    temporary_profiles: &[String],
) -> Result<Declaration> {
    let (local, config) = LocalConfig::load_bound(host)?;
    let (repository_id, repository) = match explicit {
        Some(root) => {
            observation::validate_output_path(root)?;
            local.repositories.iter().find(|(_, r)| r.root == root)
        }
        None => local
            .active_repository
            .as_ref()
            .and_then(|id| local.repositories.get_key_value(id)),
    }
    .ok_or_else(|| invalid("Choose a registered repository by its physical path."))?;
    let repository = &repository.root;
    let (manifest, entry) =
        observation::read_manifest(&repository.join("dort.toml")).map_err(|error| match error {
            Error::Parse(error) => invalid(format!(
                "{} Correct the declaration before deployment.",
                crate::error::parse_location(error.line)
            )),
            Error::Validation(_) => {
                invalid("Invalid dort.toml. Correct the declaration before deployment.")
            }
            other => other,
        })?;
    trusted_parents(&entry.parents)?;
    let file = find_file(&manifest, id)?;
    if file.mode != FileMode::Template {
        return Err(invalid("Choose a file with template mode."));
    }
    let profiles = profiles::active(&local.profile_rows(
        &manifest.profiles,
        host.platform,
        Some(repository),
        temporary_profiles,
    )?);
    if !profiles::selected(&file.profiles, &profiles) {
        return Err(invalid(
            "This file is in an inactive profile. Activate its profile before deployment.",
        ));
    }
    if !file.requires.is_empty() {
        return Err(invalid(
            "This file requires declared tools. Dort cannot verify those requirements for generated files.",
        ));
    }
    manifest.validate_selection(host, &profiles, Some(repository))?;
    let destination = host.target_path(&file.target, Some(repository))?;
    let handle = destination_handle(host, &local, &destination)?;
    let record = record::Slot::new(host, repository_id, &file.id, &destination)?;
    let mode = Mode::declared(file.permissions.as_deref());
    let mut destination_parents = handle.parents.clone();
    observation::stabilize_parents(&mut destination_parents);
    Ok(Declaration {
        repository: repository.clone(),
        scope: Scope {
            repository_id: repository_id.clone(),
            profiles,
            local: config.stable_parents(),
            manifest: entry.stable_parents(),
            source: None,
            destination_parents,
        },
        record,
        destination,
        handle,
        mode,
        file: file.clone(),
        manifest,
    })
}
impl Declaration {
    pub(super) fn render(mut self, host: &HostContext) -> Result<RenderedDeclaration> {
        if !self.mode.permits_deployment() {
            return Err(invalid(
                "Generated permissions must not allow group or other users to write the file.",
            ));
        }
        let (preview, source) = Preview::render_file(
            host,
            &self.repository,
            Some(&self.scope.repository_id),
            &self.manifest,
            &self.file,
            self.destination.clone(),
            None,
        )?;
        let mut preview = preview.map_err(|setup| invalid(setup.guidance()))?;
        if let Some(source) = &source {
            trusted_parents(&source.parents)?;
        }
        self.scope.source = source.map(Entry::stable_parents);
        preview.permissions = Some(self.mode.label());
        Ok(RenderedDeclaration {
            repository: self.repository,
            scope: self.scope,
            record: self.record,
            preview,
            mode: self.mode,
        })
    }
}

pub(super) fn destination_handle(
    host: &HostContext,
    local: &LocalConfig,
    destination: &Path,
) -> Result<ParentHandle> {
    crate::pins::guard_target(host, destination)?;
    if observation::sensitive_path(destination)
        || destination.components().any(|part| {
            part.as_os_str().to_str().is_some_and(|name| {
                name.to_ascii_lowercase()
                    .starts_with(super::update::STAGE_PREFIX)
            })
        })
        || destination
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
        || local
            .repositories
            .values()
            .any(|record| paths_overlap(destination, &record.root))
    {
        return Err(invalid(
            "Destination is protected. Choose a non-sensitive path outside registered repositories.",
        ));
    }
    let handle = checked_parent(destination)?;
    let protected = [&host.config_dir, &host.state_dir]
        .into_iter()
        .chain(local.repositories.values().map(|record| &record.root));
    for root in protected {
        if let Ok(entry) = observation::inspect(root, false)
            && let Some(fp) = entry.fingerprint
            && handle.parents.iter().any(|parent| {
                parent.fingerprint.device == fp.device && parent.fingerprint.inode == fp.inode
            })
        {
            return Err(invalid(
                "Destination overlaps Dort state or a registered repository.",
            ));
        }
    }
    Ok(handle)
}

fn require_missing(path: &Path, handle: &ParentHandle, recorded: bool, id: &str) -> Result<()> {
    let stat = if handle.missing {
        Err(Errno::NOENT)
    } else {
        fs::statat(
            &handle.directory,
            &handle.name,
            fs::AtFlags::SYMLINK_NOFOLLOW,
        )
    };
    match stat {
        Err(Errno::NOENT) if handle.missing => Err(invalid(format!(
            "Destination folder {:?} is missing. Create it, then preview {id:?} again.",
            path.parent().expect("destination parent")
        ))),
        Err(Errno::NOENT) if recorded => Err(invalid(format!(
            "The previously deployed file at {path:?} is missing. Choose Review recreation in Generated files or run `dort --dry-run files recreate-generated {id}`."
        ))),
        Err(Errno::NOENT) => Ok(()),
        Ok(_) => Err(invalid(format!(
            "A file already exists at {path:?}. First deployment will not replace it. Preview {id:?} in Generated files or run `dort files preview-generated {id}` to check its status."
        ))),
        Err(error) => Err(io_error("inspect destination", path, error)),
    }
}

fn publish(
    handle: &ParentHandle,
    path: &Path,
    mode: Mode,
    bytes: &[u8],
    verify: impl FnOnce() -> Result<()>,
) -> Result<bool> {
    let temporary = format!(".dort-generated-{}", adoption::transaction_id());
    let directory = &handle.directory;
    let mut file = File::from(
        fs::openat(
            directory,
            temporary.as_str(),
            fs::OFlags::WRONLY
                | fs::OFlags::CREATE
                | fs::OFlags::EXCL
                | fs::OFlags::NOFOLLOW
                | fs::OFlags::CLOEXEC,
            fs::Mode::RUSR | fs::Mode::WUSR,
        )
        .map_err(|error| io_error("stage generated file", path, error))?,
    );
    let result = (|| {
        #[cfg(target_os = "macos")]
        acl::require_private_stage(&file, path)?;
        file.write_all(bytes)
            .map_err(|error| io_error("write staged generated file", path, error))?;
        fs::fchmod(&file, fs::Mode::from_bits_truncate(mode.0 as _))
            .map_err(|error| io_error("set generated file permissions", path, error))?;
        file.sync_all()
            .map_err(|error| io_error("sync staged generated file", path, error))?;
        let staged = fs::fstat(&file)
            .map_err(|error| io_error("inspect staged generated file", path, error))?;
        verify()?;
        let named = fs::statat(directory, temporary.as_str(), fs::AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|error| io_error("recheck staged generated file", path, error))?;
        let staged = observation::Fingerprint::from_stat(&staged);
        if staged.mode & 0o7777 != mode.0 || observation::Fingerprint::from_stat(&named) != staged {
            return Err(stale(path));
        }
        fs::renameat_with(
            directory,
            temporary.as_str(),
            directory,
            &handle.name,
            fs::RenameFlags::NOREPLACE,
        )
        .map_err(|error| match error {
            Errno::EXIST => invalid(format!(
                "A file appeared at {path:?} during first deployment. Dort did not replace it. Preview the generated file again."
            )),
            other => io_error(
                "publish generated file without replacing a destination",
                path,
                other,
            ),
        })
    })();
    if let Err(error) = result {
        if let Err(cleanup) = fs::unlinkat(directory, temporary.as_str(), fs::AtFlags::empty())
            && cleanup != Errno::NOENT
        {
            return Err(invalid(format!(
                "{error} The staged file {temporary} could not be removed. Check the destination folder."
            )));
        }
        return Err(error);
    }
    Ok(directory.sync_all().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        generated::{HostInput, InputProvenance},
        local::RepositoryRegistry,
        platform::{Architecture, Platform},
    };

    #[test]
    fn a_file_created_at_the_last_check_is_not_replaced_and_the_stage_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let path = root.join("generated");
        let handle = checked_parent(&path).unwrap();
        require_missing(&path, &handle, false, "settings").unwrap();
        let result = publish(&handle, &path, Mode(0o600), b"reviewed", || {
            std::fs::write(&path, b"existing").unwrap();
            Ok(())
        });
        assert!(matches!(result, Err(Error::Invalid(_))));
        assert_eq!(std::fs::read(&path).unwrap(), b"existing");
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn first_deployment_rejects_changed_host_input_with_the_same_output() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let host = HostContext::new(
            root.join("home"),
            None,
            None,
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir(&host.home).unwrap();
        std::fs::write(
            repo.join("dort.toml"),
            r#"schema = 1
[[files]]
id = "editor"
mode = "template"
template = "unchanged"
target = "~/.editor"
syntax = "jinja"
"#,
        )
        .unwrap();
        RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), &repo).unwrap();
        let mut deploy = Deployment::prepare(&host, None, "editor", &[]).unwrap();
        assert_eq!(deploy.review().rendered, "unchanged");
        let arch = &deploy.review().resolved_inputs["host.arch"];
        assert_eq!(arch.value, "x86_64");
        assert_eq!(arch.provenance, InputProvenance::Host(HostInput::Arch));
        deploy.host.architecture = Architecture::Aarch64;
        let error = deploy.approve().execute().err().unwrap();
        let message = error.to_string();
        assert!(message.contains(".editor"), "{message}");
        assert!(message.contains("Open a new review"), "{message}");
        assert!(!host.home.join(".editor").exists());
    }
}

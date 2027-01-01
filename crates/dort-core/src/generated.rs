//! Previews and deployment of repository-declared generated files.
pub mod compose;
mod convert;
mod deploy;
pub(crate) mod inputs;
pub mod local_inputs;
mod record;
mod recovery_archive;
mod update;
pub use crate::model::HostInput;
use crate::{
    Error, Manifest, Result,
    context::HostContext,
    local::LocalConfig,
    manifest::paths_overlap,
    model::{FileContent, FileMode, ManagedFile},
    observation::{self, Entry, Kind},
    template::{self, Input, Issue, Template, TemplateError},
};
pub use convert::{
    ConversionLocation, ConversionStep, Convert, ConvertApproval, ConvertOutcome, ConvertReview,
    Converted, pending_conversion, recover_reviewed_conversion,
};
pub use deploy::{Approval, Deployment, DeploymentReview, Published};
pub use inputs::{
    HostValue, HostValueText, InputProvenance, ResolvedInput, ResolvedInputs, host_values,
};
pub use recovery_archive::{
    ArchiveApproval, ArchiveEvidence, ArchiveKind, ArchiveReview, preview_archive,
};
use rustix::{fs, io::Errno};
use serde::Serialize;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
pub use update::{
    ExchangeStatus, Update, UpdateAction, UpdateApproval, UpdateLocation, UpdateOutcome,
    UpdateReview, pending_update, recover_reviewed_update, recover_update,
};

use template::OUTPUT_LIMIT;
pub use template::{SOURCE_LIMIT as TEMPLATE_LIMIT, VALUE_LIMIT};

pub(crate) use record::{has_retained_receipt, retained_artifact, retained_copies};

pub(crate) fn ensure_writable(host: &HostContext) -> Result<()> {
    update::ensure_no_pending_update(host)?;
    convert::ensure_no_pending_conversion(host)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Mode(u32);

impl Mode {
    fn declared(permissions: Option<&str>) -> Self {
        Self(permissions.map_or(0o600, |mode| {
            u32::from_str_radix(mode, 8).expect("validated manifest permissions")
        }))
    }

    fn permits_deployment(self) -> bool {
        self.0 & 0o022 == 0
    }

    fn permits_update(self) -> bool {
        self.permits_deployment() && self.0 & 0o400 != 0
    }

    fn label(self) -> String {
        format!("{:04o}", self.0)
    }
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub id: String,
    pub source: Option<PathBuf>,
    pub destination: PathBuf,
    pub inputs: BTreeMap<String, String>,
    /// All resolved declarations, including unused values. Names are qualified.
    pub resolved_inputs: ResolvedInputs,
    pub rendered: String,
    pub destination_status: DestinationStatus,
    pub permissions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift_status: Option<DriftStatus>,
}

/// An unrendered declaration with machine-local values still unset.
#[derive(Debug)]
pub struct LocalInputSetup {
    /// Declared but unset names referenced by the template. Some branches may not use them.
    pub names: Vec<String>,
    guidance: String,
}

impl LocalInputSetup {
    pub fn guidance(&self) -> &str {
        &self.guidance
    }
}

pub(crate) type DeclarationPreview = std::result::Result<Preview, LocalInputSetup>;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationStatus {
    Missing,
    Existing,
    Blocked,
}

impl DestinationStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Missing => "Missing",
            Self::Existing => "Existing file. Do not overwrite.",
            Self::Blocked => "Blocked. Unsafe destination.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftStatus {
    Missing,
    MissingParent,
    UnrecordedExisting,
    UpToDate,
    UpdateAvailable,
    LocallyEdited,
    LocalPermissionsChanged,
    LocallyEditedAndPermissionsChanged,
    LocallyDeleted,
    Unsafe,
    Unverifiable,
}

impl DriftStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => "New file",
            Self::MissingParent => "Destination folder missing",
            Self::UnrecordedExisting => "Unrecorded existing file",
            Self::UpToDate => "Up to date",
            Self::UpdateAvailable => "Update available",
            Self::LocallyEdited => "Local edits",
            Self::LocalPermissionsChanged => "Local permissions changed",
            Self::LocallyEditedAndPermissionsChanged => "Local edits and permissions changed",
            Self::LocallyDeleted => "Local file deleted",
            Self::Unsafe => "Unsafe destination",
            Self::Unverifiable => "Cannot verify deployment",
        }
    }

    pub fn guidance(self) -> &'static str {
        match self {
            Self::Missing => "Review first deployment to create the file.",
            Self::MissingParent => "Create the destination folder, then preview again.",
            Self::UnrecordedExisting => "Keep the existing file or choose Review replacement.",
            Self::UpToDate => "No action needed.",
            Self::UpdateAvailable => {
                "The template output or permissions changed. Choose Review update to compare them before replacing the file."
            }
            Self::LocallyEdited
            | Self::LocalPermissionsChanged
            | Self::LocallyEditedAndPermissionsChanged => {
                "Keep your local changes or choose Review replacement."
            }
            Self::LocallyDeleted => "Leave the file missing or choose Review recreation.",
            Self::Unsafe => {
                "Dort leaves the destination alone. Check where it points and who can access it."
            }
            Self::Unverifiable => {
                "Dort leaves the destination alone. Check that you can read the file, then preview again."
            }
        }
    }
}

impl Preview {
    fn same_render(&self, other: &Self) -> bool {
        self.resolved_inputs == other.resolved_inputs && self.rendered == other.rendered
    }

    pub fn proposed_permissions(&self) -> String {
        Mode::declared(self.permissions.as_deref()).label()
    }

    pub fn prepare(host: &HostContext, repository: &Path, id: &str) -> Result<Self> {
        observation::validate_output_path(repository)?;
        let (manifest, _) = observation::read_manifest(&repository.join("dort.toml")).map_err(
            |error| match error {
                Error::Parse(error) => Error::Invalid(format!(
                    "{} Use literal strings for generated inputs. Check inputs and local_inputs.",
                    crate::error::parse_location(error.line)
                )),
                other => other,
            },
        )?;
        let local = LocalConfig::load(host)?;
        let repository_id = local.repository_id(repository);
        let mut preview =
            Self::from_manifest(host, repository, repository_id, &manifest, id, None)?
                .0
                .map_err(|setup| {
                    let guidance = setup.guidance();
                    Error::Invalid(if repository_id.is_some() {
                        guidance.to_owned()
                    } else {
                        format!("Register this repository first. {guidance}")
                    })
                })?;
        preview.drift_status = Some(preview.drift_status(host, &local, repository, &manifest));
        Ok(preview)
    }

    /// Renders one declaration. Also returns the template file read for it, if any.
    /// `pending` supplies a template file's text before it exists.
    pub(crate) fn from_manifest(
        host: &HostContext,
        repository: &Path,
        repository_id: Option<&str>,
        manifest: &Manifest,
        id: &str,
        pending: Option<(&Path, &str)>,
    ) -> Result<(DeclarationPreview, Option<Entry>)> {
        let file = find_file(manifest, id)?;
        let destination = host.target_path(&file.target, Some(repository))?;
        Self::render_file(
            host,
            repository,
            repository_id,
            manifest,
            file,
            destination,
            pending,
        )
    }

    fn render_file(
        host: &HostContext,
        repository: &Path,
        repository_id: Option<&str>,
        manifest: &Manifest,
        file: &ManagedFile,
        destination: PathBuf,
        pending: Option<(&Path, &str)>,
    ) -> Result<(DeclarationPreview, Option<Entry>)> {
        if file.mode != FileMode::Template {
            return Err(Error::Invalid(
                "Preview requires a file with mode = \"template\".".into(),
            ));
        }
        let (source, text) = match file.content_for(host.platform) {
            Some(FileContent::Source(path)) if pending.is_some_and(|(other, _)| other == path) => (
                None,
                Cow::Borrowed(pending.expect("checked pending source").1),
            ),
            Some(FileContent::Source(path)) => {
                let (text, entry) =
                    read_template(&repository.join(path), repository, &manifest.files).map_err(
                        |error| match error {
                            Error::Invalid(message) => {
                                Error::Invalid(format!("Generated file {:?}: {message}", file.id))
                            }
                            other => other,
                        },
                    )?;
                (Some(entry), Cow::Owned(text))
            }
            Some(FileContent::Template(text)) => (None, Cow::Borrowed(text)),
            None => {
                return Err(Error::Invalid(
                    "Template needs a source or an inline template.".into(),
                ));
            }
        };
        let template = compile(&file.id, &text)?;
        let local = local_inputs::load(host, repository_id, file)?;
        let (context, resolved_inputs) = inputs::resolve(file, host, &local)?;
        let rendered = match template.render(&context) {
            Ok(rendered) => rendered,
            Err(error) if error.issue == Issue::MissingInput => {
                let setup = missing_jinja_inputs(file, host, &template, &resolved_inputs, error)?;
                return Ok((Err(setup), source));
            }
            Err(error) => return Err(renderer_error(error)),
        };
        Ok((
            Ok(Self {
                id: file.id.clone(),
                source: source.as_ref().map(|entry| entry.path.clone()),
                destination_status: destination_status(&destination),
                destination,
                inputs: file.inputs.clone(),
                resolved_inputs,
                rendered,
                permissions: file.permissions.clone(),
                drift_status: None,
            }),
            source,
        ))
    }

    fn drift_status(
        &self,
        host: &HostContext,
        local: &LocalConfig,
        repository: &Path,
        manifest: &Manifest,
    ) -> DriftStatus {
        if !matches!(pending_update(host), Ok(None)) {
            return DriftStatus::Unverifiable;
        }
        let path = &self.destination;
        let Ok(handle) = deploy::destination_handle(host, local, path) else {
            return DriftStatus::Unsafe;
        };
        let receipt = local
            .repositories
            .iter()
            .find(|(_, record)| record.root == repository);
        let stamp = match receipt {
            Some((id, _)) => {
                match record::Slot::new(host, id, &self.id, path).and_then(|slot| slot.load()) {
                    Ok(stamp) => stamp,
                    Err(_) => return DriftStatus::Unverifiable,
                }
            }
            None => None,
        };
        let stat = if handle.missing {
            Err(Errno::NOENT)
        } else {
            fs::statat(
                &handle.directory,
                &handle.name,
                fs::AtFlags::SYMLINK_NOFOLLOW,
            )
        };
        let mode = Mode::declared(self.permissions.as_deref());
        if overlaps_secret_target(host, repository, manifest, path, stat.as_ref().ok()) {
            return DriftStatus::Unsafe;
        }
        match stat {
            Err(Errno::NOENT) if handle.missing => DriftStatus::MissingParent,
            Err(Errno::NOENT) => match stamp {
                Some(_) if mode.permits_update() => DriftStatus::LocallyDeleted,
                None if mode.permits_deployment() => DriftStatus::Missing,
                _ => DriftStatus::Unsafe,
            },
            Ok(stat) => match stamp {
                Some(record) => {
                    let drift = record.deployed.observe(
                        path,
                        &handle,
                        &stat,
                        &record::Stamp::new(self.rendered.as_bytes(), mode),
                    );
                    if UpdateAction::for_drift(drift).is_some() && !mode.permits_update() {
                        DriftStatus::Unsafe
                    } else {
                        drift
                    }
                }
                None if record::owned_regular(
                    &stat,
                    &observation::Fingerprint::from_stat(&stat),
                ) =>
                {
                    DriftStatus::UnrecordedExisting
                }
                _ => DriftStatus::Unsafe,
            },
            Err(_) => DriftStatus::Unverifiable,
        }
    }
}

fn overlaps_secret_target(
    host: &HostContext,
    repository: &Path,
    manifest: &Manifest,
    path: &Path,
    stat: Option<&fs::Stat>,
) -> bool {
    let fp = stat.map(observation::Fingerprint::from_stat);
    crate::secrets::protection::targets(host, repository, manifest).any(|secret| {
        paths_overlap(&secret, path)
            || fp.as_ref().is_some_and(|fp| {
                observation::inspect(&secret, false)
                    .ok()
                    .and_then(|e| e.fingerprint)
                    .is_some_and(|other| fp.device == other.device && fp.inode == other.inode)
            })
    })
}

fn find_file<'a>(manifest: &'a Manifest, id: &str) -> Result<&'a ManagedFile> {
    manifest
        .files
        .iter()
        .find(|file| file.id == id)
        .ok_or_else(|| Error::Invalid("No file with that ID in dort.toml.".into()))
}

fn read_template(
    source: &Path,
    repository: &Path,
    files: &[ManagedFile],
) -> Result<(String, Entry)> {
    let mut template = inspect_template(source)?;
    check_secret_sources(&template, repository, files)?;
    let expected = template
        .fingerprint
        .as_ref()
        .expect("validated template fingerprint");
    let unavailable = || {
        Error::Invalid(
            "Template source changed or could not be read safely. Check the source and retry."
                .into(),
        )
    };
    let handle = observation::parent_handle(source).map_err(|_| unavailable())?;
    if !observation::same_parent_identity_and_access(&handle.parents, &template.parents) {
        return Err(unavailable());
    }
    let bytes = observation::read_checked_bounded(&handle, source, expected, TEMPLATE_LIMIT as u64)
        .map_err(|_| unavailable())?;
    if observation::inspect(source, false)
        .ok()
        .is_none_or(|after| {
            after.fingerprint.as_ref() != Some(expected)
                || !observation::same_parent_identity_and_access(&after.parents, &template.parents)
        })
    {
        return Err(unavailable());
    }
    template.sha256 = Some(crate::journal::digest(&bytes));
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::Invalid("Template source must be UTF-8 text.".into()))?;
    Ok((text, template))
}

pub(crate) fn input_issues(file: &ManagedFile) -> impl Iterator<Item = String> {
    let mut issues = Vec::new();
    if file.mode != FileMode::Template {
        for (present, message) in [
            (!file.inputs.is_empty(), "inputs require template mode"),
            (
                file.local_inputs.is_some(),
                "local_inputs requires template mode",
            ),
        ] {
            if present {
                issues.push(format!("{}: {message}", file.id));
            }
        }
        return issues.into_iter();
    }
    if let Some(names) = &file.local_inputs {
        if names.iter().any(|name| !template::is_input_name(name)) {
            issues.push(format!("{}: invalid local input name; use letters, digits and underscores, starting with a letter or underscore", file.id));
        }
        if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
            issues.push(format!("{}: list each local input once", file.id));
        }
    }
    for (name, value) in &file.inputs {
        if !template::is_input_name(name) {
            issues.push(format!("{}: invalid input name; use letters, digits and underscores, starting with a letter or underscore", file.id));
        } else if value.len() > VALUE_LIMIT {
            issues.push(format!("{}: input {name} exceeds 16 KiB", file.id));
        }
    }
    if issues.is_empty()
        && let Err(error) = validate_declaration(file)
    {
        issues.push(error.to_string());
    }
    issues.into_iter()
}

fn validate_declaration(file: &ManagedFile) -> Result<()> {
    if let Some(text) = &file.template {
        compile(&file.id, text)?;
    }
    let mut context = inputs::manifest_context(file);
    if let Some(names) = &file.local_inputs {
        let declarations = names
            .iter()
            .map(|name| (name.clone(), Input::Text(String::new())))
            .collect();
        context.insert("local".into(), Input::Map(declarations));
    }
    template::validate_context(&file.id, &context).map_err(renderer_error)
}

fn inspect_template(path: &Path) -> Result<Entry> {
    if observation::sensitive_path(path) {
        return Err(Error::Invalid(
            "Template source is in a sensitive path. Use a non-sensitive source in the repository."
                .into(),
        ));
    }
    let entry = observation::inspect(path, false).map_err(|_| {
        Error::Invalid("Cannot inspect template source safely. Check its path in dort.toml.".into())
    })?;
    if entry.kind == Kind::Missing {
        return Err(Error::Invalid(
            "Template source is missing. Restore the source file or check which source the mapping uses.".into(),
        ));
    }
    let expected = entry
        .fingerprint
        .as_ref()
        .filter(|f| {
            entry.kind == Kind::Regular
                && f.links == 1
                && f.uid == rustix::process::geteuid().as_raw()
        })
        .ok_or_else(|| {
            Error::Invalid("Template source must be an owned regular file without links.".into())
        })?;
    if expected.mode & 0o7000 != 0 {
        return Err(Error::Invalid(
            "Template source has special permission bits. Use an ordinary file.".into(),
        ));
    }
    if expected.size < 0 || expected.size as u64 > TEMPLATE_LIMIT as u64 {
        return Err(Error::Invalid("Template source exceeds 64 KiB.".into()));
    }
    Ok(entry)
}

fn check_secret_sources(template: &Entry, repository: &Path, files: &[ManagedFile]) -> Result<()> {
    let paths = files
        .iter()
        .filter(|file| file.mode == FileMode::Secret)
        .flat_map(ManagedFile::source_paths);
    for path in paths {
        let path = repository.join(path);
        let overlaps = || {
            Error::Invalid(
                "Template source overlaps a declared secret source. Use a separate source file."
                    .into(),
            )
        };
        if paths_overlap(&path, &template.path) {
            return Err(overlaps());
        }
        let cannot_rule_out_alias = || {
            Error::Invalid(
                "Cannot rule out a secret source alias. Use secret source paths without symlinks."
                    .into(),
            )
        };
        let entry = observation::inspect(&path, false).map_err(|_| cannot_rule_out_alias())?;
        if entry.kind == Kind::Symlink {
            return Err(cannot_rule_out_alias());
        }
        if let Some(secret) = entry.fingerprint {
            let same_file = |other: &observation::Fingerprint| {
                other.device == secret.device && other.inode == secret.inode
            };
            if template.fingerprint.as_ref().is_some_and(same_file)
                || template
                    .parents
                    .iter()
                    .any(|parent| same_file(&parent.fingerprint))
            {
                return Err(overlaps());
            }
        }
    }
    Ok(())
}

fn destination_status(path: &Path) -> DestinationStatus {
    match observation::inspect(path, false) {
        Ok(entry) if !entry.sensitive => match entry.kind {
            Kind::Missing => DestinationStatus::Missing,
            Kind::Regular
                if entry.fingerprint.is_some_and(|f| {
                    f.links == 1
                        && f.uid == rustix::process::geteuid().as_raw()
                        && f.mode & 0o7000 == 0
                }) =>
            {
                DestinationStatus::Existing
            }
            _ => DestinationStatus::Blocked,
        },
        _ => DestinationStatus::Blocked,
    }
}

/// Discover possible input references without resolving any values or reading the host.
/// Names are qualified, such as `inputs.theme`, `host.os` and `local.editor`.
pub fn input_names_for(id: &str, text: &str) -> Result<BTreeSet<String>> {
    Ok(compile(id, text)?.input_names().clone())
}

fn compile(id: &str, text: &str) -> Result<Template> {
    Template::compile(id, text).map_err(renderer_error)
}

fn missing_jinja_inputs(
    file: &ManagedFile,
    host: &HostContext,
    template: &Template,
    resolved: &ResolvedInputs,
    error: TemplateError,
) -> Result<LocalInputSetup> {
    let declared: BTreeSet<_> = file
        .local_inputs
        .iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let mut unset = Vec::new();
    let mut undeclared = Vec::new();
    let mut missing = Vec::new();
    let mut unreadable_host = Vec::new();
    let mut other = false;
    for name in template
        .input_names()
        .iter()
        .filter(|name| !resolved.contains_key(resolved_name(name).as_ref()))
    {
        match name.split_once('.') {
            Some(("local", key)) if declared.contains(key) => unset.push(key.to_owned()),
            Some(("local", key)) => undeclared.push(key),
            Some(("inputs", key)) => missing.push(key.to_owned()),
            Some(("host", key)) => match inputs::unreadable(host, key) {
                Some(reason) => unreadable_host.push(reason.to_string()),
                None => other = true,
            },
            Some(_) => other = true,
            None => missing.push(name.clone()),
        }
    }
    let mut message = error.to_string();
    let unreadable = !unreadable_host.is_empty();
    for reason in unreadable_host {
        message.push(' ');
        message.push_str(&reason);
    }
    if other || (unset.is_empty() && undeclared.is_empty() && missing.is_empty() && !unreadable) {
        message.push_str(" Check the names the template uses.");
    }
    if !missing.is_empty() {
        message.push_str(&format!(
            " These template inputs have no values: {}. Set them in the generated file editor or remove the references from the template.",
            missing.join(", ")
        ));
    }
    if !undeclared.is_empty() {
        message.push_str(&format!(
            " These local inputs are not declared: {}. Add them in the generated file editor.",
            undeclared.join(", ")
        ));
    }
    if unset.is_empty() {
        return Err(Error::Invalid(message));
    }
    message.push_str(&format!(
        " These local inputs have no values on this computer: {}. Set them in Local inputs in Files / Generated, or run `dort files set-local-input {:?} <name> <value>`. Then preview again.",
        unset.join(", "),
        file.id
    ));
    Ok(LocalInputSetup {
        names: unset,
        guidance: message,
    })
}

/// A bare name reads the same value as `inputs.name`.
fn resolved_name(name: &str) -> Cow<'_, str> {
    if name.contains('.') {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(format!("inputs.{name}"))
    }
}

fn renderer_error(error: TemplateError) -> Error {
    let mut message = error.to_string();
    if error.issue == Issue::MissingInput {
        message.push_str(" Set the template inputs in the generated file editor.");
    }
    Error::Invalid(message)
}

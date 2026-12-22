use crate::{
    Error, Manifest, Result,
    adoption::{parent_identity, same, transaction_id},
    context::HostContext,
    error::io_error,
    generated, journal,
    local::{LocalConfig, repository_state_path},
    manifest::valid_target,
    model::{FileMode, ManagedFile, SecretEntry},
    observation::{self, Entry},
    platform::Platform,
    secrets,
    state::{PrivateDir, WriterLock},
};
use rustix::{fs, process};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value, value};
mod repair;
use repair::verify_repair_scope;
pub use repair::{RepairDraft, RepairPreview};

#[derive(Debug, Clone)]
pub struct Profile {
    pub name: String,
    pub default: bool,
    pub macos: bool,
    pub linux: bool,
}

impl Profile {
    pub fn from_declaration(profiles: &crate::profiles::Profiles, name: String) -> Self {
        let platform_default = |platform| {
            profiles
                .platform
                .get(&platform)
                .is_some_and(|names| names.contains(&name))
        };
        Self {
            default: profiles.default.contains(&name),
            macos: platform_default(Platform::Macos),
            linux: platform_default(Platform::Linux),
            name,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Change {
    Profile {
        old: Option<String>,
        new: Option<Profile>,
    },
    RenameProfile {
        old: String,
        new: String,
    },
    File(Box<FileChange>),
    Script(Box<ScriptChange>),
    AddSecret(SecretEntry),
    RemoveSecret {
        id: String,
    },
    /// Remove one generated file mapping from dort.toml.
    DeleteFile {
        id: String,
    },
}

#[derive(Debug, Clone)]
pub struct ScriptChange {
    pub before: Option<crate::scripts::Declaration>,
    pub after: Option<crate::scripts::Declaration>,
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub mapping: ManagedFile,
    pub before: Option<ManagedFile>,
}

/// One generated mapping that leaves dort.toml. Its files and record stay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRemoval {
    pub id: String,
    /// Home file the mapping deploys. It stays in place.
    pub destination: PathBuf,
    /// Repository template file, when the mapping renders one.
    pub template: Option<PathBuf>,
}

/// What a file mapping uses to reach Home: a link source, template text in dort.toml
/// or a template file in the repository.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Content {
    Link,
    Inline,
    File,
}

impl Content {
    fn of(file: &ManagedFile) -> Option<Self> {
        Some(match file.mode {
            FileMode::Link => Self::Link,
            FileMode::Template if file.template.is_some() => Self::Inline,
            FileMode::Template => Self::File,
            FileMode::Secret => return None,
        })
    }

    /// Generated mappings render; link mappings point at an existing source file.
    fn renders(self) -> bool {
        !matches!(self, Self::Link)
    }
}

struct SecretAddition {
    entry: SecretEntry,
    destination: PathBuf,
}

pub struct Preview {
    repository: PathBuf,
    backup_root: PathBuf,
    repair_git: Option<Entry>,
    config: Entry,
    manifest: Entry,
    watched_target: Option<Entry>,
    /// Template file read for the rendered output. Approval compares it again.
    watched_source: Option<Entry>,
    secret: Option<SecretAddition>,
    original: Vec<u8>,
    replacement: String,
    description: String,
    generated: Option<generated::DeclarationPreview>,
    removal: Option<FileRemoval>,
}

pub struct Approval(Preview);

fn invalid(reason: impl Into<String>) -> Error {
    Error::Invalid(reason.into())
}

fn list(table: &mut Table, key: &str, old: Option<&str>, new: Option<&str>) {
    if let Some(array) = table.get_mut(key).and_then(Item::as_array_mut) {
        if let Some(old) = old {
            array.retain(|item| item.as_str() != Some(old));
        }
        if let Some(new) = new
            && !array.iter().any(|item| item.as_str() == Some(new))
        {
            array.push(new);
        }
    } else if let Some(new) = new {
        let mut array = Array::new();
        array.push(new);
        table.insert(key, value(array));
    }
}

fn edit_profile(doc: &mut DocumentMut, old: Option<&str>, new: Option<&Profile>) -> Result<()> {
    if !doc.contains_key("profiles") {
        doc["profiles"] = Item::Table(Table::new());
    }
    let profiles = &mut doc["profiles"];
    let profiles = profiles
        .as_table_like_mut()
        .ok_or_else(|| invalid("Read the profile list again."))?;
    let name = new.map(|profile| profile.name.as_str());
    let mut defs = Table::new();
    for key in ["available", "default"] {
        if let Some(item) = profiles.remove(key) {
            defs.insert(key, item);
        }
    }
    list(&mut defs, "available", old, name);
    list(
        &mut defs,
        "default",
        old,
        new.filter(|p| p.default).map(|p| p.name.as_str()),
    );
    for (key, item) in defs {
        profiles.insert(&key, item);
    }
    let mut platform = Table::new();
    if let Some(item) = profiles.remove("platform") {
        match item {
            Item::Table(table) => platform = table,
            Item::Value(Value::InlineTable(table)) => platform = table.into_table(),
            _ => return Err(invalid("Read the platform profile list again.")),
        }
    }
    list(
        &mut platform,
        "macos",
        old,
        new.filter(|p| p.macos).map(|p| p.name.as_str()),
    );
    list(
        &mut platform,
        "linux",
        old,
        new.filter(|p| p.linux).map(|p| p.name.as_str()),
    );
    if !platform.is_empty() {
        profiles.insert("platform", Item::Table(platform));
    }
    if let (Some(old), Some(name)) = (old, name)
        && old != name
    {
        for section in ["files", "tools", "scripts"] {
            if let Some(tables) = doc.get_mut(section).and_then(Item::as_array_of_tables_mut) {
                for table in tables.iter_mut() {
                    if let Some(names) = table.get_mut("profiles").and_then(Item::as_array_mut) {
                        for item in names.iter_mut().filter(|item| item.as_str() == Some(old)) {
                            let decor = item.decor().clone();
                            *item = Value::from(name);
                            *item.decor_mut() = decor;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn edit_file(doc: &mut DocumentMut, manifest: &Manifest, file: &ManagedFile) -> Result<()> {
    let fields: DocumentMut = toml::to_string(file)
        .map_err(|_| invalid("Cannot encode this file mapping."))?
        .parse()
        .map_err(|_| invalid("Cannot save this file mapping."))?;
    if let Some((index, before)) = manifest
        .files
        .iter()
        .enumerate()
        .find(|(_, entry)| entry.id == file.id)
    {
        let existing = doc["files"]
            .as_array_of_tables_mut()
            .and_then(|files| files.get_mut(index))
            .ok_or_else(|| invalid("Use an array of file tables to edit this mapping."))?;
        if let Some((legacy, template)) = existing.remove_entry("recipe") {
            let mut key = toml_edit::Key::new("template");
            *key.leaf_decor_mut() = legacy.leaf_decor().clone();
            existing.insert_formatted(&key, template);
        }
        for (key, changed) in [
            ("source", before.source != file.source),
            ("template", before.template != file.template),
            ("mode", before.mode != file.mode),
            ("permissions", before.permissions != file.permissions),
            ("inputs", before.inputs != file.inputs),
            ("local_inputs", before.local_inputs != file.local_inputs),
            ("target", before.target != file.target),
            ("profiles", before.profiles != file.profiles),
            ("requires", before.requires != file.requires),
            ("overrides", before.overrides != file.overrides),
        ] {
            if changed && let Some(field) = fields.get(key) {
                let mut field = field
                    .clone()
                    .into_value()
                    .map_err(|_| invalid("Could not prepare the file mapping."))?;
                if key == "template"
                    && let Some(previous) = existing.get_mut(key).and_then(Item::as_value_mut)
                {
                    *field.decor_mut() = previous.decor().clone();
                    *previous = field;
                } else {
                    existing.insert(key, Item::Value(field));
                }
            } else if changed {
                existing.remove(key);
            }
        }
    } else {
        if !doc.contains_key("files") {
            doc["files"] = Item::ArrayOfTables(toml_edit::ArrayOfTables::new());
        }
        let mut mapping = Table::new();
        for (key, field) in fields.into_table() {
            let field = field
                .into_value()
                .map_err(|_| invalid("Could not prepare the file mapping."))?;
            mapping.insert(&key, Item::Value(field));
        }
        doc["files"]
            .as_array_of_tables_mut()
            .ok_or_else(|| invalid("Use an array of file tables to add a mapping."))?
            .push(mapping);
    }
    Ok(())
}

fn add_secret(doc: &mut DocumentMut, id: &str, target: &str) -> Result<()> {
    if !doc.contains_key("secrets") {
        doc["secrets"] = Item::ArrayOfTables(ArrayOfTables::new());
    }
    let entries = &mut doc["secrets"];
    if let Some(tables) = entries.as_array_of_tables_mut() {
        let mut entry = Table::new();
        entry.insert("id", value(id));
        entry.insert("target", value(target));
        tables.push(entry);
    } else if let Some(array) = entries.as_array_mut() {
        let mut entry = InlineTable::new();
        entry.insert("id", Value::from(id));
        entry.insert("target", Value::from(target));
        array.push(entry);
    } else {
        return Err(invalid("Could not read the secret list in dort.toml."));
    }
    Ok(())
}

fn remove_file(doc: &mut DocumentMut, index: usize) -> Result<()> {
    let files = doc
        .get_mut("files")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or_else(|| invalid("Use an array of file tables to delete this mapping."))?;
    if index >= files.len() {
        return Err(invalid(
            "That mapping no longer exists. Refresh and select it again.",
        ));
    }
    files.remove(index);
    Ok(())
}

fn same_entry(before: &Entry, after: &Entry) -> bool {
    same(before, after, true)
        && before.parents.len() == after.parents.len()
        && before
            .parents
            .iter()
            .zip(&after.parents)
            .all(|(a, b)| a.path == b.path && parent_identity(&a.fingerprint, &b.fingerprint))
}

impl Preview {
    pub fn prepare(host: &HostContext, repository: &Path, change: &Change) -> Result<Self> {
        Self::prepare_with_source(host, repository, change, None)
    }

    /// `pending` supplies a template file's text before the file exists, so one
    /// request can create a template file and its mapping together.
    pub(crate) fn prepare_with_source(
        host: &HostContext,
        repository: &Path,
        change: &Change,
        pending: Option<(&Path, &str)>,
    ) -> Result<Self> {
        let (local, config) = LocalConfig::load_bound(host)?;
        let repository_id = local
            .repository_id(repository)
            .ok_or_else(|| invalid("Choose a registered repository."))?;
        let path = repository.join("dort.toml");
        let (manifest, entry) = observation::read_manifest(&path)?;
        let original = crate::adoption::checked_bytes(&entry)?;
        let text =
            std::str::from_utf8(&original).map_err(|_| invalid("Manifest must be UTF-8."))?;
        let mut doc = text.parse::<DocumentMut>().map_err(|error| {
            invalid(crate::error::parse_message(crate::error::line_at(
                text,
                error.span(),
            )))
        })?;
        let mut watched_target = None;
        let mut generated_id = None;
        let mut removal = None;
        let mut added_secret = None;
        let portable;
        let change = match change {
            Change::File(edit)
                if edit.mapping.target.is_absolute()
                    && edit.before.as_ref() != Some(&edit.mapping) =>
            {
                let mut edit = edit.clone();
                edit.mapping.target = host.portable_target(&edit.mapping.target, repository)?;
                portable = Change::File(edit);
                &portable
            }
            other => other,
        };
        let description = match change {
            Change::Profile { .. } | Change::RenameProfile { .. } => {
                let renamed;
                let (old, new) = match change {
                    Change::Profile { old, new } => (old.as_deref(), new.as_ref()),
                    Change::RenameProfile { old, new } => {
                        if old == new {
                            return Err(invalid("Enter a different profile name."));
                        }
                        renamed = Profile {
                            name: new.clone(),
                            ..Profile::from_declaration(&manifest.profiles, old.clone())
                        };
                        (Some(old.as_str()), Some(&renamed))
                    }
                    _ => unreachable!(),
                };
                let names = manifest.profiles.known();
                if old.is_none() && new.is_none()
                    || old == Some("base")
                    || new.is_some_and(|p| p.name == "base")
                {
                    return Err(invalid("Base is always on and cannot be changed."));
                }
                if old.is_some_and(|name| !names.contains(name)) {
                    return Err(invalid("Select an existing profile."));
                }
                if new.is_some_and(|p| Some(p.name.as_str()) != old && names.contains(&p.name)) {
                    return Err(invalid("That profile already exists."));
                }
                if let Some(name) = old.filter(|name| new.is_none_or(|next| next.name != *name)) {
                    if local.active_profiles.iter().any(|p| p == name) {
                        return Err(invalid(
                            "Clear the old profile from legacy local settings first.",
                        ));
                    }
                    if new.is_none() {
                        let used_by: BTreeSet<_> = manifest
                            .files
                            .iter()
                            .map(|f| (&f.id, &f.profiles))
                            .chain(manifest.tools.iter().map(|t| (&t.id, &t.profiles)))
                            .chain(manifest.scripts.iter().map(|s| (&s.id, &s.profiles)))
                            .filter(|(_, profiles)| profiles.iter().any(|p| p == name))
                            .map(|(id, _)| id.as_str())
                            .collect();
                        if !used_by.is_empty() {
                            return Err(invalid(format!(
                                "Change the profile on these files and tools first: {}.",
                                used_by.into_iter().collect::<Vec<_>>().join(", ")
                            )));
                        }
                    }
                }
                edit_profile(&mut doc, old, new)?;
                (match (old, new) {
                    (None, Some(p)) => format!("Create profile {:?}.", p.name),
                    (Some(old), Some(p)) if old != p.name => format!(
                        "Rename {old:?} to {:?} in the manifest and its files and tools. Set the saved choice for the new name separately.",
                        p.name
                    ),
                    (Some(old), Some(_)) => {
                        format!("Change the repository and OS defaults for {old:?}.")
                    }
                    (Some(old), None) => format!("Delete profile {old:?}."),
                    _ => unreachable!(),
                }) + &new
                    .map(|p| {
                        format!(
                            "\nRepository default: {}\nmacOS default: {}\nLinux default: {}",
                            p.default, p.macos, p.linux
                        )
                    })
                    .unwrap_or_default()
            }
            Change::File(change) => {
                let FileChange {
                    mapping: file,
                    before,
                } = change.as_ref();
                let content = Content::of(file)
                    .ok_or_else(|| invalid("Choose a link mapping or a template."))?;
                let previous = manifest
                    .files
                    .iter()
                    .find(|existing| existing.id == file.id);
                match (before.is_some(), previous) {
                    (false, Some(_)) => {
                        return Err(invalid(
                            "That file ID already exists. Choose a different ID or edit the saved file.",
                        ));
                    }
                    (true, None) => {
                        return Err(invalid(
                            "That mapping no longer exists. Refresh and select it again.",
                        ));
                    }
                    _ => (),
                }
                if before.as_ref() != previous {
                    return Err(invalid("That mapping changed. Refresh and edit it again."));
                }
                if let Some(previous) = previous {
                    if Content::of(previous) != Some(content) {
                        return Err(invalid("Keep the existing file mode and source type."));
                    }
                    if content.renders() {
                        if previous.profiles != file.profiles
                            || previous.requires != file.requires
                            || previous.permissions != file.permissions
                        {
                            return Err(invalid(
                                "Keep the saved profiles, required tools, and permissions.",
                            ));
                        }
                    } else {
                        let source = |m: &ManagedFile| -> Result<PathBuf> {
                            let path = m
                                .source_for(host.platform)
                                .ok_or_else(|| invalid("Enter a repository source."))?;
                            Ok(repository.join(path))
                        };
                        let target = host.target_path(&previous.target, Some(repository))?;
                        let previous_source = source(previous)?;
                        if target != host.target_path(&file.target, Some(repository))?
                            || previous_source != source(file)?
                        {
                            let before = observation::inspect(&target, false)?;
                            if observation::link_path(&before).as_ref() == Some(&previous_source) {
                                return Err(invalid(
                                    "Keep the current managed file before changing its source or destination. Then add the mapping again.",
                                ));
                            }
                            watched_target = Some(before);
                        }
                    }
                }
                if previous != Some(file) {
                    edit_file(&mut doc, &manifest, file)?;
                }
                if content.renders() {
                    generated_id = Some(file.id.as_str());
                    let mut description = format!("Save generated file {:?}.", file.id);
                    if content == Content::File {
                        description.push_str(&format!(
                            "\nTemplate file: {:?}\nDort writes dort.toml only. The template file and Home file stay as they are.",
                            file.source_for(host.platform).unwrap_or(Path::new(""))
                        ));
                    }
                    if file.local_inputs.is_some()
                        || previous.is_some_and(|mapping| mapping.local_inputs.is_some())
                    {
                        let names = file.local_inputs.as_deref().unwrap_or_default();
                        description.push_str(&format!(
                            "\nHome destination: {:?}\nDeclared local inputs: {}",
                            file.target,
                            if names.is_empty() {
                                "None".into()
                            } else {
                                names.join(", ")
                            },
                        ));
                    }
                    description
                } else {
                    let override_path = |p: Platform| {
                        file.overrides
                            .get(&p)
                            .map_or_else(|| "Use source".into(), |p| format!("{p:?}"))
                    };
                    format!(
                        "Save file mapping {:?}.\nSource: {:?}\nHome destination: {:?}\nProfiles: {}\nRequires: {}\nmacOS source: {}\nLinux source: {}",
                        file.id,
                        file.source
                            .as_deref()
                            .ok_or_else(|| invalid("Enter a repository source."))?,
                        file.target,
                        file.profiles.join(", "),
                        if file.requires.is_empty() {
                            "None".into()
                        } else {
                            file.requires.join(", ")
                        },
                        override_path(Platform::Macos),
                        override_path(Platform::Linux)
                    )
                }
            }
            Change::Script(change) => {
                let ScriptChange { before, after } = change.as_ref();
                let id = before
                    .as_ref()
                    .or(after.as_ref())
                    .ok_or_else(|| invalid("Choose a script."))?
                    .id
                    .as_str();
                let index = manifest.scripts.iter().position(|s| s.id == id);
                if index.map(|i| &manifest.scripts[i]) != before.as_ref()
                    || after.as_ref().is_some_and(|s| s.id != id)
                {
                    return Err(invalid(
                        "Script declaration changed. Refresh and try again.",
                    ));
                }
                if let Some(script) = after {
                    crate::scripts::validate_source(repository, script)?;
                    let serialized = toml::to_string(script)
                        .map_err(|_| invalid("Could not encode script declaration."))?;
                    let table = serialized
                        .parse::<DocumentMut>()
                        .map_err(|_| invalid("Could not prepare script declaration."))?
                        .as_table()
                        .clone();
                    if doc.get("scripts").is_none()
                        || doc
                            .get("scripts")
                            .and_then(Item::as_array)
                            .is_some_and(Array::is_empty)
                    {
                        doc["scripts"] = Item::ArrayOfTables(ArrayOfTables::new());
                    }
                    let entries = doc["scripts"]
                        .as_array_of_tables_mut()
                        .ok_or_else(|| invalid("Use [[scripts]] tables."))?;
                    if let Some(index) = index {
                        *entries
                            .get_mut(index)
                            .ok_or_else(|| invalid("Script no longer exists."))? = table;
                    } else {
                        entries.push(table);
                    }
                    format!("Save script declaration {id:?}.\n{}", serialized)
                } else {
                    let entries = doc["scripts"]
                        .as_array_of_tables_mut()
                        .ok_or_else(|| invalid("Use [[scripts]] tables."))?;
                    entries.remove(index.ok_or_else(|| invalid("Script not found."))?);
                    format!(
                        "Remove script {id:?} from dort.toml. Its source and effects stay in place."
                    )
                }
            }
            Change::AddSecret(secret) => {
                if !valid_target(&secret.target) {
                    return Err(invalid(
                        "Enter a file path under Home, such as ~/.config/app/token. Do not use . or .. components.",
                    ));
                }
                let path = host.target_path(&secret.target, Some(repository))?;
                let relative = path.strip_prefix(&host.home).expect("target is under Home");
                let target = Path::new("~").join(relative);
                let portable = target
                    .to_str()
                    .ok_or_else(|| invalid("Enter a UTF-8 file path."))?;
                add_secret(&mut doc, &secret.id, portable)?;
                let description = format!(
                    "Add secret {:?}.\nLocal file: {portable:?}\nSave the name and path only.",
                    secret.id
                );
                added_secret = Some(SecretAddition {
                    entry: SecretEntry {
                        id: secret.id.clone(),
                        target,
                    },
                    destination: path,
                });
                description
            }
            Change::RemoveSecret { id } => {
                let index = manifest
                    .secrets
                    .iter()
                    .position(|entry| &entry.id == id)
                    .ok_or_else(|| invalid("Secret not found. Refresh and select it again."))?;
                let entries = doc
                    .get_mut("secrets")
                    .ok_or_else(|| invalid("Could not read the secret list in dort.toml."))?;
                if let Some(tables) = entries.as_array_of_tables_mut() {
                    tables.remove(index);
                } else if let Some(array) = entries.as_array_mut() {
                    array.remove(index);
                } else {
                    return Err(invalid("Could not read the secret list in dort.toml."));
                }
                format!("Remove secret {id:?} from dort.toml.")
            }
            Change::DeleteFile { id } => {
                let index = manifest
                    .files
                    .iter()
                    .position(|file| &file.id == id)
                    .ok_or_else(|| {
                        invalid("That mapping no longer exists. Refresh and select it again.")
                    })?;
                let mapping = &manifest.files[index];
                if mapping.mode != FileMode::Template {
                    return Err(invalid(
                        "Delete generated file removes mode = \"template\" mappings only.",
                    ));
                }
                remove_file(&mut doc, index)?;
                let template = mapping
                    .template
                    .is_none()
                    .then(|| mapping.source_for(host.platform).map(Path::to_owned))
                    .flatten();
                let facts = FileRemoval {
                    id: id.clone(),
                    destination: host
                        .target_path(&mapping.target, Some(repository))
                        .unwrap_or_else(|_| mapping.target.clone()),
                    template,
                };
                let mut description = format!(
                    "Delete generated file mapping {:?}.\nDeployed file: {:?}",
                    id, facts.destination
                );
                if let Some(template) = &facts.template {
                    description.push_str(&format!("\nTemplate file: {template:?}"));
                }
                description.push_str(
                    "\nThe mapping leaves dort.toml. The Home file and the template file stay in place.\nThe deployment record keeps this file, so adding the same mapping again finds it.",
                );
                removal = Some(facts);
                description
            }
        };
        let replacement = if matches!(change, Change::File(change) if change.before.as_ref() == Some(&change.mapping))
        {
            text.to_owned()
        } else {
            doc.to_string()
        };
        let parsed = Manifest::parse(&replacement).map_err(|error| match error {
            Error::Parse(error) => invalid(format!(
                "{} Dort could not prepare this change to dort.toml. No changes were made. If it happens again, report it as a Dort bug.",
                crate::error::parse_location(error.line)
            )),
            error => error,
        })?;
        crate::pins::guard_manifest(host, repository, &parsed)?;
        parsed.validate_file_targets(host, &parsed.profiles.known(), Some(repository), None)?;
        if let Some(secret) = &added_secret {
            secrets::validate_destination(host, repository, &secret.destination)?;
        }
        let (generated, watched_source) = match generated_id {
            Some(id) => {
                let (preview, source) = generated::Preview::from_manifest(
                    host,
                    repository,
                    Some(repository_id),
                    &parsed,
                    id,
                    pending,
                )?;
                (
                    Some(preview),
                    source.map(|mut entry| {
                        entry.sha256 = None;
                        entry
                    }),
                )
            }
            None => (None, None),
        };
        Ok(Self {
            generated,
            removal,
            repository: repository.to_owned(),
            backup_root: repository_state_path(host, repository_id)?.join("manifest-edits"),
            repair_git: None,
            config,
            manifest: entry,
            watched_target,
            watched_source,
            secret: added_secret,
            original,
            replacement,
            description,
        })
    }

    /// Review a mapping rewritten by converting a link mapping into a generated
    /// file. The mode, source and permissions change together.
    pub(crate) fn prepare_converted(
        host: &HostContext,
        repository: &Path,
        file: &ManagedFile,
    ) -> Result<Self> {
        let (local, config) = LocalConfig::load_bound(host)?;
        let repository_id = local
            .repository_id(repository)
            .ok_or_else(|| invalid("Choose a registered repository."))?;
        let path = repository.join("dort.toml");
        let (manifest, entry) = observation::read_manifest(&path)?;
        let original = crate::adoption::checked_bytes(&entry)?;
        let text =
            std::str::from_utf8(&original).map_err(|_| invalid("Manifest must be UTF-8."))?;
        let before = manifest
            .files
            .iter()
            .find(|current| current.id == file.id)
            .ok_or_else(|| {
                invalid("That mapping no longer exists. Refresh and select it again.")
            })?;
        if before.mode != FileMode::Link {
            return Err(invalid(
                "That mapping is no longer a link mapping. Refresh and review the conversion again.",
            ));
        }
        let mut doc = text.parse::<DocumentMut>().map_err(|error| {
            invalid(crate::error::parse_message(crate::error::line_at(
                text,
                error.span(),
            )))
        })?;
        edit_file(&mut doc, &manifest, file)?;
        let replacement = doc.to_string();
        let parsed = Manifest::parse(&replacement).map_err(|error| match error {
            Error::Parse(error) => invalid(format!(
                "{} Dort could not prepare this change to dort.toml. No changes were made. If it happens again, report it as a Dort bug.",
                crate::error::parse_location(error.line)
            )),
            error => error,
        })?;
        crate::pins::guard_manifest(host, repository, &parsed)?;
        parsed.validate_file_targets(host, &parsed.profiles.known(), Some(repository), None)?;
        let (generated, watched_source) = generated::Preview::from_manifest(
            host,
            repository,
            Some(repository_id),
            &parsed,
            &file.id,
            None,
        )?;
        let generated = generated.map_err(|setup| invalid(setup.guidance()))?;
        Ok(Self {
            generated: Some(Ok(generated)),
            removal: None,
            repository: repository.to_owned(),
            backup_root: repository_state_path(host, repository_id)?.join("manifest-edits"),
            repair_git: None,
            config,
            manifest: entry,
            watched_target: None,
            secret: None,
            watched_source: watched_source.map(|mut entry| {
                entry.sha256 = None;
                entry
            }),
            original,
            replacement,
            description: format!(
                "Convert {:?} to a generated file.\nTemplate file: {:?}\nPermissions: {}",
                file.id,
                file.source.as_deref().unwrap_or(Path::new("")),
                file.permissions.as_deref().unwrap_or("")
            ),
        })
    }

    pub fn generated(&self) -> Option<&generated::Preview> {
        self.generated.as_ref()?.as_ref().ok()
    }

    pub fn local_input_setup(&self) -> Option<&generated::LocalInputSetup> {
        self.generated.as_ref()?.as_ref().err()
    }

    /// The generated mapping this approval removes from dort.toml.
    pub fn removal(&self) -> Option<&FileRemoval> {
        self.removal.as_ref()
    }

    pub fn added_secret(&self) -> Option<&SecretEntry> {
        self.secret.as_ref().map(|secret| &secret.entry)
    }

    pub fn unchanged(&self) -> bool {
        self.original == self.replacement.as_bytes()
    }

    pub fn human(&self) -> String {
        let mut review = format!(
            "Repository: {:?}\n\n{}\n\nUpdate dort.toml only. Home files and packages stay in place. The previous manifest is backed up privately.",
            self.repository, self.description
        );
        if let Some(setup) = self.local_input_setup() {
            review.push_str("\n\nNo rendered preview yet. Save the declaration only, then open Local inputs on this file in Generated.\n");
            review.push_str(setup.guidance());
        }
        review
    }

    pub fn approve(self) -> Approval {
        Approval(self)
    }
}

impl Approval {
    pub fn execute(self, host: &HostContext) -> Result<Option<PathBuf>> {
        self.execute_with_progress(host, |_| {})
    }

    pub fn execute_with_progress(
        self,
        host: &HostContext,
        mut progress: impl FnMut(&'static str),
    ) -> Result<Option<PathBuf>> {
        let lock = WriterLock::acquire(host)?;
        lock.check_context(host)?;
        progress("Checking operation history");
        journal::ensure_writable(host)?;
        let standalone = self.0.repair_git.is_none();
        progress("Saving dort.toml");
        let backup = self.execute_locked(host)?;
        if standalone && backup.is_some() {
            progress("Checking saved backups");
            crate::backups::retention::after_write(host, &lock);
        }
        Ok(backup)
    }

    /// Commit the reviewed manifest under a writer lock the caller already holds.
    pub(crate) fn execute_locked(self, host: &HostContext) -> Result<Option<PathBuf>> {
        let p = self.0;
        let path = &p.manifest.path;
        crate::history::repository(&p.repository);
        crate::history::affected(crate::history::Item::Path(path.clone()));
        let compare = || -> Result<()> {
            let config = match &p.repair_git {
                Some(git) => verify_repair_scope(host, &p.repository, git)?,
                None => LocalConfig::load_bound(host)?.1,
            };
            if !same_entry(&p.config, &config) {
                return Err(invalid("Repository settings changed. Review again."));
            }
            let (_, current) = observation::read_manifest_bytes(path)?;
            if !same_entry(&p.manifest, &current) {
                return Err(invalid("Manifest changed. Review again."));
            }
            if let Some(secret) = &p.secret {
                let destination = host.target_path(&secret.entry.target, Some(&p.repository))?;
                if destination != secret.destination {
                    return Err(invalid("Home folder changed. Review again."));
                }
                secrets::validate_destination(host, &p.repository, &destination)?;
            }
            if let Some(before) = &p.watched_target
                && !same_entry(before, &observation::inspect(&before.path, false)?)
            {
                return Err(invalid("The Home destination changed. Review again."));
            }
            if let Some(source) = &p.watched_source {
                let current = observation::inspect(&source.path, false).map_err(|_| {
                    invalid("Cannot read the template file. Review the generated file again.")
                })?;
                if !same_entry(source, &current) {
                    return Err(invalid(
                        "The template file changed. Review the generated file again.",
                    ));
                }
            }
            Ok(())
        };
        compare()?;
        crate::pins::guard_manifest(host, &p.repository, &Manifest::parse(&p.replacement)?)?;
        if p.original == p.replacement.as_bytes() {
            crate::history::unchanged();
            return Ok(None);
        }
        let handle = observation::parent_handle(path)?;
        let fingerprint = p.manifest.fingerprint.as_ref().filter(|f| f.links == 1 && f.uid == process::geteuid().as_raw() && f.mode & 0o7000 == 0)
            .ok_or_else(|| invalid("The manifest must be an owned regular file without hard links or special permissions."))?;
        let parent = fs::fstat(&handle.directory)
            .map_err(|e| io_error("inspect manifest parent", path, e))?;
        if !observation::trusted_folder(&observation::Fingerprint::from_stat(&parent), true, false)
        {
            return Err(invalid(
                "The repository folder must be owned and not writable by others.",
            ));
        }
        let backup_path = p.backup_root.join(transaction_id());
        let backup = PrivateDir::open(&backup_path, true)?.expect("created backup directory");
        let device = fs::fstat(&backup.file)
            .map_err(|e| io_error("inspect backup device", &backup_path, e))?
            .st_dev;
        if fingerprint.device != device as u64 {
            return Err(invalid(
                "Manifest and Dort state must be on the same filesystem.",
            ));
        }
        let work = crate::backups::work::Work::slot(&backup_path);
        work.reserve(host)?;
        backup.create_backup("before.toml", &p.original)?;
        crate::backups::record_saved_copy(
            host,
            crate::backups::Kind::Manifest,
            &backup_path.join("before.toml"),
            if p.repair_git.is_some() {
                "Manifest repaired".into()
            } else {
                path.display().to_string()
            },
        );
        backup.create("replacement.toml", p.replacement.as_bytes())?;
        let file = std::fs::File::from(
            fs::openat(
                &backup.file,
                "replacement.toml",
                fs::OFlags::RDONLY | fs::OFlags::NOFOLLOW,
                fs::Mode::empty(),
            )
            .map_err(|e| io_error("open replacement", &backup_path, e))?,
        );
        fs::fchown(&file, None, Some(process::Gid::from_raw(fingerprint.gid)))
            .map_err(|e| io_error("preserve manifest group", path, e))?;
        fs::fchmod(
            &file,
            fs::Mode::from_bits_truncate((fingerprint.mode & 0o777) as _),
        )
        .map_err(|e| io_error("preserve manifest permissions", path, e))?;
        file.sync_all()
            .map_err(|e| io_error("sync replacement", path, e))?;
        compare()?;
        if handle.parents.len() != p.manifest.parents.len()
            || !handle
                .parents
                .iter()
                .zip(&p.manifest.parents)
                .all(|(a, b)| a.path == b.path && parent_identity(&a.fingerprint, &b.fingerprint))
        {
            return Err(invalid("Repository folder changed. Review again."));
        }
        fs::renameat_with(
            &backup.file,
            "replacement.toml",
            &handle.directory,
            &handle.name,
            fs::RenameFlags::EXCHANGE,
        )
        .map_err(|e| io_error("replace manifest", path, e))?;
        crate::history::effect();
        fs::renameat(
            &backup.file,
            "replacement.toml",
            &backup.file,
            "previous-entry.toml",
        )
        .map_err(|e| io_error("keep previous manifest", &backup_path, e))?;
        handle
            .directory
            .sync_all()
            .map_err(|e| io_error("sync manifest folder", path, e))?;
        backup.sync()?;
        let _ = work.finish(host);
        Ok(Some(backup_path.join("before.toml")))
    }
}

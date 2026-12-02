use super::presentation::inline;
use dort_core::{
    Error, Result,
    secrets::{
        self, PreparedSecretDeployment, PreparedSecretEdit, SecretOperation, SecretResult,
        SecretReview,
    },
};
use std::{
    fs::File,
    io,
    path::Path,
    process::{Command, Stdio},
};

pub enum Prepared {
    Edit(Box<PreparedSecretEdit>),
    Deploy(Box<PreparedSecretDeployment>),
}

fn path(path: &Path) -> String {
    inline(&path.display().to_string())
}

impl Prepared {
    pub fn review(&self) -> &SecretReview {
        match self {
            Self::Edit(edit) => edit.review(),
            Self::Deploy(deploy) => deploy.review(),
        }
    }

    pub fn label(&self) -> &'static str {
        match self.review().operation {
            SecretOperation::Edit | SecretOperation::Import => "Save encrypted secret",
            SecretOperation::Deploy => "Deploy secret",
        }
    }

    pub fn approve(self) -> Approval {
        match self {
            Self::Edit(edit) => Approval::Edit(Box::new(edit.approve())),
            Self::Deploy(deploy) => Approval::Deploy(Box::new(deploy.approve())),
        }
    }
}

pub enum Approval {
    Edit(Box<secrets::SecretEditApproval>),
    Deploy(Box<secrets::SecretDeploymentApproval>),
}

impl Approval {
    pub fn execute(self) -> Result<SecretResult> {
        match self {
            Self::Edit(edit) => edit.execute(),
            Self::Deploy(deploy) => deploy.execute(),
        }
    }
}

pub const EDITOR_NOTICE: &str =
    "Use a trusted terminal editor with swap, backups and history turned off.";

pub fn editor() -> Result<Command> {
    let selected = [std::env::var_os("VISUAL"), std::env::var_os("EDITOR")]
        .into_iter()
        .flatten()
        .find(|value| value.to_str().is_none_or(|value| !value.trim().is_empty()));
    let Some(selected) = selected else {
        return Err(Error::Invalid(
            "Set VISUAL or EDITOR to a trusted terminal editor first.".into(),
        ));
    };
    let args = selected
        .to_str()
        .and_then(shlex::split)
        .filter(|args| args.first().is_some_and(|program| !program.is_empty()))
        .ok_or_else(|| {
            Error::Invalid("Check the command and quotes in VISUAL or EDITOR.".into())
        })?;
    let mut command = Command::new(&args[0]);
    command.args(&args[1..]);
    Ok(command)
}

pub fn attach_tty(command: &mut Command, tty: &File) -> io::Result<()> {
    command
        .stdin(Stdio::from(tty.try_clone()?))
        .stdout(Stdio::from(tty.try_clone()?))
        .stderr(Stdio::from(tty.try_clone()?));
    Ok(())
}

pub fn review(prepared: &Prepared) -> String {
    let review = prepared.review();
    if let Some(source) = &review.source {
        return format!(
            "Import existing file: {}\nLocal file (unchanged): {}\nCreate encrypted file: {}\nEncrypted file mode: {}\nContents hidden.\n",
            inline(&review.id),
            path(source),
            path(&review.destination),
            review.permissions,
        );
    }
    format!(
        "{}: {}\nAction: {}\nEncrypted file: {}\nLocal file: {}\nFile mode: {}\nEncrypted backup: {}\nContents hidden.\n",
        prepared.label(),
        inline(&review.id),
        review.action.label(),
        path(&review.ciphertext),
        path(&review.destination),
        review.permissions,
        if review.encrypted_backup {
            "Saved before replacement"
        } else {
            "None needed"
        }
    )
}

pub fn receipt(result: &SecretResult) -> String {
    let mut text = if result.operation == SecretOperation::Import {
        format!(
            "Encrypted copy saved. Local file unchanged.\nEncrypted file: {}",
            path(&result.destination)
        )
    } else {
        format!(
            "{}: {}",
            match result.action {
                secrets::SecretAction::Create => "Created",
                secrets::SecretAction::Replace => "Replaced",
                secrets::SecretAction::UpdatePermissions => "Made private",
                secrets::SecretAction::Unchanged => "Unchanged",
            },
            path(&result.destination)
        )
    };
    if let Some(backup) = &result.backup {
        text.push_str(&format!("\nEncrypted backup: {}", path(backup)));
    }
    if !result.directory_synced {
        text.push_str("\nDort could not sync the folder. Check the file before continuing.");
    }
    text
}

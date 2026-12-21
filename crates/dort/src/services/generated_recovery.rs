use dort_core::generated::{ArchiveEvidence, ArchiveKind, ArchiveReview};

pub fn archive_label(kind: ArchiveKind) -> &'static str {
    match kind {
        ArchiveKind::Update => "Review update archive",
        ArchiveKind::Conversion => "Review conversion archive",
    }
}

pub fn archive_review(review: &ArchiveReview) -> String {
    let evidence = match &review.evidence {
        Some(ArchiveEvidence::Update(location)) => format!(
            "Recorded destination: {:?}\nRecorded private file: {:?}\nPrivate folder device and inode: {}/{}",
            location.destination, location.artifact, location.stage_device, location.stage_inode,
        ),
        Some(ArchiveEvidence::Conversion(location)) => format!(
            "Recorded destination: {:?}\nTemplate file: {:?}\nOriginal source: {:?}\n\nRecorded steps\n{}",
            location.destination,
            location.template,
            location.source,
            if location.completed.is_empty() {
                "No finished step was recorded.".into()
            } else {
                super::generated_convert::steps(&location.completed)
            },
        ),
        None => "Dort cannot verify this record. Check your home and repository files before continuing.".into(),
    };
    super::presentation::safe(&format!(
        "{}\n\nKeep current files\nDort archives only the pending record. Some changes may already be in place. Check the files before continuing. Dort will no longer offer to finish this operation.\n\n{evidence}\n\nPending record: {:?}\nArchive: {:?}\n\nConfirm with this exact operation ID: {}",
        archive_label(review.kind),
        review.pending,
        review.archive,
        review.operation_id,
    ))
}

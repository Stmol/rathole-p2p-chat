//! Terminal errors must have no source chain. Rust's Result termination
//! prints Debug, including any otherwise hidden anyhow contexts.
use crate::{
    network::chat::ChatStartError,
    storage::{ProfileIssue, account::PendingLink},
};

pub(super) fn cause(error: &anyhow::Error, fallback: &'static str) -> String {
    if let Some(read) = error.downcast_ref::<crate::storage::settings::ReadFailure>() {
        let reason = cause(&read.error, "file unavailable or unsafe");
        return format!("cannot read {}: {reason}", read.document);
    }
    if let Some(issue) = error.downcast_ref::<crate::storage::settings::DocumentIssue>() {
        return issue.report();
    }
    if let Some(issue) = error.downcast_ref::<ProfileIssue>() {
        return match issue {
            ProfileIssue::LegacyRoster | ProfileIssue::OwnerRoster => issue.to_string(),
            ProfileIssue::DuplicateContact(_) => "duplicate contact in contacts.toml. Check the original contact list before retrying".into(),
            ProfileIssue::MissingSettings(_) => "missing config.toml after initialization. Restore verified settings while stopped".into(),
        };
    }
    if error.is::<super::contacts::UnexpectedPermissions>() {
        return super::contacts::UnexpectedPermissions.to_string();
    }
    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        return io.kind().to_string();
    }
    if let Some(error) = error.downcast_ref::<ChatStartError>() {
        return transport(error).to_owned();
    }
    if error.is::<PendingLink>() {
        return PendingLink.to_string();
    }
    if let Some(rusqlite::Error::SqliteFailure(code, _)) = error.downcast_ref::<rusqlite::Error>() {
        return format!("SQLite {:?}", code.code);
    }
    fallback.to_owned()
}

pub(super) fn transport(error: &ChatStartError) -> &'static str {
    match error {
        ChatStartError::Bind(_) => "could not bind the Iroh chat endpoint",
        ChatStartError::Shutdown(_) => "transport cleanup failed",
        ChatStartError::InvalidContact(_) => "invalid stored contact",
        ChatStartError::InvalidPathMode(_) => "invalid path mode",
        ChatStartError::NoEnabledRelay { .. } => "no enabled relay",
        ChatStartError::UnusableRelay { .. } => "unusable relay URL",
    }
}

pub(super) fn failure(
    operation: &'static str,
    fallback: &'static str,
) -> impl FnOnce(anyhow::Error) -> anyhow::Error {
    move |error| anyhow::anyhow!("{operation}: {}", cause(&error, fallback))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_errors_drop_the_entire_chain_including_debug_output() {
        let endpoint = iroh::SecretKey::generate().public().to_string();
        let hidden = format!("{}…{}", &endpoint[..8], &endpoint[56..]);
        let error = anyhow::Error::new(ChatStartError::Bind(endpoint)).context(hidden);
        let public = failure("Start chat", "unexpected error")(error);
        assert_eq!(
            format!("{public:?}"),
            "Start chat: could not bind the Iroh chat endpoint"
        );
    }
}

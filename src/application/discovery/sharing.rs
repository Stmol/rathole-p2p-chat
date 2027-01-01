//! Share the account alone by default. Only explicitly selected hints
//! undergo public DNS checks. Export consumes the preview and requires the
//! current account and selection, independent of search and publication.

use crate::{
    domain::{identity::AccountId, nostr::RelayHint, profile::PublicProfile},
    network::discovery::validate_hint,
};
use anyhow::{Result, ensure};

pub struct SharePreview(PublicProfile);

impl SharePreview {
    pub async fn prepare(account: AccountId, selected: &[RelayHint]) -> Result<Self> {
        Self::prepare_with(account, selected, |hint| async move {
            validate_hint(&hint).await
        })
        .await
    }

    async fn prepare_with<F: Future<Output = Result<()>>>(
        account: AccountId,
        selected: &[RelayHint],
        check: impl Fn(RelayHint) -> F,
    ) -> Result<Self> {
        let preview = PublicProfile::selected(account, selected)?;
        futures_util::future::try_join_all(preview.hints().iter().cloned().map(check)).await?;
        Ok(Self(preview))
    }

    #[cfg(test)]
    pub(in crate::application) async fn fixture(
        account: AccountId,
        selected: &[RelayHint],
    ) -> Result<Self> {
        Self::prepare_with(account, selected, |hint| async move {
            ensure!(
                hint.relay().as_str() == "wss://public.example/",
                "fixture DNS rejected hint"
            );
            Ok(())
        })
        .await
    }

    pub fn profile(&self) -> &PublicProfile {
        &self.0
    }

    pub fn approve(self, account: AccountId, selected: &[RelayHint]) -> Result<String> {
        ensure!(
            self.0.account() == account && self.0.hints() == selected,
            "profile selection changed, review again"
        );
        self.0.encode()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::nostr::NostrPolicy;

    #[tokio::test]
    async fn private_by_default_and_export_is_bound_to_the_exact_preview() {
        let account =
            AccountId::from_public_key(nostr::key::Keys::generate().public_key()).unwrap();
        let bare = SharePreview::prepare(account, &[]).await.unwrap();
        assert_eq!(bare.approve(account, &[]).unwrap(), account.npub());
        let policy = NostrPolicy::shipped();
        let chosen = [RelayHint::parse(policy.rows()[0].relay().as_str()).unwrap()];
        for unsafe_url in [
            "wss://hidden.local",
            "wss://relay.test/token",
            "wss://relay.test/?token=SECRET",
            "wss://SECRET@relay.test",
        ] {
            assert!(RelayHint::parse(unsafe_url).is_err());
        }
        // Exercise export independently of public DNS.
        let preview = PublicProfile::selected(account, &chosen).unwrap();
        assert!(SharePreview(preview.clone()).approve(account, &[]).is_err());
        let approved = SharePreview(preview.clone());
        assert_eq!(approved.profile().hints(), chosen);
        let text = approved.approve(account, &chosen).unwrap();
        assert_eq!(PublicProfile::parse(&text).unwrap(), preview);
    }
}

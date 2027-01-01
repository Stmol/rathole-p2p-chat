//! Index hits live in a single request. A hit can select a filter for a
//! fresh lookup, never a trusted key, a profile cache write or an address.

use super::{
    AccountId, ContactBook, Relay, RelayHint, Request, Search, SearchRelays, Source, Target,
    Timestamp, discovery,
};
use crate::{
    domain::friend::{Candidate, NameQuery},
    network::discovery::{IndexResults, evidence::Evidence},
    storage::sqlite::profiles::metadata::Metadata,
};
use anyhow::{Context, Result, bail};
use nostr::event::EventId;

pub(crate) struct IndexPreview {
    request: Request,
    query: NameQuery,
}

impl IndexPreview {
    pub(crate) fn new(book: &mut ContactBook, query: NameQuery) -> Result<Self> {
        let request = Request::new(book)?;
        Ok(Self { request, query })
    }

    pub(crate) fn options(&self) -> Vec<Relay> {
        self.request
            .index
            .iter()
            .map(RelayHint::relay)
            .chain(self.request.configured.relays())
            .cloned()
            .collect()
    }

    pub(crate) fn approve(self, book: &ContactBook, selected: Vec<Relay>) -> Result<IndexSearch> {
        self.request.check(book)?;
        let relays = SearchRelays::selected(&self.options(), selected)?;
        let index = self
            .request
            .index
            .clone()
            .filter(|hint| relays.relays().contains(hint.relay()));
        Ok(IndexSearch {
            request: self.request,
            query: self.query,
            index,
            relays,
        })
    }
}

pub(crate) struct IndexSearch {
    request: Request,
    query: NameQuery,
    index: Option<RelayHint>,
    relays: SearchRelays,
}

impl IndexSearch {
    pub(crate) async fn run(mut self) -> Result<IndexCompletion> {
        let results = tokio::select! {
            biased;
            _ = self.request.cancelled.changed() => bail!("name search cancelled"),
            result = discovery::search_names(&self.relays, &self.query) => result,
        };
        Ok(IndexCompletion {
            search: self,
            results,
        })
    }
}

pub(crate) struct IndexCompletion {
    search: IndexSearch,
    results: IndexResults,
}

pub(crate) struct Matches {
    request: Request,
    index: Option<RelayHint>,
    entries: Vec<(Candidate, EventId, Timestamp)>,
}

pub(crate) struct IndexReport {
    pub sources: Vec<Source>,
    pub rejected: usize,
    pub matches: Matches,
}

impl IndexCompletion {
    /// Only unique, completed winners reach this boundary. Filter against
    /// local history and both signed name fields before limiting the list.
    pub(crate) fn finish(self, book: &ContactBook) -> Result<IndexReport> {
        let IndexSearch {
            request,
            query,
            index,
            ..
        } = self.search;
        request.check(book)?;
        let IndexResults {
            sources,
            mut rejected,
            profiles,
        } = self.results;
        let needle = regex::RegexBuilder::new(&regex::escape(query.as_str()))
            .case_insensitive(true)
            .build()
            .expect("an escaped bounded name is a valid literal");
        let now = Timestamp::now();
        book.current()?;
        let mut entries = Vec::new();
        for (account, proof) in profiles {
            match matching_name(book, account, &proof, &needle, now) {
                Ok(Some(candidate)) => {
                    entries.push((candidate, proof.event().id, proof.event().created_at));
                    if entries.len() == discovery::NAME_LIMIT {
                        break;
                    }
                }
                Ok(None) => {}
                Err(_) => rejected += 1,
            }
        }
        Ok(IndexReport {
            sources,
            rejected,
            matches: Matches {
                request,
                index,
                entries,
            },
        })
    }
}

fn matching_name(
    book: &ContactBook,
    account: AccountId,
    proof: &Evidence,
    needle: &regex::Regex,
    now: Timestamp,
) -> Result<Option<Candidate>> {
    let snapshot = book.current()?;
    snapshot.discovery.evidence.check_profile(account, proof)?;
    book.check_friend_profile(account, proof, now)?;
    let metadata = Metadata::parse(account, &proof.json())?;
    metadata.ensure_presentable()?;
    if ![metadata.name(), metadata.display_name()]
        .into_iter()
        .flatten()
        .any(|value| needle.is_match(value))
    {
        return Ok(None);
    }
    let name = metadata
        .preferred_name()
        .expect("matched a presentable name")
        .clone();
    Ok(Some(Candidate { account, name }))
}

pub(super) struct Selected {
    pub account: AccountId,
    pub id: EventId,
    pub created_at: Timestamp,
    pub index: Option<RelayHint>,
}

impl Matches {
    pub(crate) fn candidates(&self) -> Vec<Candidate> {
        self.entries
            .iter()
            .map(|(value, ..)| value.clone())
            .collect()
    }

    pub(crate) fn select(self, book: &ContactBook, account: AccountId) -> Result<Search> {
        self.request.check(book)?;
        let (_, id, created_at) = self
            .entries
            .into_iter()
            .find(|(row, ..)| row.account == account)
            .context("unknown search candidate")?;
        self.request.preview(
            book,
            Target::Candidate(Selected {
                account,
                id,
                created_at,
                index: self.index,
            }),
        )
    }
}

//! One conversation per active local identity. The signed primary is not
//! inferred from grant order. Only continuous grants retain routing evidence.

use std::collections::BTreeMap;

use crate::{
    application::contacts::{ContactBook, WriteFailure},
    domain::{
        account_profile::ProfileRole,
        connection::{ContactConnectionState, ContactRecovery, SelectedPath},
        contact::{Alias, ContactId, ContactKind, Grant, GrantId, LocalContact},
        friend::{Address, RefreshResult, RefreshStatus},
        identity::{AccountId, PeerId},
    },
    network::chat::{ChatClient, PeerConnectionEvent},
    storage::sqlite::{Edit, Snapshot},
    tui::{ContactView, DeliveryState, DeviceView},
};

pub(crate) trait ContactRepository {
    fn book(&mut self) -> &mut ContactBook;
    fn has_publication(&self) -> anyhow::Result<bool>;
    fn has_daily_checks(&self) -> anyhow::Result<bool>;
    fn apply(&mut self, edit: Edit) -> Result<(Contacts, Option<anyhow::Error>), WriteFailure>;
}

impl ContactRepository for ContactBook {
    fn book(&mut self) -> &mut ContactBook {
        self
    }
    fn has_publication(&self) -> anyhow::Result<bool> {
        Ok(self.current()?.discovery.has_publication())
    }
    fn has_daily_checks(&self) -> anyhow::Result<bool> {
        let snapshot = self.current()?;
        Ok(!snapshot.profiles.refresh_relays().is_empty()
            && snapshot.grants().any(|(_, grant)| {
                matches!(
                    snapshot
                        .contact(grant.contact)
                        .expect("active contact")
                        .kind,
                    ContactKind::Verified(_)
                )
            }))
    }
    fn apply(&mut self, edit: Edit) -> Result<(Contacts, Option<anyhow::Error>), WriteFailure> {
        let warning = self.write(|db, expected| db.apply(expected, edit))?;
        Ok((
            Contacts::from_snapshot(self.current().map_err(WriteFailure::Stop)?),
            warning,
        ))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Contacts(BTreeMap<ContactId, Conversation>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Conversation {
    local: LocalContact,
    public_name: Option<Alias>,
    refresh: Option<RefreshStatus>,
    address: Option<Address>,
    can_keep_verification: bool,
    primary: PeerId,
    devices: Vec<Destination>,
    preferred: Option<GrantId>,
    rejected: Vec<GrantId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Destination {
    peer_id: PeerId,
    grant: Grant,
    connection_state: ContactConnectionState,
    selected_path: SelectedPath,
    connected_since: Option<std::time::Instant>,
    recovery: ContactRecovery,
}

fn connecting(peer_id: PeerId, grant: Grant) -> Destination {
    Destination {
        grant,
        peer_id,
        connection_state: ContactConnectionState::Connecting,
        selected_path: SelectedPath::unknown(),
        connected_since: None,
        recovery: ContactRecovery::idle(),
    }
}

impl Contacts {
    pub(super) fn set_refresh(&mut self, id: ContactId, result: RefreshResult) {
        let row = self.0.get_mut(&id).expect("active name check");
        row.refresh = Some(RefreshStatus {
            result,
            next: row.refresh.and_then(|status| status.next),
        });
    }

    pub(super) fn reconcile_profiles(&mut self, book: &ContactBook) -> anyhow::Result<()> {
        let snapshot = book.current()?;
        self.replace(Self::from_snapshot(snapshot));
        for (&contact, binding) in &snapshot.discovery.evidence.bindings {
            if book
                .unsafe_profiles
                .get(&binding.account)
                .is_some_and(|at| *at >= binding.proof.event().created_at)
            {
                self.address(
                    contact,
                    Some(Address::Unavailable(binding.name.as_str().to_owned())),
                );
            }
        }
        Ok(())
    }

    pub(super) fn account(&self, id: ContactId) -> Option<AccountId> {
        match self.0.get(&id)?.local.kind {
            ContactKind::Verified(account) => Some(account),
            ContactKind::Device(_) => None,
        }
    }

    pub(super) fn address(&mut self, id: ContactId, address: Option<Address>) {
        self.0.get_mut(&id).expect("active address owner").address = address;
    }

    pub(super) fn verified_address(&mut self, account: AccountId, name: String) {
        let row = self
            .0
            .values_mut()
            .find(|row| row.local.kind == ContactKind::Verified(account))
            .expect("committed address owner");
        row.address = Some(Address::Verified(name));
    }

    pub(crate) fn from_snapshot(snapshot: &Snapshot) -> Self {
        let mut contacts = Self::default();
        for (peer, grant) in snapshot.grants() {
            let local = snapshot
                .contact(grant.contact)
                .expect("verified contact owner");
            contacts
                .0
                .entry(grant.contact)
                .or_insert_with(|| {
                    let primary = match local.kind {
                        ContactKind::Device(ref peer) => peer,
                        ContactKind::Verified(account) => snapshot
                            .approval(account)
                            .expect("verified roster")
                            .primary(),
                    };
                    Conversation {
                        local: local.clone(),
                        refresh: snapshot.profiles.check(grant.contact).map(|check| {
                            RefreshStatus {
                                result: check.result,
                                next: Some(check.next_eligible()),
                            }
                        }),
                        public_name: match local.kind {
                            ContactKind::Device(_) => None,
                            ContactKind::Verified(account) => snapshot
                                .profiles
                                .cached(account)
                                .and_then(|profile| profile.metadata().preferred_name())
                                .cloned(),
                        },
                        can_keep_verification: snapshot.can_keep_verification(grant.contact),
                        address: snapshot
                            .discovery
                            .evidence
                            .bindings
                            .get(&grant.contact)
                            .map(|binding| Address::Unavailable(binding.name.as_str().to_owned())),
                        primary: primary.clone(),
                        devices: Vec::new(),
                        preferred: None,
                        rejected: Vec::new(),
                    }
                })
                .devices
                .push(connecting(peer.clone(), grant));
        }
        contacts
    }

    pub(crate) fn views(&self) -> Vec<ContactView> {
        self.0
            .values()
            .map(|row| {
                let connected = row
                    .devices
                    .iter()
                    .filter(|d| d.connection_state.is_connected());
                let approval = connected.clone().next().is_some()
                    && connected
                        .clone()
                        .all(|d| row.rejected.contains(&d.grant.id));
                let account = self.account(row.local.id);
                let devices = row
                    .devices
                    .iter()
                    .map(|device| DeviceView {
                        grant: device.grant,
                        role: account.map(|_| {
                            if device.peer_id == row.primary {
                                ProfileRole::Primary
                            } else {
                                ProfileRole::Linked
                            }
                        }),
                        connection_state: device.connection_state,
                        selected_path: device.selected_path.clone(),
                        connected_since: device.connected_since,
                        recovery: device.recovery.clone(),
                    })
                    .collect();
                let mut view = ContactView::new(
                    row.local.id,
                    row.local.alias.clone(),
                    account,
                    devices,
                    approval,
                )
                .with_profile(row.public_name.clone(), row.address.clone());
                view.refresh = row.refresh;
                view
            })
            .collect()
    }

    pub(super) fn peers(&self) -> Vec<(PeerId, Grant)> {
        self.0
            .values()
            .flat_map(|row| row.devices.iter().map(|d| (d.peer_id.clone(), d.grant)))
            .collect()
    }
    pub(super) fn contains(&self, id: ContactId) -> bool {
        self.0.contains_key(&id)
    }
    pub(super) async fn check_removal(
        &self,
        client: &ChatClient,
        id: ContactId,
    ) -> Result<(), &'static str> {
        let row = self.0.get(&id).ok_or("Contact was already removed")?;
        if let ContactKind::Device(peer) = &row.local.kind {
            let [device] = row.devices.as_slice() else {
                unreachable!("independent contact must own exactly one device")
            };
            let state = client
                .connection_state(peer, device.grant)
                .await
                .ok_or("Device permission changed")?;
            if !crate::domain::contact::removal_allowed(None, state) {
                return Err("Cannot remove contact while connecting");
            }
        }
        Ok(())
    }

    pub(super) fn verified_device(&self, grant: Grant) -> bool {
        self.0.get(&grant.contact).is_some_and(|row| {
            matches!(row.local.kind, ContactKind::Verified(_))
                && row.devices.iter().any(|d| d.grant == grant)
        })
    }
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
    #[cfg(test)]
    pub(super) fn owner(&self, peer: &PeerId) -> Option<Grant> {
        self.0
            .values()
            .flat_map(|row| &row.devices)
            .find(|d| &d.peer_id == peer)
            .map(|d| d.grant)
    }
    pub(super) fn peer(&self, grant: Grant) -> Option<&PeerId> {
        self.0
            .get(&grant.contact)?
            .devices
            .iter()
            .find(|d| d.grant == grant)
            .map(|d| &d.peer_id)
    }

    pub(super) fn replace(&mut self, mut next: Self) {
        for (id, row) in &mut next.0 {
            let Some(old) = self.0.remove(id) else {
                continue;
            };
            // A one-time result can be newer than the stored daily check.
            // Keep it through unrelated edits, including private alias changes.
            if old.local.kind == row.local.kind
                && old.public_name == row.public_name
                && let Some(status) = old.refresh
                && row.refresh.and_then(|check| check.next) == status.next
            {
                row.refresh = Some(status);
            }
            if let (Some(Address::Verified(previous)), Some(Address::Unavailable(current))) =
                (&old.address, &row.address)
                && previous == current
                && old.local.kind == row.local.kind
                && row.can_keep_verification
            {
                row.address = old.address;
            }
            for device in &mut row.devices {
                if let Some(prior) = old
                    .devices
                    .iter()
                    .find(|d| d.peer_id == device.peer_id && d.grant == device.grant)
                {
                    *device = prior.clone();
                }
            }
            let active = |grant: &GrantId| row.devices.iter().any(|d| d.grant.id == *grant);
            row.preferred = old.preferred.filter(active);
            row.rejected = old.rejected.into_iter().filter(active).collect();
        }
        *self = next;
    }

    pub(super) fn reset_connections(&mut self) {
        for device in self.0.values_mut().flat_map(|row| &mut row.devices) {
            *device = connecting(device.peer_id.clone(), device.grant);
        }
    }

    pub(super) fn observe(&mut self, event: PeerConnectionEvent) -> bool {
        let Some(device) = self.0.get_mut(&event.grant.contact).and_then(|row| {
            row.devices
                .iter_mut()
                .find(|d| d.peer_id == event.peer_id && d.grant == event.grant)
        }) else {
            return false;
        };
        device.connection_state = event.state;
        device.selected_path = event.selected_path;
        // Opaque custom transports have no public address format.
        if matches!(
            device.selected_path.kind,
            crate::domain::connection::SelectedPathKind::Custom
                | crate::domain::connection::SelectedPathKind::Unknown
        ) {
            device.selected_path.remote_address = None;
        }
        device.connected_since = event.connected_since;
        device.recovery = ContactRecovery {
            dial_failures: event.dial_failures,
            next_dial_at: event.next_dial_at,
            last_dial_error: event.last_dial_error.map(str::to_owned),
        };
        true
    }

    pub(super) fn settle(&mut self, peer: &PeerId, grant: Grant, delivery: DeliveryState) {
        if self.peer(grant) != Some(peer) {
            return;
        }
        let row = self.0.get_mut(&grant.contact).expect("active grant");
        match delivery {
            DeliveryState::Delivered => {
                row.preferred = Some(grant.id);
                row.rejected.retain(|id| *id != grant.id);
            }
            DeliveryState::UnknownContact => {
                row.rejected.retain(|id| *id != grant.id);
                row.rejected.push(grant.id);
            }
            DeliveryState::Rejected | DeliveryState::Unconfirmed | DeliveryState::Failed => {}
            DeliveryState::Pending => unreachable!("a completed exchange cannot be pending"),
        }
    }

    pub(super) async fn destination(
        &self,
        client: &ChatClient,
        id: ContactId,
    ) -> Option<(PeerId, Grant)> {
        let row = self.0.get(&id)?;
        let mut connected = Vec::new();
        for device in &row.devices {
            if client.connection_state(&device.peer_id, device.grant).await
                == Some(ContactConnectionState::Connected)
            {
                connected.push(device);
            }
        }
        row.choose(connected)
    }
}

impl Conversation {
    fn choose(&self, connected: Vec<&Destination>) -> Option<(PeerId, Grant)> {
        connected
            .into_iter()
            .min_by_key(|device| {
                let rank = if let Some(position) =
                    self.rejected.iter().position(|id| *id == device.grant.id)
                {
                    3 + position
                } else if self.preferred == Some(device.grant.id) {
                    0
                } else if device.peer_id == self.primary {
                    1
                } else {
                    2
                };
                (rank, &device.peer_id)
            })
            .map(|device| (device.peer_id.clone(), device.grant))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        invitation::test_roster,
        network::identity::peer_id_from_secret,
        storage::{ProfileLock, StorageProfile, account},
    };

    #[test]
    fn recovery_projects_failure_without_opaque_endpoint_data() {
        let peer = peer_id_from_secret(&iroh::SecretKey::generate());
        let grant = super::super::tests::grant();
        let mut contacts = device(peer.clone(), grant);
        assert!(contacts.observe(PeerConnectionEvent {
            grant,
            peer_id: peer.clone(),
            state: ContactConnectionState::Connecting,
            selected_path: SelectedPath::new(
                crate::domain::connection::SelectedPathKind::Custom,
                Some(peer.as_str().to_owned())
            ),
            connected_since: None,
            dial_failures: 2,
            next_dial_at: Some(std::time::Instant::now()),
            last_dial_error: Some("Connection attempt timed out"),
        }));
        let rows = contacts.views();
        let recovery = &rows[0].devices[0].recovery;
        assert!(recovery.is_retrying());
        assert_eq!(recovery.dial_failures, 2);
        assert_eq!(
            recovery.last_dial_error.as_deref(),
            Some("Connection attempt timed out")
        );
        assert!(!format!("{rows:?}").contains(&peer.as_str()[..8]));
    }

    #[test]
    fn signed_role_and_continuous_grants_determine_route_independently_of_labels() {
        let home = tempfile::tempdir().unwrap();
        let lock = ProfileLock::acquire(home.path()).unwrap();
        let (_, mut db) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
        let mut keys = [(); 3].map(|_| iroh::SecretKey::generate());
        keys.sort_by_key(peer_id_from_secret);
        let [low, high, primary] = keys.each_ref().map(peer_id_from_secret);
        let issued = test_roster(
            &nostr::key::Keys::generate(),
            &[&keys[2], &keys[1], &keys[0]],
            &[],
            nostr::types::Timestamp::now().as_secs(),
        );
        let start = db.accept(issued, |_, _| Ok(())).unwrap();
        let independent = peer_id_from_secret(&iroh::SecretKey::generate());
        let mut snapshot = db.apply(&start, Edit::Add(independent.clone())).unwrap();
        let [p, l, h, d] =
            [&primary, &low, &high, &independent].map(|peer| snapshot.owner(peer).unwrap());
        for id in [p.contact, d.contact] {
            snapshot = db
                .apply(
                    &snapshot,
                    Edit::Rename(id, Alias::new("Bob".into()).unwrap()),
                )
                .unwrap();
        }
        let mut contacts = Contacts::from_snapshot(&snapshot);
        let views = contacts.views();
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].label(), views[1].label());
        assert_eq!(views[1].devices[0].role, None);
        for device in &views[0].devices {
            assert_eq!(
                device.role,
                Some(if device.grant == p {
                    ProfileRole::Primary
                } else {
                    ProfileRole::Linked
                })
            );
        }
        let choose = |book: &Contacts, connected: &[Grant]| {
            let row = &book.0[&p.contact];
            row.choose(
                row.devices
                    .iter()
                    .rev()
                    .filter(|d| connected.contains(&d.grant))
                    .collect(),
            )
            .map(|(_, g)| g)
        };
        let all = [h, l, p];
        assert_eq!(choose(&contacts, &[]), None);
        assert_eq!(choose(&contacts, &all), Some(p));
        assert_eq!(choose(&contacts, &[h, l]), Some(l));
        contacts.settle(&high, h, DeliveryState::Delivered);
        assert_eq!(choose(&contacts, &all), Some(h));
        contacts.settle(&high, h, DeliveryState::UnknownContact);
        contacts.settle(&primary, p, DeliveryState::UnknownContact);
        contacts.settle(&low, l, DeliveryState::UnknownContact);
        contacts.reset_connections();
        contacts.replace(Contacts::from_snapshot(&snapshot));
        assert_eq!(choose(&contacts, &[p, l]), Some(p));
        for state in [
            DeliveryState::Failed,
            DeliveryState::Rejected,
            DeliveryState::Unconfirmed,
        ] {
            contacts.settle(&primary, p, state);
        }
        assert_eq!(choose(&contacts, &all), Some(h));
        contacts.settle(&high, h, DeliveryState::UnknownContact);
        assert_eq!(choose(&contacts, &all), Some(p));
        contacts.settle(&low, l, DeliveryState::Delivered);
        assert_eq!(choose(&contacts, &all), Some(l));
        let reduced = db.apply(&snapshot, Edit::Remove(p.id)).unwrap();
        contacts.replace(Contacts::from_snapshot(&reduced));
        assert_eq!(contacts.0[&p.contact].primary, primary);
        assert_eq!(contacts.0[&p.contact].preferred, Some(l.id));
        assert_eq!(contacts.0[&p.contact].rejected, [h.id]);
        assert_eq!(choose(&contacts, &all), Some(l));
    }

    pub(in crate::application::chat_session) fn device(peer: PeerId, grant: Grant) -> Contacts {
        let local = LocalContact {
            id: grant.contact,
            alias: None,
            kind: ContactKind::Device(peer.clone()),
        };
        Contacts(BTreeMap::from([(
            local.id,
            Conversation {
                local,
                public_name: None,
                refresh: None,
                address: None,
                can_keep_verification: false,
                primary: peer.clone(),
                devices: vec![connecting(peer, grant)],
                preferred: None,
                rejected: vec![],
            },
        )]))
    }
}

//! An enrolment request proves consent for one owner and endpoint. It grants
//! no authority until independently approved by the owner.

use super::*;

const VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRequest {
    version: u8,
    owner: String,
    device: Device,
}

pub(crate) struct Request {
    owner: AccountId,
    device: Device,
}

impl Request {
    pub(crate) fn owner(&self) -> AccountId {
        self.owner
    }

    pub(crate) fn create(owner: AccountId, device: &iroh::SecretKey) -> Result<String> {
        Ok(serde_json::to_string(&WireRequest {
            version: VERSION,
            owner: owner.npub(),
            device: Device::sign(owner, device),
        })?)
    }

    pub(crate) fn read(input: impl Read, expected: &PeerId) -> Result<Self> {
        let json = read_document(input)?;
        let request: WireRequest =
            serde_json::from_str(&json).map_err(|_| anyhow!("malformed device request"))?;
        ensure!(
            request.version == VERSION,
            "unsupported device request version {}",
            request.version
        );
        ensure!(
            serde_json::to_string(&request)? == json,
            "noncanonical device request"
        );
        let owner = AccountId::parse_npub(&request.owner)?;
        ensure!(
            request.device.verify(owner)? == *expected,
            "request does not match expected peer"
        );
        Ok(Self {
            owner,
            device: request.device,
        })
    }

    pub(super) fn for_owner(self, owner: AccountId) -> Result<Device> {
        self.verify_owner(owner)?;
        Ok(self.device)
    }

    pub(crate) fn verify_owner(&self, owner: AccountId) -> Result<()> {
        ensure!(
            self.owner == owner,
            "device request signed for another account"
        );
        Ok(())
    }
}

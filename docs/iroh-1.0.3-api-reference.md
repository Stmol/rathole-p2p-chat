# iroh 1.0.3 — citation-backed API & behaviour reference

> **Status: historical snapshot.** The workspace now pins `iroh = "1.2.0"`
> (`noq`/`noq-proto` 1.3.0, `iroh-base`/`iroh-relay` 1.2.0, `iroh-dns` 1.3.0). This
> document was written against 1.0.3 and its `SRC` line numbers refer to that crate.
> It is kept because the analysis behind the transport code was made from it. The
> API surface Rathole uses was verified unchanged across the upgrade, so no claim
> here is known to be wrong for 1.2.0 — only unverified.

Scope: `iroh = "1.0.3"` (the version this document was written against).
Purpose: authoritative input for an architecture/reliability review of the Rathole app.

## How to read the citations

Sources are marked with a tag:

| Tag | Meaning |
| --- | --- |
| `SRC` | **The published crate source, vendored locally by cargo.** This is byte-identical to what crates.io shipped as `iroh-1.0.3` and is the most authoritative source available. Paths are given relative to `/Users/stmol/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. |
| `DOCSRS` | <https://docs.rs/iroh/1.0.3/iroh/> (rendered docs for the same source) |
| `BOOK` | Official book at <https://docs.iroh.computer/> (note: `iroh.computer/docs` 301-redirects here) |
| `GH` | <https://github.com/n0-computer/iroh> (CHANGELOG, PRs, releases) |

Dependency sources consulted alongside iroh (all vendored locally):

- `noq-1.1.0` — the QUIC implementation iroh 1.0.3 uses (sources `Connection`, `ConnectionError`, `SendStream`, `RecvStream`, `PathId`, `PathStats`, `Closed`).
- `noq-proto-1.1.0` — `ConnectionError`, `ConnectError`, `ApplicationClose`, `TransportError`.
- `iroh-base-1.0.3` — `EndpointId`, `EndpointAddr`, `TransportAddr`, `RelayUrl`, `SecretKey`.
- `iroh-relay-1.0.3` — `RelayMode`-adjacent types: `RelayMap`, `RelayConfig`, `RelayQuicConfig`.
- `iroh-dns-1.0.3` — `AddrFilter`, `EndpointData`/`EndpointInfo`.
- `n0-watcher-1.0.0` — the `Watcher` trait re-exported as `iroh::Watcher`.

Everything below was read directly from those sources or from the official book. **Anything I could not verify is explicitly marked `UNVERIFIED` and is collected in [§9](#9-items-in-the-brief-that-do-not-exist-in-103).**

---

## 1. Endpoint creation

### 1.1 Constructors

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:952
pub fn builder(preset: impl Preset) -> Builder

// SRC: iroh-1.0.3/src/endpoint.rs:957
pub async fn bind(preset: impl Preset) -> Result<Self, BindError>
```

There is **no `Endpoint::bind_addr()`** and **no `Endpoint::online()` constructor**. `bind_addr` is a *builder* method, and `online()` is an async health-wait on an already-bound endpoint.

```rust
// Canonical client form — DOCSRS https://docs.rs/iroh/1.0.3/iroh/ (crate docs example)
let ep = Endpoint::bind(presets::N0).await?;
let conn = ep.connect(addr, b"my-alpn").await?;

// Canonical accept form — you MUST set at least one ALPN to accept.
let ep = Endpoint::builder(presets::N0)
    .alpns(vec![b"my-alpn".to_vec()])
    .bind()
    .await?;
let conn = ep.accept().await.context("no incoming connection")?.await?;
```

`Endpoint` is `Clone` + `Debug` + `Send` + `Sync` (`SRC: iroh-1.0.3/src/endpoint.rs:897`). The docs recommend **one instance per application**: "It is recommended to only create a single instance per application. This ensures all the connections made share the same peer-to-peer connections to other iroh endpoints, while still remaining independent connections." (`SRC: iroh-1.0.3/src/endpoint.rs:861-864`, `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.Endpoint.html>)

### 1.2 Presets — `iroh::endpoint::presets`

Trait: `pub trait Preset { fn apply(self, builder: Builder) -> Builder; }` (`SRC: iroh-1.0.3/src/endpoint/presets.rs:21`)

| Preset | What it sets | Source |
| --- | --- | --- |
| `Empty` | Nothing at all. `Endpoint::bind(presets::Empty)` **always fails** — mandatory options unset. Use only with `Endpoint::builder(presets::Empty)` when you set everything yourself. | `presets.rs:26-43` |
| `Minimal` | **Only** the mandatory option: `crypto_provider` (ring if `tls-ring`, else aws-lc-rs if `tls-aws-lc-rs`; ring preferred when both). **No relay, no address lookup.** Gated on the `with_crypto_provider` cfg (i.e. needs `tls-ring` or `tls-aws-lc-rs`). | `presets.rs:45-79` |
| `N0` | `Minimal` + `PkarrPublisher::n0_dns()` + `PkarrResolver::n0_dns()` + (non-wasm only) `DnsAddressLookup::n0_dns()` + `relay_mode(default_relay_mode())`. | `presets.rs:81-140` |
| `N0DisableRelay` | `N0` + `.relay_mode(RelayMode::Disabled)`. Address lookup still publishes — but now publishes IP addresses rather than relay URLs. | `presets.rs:142-184` |

Verbatim on `Minimal`: *"At the moment the only mandatory option to set on the endpoint builder is `Builder::crypto_provider`."* (`presets.rs:47-50`)

Verbatim on `N0`: *"This is equivalent to adding a `PkarrPublisher`, a `PkarrResolver`, and (outside browsers) a `DnsAddressLookup`, all configured to use the n0.computer dns server."* and *"The default address lookup service publishes to and resolves from the n0.computer dns server `iroh.link`."* (`presets.rs:95-101`)

> **Version-specific gotcha:** the `PkarrResolver` was only added to the `N0` preset in **1.0.3** ("Add pkarr resolver to n0 preset", PR #4412, `GH` CHANGELOG 1.0.3). In 1.0.0–1.0.2 the `N0` preset published via pkarr-HTTP and resolved only via DNS TXT.

**Relay-only vs direct-only vs full:**

```rust
// Full: relay + DNS/pkarr discovery (recommended default)
Endpoint::builder(presets::N0).bind().await?

// Relay-only: keep the relay transport, drop discovery entirely.
// Callers must supply a relay URL in the EndpointAddr.
Endpoint::builder(presets::N0)
    .clear_address_lookup()
    .bind().await?

// Direct-only (no relays at all): peers must know direct socket addrs.
Endpoint::builder(presets::N0DisableRelay).bind().await?
// equivalently: .relay_mode(RelayMode::Disabled)

// No relays and no discovery: direct addresses only, must be supplied by the caller.
Endpoint::builder(presets::Minimal).bind().await?
```

### 1.3 `Builder` — the full method surface

All in `iroh-1.0.3/src/endpoint.rs` (line numbers given):

```rust
Builder::new(preset: impl Preset) -> Self              // :- (via Endpoint::builder)
Builder::preset(self, preset: impl Preset) -> Self
Builder::empty() -> Self
async Builder::bind(self) -> Result<Endpoint, BindError>          // :225

// Binding / sockets (non-wasm only)
Builder::bind_addr<A: ToSocketAddr>(self, addr: A) -> Result<Self, InvalidSocketAddr>  // :363
Builder::bind_addr_with_opts<A: ToSocketAddr>(self, addr: A, opts: BindOpts)
    -> Result<Self, InvalidSocketAddr>                            // :443
Builder::clear_ip_transports(self) -> Self                        // :503
Builder::clear_relay_transports(self) -> Self                     // :510

// Identity / protocol
Builder::secret_key(self, secret_key: SecretKey) -> Self          // :524
Builder::alpns(self, alpn_protocols: Vec<Vec<u8>>) -> Self        // :535

// Relays
Builder::relay_mode(self, relay_mode: RelayMode) -> Self          // :557

// Address lookup
Builder::clear_address_lookup(self) -> Self                       // :585
Builder::address_lookup(self, address_lookup: impl AddressLookupBuilder) -> Self  // :605
Builder::addr_filter(self, filter: AddrFilter) -> Self            // :-
Builder::user_data_for_address_lookup(self, user_data: UserData) -> Self

// Networking extras
Builder::external_addr(self, addr: SocketAddr) -> Self
Builder::transport_config(self, transport_config: QuicTransportConfig) -> Self  // :669
Builder::dns_resolver(self, dns_resolver: DnsResolver) -> Self
Builder::proxy_url(self, url: Url) -> Self
Builder::proxy_from_env(self) -> Self
Builder::ca_tls_config(self, ca_tls_config: CaTlsConfig) -> Self
Builder::ca_roots_config(self, ca_roots_config: CaTlsConfig) -> Self   // deprecated alias
Builder::keylog(self, keylog: bool) -> Self
Builder::max_tls_tickets(self, n: usize) -> Self
Builder::crypto_provider(self, Arc<rustls::crypto::CryptoProvider>) -> Self
Builder::hooks(self, impl EndpointHooks + 'static) -> Self        // :776
Builder::portmapper_config(self, PortmapperConfig) -> Self
Builder::net_report_config(self, NetReportConfig) -> Self
Builder::add_custom_transport(self, Arc<dyn CustomTransport>) -> Self  // feature-gated
Builder::path_selector(self, Arc<dyn PathSelector>) -> Self       // unstable-custom-transports only, :840
```

`BindOpts`: `set_prefix_len(u8)`, `prefix_len()`, `set_is_required(bool)`, `is_required()`, `set_is_default_route(bool)`, `is_default_route()` (`SRC: iroh-1.0.3/src/endpoint/bind.rs:53-121`). `bind_addr` defaults: the builder is pre-configured with `0.0.0.0` (IPv4, always) and `[::]` (IPv6, allowed to fail).

`BindError` variants (`SRC: iroh-1.0.3/src/socket.rs:847`): `Sockets { source: io::Error }`, `CreateQuicEndpoint { io::Error }`, `CreateNetmonMonitor { AnyError }`, `InvalidTransportConfig`, `InvalidCaRootConfig { io::Error }`, `AddressLookup { source: AddressLookupBuilderError }`, `InvalidCryptoProvider`, `TlsConfigError { source: TlsConfigError }`.

### 1.4 `Endpoint::online()` — exact semantics

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:1358 (doc) / fn at ~1387
pub async fn online(&self)          // <-- returns (), NOT Result<()>
```

> **`online()` returns `()`, not a `Result`.** The book's DNS page shows `endpoint.online().await?`, which does not compile against 1.0.3. Mark that snippet as inaccurate (`BOOK` <https://docs.iroh.computer/connecting/dns-address-lookup>).

Documented behaviour (`SRC: iroh-1.0.3/src/endpoint.rs:1358-1385`):

- "waits for the endpoint to be considered 'online'… at least one relay server has completed its connection handshake (i.e. the endpoint is registered and reachable via that relay). Merely selecting a relay URL is not sufficient."
- **"If no relays are configured, this will pend forever."**
- **"This has no timeout"** — wrap in your own. The docs recommend a timeout close to `iroh::NET_REPORT_TIMEOUT` so at least one net report has been attempted.
- "The online method does not interact with `AddressLookup` services."
- "If you're writing an app that's designed to work without a WAN connection, defer any calls to `online` as long as possible, or avoid calling `online` entirely."

`iroh::NET_REPORT_TIMEOUT` is a public constant (`DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/constant.NET_REPORT_TIMEOUT.html>); the internal value is `Duration::from_secs(10)` (`SRC: iroh-1.0.3/src/defaults.rs:129`).

### 1.5 Other `Endpoint` accessors

```rust
pub fn id(&self) -> EndpointId                                            // :1183
pub fn secret_key(&self) -> &SecretKey                                    // :1175
pub fn addr(&self) -> EndpointAddr                                        // :1186
pub fn watch_addr(&self) -> impl Watcher<Value = EndpointAddr>            // :1273 (non-wasm)
pub async fn online(&self)                                                // :1358
pub fn home_relay_status(&self) -> impl Watcher<Value = Vec<RelayStatus>>  // :1387
pub fn net_report(&self) -> impl Watcher<Value = Option<NetReport>>       // unstable-net-report
pub fn bound_sockets(&self) -> Vec<SocketAddr>                            // non-wasm
pub fn dns_resolver(&self) -> Result<&DnsResolver, EndpointError>
pub fn tls_config(&self) -> &rustls::ClientConfig
pub fn address_lookup(&self) -> Result<&AddressLookupServices, EndpointError>  // :1493
pub fn metrics(&self) -> &EndpointMetrics                                  // feature "metrics"
pub async fn remote_info(&self, endpoint_id: EndpointId) -> Option<RemoteInfo>
pub async fn network_change(&self)
pub fn set_user_data_for_address_lookup(&self, Option<UserData>)
pub fn set_alpns(&self, Vec<Vec<u8>>)
pub async fn insert_relay(&self, RelayUrl, Arc<RelayConfig>) -> Option<Arc<RelayConfig>>
pub async fn remove_relay(&self, &RelayUrl) -> Option<Arc<RelayConfig>>
pub async fn add_external_addr(&self, SocketAddr)
pub async fn remove_external_addr(&self, &SocketAddr) -> bool
pub async fn close(&self)
pub fn is_closed(&self) -> bool
pub fn closed(&self) -> EndpointClosed
pub fn create_server_config_builder(&self, Vec<Vec<u8>>) -> ServerConfigBuilder
```

`Endpoint::close()` (`SRC: iroh-1.0.3/src/endpoint.rs:1652-1713`) closes the QUIC endpoint and socket, closes all live connections with code `0` and empty reason, then best-effort waits for CONNECTION_CLOSE acknowledgement: *"With default parameters and a conservative estimate of round trip time, this call's future should take 3 seconds to resolve in cases of bad connectivity or failed connections."* Documented as *"highly recommended you do wait for this close call to finish"*; otherwise "remote ends will assume connections to have failed even if all application data was transmitted successfully." UDP sockets are only released once all `Endpoint` clones are dropped.

`Endpoint::closed()` returns an `EndpointClosed` future with `run_until(fut)`; closing the endpoint does **not** disconnect watchers, only dropping the last `Endpoint` clone does (`SRC: iroh-1.0.3/src/endpoint.rs:1287-1340`).

### 1.6 `RelayMode`

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:1925
pub enum RelayMode {
    Disabled,          // "Disable relay servers completely. neither listening nor dialing relays"
    Default,           // n0 production relays
    Staging,           // n0 staging relays
    Custom(RelayMap),
}

impl RelayMode {
    pub fn relay_map(&self) -> RelayMap;                      // :1941
    pub fn custom(map: impl IntoIterator<Item = RelayUrl>) -> Self;  // :1963
}

pub fn default_relay_mode() -> RelayMode;                     // :1981 — Staging if env var set, else Default
pub const ENV_FORCE_STAGING_RELAYS: &str = "IROH_FORCE_STAGING_RELAYS";  // :1970
pub fn force_staging_infra() -> bool;                         // :1973
```

All four variants the brief asked about exist, including `Staging`. `RelayMode::Disabled` maps to `RelayMap::empty()`.

Default relay hosts (`SRC: iroh-1.0.3/src/defaults.rs:27-33`): production `use1-1.relay.n0.iroh.link.`, `usw1-1.relay.n0.iroh.link.`, `euc1-1.relay.n0.iroh.link.`, `aps1-1.relay.n0.iroh.link.`; staging `use1-1.staging-relay.n0.iroh.link.`, `euc1-1.staging-relay.n0.iroh.link.` (no AP staging node — `defaults.rs:86`). Note the trailing dots: `RelayUrl` docs encourage *fully-qualified DNS names ending in `.`* (`SRC: iroh-base-1.0.3/src/relay_url.rs:14-17`).

Source URLs: `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/endpoint/enum.RelayMode.html>, `BOOK` <https://docs.iroh.computer/connecting/creating-endpoint>.

---

## 2. Address lookup (what the brief calls "discovery")

> **Rename:** the module is `iroh::address_lookup`. `iroh::discovery` and `discovery_n0()` **do not exist in 1.0.3** — I grepped the whole crate for `discovery_n0`, `pub mod discovery` and `fn discovery` and found nothing. The rename landed as *"chore!: rename `Discovery` to `AddressLookup`"* (PR #3853, `GH`).

### 2.1 Traits

```rust
// SRC: iroh-1.0.3/src/address_lookup.rs:333
pub trait AddressLookup: std::fmt::Debug + Send + Sync + 'static {
    fn publish(&self, _data: &EndpointData) {}                                  // fire-and-forget
    fn resolve(&self, _endpoint_id: EndpointId)
        -> Option<BoxStream<Result<Item, Error>>> { None }                       // drop stream => cancel work
}

// SRC: iroh-1.0.3/src/address_lookup.rs:142
pub trait AddressLookupBuilder: Send + Sync + std::fmt::Debug + 'static {
    fn into_address_lookup(self, endpoint: &Endpoint)
        -> Result<impl AddressLookup, AddressLookupBuilderError>;
}
// Blanket impl: every T: AddressLookup is also an AddressLookupBuilder (address_lookup.rs:192).
```

Module-level contract (`SRC: iroh-1.0.3/src/address_lookup.rs:1-94`):

- "To connect to an iroh endpoint an `EndpointAddr` is needed, which may contain a `RelayUrl` or one or more *direct addresses* in addition to the `EndpointId`."
- "Since there is a conversion from `EndpointId` to `EndpointAddr`, you can also connect directly with a `EndpointId`." (i.e. `ep.connect(endpoint_id, alpn)`)
- "Each address lookup service receives the full set of transport addresses when publishing, but may only publish a subset of them based on its own constraints."
- mDNS and Mainline-DHT lookups are **no longer in the iroh crate**: `iroh-mdns-address-lookup` and `iroh-mainline-address-lookup` (`address_lookup.rs:46-51`, and `GH` 1.0.0-rc.0 "Sometimes things have to move out").

### 2.2 Built-in services and defaults

```rust
// DNS TXT lookups — non-wasm only
// SRC: iroh-1.0.3/src/address_lookup/dns.rs
DnsAddressLookup::builder(origin_domain: String) -> DnsAddressLookupBuilder   // :78
DnsAddressLookup::n0_dns() -> DnsAddressLookupBuilder                          // :92  (origin dns.iroh.link)

// pkarr HTTP publisher + resolver
// SRC: iroh-1.0.3/src/address_lookup/pkarr.rs
PkarrPublisher::builder(pkarr_relay: Url) -> PkarrPublisherBuilder             // :290
PkarrPublisher::n0_dns() -> PkarrPublisherBuilder                              // :343
PkarrPublisherBuilder::{ttl(u32), republish_interval(Duration), dns_resolver, addr_filter, build(SecretKey, ClientConfig)}
PkarrPublisher::update_endpoint_data(&self, &EndpointData)                     // :350 — force a re-publish

PkarrResolver::builder(pkarr_relay: Url) -> PkarrResolverBuilder               // :507
PkarrResolver::n0_dns() -> PkarrResolverBuilder                                // :525

// Out-of-band manual address injection
// SRC: iroh-1.0.3/src/address_lookup/memory.rs
MemoryLookup::new()                                                            // :105
MemoryLookup::with_provenance(&'static str)                                    // :117
MemoryLookup::from_endpoint_info(impl IntoIterator<Item = impl Into<EndpointInfo>>)  // :154
MemoryLookup::set_endpoint_info(..)                                            // :168
MemoryLookup::add_endpoint_info(impl Into<EndpointInfo>)                       // :184
MemoryLookup::get_endpoint_info(EndpointId) -> Option<EndpointInfo>            // :202
MemoryLookup::remove_endpoint_info(EndpointId) -> Option<EndpointInfo>         // :211
```

Constants (`SRC: iroh-1.0.3/src/address_lookup/pkarr.rs`): `N0_DNS_PKARR_RELAY_PROD = "https://dns.iroh.link/pkarr"` (`:127`), `N0_DNS_PKARR_RELAY_STAGING = "https://staging-dns.iroh.link/pkarr"` (`:134`), `DEFAULT_PKARR_TTL = 30` (`:143`), `DEFAULT_REPUBLISH_INTERVAL = 5 min` (`:146`).

**Which addresses get published.** `PkarrPublisherBuilder::new` defaults to `filter: AddrFilter::relay_only()` (`SRC: pkarr.rs:161-170`). So the `N0` preset publishes **only the home relay URL**, not direct IPs. That matches the book: *"By default the `PkarrPublisher` publishes only the home relay URL, not direct IP addresses. To publish addresses as well, set an `AddrFilter` on the builder with `PkarrPublisher::builder(url).addr_filter(AddrFilter::unfiltered())`."* (`BOOK` <https://docs.iroh.computer/connecting/dns-address-lookup>)

```rust
// SRC: iroh-dns-1.0.3/src/endpoint_info.rs:255
AddrFilter::unfiltered()   // pass all through
AddrFilter::relay_only()   // keep only TransportAddr::Relay (the default)
AddrFilter::ip_only()      // keep only non-relay addresses
AddrFilter::new(|&Vec<TransportAddr>| Cow<'_, Vec<TransportAddr>>)  // custom, ordered => can prioritise
```

### 2.3 The wire format (useful for diagnosing "why can't it find me")

`BOOK` <https://docs.iroh.computer/concepts/address-lookup>:

- Query: `_iroh.<z32-endpoint-id>.<origin-domain> TXT`. `<z32-endpoint-id>` is the **z32 encoding of the 32-byte EndpointId, 52 characters**.
- Response TXT values are `key=value` per RFC 1464: `relay=<url>` and `addr=<addr> <addr> ..` (space-separated socket addresses).
- pkarr packets are PUT as signed DNS packets to a pkarr relay; the n0 instance is `iroh-dns-server`. Publishing uses HTTPS PUT.

### 2.4 Registering / resolving

```rust
// Register (address_lookup.rs:467) — AddressLookupServices
let ep = Endpoint::builder(presets::Minimal)
    .addr_filter(AddrFilter::relay_only())
    .address_lookup(PkarrPublisher::n0_dns())
    .address_lookup(address_lookup::DnsAddressLookup::n0_dns())
    .bind().await?;
```

### 2.5 Forcing an address lookup

There is **no `endpoint.lookup(..)` / `resolve(..)` convenience method**. The supported route is the services registry:

```rust
// SRC: iroh-1.0.3/src/address_lookup.rs:553
pub fn resolve(&self, endpoint_id: EndpointId)
    -> impl Stream<Item = Result<Result<Item, Error>, AddressLookupFailed>> + use<>

// usage
let mut stream = ep.address_lookup()?.resolve(remote_id);
while let Some(item) = stream.next().await { /* Ok(Ok(item)) | Ok(Err(per-service error)) */ }
```

Documented stream contract (`address_lookup.rs:533-566`) — this matters for retry logic:

- All services are queried **concurrently**; results are merged.
- Each item arrives as `Ok(Ok(item))` as soon as produced, "allowing the caller to act on the first usable address while slower services are still working."
- Per-service failures arrive **inline as `Ok(Err(error))` and do not terminate the stream**.
- If all services finish with zero items, the stream ends with a single `AddressLookupFailed::NoResults { errors }`; if ≥1 item was yielded, buffered errors are discarded and the stream just ends.
- **If no services are configured**, the stream yields a single `AddressLookupFailed::NoServiceConfigured` then ends.
- **Dropping the stream cancels pending work** in all underlying services.
- To convert back to a dialable address: `Item::to_endpoint_addr()` / `into_endpoint_addr()`, plus `endpoint_id()`, `endpoint_info()`, `provenance()`, `last_updated()`, `user_data()` (`address_lookup.rs:385-438`).

Other "where is it?" helpers: `Endpoint::remote_info(id) -> Option<RemoteInfo>` gives a time-limited snapshot of known addresses (`RemoteInfo::id()`, `addrs() -> impl Iterator<Item = &TransportAddrInfo>`; `TransportAddrInfo::{addr(), into_addr(), usage()}`; `TransportAddrUsage::{Active, Inactive}` — `SRC: iroh-1.0.3/src/socket/remote_map/remote_state/remote_info.rs`). Docs warn: *"When remote endpoints are no longer used, our endpoint will keep information around for a little while, and then drop it."*

### 2.6 What changes when address lookup is disabled

Builder docs, verbatim: *"If no Address Lookup is set, connecting to an endpoint without providing its direct addresses or relay URLs will fail."* (`SRC: iroh-1.0.3/src/endpoint.rs:581-582` and `:601-602`).

Practical consequences with `presets::Minimal` (no lookup) or `clear_address_lookup()`:

1. `ep.connect(remote_id, alpn)` will fail with `ConnectWithOptsError::NoAddress { source: AddressLookupFailed::NoServiceConfigured }` (surfaced as `ConnectError::Connect { .. }`).
2. You must dial with a fully-populated `EndpointAddr` (relay URL and/or direct socket addrs).
3. Your own endpoint stops advertising itself, so *others* can no longer find you by `EndpointId` either.

---

## 3. Connecting

### 3.1 The two connect entry points

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:1052
pub async fn connect(
    &self,
    endpoint_addr: impl Into<EndpointAddr>,
    alpn: &[u8],
) -> Result<Connection, ConnectError>

// SRC: iroh-1.0.3/src/endpoint.rs:1092
pub async fn connect_with_opts(
    &self,
    endpoint_addr: impl Into<EndpointAddr>,
    alpn: &[u8],
    options: ConnectOptions,
) -> Result<Connecting, ConnectWithOptsError>
```

`connect` accepts either an `EndpointAddr` **or** an `EndpointId` (via `impl Into<EndpointAddr>`; `From<EndpointId> for EndpointAddr` at `SRC: iroh-base-1.0.3/src/endpoint_addr.rs:155`).

Documented dial semantics (`SRC: iroh-1.0.3/src/endpoint.rs:1052-1071`):

- "The `EndpointAddr` must contain the `EndpointId` to dial and may also contain a `RelayUrl` and direct addresses. **If direct addresses are provided, they will be used to try and establish a direct connection without involving a relay server.**"
- "If neither a `RelayUrl` or direct addresses are configured in the `EndpointAddr` it may still be possible a connection can be established" — via configured `AddressLookup` services.
- "The remote endpoint must support this `alpn`, otherwise the connection attempt will fail with an error."

### 3.2 `connect_timeout` — DOES NOT EXIST

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:1768
pub struct ConnectOptions {
    transport_config: Option<QuicTransportConfig>,
    additional_alpns: Vec<Vec<u8>>,
}
impl ConnectOptions {
    pub fn new() -> Self;
    pub fn with_transport_config(self, QuicTransportConfig) -> Self;   // :1784
    pub fn with_additional_alpns(self, Vec<Vec<u8>>) -> Self;          // :1809
}
```

**There is no `connect_timeout`, no `timeout`, and no deadline field anywhere in `ConnectOptions`, `Endpoint`, or `noq`.** I grepped `iroh-1.0.3/src`, `noq-1.1.0/src` and `noq-proto-1.1.0/src` for `connect_timeout`: zero hits. Likewise `ConnectError`/`ConnectWithOptsError` have **no `Timeout` variant**. Applications must impose their own deadline:

```rust
use n0_future::time::Duration;   // or tokio::time
let conn = tokio::time::timeout(Duration::from_secs(10), ep.connect(addr, ALPN)).await??;
```

`connect_with_opts` is documented for two things only (`SRC: iroh-1.0.3/src/endpoint.rs:1092-1105`):

1. Getting a `Connecting` you can turn into 0-RTT (`Connecting::into_0rtt`) — *"Please read the documentation for `into_0rtt` carefully to assess security concerns."*
2. Modifying the QUIC transport config per connection — *"changing transport config settings may have adverse effects on establishing and maintaining direct connections… consider this currently as still rather experimental."*

### 3.3 `EndpointAddr`, `EndpointId`, `TransportAddr`

```rust
// SRC: iroh-base-1.0.3/src/endpoint_addr.rs:42
pub struct EndpointAddr {
    pub id: EndpointId,                  // public field
    pub addrs: BTreeSet<TransportAddr>,  // public field
}
impl EndpointAddr {
    pub fn new(id: PublicKey) -> Self;                                     // :96  no addresses
    pub fn from_parts(id: PublicKey, addrs: impl IntoIterator<Item = TransportAddr>) -> Self;  // :104
    pub fn with_relay_url(self, relay_url: RelayUrl) -> Self;              // :112
    pub fn with_ip_addr(self, addr: SocketAddr) -> Self;                   // :118
    pub fn with_addrs(self, addrs: impl IntoIterator<Item = TransportAddr>) -> Self;  // :124
    pub fn is_empty(&self) -> bool;                                        // :132
    pub fn ip_addrs(&self) -> impl Iterator<Item = &SocketAddr>;           // :137
    pub fn relay_urls(&self) -> impl Iterator<Item = &RelayUrl>;           // :147
}
impl From<EndpointId> for EndpointAddr { .. }                              // :155

// SRC: iroh-base-1.0.3/src/endpoint_addr.rs:54
#[non_exhaustive]
pub enum TransportAddr {
    Relay(RelayUrl),
    Ip(SocketAddr),
    Custom(CustomAddr),
}
impl TransportAddr { pub fn is_relay(&self) -> bool; pub fn is_ip(&self) -> bool; pub fn is_custom(&self) -> bool; }

// SRC: iroh-base-1.0.3/src/key.rs:70
pub type EndpointId = PublicKey;   // type alias — the public key IS the id
```

`EndpointId`/`PublicKey` implements `Display` and `FromStr` (z-base-32; `SRC: iroh-base-1.0.3/src/key.rs:221`, `:249`) and has `fmt_short()` — "Convert to a hex string limited to the first 5 bytes for a friendly string representation" (`key.rs:140-142`). `EndpointAddr` has **no `Display` impl** in 1.0.3 — tickets live in the separate `iroh-tickets` crate.

> **`NodeAddr` and `NodeId` do not exist in 1.0.3.** They were renamed: *"`[breaking]` Rename Node to Endpoint in all cases"* (PR #3542, `GH` CHANGELOG 0.94.0). Any code using them is written against 0.x.

### 3.4 `QuicTransportConfig` and iroh's overridden defaults

```rust
// SRC: iroh-1.0.3/src/endpoint/quic.rs:129
pub struct QuicTransportConfig(Arc<noq::TransportConfig>);
impl QuicTransportConfig { pub fn builder() -> QuicTransportConfigBuilder; }
impl Default for QuicTransportConfig  // == QuicTransportConfig::builder().build()

// SRC: iroh-1.0.3/src/endpoint/quic.rs:92
pub struct QuicTransportConfigBuilder(noq::TransportConfig);
```

**Iroh does not use noq's defaults.** `QuicTransportConfigBuilder::new()` (`SRC: quic.rs:151-163`) starts from `noq::TransportConfig::default()` then overrides:

| Setting | iroh 1.0.3 value | Constant / source |
| --- | --- | --- |
| `keep_alive_interval` | `Some(5s)` | `HEARTBEAT_INTERVAL`, `SRC: iroh-1.0.3/src/socket.rs:109` |
| `default_path_keep_alive_interval` | `Some(5s)` | same |
| `default_path_max_idle_timeout` | `Some(15s)` | `PATH_MAX_IDLE_TIMEOUT`, `socket.rs:117` |
| `max_concurrent_multipath_paths` | `8` | `MAX_MULTIPATH_PATHS`, `socket.rs:137` |
| `max_remote_nat_traversal_addresses` | `32` | `MAX_QNT_ADDRESSES`, `socket.rs:145` |
| `server_handshake_migration` | `true` | `quic.rs:161` |
| `max_idle_timeout` | **left at noq's default: `30s`** | documented at `quic.rs:187-193` |

`max_idle_timeout` doc, verbatim: *"Maximum duration of inactivity to accept before timing out the connection. The true idle timeout is the minimum of this and the peer's own max idle timeout. `None` represents an infinite timeout. Defaults to 30 seconds."* — with a warning that an infinite timeout *"can result in permanently hung futures"* (`quic.rs:187-193`).

Relay paths get a longer idle budget than direct paths: `RELAY_PATH_MAX_IDLE_TIMEOUT = 30s` (`socket.rs:129`), documented as *"Set to match the connection-level idle timeout (30s) so the relay path survives as long as the connection itself."*

**Silent clamping / ignoring — important for tuning attempts** (`SRC: quic.rs:472-539`):

- `max_concurrent_multipath_paths(n)` — **values < 9 are ignored** with a warning (`MAX_MULTIPATH_PATHS + 1`; the doc comment says "less than the recommended 13", which is inconsistent with the code's `< 9` — the code is authoritative).
- `default_path_max_idle_timeout(t)` — **values > 15s are clamped to 15s** with a warning.
- `default_path_keep_alive_interval(i)` — **values > 5s are ignored** with a warning.
- `max_remote_nat_traversal_addresses(n)` — **values < 8 are ignored** with a warning.

Other builder methods (`quic.rs:170-583`): `max_concurrent_bidi_streams(VarInt)`, `max_concurrent_uni_streams(VarInt)`, `stream_receive_window(VarInt)`, `receive_window(VarInt)`, `send_window(u64)`, `send_fairness(bool)`, `packet_threshold(u32)`, `time_threshold(f32)`, `initial_rtt(Duration)`, `initial_mtu(u16)`, `min_mtu(u16)`, `mtu_discovery_config(Option<MtuDiscoveryConfig>)`, `pad_to_mtu(bool)`, `ack_frequency_config(..)`, `persistent_congestion_threshold(u32)`, `crypto_buffer_size(usize)`, `allow_spin(bool)`, `datagram_receive_buffer_size(Option<usize>)`, `datagram_send_buffer_size(usize)`, `congestion_controller_factory(..)`, `enable_segmentation_offload(bool)`, `send_observed_address_reports(bool)`, `receive_observed_address_reports(bool)`, `qlog_factory/qlog_from_env/qlog_from_path` (feature `qlog`).

Set it on the endpoint with `Builder::transport_config(QuicTransportConfig)`.

### 3.5 Connect error types

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:932
#[non_exhaustive]
pub enum ConnectError {
    Connect     { source: ConnectWithOptsError },   // transparent
    Connecting  { source: ConnectingError },        // transparent
    Connection  { source: ConnectionError },        // transparent + std_err
}

// SRC: iroh-1.0.3/src/endpoint.rs:906
#[non_exhaustive]
pub enum ConnectWithOptsError {
    SelfConnect,                                        // "Connecting to ourself is not supported"
    NoAddress  { source: AddressLookupFailed },         // "No addressing information available"
    Noq        { source: QuicConnectError },
    InternalConsistencyError { .. },                    // private source
    LocallyRejected,                                    // "Connection was rejected locally"
    EndpointClosed,
    InvalidAlpn,                                        // "Invalid ALPN"
}

// SRC: iroh-1.0.3/src/endpoint/connection.rs:461
#[non_exhaustive] #[derive(Clone)]
pub enum ConnectingError {
    ConnectionError { source: ConnectionError },
    HandshakeFailure { source: AuthenticationError },
    InternalConsistencyError { .. },
    LocallyRejected,
}

// SRC: iroh-1.0.3/src/endpoint/quic.rs:53  (re-export of noq_proto::ConnectError)
pub enum QuicConnectError {
    EndpointStopping, CidsExhausted, InvalidServerName(String),
    InvalidRemoteAddress(SocketAddr), NoDefaultClientConfig, UnsupportedVersion,
}

// SRC: iroh-1.0.3/src/endpoint.rs:849
pub enum EndpointError { Closed }
```

Note what is **absent**: there is no `ConnectError::Timeout`. A connect that gets nowhere surfaces as `ConnectionError::TimedOut` wrapped in `ConnectError::Connection`, and only after the QUIC-level idle timeout — which is why an app-level `tokio::time::timeout` is the only practical bound.

ALPN: `Builder::alpns` for the accept side; the connect side passes `alpn: &[u8]`. An **empty ALPN is now an error** — *"`(iroh)` Error when connecting with an empty ALPN"* (PR #4427, `GH` CHANGELOG 1.0.3). Multiple/alternative ALPNs on the connect side via `ConnectOptions::with_additional_alpns`; both sides can inspect the negotiated value with `Connecting::alpn()` or `Connection::alpn()`.

Source URLs: `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.Endpoint.html>, <https://docs.rs/iroh/1.0.3/iroh/endpoint/enum.ConnectError.html>, <https://docs.rs/iroh/1.0.3/iroh/struct.EndpointAddr.html>.

---

## 4. Connection lifecycle, migration and reconnection

### 4.1 Closing and observing closure

```rust
// SRC: iroh-1.0.3/src/endpoint/connection.rs:917
pub async fn closed(&self) -> ConnectionError
// doc: "Waits for the connection to be closed for any reason. Despite the return type's name,
//       closed connections are often not an error condition at the application layer. Cases that
//       might be routine include ConnectionError::LocallyClosed and ConnectionError::ApplicationClosed."

// SRC: connection.rs:925
pub fn close_reason(&self) -> Option<ConnectionError>   // None while still open

// SRC: connection.rs:959
pub fn close(&self, error_code: VarInt, reason: &[u8])

// SRC: connection.rs:1191 — cloneable handle that does NOT keep the connection alive
pub fn weak_handle(&self) -> WeakConnectionHandle
// SRC: connection.rs:1296 / :1312
impl WeakConnectionHandle {
    pub fn upgrade(&self) -> Option<Connection>;
    pub fn closed(&self) -> impl Future<Output = Option<Closed>> + Send + 'static;
}
// SRC: noq-1.1.0/src/connection.rs:1199 — #[non_exhaustive]
pub struct Closed { pub reason: ConnectionError, pub stats: ConnectionStats, pub path_stats: Vec<(PathId, PathStats)> }
```

`WeakConnectionHandle` exists specifically so a monitor task does not keep a dead connection alive; `upgrade()` lets it read `Connection` state (paths, alpn, ids) only while the connection still exists. The official example `iroh-1.0.3/examples/monitor-connections.rs` shows the pattern: capture `alpn`/`remote_id`/`weak_handle()` in an `EndpointHooks::after_handshake` callback, then `handle.closed().await` in a per-connection task to get final stats.

`Connection::close` docs (`connection.rs:941-957`) contain the graceful-shutdown contract worth quoting in review:

> "Only the peer last receiving application data can be certain that all data is delivered. The only reliable action it can then take is to close the connection… Once the local side sends a CONNECTION_CLOSE frame in response to calling `close` the remote endpoint may drop any data it received but is as yet undelivered to the application, including data that was acknowledged as received to the local endpoint."

### 4.2 Does a connection survive relay → direct migration? **Yes.**

Multipath is the mechanism, and no application action is required:

- Crate docs: *"When other endpoints want to connect they first establish connection via this home relay. As soon as connection between the two endpoints is established they will attempt to create a direct connection, using hole punching if needed. **Once the direct connection is established the relay server is no longer involved in the connection.**"* (`SRC: iroh-1.0.3/src/lib.rs`, `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/>)
- However the **relay path object is not deleted**; `Connection::paths()` docs say: *"A connection typically has one path via the relay server and, once holepunching succeeds, a direct path."* (`SRC: connection.rs:1131-1141`). So after an upgrade you should normally see **two** open paths; "the relay path falls away" in the book's animation alt-text (`BOOK` <https://docs.iroh.computer/concepts/nat-traversal>) refers to traffic, not to the path entry.
- "Once a direct path is established, the relay steps back and data flows peer-to-peer. Relay servers **cannot read** any of the traffic they handle; it's encrypted end-to-end." (`BOOK` <https://docs.iroh.computer/concepts/relays>)
- Success rate, verbatim: *"NAT traversal succeeds in the vast majority of real-world conditions; roughly 9 out of 10 network configurations allow a direct connection to be established."* and *"Where it fails (some corporate firewalls or cellular networks) iroh automatically falls back to the relay."* (`BOOK` <https://docs.iroh.computer/concepts/nat-traversal>)
- Multipath is configured with `max_concurrent_multipath_paths(8)`, `max_remote_nat_traversal_addresses(32)` so the relay path plus several IP paths can coexist (`SRC: socket.rs:131-137`, `quic.rs:472-539`).

### 4.3 What happens on a network change (Wi-Fi switch, sleep, relay change)?

iroh does **not** tear the connection down and does **not** hand you a new `Connection` object. Internally (`SRC: iroh-1.0.3/src/socket.rs:1661-1692`), `handle_network_change(is_major)`:

- On a **major** change: `transports_network_change.rebind()`, `check_relay_connection()`, reset the DNS resolver, `re_stun(UpdateReason::LinkChangeMajor)`.
- On a **minor** change: just `re_stun(UpdateReason::LinkChangeMinor)`.
- If a usable network is present, the QUIC stack is notified immediately; if there is no default route yet (interface up, gateway not assigned), iroh **polls with exponential backoff** until the gateway appears and only then notifies QUIC.
- Detected automatically via `netwatch`'s `netmon`; on platforms that cannot report changes natively (Android), the app must call `Endpoint::network_change()` (`SRC: endpoint.rs:1637-1650`).

The relay path is explicitly designed to survive this: the relay actor manages the WebSocket and *"transparently reconnects after network changes or relay server restart"*, with the 30s relay idle timeout chosen to cover a 5–15s interface outage plus 1–2s of reconnect (DNS + TCP + TLS + WebSocket upgrade) (`SRC: socket.rs:119-129`).

Relevant CHANGELOG entries (all already present in 1.0.3 unless noted):

- *"Increase path idle timeouts and configure relay paths"* (#4038) — `GH` CHANGELOG 1.0.0-rc.0
- *"Faster relay health check after network change"* (breaking, #4041), *"Improve holepunching after network changes"* (#3928), *"Poll for default route with exponential backoff after network change"* (#4039) — `GH` CHANGELOG
- *"Ping paths and trigger holepunching on networkchange"* (#3796) — `GH` CHANGELOG
- *"Correctly abandon paths when new are opened with worse RTT"* (#4296) and *"Don't kill noq endpoint on first transport recv error"* (#4314) — `GH` CHANGELOG 1.0.0

**Relay selection / change.** *"All iroh endpoints will maintain a single home relay server that they're reachable at. On startup iroh will probe its configured relays & choose the one with the lowest latency."* (`BOOK` <https://docs.iroh.computer/troubleshooting>). Relays are stateless: *"When a relay goes down, clients reconnect to another with no data loss."* and *"Iroh can attempt to connect to multiple relays automatically; as long as one is reachable, your peers find each other."* (`BOOK` <https://docs.iroh.computer/concepts/relays>)

You can observe this without polling:

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:1387 / :1889
pub fn home_relay_status(&self) -> impl Watcher<Value = Vec<RelayStatus>>
pub struct RelayStatus { /* private */ }
impl RelayStatus { pub fn url(&self) -> &RelayUrl; pub fn is_connected(&self) -> bool;
                   pub fn last_error(&self) -> Option<&AnyError>; }
// and for address changes:
pub fn watch_addr(&self) -> impl Watcher<Value = EndpointAddr>
```

`watch_addr` docs list exactly why the address changes: "network conditions change", "the endpoint connects to a relay server", "the endpoint changes its preferred relay server", "more addresses are discovered" (`SRC: endpoint.rs:1310-1322`). And a warning that matters for liveness detection: *"If there are no `addrs` in the `EndpointAddr`, you may not be dialable by other endpoints on the internet."*

### 4.4 Is there an official reconnection / retry helper? **No.**

- No public `reconnect`, `retry`, `connect_with_retry`, or backoff API exists on `Endpoint` or `Connection`. I grepped the crate for `reconnect|backoff|retry`: the only hits are internal (relay actor backoff via the `backon` crate at `SRC: iroh-1.0.3/src/socket/transports/relay/actor.rs:40`, plus internal DNS/pkarr retries and test utilities).
- The book's QUIC guide pushes the responsibility to the application: *"clients should concurrently monitor `Connection::closed` while they're running the protocol"* (`BOOK` <https://docs.iroh.computer/protocols/using-quic>).

So the correct architecture is an app-owned loop. Sketch (composed from verified APIs; no official helper to copy):

```rust
loop {
    let conn = match ep.connect(remote_id.clone(), ALPN).await {
        Ok(c) => c,
        Err(e) => { backoff.sleep().await; continue; }
    };
    // run the protocol, racing against close
    futures_lite::future::race(run_protocol(conn.clone()), async {
        let reason = conn.closed().await;
        if matches!(reason, ConnectionError::LocallyClosed | ConnectionError::ApplicationClosed(_)) {
            // deliberate close: stop, do not retry
        }
        n0_error::Ok(())
    }).await.ok();
    // reconnect from scratch on transport failure
}
```
`ConnectionError::LocallyClosed` and `::ApplicationClosed(_)` are documented as "routine" and are the cases you must **not** retry (`SRC: connection.rs:911-915`).

### 4.5 Keep-alives and idle-timeout behaviour (default configuration)

Because iroh sets `keep_alive_interval = Some(5s)` and `default_path_keep_alive_interval = Some(5s)` (`SRC: quic.rs:156-157`), PING frames flow every 5s on both the connection and each path, so an *idle but reachable* connection does not hit the 30s connection idle timeout. The CHANGELOG for 1.0.1 includes *"Fix keep-alive docs"* (#4352), confirming the docs were previously wrong here — prefer the source values in this section.

Failure timeline implied by the constants (`SRC: socket.rs:105-129`, `quic.rs:151-163,491-503`):

| Layer | Value | Consequence |
| --- | --- | --- |
| Path keep-alive | 5s | PING per path if idle |
| Direct path idle timeout | 15s | direct path abandoned after 15s with no traffic ("15s gives 3x HEARTBEAT_INTERVAL (5s)… margin for real-world outages (WiFi reconnect 2-5s, cellular handoff 2-10s)") |
| Relay path idle timeout | 30s | relay path survives as long as the connection |
| Connection idle timeout | 30s (noq default, unchanged) | if *all* paths die, the connection ends with `ConnectionError::TimedOut` |

The `default_path_max_idle_timeout` doc adds the key constraint: *"If the path is idle for this long the path will be abandoned. Bear in mind this will interact with `max_idle_timeout`, if the last path is abandoned the entire connection will be closed."* (`quic.rs:484-489`)

### 4.6 A caveat specific to 1.0.3

Fixed only in **1.1.0**, i.e. **still present in 1.0.3**: *"`(iroh)` Keep answering priority messages during relay reconnect backoff delay"* (#4444, `GH` CHANGELOG 1.1.0). If the app switches networks while the relay actor is in connect backoff, certain priority relay messages may go unanswered. Also note *"`(iroh-relay, iroh)` Inform clients when they are rate-limited"* (#4455) was 1.1.0. If relay-after-network-change reliability is on the critical path, note this as an upgrade candidate rather than a code bug.

### 4.7 Router / protocol side (for the accept path)

```rust
// SRC: iroh-1.0.3/src/protocol.rs
Router::builder(endpoint: Endpoint) -> RouterBuilder       // :406
RouterBuilder::new(Endpoint) -> Self                       // :451
RouterBuilder::incoming_filter(IncomingFilter) -> Self     // :472
RouterBuilder::accept(...) -> Self                         // :484
RouterBuilder::endpoint(&self) -> &Endpoint                // :495
RouterBuilder::spawn(self) -> Router                       // :501
Router::endpoint(&self) -> &Endpoint                       // :411
Router::is_shutdown(&self) -> bool                         // :416
Router::shutdown(&self) -> Result<(), JoinError>            // :429
pub trait ProtocolHandler: Send + Sync + Debug + 'static    // :228
pub enum IncomingFilterOutcome                              // :170
pub type IncomingFilter = ..                                // :214
pub enum AcceptError { .. }                                 // :116
```

A `Router` is the documented way to serve multiple ALPNs on one `Endpoint`, instead of calling `Endpoint::accept()` directly. Note `iroh::protocol::AccessLimit` was **moved out** to the `iroh-util` crate in 1.0.0-rc.0 (`GH`).

---

## 5. Path observation and migration

### 5.1 The 1.0 redesign (read this before reviewing any `PathWatcher` code)

`PathWatcher` — and `PathInfo`, `PathInfoList`, `PathInfoListIter`, `ConnectionInfo`, `Connection::to_info()`, `Incoming::local_ip` — were **removed** in 1.0.0-rc.0 (PR #4188/#4189/#4182). From the release blog (`GH`/blog, <https://www.iroh.computer/blog/iroh-1-0-0-rc-0>):

> "We've now split that into two primitives that each answer one of these questions clearly: `Connection::paths()` returns a `PathList<'_>`, a borrowed snapshot of currently-open paths… `Connection::path_events()` returns a `PathEventStream` of `Opened` / `Selected` / `Closed` / `Lagged` events. The stream is `'static`, doesn't keep the connection alive, and registers its subscription immediately, so the standard 'subscribe then snapshot' pattern is race-free. **Closed paths are no longer retained on the connection.** Final per-path stats are delivered inline on `PathEvent::Closed`, and consumers accumulate them themselves."

### 5.2 The API

```rust
// SRC: iroh-1.0.3/src/endpoint/connection.rs:1144
pub fn paths(&self) -> PathList<'_>
// :1157
pub fn paths_stream(&self) -> PathListStream<'_>
// :1176
pub fn path_events(&self) -> PathEventStream
```

**There is no `Connection::path()` (singular).** No such method exists in 1.0.3; use `conn.paths().iter().find(|p| p.is_selected())`.

```rust
// SRC: iroh-1.0.3/src/socket/remote_map/remote_state/path_watcher.rs:356
pub struct PathList<'conn> { .. }        // Clone + Debug; snapshot, closed paths excluded
impl PathList<'_> {
    pub fn len(&self) -> usize;                                  // :364
    pub fn is_empty(&self) -> bool;                              // :369
    pub fn iter(&self) -> PathListIter<'_>;                      // :374
    pub fn get(&self, id: PathId) -> Option<Path<'_>>;           // :386
}
impl<'a> IntoIterator for &'a PathList<'a> { type Item = Path<'a>; .. }   // :391

// SRC: path_watcher.rs:446 — NOT 'static: borrows both PathList and Connection
pub struct Path<'a> { .. }               // Clone + Debug
impl Path<'_> {
    pub fn id(&self) -> PathId;                     // :455
    pub fn remote_addr(&self) -> &TransportAddr;    // :460
    pub fn local_addr(&self) -> &LocalTransportAddr;// :465
    pub fn is_selected(&self) -> bool;              // :470  "currently selected for application data transmission"
    pub fn is_ip(&self) -> bool;                    // :475  "true if this is a direct IP path"
    pub fn is_relay(&self) -> bool;                 // :480  "true if this is a relay path"
    pub fn stats(&self) -> PathStats;               // :489
    pub fn rtt(&self) -> Duration;                  // :494
}
```

`Path::is_relay()` / `is_ip()` exist exactly as the brief expected, and `Path::stats()` is **infallible** ("noq is still alive, so the stats are too") — a deliberate change from `PathInfo`. Because `Path<'_>` borrows the `Connection`, it cannot cross a task boundary; clone `remote_addr()` or `stats()` first.

```rust
// SRC: path_watcher.rs:55 — #[non_exhaustive]
pub enum PathEvent {
    Opened   { id: PathId, remote_addr: TransportAddr, local_addr: LocalTransportAddr },
    Closed   { id: PathId, remote_addr: TransportAddr, local_addr: LocalTransportAddr,
               last_stats: Box<PathStats> },
    Selected { id: PathId, remote_addr: TransportAddr, local_addr: LocalTransportAddr },
    Lagged   { missed: u64 },
}
```

Broadcast channel capacity is `BROADCAST_CAPACITY = 8` (`path_watcher.rs:50`); on overflow you get one `PathEvent::Lagged { missed }` and must re-read `paths()` for ground truth (`connection.rs:1169-1172`).

Constructor/stream semantics:

- `paths_stream()` — *"Yields the current snapshot on the first poll, and a fresh snapshot whenever the open paths or the selected path change. Ends when the connection closes."* **It borrows the `Connection`**: *"To consume it from a spawned task, move a `Connection` clone into the task and call this method inside."* (`connection.rs:1148-1159`)
- `path_events()` — *"'static, doesn't keep the connection alive, registers its subscription immediately… It does not borrow this `Connection` and may be moved into a spawned task."* (`connection.rs:1161-1178`)
- Module doc, on ordering: *"Subscribing to the event stream before reading the snapshot ensures any change that happens between the read and the next poll is observed by the subscriber."* (`path_watcher.rs:5-7`)
- `paths_stream()` also ends when the connection closes; the crate's own test asserts that (see below).

### 5.3 Recommended pattern: await a direct-path upgrade

**There is no dedicated helper for this** (no `await_direct()`, no `wait_for_direct_path()`). The two patterns that appear in first-party code are:

**(a) `paths_stream()`, exactly as used inside `iroh`'s own test suite** — `SRC: iroh-1.0.3/src/endpoint/connection.rs:1583-1601`:

```rust
let mut paths_client = conn_client.paths_stream();
// "Advances the path stream until at least one IP and one relay path is available."
loop {
    let paths = stream.next().await.expect("paths stream ended");
    if paths.len() >= 2
        && paths.iter().any(|p| p.is_relay())
        && paths.iter().any(|p| p.is_ip())
    {
        return;
    }
}
```

Wrapped in `tokio::time::timeout(...)` in the test, i.e. even upstream treats "wait for a direct path" as a bounded operation. To wait for a *selected* direct path rather than merely an *open* one, test `p.is_selected() && p.is_ip()` — this distinction matters, because a holepunched path can be open but not yet selected.

**(b) `path_events()` + `PathEvent::Selected`, as used by the `transfer` example** — `SRC: iroh-1.0.3/examples/transfer.rs:937-979`:

```rust
let print = move |conn: &Connection| {
    match conn.paths().iter().find(|p| p.is_selected()) {
        Some(p) => /* p.id(), p.remote_addr().clone(), p.rtt() */,
        None => /* nothing selected */,
    }
};
let mut events = conn.path_events();
print(&conn);                              // snapshot first
while let Some(event) = events.next().await {
    match event {
        PathEvent::Selected { .. } => print(&conn),
        PathEvent::Closed { id, remote_addr, last_stats, .. } => { /* accumulate */ }
        _ => {}                            // PathEvent is #[non_exhaustive]
    }
}
```

### 5.4 `Watcher` and the brief's `conn.paths() + Watcher::stream()` idea

`Watcher` comes from `n0-watcher` and is re-exported as `iroh::Watcher` (`SRC: iroh-1.0.3/src/lib.rs`, `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/trait.Watcher.html>). Trait shape (`SRC: n0-watcher-1.0.0/src/lib.rs:230-400`):

```rust
pub trait Watcher: Clone {
    type Value: Clone + Eq;
    fn get(&mut self) -> Self::Value;              // update() then peek().clone()
    fn update(&mut self) -> bool;
    fn peek(&self) -> &Self::Value;
    fn is_connected(&self) -> bool;
    fn poll_updated(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Disconnected>>;
    fn updated(&mut self) -> NextFut<'_, Self>;    // cancel-safe
    fn initialized<T, W>(&mut self) -> InitializedFut<..>;   // resolves once value is Some
    fn stream(self) -> Stream<Self>;               // first item = current value; ends when Watchable dropped
    fn stream_updates_only(self) -> Stream<Self>;  // first item suppressed
    // plus map(..) and or(..)
}
```

**`Watcher` is implemented only for endpoint-level values in 1.0.3** — `Endpoint::watch_addr()`, `Endpoint::home_relay_status()`, `Endpoint::net_report()`. **`Connection` is not a `Watcher`, and `PathListStream`/`PathEventStream` are plain `Stream`s.** So the brief's `conn.paths()` + `Watcher::stream()` combination **does not exist**; use `conn.paths_stream()` or `conn.path_events()` (§5.3).

### 5.5 Which path gets used

Default selection is a built-in biased-RTT policy, documented at `SRC: iroh-1.0.3/src/endpoint.rs:818-828`:

> "By default iroh uses a built-in selector that sorts paths by biased RTT (with IPv6 preferred over IPv4 and **relay treated as backup**) and is **sticky to avoid flapping**."

So a relay→direct upgrade happens automatically once the IP path *wins* selection; you do not have to call anything. Overriding it requires `Builder::path_selector(Arc<dyn PathSelector>)`, which is gated behind the **`unstable-custom-transports`** feature and is explicitly not semver-covered. `PathSelector` trait: `fn select(&self, ctx: &PathSelectionContext<'_>) -> PathSelection`; build with `PathSelection::none()` + `.set(..)`; an empty selection keeps the current path (`SRC: iroh-1.0.3/src/socket/remote_map/remote_state.rs:1415-1449`).

### 5.6 Migration summary for a code review

| Symptom in code | Verdict for 1.0.3 |
| --- | --- |
| `conn.path()` | Does not exist → `conn.paths().iter().find(\|p\| p.is_selected())` |
| `PathWatcher`, `conn.paths()` returning a watcher | Removed in 1.0.0-rc.0 |
| `PathInfo`, `PathInfoList` | Removed in 1.0.0-rc.0 |
| `path.stats()` returning `Result` | Now infallible |
| `conn.paths()` + `Watcher::stream()` | Invalid — use `paths_stream()` |
| Relying on closed paths still being listed | Invalid — accumulate from `PathEvent::Closed` |
| `Incoming::local_ip()` | Removed → `Incoming::local_addr()` returning `IncomingLocalAddr` |
| `ConnectionInfo` / `conn.to_info()` | Removed → `conn.weak_handle()` |

Source URLs: `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.Connection.html>, <https://docs.rs/iroh/1.0.3/iroh/endpoint/enum.PathEvent.html>, `GH` <https://www.iroh.computer/blog/iroh-1-0-0-rc-0>.

---

## 6. Relays

### 6.1 `RelayMode` / `RelayMap` / `RelayConfig` / `RelayUrl`

`RelayMode` — see §1.6.

```rust
// SRC: iroh-relay-1.0.3/src/relay_map.rs:30
pub struct RelayMap { /* Arc<RwLock<BTreeMap<RelayUrl, Arc<RelayConfig>>>> */ }
impl RelayMap {
    pub fn empty() -> Self;                                                    // :47
    pub fn try_from_iter<'a, T: IntoIterator<Item = &'a str>>(urls: T) -> Result<Self, RelayUrlParseError>;  // :64
    pub fn urls<T: FromIterator<RelayUrl>>(&self) -> T;                        // :83
    pub fn relays<T: FromIterator<Arc<RelayConfig>>>(&self) -> T;              // :99
    pub fn contains(&self, url: &RelayUrl) -> bool;                            // :112
    pub fn get(&self, url: &RelayUrl) -> Option<Arc<RelayConfig>>;             // :117
    pub fn len(&self) -> usize;                                                // :122
    pub fn is_empty(&self) -> bool;                                            // :127
    pub fn insert(&self, url: RelayUrl, endpoint: Arc<RelayConfig>) -> Option<Arc<RelayConfig>>;  // :132
    pub fn remove(&self, url: &RelayUrl) -> Option<Arc<RelayConfig>>;          // :137
    pub fn extend(&self, other: &RelayMap);                                    // :142
    pub fn with_auth_token(self, auth_token: impl Into<String>) -> Self;       // :154
}
// Also: impl FromIterator<RelayUrl> and <RelayConfig> for RelayMap (used as RelayMap::from_iter([..]))

// SRC: iroh-relay-1.0.3/src/relay_map.rs:232 — #[non_exhaustive]
pub struct RelayConfig {
    pub url: RelayUrl,                          // public
    pub quic: Option<RelayQuicConfig>,          // public: None => no QUIC address discovery with this relay
    pub auth_token: Option<String>,             // public
}
impl RelayConfig {
    pub fn new(url: RelayUrl, quic: Option<RelayQuicConfig>) -> Self;          // :250
    pub fn with_auth_token(mut self, token: impl Into<String>) -> Self;        // :266
}
impl From<RelayUrl> for RelayConfig   // sets quic: Some(RelayQuicConfig::default())  // :272-284

// SRC: iroh-relay-1.0.3/src/relay_map.rs:292 — QAD (QUIC address discovery) port
pub struct RelayQuicConfig { pub port: u16 }
impl RelayQuicConfig { pub fn new(port: u16) -> Self; }
// default port = iroh_relay::defaults::DEFAULT_RELAY_QUIC_PORT

// SRC: iroh-base-1.0.3/src/relay_url.rs:21
pub struct RelayUrl(Arc<Url>);        // Cheaply clonable; Deref<Target = Url>; no DerefMut
impl From<Url> for RelayUrl
impl FromStr for RelayUrl              // Err = RelayUrlParseError
impl Display for RelayUrl              // derive_more::Display
```

### 6.2 Pinning custom relays

```rust
// Simplest, from URL strings (SRC relay_map.rs:64 doc example)
let map = RelayMap::try_from_iter(["https://relay_0.cool.com", "https://relay_1.cool.com"])?;
let ep = Endpoint::builder(presets::Minimal)
    .relay_mode(RelayMode::Custom(map))
    .bind().await?;

// From RelayUrl values (SRC endpoint.rs:1957)
let mode = RelayMode::custom([
    "https://use1-1.relay.n0.iroh.link.".parse()?,
    "https://euw-1.relay.n0.iroh.link.".parse()?,
]);

// Per-relay tuning + auth token
let cfg = RelayConfig::new(url.clone(), Some(RelayQuicConfig::new(7842)))
    .with_auth_token("token");
```

Runtime mutation is supported without rebuilding the endpoint: `Endpoint::insert_relay(url, Arc<RelayConfig>)` and `Endpoint::remove_relay(&url)` (`SRC: endpoint.rs:984`, `:998`; dynamic `RelayMap` was added in 0.94.0, `GH`).

Constraints:

- **Only one relay transport is supported.** `EndpointInner::bind` bails with `BindError::InvalidTransportConfig` if `relay_transport_configs.len() > 1`, with the comment *"Currently we only support a single relay transport"* (`SRC: iroh-1.0.3/src/socket.rs:906-909`). A `RelayMap` with N URLs is still *one* transport, so multi-relay maps are fine — what is not allowed is pushing several relay transports.
- The `Builder::relay_mode` docs state *"When using `RelayMode::Custom`, the provided `relay_map` must contain at least one configured relay endpoint. If an invalid `RelayMap` is provided `bind` will result in an error."* (`SRC: endpoint.rs:550-552`). **`UNVERIFIED`:** I found no check enforcing "at least one relay" at bind time — the only guard I could read is the `> 1` transport check, and an empty `RelayMode::Custom(RelayMap::empty())` falls through to `unwrap_or_else(RelayMap::empty)` and binds with a relay actor that has no relays. Treat the doc sentence as intent, not as verified enforcement.
- Relays carry **encrypted** traffic only and cannot decode it (`SRC: iroh-1.0.3/src/lib.rs`, `BOOK` <https://docs.iroh.computer/concepts/relays>).

### 6.3 Must custom relays be reachable over HTTPS?

**The type does not enforce it, but in practice yes — use `https://`.** Evidence:

- `impl FromStr for RelayUrl` is just `Url::from_str` + wrap (`SRC: iroh-base-1.0.3/src/relay_url.rs:38-45`). Any scheme parses. No validation, no error for `http://`.
- The relay client rewrites the scheme when dialing, with the comment *"The relay URL is exchanged with the http(s) scheme in tickets and similar. We need to use the ws:// or wss:// schemes when connecting with websockets, though."* (`SRC: iroh-relay-1.0.3/src/client.rs:269-275` and again `:393-399`):
  - `scheme == "http"` → `ws://` (plaintext)
  - **any other scheme** → `wss://` (TLS)
- Consequence: `https://relay.example` → `wss://relay.example` (encrypted). `http://relay.example` → `ws://relay.example` (plaintext). There is no way to express `ws://` directly, because it would be rewritten to `wss://`.
- Relay connection setup: *"The connections to the Relay server are initiated as normal HTTP 1.1 connections using TLS. Once connected the transport is upgraded to a plain TCP connection using a custom protocol."* (`SRC: iroh-1.0.3/src/lib.rs`)
- Custom relays that require auth accept a bearer token: *"On native targets, the token is sent as an `Authorization: Bearer TOKEN` header on the WebSocket upgrade request. When compiled to WebAssembly the token is sent as a `?token=TOKEN` query parameter"* (`SRC: iroh-relay-1.0.3/src/relay_map.rs:258-265`).
- Strongly recommended to use a fully-qualified DNS name with a trailing dot, or *"the DNS resolution of your local host or network could interpret the DNS name as relative and in some configurations might cause additional delays or even connection problems"* (`SRC: iroh-base-1.0.3/src/relay_url.rs:14-17`).

### 6.4 Does relay-only work without discovery? **Yes.**

```rust
// Both peers build with a pinned relay and no address lookup:
let relay: RelayUrl = "https://my-relay.example.".parse()?;
let ep = Endpoint::builder(presets::Minimal)          // no address lookup at all
    .relay_mode(RelayMode::custom([relay.clone()]))
    .bind().await?;

// ...and the dialer supplies the relay URL explicitly:
let addr = EndpointAddr::new(remote_id).with_relay_url(relay);
let conn = ep.connect(addr, b"my-alpn").await?;       // relayed path; holepunch may upgrade it
```

Rationale straight from the crate docs: *"If one of the iroh endpoints can be reached directly, connectivity can also be established without involving a Relay server. This is done by using the endpoint's listening addresses in the connection establishment instead of the `RelayUrl`… Of course it is also possible to use both a `RelayUrl` and direct addresses at the same time to connect."* (`SRC: iroh-1.0.3/src/lib.rs`) Both peers must be configured for the *same* relay for a relay-only path to be possible — relay discovery of the peer's home relay is exactly what address lookup provides when you *don't* pin relays.

### 6.5 Relay health / diagnostics

- `Endpoint::home_relay_status()` watcher (§4.3) — one entry per known home relay URL; empty before a home relay is selected.
- `BOOK` note on relay selection: *"All iroh endpoints will maintain a single home relay server that they're reachable at. On startup iroh will probe its configured relays & choose the one with the lowest latency."* (`BOOK` <https://docs.iroh.computer/troubleshooting>)
- Official diagnostics CLI: `iroh-doctor` (`cargo install iroh-doctor`), `iroh-doctor report` prints UDP/IPv4/IPv6 reachability, NAT mapping behaviour, hairpinning, portmap probe results, `preferred_relay` and per-relay latency (`BOOK` <https://docs.iroh.computer/troubleshooting>).
- Public relays *"Rate-limit traffic to prevent abuse"*, *"Carry no uptime or performance guarantees"*, *"Are shared across all iroh developers worldwide"*, and are *"suitable for development and testing"* (`BOOK` <https://docs.iroh.computer/concepts/relays>). The book explicitly recommends Shared/Dedicated relays for production.

Source URLs: `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/struct.RelayMap.html>, <https://docs.rs/iroh/1.0.3/iroh/struct.RelayConfig.html>, <https://docs.rs/iroh/1.0.3/iroh/struct.RelayUrl.html>, `BOOK` <https://docs.iroh.computer/concepts/relays>.

---

## 7. QUIC streams

### 7.1 Accepting inbound connections

```rust
// SRC: iroh-1.0.3/src/endpoint.rs:1124
pub fn accept(&self) -> Accept<'_>
// doc: "Only connections with the ALPNs configured in Builder::alpns will be accepted. If multiple
//       ALPNs have been configured the ALPN can be inspected before accepting the connection using
//       Connecting::alpn. The returned future will yield `None` if the endpoint is closed by
//       calling Endpoint::close."
// => Accept: Future<Output = Option<Incoming>>

// SRC: iroh-1.0.3/src/endpoint/connection.rs:132 — pub struct Incoming
impl Incoming {
    pub fn accept(self) -> Result<Accepting, ConnectionError>;                     // :147
    pub fn accept_with(self, server_config: ServerConfig) -> Result<Accepting, ConnectionError>;  // :164
    pub fn refuse(self);                                                           // :174
    pub fn retry(self) -> Result<(), RetryError>;                                  // :184
    pub fn ignore(self);                                                           // :191
    pub fn local_addr(&self) -> LocalTransportAddr;                                // :196
    pub fn remote_addr(&self) -> IncomingAddr;                                     // :203
    pub fn remote_addr_validated(&self) -> bool;                                   // :213
    pub fn decrypt(&self) -> Option<DecryptedInitial>;                             // :221
}

// SRC: connection.rs:61 — #[non_exhaustive]
pub enum IncomingAddr { Ip(SocketAddr), Relay { .. } /* + custom */ }

// SRC: connection.rs:413 Connecting / :430 Accepting — both Future
impl Connecting {
    pub fn into_0rtt(self) -> Result<OutgoingZeroRttConnection, Connecting>;       // :528
    pub async fn handshake_data(&mut self) -> Result<Box<dyn Any>, ConnectionError>;  // :553
    pub async fn alpn(&mut self) -> Result<Vec<u8>, AlpnError>;                    // :558
    pub fn remote_id(&self) -> EndpointId;                                         // :563
}
impl Accepting {
    pub fn into_0rtt(self) -> IncomingZeroRttConnection;                           // :620
    pub fn remote_addr(&self) -> IncomingAddr;                                     // :643
    pub async fn handshake_data(&mut self) -> Result<Box<dyn Any>, ConnectionError>;  // :650
    pub async fn alpn(&mut self) -> Result<Vec<u8>, AlpnError>;                    // :655
}
pub enum AlpnError { ConnectionError { .. }, Unavailable, UnknownHandshake }        // :444
```

So the accept chain is `ep.accept().await -> Option<Incoming>`, then `.await` the `Incoming` (it implements `IntoFuture<Output = Result<Connection, ConnectingError>>`), or `.accept()` it explicitly to get an `Accepting` you can inspect before the handshake completes.

### 7.2 Stream methods — exact signatures

```rust
// SRC: iroh-1.0.3/src/endpoint/connection.rs:874-901
pub fn open_uni(&self) -> OpenUni<'_>
pub fn open_bi(&self)  -> OpenBi<'_>
pub fn accept_uni(&self) -> AcceptUni<'_>
pub fn accept_bi(&self)  -> AcceptBi<'_>
```

Resolved futures (from `noq-1.1.0`, since these are noq types re-exported through `iroh::endpoint::quic`):

```rust
// SRC: noq-1.1.0/src/connection.rs
impl Future for OpenUni<'_>   { type Output = Result<SendStream, ConnectionError>; }        // ~:983
impl Future for OpenBi<'_>    { type Output = Result<(SendStream, RecvStream), ConnectionError>; }  // :1008
impl Future for AcceptUni<'_> { type Output = Result<RecvStream, ConnectionError>; }        // :1048
impl Future for AcceptBi<'_>  { type Output = Result<(SendStream, RecvStream), ConnectionError>; }  // :1075
```

> **Book correction.** The page `BOOK` <https://docs.iroh.computer/protocols/using-quic> prints
> `async fn accept_uni(&self) -> Result<Option<RecvStream>, ConnectionError>` and
> `async fn accept_bi(&self) -> Result<Option<(SendStream, RecvStream)>, ConnectionError>` — i.e. an `Option`.
> **In 1.0.3 there is no `Option`.** A closed connection is an `Err(ConnectionError)` (there is no `None` case),
> so `conn.accept_bi().await?` yields the tuple directly, and `?` is the right way to detect the connection dying.
> The crate's own doc example matches this: `let (mut send_stream, mut recv_stream) = conn.accept_bi().await.std_context("accept stream")?;`
> Only `Endpoint::accept()` returns an `Option`.

```rust
// SRC: noq-1.1.0/src/send_stream.rs
pub async fn write(&mut self, buf: &[u8]) -> Result<usize, WriteError>;
pub async fn write_all(&mut self, buf: &[u8]) -> Result<(), WriteError>;
pub async fn write_many_chunks(..) / write_chunk(Bytes) / write_all_chunks(&mut [Bytes]);
pub fn finish(&mut self) -> Result<(), ClosedStream>;                 // :147
pub fn reset(&mut self, error_code: VarInt) -> Result<(), ClosedStream>;  // :171
pub fn set_priority(&self, priority: i32) -> Result<(), ClosedStream>;
pub fn priority(&self) -> Result<i32, ClosedStream>;
pub fn stopped(&self) -> Stopped;                                     // :213
pub fn id(&self) -> StreamId;

// SRC: noq-1.1.0/src/recv_stream.rs
pub async fn read(&mut self, buf: &mut [u8]) -> Result<Option<usize>, ReadError>;   // :17
pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), ReadExactError>;   // :30
pub async fn read_chunk(&mut self, max_length: usize) -> Result<Option<Bytes>, ReadError>;
pub async fn read_many_chunks(..);
pub async fn read_to_end(&mut self, size_limit: usize) -> Result<Vec<u8>, ReadToEndError>;  // :201
pub fn stop(&mut self, error_code: VarInt) -> Result<(), ClosedStream>;            // :216
pub fn is_0rtt(&self) -> bool;
pub fn id(&self) -> StreamId;
pub fn bytes_read(&self) -> Result<u64, ClosedStream>;
pub async fn received_reset(&mut self) -> Result<Option<VarInt>, ResetError>;      // :266
pub fn into_unordered(self) -> UnorderedRecvStream;
```

`SendStream::stopped()` resolves to `Result<Option<VarInt>, StoppedError>` (`SRC: noq-1.1.0/src/send_stream.rs:466-467`) — `Ok(Some(code))` if the peer stopped the stream with an application code, `Ok(None)` if it finished normally.

### 7.3 Stream error types

```rust
// SRC: noq-1.1.0/src/recv_stream.rs
pub enum ReadError {
    Reset(VarInt),                       // "stream reset by peer: error {0}" — the peer called SendStream::reset
    ConnectionLost(ConnectionError),
    ClosedStream,                        // "already been stopped, finished, or reset"
    ZeroRttRejected,
}
pub enum ReadExactError {                // :753
    FinishedEarly(usize),                // "stream finished early ({0} bytes read)"
    ReadError(#[from] ReadError),
}
pub enum ReadToEndError {                // :572
    Read(#[from] ReadError),
    TooLong,                             // "stream too long" — exceeded size_limit
}

// SRC: noq-1.1.0/src/send_stream.rs
pub enum WriteError {
    Stopped(VarInt),                     // "sending stopped by peer: error {0}"
    ConnectionLost(ConnectionError),
    ClosedStream,
    ZeroRttRejected,
}
```

Operational notes from the official QUIC guide (`BOOK` <https://docs.iroh.computer/protocols/using-quic>) that are worth checking against the app — especially the non-terminating read:

- `RecvStream::read_to_end` — *"**If the sending side never calls `.finish()`, this will never resolve**."* This is the single most likely source of a hung task. In this iroh version `read_to_end` takes an explicit `size_limit`, exceeded → `ReadToEndError::TooLong`.
- `finish()` — sends an end-of-stream notification *after* all pending bytes; `read` then returns `Ok(None)`, and `RecvStream::stop` resolves `Ok(None)`.
- `reset(code)` — immediate; discards unsent bytes; receiver sees `ReadError::Reset(code)` / `SendStream::stopped() == Ok(Some(code))` on the other side.
- `stop(code)` — receiver-side "I don't want this"; sender sees `WriteError::Stopped(code)` and `stopped()` resolves `Ok(code)`.
- *"Both endpoints should not 'leave the connection hanging'… as just 'leaving the connection hanging' on one endpoint causes the other endpoint to needlessly wait for more information, eventually timing out."* — the docs note a common failure where one side logs a 30s timeout while the other finishes cleanly.
- **Lazy stream creation:** *"only calling `Connection::open_bi` is not sufficient for the corresponding call to `Connection::accept_bi` to return. The sender **must** send data on the stream before the receiver's `Connection::accept_bi` call will return."* (`SRC: iroh-1.0.3/src/lib.rs`; also `endpoint.rs:875-876`)
- **Uni vs bi:** uni-directional only lets the opener send; bi-directional is full-duplex and *"is essentially the closest equivalent to a TCP stream"*. *"Bi-directional streams can only be stopped or reset as a unit"*, unlike two uni streams.
- **0.5-RTT:** servers can write as soon as they accept a stream; the docs warn the client's initial request *"could potentially be replayed by an attacker"*, so *"avoid performing actions with side effects… based solely on 0.5-RTT data"* (relevant if the app trusts identity/session state from the first bytes).
- **Datagram caveat:** *"We often see users reaching for the QUIC datagram extension when implementing real-time protocols. Doing this is in most cases misguided. QUIC datagram sending still interacts with QUIC's congestion controller and thus [is] also acknowledged."*

### 7.4 Stream limits and transport tuning

Connection-level setters (post-handshake, on a live connection):

```rust
// SRC: iroh-1.0.3/src/endpoint/connection.rs:1089-1113
pub fn set_max_concurrent_uni_streams(&self, count: VarInt)
pub fn set_receive_window(&self, receive_window: VarInt)
pub fn set_max_concurrent_bi_streams(&self, count: VarInt)
```

Config-level (see §3.4 for the full list): `max_concurrent_bidi_streams(VarInt)` and `max_concurrent_uni_streams(VarInt)` — *"Applications protocols which forbid remotely-initiated streams should set `max_concurrent_bidi_streams` and `max_concurrent_uni_streams` to zero"* (`SRC: quic.rs:96-98`) — plus `stream_receive_window`, `receive_window`, `send_window`, `send_fairness`.

Other `Connection` methods relevant to a review: `rtt(PathId) -> Option<Duration>`, `stats() -> ConnectionStats`, `congestion_state(PathId)`, `alpn() -> &[u8]`, `remote_id() -> EndpointId`, `stable_id() -> usize`, `side() -> Side`, `export_keying_material(..)`, `handshake_data()`, `peer_identity()`, datagram methods (`send_datagram`, `send_datagram_wait`, `read_datagram`, `max_datagram_size`, `datagram_send_buffer_space`).

### 7.5 ALPN requirement (restated because it bites)

- Accept side: **at least one ALPN must be configured** to accept anything — `Builder::alpns(vec![...])` or `Endpoint::set_alpns(vec![...])` later (*"This will only affect new incoming connections… it *overrides* the current list"*). Without it, *"Not setting this will still allow creating connections, but to accept incoming connections at least one ALPN must be set."* (`SRC: endpoint.rs:529-535`)
- Connect side: ALPN is a required argument and an **empty ALPN is a hard error** as of 1.0.3 (`GH` CHANGELOG 1.0.3, PR #4427; `ConnectWithOptsError::InvalidAlpn`).
- Mismatch surfaces as a connect failure (`ConnectingError` / `AlpnError::Unavailable` on the accept side).

Source URLs: `DOCSRS` <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.Connection.html>, <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.Incoming.html>, <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.QuicTransportConfig.html>, `BOOK` <https://docs.iroh.computer/protocols/using-quic>.

---

## 8. Reliability reference: error variants and known issues

### 8.1 `ConnectionError` — the full list

`ConnectionError` comes from `noq` and is re-exported by iroh (`SRC: iroh-1.0.3/src/endpoint/quic.rs:21`, definition `SRC: noq-proto-1.1.0/src/connection/mod.rs:7405`):

```rust
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ConnectionError {
    VersionMismatch,                        // "peer doesn't implement any supported version"
    TransportError(TransportError),         // "peer violated the QUIC specification…"
    ConnectionClosed(frame::ConnectionClose), // "aborted by peer: {0}"
    ApplicationClosed(frame::ApplicationClose), // "closed by peer: {0}"  — peer called Connection::close
    Reset,                                  // "reset by peer" — peer restarted and lost state
    TimedOut,                               // "timed out"
    LocallyClosed,                          // "closed" — *we* called Connection::close
    CidsExhausted,                          // "CIDs exhausted"
}
```

> **Name correction:** the variant the brief calls `ConnectionError::Timeout` is actually **`ConnectionError::TimedOut`**. And `ApplicationClosed` is a **tuple variant** wrapping `ApplicationClose`, so the match arm is `ConnectionError::ApplicationClosed(ApplicationClose { error_code, reason })`, not `ApplicationClosed { .. }` directly. The crate's own tests write it as `ConnectionError::ApplicationClosed(ApplicationClose { .. })` (`SRC: iroh-1.0.3/src/endpoint.rs:2155`, `:3868`).

`TimedOut` doc verbatim: *"Communication with the peer has lapsed for longer than the negotiated idle timeout. If neither side is sending keep-alives, a connection will time out after a long enough idle period even if the peer is still reachable."* (`noq-proto … /mod.rs:7421-7427`)

`impl From<ConnectionError> for io::Error` maps: `TimedOut → TimedOut`, `Reset → ConnectionReset`, `ApplicationClosed|ConnectionClosed → ConnectionAborted`, everything else → `Other` (`noq-proto … /mod.rs:7448-7461`).

`ApplicationClose`'s `error_code` is a `VarInt` chosen by the application; `reason` is bytes and *"may be dropped"* if the peer closes immediately. There is no delivery guarantee for `reason`.

### 8.2 Interpreting a close reason (decision table for the reconnect loop)

| `ConnectionError` | Meaning | Should the app reconnect? |
| --- | --- | --- |
| `LocallyClosed` | we called `Connection::close` | No — deliberate |
| `ApplicationClosed(_)` | peer called `Connection::close` with a code | Depends on the code; documented as "routine", not an error |
| `TimedOut` | no traffic for the negotiated idle timeout on all paths | Yes |
| `Reset` | peer restarted and lost connection state | Yes |
| `TransportError(_)` | protocol violation / transport failure | Usually yes |
| `ConnectionClosed(_)` | peer's QUIC stack aborted | Yes |
| `VersionMismatch` | version incompatibility | No — retrying will not help |
| `CidsExhausted` | CID space exhausted | Yes (rare; improve with longer CIDs) |

`Connection::closed()` docs explicitly list `LocallyClosed` and `ApplicationClosed` as the cases that are *"often not an error condition at the application layer"* (`SRC: connection.rs:911-915`).

### 8.3 Known issues / bug history relevant to reliability

Everything below is from the official CHANGELOG (`GH`, `raw.githubusercontent.com/n0-computer/iroh/main/CHANGELOG.md`) and applies to `iroh 1.0.3` (released 2026-07-20) unless noted.

**Already fixed in ≤1.0.3 (do not re-report as live bugs):**

- *"Correctly abandon paths when new are opened with worse RTT"* (#4296, 1.0.0)
- *"Don't kill noq endpoint on first transport recv error"* (#4314, 1.0.0)
- *"Noq patch to support holepunching when server is behind a hard NAT"* (#4254, 1.0.0-rc.1)
- *"Don't stop the RemoteStateActor if there are pending ResolveRemote requests"* (#4271, 1.0.0-rc.1)
- *"Fix race condition in the remote map that can lead to double-spawned RemoteStateActors"* (#4272, 1.0.0-rc.1)
- *"Do not close abandoned paths on all connections"* (#4284, 1.0.0-rc.1)
- *"Error when connecting with an empty ALPN"* (#4427, 1.0.3)
- *"Add pkarr resolver to n0 preset"* (#4412, 1.0.3)
- *"Receive transport lanes fairness counter issue"* (#4384, 1.0.2)

**Fixed only in 1.1.0+ — therefore still present in 1.0.3 (candidate for an upgrade recommendation):**

- *"`(iroh)` **Keep answering priority messages during relay reconnect backoff delay**"* (#4444, 1.1.0). Directly on the network-switch/relay-reconnect path, which is exactly the class of bug the brief asks about.
- *"`(iroh-relay, iroh)` Inform clients when they are rate-limited and warn log in iroh"* (#4455, 1.1.0) — in 1.0.3 rate limiting is silent, so public-relay throttling can look like unexplained slowness.
- *"`(iroh)` Add metrics for relay connections"* (#4477, 1.1.0).

**Documentation drift to be aware of when citing docs:**

- *"Fix keep-alive docs"* (#4352, 1.0.1) — any keep-alive claim from pre-1.0.1 docs is unreliable; use §4.5.
- *"Explain read_to_end termination"* (#4391, 1.1.0) — the "never resolves without `finish()`" contract was documented after 1.0.3.
- *"Improve description of QUIC streams"* (#4368, 1.0.1).

### 8.4 Practical reliability checklist for the review

1. **No connect timeout exists** — every `connect` call must be wrapped in an app-level timeout, or a half-open network can hang the caller (§3.2).
2. **`Endpoint::online()` has no timeout and pends forever with no relays** — wrap it, and never call it in a path that must work offline (§1.4).
3. **No reconnection helper** — the app must own a reconnect loop keyed off `Connection::closed()`, and must not retry `LocallyClosed`/`ApplicationClosed` (§4.4, §8.2).
4. **`read_to_end` never resolves without a peer `finish()`** — every read-to-end needs a timeout or a size/`finish` contract (§7.3).
5. **`accept_bi()` returns `Result`, not `Option`** — code written against the book's `Option` signature will not compile; code that treats a dead connection as `None` will mis-handle it (§7.2).
6. **Path upgrade is automatic but observable** — use `paths_stream()`/`path_events()`; there is no `await_direct_path()` helper, and `PathWatcher`/`PathInfo` no longer exist (§5).
7. **Keep-alives are on by default (5s)** — an idle-but-reachable connection should *not* hit `TimedOut`. If the app sees `TimedOut` while idle, suspect a genuinely broken path (NAT rebinding, sleep/resume) rather than a missing keep-alive. Do not set `max_idle_timeout(None)` — the docs warn about permanently hung futures (§3.4).
8. **Don't try to "fix" timeouts by raising the values** — `default_path_max_idle_timeout` >15s is silently clamped and `default_path_keep_alive_interval` >5s is silently ignored (§3.4). Such tuning attempts have no effect and only log warnings.
9. **`Endpoint::close()` must be awaited** — skipping it makes the peer see connection failure even when all data was delivered (§1.5, `BOOK` using-quic).
10. **Public relays are best-effort** and rate-limit (§6.5); if the app is production-facing, the relay choice belongs in the architecture, not in defaults.
11. **`WeakConnectionHandle` for monitors** — never hold a strong `Connection` clone in a long-lived supervisor task, or the connection cannot be dropped (§4.1).
12. **Route all path-style work through a `Router`** when serving multiple ALPNs, rather than a hand-rolled `accept()` loop (§4.7).

---

## 9. Items in the brief that do NOT exist in 1.0.3

These are the highest-value findings for a code review, because each one indicates either stale 0.x knowledge or a doc snippet that cannot compile. All are **verified absent** by reading/grepping the vendored `iroh-1.0.3` (and `noq-1.1.0`, `noq-proto-1.1.0`) sources.

| Brief item | Status in 1.0.3 | Replacement |
| --- | --- | --- |
| `connect_timeout` (on `connect`/`ConnectOptions`) | **Does not exist.** Zero grep hits in `iroh`, `noq`, `noq-proto`. No `Timeout` variant in `ConnectError`/`ConnectWithOptsError` either. | `tokio::time::timeout(d, ep.connect(..))` |
| `Connection::path()` (singular) | **Does not exist.** | `conn.paths().iter().find(\|p\| p.is_selected())` |
| `conn.paths()` + `Watcher::stream()` | **Invalid combination.** `Connection` is not a `Watcher`; `Watcher` is only implemented for `watch_addr()`, `home_relay_status()`, `net_report()`. | `conn.paths_stream()` (§5.3a) or `conn.path_events()` (§5.3b) |
| `PathWatcher` as a type / `Connection::paths()` returning a watcher | **Removed** in 1.0.0-rc.0 (PR #4188). | `PathList<'_>` snapshot + `PathEventStream` |
| `PathInfo`, `PathInfoList`, `PathInfoListIter` | **Removed** in 1.0.0-rc.0. | `Path<'_>`, `PathList<'_>`, `PathListIter<'_>` |
| `Path::stats()` returning `Result` | **Now infallible** — returns `PathStats` directly. | — |
| `NodeAddr` / `NodeId` | **Do not exist.** Renamed in 0.94.0 (PR #3542, "Rename Node to Endpoint in all cases"). | `EndpointAddr` / `EndpointId` |
| `discovery_n0()`, `iroh::discovery` module | **Do not exist.** Renamed to `address_lookup` (PR #3853, "chore!: rename `Discovery` to `AddressLookup`"). | `presets::N0`, or `PkarrPublisher::n0_dns()` + `PkarrResolver::n0_dns()` + `DnsAddressLookup::n0_dns()` |
| `ConnectionError::Timeout` | **Wrong name.** | `ConnectionError::TimedOut` |
| `Connection::closed()` returning `Option`/`Result` | Returns `ConnectionError` directly. | `WeakConnectionHandle::closed()` returns `Option<Closed>` |
| `ConnectionInfo`, `Connection::to_info()` | **Removed** in 1.0.0-rc.0 (PR #4189). | `Connection::weak_handle()` → `WeakConnectionHandle::{upgrade, closed}` |
| `Incoming::local_ip()` | **Removed** (PR #4182). | `Incoming::local_addr() -> LocalTransportAddr` |
| `iroh::endpoint::PathWatcher`-based "await direct" helper | **No such helper exists.** | Bounded `paths_stream()` loop (as in iroh's own test) |
| `iroh::endpoint::transports` as a stable module | Moved behind the **`unstable-custom-transports`** feature (PR #4228). | — |
| `iroh::metrics::PortmapMetrics`, `EndpointMetrics::portmapper`, `Written` re-export | **Removed** (#4235, #4236). | — |
| `QuicTransportConfig::set_max_remote_nat_traversal_addresses` | **Renamed** (PR #4213). | `max_remote_nat_traversal_addresses` |
| `Builder::transport_bias`, `transports::TransportBias` | **Removed** (PR #4234). | `Builder::path_selector` (unstable) |
| Official reconnection/retry/backoff helper | **Does not exist.** Only internal relay backoff via `backon`. | App-owned loop (§4.4) |
| `iroh::protocol::AccessLimit` | **Moved out** to the `iroh-util` crate (1.0.0-rc.0). | `iroh-util` |

### 9.1 Things I could not verify (`UNVERIFIED`)

Stated plainly rather than guessed:

1. **Whether `RelayMode::Custom(RelayMap::empty())` fails at `bind()`.** The `Builder::relay_mode` doc says a custom map "must contain at least one configured relay endpoint" and that an invalid map makes `bind` error (`SRC: endpoint.rs:550-552`), but the code path I read only rejects **more than one** relay transport with `BindError::InvalidTransportConfig` (`SRC: socket.rs:906-909`). I did not run code to settle this.
2. **The exact public surface of `LocalTransportAddr`** (the type returned by `Path::local_addr()` and `Incoming::local_addr()`). I confirmed it is re-exported from `iroh::endpoint` and used in `PathEvent`, but I did not enumerate its variants.
3. **Whether `Endpoint::online()` resolves when the home relay is reached but the relay path later drops.** The docs cover the "went back offline" question by pointing at `watch_addr()`, which is what I recommend, but they do not state `online()`'s post-resolution semantics.
4. **Numeric defaults for `RelayQuicConfig`/`DEFAULT_RELAY_QUIC_PORT`.** I saw the constant is re-exported (`iroh::defaults::DEFAULT_RELAY_QUIC_PORT`) but did not read its value.
5. **Whether an app can force a *re-publish* of its own address without calling `PkarrPublisher::update_endpoint_data` directly.** That method exists on the concrete publisher type, but `Endpoint::address_lookup()` gives you `&AddressLookupServices`, which has no publisher-facing method. I did not find a documented way to retrieve the concrete publisher from a built `Endpoint`.
6. **Runtime behaviour of `default_path_max_idle_timeout` clamping on the *relay* path.** `RELAY_PATH_MAX_IDLE_TIMEOUT = 30s` exists (`socket.rs:129`), but I did not trace how it is applied to relay paths (the public setter clamps at 15s, which is `PATH_MAX_IDLE_TIMEOUT`, not the relay constant).
7. **`iroh-base` `EndpointAddr` serde/string format.** `EndpointAddr` derives `Serialize`/`Deserialize` (confirmed) but has no `Display`; I did not determine the canonical wire/serialisation representation used for tickets in 1.0.3 (tickets now live in the separate `iroh-tickets` crate, which is not vendored here).
8. **MSRV compatibility.** `GH` CHANGELOG 1.0.0-rc.0 states *"MSRV bumped to **1.91**"* and this workspace pins `rust-version = "1.91"`; I did not verify against the installed toolchain.

---

## 10. Quick index — every API name mentioned, with location

**Root (`iroh::`)**: `Endpoint`, `RelayMode`, `EndpointAddr`, `EndpointId`, `PublicKey`, `SecretKey`, `TransportAddr`, `RelayMap`, `RelayConfig`, `RelayUrl`, `RelayUrlParseError`, `Watcher`, `NET_REPORT_TIMEOUT`, `NetReportConfig`, modules `address_lookup`, `defaults`, `dns`, `endpoint`, `endpoint_info`, `metrics`, `protocol`, `tls`, `unstable_net_report`, `test_utils` (feature-gated).

**`iroh::endpoint`**: `Endpoint`, `Builder`, `BindOpts`, `ToSocketAddr`, `InvalidSocketAddr`, `BindError`, `EndpointError`, `EndpointClosed`, `ConnectOptions`, `ConnectError`, `ConnectWithOptsError`, `Connection`, `Connecting`, `ConnectingError`, `ConnectingError`, `Incoming`, `IncomingAddr`, `Accept`, `Accepting`, `AlpnError`, `RemoteEndpointIdError`, `Side`, `PathId`, `PathList`, `PathListIter`, `PathListStream`, `Path`, `PathEvent`, `PathEventStream`, `RemoteInfo`, `TransportAddrInfo`, `TransportAddrUsage`, `LocalTransportAddr`, `DirectAddr`, `DirectAddrType`, `RelayStatus`, `QuicTransportConfig`, `QuicTransportConfigBuilder`, `QuicTransportConfigBuilder` methods (§3.4), `VarInt`, `IdleTimeout`, `ConnectionError`, `ConnectionStats`, `ConnectionClose`, `ApplicationClose`, `TransportError`, `TransportErrorCode`, `ReadError`, `ReadExactError`, `ReadToEndError`, `WriteError`, `ResetError`, `StoppedError`, `ClosedStream`, `Closed`, `SendStream`, `RecvStream`, `UnorderedRecvStream`, `StreamId`, `SendStream`/`RecvStream` futures (`OpenBi`, `OpenUni`, `AcceptBi`, `AcceptUni`, `Stopped`, `ReadDatagram`, `SendDatagram`), `SendDatagramError`, `EndpointHooks`, `BeforeConnectOutcome`, `AfterHandshakeOutcome`, `WeakConnectionHandle`, `ServerConfig`, `ServerConfigBuilder`, `EndpointMetrics`, `presets`, `quic`, `RelayMode`, `NetReportConfig`, `PortmapperConfig`, `path_selector` (unstable), `transports` (unstable), `EndpointClosed::run_until`.

**`iroh::endpoint::presets`**: `Preset`, `Empty`, `Minimal`, `N0`, `N0DisableRelay`.

**`iroh::address_lookup`**: `AddressLookup`, `AddressLookupBuilder`, `AddressLookupBuilderError`, `AddressLookupFailed`, `AddressLookupServices`, `Error`, `Item`, `FilteredAddressLookup`, `AddrFilter`, `EndpointData`, `EndpointInfo`, `UserData`; `dns::DnsAddressLookup`/`DnsAddressLookupBuilder`; `pkarr::{PkarrPublisher, PkarrPublisherBuilder, PkarrResolver, PkarrResolverBuilder, PkarrRelayClient, PkarrRelayClientBuilder, PkarrError, N0_DNS_PKARR_RELAY_PROD, N0_DNS_PKARR_RELAY_STAGING, DEFAULT_PKARR_TTL, DEFAULT_REPUBLISH_INTERVAL}`; `memory::MemoryLookup`.

**`iroh::address_lookup` (aliases in the old vocabulary)**: `discovery*` — **none**.

**`iroh::protocol`**: `Router`, `RouterBuilder`, `ProtocolHandler`, `DynProtocolHandler`, `IncomingFilter`, `IncomingFilterOutcome`, `AcceptError`, `ProtocolMap`.

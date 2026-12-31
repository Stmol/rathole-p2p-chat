use std::net::Ipv4Addr;

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;

use super::*;

fn account() -> AccountId {
    AccountId::parse_npub("npub1uy8jwk0rr09dmnx3p5fnx7ggkq0ks59kh83j0nl4zlgzkq7uz8fs08laer")
        .unwrap()
}

#[test]
fn identifiers_cannot_change_url_authority_or_query() {
    for valid in [
        "_@example.com",
        "a.b-c_d@sub-1.example.com",
        "nsec1alice@example.com",
    ] {
        assert_eq!(Identifier::parse(valid).unwrap().as_str(), valid);
    }
    for invalid in [
        "alice",
        &format!("nsec1{}@example.test", "q".repeat(58)),
        &format!("nsec1{}x@example.test", "q".repeat(58)),
        &format!("ncryptsec1{}@example.test", "q".repeat(53)),
        "@example.com",
        ".x@example.com",
        "a..b@example.com",
        "A@example.com",
        "a@Example.com",
        "a@localhost",
        "a@x.local",
        "a@x.localhost",
        "a@x.home.arpa",
        "a@127.0.0.1",
        "a@127.1",
        "a@0x7f.1",
        "a@[::1]",
        "a@sub..com",
        "a@-x.com",
        "a@example.com.",
        "a@exämple.com",
        "a@example.com:443",
        "a@@example.com",
        "a@foo.bar/b",
        "a&b@example.com",
        "a%00@example.com",
        "a@example.com\n",
        &format!("{}@example.com", "x".repeat(65)),
        &format!("a@{}.org", "x".repeat(64)),
    ] {
        assert!(Identifier::parse(invalid).is_err(), "{invalid:?}");
    }
}

#[test]
fn dns_pin_rejects_empty_or_mixed_special_answers() {
    let v4 = "1.1.1.1:443".parse().unwrap();
    let v6 = "[2606:4700:4700::1111]:443".parse().unwrap();
    assert!(Destination::public(std::iter::empty()).is_err());
    assert_eq!(
        Destination::public([v4, v6].into_iter()).unwrap().addresses,
        [v4, v6]
    );
    for ip in [
        "0.0.0.0",
        "10.0.0.1",
        "127.0.0.1",
        "100.64.1.1",
        "169.254.169.254",
        "172.31.0.1",
        "192.0.0.8",
        "192.0.2.1",
        "192.168.1.1",
        "198.18.0.1",
        "198.51.100.1",
        "203.0.113.1",
        "239.1.1.1",
        "255.255.255.255",
        "::",
        "::1",
        "fc00::1",
        "fe80::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "64:ff9b::1",
        "2001::1",
        "2001:db8::1",
        "2002::1",
        "3fff:123::1",
    ] {
        let special = SocketAddr::new(ip.parse().unwrap(), 443);
        assert!(
            Destination::public([v4, special, v6].into_iter()).is_err(),
            "{ip}"
        );
    }
}

#[test]
fn require_unambiguous_name_and_canonical_curve_key() {
    let key = account().hex();
    for invalid in [
        format!(r#"[{{"alice":"{key}"}}]"#),
        format!(r#"{{"names":{{"Alice":"{key}"}}}}"#),
        format!(r#"{{"names":{{"alice":"{key}","\u0061lice":"{key}"}}}}"#),
        format!(r#"{{"names":{{}},"names":{{"alice":"{key}"}}}}"#),
        format!(r#"{{"names":{{"alice":"{}"}}}}"#, key.to_uppercase()),
        format!(r#"{{"names":{{"alice":"{}"}}}}"#, "ff".repeat(32)),
        format!(r#"{{"names":{{"alice":"{}"}}}}"#, account().npub()),
    ] {
        assert!(mapping("alice", invalid.as_bytes()).is_err());
    }
}

impl Identifier {
    /// Exercise the actual HTTPS client against an ephemeral server. Only this
    /// test request trusts the in-memory CA or accepts a loopback destination.
    pub(crate) async fn resolve_fixture(&self, account: AccountId) -> Result<AccountId> {
        let (local, domain) = self.parts();
        let body = serde_json::json!({"names":{(local): account.hex()}, "relays":{(account.hex()):["ws://127.0.0.1"]}});
        self.exchange(domain, "200 OK", &body.to_string()).await
    }
}

pub(in crate::network) async fn tls_fixture(
    certificate_name: &str,
) -> Result<(TlsAcceptor, TcpListener, Destination)> {
    let mut ca = CertificateParams::new(Vec::new())?;
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_key = KeyPair::generate()?;
    let mut roots = RootCertStore::empty();
    roots.add(ca.self_signed(&ca_key)?.der().clone())?;
    let key = KeyPair::generate()?;
    let certificate = CertificateParams::new(vec![certificate_name.to_owned()])?
        .signed_by(&key, &Issuer::new(ca, ca_key))?;
    let server_config = ServerConfig::builder_with_provider(iroh::tls::default_provider())
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )?;
    let acceptor = TlsAcceptor::from(std::sync::Arc::new(server_config));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let destination = Destination {
        addresses: vec![listener.local_addr()?],
        roots,
    };
    Ok((acceptor, listener, destination))
}

impl Identifier {
    async fn exchange(
        &self,
        certificate_name: &str,
        status: &str,
        body: &str,
    ) -> Result<AccountId> {
        let (acceptor, listener, destination) = tls_fixture(certificate_name).await?;
        let (local, domain) = self.parts();
        let server = async {
            let (socket, _) = listener.accept().await.unwrap();
            let handshake = acceptor.accept(socket).await;
            if certificate_name != domain {
                assert!(handshake.is_err());
                return;
            }
            let mut socket = handshake.unwrap();
            assert_eq!(socket.get_ref().1.server_name(), Some(domain));
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 4096);
                request.push(socket.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with(&format!(
                "GET /.well-known/nostr.json?name={local} HTTP/1.1\r\n"
            )));
            assert!(
                request
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case(&format!("Host: {domain}")))
            );
            let response = format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}");
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        };
        let (result, ()) = timeout(DEADLINE, async {
            tokio::join!(self.fetch(destination), server)
        })
        .await
        .expect("local TLS exchange timed out");
        result
    }
}

#[tokio::test]
async fn tls_pins_destination_and_checks_certificate_name_and_status() {
    let identifier = Identifier::parse("alice@example.test").unwrap();
    assert_eq!(
        identifier.resolve_fixture(account()).await.unwrap(),
        account()
    );
    let invalid = identifier
        .exchange("wrong.test", "200 OK", "{}")
        .await
        .unwrap_err();
    assert!(invalid.to_string().contains("HTTPS request failed"));
    let redirect = identifier
        .exchange("example.test", "302 Found\r\nLocation: /other", "{}")
        .await
        .unwrap_err();
    assert!(redirect.to_string().contains("HTTP 302"));
    let missing = identifier
        .exchange(
            "example.test",
            "200 OK",
            r#"{"names":{"alice":"unexpected"}}"#,
        )
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("hexadecimal key"));
}

#[tokio::test]
async fn response_limit_applies_without_content_length() {
    let identifier = Identifier::parse("alice@example.test").unwrap();
    let valid = serde_json::json!({"names":{"alice":account().hex()}}).to_string();
    let padding = " ".repeat(MAX_RESPONSE_BYTES - valid.len());
    let full = valid + &padding;
    assert_eq!(
        identifier
            .exchange("example.test", "200 OK", &full)
            .await
            .unwrap(),
        account()
    );
    let oversized = identifier
        .exchange("example.test", "200 OK", &(full + " "))
        .await
        .unwrap_err();
    assert!(oversized.to_string().contains("exceeds"));
}

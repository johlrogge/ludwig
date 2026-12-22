//! HTTPS for a server on the local network, from a certificate authority of its own.
//!
//! [`load_or_make`] makes the authority on first use, constrained to the names it is given
//! and to no IP address, so that a device that trusts it trusts it for those names only.
//! The server's certificate is made from it, and made again when the names change, and
//! before it expires: at the next start, or when [`Certificate::renew_at`] is called, which
//! the server's configuration picks up at once. Nothing here knows what the server is for.
//!
//! The files, in the directory given: `ca.crt` (to install on each device), `ca.key`, and
//! `server.pem`, the server's certificate and its key in one file, so that they are always
//! written together. The keys are only for the owner to read.

use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    NameConstraints, PublicKeyData,
};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use x509_parser::certificate::X509Certificate;
use x509_parser::extensions::GeneralName;

/// How long the authority lasts: a device installs it once.
pub const CA_LIFETIME: Duration = Duration::days(3650);

/// How long a server certificate lasts: Apple's devices refuse one of more than 398 days.
pub const SERVER_LIFETIME: Duration = Duration::days(397);

/// A server certificate with less than this left is made again.
pub const RENEW_BEFORE: Duration = Duration::days(30);

const CA_CERT: &str = "ca.crt";
const CA_KEY: &str = "ca.key";
const SERVER: &str = "server.pem";
const KEY_BEGINS: &str = "-----BEGIN PRIVATE KEY-----";

/// What a server needs, and what a device needs to trust it.
pub struct Tls {
    /// No ALPN protocols yet: the server says what it speaks.
    pub config: ServerConfig,
    /// The authority's, to compare with what a device shows when installing it.
    pub fingerprint: Fingerprint,
    /// The authority's certificate, to install on each device.
    pub ca_pem: String,
    /// What `config` serves, and renews it.
    pub certificate: Certificate,
    /// Whether an authority was there, and another one was made in its place: every device
    /// must install the new one.
    pub replaced: bool,
}

/// The server certificate that a configuration from [`load_or_make`] serves. Clones are
/// the same.
#[derive(Clone)]
pub struct Certificate(Arc<Serving>);

struct Serving {
    dir: PathBuf,
    names: Vec<String>,
    ca: Ca,
    current: Mutex<Current>,
}

struct Current {
    key: Arc<CertifiedKey>,
    not_after: OffsetDateTime,
}

impl Certificate {
    /// Make a new server certificate if the one served has less than [`RENEW_BEFORE`] left at
    /// `now`; from then on it is served. When the one served expires, either way.
    pub fn renew_at(&self, now: OffsetDateTime) -> Result<OffsetDateTime, TlsError> {
        let Serving { dir, names, ca, .. } = &*self.0;
        let mut current = self.current();
        if current.not_after - now > RENEW_BEFORE {
            return Ok(current.not_after);
        }
        let server = Server::make(dir, ca, names, now)?;
        *current = server.current()?;
        Ok(current.not_after)
    }

    /// When the one served expires.
    pub fn not_after(&self) -> OffsetDateTime {
        self.current().not_after
    }

    fn current(&self) -> MutexGuard<'_, Current> {
        self.0.current.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl fmt::Debug for Certificate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Certificate({:?})", self.0.names)
    }
}

impl ResolvesServerCert for Certificate {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current().key.clone())
    }
}

/// The SHA-256 of a certificate, as uppercase hex pairs with colons between them, the way
/// phones and browsers show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint(String);

impl Fingerprint {
    fn of(der: &[u8]) -> Self {
        let hex: Vec<String> = Sha256::digest(der)
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect();
        Self(hex.join(":"))
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("{}: {cause}", .path.display())]
    Io { path: PathBuf, cause: io::Error },
    #[error(
        "{}: {why}; to start over, remove the directory, and install the new authority on each device",
        .path.display()
    )]
    Bad { path: PathBuf, why: String },
    #[error("cannot make a certificate: {0}")]
    Make(#[from] rcgen::Error),
    #[error("cannot use the certificate: {0}")]
    Rustls(#[from] rustls::Error),
    #[error("a certificate needs at least one name")]
    NoNames,
}

/// What [`load_or_make_at`] does, now.
pub fn load_or_make(dir: &Path, names: &[String]) -> Result<Tls, TlsError> {
    load_or_make_at(dir, names, OffsetDateTime::now_utc())
}

/// The authority in `dir`, or a new one if there is none or it doesn't cover every name in
/// `names`; a server certificate for exactly `names`, from it, that has at least
/// [`RENEW_BEFORE`] left at `now`.
pub fn load_or_make_at(dir: &Path, names: &[String], now: OffsetDateTime) -> Result<Tls, TlsError> {
    if names.is_empty() {
        return Err(TlsError::NoNames);
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|cause| io_error(dir, cause))?;
    let (ca, replaced) = match Ca::load(dir)? {
        Some(ca) if ca.fits(names) => (ca, false),
        old => (Ca::make(dir, names, now)?, old.is_some()),
    };
    let server = match Server::load(dir, &ca)? {
        Some(server) if server.fits(names, now) => server,
        _ => Server::make(dir, &ca, names, now)?,
    };
    let (fingerprint, ca_pem) = (Fingerprint::of(&ca.der), ca.pem.clone());
    let certificate = Certificate(Arc::new(Serving {
        dir: dir.to_owned(),
        names: names.to_vec(),
        current: Mutex::new(server.current()?),
        ca,
    }));
    let config = ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(certificate.clone()));
    Ok(Tls {
        config,
        fingerprint,
        ca_pem,
        certificate,
        replaced,
    })
}

/// Only these names and their subdomains, and no IP address at all: a certificate for one
/// would be as good as one for a name.
fn constraints(names: &[String]) -> NameConstraints {
    let nowhere = [
        CidrSubnet::from_v4_prefix([0; 4], 0),
        CidrSubnet::from_v6_prefix([0; 16], 0),
    ];
    NameConstraints {
        permitted_subtrees: names.iter().cloned().map(GeneralSubtree::DnsName).collect(),
        excluded_subtrees: nowhere.map(GeneralSubtree::IpAddress).into(),
    }
}

struct Ca {
    pem: String,
    der: Vec<u8>,
    key: KeyPair,
    /// The names it may vouch for, and their subdomains.
    permitted: Vec<String>,
    /// Whether it may vouch for no IP address.
    excludes_addresses: bool,
}

impl Ca {
    /// `None` if there is no authority yet.
    fn load(dir: &Path) -> Result<Option<Self>, TlsError> {
        let Some(pem) = read(&dir.join(CA_CERT))? else {
            return Ok(None);
        };
        let key_path = dir.join(CA_KEY);
        let key = read(&key_path)?.ok_or_else(|| bad(&key_path, "missing"))?;
        let key = KeyPair::from_pem(&key).map_err(|e| bad(&key_path, e))?;
        let path = dir.join(CA_CERT);
        let der = der_of(&path, &pem)?;
        let cert = parse(&path, &der)?;
        if cert.public_key().raw != key.subject_public_key_info() {
            return Err(bad(&key_path, "not the key of ca.crt"));
        }
        let permitted = permitted(&cert).map_err(|why| bad(&path, why))?;
        let excludes_addresses = excludes_addresses(&cert).map_err(|why| bad(&path, why))?;
        Ok(Some(Self {
            pem,
            der,
            key,
            permitted,
            excludes_addresses,
        }))
    }

    fn make(dir: &Path, names: &[String], now: OffsetDateTime) -> Result<Self, TlsError> {
        Self::make_with(dir, names, now, Some(constraints(names)))
    }

    fn make_with(
        dir: &Path,
        names: &[String],
        now: OffsetDateTime,
        constraints: Option<NameConstraints>,
    ) -> Result<Self, TlsError> {
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::default();
        params.distinguished_name = DistinguishedName::new();
        let common_name = format!("Authority for {}", names[0]);
        params
            .distinguished_name
            .push(DnType::CommonName, common_name);
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let excludes_addresses = constraints
            .as_ref()
            .is_some_and(|c| !c.excluded_subtrees.is_empty());
        params.name_constraints = constraints;
        params.not_before = now - Duration::hours(1);
        params.not_after = now + CA_LIFETIME;
        let cert = params.self_signed(&key)?;
        // The key first: a certificate without its key would stop the next start.
        write_private(&dir.join(CA_KEY), &key.serialize_pem())?;
        write(&dir.join(CA_CERT), &cert.pem())?;
        Ok(Self {
            pem: cert.pem(),
            der: cert.der().to_vec(),
            key,
            permitted: names.to_vec(),
            excludes_addresses,
        })
    }

    /// Whether it vouches for all of `names`, and for no IP address.
    fn fits(&self, names: &[String]) -> bool {
        self.excludes_addresses && names.iter().all(|name| self.covers(name))
    }

    fn covers(&self, name: &str) -> bool {
        self.permitted
            .iter()
            .any(|base| name == base || name.ends_with(&format!(".{base}")))
    }

    fn issuer(&self) -> Result<Issuer<'static, &KeyPair>, TlsError> {
        Ok(Issuer::from_ca_cert_der(
            &CertificateDer::from(self.der.as_slice()),
            &self.key,
        )?)
    }
}

/// The DNS names an authority's name constraints permit.
fn permitted(cert: &X509Certificate) -> Result<Vec<String>, String> {
    let constraints = cert.name_constraints().map_err(|e| e.to_string())?;
    let subtrees = constraints.and_then(|c| c.value.permitted_subtrees.as_ref());
    let subtrees = subtrees.ok_or("the authority is not constrained to names")?;
    Ok(subtrees
        .iter()
        .filter_map(|subtree| match subtree.base {
            GeneralName::DNSName(name) => Some(name.to_owned()),
            _ => None,
        })
        .collect())
}

/// Whether an authority's name constraints exclude every IPv4 and IPv6 address.
fn excludes_addresses(cert: &X509Certificate) -> Result<bool, String> {
    let constraints = cert.name_constraints().map_err(|e| e.to_string())?;
    let subtrees = constraints.and_then(|c| c.value.excluded_subtrees.as_ref());
    let excluded = |all: &[u8]| {
        subtrees.is_some_and(|subtrees| {
            subtrees
                .iter()
                .any(|subtree| matches!(subtree.base, GeneralName::IPAddress(a) if a == all))
        })
    };
    Ok(excluded(&[0; 8]) && excluded(&[0; 32]))
}

struct Server {
    der: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    names: Vec<String>,
    not_after: OffsetDateTime,
}

impl Server {
    /// `None` if there is none that can be used: none at all, one that can't be read, one
    /// whose key isn't its own, or one that isn't from `ca`. Then a new one is made.
    fn load(dir: &Path, ca: &Ca) -> Result<Option<Self>, TlsError> {
        let path = dir.join(SERVER);
        let Some(text) = read(&path)? else {
            return Ok(None);
        };
        let Some(at) = text.find(KEY_BEGINS) else {
            return Ok(None);
        };
        let (pem, key) = text.split_at(at);
        let (Ok(key), Ok(der)) = (KeyPair::from_pem(key), der_of(&path, pem)) else {
            return Ok(None);
        };
        let Ok(cert) = parse(&path, &der) else {
            return Ok(None);
        };
        let from_ca = parse(&dir.join(CA_CERT), &ca.der)?;
        let own_key = cert.public_key().raw == key.subject_public_key_info();
        if !own_key || cert.verify_signature(Some(from_ca.public_key())).is_err() {
            return Ok(None);
        }
        let mut names: Vec<String> = match cert.subject_alternative_name() {
            Ok(Some(san)) => san
                .value
                .general_names
                .iter()
                .filter_map(|name| match name {
                    GeneralName::DNSName(name) => Some((*name).to_owned()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        names.sort();
        let not_after = cert.validity().not_after.to_datetime();
        Ok(Some(Self {
            der: CertificateDer::from(der),
            key: PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            names,
            not_after,
        }))
    }

    fn current(self) -> Result<Current, TlsError> {
        let key = provider().key_provider.load_private_key(self.key)?;
        Ok(Current {
            key: Arc::new(CertifiedKey::new(vec![self.der], key)),
            not_after: self.not_after,
        })
    }

    fn fits(&self, names: &[String], now: OffsetDateTime) -> bool {
        let mut wanted = names.to_vec();
        wanted.sort();
        wanted.dedup();
        self.names == wanted && self.not_after - now > RENEW_BEFORE
    }

    fn make(dir: &Path, ca: &Ca, names: &[String], now: OffsetDateTime) -> Result<Self, TlsError> {
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::new(names.to_vec())?;
        params.distinguished_name = DistinguishedName::new();
        params
            .distinguished_name
            .push(DnType::CommonName, names[0].clone());
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        params.not_before = now - Duration::hours(1);
        params.not_after = now + SERVER_LIFETIME;
        let cert = params.signed_by(&key, &ca.issuer()?)?;
        let both = format!("{}{}", cert.pem(), key.serialize_pem());
        debug_assert!(both.contains(KEY_BEGINS), "rcgen writes PKCS#8");
        write_private(&dir.join(SERVER), &both)?;
        let mut names = names.to_vec();
        names.sort();
        names.dedup();
        Ok(Self {
            der: cert.der().clone(),
            key: PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            names,
            not_after: params.not_after,
        })
    }
}

fn der_of(path: &Path, pem: &str) -> Result<Vec<u8>, TlsError> {
    let (_, pem) = x509_parser::pem::parse_x509_pem(pem.as_bytes()).map_err(|e| bad(path, e))?;
    Ok(pem.contents)
}

fn parse<'a>(path: &Path, der: &'a [u8]) -> Result<X509Certificate<'a>, TlsError> {
    let (_, cert) = x509_parser::parse_x509_certificate(der).map_err(|e| bad(path, e))?;
    Ok(cert)
}

fn read(path: &Path) -> Result<Option<String>, TlsError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(cause) => Err(io_error(path, cause)),
    }
}

fn write(path: &Path, text: &str) -> Result<(), TlsError> {
    write_with_mode(path, text, 0o644)
}

fn write_private(path: &Path, text: &str) -> Result<(), TlsError> {
    write_with_mode(path, text, 0o600)
}

/// Whole or not at all: through a file beside it, which is made with the mode.
fn write_with_mode(path: &Path, text: &str, mode: u32) -> Result<(), TlsError> {
    let partial = path.with_extension("partial");
    let _ = fs::remove_file(&partial);
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&partial)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        });
    written.map_err(|cause| io_error(&partial, cause))?;
    fs::rename(&partial, path).map_err(|cause| io_error(path, cause))
}

fn io_error(path: &Path, cause: io::Error) -> TlsError {
    let path = path.to_owned();
    TlsError::Io { path, cause }
}

fn bad(path: &Path, why: impl ToString) -> TlsError {
    let (path, why) = (path.to_owned(), why.to_string());
    TlsError::Bad { path, why }
}

#[cfg(test)]
mod tests;

/// The cryptography that rustls uses here: ring. rustls deprecates it for lacking
/// post-quantum key exchange; aws-lc-rs has that, but not yet in a version that resolves
/// in this workspace.
#[expect(deprecated, reason = "no post-quantum key exchange yet")]
pub fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

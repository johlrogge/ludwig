use super::*;
use std::os::unix::fs::PermissionsExt;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, ServerConnection};

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|&n| n.to_owned()).collect()
}

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_797_933_600).unwrap() // 2026-12-22
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Whether a client that trusts only `ca_pem` completes a handshake with `server` for `name`.
fn connects(ca_pem: &str, server: ServerConfig, name: &str) -> Result<(), rustls::Error> {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(
            der_of(Path::new("ca"), ca_pem).unwrap(),
        ))
        .unwrap();
    let provider = Arc::new(provider());
    let client = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from(name.to_owned()).unwrap();
    let mut client = ClientConnection::new(Arc::new(client), name).unwrap();
    let mut server = ServerConnection::new(Arc::new(server)).unwrap();
    for _ in 0..10 {
        let mut wire = Vec::new();
        client.write_tls(&mut wire).unwrap();
        server.read_tls(&mut wire.as_slice()).unwrap();
        server.process_new_packets()?;
        let mut wire = Vec::new();
        server.write_tls(&mut wire).unwrap();
        client.read_tls(&mut wire.as_slice()).unwrap();
        client.process_new_packets()?;
        if !client.is_handshaking() && !server.is_handshaking() {
            return Ok(());
        }
    }
    panic!("the handshake never ended")
}

#[test]
fn the_first_use_makes_an_authority_constrained_to_the_names() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("tls");
    let wanted = names(&["host.local", "ludwig.local"]);
    let tls = load_or_make_at(&dir, &wanted, now()).unwrap();

    let ca_der = der_of(&dir, &tls.ca_pem).unwrap();
    let ca = parse(&dir, &ca_der).unwrap();
    assert!(ca.is_ca());
    assert_eq!(permitted(&ca).unwrap(), wanted);
    let constraints = ca.name_constraints().unwrap().unwrap();
    assert!(constraints.critical, "a device must not ignore them");
    assert_eq!(tls.fingerprint, Fingerprint::of(&ca_der));
    assert_eq!(tls.fingerprint.to_string().len(), 32 * 3 - 1);

    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(CA_KEY)), 0o600);
    assert_eq!(mode(&dir.join(SERVER_KEY)), 0o600);
    assert_eq!(fs::read_to_string(dir.join(CA_CERT)).unwrap(), tls.ca_pem);

    let config = || load_or_make_at(&dir, &wanted, now()).unwrap().config;
    assert_eq!(connects(&tls.ca_pem, config(), "host.local"), Ok(()));
    assert_eq!(connects(&tls.ca_pem, config(), "ludwig.local"), Ok(()));
    assert!(connects(&tls.ca_pem, config(), "example.com").is_err());
}

#[test]
fn the_same_authority_and_certificate_are_used_again() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let first = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let server = fs::read_to_string(dir.path().join(SERVER_CERT)).unwrap();
    let later = now() + Duration::days(300);
    let again = load_or_make_at(dir.path(), &wanted, later).unwrap();
    assert_eq!(again.fingerprint, first.fingerprint);
    assert_eq!(
        fs::read_to_string(dir.path().join(SERVER_CERT)).unwrap(),
        server
    );
}

#[test]
fn the_certificate_is_made_again_before_it_expires() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let first = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let server = fs::read_to_string(dir.path().join(SERVER_CERT)).unwrap();
    let soon = now() + SERVER_LIFETIME - RENEW_BEFORE;
    let renewed = load_or_make_at(dir.path(), &wanted, soon).unwrap();
    assert_eq!(renewed.fingerprint, first.fingerprint);
    assert_ne!(
        fs::read_to_string(dir.path().join(SERVER_CERT)).unwrap(),
        server
    );
}

#[test]
fn a_name_the_authority_doesnt_cover_needs_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let both = names(&["host.local", "ludwig.local"]);
    let first = load_or_make_at(dir.path(), &both, now()).unwrap();
    let fewer = load_or_make_at(dir.path(), &names(&["ludwig.local"]), now()).unwrap();
    assert_eq!(fewer.fingerprint, first.fingerprint);
    assert_eq!(
        connects(&fewer.ca_pem, fewer.config, "ludwig.local"),
        Ok(())
    );

    let renamed = load_or_make_at(dir.path(), &names(&["other.local"]), now()).unwrap();
    assert_ne!(renamed.fingerprint, first.fingerprint);
    assert_eq!(
        connects(&renamed.ca_pem, renamed.config, "other.local"),
        Ok(())
    );
}

#[test]
fn a_broken_file_is_an_error_and_nothing_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let first = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    fs::write(dir.path().join(CA_KEY), "rubbish").unwrap();
    let error = load_or_make_at(dir.path(), &wanted, now()).err().unwrap();
    assert!(
        matches!(&error, TlsError::Bad { path, .. } if path.ends_with(CA_KEY)),
        "{error}"
    );
    let ca = fs::read_to_string(dir.path().join(CA_CERT)).unwrap();
    assert_eq!(ca, first.ca_pem);
    assert!(matches!(
        load_or_make_at(dir.path(), &[], now()),
        Err(TlsError::NoNames)
    ));
}

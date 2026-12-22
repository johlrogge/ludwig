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
    assert_eq!(mode(&dir.join(SERVER)), 0o600);
    assert_eq!(fs::read_to_string(dir.join(CA_CERT)).unwrap(), tls.ca_pem);

    assert!(excludes_addresses(&ca).unwrap());
    let config = || load_or_make_at(&dir, &wanted, now()).unwrap().config;
    assert_eq!(connects(&tls.ca_pem, config(), "host.local"), Ok(()));
    assert_eq!(connects(&tls.ca_pem, config(), "ludwig.local"), Ok(()));
    assert!(connects(&tls.ca_pem, config(), "example.com").is_err());
}

/// A server with a certificate for `name` from `ca`, which is in `dir`.
fn signed_for(ca: &Ca, dir: &Path, name: &str) -> ServerConfig {
    let server = Server::make(dir, ca, &names(&[name]), now()).unwrap();
    ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![server.der], server.key)
        .unwrap()
}

fn refused_by_constraints(outcome: Result<(), rustls::Error>) -> bool {
    use rustls::{CertificateError, Error};
    matches!(
        outcome,
        Err(Error::InvalidCertificate(CertificateError::Other(ref e)))
            if format!("{e:?}").contains("NameConstraintViolation")
    )
}

#[test]
fn the_authority_vouches_for_no_other_name_and_no_address() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let tls = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let ca = Ca::load(dir.path()).unwrap().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    for name in ["example.com", "127.0.0.1", "::1"] {
        let server = signed_for(&ca, elsewhere.path(), name);
        let outcome = connects(&tls.ca_pem, server, name);
        assert!(
            refused_by_constraints(outcome.clone()),
            "{name}: {outcome:?}"
        );
    }

    // The same, from authorities that lack the constraints, are taken: what refuses them
    // above is the constraints, and nothing else.
    let permitted_only = NameConstraints {
        excluded_subtrees: Vec::new(),
        ..constraints(&wanted)
    };
    for (constraints, name) in [(None, "example.com"), (Some(permitted_only), "127.0.0.1")] {
        let lax = tempfile::tempdir().unwrap();
        let ca = Ca::make_with(lax.path(), &wanted, now(), constraints).unwrap();
        let server = signed_for(&ca, elsewhere.path(), name);
        assert_eq!(connects(&ca.pem, server, name), Ok(()), "{name}");
        assert!(!ca.fits(&wanted), "a new one is made in its place");
    }
}

#[test]
fn an_authority_from_before_the_address_constraints_is_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let permitted_only = NameConstraints {
        excluded_subtrees: Vec::new(),
        ..constraints(&wanted)
    };
    let old = Ca::make_with(dir.path(), &wanted, now(), Some(permitted_only)).unwrap();
    let tls = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    assert_ne!(tls.fingerprint, Fingerprint::of(&old.der));
    assert!(tls.replaced);
    assert!(Ca::load(dir.path()).unwrap().unwrap().fits(&wanted));
}

#[test]
fn a_running_server_renews_its_certificate_and_serves_the_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let tls = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let config = Arc::new(tls.config);
    let first = tls.certificate.not_after();
    assert_eq!(first, now() + SERVER_LIFETIME);
    let served = || tls.certificate.current().key.cert[0].clone();
    let before = served();
    let early = now() + SERVER_LIFETIME - RENEW_BEFORE - Duration::days(1);
    assert_eq!(tls.certificate.renew_at(early).unwrap(), first);
    assert_eq!(served(), before);

    let due = now() + SERVER_LIFETIME - RENEW_BEFORE;
    let renewed = tls.certificate.renew_at(due).unwrap();
    assert_eq!(renewed, due + SERVER_LIFETIME);
    assert_ne!(served(), before);
    let on_disk = fs::read_to_string(dir.path().join(SERVER)).unwrap();
    assert_eq!(der_of(dir.path(), &on_disk).unwrap(), served().to_vec());
    // A device that connects gets the new one, from the same configuration: the one whose
    // time hasn't come yet, as the clock here is real.
    let config = Arc::try_unwrap(config).ok().unwrap();
    let not_before = rustls::pki_types::UnixTime::since_unix_epoch(std::time::Duration::from_secs(
        (due - Duration::hours(1)).unix_timestamp() as u64,
    ));
    assert!(matches!(
        connects(&tls.ca_pem, config, "host.local"),
        Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::NotValidYetContext { not_before: at, .. }
        )) if at == not_before
    ));
}

#[test]
fn a_renewal_that_cant_be_stored_keeps_serving_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let tls = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let first = tls.certificate.not_after();
    let mut readonly = fs::metadata(dir.path()).unwrap().permissions();
    readonly.set_mode(0o500);
    fs::set_permissions(dir.path(), readonly).unwrap();
    let due = now() + SERVER_LIFETIME - RENEW_BEFORE;
    let failed = tls.certificate.renew_at(due);
    let mut writable = fs::metadata(dir.path()).unwrap().permissions();
    writable.set_mode(0o700);
    fs::set_permissions(dir.path(), writable).unwrap();
    assert!(matches!(failed, Err(TlsError::Io { .. })), "{failed:?}");
    assert_eq!(tls.certificate.not_after(), first);
}

#[test]
fn the_same_authority_and_certificate_are_used_again() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let first = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let server = fs::read_to_string(dir.path().join(SERVER)).unwrap();
    let later = now() + Duration::days(300);
    let again = load_or_make_at(dir.path(), &wanted, later).unwrap();
    assert_eq!(again.fingerprint, first.fingerprint);
    assert_eq!(fs::read_to_string(dir.path().join(SERVER)).unwrap(), server);
}

#[test]
fn the_certificate_is_made_again_before_it_expires() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    let first = load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let server = fs::read_to_string(dir.path().join(SERVER)).unwrap();
    let soon = now() + SERVER_LIFETIME - RENEW_BEFORE;
    let renewed = load_or_make_at(dir.path(), &wanted, soon).unwrap();
    assert_eq!(renewed.fingerprint, first.fingerprint);
    assert_ne!(fs::read_to_string(dir.path().join(SERVER)).unwrap(), server);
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

#[test]
fn a_server_key_that_isnt_its_certificates_is_made_again_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let wanted = names(&["host.local"]);
    load_or_make_at(dir.path(), &wanted, now()).unwrap();
    let file = dir.path().join(SERVER);
    let first = fs::read_to_string(&file).unwrap();
    let (cert, _) = first.split_at(first.find(KEY_BEGINS).unwrap());
    let other = KeyPair::generate().unwrap().serialize_pem();
    for broken in [format!("{cert}{other}"), cert.to_owned(), "rubbish".into()] {
        fs::write(&file, &broken).unwrap();
        let tls = load_or_make_at(dir.path(), &wanted, now()).unwrap();
        let made = fs::read_to_string(&file).unwrap();
        assert_ne!(made, broken);
        assert!(!tls.replaced, "the authority stays");
        assert_eq!(connects(&tls.ca_pem, tls.config, "host.local"), Ok(()));
    }
}

#[test]
fn a_new_authority_in_place_of_one_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let first = load_or_make_at(dir.path(), &names(&["host.local"]), now()).unwrap();
    assert!(!first.replaced, "the first is no replacement");
    let again = load_or_make_at(dir.path(), &names(&["host.local"]), now()).unwrap();
    assert!(!again.replaced);
    let renamed = load_or_make_at(dir.path(), &names(&["other.local"]), now()).unwrap();
    assert!(renamed.replaced);
    assert_ne!(renamed.fingerprint, first.fingerprint);
}

//! Dedicated web identity. Never reuse or export the pairing private key.
use super::*;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa,
    KeyPair, KeyUsagePurpose, NameConstraints,
};
use std::fs;
use time::{Duration, OffsetDateTime};
use tokio_rustls::rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    version::TLS13,
};

#[derive(serde::Serialize, serde::Deserialize)]
struct Authority {
    name: String,
    created: i64,
    key: Vec<u8>,
    cert: Vec<u8>,
}

impl Authority {
    fn params(name: &str, created: i64) -> Result<CertificateParams> {
        let mut p = CertificateParams::default();
        p.distinguished_name = rcgen::DistinguishedName::new();
        p.distinguished_name
            .push(DnType::CommonName, format!("AMP Verse Local CA · {name}"));
        p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        p.not_before = OffsetDateTime::from_unix_timestamp(created).map_err(|_| failed())?
            - Duration::minutes(5);
        p.not_after = p.not_before + Duration::days(3652);
        let mut permitted = vec![GeneralSubtree::DnsName(format!("{name}.local"))];
        for net in ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fd00::/8"] {
            permitted.push(GeneralSubtree::IpAddress(
                net.parse().map_err(|_| failed())?,
            ));
        }
        p.name_constraints = Some(NameConstraints {
            permitted_subtrees: permitted,
            excluded_subtrees: vec![],
        });
        Ok(p)
    }
    fn load(profile: &Path, name: &str) -> Result<Self> {
        let secrets = profile.join("secrets");
        let dir = secrets.join("web-ca");
        for path in [&secrets, &dir] {
            fs::create_dir_all(path).map_err(|_| failed())?;
            if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
                return Err(failed());
            }
        }
        transport::storage::protect(&dir, true)?;
        let path = dir.join("identity.json");
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() && m.len() <= 65536 => {
                transport::storage::protect(&path, false)?;
                serde_json::from_slice(&fs::read(path).map_err(|_| failed())?).map_err(|_| failed())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = KeyPair::generate().map_err(|_| failed())?;
                let name = pair_link::slug(name);
                let created = OffsetDateTime::now_utc().unix_timestamp();
                let cert = Self::params(&name, created)?
                    .self_signed(&key)
                    .map_err(|_| failed())?;
                let identity = Self {
                    name,
                    created,
                    key: key.serialize_der(),
                    cert: cert.der().to_vec(),
                };
                let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
                transport::storage::protect(file.path(), false)?;
                serde_json::to_writer(&mut file, &identity).map_err(|_| failed())?;
                file.as_file().sync_all().map_err(|_| failed())?;
                file.persist_noclobber(path).map_err(|_| failed())?;
                Ok(identity)
            }
            _ => Err(failed()),
        }
    }
}
pub(super) struct Identity {
    pub config: ServerConfig,
    pub leaf: String,
    pub root: String,
}
pub(super) fn issue(profile: &Path, name: &str, address: IpAddr) -> Result<Identity> {
    let ca = Authority::load(profile, name)?;
    let key = KeyPair::try_from(ca.key).map_err(|_| failed())?;
    let issuer = Authority::params(&ca.name, ca.created)?
        .self_signed(&key)
        .map_err(|_| failed())?;
    let mut sans = vec![format!("{}.local", ca.name), address.to_string()];
    for iface in if_addrs::get_if_addrs().map_err(|_| failed())? {
        let ip = iface.ip();
        if lan(ip) && !ip.is_loopback() && !sans.contains(&ip.to_string()) {
            sans.push(ip.to_string());
        }
    }
    let mut p = CertificateParams::new(sans).map_err(|_| failed())?;
    p.not_before = OffsetDateTime::now_utc() - Duration::minutes(5);
    p.not_after = p.not_before + Duration::days(397);
    if p.not_after > issuer.params().not_after {
        return Err(failed());
    }
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    let leaf_key = KeyPair::generate().map_err(|_| failed())?;
    let cert = p
        .signed_by(&leaf_key, &issuer, &key)
        .map_err(|_| failed())?;
    let config = ServerConfig::builder_with_provider(transport::provider())
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| failed())?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert.der().to_vec())],
            PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into(),
        )
        .map_err(|_| failed())?;
    Ok(Identity {
        config,
        leaf: STANDARD.encode(cert.der()),
        root: STANDARD.encode(ca.cert),
    })
}

#[test]
fn per_install_authority_survives_restart_but_leaf_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let ip = "192.168.1.12".parse().unwrap();
    let first = issue(tmp.path(), "Office", ip).unwrap();
    let second = issue(tmp.path(), "Office", ip).unwrap();
    assert_eq!(first.root, second.root);
    assert_ne!(first.leaf, second.leaf);
    use tokio_rustls::rustls::{
        RootCertStore,
        client::{WebPkiServerVerifier, danger::ServerCertVerifier},
        pki_types::{ServerName, UnixTime},
    };
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(STANDARD.decode(&first.root).unwrap()))
        .unwrap();
    let verifier = WebPkiServerVerifier::builder_with_provider(
        std::sync::Arc::new(roots),
        transport::provider(),
    )
    .build()
    .unwrap();
    let leaf = CertificateDer::from(STANDARD.decode(&second.leaf).unwrap());
    verifier
        .verify_server_cert(
            &leaf,
            &[],
            &ServerName::IpAddress(ip.into()),
            &[],
            UnixTime::now(),
        )
        .unwrap();
    let ca = Authority::load(tmp.path(), "Office").unwrap();
    let key = KeyPair::try_from(ca.key).unwrap();
    let issuer = Authority::params(&ca.name, ca.created)
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let bad_name = CertificateParams::new(vec!["example.com".to_owned()])
        .unwrap()
        .signed_by(&KeyPair::generate().unwrap(), &issuer, &key)
        .unwrap();
    let public = ServerName::try_from("example.com").unwrap();
    assert!(
        verifier
            .verify_server_cert(bad_name.der(), &[], &public, &[], UnixTime::now())
            .is_err()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(tmp.path().join("secrets/web-ca/identity.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

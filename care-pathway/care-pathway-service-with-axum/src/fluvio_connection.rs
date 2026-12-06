//! How the Fluvio connection is secured (repo `tasks.md` BUS-4).
//!
//! The client library connects in clear unless told otherwise, and an event
//! carries a record's id, its label and the actor. So a broker that is not on
//! this host needs TLS, or an explicit decision to go without.
//!
//! The library's verified TLS is mutual: it needs the broker's CA and a client
//! certificate and key. It names each SPU as `<spu>.<domain>`, so the
//! broker's certificate must cover those names too.

use std::net::IpAddr;
use std::path::PathBuf;

/// This service's variable prefix.
const PREFIX: &str = "CARE_PATHWAY";

/// How to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Security {
    /// TLS that verifies the broker and presents a client certificate.
    Tls {
        /// The name the broker's certificate is checked against.
        domain: String,
        /// The CA that signed the broker's certificate (PEM).
        ca: PathBuf,
        /// This client's certificate (PEM).
        cert: PathBuf,
        /// This client's private key (PEM).
        key: PathBuf,
    },
    /// No TLS: a broker on this host, or one allowed explicitly.
    Plaintext,
}

/// The connection variables, as found in the environment.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// `<PREFIX>_FLUVIO_TLS_DOMAIN`.
    pub domain: Option<String>,
    /// `<PREFIX>_FLUVIO_TLS_CA_FILE`.
    pub ca_file: Option<String>,
    /// `<PREFIX>_FLUVIO_TLS_CERT_FILE`.
    pub cert_file: Option<String>,
    /// `<PREFIX>_FLUVIO_TLS_KEY_FILE`.
    pub key_file: Option<String>,
    /// `<PREFIX>_FLUVIO_ALLOW_INSECURE=true`.
    pub allow_insecure: bool,
}

impl Settings {
    /// Read the variables; blank counts as unset.
    #[must_use]
    pub fn from_env() -> Self {
        let read = |name: &str| {
            std::env::var(format!("{PREFIX}_FLUVIO_{name}"))
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        Self {
            domain: read("TLS_DOMAIN"),
            ca_file: read("TLS_CA_FILE"),
            cert_file: read("TLS_CERT_FILE"),
            key_file: read("TLS_KEY_FILE"),
            allow_insecure: read("ALLOW_INSECURE").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        }
    }

    /// Decide how to connect to `endpoint`.
    ///
    /// # Errors
    ///
    /// When only some TLS variables are set, a named file cannot be opened,
    /// or the broker is remote with neither TLS nor the explicit opt-out.
    pub fn security(&self, endpoint: &str) -> Result<Security, String> {
        match (&self.domain, &self.ca_file, &self.cert_file, &self.key_file) {
            (Some(domain), Some(ca), Some(cert), Some(key)) => {
                for (name, path) in [("CA", ca), ("CERT", cert), ("KEY", key)] {
                    std::fs::File::open(path).map_err(|e| {
                        format!("{PREFIX}_FLUVIO_TLS_{name}_FILE cannot be opened: {e}")
                    })?;
                }
                Ok(Security::Tls {
                    domain: domain.clone(),
                    ca: ca.into(),
                    cert: cert.into(),
                    key: key.into(),
                })
            }
            (None, None, None, None) if is_loopback(endpoint) || self.allow_insecure => {
                Ok(Security::Plaintext)
            }
            (None, None, None, None) => Err(format!(
                "{PREFIX}_FLUVIO_ENDPOINT is not on this host and no TLS is configured: set \
                 {PREFIX}_FLUVIO_TLS_DOMAIN, _TLS_CA_FILE, _TLS_CERT_FILE and _TLS_KEY_FILE, \
                 or {PREFIX}_FLUVIO_ALLOW_INSECURE=true to send events in clear"
            )),
            _ => Err(format!(
                "set all of {PREFIX}_FLUVIO_TLS_DOMAIN, _TLS_CA_FILE, _TLS_CERT_FILE and \
                 _TLS_KEY_FILE, or none of them"
            )),
        }
    }
}

fn is_loopback(endpoint: &str) -> bool {
    let endpoint = endpoint.trim();
    let host = match endpoint.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or(rest, |(host, _)| host),
        None => endpoint.rsplit_once(':').map_or(endpoint, |(host, _)| host),
    };
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Check the environment for `endpoint` before starting anything, warning
/// when events will cross a network in clear.
///
/// # Errors
///
/// As [`Settings::security`].
pub fn check(endpoint: &str) -> Result<(), String> {
    let security = Settings::from_env().security(endpoint)?;
    if security == Security::Plaintext && !is_loopback(endpoint) {
        tracing::warn!(
            endpoint,
            "connecting to a remote Fluvio broker without TLS, as allowed"
        );
    }
    Ok(())
}

/// The client configuration for `endpoint`.
#[cfg(feature = "fluvio")]
#[must_use]
pub fn client_config(endpoint: &str, security: Security) -> fluvio::FluvioConfig {
    use fluvio::config::{TlsPaths, TlsPolicy};

    let config = fluvio::FluvioConfig::new(endpoint);
    match security {
        Security::Plaintext => config,
        Security::Tls {
            domain,
            ca,
            cert,
            key,
        } => config.with_tls(TlsPolicy::from(TlsPaths {
            domain,
            key,
            cert,
            ca_cert: ca,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tls() -> Settings {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").to_owned();
        Settings {
            domain: Some("broker.example".to_owned()),
            ca_file: Some(file.clone()),
            cert_file: Some(file.clone()),
            key_file: Some(file),
            allow_insecure: false,
        }
    }

    #[test]
    fn a_remote_broker_without_tls_is_refused_unless_allowed() {
        let none = Settings::default();
        for remote in [
            "broker.example:9003",
            "10.0.0.5:9003",
            "localhost.example:9003",
            "[2001:db8::1]:9003",
        ] {
            assert!(none.security(remote).is_err(), "{remote}");
        }
        let allowed = Settings {
            allow_insecure: true,
            ..Settings::default()
        };
        assert_eq!(
            allowed.security("broker.example:9003"),
            Ok(Security::Plaintext)
        );
    }

    #[test]
    fn a_broker_on_this_host_needs_no_tls() {
        for local in ["127.0.0.1:9103", "localhost:9003", "[::1]:9003"] {
            assert_eq!(
                Settings::default().security(local),
                Ok(Security::Plaintext),
                "{local}"
            );
        }
    }

    #[test]
    fn complete_tls_settings_are_used_even_with_the_opt_out() {
        let settings = Settings {
            allow_insecure: true,
            ..tls()
        };
        assert!(matches!(
            settings.security("broker.example:9003"),
            Ok(Security::Tls { .. })
        ));
    }

    #[test]
    fn partial_or_unreadable_tls_settings_are_refused_not_downgraded() {
        let partial = Settings {
            key_file: None,
            allow_insecure: true,
            ..tls()
        };
        assert!(partial.security("127.0.0.1:9103").is_err());
        let missing = Settings {
            ca_file: Some("/nonexistent/ca.pem".to_owned()),
            ..tls()
        };
        let reason = missing.security("127.0.0.1:9103").expect_err("refused");
        assert!(
            reason.contains("CARE_PATHWAY_FLUVIO_TLS_CA_FILE"),
            "{reason}"
        );
    }
}

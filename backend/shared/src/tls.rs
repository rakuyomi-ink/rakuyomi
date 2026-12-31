use log::warn;
use once_cell::sync::Lazy;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

/// Global proxy URL configuration. When set, all reqwest clients created
/// through [`client_builder`] will route traffic through this proxy.
static PROXY_URL: RwLock<Option<String>> = RwLock::new(None);

/// Set the global HTTP proxy URL. Pass `None` to disable the proxy.
///
/// This is typically called once at startup from the persisted settings,
/// and again whenever the user updates the proxy setting at runtime.
pub fn set_proxy_url(url: Option<String>) {
    match PROXY_URL.write() {
        Ok(mut guard) => *guard = url,
        Err(e) => warn!("PROXY_URL lock poisoned, cannot update proxy setting: {e}"),
    }
    shared_clients()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn shared_clients() -> &'static RwLock<HashMap<ClientKey, reqwest::Client>> {
    static CLIENTS: Lazy<RwLock<HashMap<ClientKey, reqwest::Client>>> =
        Lazy::new(|| RwLock::new(HashMap::new()));
    &CLIENTS
}

/// Read the currently configured proxy URL, if any.
pub fn proxy_url() -> Option<String> {
    match PROXY_URL.read() {
        Ok(guard) => guard.clone(),
        Err(e) => {
            warn!("PROXY_URL lock poisoned, returning None: {e}");
            None
        }
    }
}

fn client_builder_for_proxy(proxy_url: Option<&str>) -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder()
        .user_agent(concat!("rakuyomi/", env!("CARGO_PKG_VERSION")))
        .use_preconfigured_tls(base_tls_config());
    match proxy_url {
        Some(url) => match reqwest::Proxy::all(url) {
            Ok(proxy) => builder.proxy(proxy),
            Err(e) => {
                warn!("invalid proxy URL: {e}");
                builder
            }
        },
        None => builder,
    }
}

fn base_tls_config() -> rustls::ClientConfig {
    static CONFIG: Lazy<rustls::ClientConfig> = Lazy::new(|| {
        let mut root_store = rustls::RootCertStore::empty();
        root_store.roots = webpki_roots::TLS_SERVER_ROOTS.to_vec();
        base_config_builder()
            .with_root_certificates(root_store)
            .with_no_client_auth()
    });
    CONFIG.clone()
}

fn base_config_builder() -> rustls::ConfigBuilder<rustls::ClientConfig, rustls::WantsVerifier> {
    static PROVIDER: Lazy<Arc<rustls::crypto::CryptoProvider>> =
        Lazy::new(|| Arc::new(rustls::crypto::ring::default_provider()));
    rustls::ClientConfig::builder_with_provider(PROVIDER.clone())
        .with_safe_default_protocol_versions()
        .expect("ring supports all safe default protocol versions")
}

/// Creates a reqwest ClientBuilder configured with the standard WebPKI root trust store
/// and the currently configured global proxy.
pub fn client_builder() -> reqwest::ClientBuilder {
    let proxy = proxy_url();
    client_builder_for_proxy(proxy.as_deref())
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ClientKey {
    proxy: Option<String>,
    timeout: Duration,
    connect_timeout: Option<Duration>,
    user_agent: Option<&'static str>,
}

pub(crate) fn shared_client(
    timeout: Duration,
    connect_timeout: Option<Duration>,
    user_agent: Option<&'static str>,
) -> reqwest::Result<reqwest::Client> {
    let proxy = proxy_url();
    let key = ClientKey {
        proxy: proxy.clone(),
        timeout,
        connect_timeout,
        user_agent,
    };
    if let Some(client) = shared_clients()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        return Ok(client.clone());
    }

    let mut builder = client_builder_for_proxy(proxy.as_deref()).timeout(timeout);
    if let Some(connect_timeout) = connect_timeout {
        builder = builder.connect_timeout(connect_timeout);
    }
    if let Some(user_agent) = user_agent {
        builder = builder.user_agent(user_agent);
    }
    let client = builder.build()?;
    shared_clients()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, client.clone());
    Ok(client)
}

/// Creates a blocking reqwest ClientBuilder configured with the standard
/// WebPKI root trust store and the currently configured global proxy.
pub fn blocking_client_builder() -> reqwest::blocking::ClientBuilder {
    let proxy = proxy_url();
    let builder = reqwest::blocking::Client::builder()
        .user_agent(concat!("rakuyomi/", env!("CARGO_PKG_VERSION")))
        .use_preconfigured_tls(base_tls_config());
    match proxy.as_deref() {
        Some(url) => match reqwest::Proxy::all(url) {
            Ok(proxy) => builder.proxy(proxy),
            Err(e) => {
                warn!("invalid proxy URL: {e}");
                builder
            }
        },
        None => builder,
    }
}

/// Test whether a given proxy URL is reachable by making a lightweight HTTP request
/// through it. Returns `Ok(())` on success, or an error describing what went wrong.
///
/// Uses a clean client without the global proxy to ensure the candidate proxy
/// is tested in isolation.
pub async fn test_proxy(proxy_url: &str) -> anyhow::Result<()> {
    let proxy = reqwest::Proxy::all(proxy_url)?;
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(base_tls_config())
        .proxy(proxy)
        .timeout(std::time::Duration::from_secs(15))
        .build()?;
    let resp = client.get("https://example.com").send().await?;
    if resp.status().is_success() {
        Ok(())
    } else {
        anyhow::bail!("proxy returned HTTP {}", resp.status());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The proxy tests share the global `PROXY_URL`, so they must not run in
    /// parallel or they race each other.
    static PROXY_LOCK: Mutex<()> = Mutex::new(());

    #[tokio::test]
    #[ignore] // requires network
    async fn async_client_builds_and_requests_https() {
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("failed to build async client");
        let resp = client
            .get("https://example.com")
            .send()
            .await
            .expect("async HTTPS request failed");
        assert!(resp.status().is_success());
    }

    #[tokio::test]
    #[ignore] // requires network
    async fn tls_works_without_system_certs() {
        let orig_cert_dir = std::env::var_os("SSL_CERT_DIR");
        let orig_cert_file = std::env::var_os("SSL_CERT_FILE");
        unsafe {
            std::env::set_var("SSL_CERT_DIR", "/nonexistent");
            std::env::set_var("SSL_CERT_FILE", "/nonexistent");
        }
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("failed to build client without system certs");
        let resp = client
            .get("https://example.com")
            .send()
            .await
            .expect("HTTPS request failed without system certs");
        assert!(resp.status().is_success());
        unsafe {
            match orig_cert_dir {
                Some(v) => std::env::set_var("SSL_CERT_DIR", v),
                None => std::env::remove_var("SSL_CERT_DIR"),
            }
            match orig_cert_file {
                Some(v) => std::env::set_var("SSL_CERT_FILE", v),
                None => std::env::remove_var("SSL_CERT_FILE"),
            }
        }
    }

    #[tokio::test]
    #[ignore] // requires network
    async fn invalid_proxy_url_ignored() {
        set_proxy_url(Some("not-a-valid-url".to_string()));
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .expect("builder should succeed even with invalid proxy URL");
        let _ = client.get("https://example.com").send().await;
        set_proxy_url(None);
    }

    #[tokio::test]
    #[ignore] // requires network
    async fn no_proxy_by_default() {
        set_proxy_url(None);
        assert_eq!(proxy_url(), None);
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .expect("builder should succeed without proxy");
        let resp = client.get("https://example.com").send().await;
        assert!(resp.is_ok());
    }

    #[test]
    fn proxy_set_and_get() {
        let _guard = PROXY_LOCK.lock().unwrap();
        set_proxy_url(Some("http://127.0.0.1:8080".to_string()));
        assert_eq!(proxy_url(), Some("http://127.0.0.1:8080".to_string()));
        set_proxy_url(None);
        assert_eq!(proxy_url(), None);
    }

    #[test]
    fn proxy_switching() {
        let _guard = PROXY_LOCK.lock().unwrap();
        set_proxy_url(Some("http://proxy1:8080".to_string()));
        assert_eq!(proxy_url(), Some("http://proxy1:8080".to_string()));
        set_proxy_url(Some("http://proxy2:3128".to_string()));
        assert_eq!(proxy_url(), Some("http://proxy2:3128".to_string()));
        set_proxy_url(None);
        assert_eq!(proxy_url(), None);
    }

    #[tokio::test]
    #[ignore] // requires network
    async fn proxy_applied_to_builder() {
        set_proxy_url(Some("http://127.0.0.1:9999".to_string()));
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .expect("failed to build client with proxy");
        let result = client.get("https://example.com").send().await;
        assert!(
            result.is_err(),
            "request through non-existent proxy should fail"
        );
        set_proxy_url(None);
    }

    #[test]
    fn builder_creates_valid_client() {
        let _guard = PROXY_LOCK.lock().unwrap();
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build();
        assert!(
            client.is_ok(),
            "client_builder should produce a valid client"
        );
    }

    #[test]
    fn shared_client_caches_by_key_and_proxy() {
        let _guard = PROXY_LOCK.lock().unwrap();
        let build = || shared_client(Duration::from_millis(7), None, None).unwrap();
        set_proxy_url(None);
        build();
        build();
        set_proxy_url(Some("http://127.0.0.1:8080".to_string()));
        build();
        set_proxy_url(None);
        assert!(shared_client(
            Duration::from_secs(8),
            Some(Duration::from_secs(1)),
            Some("ua")
        )
        .is_ok());
    }

    #[test]
    fn proxy_builder_creates_valid_client() {
        let _guard = PROXY_LOCK.lock().unwrap();
        set_proxy_url(Some("http://127.0.0.1:8080".to_string()));
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build();
        assert!(
            client.is_ok(),
            "client_builder with proxy should produce a valid client"
        );
        set_proxy_url(None);
    }

    #[test]
    fn invalid_proxy_does_not_break_builder() {
        let _guard = PROXY_LOCK.lock().unwrap();
        set_proxy_url(Some("not-a-valid-url://??".to_string()));
        let client = client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build();
        assert!(
            client.is_ok(),
            "invalid proxy URL should not prevent client creation"
        );
        set_proxy_url(None);
    }
}

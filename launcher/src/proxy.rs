//! The proxy every download and request goes through, when the player needs one: a school's or an
//! office's, or a country where a host is unreachable. The Settings page's Proxy row (kept as
//! `proxy` in `settings.json`) wins; without it the usual `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`
//! and `NO_PROXY` variables apply, so a launcher started from a shell that has them needs nothing.
//!
//! What goes through it: Horizon's releases and the launcher's own update, Minecraft's files and
//! Java from Mojang, Modrinth, CurseForge, Horizon's mod registry, pictures, Microsoft sign-in,
//! Tailscale's API, the jars a modpack import downloads, and the crates and horizon-mixins a
//! native build's Cargo downloads ([`for_programs`]). A local address never does, and the
//! Servers page's calls to a game server's API (`servers.rs`) build their agent without it: they
//! are on loopback and asked every second.
//!
//! Which hosts are reached directly, and how an address is read, are `horizon-port-pack`'s rules
//! (`crates/horizon-port-pack/src/net.rs`): the jars an import fetches are downloaded there, and
//! the same hosts have to be left alone on both sides. This module adds what is the launcher's
//! own — the setting in `settings.json`, kept in memory so a request doesn't read the file — and
//! hands the address to the parts that build their agents.
use crate::backend::Settings;
use rustls::pki_types::CertificateDer;
use rustls::RootCertStore;
use std::io::BufReader;
use std::sync::{Arc, Mutex, MutexGuard};
#[cfg(windows)]
use std::time::{Duration, Instant};

pub type ProxyState = Option<(Option<String>, Option<String>)>;

/// The launcher's setting, as `announce` last read it, or None before it has: a request shouldn't
/// read `settings.json` every time, and an import fetches hundreds of jars.
static SET: Mutex<ProxyState> = Mutex::new(None);

static SHARED_TLS_CONFIG: Mutex<Option<Arc<rustls::ClientConfig>>> = Mutex::new(None);
#[cfg(windows)]
static WINDOWS_PROXY: Mutex<Option<(Instant, Option<WindowsProxy>)>> = Mutex::new(None);
#[cfg(windows)]
const WINDOWS_CACHE_TTL: Duration = Duration::from_secs(2);

/// Manual proxy read from Windows' `Internet Settings` registry key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WindowsProxy {
    default: Option<String>,
    http: Option<String>,
    https: Option<String>,
    socks: Option<String>,
    overrides: Vec<String>,
}

impl WindowsProxy {
    fn for_scheme(&self, scheme: &str) -> Option<&str> {
        if scheme.eq_ignore_ascii_case("http") {
            self.http
                .as_deref()
                .or(self.socks.as_deref())
                .or(self.default.as_deref())
        } else if scheme.eq_ignore_ascii_case("https") {
            self.https
                .as_deref()
                .or(self.socks.as_deref())
                .or(self.default.as_deref())
        } else {
            self.default.as_deref().or(self.socks.as_deref())
        }
    }

    fn bypasses(&self, url: &str) -> bool {
        let Ok(parsed) = reqwest::Url::parse(url) else {
            return false;
        };
        let Some(host) = parsed.host_str() else {
            return false;
        };
        let host = host
            .trim()
            .trim_matches(['[', ']'])
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let port = parsed.port_or_known_default();
        self.overrides
            .iter()
            .any(|rule| windows_override_matches(rule, &host, port))
    }

    fn spec_for(&self, url: &str, scheme: &str) -> Option<String> {
        if self.bypasses(url) {
            return None;
        }
        self.for_scheme(scheme).map(str::to_owned)
    }

    fn no_proxy_env(&self) -> Option<String> {
        if self.overrides.iter().any(|rule| rule.trim() == "*") {
            return Some("*".into());
        }
        let mut entries: Vec<String> = Vec::new();
        let mut push = |value: String| {
            if !entries.iter().any(|existing| existing == &value) {
                entries.push(value);
            }
        };
        for rule in &self.overrides {
            if rule.eq_ignore_ascii_case("<local>") {
                // `NO_PROXY` has no syntax for single-label hosts without dots; only loopback
                // names can be exported to Cargo/libcurl here.
                push("localhost".into());
                push("127.0.0.1".into());
                push("::1".into());
                continue;
            }
            if let Some(mapped) = translate_override_to_no_proxy(rule) {
                push(mapped);
            }
        }
        (!entries.is_empty()).then(|| entries.join(","))
    }

    fn program_env(&self) -> Vec<(&'static str, String)> {
        let upper = std::env::var("NO_PROXY").ok();
        let lower = std::env::var("no_proxy").ok();
        self.program_env_with(upper.as_deref(), lower.as_deref())
    }

    fn program_env_with(
        &self,
        existing_no_proxy: Option<&str>,
        existing_no_proxy_lower: Option<&str>,
    ) -> Vec<(&'static str, String)> {
        let win_no_proxy = self.no_proxy_env();
        let merged = merge_no_proxy(
            existing_no_proxy,
            existing_no_proxy_lower,
            win_no_proxy.as_deref(),
        );
        if merged.as_deref() == Some("*") {
            // Standalone `*` bypasses everything; omit proxy vars rather than sending Cargo
            // through a proxy it should never use.
            return Vec::new();
        }
        let mut vars = Vec::new();
        if let Some(default) = &self.default {
            let addr = crate::downloads::proxy_address(default.clone());
            vars.push(("HTTP_PROXY", addr.clone()));
            vars.push(("HTTPS_PROXY", addr));
        } else {
            if let Some(http) = self.http.as_ref().or(self.socks.as_ref()) {
                vars.push(("HTTP_PROXY", crate::downloads::proxy_address(http.clone())));
            }
            if let Some(https) = self.https.as_ref().or(self.socks.as_ref()) {
                vars.push((
                    "HTTPS_PROXY",
                    crate::downloads::proxy_address(https.clone()),
                ));
            }
        }
        if !vars.is_empty() && win_no_proxy.is_some() {
            if let Some(no_proxy) = merged {
                vars.push(("NO_PROXY", no_proxy.clone()));
                if existing_no_proxy_lower.is_some_and(|v| !v.trim().is_empty()) {
                    // libcurl prefers lowercase `no_proxy` over `NO_PROXY`, so mirror the merged
                    // list when the caller already set `no_proxy`.
                    vars.push(("no_proxy", no_proxy));
                }
            }
        }
        vars
    }

    fn display(&self) -> Option<String> {
        let primary = self
            .https
            .as_deref()
            .or(self.default.as_deref())
            .or(self.http.as_deref())
            .or(self.socks.as_deref())?;
        Some(sanitize_proxy_display(primary))
    }
}

fn sanitize_proxy_display(spec: &str) -> String {
    let Some((scheme, rest)) = spec.split_once("://") else {
        return spec.rsplit_once('@').map_or(spec, |(_, h)| h).to_owned();
    };
    let host = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    format!("{scheme}://{host}")
}

#[cfg(any(windows, test))]
fn normalize_windows_proxy(raw: &str, default_scheme: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let spec = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("{default_scheme}://{trimmed}")
    };
    refuse(&spec).is_none().then_some(spec)
}

#[cfg(any(windows, test))]
fn parse_windows_proxy(server: &str, override_list: Option<&str>) -> Option<WindowsProxy> {
    let server = server.trim();
    if server.is_empty() {
        return None;
    }
    let mut proxy = WindowsProxy::default();
    if server.contains('=') {
        for part in server.split(';') {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            match key.trim().to_ascii_lowercase().as_str() {
                "http" => proxy.http = normalize_windows_proxy(value, "http"),
                "https" => proxy.https = normalize_windows_proxy(value, "http"),
                "socks" => proxy.socks = normalize_windows_proxy(value, "socks5"),
                _ => {}
            }
        }
    } else {
        proxy.default = normalize_windows_proxy(server, "http");
    }
    if proxy.default.is_none()
        && proxy.http.is_none()
        && proxy.https.is_none()
        && proxy.socks.is_none()
    {
        return None;
    }
    if let Some(list) = override_list {
        proxy.overrides = list
            .split(';')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect();
    }
    Some(proxy)
}

fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, ti));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

fn split_override_host_port(rule: &str) -> (&str, Option<&str>) {
    let rule = rule.split_once("://").map_or(rule, |(_, rest)| rest);
    let (pattern_host, pattern_port) = if let Some(rest) = rule.strip_prefix('[') {
        match rest.split_once(']') {
            Some((addr, tail)) => (addr, tail.strip_prefix(':')),
            None => (rule, None),
        }
    } else if let Some((addr, p)) = rule.rsplit_once(':') {
        if !addr.contains(':') && !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            (addr, Some(p))
        } else {
            (rule, None)
        }
    } else {
        (rule, None)
    };
    (pattern_host.trim_end_matches('.'), pattern_port)
}

fn windows_override_matches(rule: &str, host: &str, port: Option<u16>) -> bool {
    let rule = rule.trim().to_ascii_lowercase();
    if rule.is_empty() {
        return false;
    }
    if rule == "<local>" {
        return !host.contains('.') && !host.contains(':');
    }
    let (pattern_host, pattern_port) = split_override_host_port(&rule);
    if let Some(expected_port) = pattern_port {
        let Some(actual_port) = port else {
            return false;
        };
        if actual_port.to_string() != expected_port {
            return false;
        }
    }
    wildcard_matches(pattern_host, host)
}

fn translate_override_to_no_proxy(rule: &str) -> Option<String> {
    let lower = rule.trim().to_ascii_lowercase();
    let (host, port) = split_override_host_port(&lower);
    // libcurl's `NO_PROXY` matches hostnames only; emitting `host:port` never matches, and
    // stripping the port would widen the bypass to every port on that host.
    if port.is_some() || host.is_empty() {
        return None;
    }
    if let Some(suffix) = host.strip_prefix("*.") {
        if !suffix.contains(['*', '?']) && !suffix.is_empty() {
            return Some(format!(".{suffix}"));
        }
        return None;
    }
    if !host.contains(['*', '?']) {
        return Some(host.to_owned());
    }
    // Translate trailing octet IPv4 globs (e.g. `10.*`, `10.*.*.*`, `192.168.*`) into CIDR for Cargo/libcurl.
    let mut parts: Vec<&str> = host.split('.').collect();
    let total = parts.len();
    if (2..=4).contains(&total) && parts.last() == Some(&"*") {
        while parts.last() == Some(&"*") {
            parts.pop();
        }
        if !parts.is_empty() && parts.iter().all(|p| p.parse::<u8>().is_ok()) {
            let mut octets = [0u8; 4];
            for (slot, part) in octets.iter_mut().zip(&parts) {
                *slot = part.parse::<u8>().ok()?;
            }
            let bits = parts.len() * 8;
            return Some(format!(
                "{}.{}.{}.{}/{bits}",
                octets[0], octets[1], octets[2], octets[3]
            ));
        }
    }
    None
}

fn merge_no_proxy(
    existing_upper: Option<&str>,
    existing_lower: Option<&str>,
    windows: Option<&str>,
) -> Option<String> {
    let mut entries: Vec<String> = Vec::new();
    for raw in [existing_upper, existing_lower, windows]
        .into_iter()
        .flatten()
    {
        for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if item == "*" {
                return Some("*".into());
            }
            if !entries.iter().any(|existing| existing == item) {
                entries.push(item.to_owned());
            }
        }
    }
    (!entries.is_empty()).then(|| entries.join(","))
}

fn has_env(names: &[&str]) -> bool {
    names.iter().any(|name| {
        std::env::var(name)
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
    })
}

fn has_proxy_env() -> bool {
    has_env(&[
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ])
}

#[cfg(windows)]
fn read_windows_proxy() -> Option<WindowsProxy> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            KEY_READ,
        )
        .ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").ok()?;
    if enabled != 1 {
        return None;
    }
    let server: String = key.get_value("ProxyServer").ok()?;
    let overrides: Option<String> = key.get_value("ProxyOverride").ok();
    parse_windows_proxy(&server, overrides.as_deref())
}

#[cfg(windows)]
fn windows_proxy() -> Option<WindowsProxy> {
    let mut cache = WINDOWS_PROXY.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if let Some((checked, value)) = cache.as_ref() {
        if now.duration_since(*checked) < WINDOWS_CACHE_TTL {
            return value.clone();
        }
    }
    let read = read_windows_proxy();
    *cache = Some((now, read.clone()));
    read
}

#[cfg(not(windows))]
fn windows_proxy() -> Option<WindowsProxy> {
    None
}

/// The proxy address to reach `url` through: the launcher's setting, else the environment's,
/// else Windows' manual proxy setting, unless `url` is a local address or bypassed.
pub fn spec_for(url: &str) -> Option<String> {
    horizon_port_pack::net::scheme_of(url)?;
    // Publish settings on the first request even when startup hasn't announced them yet.
    setting();
    horizon_port_pack::net::spec_for(url)
}

fn system_proxy_for(url: &str) -> Option<String> {
    if has_proxy_env() {
        return None;
    }
    windows_proxy()?.spec_for(url, horizon_port_pack::net::scheme_of(url)?)
}

/// Sanitized Windows manual proxy label for the Settings row when it is the active source.
pub fn windows_proxy_display() -> Option<String> {
    if setting().is_some() || has_proxy_env() {
        return None;
    }
    windows_proxy()?.display()
}

/// Proxy environment variables for child tools (Cargo) when neither the launcher setting
/// nor the caller's environment sets a proxy.
pub fn system_program_env() -> Vec<(&'static str, String)> {
    if setting().is_some() || has_proxy_env() {
        return Vec::new();
    }
    windows_proxy().map_or_else(Vec::new, |win| win.program_env())
}

/// The proxy to reach `url` through: `spec_for`'s address, read as one.
pub fn for_url(url: &str) -> Option<ureq::Proxy> {
    spec_for(url).and_then(|spec| horizon_port_pack::net::parse(&spec))
}

/// Parses certificates from PEM or DER bytes, returning only those that `RootCertStore::add`
/// accepts (valid CA certificates). Tries PEM first; if no certificates were added from a PEM
/// bundle (or the input is DER), falls back to DER.
///
/// This is the single parsing path shared by `validate_cert_file`, `build_tls_config`,
/// and `downloads::build_client`, so both HTTP clients agree on which certificates from a
/// bundle are usable.
pub fn parse_certs(bytes: &[u8]) -> Vec<CertificateDer<'static>> {
    let mut valid = Vec::new();
    let mut test_store = RootCertStore::empty();

    let mut cursor = BufReader::new(bytes);
    for cert in rustls_pemfile::certs(&mut cursor).flatten() {
        let der = cert.clone();
        if test_store.add(cert).is_ok() {
            valid.push(der);
        }
    }

    if valid.is_empty() {
        let cert = CertificateDer::from(bytes.to_vec());
        let der = cert.clone();
        if test_store.add(cert).is_ok() {
            valid.push(der);
        }
    }

    valid
}

/// Validates that the certificate file exists and contains at least one valid CA certificate.
pub fn validate_cert_file(path_str: &str) -> Result<(), String> {
    let path = std::path::Path::new(path_str);
    if !path.exists() || !path.is_file() {
        return Err("Certificate file not found.".to_string());
    }
    let bytes = std::fs::read(path).map_err(|_| "Certificate file cannot be read.".to_string())?;
    if parse_certs(&bytes).is_empty() {
        return Err("Invalid or non-CA certificate file.".to_string());
    }
    Ok(())
}

fn build_tls_config(path_str: Option<&str>) -> Option<Arc<rustls::ClientConfig>> {
    let mut root_store = RootCertStore::empty();

    if let Ok(native_certs) = rustls_native_certs::load_native_certs() {
        for cert in native_certs {
            let _ = root_store.add(cert);
        }
    }
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    if let Some(p) = path_str {
        if let Ok(cert_bytes) = std::fs::read(p) {
            let certs = parse_certs(&cert_bytes);
            if certs.is_empty() {
                eprintln!(
                    "Warning: Failed to parse custom certificate {}. Using default roots.",
                    p
                );
            } else {
                for cert in certs {
                    let _ = root_store.add(cert);
                }
            }
        } else {
            eprintln!(
                "Warning: Failed to read custom certificate {}. Using default roots.",
                p
            );
        }
    }

    // `SSL_CERT_FILE` is a Unix convention that `rustls-native-certs` reads via openssl-probe.
    // Also read it explicitly here so it works on Windows and macOS, and so the UI's wording
    // ("SSL_CERT_FILE is used instead") is accurate on every platform.
    if let Ok(env_path) = std::env::var("SSL_CERT_FILE") {
        if !env_path.trim().is_empty() {
            match std::fs::read(env_path.trim()) {
                Ok(bytes) => {
                    let certs = parse_certs(&bytes);
                    for cert in certs {
                        let _ = root_store.add(cert);
                    }
                }
                Err(e) => {
                    eprintln!(
                        "Warning: Failed to read SSL_CERT_FILE {}: {e}",
                        env_path.trim()
                    );
                }
            }
        }
    }

    match rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    {
        Ok(builder) => Some(Arc::new(
            builder
                .with_root_certificates(root_store)
                .with_no_client_auth(),
        )),
        Err(e) => {
            eprintln!("Warning: Failed to build TLS config: {e}. Using default roots.");
            None
        }
    }
}

/// Gives every part of the launcher the setting in `set`, whose lock the caller holds: of two
/// changes at once, the one that set the setting last is also the one the agents get.
fn publish(set: &MutexGuard<'static, ProxyState>) {
    let (proxy, cert_path) = (**set).clone().unwrap_or_default();
    if let Some(config) = build_tls_config(cert_path.as_deref()) {
        *SHARED_TLS_CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(config.clone());
        horizon_port_pack::net::set_tls_config(Some(config));
    }
    horizon_port_pack::net::register_system_proxy(system_proxy_for);
    horizon_port_pack::net::set_proxy(proxy);
}

pub fn tls_config(builder: ureq::AgentBuilder) -> ureq::AgentBuilder {
    if let Some(config) = SHARED_TLS_CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        builder.tls_config(config.clone())
    } else {
        builder
    }
}

/// Whether `url` is on this computer: `localhost` (or a name under it), a loopback IP, as the
/// test fixtures serve plain http on the loopback. A DNS name that merely looks like one is not.
/// The host is read with the HTTP clients' own URL parser (reqwest's `Url`, the same WHATWG
/// parser ureq uses), not a raw-string split: the two disagree on a backslash in the authority
/// (`http://evil.example\@localhost/x` connects to `evil.example`), and classifying by the
/// string while fetching by the parse would let such an address pass as loopback.
pub(crate) fn loopback(url: &str) -> bool {
    let Some(host) = reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
    else {
        return false;
    };
    let host = host
        .trim()
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Whether a fetch may start at `url`: https anywhere, or http on the loopback only. A profile
/// or manifest naming an http repository must not be able to make the launcher fetch its jars
/// (and the `.sha1` files that vouch for them) in the clear.
pub(crate) fn secure_url(url: &str) -> bool {
    match horizon_port_pack::net::scheme_of(url) {
        Some(scheme) if scheme.eq_ignore_ascii_case("https") => true,
        Some(scheme) if scheme.eq_ignore_ascii_case("http") => loopback(url),
        _ => false,
    }
}

/// `location` against `current`, as the clients resolve a redirect: the absolute address the
/// next hop would reach, for [`secure_url`] to judge before it is asked for. A loopback-initial
/// ureq agent cannot follow redirects itself (`https_only` is off for its own plain-http hop, so
/// ureq would follow a `302` to a plain-http remote address unchecked); its callers follow
/// hop by hop through this instead.
pub(crate) fn redirect_target(current: &str, location: &str) -> Option<String> {
    reqwest::Url::parse(current)
        .ok()?
        .join(location)
        .ok()
        .map(|joined| joined.to_string())
}

/// `builder`, reaching `url` through the proxy when one is set. For the parts that ask for a few
/// addresses; the ones that fetch file after file keep their agent instead (`keep`).
pub fn agent(mut builder: ureq::AgentBuilder, url: &str) -> ureq::AgentBuilder {
    builder = match for_url(url) {
        Some(proxy) => builder.proxy(proxy),
        None => builder,
    };
    tls_config(builder)
}

/// The launcher's setting for the programs it starts that download by themselves, in curl's
/// spelling, which they read: a native build's Cargo (`CARGO_HTTP_PROXY`), fetching crates and
/// horizon-mixins. None without one: they read the environment's then, as the launcher does.
pub fn for_programs() -> Option<String> {
    setting().map(crate::downloads::proxy_address)
}

/// Why `spec` can't be used as a proxy, or None when it can (empty means none).
pub fn refuse(spec: &str) -> Option<String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    if horizon_port_pack::net::host_of(spec).is_some_and(|host| host.starts_with('[')) {
        return Some(horizon_port_pack::net::IPV6_UNSUPPORTED.into());
    }
    // `ureq` takes `http://` without a host, which would leave a download failing with nothing
    // said about the proxy.
    if horizon_port_pack::net::parse(spec).is_none()
        || horizon_port_pack::net::host_of(spec).is_none_or(str::is_empty)
    {
        // Never the setting itself: Settings and the CLI show this, and it can hold a password
        // or a query.
        return Some(
            "This isn't a proxy address. Write it as http://host:port or socks5://host:port, \
             with no path or query."
                .into(),
        );
    }
    None
}

/// Tells the parts that build their own agents (`horizon-port-pack`) which proxy to use, and keeps
/// the setting for the launcher's own requests. Called with what `settings.json` holds: at start,
/// and whenever the player changes the setting.
///
/// The environment's is left to them: they read it per address (`HTTPS_PROXY` for an https jar,
/// `HTTP_PROXY` for an http one), the way the launcher does for its own.
pub fn announce(proxy: Option<String>, cert_path: Option<String>) {
    let spec = proxy.map(|p| p.trim().to_owned()).filter(|p| !p.is_empty());

    let mut set = held();
    *set = Some((spec, cert_path));
    publish(&set);
}

pub fn cert_config() -> Option<String> {
    held().as_ref().and_then(|(_, cert)| cert.clone())
}

/// The launcher's setting: read from `settings.json` the first time it is needed and kept after
/// that, so a download doesn't read the file once per file.
fn setting() -> Option<String> {
    let mut set = held();
    if let Some((proxy, _)) = &*set {
        return proxy.clone();
    }
    let settings = Settings::load();
    let read = settings
        .proxy
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty());
    *set = Some((read.clone(), settings.custom_cert_path));
    // The ureq agents build their TLS config from this one, so a cert read from the settings
    // reaches them as it reaches the reqwest clients.
    publish(&set);
    read
}

/// The setting's lock, even after a thread panicked while holding it: an address lost to a panic
/// is worse than an old one kept.
fn held() -> MutexGuard<'static, ProxyState> {
    SET.lock().unwrap_or_else(|e| e.into_inner())
}

/// Path to the custom CA certificate to pass to child processes (Cargo reads it via
/// `CARGO_HTTP_CAINFO`).
pub fn cert_for_programs() -> Option<String> {
    cert_config()
}

/// Held by the tests that change the TLS setting, which the whole test binary shares.
#[cfg(test)]
pub(crate) static TLS_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    const TEST_PEM: &str = r#"-----BEGIN CERTIFICATE-----
MIICbjCCAfOgAwIBAgIQYvYybOXE42hcG2LdnC6dlTAKBggqhkjOPQQDAzB4MQsw
CQYDVQQGEwJFUzERMA8GA1UECgwIRk5NVC1SQ00xDjAMBgNVBAsMBUNlcmVzMRgw
FgYDVQRhDA9WQVRFUy1RMjgyNjAwNEoxLDAqBgNVBAMMI0FDIFJBSVogRk5NVC1S
Q00gU0VSVklET1JFUyBTRUdVUk9TMB4XDTE4MTIyMDA5MzczM1oXDTQzMTIyMDA5
MzczM1oweDELMAkGA1UEBhMCRVMxETAPBgNVBAoMCEZOTVQtUkNNMQ4wDAYDVQQL
DAVDZXJlczEYMBYGA1UEYQwPVkFURVMtUTI4MjYwMDRKMSwwKgYDVQQDDCNBQyBS
QUlaIEZOTVQtUkNNIFNFUlZJRE9SRVMgU0VHVVJPUzB2MBAGByqGSM49AgEGBSuB
BAAiA2IABPa6V1PIyqvfNkpSIeSX0oNnnvBlUdBeh8dHsVnyV0ebAAKTRBdp20LH
sbI6GA60XYyzZl2hNPk2LEnb80b8s0RpRBNm/dfF/a82Tc4DTQdxz69qBdKiQ1oK
Um8BA06Oi6NCMEAwDwYDVR0TAQH/BAUwAwEB/zAOBgNVHQ8BAf8EBAMCAQYwHQYD
VR0OBBYEFAG5L++/EYZg8k/QQW6rcx/n0m5JMAoGCCqGSM49BAMDA2kAMGYCMQCu
SuMrQMN0EfKVrRYj3k4MGuZdpSRea0R7/DjiT8ucRRcRTBQnJlU5dUoDzBOQn5IC
MQD6SmxgiHPz7riYYqnOK8LZiqZwMR2vsJRM60/G49HzYqc8/5MuB1xJAWdpEgJy
v+c=
-----END CERTIFICATE-----"#;

    #[test]
    fn a_local_address_takes_no_proxy() {
        assert_eq!(spec_for("http://127.0.0.1:8130/api/v1/status"), None);
        assert_eq!(spec_for("http://localhost/api/v1/status"), None);
        // The spellings `secure_url` allows as loopback are the ones reached directly:
        // a plain-http loopback address must never travel to a proxy in the clear.
        for url in [
            "http://localhost./api/v1/status",
            "http://2130706433/api/v1/status",
            "http://0x7f000001/api/v1/status",
            "http://[0:0:0:0:0:0:0:1]:9000/x",
        ] {
            assert!(secure_url(url), "{url}");
            assert_eq!(spec_for(url), None, "{url}");
        }
    }

    #[test]
    fn a_fetch_must_be_https_except_on_the_loopback() {
        for url in [
            "https://repo1.maven.org/maven2/org/x.jar",
            "https://127.0.0.1:8443/x.jar",
            "http://127.0.0.1:8130/api/v1/status",
            "http://127.34.0.9/x.jar",
            "http://localhost:8000/sdk.tar.gz",
            "http://sub.localhost/x",
            "http://[::1]:9000/x",
            "https://user@maven.example/x",
        ] {
            assert!(secure_url(url), "{url}");
        }
        for url in [
            "http://repo1.maven.org/maven2/org/x.jar",
            "http://maven.fabricmc.net/org/x.jar.sha1",
            "http://127.example.com/x",
            "http://127.0.0.1.evil.example/x",
            "http://example.localhost.evil.example/x",
            "http://[::ffff:127.0.0.1]/x",
            "http://0.0.0.0/x",
            "ftp://maven.example/x",
            "file:///tmp/x.jar",
            "data/a.jar",
            "http://user@evil.example/x",
            // A backslash ends the authority for the clients' parser, so these
            // connect to the first host, not the loopback name after the `\@`.
            "http://remote.example\\@localhost/org/lib/1.0/lib-1.0.jar",
            "http://evil.example\\@127.0.0.1/x.jar",
        ] {
            assert!(!secure_url(url), "{url}");
        }
        assert!(!loopback("http://remote.example\\@localhost/x.jar"));
        assert!(loopback("http://user@[::1]:9000/x"));
        assert!(!loopback("https://example.com/x"));
    }

    /// An address the launcher knows nothing about is one nothing is written for either.
    #[test]
    fn a_relative_address_has_no_scheme_to_read_a_proxy_for() {
        assert_eq!(spec_for("data/a.jar"), None);
    }

    #[test]
    fn a_proxy_address_is_checked_before_it_is_kept() {
        assert_eq!(refuse(""), None);
        assert_eq!(refuse("  "), None);
        assert_eq!(refuse("http://127.0.0.1:7890"), None);
        assert_eq!(refuse("127.0.0.1:7890"), None);
        assert_eq!(refuse("http://user:pass@proxy.local:3128"), None);
        assert!(refuse("http://").is_some());
        assert_eq!(refuse("socks5://127.0.0.1:7891"), None);
        assert_eq!(refuse("socks5h://user:pass@127.0.0.1:7891"), None);
        assert!(refuse("socks5://").is_some());
    }

    /// The reason is shown under the field and printed by `horizon-launcher settings set`.
    #[test]
    fn a_refused_address_keeps_its_credentials_to_itself() {
        let why = refuse("socks3://user:secret@127.0.0.1:7891").unwrap();
        assert!(
            !why.contains("secret") && !why.contains("127.0.0.1"),
            "{why}"
        );
        let why = refuse("http://user:secret@").unwrap();
        assert!(!why.contains("secret"), "{why}");
    }

    #[test]
    fn a_proxy_address_with_a_query_is_refused_without_repeating_it() {
        let why = refuse("http://user:SECRET@proxy.local:3128/?code=SECRET").unwrap();
        assert!(
            !why.contains("SECRET") && !why.contains("proxy.local"),
            "{why}"
        );
        assert!(refuse("http://proxy.local?code=SECRET").is_some());
        // An `@` in the query, which a split at the last `@` would read as credentials.
        let why = refuse("http://proxy.local:3128?x=SECRET@evil.example:1").unwrap();
        assert!(!why.contains("SECRET") && !why.contains("evil"), "{why}");
        assert_eq!(refuse("http://user:p@ss@proxy.local:3128"), None);
        // A percent-encoded query in the host.
        let why = refuse("http://proxy.local%3Fcode%3DSECRET:3128").unwrap();
        assert!(
            !why.contains("SECRET") && !why.contains("proxy.local"),
            "{why}"
        );
    }

    #[test]
    fn an_ipv6_proxy_address_is_refused_with_its_own_reason() {
        for spec in ["http://[::1]:3128", "socks5://u:p@[2001:db8::1]:1080/"] {
            assert_eq!(
                refuse(spec).as_deref(),
                Some("IPv6 proxy addresses aren't supported; use a host name or an IPv4 address."),
                "{spec}"
            );
        }
    }

    #[test]
    fn test_validate_cert_file() {
        let dir = std::env::temp_dir().join(format!("horizon-cert-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Missing file
        let missing = dir.join("missing_cert.pem");
        assert!(validate_cert_file(missing.to_str().unwrap()).is_err());

        // 2. Invalid content
        let invalid = dir.join("invalid_cert.txt");
        std::fs::write(&invalid, "not a cert").unwrap();
        assert!(validate_cert_file(invalid.to_str().unwrap()).is_err());

        // 3. Valid PEM
        let valid_pem = dir.join("valid_cert.pem");
        std::fs::write(&valid_pem, TEST_PEM).unwrap();
        assert!(validate_cert_file(valid_pem.to_str().unwrap()).is_ok());

        // 4. Valid DER (extracted from the PEM)
        let mut cursor = std::io::BufReader::new(TEST_PEM.as_bytes());
        let der_bytes = rustls_pemfile::certs(&mut cursor)
            .flatten()
            .next()
            .expect("Test PEM must contain a valid cert")
            .to_vec();

        let valid_der = dir.join("valid_cert.der");
        std::fs::write(&valid_der, der_bytes).unwrap();
        assert!(validate_cert_file(valid_der.to_str().unwrap()).is_ok());

        // Cleanup
        let _ = std::fs::remove_file(&invalid);
        let _ = std::fs::remove_file(&valid_pem);
        let _ = std::fs::remove_file(&valid_der);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn test_multi_cert_pem_bundle() {
        // A bundle with two certificates: parse_certs should accept at least one.
        let bundle = format!("{TEST_PEM}\n{TEST_PEM}");
        let dir =
            std::env::temp_dir().join(format!("horizon-multicert-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("bundle.pem");
        std::fs::write(&path, &bundle).unwrap();

        assert!(validate_cert_file(path.to_str().unwrap()).is_ok());
        assert!(!parse_certs(bundle.as_bytes()).is_empty());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn ssl_cert_file_is_read_from_the_environment() {
        // Snapshot and restore the previous value.
        let previous = std::env::var_os("SSL_CERT_FILE");
        let dir = std::env::temp_dir().join(format!("horizon-ssl-cert-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cert_path = dir.join("env_cert.pem");
        std::fs::write(&cert_path, TEST_PEM).unwrap();

        unsafe {
            std::env::set_var("SSL_CERT_FILE", cert_path.to_str().unwrap());
        }
        assert!(build_tls_config(None).is_some());

        match previous {
            Some(v) => unsafe {
                std::env::set_var("SSL_CERT_FILE", v);
            },
            None => unsafe {
                std::env::remove_var("SSL_CERT_FILE");
            },
        }
        let _ = std::fs::remove_file(&cert_path);
        let _ = std::fs::remove_dir(&dir);
    }

    /// One TLS connection after another on the loopback, each answered with an empty 200, by a
    /// server whose certificate only `tests/tls/ca.pem` vouches for.
    fn private_issuer_server() -> String {
        use std::io::{Read, Write};
        let chain = rustls_pemfile::certs(&mut &include_bytes!("../tests/tls/leaf.pem")[..])
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let key =
            rustls_pemfile::private_key(&mut &include_bytes!("../tests/tls/leaf-key.pem")[..])
                .unwrap()
                .unwrap();
        let config = Arc::new(
            rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .unwrap(),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "https://127.0.0.1:{}/",
            listener.local_addr().unwrap().port()
        );
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let connection = rustls::ServerConnection::new(config.clone()).unwrap();
                let mut tls = rustls::StreamOwned::new(connection, socket);
                // A client that refuses the certificate ends the handshake here.
                if tls.read(&mut [0; 4096]).is_ok() {
                    let _ = tls.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                }
            }
        });
        url
    }

    /// Through a kept agent, so that changing only the certificate must also drop the old one.
    #[test]
    fn a_private_issuer_is_trusted_only_once_its_certificate_is_set() {
        let _lock = TLS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let url = private_issuer_server();
        let get = || {
            let response = horizon_port_pack::net::agent(&url).get(&url).call();
            response.map(|r| r.status()).map_err(|e| e.to_string())
        };
        let ca = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/tls/ca.pem");

        announce(None, None);
        assert!(get().is_err(), "the default roots must refuse it");
        announce(None, Some(ca.to_owned()));
        let trusted = get();
        announce(None, None);
        assert_eq!(trusted, Ok(200));
        assert!(get().is_err(), "removing the certificate must take effect");
    }

    #[test]
    #[cfg(windows)]
    fn modpack_downloads_use_the_launchers_windows_proxy_and_exceptions() {
        // Isolate the shared launcher settings, registry cache and inherited proxy variables.
        const CHILD: &str = "HORIZON_TEST_MODPACK_WINDOWS_PROXY";
        if std::env::var_os(CHILD).is_none() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
                child.env_remove(name);
            }
            let status = child
                .env(CHILD, "1")
                .env("NO_PROXY", "direct.example")
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--include-ignored",
                ])
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        announce(None, None);
        let proxy = parse_windows_proxy("https=proxy.example:8080", Some("*.internal.example"));
        *WINDOWS_PROXY.lock().unwrap() = Some((Instant::now(), proxy));
        let jar = "https://cdn.modrinth.com/mod.jar";
        let imported = horizon_port_pack::net::spec_for;
        assert_eq!(imported(jar).as_deref(), Some("http://proxy.example:8080"));
        assert_eq!(imported(jar), spec_for(jar));
        assert_eq!(imported("https://mirror.internal.example/mod.jar"), None);
        assert_eq!(imported("https://direct.example/mod.jar.sha1"), None);
        assert_eq!(imported("https://localhost/mod.jar"), None);
        announce(Some("http://manual.example:3128".into()), None);
        assert_eq!(imported(jar).as_deref(), Some("http://manual.example:3128"));
    }

    #[test]
    fn parses_windows_proxy_forms_overrides_and_cargo_env() {
        let single = parse_windows_proxy(
            "127.0.0.1:7890",
            Some("<local>;*.corp.local;10.*;192.168.*.*"),
        )
        .expect("single host:port");
        assert_eq!(
            single.spec_for("https://dl.playhorizon.dev/x", "https"),
            Some("http://127.0.0.1:7890".into())
        );
        assert_eq!(single.spec_for("http://intranet/status", "http"), None);
        assert_eq!(
            single.spec_for("https://git.corp.local/repo", "https"),
            None
        );
        assert_eq!(single.spec_for("http://10.0.0.5/api", "http"), None);
        assert_eq!(single.spec_for("http://192.168.1.9/api", "http"), None);
        assert_eq!(
            single.no_proxy_env().as_deref(),
            Some("localhost,127.0.0.1,::1,.corp.local,10.0.0.0/8,192.168.0.0/16")
        );

        let typed = parse_windows_proxy(
            "http=proxy-a:8080;https=proxy-b:8443;socks=proxy-s:1080",
            Some("internal.example:8443;*.skip.test"),
        )
        .expect("per-scheme list");
        assert_eq!(
            typed.spec_for("http://example.com/", "http"),
            Some("http://proxy-a:8080".into())
        );
        assert_eq!(
            typed.spec_for("https://example.com/", "https"),
            Some("http://proxy-b:8443".into())
        );
        assert_eq!(
            typed.spec_for("https://internal.example:8443/", "https"),
            None
        );
        assert_eq!(
            typed.spec_for("https://internal.example:443/", "https"),
            Some("http://proxy-b:8443".into())
        );
        assert_eq!(
            typed.program_env_with(None, None),
            vec![
                ("HTTP_PROXY", "http://proxy-a:8080".into()),
                ("HTTPS_PROXY", "http://proxy-b:8443".into()),
                ("NO_PROXY", ".skip.test".into()),
            ]
        );
        assert_eq!(
            typed.program_env_with(Some("other.example"), None),
            vec![
                ("HTTP_PROXY", "http://proxy-a:8080".into()),
                ("HTTPS_PROXY", "http://proxy-b:8443".into()),
                ("NO_PROXY", "other.example,.skip.test".into()),
            ]
        );
        assert_eq!(
            typed.program_env_with(None, Some("lower.example,.skip.test")),
            vec![
                ("HTTP_PROXY", "http://proxy-a:8080".into()),
                ("HTTPS_PROXY", "http://proxy-b:8443".into()),
                ("NO_PROXY", "lower.example,.skip.test".into()),
                ("no_proxy", "lower.example,.skip.test".into()),
            ]
        );
        assert_eq!(typed.program_env_with(Some("*"), None), Vec::new());

        let bypass_all =
            parse_windows_proxy("127.0.0.1:7890", Some("localhost;*")).expect("wildcard bypass");
        assert_eq!(bypass_all.no_proxy_env().as_deref(), Some("*"));
        assert_eq!(bypass_all.program_env_with(None, None), Vec::new());
        assert_eq!(
            bypass_all.program_env_with(Some("other.example"), None),
            Vec::new()
        );

        let socks = parse_windows_proxy("socks=127.0.0.1:1080", None).expect("socks only");
        assert_eq!(
            socks.spec_for("https://dl.playhorizon.dev/", "https"),
            Some("socks5://127.0.0.1:1080".into())
        );
        assert_eq!(
            socks.program_env_with(None, None),
            vec![
                ("HTTP_PROXY", "socks5h://127.0.0.1:1080".into()),
                ("HTTPS_PROXY", "socks5h://127.0.0.1:1080".into()),
            ]
        );

        assert_eq!(
            parse_windows_proxy("http://user:secret@proxy.example:3128", None)
                .and_then(|p| p.display()),
            Some("http://proxy.example:3128".into())
        );
        assert_eq!(parse_windows_proxy("   ", None), None);
        assert_eq!(parse_windows_proxy("http://", None), None);
    }
}

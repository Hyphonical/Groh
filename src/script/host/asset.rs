use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use sha2::Digest;
use sha2::Sha256;

use super::HostContext;

// ── Constants ────────────────────────────────────────────────────────────────
const MAX_ENTRIES: usize = 256;
const MAX_ASSET_BYTES: usize = 2 << 20;
const TTL: Duration = Duration::from_secs(24 * 60 * 60);
const HASH_HEX_LEN: usize = 16;

// ── Types ────────────────────────────────────────────────────────────────────
pub(crate) struct RegisteredAsset {
    pub(crate) upstream_url: String,
    pub(crate) hosts: Vec<String>,
}

pub(crate) struct AssetResponse {
    pub(crate) bytes: Vec<u8>,
    pub(crate) content_type: String,
}

#[rustfmt::skip]
struct Entry {
    upstream_url: String,
    hosts:        Vec<String>,
    created_at:   Instant,
}

pub(crate) struct AssetStore {
    secret: [u8; 32],
    entries: Mutex<HashMap<(String, String), Entry>>,
}

// ── Impls ────────────────────────────────────────────────────────────────────
impl fmt::Debug for AssetStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.lock().map(|e| e.len()).unwrap_or(0);
        f.debug_struct("AssetStore")
            .field("entries", &count)
            .finish()
    }
}

impl AssetStore {
    pub(crate) fn new() -> Result<Self, String> {
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|err| format!("asset secret generation failed: {err}"))?;
        Ok(Self {
            secret,
            entries: Mutex::new(HashMap::new()),
        })
    }

    pub(crate) fn register(
        &self,
        widget: &str,
        url: &str,
        hosts: &[String],
        hint: Option<&str>,
    ) -> Result<String, String> {
        if !is_slug(widget) {
            return Err(format!("invalid widget id for asset: {widget}"));
        }
        if let Some(hint) = hint
            && !is_slug(hint)
        {
            return Err(format!("invalid asset hint: {hint}"));
        }
        let uri =
            super::http::parse_http_uri(url).ok_or_else(|| format!("invalid HTTP URL: {url}"))?;
        if !super::http::uri_host_allowed(hosts, &uri) {
            return Err(format!("host not allowed: {url}"));
        }
        let hash = asset_hash(&self.secret, url);
        let key = (widget.to_string(), hash.clone());
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| "asset store unavailable".to_string())?;
        entries.retain(|_, entry| entry.created_at.elapsed() < TTL);
        if !entries.contains_key(&key) {
            if entries.len() >= MAX_ENTRIES {
                let oldest = entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.created_at)
                    .map(|(k, _)| k.clone());
                if let Some(oldest) = oldest {
                    entries.remove(&oldest);
                }
            }
            entries.insert(
                key,
                Entry {
                    upstream_url: url.to_string(),
                    hosts: hosts.to_vec(),
                    created_at: Instant::now(),
                },
            );
        } else if let Some(entry) = entries.get_mut(&key) {
            entry.created_at = Instant::now();
        }
        let file = match hint {
            Some(hint) => format!("{hint}-{hash}"),
            None => hash,
        };
        Ok(format!("/api/{widget}/{file}"))
    }

    pub(crate) fn lookup(&self, widget: &str, hash: &str) -> Option<RegisteredAsset> {
        let entries = self.entries.lock().ok()?;
        let entry = entries.get(&(widget.to_string(), hash.to_string()))?;
        if entry.created_at.elapsed() >= TTL {
            return None;
        }
        Some(RegisteredAsset {
            upstream_url: entry.upstream_url.clone(),
            hosts: entry.hosts.clone(),
        })
    }
}

// ── Functions ────────────────────────────────────────────────────────────────
pub(crate) fn parse_file(file: &str) -> Option<String> {
    let hash = file.rsplit('-').next()?;
    if hash.len() != HASH_HEX_LEN
        || !hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    Some(hash.to_string())
}

pub(crate) fn fetch(
    agent: &ureq::Agent,
    asset: &RegisteredAsset,
    widget_id: &str,
    assets: Arc<AssetStore>,
) -> Result<AssetResponse, String> {
    let context = HostContext {
        hosts: asset.hosts.clone(),
        widget_id: widget_id.to_string(),
        assets,
        deadline: Instant::now() + Duration::from_secs(3),
        http_agent: agent.clone(),
        http_cache: Arc::new(Mutex::new(HashMap::new())),
        containers: Vec::new(),
    };
    let (bytes, content_type) = super::http::fetch_bytes(
        &context,
        &asset.upstream_url,
        &std::collections::BTreeMap::new(),
    )
    .map_err(|err| err.to_string())?;
    if !content_type.starts_with("image/") {
        return Err(format!("asset is not an image: {content_type}"));
    }
    if bytes.len() > MAX_ASSET_BYTES {
        return Err("asset exceeds size limit".to_string());
    }
    Ok(AssetResponse {
        bytes,
        content_type,
    })
}

// ── Helpers ──────────────────────────────────────────────────────────────────
fn is_slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn asset_hash(secret: &[u8; 32], url: &str) -> String {
    let digest = hmac_sha256(secret, url.as_bytes());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        let hashed = Sha256::digest(key);
        block[..32].copy_from_slice(&hashed);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; 64];
    let mut outer_pad = [0x5cu8; 64];
    for index in 0..64 {
        inner_pad[index] ^= block[index];
        outer_pad[index] ^= block[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_hash);
    outer.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> AssetStore {
        AssetStore {
            secret: [7u8; 32],
            entries: Mutex::new(HashMap::new()),
        }
    }

    #[test]
    fn hmac_matches_rfc4231_vector() {
        let key = [0x0bu8; 20];
        let digest = hmac_sha256(&key, b"Hi There");
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(
            hex,
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn register_is_deterministic_and_scoped() {
        let store = store();
        let hosts = vec!["navidrome.hypho.dev".to_string()];
        let url = "https://navidrome.hypho.dev/rest/getCoverArt?u=u&p=p&id=1";
        let first = store
            .register("navidrome", url, &hosts, Some("cover"))
            .unwrap_or_else(|err| panic!("{err}"));
        let second = store
            .register("navidrome", url, &hosts, Some("cover"))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(first, second);
        assert!(first.starts_with("/api/navidrome/cover-"));
        let other = store
            .register("other", url, &hosts, None)
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(other.starts_with("/api/other/"));
        assert_ne!(first, other);
    }

    #[test]
    fn register_rejects_unlisted_host_and_bad_hint() {
        let store = store();
        let hosts = vec!["allowed.example".to_string()];
        assert!(
            store
                .register("w", "https://evil.example/x.jpg", &hosts, None)
                .is_err()
        );
        assert!(store.register("w", "not a url", &hosts, None).is_err());
        assert!(
            store
                .register(
                    "w",
                    "https://allowed.example/x.jpg",
                    &hosts,
                    Some("bad hint!")
                )
                .is_err()
        );
    }

    #[test]
    fn parse_file_extracts_hash() {
        assert_eq!(
            parse_file("cover-0123456789abcdef"),
            Some("0123456789abcdef".to_string())
        );
        assert_eq!(
            parse_file("0123456789abcdef"),
            Some("0123456789abcdef".to_string())
        );
        assert_eq!(parse_file("cover-xyz"), None);
        assert_eq!(parse_file("cover-0123456789ABCDEF"), None);
    }

    #[test]
    fn lookup_round_trips_registered_asset() {
        let store = store();
        let hosts = vec!["a.example".to_string()];
        let path = store
            .register("w", "https://a.example/i.jpg", &hosts, None)
            .unwrap_or_else(|err| panic!("{err}"));
        let hash = parse_file(path.rsplit('/').next().unwrap_or_default())
            .unwrap_or_else(|| panic!("hash in {path}"));
        let found = store.lookup("w", &hash).unwrap_or_else(|| panic!("lookup"));
        assert_eq!(found.upstream_url, "https://a.example/i.jpg");
        assert!(store.lookup("w", "0000000000000000").is_none());
    }
}

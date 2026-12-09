//! The limits of an injected upload, from `dashboard.inject` of the loaded config (DSRV-RTE-025, DASH-SRV-UPL-001, DASH-SRV-UPL-002).
use serde_json::Value;

/// What the server enforces on an injected upload: the caps on the body of each kind and the expiry of the stored bytes. The config
/// load validates them (positive integers, CFG-SCH-038) and holds the defaults; no environment variable is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Uploads {
    pub max_image_bytes: usize,
    pub max_audio_bytes: usize,
    /// The expiry of the stored upload, in milliseconds.
    pub ttl_ms: u64,
}

/// The defaults of `dashboard.inject`: 8 MiB for an image, 25 MiB for audio, and 5 minutes, which outlasts the 60 s staleness window
/// of `inject.request`.
impl Default for Uploads {
    fn default() -> Self {
        Uploads {
            max_image_bytes: 8 * 1024 * 1024,
            max_audio_bytes: 25 * 1024 * 1024,
            ttl_ms: 300_000,
        }
    }
}

impl Uploads {
    /// The limits of the loaded config's `dashboard.inject`; the error names the key that is not a positive integer.
    // @spec DSRV-RTE-025, DASH-SRV-UPL-001, DASH-SRV-UPL-002
    pub fn from_config(cfg: &Value) -> Result<Uploads, String> {
        let inject = &cfg["dashboard"]["inject"];
        let key = |k: &str| {
            inject[k]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("dashboard.inject.{k} is not a positive integer"))
        };
        let size = |k: &str| {
            key(k).and_then(|n| {
                usize::try_from(n).map_err(|_| format!("dashboard.inject.{k} is too large"))
            })
        };
        Ok(Uploads {
            max_image_bytes: size("max_image_bytes")?,
            max_audio_bytes: size("max_audio_bytes")?,
            ttl_ms: key("ttl_ms")?,
        })
    }
}

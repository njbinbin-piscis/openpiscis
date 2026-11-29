//! Host-side LLM provider resolution: unknown-provider fallback + failover
//! chain (Step11/11a).
//!
//! Why this exists — the "dimrouter" incident:
//! - kernel `Settings::active_api_key` falls through unknown provider names
//!   to `anthropic_api_key`, so a gateway alias with an empty anthropic key
//!   silently degraded to "API key not configured";
//! - kernel `build_client` routes unknown providers to the Claude client,
//!   so even a non-empty key would hit the wrong wire protocol.
//!
//! This module is the single host-side source of truth for turning
//! `Settings` into a usable `(provider, api_key, base_url)` triple, and for
//! building the failover chain consumed by chat / scheduler entry points.

use piscis_kernel::store::Settings;

/// Providers the kernel LLM layer routes natively (kernel `default_base_url`
/// plus `anthropic`, which falls through to ClaudeClient by design).
const KNOWN_PROVIDERS: &[&str] = &[
    "anthropic",
    "openai",
    "custom",
    "ollama",
    "deepseek",
    "qwen",
    "tongyi",
    "minimax",
    "zhipu",
    "kimi",
    "moonshot",
    "opencode",
];

/// Kernel `default_base_url("ollama")` points at api.openai.com — wrong for
/// local models — so key-less local Ollama gets an explicit endpoint here.
pub const OLLAMA_DEFAULT_BASE_URL: &str = "http://localhost:11434/v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProvider {
    pub provider: String,
    pub api_key: String,
    pub base_url: String,
}

impl ResolvedProvider {
    /// `Some(url)` only when non-empty — matches the `build_client` call-site
    /// convention of passing `None` for an empty base_url.
    pub fn base_url_opt(&self) -> Option<&str> {
        let trimmed = self.base_url.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }
}

/// API key for an arbitrary provider name. Mirrors the kernel's
/// `active_api_key` match table but is callable for any name, so failover
/// candidates can materialise their own keys. Unknown names prefer the
/// OpenAI-compatible slot (gateway aliases like "dimrouter" store their key
/// there), which is also the root-cause fix for the incident above.
pub fn api_key_for(settings: &Settings, provider: &str) -> String {
    match provider {
        "openai" | "custom" => settings.openai_api_key.clone(),
        "ollama" => {
            if settings.openai_api_key.is_empty() {
                // Kernel synthesises a non-empty placeholder for key-less local Ollama.
                "ollama".to_string()
            } else {
                settings.openai_api_key.clone()
            }
        }
        "deepseek" => settings.deepseek_api_key.clone(),
        "qwen" | "tongyi" => settings.qwen_api_key.clone(),
        "minimax" => settings.minimax_api_key.clone(),
        "zhipu" => settings.zhipu_api_key.clone(),
        "kimi" | "moonshot" => settings.kimi_api_key.clone(),
        "opencode" => settings.opencode_api_key.clone(),
        "anthropic" => settings.anthropic_api_key.clone(),
        _ => settings.openai_api_key.clone(),
    }
}

/// Resolve the primary `(provider, api_key, base_url)` from settings.
///
/// - unknown provider names normalize to `"custom"` so requests travel the
///   OpenAI-compatible path with `custom_base_url` instead of Claude;
/// - for unknown names the key prefers `openai_api_key`, then whatever the
///   kernel resolved, then `anthropic_api_key` — never a silent empty skip;
/// - known providers keep the kernel's own key semantics (a truly missing
///   key stays empty so callers can surface "not configured").
pub fn resolve(settings: &Settings) -> ResolvedProvider {
    let known = KNOWN_PROVIDERS.contains(&settings.provider.as_str());
    let provider = if known {
        settings.provider.clone()
    } else {
        "custom".to_string()
    };
    let api_key = if known {
        let kernel_key = settings.active_api_key().to_string();
        if kernel_key.is_empty() && provider == "ollama" {
            // Kernel only synthesises the placeholder when `custom_base_url`
            // already points at localhost:11434; we default it to the local
            // endpoint below, so treat key-less local Ollama the same way.
            "ollama".to_string()
        } else {
            kernel_key
        }
    } else {
        [
            settings.openai_api_key.clone(),
            settings.active_api_key().to_string(),
            settings.anthropic_api_key.clone(),
        ]
        .into_iter()
        .find(|k| !k.is_empty())
        .unwrap_or_default()
    };
    let configured = settings.custom_base_url.trim().to_string();
    let base_url = if configured.is_empty() && provider == "ollama" {
        OLLAMA_DEFAULT_BASE_URL.to_string()
    } else {
        configured
    };
    ResolvedProvider {
        provider,
        api_key,
        base_url,
    }
}

pub fn failover_chain(settings: &Settings) -> Vec<(ResolvedProvider, String)> {
    chain_from(resolve(settings), settings.model.clone(), settings)
}

/// Chain from an explicit primary — either the global settings resolution or
/// a named LLM-provider override the caller already applied. Candidates are
/// parsed from `settings.fallback_models` (`"provider/model"` entries).
/// Same-provider entries are skipped — the kernel already does model-level
/// fallback inside a single client — as are candidates whose key slot is
/// empty.
pub fn chain_from(
    primary: ResolvedProvider,
    primary_model: String,
    settings: &Settings,
) -> Vec<(ResolvedProvider, String)> {
    let mut chain = vec![(primary.clone(), primary_model)];
    for entry in &settings.fallback_models {
        let Some((prov, model)) = entry.split_once('/') else {
            continue;
        };
        let prov = prov.trim();
        let model = model.trim();
        if prov.is_empty() || model.is_empty() || prov == primary.provider {
            continue;
        }
        let key = api_key_for(settings, prov);
        if key.is_empty() {
            continue;
        }
        let base_url = if prov == "custom" || prov == "ollama" {
            let configured = settings.custom_base_url.trim();
            if configured.is_empty() && prov == "ollama" {
                OLLAMA_DEFAULT_BASE_URL.to_string()
            } else {
                configured.to_string()
            }
        } else {
            String::new()
        };
        chain.push((
            ResolvedProvider {
                provider: prov.to_string(),
                api_key: key,
                base_url,
            },
            model.to_string(),
        ));
    }
    chain
}

/// Walk the chain and return the first entry whose probe succeeds. If every
/// probe fails (or the chain has a single entry), return the primary unchanged
/// so the caller surfaces the original provider's real error.
pub async fn select_with_probe<F, Fut>(
    chain: Vec<(ResolvedProvider, String)>,
    probe: F,
) -> (ResolvedProvider, String)
where
    F: Fn(ResolvedProvider, String) -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    assert!(!chain.is_empty(), "failover chain must not be empty");
    let primary = chain[0].clone();
    for (rp, model) in &chain {
        if probe(rp.clone(), model.clone()).await {
            return (rp.clone(), model.clone());
        }
    }
    primary
}

// ---------------------------------------------------------------------------
// Health-probe failover (Step11/11b)
// ---------------------------------------------------------------------------

use piscis_kernel::llm::{build_client, ContentBlock, LlmMessage, LlmRequest, MessageContent};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const HEALTH_TTL: Duration = Duration::from_secs(60);

struct HealthEntry {
    checked_at: Option<Instant>,
    /// Identity of the primary the decision belongs to (provider|base_url|model).
    key: String,
    picked: Option<(ResolvedProvider, String)>,
}

static HEALTH: Mutex<HealthEntry> = Mutex::new(HealthEntry {
    checked_at: None,
    key: String::new(),
    picked: None,
});

fn health_lock() -> std::sync::MutexGuard<'static, HealthEntry> {
    HEALTH.lock().unwrap_or_else(|e| e.into_inner())
}

/// Drop the cached health decision — call after settings change.
pub fn invalidate_health_cache() {
    let mut h = health_lock();
    h.checked_at = None;
    h.key.clear();
    h.picked = None;
}

fn decision_key(rp: &ResolvedProvider, model: &str) -> String {
    format!("{}|{}|{}", rp.provider, rp.base_url, model)
}

fn cached_decision(key: &str) -> Option<(ResolvedProvider, String)> {
    let h = health_lock();
    if h.key == key {
        if let (Some(at), Some(p)) = (h.checked_at, &h.picked) {
            if at.elapsed() < HEALTH_TTL {
                return Some(p.clone());
            }
        }
    }
    None
}

/// Live probe: a 1-token completion must succeed within `PROBE_TIMEOUT`.
/// A missing key fails locally without touching the network.
pub async fn probe_provider(rp: &ResolvedProvider, model: &str) -> bool {
    if rp.api_key.trim().is_empty() || model.trim().is_empty() {
        return false;
    }
    let client = build_client(&rp.provider, &rp.api_key, rp.base_url_opt());
    let req = LlmRequest {
        messages: vec![LlmMessage {
            role: "user".into(),
            content: MessageContent::Blocks(vec![ContentBlock::Text {
                text: "ping".into(),
            }]),
        }],
        system: None,
        tools: vec![],
        model: model.to_string(),
        max_tokens: 1,
        stream: false,
        vision_override: None,
    };
    matches!(
        tokio::time::timeout(PROBE_TIMEOUT, client.complete(req)).await,
        Ok(Ok(_))
    )
}

/// Pick a live provider for `primary`, probing it first and falling back
/// through the settings' failover candidates. The decision is cached for
/// `HEALTH_TTL` (keyed on the primary identity) so per-message cost stays
/// bounded; when every probe fails the primary is returned unchanged so the
/// caller surfaces its real error.
pub async fn select_resilient_with(
    primary: ResolvedProvider,
    primary_model: String,
    settings: &Settings,
) -> (ResolvedProvider, String) {
    let key = decision_key(&primary, &primary_model);
    if let Some(cached) = cached_decision(&key) {
        return cached;
    }
    let chain = chain_from(primary, primary_model, settings);
    let (picked, model) =
        select_with_probe(chain, |rp, m| async move { probe_provider(&rp, &m).await }).await;
    let mut h = health_lock();
    h.checked_at = Some(Instant::now());
    h.key = key;
    h.picked = Some((picked.clone(), model.clone()));
    (picked, model)
}

/// Convenience wrapper: resolve the primary from settings, then fail over.
pub async fn select_resilient(settings: &Settings) -> (ResolvedProvider, String) {
    let primary = resolve(settings);
    let model = settings.model.clone();
    select_resilient_with(primary, model, settings).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_from(json: &str) -> Settings {
        serde_json::from_str(json).expect("settings json")
    }

    #[test]
    fn unknown_provider_normalizes_to_custom_and_prefers_openai_key() {
        let s = settings_from(
            r#"{"provider":"dimrouter","openai_api_key":"sk-o","anthropic_api_key":"","custom_base_url":"https://gw.example/v1"}"#,
        );
        let r = resolve(&s);
        assert_eq!(r.provider, "custom");
        assert_eq!(r.api_key, "sk-o");
        assert_eq!(r.base_url, "https://gw.example/v1");
        assert_eq!(r.base_url_opt(), Some("https://gw.example/v1"));
    }

    #[test]
    fn unknown_provider_falls_back_through_kernel_resolution() {
        // openai slot empty → kernel resolves to the (empty) anthropic slot →
        // anthropic itself is the last resort, still empty but never a wrong key.
        let s = settings_from(
            r#"{"provider":"dimrouter","openai_api_key":"","anthropic_api_key":"sk-a"}"#,
        );
        let r = resolve(&s);
        assert_eq!(r.provider, "custom");
        assert_eq!(r.api_key, "sk-a");
    }

    #[test]
    fn known_provider_keeps_kernel_key_semantics() {
        let s = settings_from(
            r#"{"provider":"deepseek","deepseek_api_key":"sk-d","openai_api_key":"sk-o"}"#,
        );
        assert_eq!(resolve(&s).api_key, "sk-d");
        // known provider with a missing key stays empty so callers report not-configured
        let s =
            settings_from(r#"{"provider":"openai","openai_api_key":"","deepseek_api_key":"sk-d"}"#);
        assert_eq!(resolve(&s).api_key, "");
        assert_eq!(resolve(&s).provider, "openai");
    }

    #[test]
    fn ollama_without_base_url_gets_local_endpoint_and_placeholder_key() {
        let s = settings_from(r#"{"provider":"ollama","custom_base_url":""}"#);
        let r = resolve(&s);
        assert_eq!(r.provider, "ollama");
        assert_eq!(r.base_url, OLLAMA_DEFAULT_BASE_URL);
        assert_eq!(r.api_key, "ollama");
    }

    #[test]
    fn failover_chain_skips_same_provider_and_keyless_candidates() {
        let s = settings_from(
            r#"{"provider":"custom","model":"primary-model","openai_api_key":"sk-o",
                "fallback_models":["custom/other-model","openai/gpt-4o","deepseek/ds-chat"]}"#,
        );
        let chain = failover_chain(&s);
        // primary (custom) + openai candidate; same-provider and keyless
        // deepseek entries are dropped.
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].0.provider, "custom");
        assert_eq!(chain[0].1, "primary-model");
        assert_eq!(chain[1].0.provider, "openai");
        assert_eq!(chain[1].0.api_key, "sk-o");
        assert_eq!(chain[1].1, "gpt-4o");
    }

    #[tokio::test]
    async fn select_with_probe_returns_first_healthy_entry() {
        let chain = vec![
            (
                ResolvedProvider {
                    provider: "a".into(),
                    api_key: "k".into(),
                    base_url: String::new(),
                },
                "m1".into(),
            ),
            (
                ResolvedProvider {
                    provider: "b".into(),
                    api_key: "k2".into(),
                    base_url: String::new(),
                },
                "m2".into(),
            ),
        ];
        let (picked, model) =
            select_with_probe(chain, |rp, _| async move { rp.provider == "b" }).await;
        assert_eq!(picked.provider, "b");
        assert_eq!(model, "m2");
    }

    #[tokio::test]
    async fn select_with_probe_returns_primary_when_all_fail() {
        let chain = vec![
            (
                ResolvedProvider {
                    provider: "a".into(),
                    api_key: "k".into(),
                    base_url: String::new(),
                },
                "m1".into(),
            ),
            (
                ResolvedProvider {
                    provider: "b".into(),
                    api_key: "k2".into(),
                    base_url: String::new(),
                },
                "m2".into(),
            ),
        ];
        let (picked, model) = select_with_probe(chain, |_, _| async { false }).await;
        assert_eq!(picked.provider, "a");
        assert_eq!(model, "m1");
    }
}

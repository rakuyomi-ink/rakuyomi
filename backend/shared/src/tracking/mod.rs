use anyhow::{bail, Context, Result};
use chrono::Utc;
use reqwest::header::AUTHORIZATION;
use serde::{de::DeserializeOwned, Serialize};

use crate::{
    model::{
        TrackingBinding, TrackingCandidate, TrackingProgressSnapshot, TrackingService,
        TrackingStatus,
    },
    settings::Settings,
};

pub mod anilist;
pub mod bangumi;
pub mod kavita;
pub mod komga;
pub mod mangabaka;
pub mod myanimelist;
pub mod shikimori;
pub mod suwayomi;

/// Access/refresh token pair returned by the OAuth token endpoints.
#[derive(serde::Deserialize)]
pub(crate) struct TokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
}

/// Parses a token endpoint response into an access token and an optional
/// rotated refresh token.
pub(crate) async fn parse_token_response(
    response: reqwest::Response,
) -> Result<(String, Option<String>)> {
    let tokens: TokenResponse = response.json().await?;
    Ok((tokens.access_token, tokens.refresh_token))
}

#[cfg(test)]
const TRACKING_STATUSES: [TrackingStatus; 6] = [
    TrackingStatus::Current,
    TrackingStatus::Completed,
    TrackingStatus::Paused,
    TrackingStatus::Dropped,
    TrackingStatus::Planning,
    TrackingStatus::Repeating,
];

/// Trait that all tracking service implementations must satisfy.
///
/// To add a new tracker:
/// 1. Add a variant to `TrackingService` in `model.rs`
/// 2. Create a new file `your_service.rs` in this directory
/// 3. Implement `Tracker` for your struct
/// 4. Add a variant to `TrackerImpl` and wire it up in `tracker_for()`
#[allow(async_fn_in_trait)]
pub trait Tracker: Send + Sync {
    fn service(&self) -> TrackingService;

    async fn search(&self, settings: &Settings, query: &str) -> Result<Vec<TrackingCandidate>>;

    async fn fetch_progress(
        &self,
        settings: &Settings,
        media_id: i64,
    ) -> Result<TrackingProgressSnapshot>;

    async fn push_progress(
        &self,
        settings: &Settings,
        media_id: i64,
        snapshot: &TrackingProgressSnapshot,
    ) -> Result<TrackingProgressSnapshot>;

    /// Returns the username for the authenticated user, if the service supports it.
    async fn get_user(&self, _settings: &Settings) -> Result<Option<String>> {
        Ok(None)
    }
}

// ---------------------------------------------------------------------------
// Enum dispatch — works around async-fn-in-trait not being object-safe.
// ---------------------------------------------------------------------------

use anilist::AnilistTracker;
use bangumi::BangumiTracker;
use kavita::KavitaTracker;
use komga::KomgaTracker;
use mangabaka::MangaBakaTracker;
use myanimelist::MalTracker;
use shikimori::ShikimoriTracker;
use suwayomi::SuwayomiTracker;

/// Concrete dispatch type that wraps every tracker variant.
/// This exists because `async fn` in traits is not dyn-safe in stable Rust.
pub(crate) enum TrackerImpl {
    Anilist(AnilistTracker),
    MyAnimeList(MalTracker),
    Shikimori(ShikimoriTracker),
    Kavita(KavitaTracker),
    Bangumi(BangumiTracker),
    Mangabaka(MangaBakaTracker),
    Komga(KomgaTracker),
    Suwayomi(SuwayomiTracker),
}

macro_rules! impl_tracker {
    ($($variant:ident($tracker:ident)),+ $(,)?) => {
        impl Tracker for TrackerImpl {
            fn service(&self) -> TrackingService {
                match self {
                    $(Self::$variant(t) => t.service(),)+
                }
            }

            async fn search(&self, settings: &Settings, query: &str) -> Result<Vec<TrackingCandidate>> {
                match self {
                    $(Self::$variant(t) => t.search(settings, query).await,)+
                }
            }

            async fn fetch_progress(
                &self,
                settings: &Settings,
                media_id: i64,
            ) -> Result<TrackingProgressSnapshot> {
                match self {
                    $(Self::$variant(t) => t.fetch_progress(settings, media_id).await,)+
                }
            }

            async fn push_progress(
                &self,
                settings: &Settings,
                media_id: i64,
                snapshot: &TrackingProgressSnapshot,
            ) -> Result<TrackingProgressSnapshot> {
                match self {
                    $(Self::$variant(t) => t.push_progress(settings, media_id, snapshot).await,)+
                }
            }

            async fn get_user(&self, settings: &Settings) -> Result<Option<String>> {
                match self {
                    $(Self::$variant(t) => t.get_user(settings).await,)+
                }
            }
        }

        fn tracker_for(service: TrackingService) -> TrackerImpl {
            match service {
                $(TrackingService::$variant => TrackerImpl::$variant($tracker),)+
            }
        }
    };
}

impl_tracker!(
    Anilist(AnilistTracker),
    MyAnimeList(MalTracker),
    Shikimori(ShikimoriTracker),
    Kavita(KavitaTracker),
    Bangumi(BangumiTracker),
    Mangabaka(MangaBakaTracker),
    Komga(KomgaTracker),
    Suwayomi(SuwayomiTracker),
);

// ---------------------------------------------------------------------------
// Public API — thin wrappers around tracker_for()
// ---------------------------------------------------------------------------

pub async fn search_candidates(
    settings: &mut Settings,
    service: TrackingService,
    query: &str,
) -> Result<Vec<TrackingCandidate>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }

    tracker_for(service).search(settings, query).await
}

pub async fn fetch_remote_progress(
    settings: &mut Settings,
    binding: &TrackingBinding,
) -> Result<TrackingProgressSnapshot> {
    ensure_access_token(settings, binding.service).await?;

    tracker_for(binding.service)
        .fetch_progress(settings, binding.remote_media_id)
        .await
}

pub async fn push_progress(
    settings: &mut Settings,
    binding: &TrackingBinding,
    snapshot: &TrackingProgressSnapshot,
) -> Result<TrackingProgressSnapshot> {
    ensure_access_token(settings, binding.service).await?;

    tracker_for(binding.service)
        .push_progress(settings, binding.remote_media_id, snapshot)
        .await
}

pub async fn validate_credentials(settings: &mut Settings, service: TrackingService) -> Result<()> {
    ensure_access_token(settings, service).await?;

    tracker_for(service)
        .get_user(settings)
        .await?
        .context("invalid credentials")?;
    Ok(())
}

pub async fn get_tracking_user(
    settings: &mut Settings,
    service: TrackingService,
) -> Result<Option<String>> {
    ensure_access_token(settings, service).await?;
    tracker_for(service).get_user(settings).await
}

// ---------------------------------------------------------------------------
// OAuth token refresh (only services with OAuth need this)
// ---------------------------------------------------------------------------

pub async fn ensure_access_token(settings: &mut Settings, service: TrackingService) -> Result<()> {
    let needs_refresh = |s: &crate::settings::TrackingServiceSettings| {
        s.access_token.is_none() && s.refresh_token.is_some()
    };
    let refreshed = match service {
        TrackingService::MyAnimeList if needs_refresh(&settings.myanimelist) => {
            Some(MalTracker.refresh_access_token(settings).await?)
        }
        TrackingService::Shikimori if needs_refresh(&settings.shikimori) => {
            Some(ShikimoriTracker.refresh_access_token(settings).await?)
        }
        TrackingService::Bangumi if needs_refresh(&settings.bangumi) => {
            Some(BangumiTracker.refresh_access_token(settings).await?)
        }
        TrackingService::Mangabaka if needs_refresh(&settings.mangabaka) => {
            Some(MangaBakaTracker.refresh_access_token(settings).await?)
        }
        _ => None,
    };
    if let Some((access, refresh)) = refreshed {
        let target = settings.tracking_settings_mut(service);
        target.access_token = Some(access);
        if let Some(refresh) = refresh {
            target.refresh_token = Some(refresh);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

pub(crate) fn title_candidates(
    preferred: Option<String>,
    romaji: Option<String>,
    english: Option<String>,
    native: Option<String>,
) -> String {
    preferred
        .or(english)
        .or(romaji)
        .or(native)
        .unwrap_or_else(|| "Unknown title".to_owned())
}

pub(crate) fn require_setting<'a>(
    value: Option<&'a str>,
    message: &'static str,
) -> Result<&'a str> {
    value.filter(|v| !v.trim().is_empty()).context(message)
}

pub(crate) fn build_client() -> reqwest::Client {
    crate::tls::shared_client(
        std::time::Duration::from_secs(30),
        Some(std::time::Duration::from_secs(10)),
        Some("rakuyomi/1.0"),
    )
    .expect("tracking HTTP client should build")
}

pub(crate) fn with_basic_auth(
    request: reqwest::RequestBuilder,
    api_key: &str,
) -> reqwest::RequestBuilder {
    if let Some((user, pass)) = api_key.split_once(':') {
        request.basic_auth(user, Some(pass))
    } else {
        request.basic_auth(api_key, None::<&str>)
    }
}

pub(crate) async fn post_json<TReq: Serialize, TResp: DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    body: &TReq,
    bearer_token: Option<&str>,
) -> Result<TResp> {
    let mut request = client.post(url).json(body);
    if let Some(token) = bearer_token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = request.send().await?;
    let status = response.status();
    if !status.is_success() {
        let body_text = response.text().await.unwrap_or_default();
        anyhow::bail!("HTTP {status}: {body_text}");
    }
    response
        .json::<TResp>()
        .await
        .context("failed to decode tracking response")
}

pub(crate) async fn get_json<TResp: DeserializeOwned>(
    request: reqwest::RequestBuilder,
    context_message: &str,
) -> Result<TResp> {
    request
        .send()
        .await?
        .error_for_status()?
        .json::<TResp>()
        .await
        .with_context(|| context_message.to_owned())
}

pub(crate) use crate::util::parse_iso8601_timestamp;

pub(crate) fn infer_status(read: i64, total: i64) -> Option<TrackingStatus> {
    if total == 0 {
        None
    } else if read == total {
        Some(TrackingStatus::Completed)
    } else if read > 0 {
        Some(TrackingStatus::Current)
    } else {
        Some(TrackingStatus::Planning)
    }
}

pub(crate) fn default_status_for_progress(progress: i64) -> TrackingStatus {
    if progress > 0 {
        TrackingStatus::Current
    } else {
        TrackingStatus::Planning
    }
}

pub fn sanitize_progress(snapshot: &TrackingProgressSnapshot) -> Result<TrackingProgressSnapshot> {
    if let Some(progress) = snapshot.chapter_progress {
        if progress < 0 {
            bail!("chapter progress cannot be negative");
        }
    }
    if let Some(progress) = snapshot.volume_progress {
        if progress < 0 {
            bail!("volume progress cannot be negative");
        }
    }

    let mut result = snapshot.clone();

    // Auto-set started_at when status becomes CURRENT and started_at is not yet set.
    if matches!(result.status, Some(TrackingStatus::Current)) && result.started_at.is_none() {
        result.started_at = Some(Utc::now().timestamp());
    }

    // Auto-set completed_at when status becomes COMPLETED and completed_at is not yet set.
    if matches!(result.status, Some(TrackingStatus::Completed)) && result.completed_at.is_none() {
        result.completed_at = Some(Utc::now().timestamp());
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_progress_rejects_negative_chapter() {
        let snapshot = TrackingProgressSnapshot {
            status: None,
            chapter_progress: Some(-1),
            volume_progress: None,
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        assert!(sanitize_progress(&snapshot).is_err());
    }

    #[test]
    fn sanitize_progress_rejects_negative_volume() {
        let snapshot = TrackingProgressSnapshot {
            status: None,
            chapter_progress: None,
            volume_progress: Some(-5),
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        assert!(sanitize_progress(&snapshot).is_err());
    }

    #[test]
    fn sanitize_progress_allows_zero() {
        let snapshot = TrackingProgressSnapshot {
            status: None,
            chapter_progress: Some(0),
            volume_progress: Some(0),
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        assert!(sanitize_progress(&snapshot).is_ok());
    }

    #[test]
    fn title_candidates_prefers_user_preferred() {
        let result = title_candidates(
            Some("Preferred".into()),
            Some("Romaji".into()),
            Some("English".into()),
            Some("Native".into()),
        );
        assert_eq!(result, "Preferred");
    }

    #[test]
    fn title_candidates_falls_back_to_english() {
        let result = title_candidates(None, Some("Romaji".into()), Some("English".into()), None);
        assert_eq!(result, "English");
    }

    #[test]
    fn title_candidates_falls_back_to_romaji() {
        let result = title_candidates(None, Some("Romaji".into()), None, None);
        assert_eq!(result, "Romaji");
    }

    #[test]
    fn title_candidates_falls_back_to_native() {
        let result = title_candidates(None, None, None, Some("Native".into()));
        assert_eq!(result, "Native");
    }

    #[test]
    fn title_candidates_defaults_to_unknown() {
        let result = title_candidates(None, None, None, None);
        assert_eq!(result, "Unknown title");
    }

    #[test]
    fn default_status_for_progress_positive() {
        assert_eq!(default_status_for_progress(5), TrackingStatus::Current);
    }

    #[test]
    fn default_status_for_progress_zero() {
        assert_eq!(default_status_for_progress(0), TrackingStatus::Planning);
    }

    #[test]
    fn require_setting_rejects_missing_and_blank_values() {
        let missing = require_setting(None, "missing setting");
        assert_eq!(missing.unwrap_err().to_string(), "missing setting");
        assert!(require_setting(Some("   "), "missing setting").is_err());
        let padded = require_setting(Some(" padded "), "missing setting").unwrap();
        assert_eq!(padded, " padded ");
    }

    #[test]
    fn with_basic_auth_splits_on_first_colon_and_keeps_colonless_keys() {
        let header = |key: &str| {
            with_basic_auth(build_client().get("http://localhost"), key)
                .build()
                .unwrap()
                .headers()
                .get(AUTHORIZATION)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(header("user:pass"), "Basic dXNlcjpwYXNz");
        assert_eq!(header("user:pa:ss"), "Basic dXNlcjpwYTpzcw==");
        assert_eq!(header("apikey"), "Basic YXBpa2V5Og==");
    }
}

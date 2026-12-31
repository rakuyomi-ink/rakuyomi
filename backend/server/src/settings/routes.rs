use anyhow::Context;
use axum::extract::{Path, State as StateExtractor};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use shared::usecases;
use shared::usecases::update_settings::UpdateableSettings;

use crate::state::State;
use crate::AppError;

use super::save_tracking_snapshot;

pub fn routes() -> Router<State> {
    Router::new()
        .route("/settings", get(get_settings).put(update_settings))
        .route("/settings/mount-tmpfs", post(mount_tmpfs))
        .route("/settings/test-proxy", post(test_proxy))
        .route(
            "/settings/tracking/validate",
            post(validate_tracking_settings),
        )
        .route("/settings/tracking/user/{service}", get(get_tracking_user))
        .route("/settings/oauth/start", post(start_oauth))
        .route(
            "/settings/oauth/status/{session_id}",
            get(poll_oauth_status),
        )
}

async fn get_settings(
    StateExtractor(State { settings, .. }): StateExtractor<State>,
) -> Json<UpdateableSettings> {
    Json(UpdateableSettings::from(&*settings.lock().await))
}

async fn update_settings(
    StateExtractor(State {
        chapter_storage,
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Json(updateable_settings): Json<UpdateableSettings>,
) -> Result<Json<UpdateableSettings>, AppError> {
    let mut chapter_storage = chapter_storage.lock().await;
    let mut settings = settings.lock().await;

    let default_path = settings_path.parent().map(|home| home.join("downloads"));
    let requested_path = updateable_settings
        .storage_path()
        .cloned()
        .or_else(|| default_path.clone());
    let previous_path = chapter_storage.downloads_path();
    if let Some(storage_path) = requested_path.as_ref() {
        chapter_storage
            .set_downloads_folder_path(storage_path.clone())
            .with_context(|| {
                format!(
                    "Couldn't set the new storage path to {}",
                    storage_path.display()
                )
            })?;
    }

    if let Err(err) = usecases::update_settings(&mut settings, &settings_path, updateable_settings)
    {
        if requested_path.is_some() {
            if let Err(remount) = chapter_storage.set_downloads_folder_path(previous_path.clone()) {
                log::error!(
                    "could not restore the previous storage path with RAM storage: {remount:#}; \
                     keeping the directory without RAM"
                );
                chapter_storage.restore_downloads_path(previous_path);
            }
        }

        return Err(err.into());
    }

    shared::tls::set_proxy_url(settings.proxy_url.clone());
    chapter_storage.set_storage_size_limit(settings.storage_size_limit.0);

    Ok(Json(UpdateableSettings::from(&*settings)))
}
#[derive(serde::Deserialize)]
struct ValidateTrackingRequest {
    service: shared::model::TrackingService,
}

async fn validate_tracking_settings(
    StateExtractor(State {
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Json(body): Json<ValidateTrackingRequest>,
) -> Result<Json<()>, AppError> {
    let mut snapshot = settings.lock().await.clone();
    usecases::validate_tracking_settings(&mut snapshot, body.service).await?;

    save_tracking_snapshot(&settings, &settings_path, &snapshot).await?;

    Ok(Json(()))
}

#[derive(Serialize)]
struct TrackingUserResponse {
    username: Option<String>,
}

async fn get_tracking_user(
    StateExtractor(State {
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Path(service): Path<shared::model::TrackingService>,
) -> Result<Json<TrackingUserResponse>, AppError> {
    let mut snapshot = settings.lock().await.clone();
    let username = usecases::get_tracking_user_info(&mut snapshot, service).await?;

    save_tracking_snapshot(&settings, &settings_path, &snapshot).await?;

    Ok(Json(TrackingUserResponse { username }))
}

#[derive(serde::Deserialize)]
struct MountTmpFSBody {
    enabled: bool,
    ram_storage_size_mb: usize,
}

async fn mount_tmpfs(
    StateExtractor(State {
        chapter_storage,
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Json(MountTmpFSBody {
        enabled,
        ram_storage_size_mb,
    }): Json<MountTmpFSBody>,
) -> Result<Json<()>, AppError> {
    let mut chapter_storage = chapter_storage.lock().await;
    let mut settings = settings.lock().await;

    let mut updated_settings = settings.clone();
    updated_settings.ram_storage_enabled = enabled;
    if enabled {
        chapter_storage
            .enable_ram(ram_storage_size_mb)
            .map_err(AppError::MountTmpFs)?;
        updated_settings.ram_storage_size_mb = ram_storage_size_mb;
    } else {
        chapter_storage.disable_ram();
    }
    updated_settings.save_to_file(&settings_path)?;
    *settings = updated_settings;

    Ok(Json(()))
}

#[derive(Deserialize)]
struct TestProxyBody {
    proxy_url: String,
}

#[derive(Serialize)]
struct TestProxyResponse {
    ok: bool,
    message: String,
}

async fn test_proxy(
    Json(TestProxyBody { proxy_url }): Json<TestProxyBody>,
) -> Result<Json<TestProxyResponse>, AppError> {
    match shared::tls::test_proxy(&proxy_url).await {
        Ok(()) => Ok(Json(TestProxyResponse {
            ok: true,
            message: "Proxy connection successful".to_string(),
        })),
        Err(e) => Err(AppError::Other(anyhow::anyhow!("proxy test failed: {e}"))),
    }
}

#[derive(Deserialize)]
struct StartOAuthRequest {
    service: shared::usecases::OAuthService,
}

#[derive(Serialize)]
struct StartOAuthResponse {
    session_id: String,
    bridge_url: String,
}

async fn start_oauth(
    StateExtractor(State { settings, .. }): StateExtractor<State>,
    Json(body): Json<StartOAuthRequest>,
) -> Result<Json<StartOAuthResponse>, AppError> {
    let (server_url, chat_id, device_name) = {
        let s = settings.lock().await;
        (
            s.oauth_server_url.clone(),
            s.cookie_sync_chat_id,
            s.cookie_sync_device_name.clone(),
        )
    };

    let session =
        usecases::start_oauth_session(&server_url, body.service, chat_id, device_name).await?;

    let bridge_url = format!(
        "{}{}",
        server_url.trim_end_matches('/'),
        session.bridge_path
    );

    Ok(Json(StartOAuthResponse {
        session_id: session.session_id,
        bridge_url,
    }))
}

#[derive(Serialize)]
#[serde(tag = "status")]
#[serde(rename_all = "snake_case")]
enum OAuthStatusResponse {
    Pending,
    Completed {
        tokens: Option<usecases::oauth_bridge::OAuthTokens>,
    },
    Error {
        message: String,
    },
}

async fn poll_oauth_status(
    StateExtractor(State {
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Path(session_id): Path<String>,
) -> Result<Json<OAuthStatusResponse>, AppError> {
    let (server_url, api_token) = {
        let s = settings.lock().await;
        (s.oauth_server_url.clone(), s.cookie_sync_api_token.clone())
    };

    let resp = usecases::poll_oauth_status(&server_url, &session_id, api_token.as_deref()).await?;

    match resp {
        usecases::oauth_bridge::PollSessionResponse::Pending { .. } => {
            Ok(Json(OAuthStatusResponse::Pending))
        }
        usecases::oauth_bridge::PollSessionResponse::Completed {
            tokens, service, ..
        } => {
            // Save tokens to settings based on service
            if let Some(tokens) = &tokens {
                let mut snapshot = settings.lock().await.clone();
                let tracking_service: shared::model::TrackingService = service.clone().into();
                let target = snapshot.tracking_settings_mut(tracking_service);
                if let Some(t) = tokens.access_token.clone() {
                    target.access_token = Some(t);
                }
                if !matches!(service, shared::usecases::OAuthService::Anilist) {
                    if let Some(t) = tokens.refresh_token.clone() {
                        target.refresh_token = Some(t);
                    }
                }
                if matches!(service, shared::usecases::OAuthService::Mangabaka) {
                    if let Some(id) = tokens.client_id.clone() {
                        target.client_id = Some(id);
                    }
                }

                match usecases::get_tracking_user_info(&mut snapshot, tracking_service).await {
                    Ok(_) => {
                        log::info!("Fetched tracking username after OAuth");
                    }
                    Err(e) => {
                        log::warn!("Failed to fetch username after OAuth: {:#}", e);
                    }
                }

                let mut live = settings.lock().await;
                live.merge_tracking_tokens_from(&snapshot);
                if matches!(service, shared::usecases::OAuthService::Mangabaka) {
                    live.mangabaka.client_id = snapshot.mangabaka.client_id.clone();
                }
                live.save_to_file(&settings_path)?;
            }

            Ok(Json(OAuthStatusResponse::Completed { tokens }))
        }
        usecases::oauth_bridge::PollSessionResponse::Error { message, .. } => {
            Ok(Json(OAuthStatusResponse::Error { message }))
        }
    }
}

use crate::{model::TrackingService, settings::Settings, tracking::get_tracking_user};
use anyhow::Result;

pub async fn get_tracking_user_info(
    settings: &mut Settings,
    service: TrackingService,
) -> Result<Option<String>> {
    let username = get_tracking_user(settings, service).await?;
    settings.tracking_settings_mut(service).username = username.clone();

    Ok(username)
}

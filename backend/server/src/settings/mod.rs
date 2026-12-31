mod routes;

pub use routes::routes;

pub(crate) async fn save_tracking_snapshot(
    settings: &std::sync::Arc<tokio::sync::Mutex<shared::settings::Settings>>,
    settings_path: &std::path::Path,
    snapshot: &shared::settings::Settings,
) -> anyhow::Result<()> {
    let mut live = settings.lock().await;
    live.merge_tracking_tokens_from(snapshot);
    live.save_to_file(settings_path)
}

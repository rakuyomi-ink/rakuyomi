use serde::Serialize;

use shared::{
    chapter_storage::ChapterStorage,
    model::{
        Chapter as DomainChapter, Manga as DomainManga,
        SourceInformation as DomainSourceInformation,
    },
    source::model::MangaViewer,
    util::path_to_file_url,
};

/// Resolves each manga's cover to a local `file://` URL served from the
/// chapter storage's downloaded poster, if one exists -- otherwise leaves the
/// existing (typically remote) `cover_url` as-is, rather than clearing it.
pub async fn resolve_manga_covers(mangas: &mut [DomainManga], chapter_storage: &ChapterStorage) {
    let poster_index = chapter_storage.poster_index().await;
    for manga in mangas.iter_mut() {
        if let Some(local_cover_url) = poster_index
            .path_for(&manga.information.id)
            .and_then(|path| path_to_file_url(&path))
        {
            manga.information.cover_url = Some(local_cover_url);
        }
    }
}

/// Serializes a manga listing, resolving covers first when the active view
/// mode shows them.
///
/// The library and playlist listings share this tail, so the cover decision
/// and the wire shape stay in one place.
pub async fn listing_response(
    mut mangas: Vec<DomainManga>,
    view_mode: shared::settings::LibraryViewMode,
    chapter_storage: &ChapterStorage,
) -> axum::Json<Vec<Manga>> {
    if view_mode != shared::settings::LibraryViewMode::Base {
        resolve_manga_covers(&mut mangas, chapter_storage).await;
    }

    axum::Json(mangas.into_iter().map(Manga::from).collect())
}

#[derive(Serialize)]
pub struct SourceInformation {
    id: String,
    name: String,
    version: serde_json::Value,
    languages: Vec<String>,
    source_of_source: Option<String>,
}

impl From<DomainSourceInformation> for SourceInformation {
    fn from(value: DomainSourceInformation) -> Self {
        Self {
            id: value.id.value().clone(),
            name: value.name,
            version: value.version,
            languages: value.languages,
            source_of_source: value.source_of_source,
        }
    }
}

#[derive(Serialize)]
pub struct MangaSourceInformation {
    id: String,
    name: String,
    languages: Vec<String>,
}

impl From<DomainSourceInformation> for MangaSourceInformation {
    fn from(value: DomainSourceInformation) -> Self {
        Self {
            id: value.id.value().clone(),
            name: value.name,
            languages: value.languages,
        }
    }
}

#[derive(Serialize)]
pub struct Manga {
    // FIXME maybe both `id` and `source_id` should be encoded into a single field
    // imo it makes more sense from the frontend perspective
    id: String,
    source: MangaSourceInformation,
    title: String,
    unread_chapters_count: Option<usize>,
    last_read: Option<i64>,
    in_library: bool,
    manga_cover: Option<url::Url>,
    viewer: MangaViewer,
    state_viewer: bool,
}

impl From<DomainManga> for Manga {
    fn from(value: DomainManga) -> Self {
        Self {
            id: value.information.id.value().clone(),
            source: value.source_information.into(),
            title: value.information.title.unwrap_or("Unknown title".into()),
            unread_chapters_count: value.unread_chapters_count,
            last_read: value.last_read,
            in_library: value.in_library,
            manga_cover: value.information.cover_url,
            viewer: value.information.viewer,
            state_viewer: value.state_viewer,
        }
    }
}

#[derive(Serialize)]
pub struct Chapter {
    source_id: String,
    manga_id: String,
    id: String,
    title: String,
    scanlator: Option<String>,
    chapter_num: Option<f32>,
    volume_num: Option<f32>,
    /// The timestamp (in seconds since epoch) of when this chapter was
    /// published by the source, if known.
    last_updated: Option<i64>,
    read: bool,
    last_read: Option<i64>,
    downloaded: bool,
    locked: bool,
    lang: Option<String>,
    on_tmpfs: bool,
}

impl From<DomainChapter> for Chapter {
    fn from(
        DomainChapter {
            information: chapter_information,
            state,
            downloaded,
            on_tmpfs,
        }: DomainChapter,
    ) -> Self {
        Self {
            // FIXME what the fuck why
            source_id: chapter_information.id.source_id().value().clone(),
            manga_id: chapter_information.id.manga_id().value().clone(),
            id: chapter_information.id.value().clone(),
            title: chapter_information.title.unwrap_or("Unknown title".into()),
            scanlator: chapter_information.scanlator,
            chapter_num: chapter_information.chapter_number,
            volume_num: chapter_information.volume_number,
            last_updated: chapter_information.last_updated,
            read: state.read,
            last_read: state.last_read,
            downloaded,
            locked: chapter_information.locked.unwrap_or_default(),
            lang: chapter_information.lang,
            on_tmpfs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::model::SourceId;

    #[test]
    fn manga_source_information_omits_source_management_fields() {
        let source = MangaSourceInformation::from(DomainSourceInformation {
            id: SourceId::new("source".into()),
            name: "Source".into(),
            version: serde_json::json!(1),
            languages: vec!["en".into()],
            source_of_source: Some("https://example.org/repo".into()),
        });

        assert_eq!(
            serde_json::to_value(source).unwrap(),
            serde_json::json!({
                "id": "source",
                "name": "Source",
                "languages": ["en"],
            })
        );
    }
}

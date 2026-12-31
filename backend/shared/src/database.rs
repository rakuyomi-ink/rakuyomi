use chrono::TimeZone;
use futures::TryStreamExt;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use sqlx::{
    pool::PoolOptions,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqliteSynchronous},
    Error, Pool, QueryBuilder, Row, Sqlite,
};
use tokio::sync::RwLock;
use url::Url;

use crate::{
    model::{
        Chapter, ChapterId, ChapterInformation, ChapterState, Manga, MangaId, MangaInformation,
        MangaState, NotificationInformation, Playlist, SourceId, SourceInformation,
        TrackingBinding, TrackingCandidate, TrackingProgressSnapshot, TrackingService,
        TrackingStatus,
    },
    settings::LibrarySortingMode,
    source::model::{MangaViewer, PublishingStatus},
    source_collection::SourceCollection,
};

pub struct Database {
    pub filename: PathBuf,
    pool: Arc<RwLock<Pool<Sqlite>>>,
}

impl Clone for Database {
    fn clone(&self) -> Self {
        Self {
            filename: self.filename.clone(),
            pool: Arc::clone(&self.pool),
        }
    }
}

const BIND_LIMIT: usize = 32766;
const RUNTIME_INDEXES: [(&str, &str); 2] = [
    (
        "idx_notifications_is_read_created_at",
        "CREATE INDEX IF NOT EXISTS idx_notifications_is_read_created_at ON notifications (is_read, created_at DESC)",
    ),
    (
        "idx_last_check_update_next_ts_arima",
        "CREATE INDEX IF NOT EXISTS idx_last_check_update_next_ts_arima ON last_check_update (next_ts_arima, source_id, manga_id)",
    ),
];

/// The write that marks a sibling's chapters read when the origin has the same
/// chapter number marked read.
///
/// Membership and exact title equality are rechecked here rather than trusted
/// from the lookup, so a removal or retitle between the two cannot land.
const MARK_READ_HEAD: &str = "INSERT INTO chapter_state (source_id, manga_id, chapter_id, read) \
     SELECT ci.source_id, ci.manga_id, ci.chapter_id, 1 \
     FROM chapter_informations AS ci \
     JOIN manga_library AS sibling_lib \
         ON sibling_lib.source_id = ci.source_id \
         AND sibling_lib.manga_id = ci.manga_id \
     JOIN manga_informations AS sibling_info \
         ON sibling_info.source_id = ci.source_id \
         AND sibling_info.manga_id = ci.manga_id \
     JOIN manga_informations AS source_info \
         ON source_info.source_id = ";

const MARK_READ_BETWEEN: &str = " JOIN manga_library AS source_lib \
         ON source_lib.source_id = source_info.source_id \
         AND source_lib.manga_id = source_info.manga_id \
     WHERE ci.source_id = ";

const MARK_READ_BEFORE_SELECTOR: &str = " AND ci.chapter_number IS NOT NULL \
     AND sibling_info.title IS NOT NULL \
     AND sibling_info.title <> '' \
     AND source_info.title IS NOT NULL \
     AND source_info.title <> '' \
     AND sibling_info.title = source_info.title \
     AND sibling_info.source_id <> source_info.source_id \
     AND ci.chapter_number IN ( \
         SELECT src.chapter_number \
         FROM chapter_informations AS src \
         JOIN chapter_state AS src_state \
           ON src_state.source_id = src.source_id \
          AND src_state.manga_id = src.manga_id \
          AND src_state.chapter_id = src.chapter_id \
          AND src_state.read = 1 \
         WHERE src.source_id = ";

const MARK_READ_SELECTOR_REST: &str = " AND src.manga_id = ";

const MARK_READ_SELECTOR_IDS: &str = " AND src.chapter_number IS NOT NULL AND src.chapter_id IN ";

const MARK_READ_TAIL: &str = ") AND NOT EXISTS (SELECT 1 FROM chapter_state AS cs WHERE \
     cs.source_id = ci.source_id AND cs.manga_id = ci.manga_id \
     AND cs.chapter_id = ci.chapter_id AND cs.read = 1) \
     ON CONFLICT (source_id, manga_id, chapter_id) DO UPDATE SET read = 1";

async fn existing_chapter_paths(
    chapter_storage: &crate::chapter_storage::ChapterStorage,
    id: &ChapterId,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for is_novel in [false, true] {
        let path = chapter_storage.get_path_to_store_chapter(id, is_novel, false);
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            paths.push(path.clone());
        }
        let Some(path_file_errors) = chapter_storage.errors_source_path(&path).ok() else {
            continue;
        };
        if tokio::fs::try_exists(&path_file_errors)
            .await
            .unwrap_or(false)
        {
            paths.push(path_file_errors);
        }
    }
    if let Some(stored) = chapter_storage.get_stored_chapter(id, false) {
        if !paths.contains(&stored) {
            paths.push(stored.clone());
        }
        if let Ok(errors_path) = chapter_storage.errors_source_path(&stored) {
            if !paths.contains(&errors_path)
                && tokio::fs::try_exists(&errors_path).await.unwrap_or(false)
            {
                paths.push(errors_path);
            }
        }
    }
    paths
}

impl Database {
    fn connect_options(filename: &Path) -> SqliteConnectOptions {
        SqliteConnectOptions::new()
            .filename(filename)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .pragma("busy_timeout", "5000")
            .pragma("cache_size", "-2000")
            .pragma("temp_store", "MEMORY")
            .foreign_keys(true)
    }

    fn pool_options() -> PoolOptions<Sqlite> {
        PoolOptions::new()
            .max_connections(4)
            .min_connections(1)
            .acquire_timeout(std::time::Duration::from_secs(5))
    }

    async fn migrate(pool: &Pool<Sqlite>) -> Result<()> {
        sqlx::migrate!().run(pool).await?;
        for (name, statement) in RUNTIME_INDEXES {
            const EXISTS: &str = "SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1";
            if sqlx::query_scalar::<_, i64>(EXISTS)
                .bind(name)
                .fetch_optional(pool)
                .await?
                .is_none()
            {
                sqlx::query(statement).execute(pool).await?;
            }
        }
        Ok(())
    }

    pub async fn new(filename: &Path) -> Result<Self> {
        let pool = Self::pool_options()
            .connect_with(Self::connect_options(filename))
            .await?;

        Self::migrate(&pool).await?;

        Ok(Self {
            pool: Arc::new(RwLock::new(pool)),
            filename: filename.to_path_buf(),
        })
    }

    /// Flushes the write-ahead log into the main database file.
    pub async fn checkpoint_wal(&self) -> Result<()> {
        let row = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&*self.pool.read().await)
            .await?;
        let busy: i64 = row.try_get(0)?;
        if busy != 0 {
            anyhow::bail!("sqlite WAL checkpoint busy; refusing an inconsistent snapshot");
        }
        Ok(())
    }

    pub async fn hot_replace(&self, buf: &[u8]) -> Result<()> {
        // Hold the write lock for the whole swap so readers wait instead of
        // observing the temporary pool while the file is being replaced.
        let mut pool = self.pool.write().await;

        let old_pool = std::mem::replace(&mut *pool, Pool::connect("sqlite::memory:").await?);
        old_pool.close().await;

        let backup_path = self.filename.with_extension("db.backup");
        let swap = async {
            if self.filename.exists() {
                tokio::fs::rename(&self.filename, &backup_path).await?;
            }

            tokio::fs::write(&self.filename, buf).await?;

            let new_pool = Self::pool_options()
                .connect_with(Self::connect_options(&self.filename))
                .await?;
            if let Err(e) = Self::migrate(&new_pool).await {
                new_pool.close().await;
                return Err(e);
            }

            Ok::<_, anyhow::Error>(new_pool)
        }
        .await;

        match swap {
            Ok(new_pool) => {
                *pool = new_pool;
                drop(pool);
                if backup_path.exists() {
                    let _ = tokio::fs::remove_file(&backup_path).await;
                }
                Ok(())
            }
            Err(err) => {
                if backup_path.exists() {
                    let _ = tokio::fs::rename(&backup_path, &self.filename).await;
                }
                let recovered = Self::pool_options()
                    .connect_with(Self::connect_options(&self.filename))
                    .await;
                match recovered {
                    Ok(recovered) => *pool = recovered,
                    Err(recover_err) => {
                        log::error!(
                            "failed to reopen database after failed replace: {recover_err}"
                        );
                    }
                }
                Err(err)
            }
        }
    }

    pub async fn get_manga_library(&self) -> Result<Vec<MangaId>> {
        let rows = sqlx::query_as!(
            MangaLibraryRow,
            r#"
                SELECT * FROM manga_library;
            "#
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows.into_iter().map(|row| row.manga_id()).collect())
    }

    /// Other library entries whose title is exactly equal to `manga_id`'s, or
    /// an empty list when `manga_id` itself is not in the library.
    ///
    /// Exact equality, deliberately: no case folding, no punctuation stripping.
    /// A near-match that silently marks the wrong work read is worse than a miss.
    /// The pair's sources are checked in [`Self::mark_chapters_read_matching_numbers`],
    /// which only writes between entries from different sources.
    pub async fn get_library_siblings_by_title(&self, manga_id: &MangaId) -> Result<Vec<MangaId>> {
        let rows: Vec<SiblingRow> = sqlx::query_as!(
            SiblingRow,
            r#"
            SELECT sibling.source_id, sibling.manga_id
            FROM manga_library AS sibling
            JOIN manga_informations AS sibling_info
                ON sibling_info.source_id = sibling.source_id
                AND sibling_info.manga_id = sibling.manga_id
            JOIN manga_library AS self_lib
                ON self_lib.source_id = ?1
                AND self_lib.manga_id = ?2
            JOIN manga_informations AS self_info
                ON self_info.source_id = ?1
                AND self_info.manga_id = ?2
            WHERE sibling_info.title IS NOT NULL
                AND sibling_info.title <> ''
                AND self_info.title IS NOT NULL
                AND self_info.title <> ''
                AND sibling_info.title = self_info.title
                AND NOT (sibling.source_id = ?1 AND sibling.manga_id = ?2)
            "#,
            manga_id.source_id().value(),
            manga_id.value()
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| MangaId::from_strings(row.source_id, row.manga_id))
            .collect())
    }

    /// Marks `sibling`'s chapters read where their number equals the stored
    /// number of one of `source_chapter_ids` on `source`, and returns how many
    /// chapter rows were newly marked.
    ///
    /// One statement per chunk of `BIND_LIMIT - 6` ids, so eligibility is
    /// decided at write time: the numbers the origin currently has, the chapters
    /// the sibling currently has and their current read state are all read in
    /// the same statement that writes. A source refresh that renumbers a chapter
    /// between the read and the write cannot leave the wrong chapter marked.
    /// Already-read chapters are not matched, so they are not rewritten and
    /// their `last_read` is left alone.
    pub async fn mark_chapters_read_matching_numbers(
        &self,
        source: &MangaId,
        source_chapter_ids: &[ChapterId],
        sibling: &MangaId,
    ) -> Result<u64> {
        // Six binds outside the tuple list (origin ids twice, one pair for the
        // origin join and one for the selector; sibling ids once), one per
        // chapter id inside it, so a chunk of n ids binds 6 + n parameters.
        let chunk_size = BIND_LIMIT - 6;
        let mut marked = 0;

        for chunk in source_chapter_ids.chunks(chunk_size) {
            marked += self
                .mark_chapters_read_for_chunk(source, chunk, sibling)
                .await?;
        }

        Ok(marked)
    }

    /// One chunk of [`Self::mark_chapters_read_matching_numbers`]: eligibility
    /// is decided by this statement, not read beforehand, so a source refresh
    /// cannot land between a check and the write.
    async fn mark_chapters_read_for_chunk(
        &self,
        source: &MangaId,
        source_chapter_ids: &[ChapterId],
        sibling: &MangaId,
    ) -> Result<u64> {
        let mut builder = QueryBuilder::new(MARK_READ_HEAD);
        builder
            .push_bind(source.source_id().value())
            .push(" AND source_info.manga_id = ")
            .push_bind(source.value())
            .push(MARK_READ_BETWEEN)
            .push_bind(sibling.source_id().value())
            .push(" AND ci.manga_id = ")
            .push_bind(sibling.value())
            .push(MARK_READ_BEFORE_SELECTOR)
            .push_bind(source.source_id().value())
            .push(MARK_READ_SELECTOR_REST)
            .push_bind(source.value())
            .push(MARK_READ_SELECTOR_IDS)
            .push_tuples(source_chapter_ids, |mut b, id| {
                b.push_bind(id.value());
            })
            .push(MARK_READ_TAIL);

        let result = builder.build().execute(&*self.pool.read().await).await?;

        Ok(result.rows_affected())
    }

    pub async fn get_manga_library_and_status(&self) -> Result<Vec<(MangaId, PublishingStatus)>> {
        let rows = sqlx::query!(
            r#"
            SELECT 
                ml.manga_id,
                ml.source_id,
                md.status
            FROM manga_library ml
            LEFT JOIN manga_details md
                ON ml.manga_id = md.id
            AND ml.source_id = md.source_id
            "#
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| {
                (
                    MangaId::from_strings(row.source_id, row.manga_id),
                    row.status
                        .map(|s| {
                            <PublishingStatus as num_enum::FromPrimitive>::from_primitive(s as u8)
                        })
                        .unwrap_or(PublishingStatus::Unknown),
                )
            })
            .collect())
    }

    /// SQL shared by the library and the playlist manga listings.
    ///
    /// Both listings alias their base table to `ml`, so a single
    /// [`LibrarySortingMode::order_by_clause`] serves the two of them and the
    /// rest of the query cannot drift apart. Only the base table and the
    /// playlist filter differ.
    fn manga_listing_sql(base: ListingBase, sorting_mode: &LibrarySortingMode) -> String {
        Self::manga_listing_sql_for(base.table(), base.filter(), &sorting_mode.order_by_clause())
    }

    /// The shared listing body, parameterised by base table, `WHERE` clause
    /// and full `ORDER BY` clause.
    ///
    /// Split from [`Self::manga_listing_sql`] so a listing with a dynamic
    /// filter can supply its own `IN` placeholders -- and its own leading sort
    /// key -- while still sharing the CTE, the joins and the aggregate.
    fn manga_listing_sql_for(table: &str, filter: &str, order_by: &str) -> String {
        format!(
            r#"
            WITH manga_chapter_stats AS (
                SELECT
                    ci.source_id,
                    ci.manga_id,
                    MAX(IIF(cs.read = 1, ci.chapter_number, NULL)) AS last_read_chapter,
                    MAX(cs.last_read) AS last_read_time
                FROM chapter_informations ci
                INNER JOIN chapter_state cs
                    ON ci.source_id = cs.source_id
                    AND ci.manga_id = cs.manga_id
                    AND ci.chapter_id = cs.chapter_id
                LEFT JOIN manga_state ms
                    ON ms.source_id = ci.source_id AND ms.manga_id = ci.manga_id
                WHERE (ms.preferred_scanlator IS NULL
                    OR ci.scanlator = ms.preferred_scanlator
                    OR ci.scanlator IS NULL)
                GROUP BY ci.source_id, ci.manga_id
            )
            SELECT
                ml.source_id,
                ml.manga_id,
                mi.title,
                mi.author,
                mi.artist,
                mi.cover_url,
                COUNT(CASE
                    WHEN ci.chapter_number > COALESCE(mcs.last_read_chapter, -1) THEN 1
                    WHEN ci.chapter_number IS NULL AND ci.chapter_id IS NOT NULL
                        AND COALESCE(cs.read, 0) = 0 THEN 1
                END) AS unread_chapters_count,
                mcs.last_read_time AS last_read,
                COALESCE(ms.viewer, md.viewer, 0) AS viewer,
                IIF(ms.viewer IS NOT NULL, 1, 0) AS state_viewer,
                mrs.status_id
            FROM {table} ml
            INNER JOIN manga_informations mi
                ON mi.source_id = ml.source_id
                AND mi.manga_id = ml.manga_id
            LEFT JOIN manga_state ms
                ON ms.source_id = ml.source_id
                AND ms.manga_id = ml.manga_id
            LEFT JOIN manga_details md
                ON md.source_id = ml.source_id
                AND md.id = ml.manga_id
            -- `mrs` is what makes `order_by_list`'s reading-status arms valid on every
            -- listing: `manga_library` and `playlist_mangas` have no `status_id` of their
            -- own. On the status-filtered listing the base table already is
            -- `manga_reading_status`, so this self-join is redundant but harmless, and it
            -- buys a single ORDER BY string instead of one per listing.
            LEFT JOIN manga_reading_status mrs
                ON mrs.source_id = ml.source_id
                AND mrs.manga_id = ml.manga_id
            LEFT JOIN manga_chapter_stats mcs
                ON mcs.source_id = ml.source_id
                AND mcs.manga_id = ml.manga_id
            LEFT JOIN chapter_informations ci
                ON ci.source_id = ml.source_id
                AND ci.manga_id = ml.manga_id
                AND (ms.preferred_scanlator IS NULL
                    OR ci.scanlator = ms.preferred_scanlator
                    OR ci.scanlator IS NULL)
            LEFT JOIN chapter_state cs
                ON cs.source_id = ci.source_id
                AND cs.manga_id = ci.manga_id
                AND cs.chapter_id = ci.chapter_id
            {filter}
            -- `mrs.status_id` is functionally dependent on the grouping keys (at most one
            -- `manga_reading_status` row per manga), so listing it here does not change
            -- the grouping. It is spelled out to keep the bare selected column portable.
            GROUP BY ml.source_id, ml.manga_id, mcs.last_read_time, mrs.status_id
            {order_by}
            "#,
        )
    }

    /// Maps listing rows to mangas, dropping rows whose source is gone.
    ///
    /// Shared by the library, playlist and status listings so their mapping
    /// cannot drift apart; `in_library` is the only thing that differs.
    fn mangas_from_rows(
        rows: Vec<MangaLibraryRowWithReadCount>,
        source_collection: &impl SourceCollection,
        in_library: bool,
    ) -> Vec<Manga> {
        let mut source_informations = HashMap::new();
        rows.into_iter()
            .filter_map(|row| {
                let source_id = SourceId::new(row.source_id.clone());
                let source = source_collection.get_by_id(&source_id)?;
                let source_information = source_informations
                    .entry(source_id)
                    .or_insert_with(|| SourceInformation::from(source.manifest()))
                    .clone();
                let info = MangaInformation {
                    id: MangaId::from_strings(row.source_id, row.manga_id),
                    title: row.title,
                    author: row.author,
                    artist: row.artist,
                    cover_url: row.cover_url.and_then(|url| Url::parse(&url).ok()),
                    viewer: MangaViewer::from(row.viewer.unwrap_or(0) as u8),
                };

                Some(Manga {
                    source_information,
                    information: info,
                    state: MangaState::default(),
                    unread_chapters_count: row.unread_chapters_count.map(|v| v as usize),
                    last_read: row.last_read,
                    in_library,
                    state_viewer: row.state_viewer != 0,
                })
            })
            .collect()
    }

    pub async fn get_manga_library_with_read_count(
        &self,
        source_collection: &impl SourceCollection,
        library_sorting_mode: &LibrarySortingMode,
    ) -> Result<Vec<Manga>> {
        let sql = Self::manga_listing_sql(ListingBase::Library, library_sorting_mode);
        let rows = sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(&*sql))
            .fetch_all(&*self.pool.read().await)
            .await?;

        Ok(Self::mangas_from_rows(rows, source_collection, true))
    }

    pub async fn get_manga_library_in_playlist_with_read_count(
        &self,
        playlist_id: i64,
        source_collection: &impl SourceCollection,
        library_sorting_mode: &LibrarySortingMode,
    ) -> Result<Vec<Manga>> {
        let sql = Self::manga_listing_sql(ListingBase::Playlist, library_sorting_mode);
        let rows = sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(&*sql))
            .bind(playlist_id)
            .fetch_all(&*self.pool.read().await)
            .await?;

        Ok(Self::mangas_from_rows(rows, source_collection, false))
    }
}

/// Which set of mangas a listing query walks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListingBase {
    /// The whole library.
    Library,
    /// The members of a single playlist.
    Playlist,
}

impl ListingBase {
    /// The base table, aliased to `ml` by the query.
    fn table(self) -> &'static str {
        match self {
            Self::Library => "manga_library",
            Self::Playlist => "playlist_mangas",
        }
    }

    /// The `WHERE` clause narrowing the listing, empty for the whole library.
    ///
    /// Binds parameter `?1`, which only the playlist query passes.
    fn filter(self) -> &'static str {
        match self {
            Self::Library => "",
            Self::Playlist => "WHERE ml.playlist_id = ?1",
        }
    }
}

impl Database {
    /// Re-adding a manga that is already in the library must not reset its status.
    pub async fn add_manga_to_library(&self, manga_id: MangaId) -> Result<()> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        sqlx::query!(
            r#"
                INSERT INTO manga_library (source_id, manga_id)
                VALUES (?1, ?2)
                ON CONFLICT DO NOTHING
            "#,
            source_id,
            manga_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        sqlx::query!(
            r#"
                INSERT INTO manga_reading_status (source_id, manga_id, status_id)
                VALUES (?1, ?2, 1)
                ON CONFLICT DO NOTHING
            "#,
            source_id,
            manga_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    /// Clears the reading status as well, so re-adding the manga starts fresh at Unread.
    pub async fn remove_manga_from_library(&self, manga_id: MangaId) -> Result<()> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        sqlx::query!(
            r#"
                DELETE FROM manga_library
                WHERE source_id = ?1 AND manga_id = ?2
            "#,
            source_id,
            manga_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        sqlx::query!(
            r#"
                DELETE FROM manga_reading_status
                WHERE source_id = ?1 AND manga_id = ?2
            "#,
            source_id,
            manga_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        sqlx::query!(
            r#"
                DELETE FROM last_check_update
                WHERE source_id = ?1 AND manga_id = ?2
            "#,
            source_id,
            manga_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn count_unread_chapters(&self, manga_id: &MangaId) -> Result<Option<usize>> {
        // Get preferred scanlator if it exists
        let preferred_scanlator = self
            .find_manga_state(manga_id)
            .await?
            .and_then(|state| state.preferred_scanlator);

        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        let row = sqlx::query_as!(
            UnreadChaptersRow,
            r#"
                WITH filtered AS (
                    SELECT ci.chapter_number, cs.read
                    FROM chapter_informations ci
                    LEFT JOIN chapter_state cs
                        ON ci.source_id = cs.source_id
                        AND ci.manga_id = cs.manga_id
                        AND ci.chapter_id = cs.chapter_id
                    WHERE ci.source_id = ?1
                    AND ci.manga_id = ?2
                    AND (?3 IS NULL OR ci.scanlator = ?3 OR ci.scanlator IS NULL)
                ),
                max_read AS (
                    SELECT COALESCE(MAX(chapter_number), -1) AS last_read
                    FROM filtered
                    WHERE read = 1
                )
                SELECT
                    COALESCE(SUM(CASE
                        WHEN filtered.chapter_number IS NULL
                            THEN CASE WHEN COALESCE(filtered.read, 0) = 0 THEN 1 ELSE 0 END
                        WHEN filtered.chapter_number > max_read.last_read THEN 1
                        ELSE 0
                    END), 0) AS count,
                    CASE WHEN EXISTS (SELECT 1 FROM filtered) THEN 1 ELSE 0 END AS "has_chapters: bool"
                FROM filtered, max_read
                WHERE filtered.chapter_number IS NULL OR filtered.chapter_number > max_read.last_read
            "#,
            source_id, manga_id, preferred_scanlator
        )
        .fetch_one(&*self.pool.read().await)
        .await?;

        if !row.has_chapters.unwrap_or(false) {
            return Ok(None);
        }

        Ok(row.count.and_then(|count| count.try_into().ok()))
    }

    pub async fn fetch_unread_chapter_counts_minimal(
        &self,
        manga_ids: &[MangaId],
    ) -> Result<HashMap<MangaId, (Option<usize>, Option<i64>, bool)>> {
        let mut map = HashMap::new();

        if manga_ids.is_empty() {
            return Ok(map);
        }

        let mut seen = std::collections::HashSet::new();
        let unique_ids: Vec<MangaId> = manga_ids
            .iter()
            .filter(|id| seen.insert((*id).clone()))
            .cloned()
            .collect();
        let chunk_size = (BIND_LIMIT / 2).saturating_sub(1).max(1);

        for chunk in unique_ids.chunks(chunk_size) {
            self.fetch_unread_chapter_counts_minimal_chunk(chunk, &mut map)
                .await?;
        }

        for id in &unique_ids {
            map.entry(id.clone()).or_insert((None, None, false));
        }

        Ok(map)
    }

    async fn fetch_unread_chapter_counts_minimal_chunk(
        &self,
        manga_ids: &[MangaId],
        map: &mut HashMap<MangaId, (Option<usize>, Option<i64>, bool)>,
    ) -> Result<()> {
        let pairs: Vec<String> = manga_ids.iter().map(|_| "(?, ?)".into()).collect();
        let in_clause = pairs.join(", ");

        let query = format!(
            r#"
            WITH inputs(source_id, manga_id) AS (
                VALUES
                {}
            ),
            filtered AS (
                SELECT
                    i.source_id,
                    i.manga_id,
                    ci.chapter_id,
                    ci.chapter_number,
                    cs.read,
                    cs.last_read as last_time
                FROM inputs i
                LEFT JOIN manga_state ms
                    ON ms.source_id = i.source_id AND ms.manga_id = i.manga_id
                LEFT JOIN chapter_informations ci
                    ON ci.source_id = i.source_id AND ci.manga_id = i.manga_id
                    AND (ms.preferred_scanlator IS NULL
                        OR ci.scanlator = ms.preferred_scanlator
                        OR ci.scanlator IS NULL)
                LEFT JOIN chapter_state cs
                    ON ci.source_id = cs.source_id
                    AND ci.manga_id = cs.manga_id
                    AND ci.chapter_id = cs.chapter_id
            ),
            max_read AS (
                SELECT
                    source_id,
                    manga_id,
                    COALESCE(MAX(CASE WHEN read = 1 THEN chapter_number END), -1) AS last_read,
                    COALESCE(MAX(last_time), NULL) AS last_read_time
                FROM filtered
                GROUP BY source_id, manga_id
            )
            SELECT
                i.source_id,
                i.manga_id,
                COALESCE(SUM(CASE
                    WHEN f.chapter_id IS NOT NULL AND (
                        f.chapter_number > COALESCE((SELECT last_read FROM max_read mr2 WHERE mr2.source_id = i.source_id AND mr2.manga_id = i.manga_id), -1)
                        OR (f.chapter_number IS NULL AND COALESCE(f.read, 0) = 0)
                    ) THEN 1 ELSE 0 END), 0) AS count,
                mr.last_read_time AS last_time,
                CASE WHEN ml.source_id IS NOT NULL THEN TRUE ELSE FALSE END AS in_library
            FROM inputs i
            LEFT JOIN filtered f
                ON i.source_id = f.source_id AND i.manga_id = f.manga_id
                AND (
                    f.chapter_number > COALESCE((SELECT last_read FROM max_read mr2 WHERE mr2.source_id = i.source_id AND mr2.manga_id = i.manga_id), -1)
                    OR (f.chapter_number IS NULL AND f.chapter_id IS NOT NULL AND COALESCE(f.read, 0) = 0)
                )
            LEFT JOIN max_read mr
                ON i.source_id = mr.source_id AND i.manga_id = mr.manga_id
            LEFT JOIN manga_library ml
                ON i.source_id = ml.source_id AND i.manga_id = ml.manga_id
            GROUP BY i.source_id, i.manga_id, mr.last_read_time, in_library
            "#,
            in_clause
        );

        // Bind params
        let mut query_builder =
            sqlx::query_as::<_, UnreadChaptersRowFull>(sqlx::AssertSqlSafe(&*query));
        for id in manga_ids {
            query_builder = query_builder.bind(id.source_id().value()).bind(id.value());
        }

        let rows = query_builder
            .fetch_all(&*self.pool.read().await)
            .await
            .map_err(|e| {
                eprintln!("🔥 SQL query failed: {}", e);
                e
            })?;

        for row in rows {
            let id = MangaId::new(SourceId::new(row.source_id), row.manga_id);
            map.insert(
                id,
                (
                    row.count.map(|v| v as usize),
                    row.last_time.map(|v| v as i64),
                    row.in_library,
                ),
            );
        }

        Ok(())
    }

    pub async fn find_cached_manga_information(
        &self,
        manga_id: &MangaId,
    ) -> Result<Option<MangaInformation>> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        let maybe_row = sqlx::query_as!(
            MangaInformationsRow,
            r#"
                SELECT * FROM manga_informations
                    WHERE source_id = ?1 AND manga_id = ?2;
            "#,
            source_id,
            manga_id
        )
        .fetch_optional(&*self.pool.read().await)
        .await?;

        Ok(maybe_row.map(|row| row.into()))
    }

    pub async fn find_cached_chapter_information(
        &self,
        chapter_id: &ChapterId,
    ) -> Result<Option<ChapterInformation>> {
        let source_id = chapter_id.source_id().value();
        let manga_id = chapter_id.manga_id().value();
        let chapter_id = chapter_id.value();

        let maybe_row = sqlx::query_as!(
            ChapterInformationsRow,
            r#"
                SELECT * FROM chapter_informations
                WHERE source_id = ?1 AND manga_id = ?2 AND chapter_id = ?3;
            "#,
            source_id,
            manga_id,
            chapter_id
        )
        .fetch_optional(&*self.pool.read().await)
        .await?;

        Ok(maybe_row.map(|row| row.into()))
    }

    pub async fn find_orphan_or_read_files(
        &self,
        chapter_storage: &crate::chapter_storage::ChapterStorage,
        invalid_mode: bool,
    ) -> Result<Vec<PathBuf>> {
        if invalid_mode {
            let mut remaining = chapter_storage.collect_all_files(1);

            let pool_lock = self.pool.read().await;
            let mut stream = sqlx::query_as!(
                ChapterInformationsRow,
                r#"SELECT * FROM chapter_informations"#
            )
            .fetch(&*pool_lock);

            while let Some(row) = stream.try_next().await? {
                let id = ChapterId::from_strings(row.source_id, row.manga_id, row.chapter_id);
                for path in existing_chapter_paths(chapter_storage, &id).await {
                    remaining.remove(&path);
                }
            }

            Ok(remaining.into_iter().collect())
        } else {
            let mut paths = Vec::new();

            let pool_lock = self.pool.read().await;
            let mut stream = sqlx::query!(
                r#"
                SELECT source_id, manga_id, chapter_id
                FROM chapter_state
                WHERE read = 1
                "#
            )
            .fetch(&*pool_lock);

            while let Some(row) = stream.try_next().await? {
                let id = ChapterId::from_strings(row.source_id, row.manga_id, row.chapter_id);
                paths.extend(existing_chapter_paths(chapter_storage, &id).await);
            }

            Ok(paths)
        }
    }

    pub async fn find_cached_chapter_ids(
        &self,
        manga_id: &MangaId,
    ) -> anyhow::Result<HashSet<ChapterId>> {
        let source_id = manga_id.source_id().value();
        let manga_id_value = manga_id.value();

        let rows = sqlx::query!(
            r#"
                SELECT chapter_id
                FROM chapter_informations
                WHERE source_id = ?1 AND manga_id = ?2
            "#,
            source_id,
            manga_id_value
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| ChapterId::new(manga_id.clone(), row.chapter_id))
            .collect())
    }

    pub async fn find_cached_chapter_informations(
        &self,
        manga_id: &MangaId,
    ) -> Result<Vec<ChapterInformation>> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        let rows = sqlx::query_as!(
            ChapterInformationsRow,
            r#"
                SELECT * FROM chapter_informations
                WHERE source_id = ?1 AND manga_id = ?2
                ORDER BY manga_order ASC;
            "#,
            source_id,
            manga_id
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows.into_iter().map(|row| row.into()).collect())
    }

    pub async fn find_cached_chapters(
        &self,
        manga_id: &MangaId,
        chapter_storage: &crate::chapter_storage::ChapterStorage,
        ram_mode_enabled: bool,
    ) -> Result<Vec<Chapter>> {
        let source_id = manga_id.source_id().value();
        let manga_id_val = manga_id.value();

        let rows = sqlx::query!(
            r#"
            SELECT 
                ci.source_id,
                ci.manga_id,
                ci.chapter_id,
                ci.title,
                ci.scanlator,
                ci.chapter_number,
                ci.volume_number,
                ci.last_updated,
                ci.thumbnail,
                ci.lang,
                ci.locked AS "locked: bool",
                cs.read AS "read?: bool",
                cs.last_read AS "last_read?: i64"
            FROM chapter_informations ci
            LEFT JOIN chapter_state cs
                ON ci.source_id = cs.source_id
                AND ci.manga_id = cs.manga_id
                AND ci.chapter_id = cs.chapter_id
            WHERE ci.source_id = ?1 AND ci.manga_id = ?2
            GROUP BY ci.source_id, ci.manga_id, ci.chapter_id
            ORDER BY ci.manga_order ASC;
            "#,
            source_id,
            manga_id_val,
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        let stored_chapters = chapter_storage.stored_chapter_index().await;

        Ok(rows
            .into_iter()
            .map(|row| {
                let id = ChapterId::new(
                    MangaId::new(SourceId::new(row.source_id), row.manga_id),
                    row.chapter_id,
                );

                let information = ChapterInformation {
                    id: id.clone(),
                    title: row.title,
                    scanlator: row.scanlator,

                    chapter_number: row.chapter_number.map(|v| v as f32),
                    volume_number: row.volume_number.map(|v| v as f32),
                    last_updated: row.last_updated,
                    thumbnail: row.thumbnail.and_then(|s| Url::parse(&s).ok()),
                    lang: row.lang,

                    url: None,
                    locked: Some(row.locked),
                };

                let state = ChapterState {
                    read: row.read.unwrap_or(false),
                    last_read: row.last_read,
                };

                let on_tmpfs = ram_mode_enabled && stored_chapters.path_for_ram(&id).is_some();
                let downloaded = on_tmpfs || stored_chapters.path_for(&id, false).is_some();

                Chapter {
                    information,
                    state,
                    downloaded,
                    on_tmpfs,
                }
            })
            .collect())
    }

    pub async fn upsert_cached_manga_information(
        &self,
        manga_informations: &[MangaInformation],
    ) -> Result<(), Error> {
        const MAX_BATCH_SIZE: usize = 100; // Kindle safe size. Old value is 20

        for chunk in manga_informations.chunks(MAX_BATCH_SIZE) {
            let mut builder = QueryBuilder::new(
                "INSERT INTO manga_informations (source_id, manga_id, title, author, artist, cover_url) ",
            );
            builder.push_values(chunk, |mut b, info| {
                b.push_bind(info.id.source_id().value())
                    .push_bind(info.id.value())
                    .push_bind(&info.title)
                    .push_bind(&info.author)
                    .push_bind(&info.artist)
                    .push_bind(info.cover_url.as_ref().map(|url| url.to_string()));
            });
            builder.push(
                " ON CONFLICT(source_id, manga_id) DO UPDATE SET
                    title = excluded.title,
                    author = excluded.author,
                    artist = excluded.artist,
                    cover_url = excluded.cover_url",
            );
            builder.build().execute(&*self.pool.read().await).await?;
        }

        Ok(())
    }

    pub async fn upsert_cached_chapter_informations(
        &self,
        manga_id: &MangaId,
        chapter_informations: &[ChapterInformation],
    ) -> anyhow::Result<()> {
        let cached_chapter_ids: HashSet<_> = self.find_cached_chapter_ids(manga_id).await?;

        let chapter_ids: HashSet<_> = chapter_informations
            .iter()
            .map(|info| info.id.clone())
            .collect();
        let removed_chapter_ids: Vec<_> = cached_chapter_ids
            .difference(&chapter_ids)
            .cloned()
            .collect();

        let remove_chunk_size = BIND_LIMIT.saturating_sub(2);
        for chunk in removed_chapter_ids.chunks(remove_chunk_size) {
            let mut builder = QueryBuilder::new("DELETE FROM chapter_informations WHERE ");
            builder
                .push("source_id = ")
                .push_bind(manga_id.source_id().value())
                .push(" AND manga_id = ")
                .push_bind(manga_id.value())
                .push(" AND chapter_id IN ")
                .push_tuples(chunk, |mut b, chapter_id| {
                    b.push_bind(chapter_id.value());
                });

            builder.build().execute(&*self.pool.read().await).await?;
        }

        // Must match the column count in the `INSERT INTO chapter_informations`
        // list below exactly: a stale, too-low value here makes `CHUNK_SIZE`
        // too large, so a single chunk's bound parameter count
        // (chunk_len * INSERT_FIELD_COUNT) can exceed SQLite's `BIND_LIMIT`
        // and the whole insert silently fails for manga with many chapters.
        const INSERT_FIELD_COUNT: usize = 12;
        const CHUNK_SIZE: usize = BIND_LIMIT / INSERT_FIELD_COUNT;

        for (offset, chunk) in chapter_informations.chunks(CHUNK_SIZE).enumerate() {
            let mut builder = QueryBuilder::new(
            "INSERT INTO chapter_informations (source_id, manga_id, chapter_id, manga_order, title, scanlator, chapter_number, volume_number, last_updated, thumbnail, lang, locked)"
            );

            builder.push_values(chunk.iter().enumerate(), |mut b, (i, info)| {
                let chapter_number = info.chapter_number;
                let volume_number = info.volume_number;
                let last_updated = info.last_updated;

                b.push_bind(info.id.source_id().value())
                    .push_bind(info.id.manga_id().value())
                    .push_bind(info.id.value())
                    .push_bind((offset * CHUNK_SIZE + i) as i64)
                    .push_bind(&info.title)
                    .push_bind(&info.scanlator)
                    .push_bind(chapter_number)
                    .push_bind(volume_number)
                    .push_bind(last_updated)
                    .push_bind(info.thumbnail.as_ref().map(|s| s.to_string()))
                    .push_bind(info.lang.as_ref().map(|s| s.to_string()))
                    .push_bind(info.locked.unwrap_or_default() as i64);
            });

            builder.push(
                " ON CONFLICT DO UPDATE SET
                manga_order = excluded.manga_order,
                title = excluded.title,
                scanlator = excluded.scanlator,
                chapter_number = excluded.chapter_number,
                volume_number = excluded.volume_number,
                last_updated = excluded.last_updated,
                thumbnail = excluded.thumbnail,
                lang = excluded.lang,
                locked = excluded.locked",
            );

            builder.build().execute(&*self.pool.read().await).await?;
        }

        Ok(())
    }

    pub async fn find_cached_manga_details(
        &self,
        manga_id: &MangaId,
    ) -> Result<Option<(crate::source::model::Manga, f64)>> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        let row = sqlx::query_as!(
            MangaDetailsRow,
            r#"
            SELECT 
                md.source_id AS "source_id!",
                md.id AS "id!", 
                md.title,
                md.author,
                md.artist,
                md.description,
                md.tags,
                md.cover_url,
                md.url,
                md.status AS "status!",
                md.nsfw AS "nsfw!",
                md.viewer AS "viewer!",
                md.last_updated,
                md.last_opened,
                COALESCE(MAX(cs.last_read), 0) AS "last_read: i64",
                md.date_added,
                COALESCE(AVG(COALESCE(cs.read, 0)), 0) AS "per_read: f64"
            FROM manga_details md
            LEFT JOIN manga_state ms
                ON ms.source_id = md.source_id
                AND ms.manga_id = md.id
            LEFT JOIN chapter_informations ci
                ON ci.source_id = md.source_id
                AND ci.manga_id = md.id
                AND (ms.preferred_scanlator IS NULL
                    OR ci.scanlator = ms.preferred_scanlator
                    OR ci.scanlator IS NULL)
            LEFT JOIN chapter_state cs
                ON cs.source_id = ci.source_id
                AND cs.manga_id = ci.manga_id
                AND cs.chapter_id = ci.chapter_id
            WHERE md.source_id = ?1 AND md.id = ?2
            GROUP BY md.source_id, md.id
            "#,
            source_id,
            manga_id
        )
        .fetch_optional(&*self.pool.read().await)
        .await?;

        Ok(row.map(|v| {
            let per_read = v.per_read.unwrap_or(0.0);
            let manga = v.into();
            (manga, per_read)
        }))
    }

    pub async fn upsert_cached_manga_details(
        &self,
        manga_id: &MangaId,
        manga: &crate::source::model::Manga,
    ) -> Result<()> {
        // Extract keys
        let source_id = manga_id.source_id().value();
        let id = manga_id.value();

        // Serialize tags to JSON (Option<Vec<String>> → Option<String>)
        let tags = manga
            .tags
            .as_ref()
            .map(|t| serde_json::to_string(t).unwrap());

        // Convert Url → Option<String>
        let cover_url = manga.cover_url.as_ref().map(|u| u.as_str().to_string());
        let url = manga.url.as_ref().map(|u| u.as_str().to_string());

        // Convert DateTime → Option<String> (ISO8601)
        let last_updated = manga.last_updated.map(|dt| dt.to_rfc3339());
        let last_opened = manga.last_opened.map(|dt| dt.to_rfc3339());
        let date_added = manga.date_added.map(|dt| dt.to_rfc3339());

        let status = manga.status.clone() as u8;
        let nsfw = manga.nsfw.clone() as u8;
        let viewer = manga.viewer.clone() as u8;

        sqlx::query!(
            r#"
            INSERT INTO manga_details (
                source_id,
                id,
                title,
                author,
                artist,
                description,
                tags,
                cover_url,
                url,
                status,
                nsfw,
                viewer,
                last_updated,
                last_opened,
                date_added
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            ON CONFLICT(source_id, id) DO UPDATE SET
                title        = excluded.title,
                author       = excluded.author,
                artist       = excluded.artist,
                description  = excluded.description,
                tags         = excluded.tags,
                cover_url    = excluded.cover_url,
                url          = excluded.url,
                status       = excluded.status,
                nsfw         = excluded.nsfw,
                viewer       = excluded.viewer,
                last_updated = excluded.last_updated,
                last_opened  = excluded.last_opened,
                date_added   = excluded.date_added
            "#,
            source_id,
            id,
            manga.title,
            manga.author,
            manga.artist,
            manga.description,
            tags,
            cover_url,
            url,
            status,
            nsfw,
            viewer,
            last_updated,
            last_opened,
            date_added,
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn find_manga_state(&self, manga_id: &MangaId) -> Result<Option<MangaState>> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        let maybe_row = sqlx::query_as!(
            MangaStateRow,
            r#"
                SELECT source_id, manga_id, preferred_scanlator
                FROM manga_state
                WHERE source_id = ?1 AND manga_id = ?2;
            "#,
            source_id,
            manga_id,
        )
        .fetch_optional(&*self.pool.read().await)
        .await?;

        Ok(maybe_row.map(|row| row.into()))
    }

    pub async fn upsert_manga_state(&self, manga_id: &MangaId, state: MangaState) -> Result<()> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        sqlx::query!(
            r#"
                INSERT INTO manga_state (source_id, manga_id, preferred_scanlator)
                VALUES (?1, ?2, ?3)
                ON CONFLICT DO UPDATE SET
                    preferred_scanlator = excluded.preferred_scanlator
            "#,
            source_id,
            manga_id,
            state.preferred_scanlator
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn upsert_manga_viewer(&self, manga_id: &MangaId, viewer: Option<i64>) -> Result<()> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        sqlx::query!(
            r#"
                INSERT INTO manga_state (source_id, manga_id, viewer)
                VALUES (?1, ?2, ?3)
                ON CONFLICT DO UPDATE SET
                    viewer = excluded.viewer
            "#,
            source_id,
            manga_id,
            viewer,
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn find_chapter_state(&self, chapter_id: &ChapterId) -> Result<Option<ChapterState>> {
        let source_id = chapter_id.source_id().value();
        let manga_id = chapter_id.manga_id().value();
        let chapter_id = chapter_id.value();

        // FIXME we should be able to just specify a override for the `read` field here,
        // but there's a bug in sqlx preventing us: https://github.com/launchbadge/sqlx/issues/2295
        let maybe_row = sqlx::query_as!(
            ChapterStateRow,
            r#"
                SELECT source_id, manga_id, chapter_id, read AS "read: bool", last_read AS "last_read?: i64" FROM chapter_state
                WHERE source_id = ?1 AND manga_id = ?2 AND chapter_id = ?3;
            "#,
            source_id,
            manga_id,
            chapter_id,
        )
        .fetch_optional(&*self.pool.read().await)
        .await?;

        Ok(maybe_row.map(|row| row.into()))
    }

    pub async fn find_chapter_states_for_manga(
        &self,
        manga_id: &MangaId,
    ) -> Result<HashMap<String, ChapterState>> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        let rows = sqlx::query_as!(
            ChapterStateRow,
            r#"
                SELECT source_id, manga_id, chapter_id, read AS "read: bool", last_read AS "last_read?: i64" FROM chapter_state
                WHERE source_id = ?1 AND manga_id = ?2;
            "#,
            source_id,
            manga_id,
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| (row.chapter_id.clone(), row.into()))
            .collect())
    }

    pub async fn upsert_chapter_state(
        &self,
        chapter_id: &ChapterId,
        state: ChapterState,
    ) -> Result<()> {
        let source_id = chapter_id.source_id().value();
        let manga_id = chapter_id.manga_id().value();
        let chapter_id = chapter_id.value();

        sqlx::query!(
            r#"
                INSERT INTO chapter_state (source_id, manga_id, chapter_id, read, last_read)
                VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT DO UPDATE SET
                    read = excluded.read,
                    last_read = excluded.last_read
            "#,
            source_id,
            manga_id,
            chapter_id,
            state.read,
            state.last_read,
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn mark_chapter_as_read(&self, id: &ChapterId, value: Option<bool>) -> Result<()> {
        let value = value.unwrap_or(true);
        let now = if value {
            Some(chrono::Utc::now().timestamp())
        } else {
            None
        };

        let source_id = id.source_id().value();
        let manga_id = id.manga_id().value();
        let chapter_id = id.value();

        sqlx::query!(
            r#"
            INSERT INTO chapter_state (source_id, manga_id, chapter_id, read, last_read)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT DO UPDATE SET
                read = excluded.read,
                last_read = CASE
                    WHEN excluded.read = TRUE THEN excluded.last_read
                    ELSE NULL
                END
        "#,
            source_id,
            manga_id,
            chapter_id,
            value,
            now,
        )
        .execute(&*self.pool.read().await)
        .await?;

        self.sync_reading_status_with_progress(source_id, manga_id)
            .await?;

        Ok(())
    }

    pub async fn update_last_read_chapter(&self, id: &ChapterId) -> Result<()> {
        let now = chrono::Utc::now().timestamp();

        let source_id = id.source_id().value();
        let manga_id = id.manga_id().value();
        let chapter_id = id.value();

        sqlx::query!(
            r#"
            INSERT INTO chapter_state (source_id, manga_id, chapter_id, read, last_read)
            VALUES (?1, ?2, ?3, FALSE, ?4)
            ON CONFLICT DO UPDATE SET
                last_read = excluded.last_read
        "#,
            source_id,
            manga_id,
            chapter_id,
            now,
        )
        .execute(&*self.pool.read().await)
        .await?;

        // Opening a chapter does not advance the reading status: only
        // `read = 1` counts. The frontend marks the chapter read at the
        // end of the book (see `onEndOfBookCallback`).

        Ok(())
    }

    pub async fn get_last_check_update_manga(&self, id: &MangaId) -> Result<Option<(i64, i64)>> {
        let source_id = id.source_id().value();
        let manga_id = id.value();

        let maybe_row = sqlx::query!(
            r#"SELECT last_check, next_ts_arima FROM last_check_update WHERE source_id = ?1 AND manga_id = ?2"#,
            source_id,
            manga_id,
        )
        .fetch_optional(&*self.pool.read().await)
        .await?;

        Ok(maybe_row.map(|row| (row.last_check, row.next_ts_arima)))
    }

    pub async fn set_last_check_update_manga(
        &self,
        id: &MangaId,
        value: i64,
        next_ts_arima: i64,
    ) -> Result<()> {
        let source_id = id.source_id().value();
        let manga_id = id.value();

        sqlx::query!(
            r#"
            INSERT INTO last_check_update (
                source_id,
                manga_id,
                last_check,
                next_ts_arima
            ) VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(source_id, manga_id) DO UPDATE SET
                last_check = excluded.last_check,
                next_ts_arima = excluded.next_ts_arima
            "#,
            source_id,
            manga_id,
            value,
            next_ts_arima
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn delete_last_check_update_manga(&self, id: &MangaId) -> Result<()> {
        let source_id = id.source_id().value();
        let manga_id = id.value();

        sqlx::query!(
            r#"
            DELETE FROM last_check_update WHERE source_id = ?1 AND manga_id = ?2
            "#,
            source_id,
            manga_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn insert_notification(
        &self,
        manga_id: &MangaId,
        new_chapters: &[ChapterInformation],
    ) -> Result<(), sqlx::Error> {
        if new_chapters.is_empty() {
            return Ok(());
        }

        let now = chrono::Utc::now().timestamp();

        // Build query string: "(?, ?, ?, ?, ?), (?, ?, ?, ?, ?), ..."
        let mut sql = String::from(
            "INSERT INTO notifications (source_id, manga_id, chapter_id, created_at) VALUES ",
        );

        for (i, _) in new_chapters.iter().enumerate() {
            if i > 0 {
                sql.push_str(", ");
            }
            sql.push_str("(?, ?, ?, ?)");
        }

        // Create query
        let mut query = sqlx::query(sqlx::AssertSqlSafe(&*sql));

        // Bind all values in order
        for ch in new_chapters {
            query = query
                .bind(manga_id.source_id().value())
                .bind(manga_id.value()) // manga_id
                .bind(ch.id.value()) // chapter_id
                .bind(now); // created_at
        }

        // Execute
        query.execute(&*self.pool.read().await).await?;

        Ok(())
    }

    pub async fn get_next_ts_arima_min(
        &self,
        skip_sources: &Vec<&str>,
    ) -> Result<Option<(MangaId, i64)>> {
        let condition = if skip_sources.is_empty() {
            "".into()
        } else {
            format!(
                "AND source_id NOT IN ({})",
                std::iter::repeat_n("?", skip_sources.len())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };

        let sql = format!(
            r#"
            SELECT manga_id, source_id, next_ts_arima
            FROM last_check_update
            WHERE next_ts_arima IS NOT NULL
            {condition}
            ORDER BY next_ts_arima ASC
            LIMIT 1
            "#
        );

        let mut query = sqlx::query(sqlx::AssertSqlSafe(&*sql));

        for s in skip_sources {
            query = query.bind(s);
        }

        let row = query.fetch_optional(&*self.pool.read().await).await?;

        use sqlx::Row;
        Ok(row.map(|row| {
            (
                MangaId::from_strings(
                    row.get::<String, _>("source_id"),
                    row.get::<String, _>("manga_id"),
                ),
                row.get::<i64, _>("next_ts_arima"),
            )
        }))
    }

    pub async fn get_due_mangas(&self) -> Result<Vec<(MangaId, PublishingStatus)>> {
        let now = chrono::Utc::now().timestamp();
        let due_mangas = sqlx::query!(
            r#"
            SELECT
                ml.manga_id, ml.source_id, md.status
            FROM
                last_check_update ml
            LEFT JOIN manga_details md
            ON ml.manga_id = md.id AND
                ml.source_id = md.source_id
            WHERE ml.next_ts_arima <= ?1
            "#,
            now
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(due_mangas
            .into_iter()
            .map(|row| {
                (
                    MangaId::from_strings(row.source_id, row.manga_id),
                    row.status
                        .map(|s| {
                            <PublishingStatus as num_enum::FromPrimitive>::from_primitive(s as u8)
                        })
                        .unwrap_or(PublishingStatus::Unknown),
                )
            })
            .collect())
    }

    pub async fn get_count_notifications(&self) -> Result<i32> {
        let value = sqlx::query!(
            r#"
            SELECT
                COUNT(*) as "count: i32"
            FROM
                notifications
            WHERE is_read = 0
            "#
        )
        .fetch_one(&*self.pool.read().await)
        .await?;

        Ok(value.count)
    }

    pub async fn get_notifications(&self) -> Result<Vec<NotificationInformation>> {
        let rows = sqlx::query_as!(
            NotificationInformationRow,
            r#"
            SELECT
                n.id,
                n.source_id,
                n.manga_id,
                n.chapter_id,
                mi.title AS manga_title,
                md.cover_url AS manga_cover,
                md.status AS manga_status,
                ci.title AS chapter_title,
                ci.chapter_number,
                n.created_at
            FROM
                notifications n
            LEFT JOIN manga_informations mi
                ON mi.manga_id = n.manga_id AND mi.source_id = n.source_id
            LEFT JOIN manga_details md
                ON md.id = n.manga_id AND md.source_id = n.source_id
            LEFT JOIN chapter_informations ci
                ON ci.manga_id = n.manga_id AND ci.source_id = n.source_id AND ci.chapter_id = n.chapter_id
            WHERE
                n.is_read = 0
            ORDER BY
                n.created_at DESC
            "#,
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows.into_iter().map(|row| row.into()).collect())
    }

    pub async fn delete_notification(&self, id: i32) -> Result<()> {
        sqlx::query!(
            r#"
            DELETE FROM notifications WHERE id = ?1
            "#,
            id
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn clear_notifications(&self) -> Result<()> {
        sqlx::query!(
            r#"
            DELETE FROM notifications WHERE 1 = 1
            "#,
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn set_chapters_read_state(
        &self,
        manga_id: &MangaId,
        ids: &[ChapterId],
        read: bool,
    ) -> anyhow::Result<Option<usize>> {
        if ids.is_empty() {
            return self.count_unread_chapters(manga_id).await;
        }

        // --- Build VALUES (?, ?, ?, ?, ?), (?, ?, ?, ?, ?), ... ---
        // Each row: (source_id, manga_id, chapter_id, read, last_read)
        let mut sql = String::from(
            r#"
            INSERT INTO chapter_state (source_id, manga_id, chapter_id, read, last_read)
            VALUES
            "#,
        );

        for i in 0..ids.len() {
            if i > 0 {
                sql.push_str(", ");
            }
            sql.push_str("(?, ?, ?, ?, ?)");
        }

        sql.push_str(
            r#"
            ON CONFLICT (source_id, manga_id, chapter_id)
            DO UPDATE SET
                read = excluded.read,
                last_read = CASE
                    WHEN excluded.read = TRUE THEN COALESCE(chapter_state.last_read, excluded.last_read)
                    ELSE NULL
                END
            "#,
        );

        let now = if read {
            Some(chrono::Utc::now().timestamp())
        } else {
            None
        };
        let mut query = sqlx::query(sqlx::AssertSqlSafe(&*sql));

        for id in ids {
            query = query
                .bind(id.source_id().value())
                .bind(id.manga_id().value())
                .bind(id.value())
                .bind(read)
                .bind(now);
        }

        query.execute(&*self.pool.read().await).await?;

        let source_id = manga_id.source_id().value();
        let id = manga_id.value();
        self.sync_reading_status_with_progress(source_id, id)
            .await?;

        self.count_unread_chapters(manga_id).await
    }

    pub async fn list_tracking_bindings(&self, manga_id: &MangaId) -> Result<Vec<TrackingBinding>> {
        let rows: Vec<TrackingBindingRow> = sqlx::query_as!(
            TrackingBindingRow,
            r#"
            SELECT
                service,
                remote_media_id,
                remote_title,
                remote_url,
                total_chapters,
                total_volumes,
                last_synced_progress,
                last_synced_at,
                started_at,
                completed_at
            FROM manga_tracking
            WHERE source_id = ?1 AND manga_id = ?2
            ORDER BY service ASC
            "#,
            manga_id.source_id().value(),
            manga_id.value(),
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        rows.into_iter()
            .map(TrackingBinding::try_from)
            .collect::<std::result::Result<Vec<_>, _>>()
    }

    pub async fn upsert_tracking_binding(
        &self,
        manga_id: &MangaId,
        candidate: &TrackingCandidate,
    ) -> Result<()> {
        sqlx::query!(
            r#"
            INSERT INTO manga_tracking (
                source_id,
                manga_id,
                service,
                remote_media_id,
                remote_title,
                remote_url,
                total_chapters,
                total_volumes
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT (source_id, manga_id, service) DO UPDATE SET
                remote_media_id = excluded.remote_media_id,
                remote_title = excluded.remote_title,
                remote_url = excluded.remote_url,
                total_chapters = excluded.total_chapters,
                total_volumes = excluded.total_volumes
            "#,
            manga_id.source_id().value(),
            manga_id.value(),
            candidate.service.as_str(),
            candidate.remote_media_id,
            &candidate.title,
            candidate.url.as_ref().map(|value| value.to_string()),
            candidate.total_chapters,
            candidate.total_volumes
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn delete_tracking_binding(
        &self,
        manga_id: &MangaId,
        service: TrackingService,
    ) -> Result<()> {
        sqlx::query!(
            r#"
            DELETE FROM manga_tracking
            WHERE source_id = ?1 AND manga_id = ?2 AND service = ?3
            "#,
            manga_id.source_id().value(),
            manga_id.value(),
            service.as_str()
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn set_tracking_sync_state(
        &self,
        manga_id: &MangaId,
        service: TrackingService,
        progress: Option<i64>,
        synced_at: Option<i64>,
        started_at: Option<i64>,
        completed_at: Option<i64>,
    ) -> Result<()> {
        sqlx::query!(
            r#"
            UPDATE manga_tracking
            SET last_synced_progress = ?4,
                last_synced_at = ?5,
                started_at = ?6,
                completed_at = ?7
            WHERE source_id = ?1 AND manga_id = ?2 AND service = ?3
            "#,
            manga_id.source_id().value(),
            manga_id.value(),
            service.as_str(),
            progress,
            synced_at,
            started_at,
            completed_at,
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn set_tracking_dates(
        &self,
        manga_id: &MangaId,
        service: TrackingService,
        started_at: Option<i64>,
        completed_at: Option<i64>,
    ) -> Result<()> {
        sqlx::query!(
            r#"
            UPDATE manga_tracking
            SET started_at = ?4,
                completed_at = ?5
            WHERE source_id = ?1 AND manga_id = ?2 AND service = ?3
            "#,
            manga_id.source_id().value(),
            manga_id.value(),
            service.as_str(),
            started_at,
            completed_at
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    pub async fn get_local_tracking_progress(
        &self,
        manga_id: &MangaId,
    ) -> Result<TrackingProgressSnapshot> {
        let row = sqlx::query_as!(
            LocalTrackingProgressRow,
            r#"
            SELECT
                MAX(CASE WHEN cs.read = 1 THEN ci.chapter_number END) AS progress_number,
                SUM(CASE WHEN cs.read = 1 THEN 1 ELSE 0 END) AS progress_count,
                COUNT(*) AS total_count
            FROM chapter_informations ci
            LEFT JOIN chapter_state cs
                ON ci.source_id = cs.source_id
                AND ci.manga_id = cs.manga_id
                AND ci.chapter_id = cs.chapter_id
            LEFT JOIN manga_state ms
                ON ms.source_id = ci.source_id
                AND ms.manga_id = ci.manga_id
            WHERE ci.source_id = ?1
                AND ci.manga_id = ?2
                AND (
                    ms.preferred_scanlator IS NULL
                    OR ci.scanlator = ms.preferred_scanlator
                    OR ci.scanlator IS NULL
                )
            "#,
            manga_id.source_id().value(),
            manga_id.value()
        )
        .fetch_one(&*self.pool.read().await)
        .await?;

        let chapter_progress = row
            .progress_number
            .map(|value: f64| value.floor() as i64)
            .or(row.progress_count);

        Ok(TrackingProgressSnapshot {
            status: if chapter_progress.unwrap_or_default() > 0 {
                Some(TrackingStatus::Current)
            } else if row.total_count.unwrap_or_default() > 0 {
                Some(TrackingStatus::Planning)
            } else {
                None
            },
            chapter_progress,
            volume_progress: None,
            updated_at: Some(chrono::Utc::now().timestamp()),
            started_at: None,
            completed_at: None,
        })
    }

    pub async fn get_playlists(&self) -> Result<Vec<Playlist>> {
        let playlists = sqlx::query_as!(Playlist, "SELECT id, name FROM playlists")
            .fetch_all(&*self.pool.read().await)
            .await?;

        Ok(playlists)
    }

    pub async fn create_playlist(&self, name: String) -> Result<Playlist> {
        let row: (i64,) = sqlx::query_as("INSERT INTO playlists (name) VALUES (?1) RETURNING id")
            .bind(&name)
            .fetch_one(&*self.pool.read().await)
            .await?;

        Ok(Playlist { id: row.0, name })
    }

    pub async fn delete_playlist(&self, id: i64) -> Result<()> {
        sqlx::query!("DELETE FROM playlists WHERE id = ?1", id)
            .execute(&*self.pool.read().await)
            .await?;

        Ok(())
    }

    pub async fn rename_playlist(&self, id: i64, name: String) -> Result<()> {
        sqlx::query!("UPDATE playlists SET name = ?1 WHERE id = ?2", name, id)
            .execute(&*self.pool.read().await)
            .await?;

        Ok(())
    }

    pub async fn add_manga_to_playlist(&self, playlist_id: i64, manga_id: MangaId) -> Result<()> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        sqlx::query!("INSERT INTO playlist_mangas (playlist_id, source_id, manga_id) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING", playlist_id, source_id, manga_id)
            .execute(&*self.pool.read().await)
            .await?;

        Ok(())
    }

    pub async fn remove_manga_from_playlist(
        &self,
        playlist_id: i64,
        manga_id: MangaId,
    ) -> Result<()> {
        let source_id = manga_id.source_id().value();
        let manga_id = manga_id.value();

        sqlx::query!("DELETE FROM playlist_mangas WHERE playlist_id = ?1 AND source_id = ?2 AND manga_id = ?3", playlist_id, source_id, manga_id)
            .execute(&*self.pool.read().await)
            .await?;

        Ok(())
    }

    /// In seed (`id`) order, which is the automation progression order.
    pub async fn get_reading_statuses(&self) -> Result<Vec<crate::model::ReadingStatus>> {
        let rows = sqlx::query_as!(
            crate::model::ReadingStatus,
            r#"
            SELECT id, name
            FROM reading_statuses
            ORDER BY id ASC
            "#
        )
        .fetch_all(&*self.pool.read().await)
        .await?;

        Ok(rows)
    }

    /// The manual override. Unguarded on purpose: only automation is
    /// forward-only, so the picker must be able to move a manga backwards and
    /// to drop it.
    pub async fn set_manga_status(
        &self,
        source_id: &str,
        manga_id: &str,
        status_id: i64,
    ) -> Result<()> {
        sqlx::query!(
            r#"
            INSERT INTO manga_reading_status (source_id, manga_id, status_id)
            VALUES (?1, ?2, ?3)
            ON CONFLICT (source_id, manga_id) DO UPDATE SET status_id = excluded.status_id
            "#,
            source_id,
            manga_id,
            status_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    /// The stored reading status id, `None` when the manga has no row.
    ///
    /// Test-only: nothing in production needs a single manga's status row back.
    #[cfg(test)]
    pub async fn find_manga_status_id(&self, manga_id: &MangaId) -> Result<Option<i64>> {
        let row: Option<(i64,)> = sqlx::query_as(
            r#"
            SELECT status_id
            FROM manga_reading_status
            WHERE source_id = ?1 AND manga_id = ?2
            "#,
        )
        .bind(manga_id.source_id().value())
        .bind(manga_id.value())
        .fetch_optional(&*self.pool.read().await)
        .await?;

        Ok(row.map(|(status_id,)| status_id))
    }

    /// Recomputes a manga's reading status from its read progress, moving
    /// it forward only: automation never moves a manga backward and never
    /// assigns Dropped.
    ///
    /// Only genuinely read chapters (`read = 1`) count: merely opening one
    /// (which only sets `last_read`) deliberately does not advance the
    /// status, so a previewed manga stays Unread until a chapter is
    /// actually marked read. Chapters are compared by number, not by row:
    /// each scanlator contributes its own row per number, so both counts
    /// use distinct numbers over the preferred-scanlator slice the library
    /// listing shows. Only chapters with a non-NULL `chapter_number`
    /// count as known, so extras without a number never mark a series
    /// finished.
    ///
    /// Automation only manages library members, and the status picker may
    /// leave rows for manga outside it, so membership is read from
    /// `manga_library`: non-members return before any write, while a
    /// member without a row still counts as below any real status.
    /// Dropped is structurally unreachable: status ids ascend with
    /// progression (Unread 1 < Reading 2 < On Hold 3 < Completed 4 <
    /// Dropped 5), so no read activity ever targets it. Backward moves and
    /// dropping stay manual-only via the status picker. That seed order in
    /// the `reading_statuses` migration must never be renumbered. The
    /// final write repeats the forward check in its own `WHERE`, so a
    /// manual choice committed between the pre-read and the write still
    /// wins; the pre-read only spares a pointless write once the status
    /// has converged.
    pub async fn sync_reading_status_with_progress(
        &self,
        source_id: &str,
        manga_id: &str,
    ) -> Result<()> {
        let Some(row) = sqlx::query!(
            r#"
            WITH slice AS MATERIALIZED (
                SELECT
                    ci.chapter_number,
                    cs.read AS is_read
                FROM chapter_informations ci
                LEFT JOIN chapter_state cs
                    ON cs.source_id = ci.source_id
                    AND cs.manga_id = ci.manga_id
                    AND cs.chapter_id = ci.chapter_id
                LEFT JOIN manga_state ms
                    ON ms.source_id = ci.source_id AND ms.manga_id = ci.manga_id
                WHERE ci.source_id = ?1
                AND ci.manga_id = ?2
                AND (ms.preferred_scanlator IS NULL
                    OR ci.scanlator = ms.preferred_scanlator
                    OR ci.scanlator IS NULL)
            )
            SELECT
                mrs.status_id AS "status_id?: i64",
                EXISTS (SELECT 1 FROM slice WHERE is_read = 1) AS "started!: bool",
                EXISTS (SELECT 1 FROM slice WHERE chapter_number IS NOT NULL) AS "known!: bool",
                NOT EXISTS (
                    SELECT chapter_number FROM slice
                    WHERE chapter_number IS NOT NULL
                    EXCEPT
                    SELECT chapter_number FROM slice
                    WHERE is_read = 1 AND chapter_number IS NOT NULL
                ) AS "read_all_known!: bool",
                md.status AS "publishing_status?: i64"
            FROM manga_library lib
            LEFT JOIN manga_reading_status mrs
                ON mrs.source_id = lib.source_id
                AND mrs.manga_id = lib.manga_id
            LEFT JOIN manga_details md
                ON md.source_id = lib.source_id AND md.id = lib.manga_id
            WHERE lib.source_id = ?1 AND lib.manga_id = ?2
            "#,
            source_id,
            manga_id
        )
        .fetch_optional(&*self.pool.read().await)
        .await?
        else {
            return Ok(());
        };
        let current = row.status_id.unwrap_or(0);

        let target_id = if !row.started {
            1
        } else if !row.known || !row.read_all_known {
            2
        } else {
            match row.publishing_status {
                Some(2) | Some(3) => 4,
                _ => 3,
            }
        };

        if target_id <= current {
            return Ok(());
        }
        self.upsert_status_forward_only(source_id, manga_id, target_id)
            .await
    }

    /// Stores `target_id`, moving the stored status forward only. The guard
    /// lives in the write itself, so it stays atomic against a concurrent
    /// manual choice: a `WHERE` that matches nothing updates nothing and
    /// reports success.
    async fn upsert_status_forward_only(
        &self,
        source_id: &str,
        manga_id: &str,
        target_id: i64,
    ) -> Result<()> {
        sqlx::query!(
            r#"
            INSERT INTO manga_reading_status (source_id, manga_id, status_id)
            VALUES (?1, ?2, ?3)
            ON CONFLICT (source_id, manga_id) DO UPDATE SET status_id = excluded.status_id
            WHERE excluded.status_id > manga_reading_status.status_id
            "#,
            source_id,
            manga_id,
            target_id
        )
        .execute(&*self.pool.read().await)
        .await?;

        Ok(())
    }

    /// SQL for the status-filtered listing.
    ///
    /// Shares the CTE, the joins and the aggregate with the other listings:
    /// only the base table, the `IN` filter and the leading status grouping
    /// differ. Binds one parameter per status id, in order.
    ///
    /// Restricted to library members: a status can be set from search results
    /// on a manga that was never added. This listing feeds the library view,
    /// and the mapping marks every row `in_library`, so those rows must be
    /// filtered out here.
    fn status_listing_sql(status_ids: &[i64], sorting_mode: &LibrarySortingMode) -> String {
        let placeholders: Vec<String> = (0..status_ids.len())
            .map(|index| format!("?{}", index + 1))
            .collect();
        let filter = format!(
            "WHERE ml.status_id IN ({}) AND EXISTS (
                SELECT 1 FROM manga_library lib
                WHERE lib.source_id = ml.source_id AND lib.manga_id = ml.manga_id
            )",
            placeholders.join(", ")
        );
        let order_by = if sorting_mode.sorts_by_reading_status() {
            sorting_mode.order_by_clause()
        } else {
            format!(
                "ORDER BY ml.status_id ASC, {}",
                sorting_mode.order_by_list()
            )
        };
        Self::manga_listing_sql_for("manga_reading_status", &filter, &order_by)
    }

    pub async fn get_mangas_by_status(
        &self,
        status_ids: &[i64],
        source_collection: &impl SourceCollection,
        library_sorting_mode: &crate::settings::LibrarySortingMode,
    ) -> Result<Vec<Manga>> {
        if status_ids.is_empty() {
            return Ok(Vec::new());
        }

        let sql = Self::status_listing_sql(status_ids, library_sorting_mode);

        let mut query =
            sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(&*sql));
        for &status_id in status_ids {
            query = query.bind(status_id);
        }
        let rows = query.fetch_all(&*self.pool.read().await).await?;

        Ok(Self::mangas_from_rows(rows, source_collection, true))
    }
}

/// Represents a manga entry in the user's library, joined with its information
/// and the computed number of unread chapters.
#[derive(sqlx::FromRow)]
pub struct MangaLibraryRowWithReadCount {
    /// ID of the source (e.g., MangaDex, NHentai, etc.)
    pub source_id: String,

    /// ID of the manga within the source
    pub manga_id: String,

    /// Manga title (nullable in DB)
    pub title: Option<String>,

    /// Author name (nullable in DB)
    pub author: Option<String>,

    /// Artist name (nullable in DB)
    pub artist: Option<String>,

    /// Cover image URL (nullable in DB)
    pub cover_url: Option<String>,

    /// Number of unread chapters (computed via COUNT)
    /// Compatible sqlx but never None in practice
    pub unread_chapters_count: Option<i64>,

    /// Timestamp of the last read chapter (nullable in DB)
    pub last_read: Option<i64>,

    /// Effective viewer: COALESCE(manga_state.viewer, manga_informations.viewer, 0)
    pub viewer: Option<i64>,
    pub state_viewer: i64,

    /// Reading status ID, NULL when the manga has no `manga_reading_status` row
    #[sqlx(default)]
    pub status_id: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct MangaInformationsRow {
    source_id: String,
    manga_id: String,
    title: Option<String>,
    author: Option<String>,
    artist: Option<String>,
    cover_url: Option<String>,
}

impl From<MangaInformationsRow> for MangaInformation {
    fn from(value: MangaInformationsRow) -> Self {
        Self {
            id: MangaId::from_strings(value.source_id, value.manga_id),
            title: value.title,
            author: value.author,
            artist: value.artist,
            cover_url: value
                .cover_url
                .map(|url_string| url_string.as_str().try_into().unwrap()),
            viewer: MangaViewer::default(),
        }
    }
}

#[derive(sqlx::FromRow)]
struct MangaDetailsRow {
    source_id: String,
    id: String,
    title: Option<String>,
    author: Option<String>,
    artist: Option<String>,
    description: Option<String>,
    tags: Option<String>,
    cover_url: Option<String>,
    url: Option<String>,
    status: i64,
    nsfw: i64,
    viewer: i64,
    // FIXME i dont think those are needed, the sources have no way of creating them
    last_updated: Option<String>,
    last_opened: Option<String>,
    last_read: Option<i64>,
    date_added: Option<String>,

    pub per_read: Option<f64>,
}
impl From<MangaDetailsRow> for crate::source::model::Manga {
    fn from(row: MangaDetailsRow) -> Self {
        // Parse enums (SQLite returns INTEGER as i64)
        let status = crate::source::model::PublishingStatus::from(row.status as u8);
        let nsfw = crate::source::model::MangaContentRating::from(row.nsfw as u8);
        let viewer = MangaViewer::from(row.viewer as u8);

        // Parse tags JSON
        let tags = row.tags.map(|json| serde_json::from_str(&json).unwrap());

        // Parse URLs
        let cover_url = row
            .cover_url
            .as_ref()
            .map(|s| s.as_str().try_into().unwrap());

        let url = row.url.as_ref().map(|s| s.as_str().try_into().unwrap());

        // Parse datetime
        let parse_dt = |v: Option<String>| {
            v.map(|s| {
                chrono::DateTime::parse_from_rfc3339(&s)
                    .unwrap()
                    .with_timezone(&chrono_tz::UTC)
            })
        };

        Self {
            source_id: row.source_id,
            id: row.id,
            title: row.title,
            author: row.author,
            artist: row.artist,
            description: row.description,

            tags,
            cover_url,
            url,

            status,
            nsfw,
            viewer,

            last_updated: parse_dt(row.last_updated),
            last_opened: parse_dt(row.last_opened),
            last_read: row
                .last_read
                .filter(|&last_read| last_read >= 0)
                .and_then(|last_read| {
                    chrono::Utc
                        .timestamp_opt(last_read, 0)
                        .single()
                        .map(|d| d.with_timezone(&chrono_tz::UTC))
                }),
            date_added: parse_dt(row.date_added),
        }
    }
}

#[derive(sqlx::FromRow)]
struct ChapterInformationsRow {
    source_id: String,
    manga_id: String,
    chapter_id: String,
    #[allow(dead_code)]
    manga_order: i64,
    title: Option<String>,
    scanlator: Option<String>,
    chapter_number: Option<f64>,
    volume_number: Option<f64>,
    last_updated: Option<i64>,
    thumbnail: Option<String>,
    lang: Option<String>,
    locked: i64,
}

impl From<ChapterInformationsRow> for ChapterInformation {
    fn from(value: ChapterInformationsRow) -> Self {
        Self {
            id: ChapterId::from_strings(value.source_id, value.manga_id, value.chapter_id),
            title: value.title,
            scanlator: value.scanlator,
            chapter_number: value.chapter_number.map(|v| v as f32),
            volume_number: value.volume_number.map(|v| v as f32),
            last_updated: value.last_updated,
            thumbnail: value.thumbnail.and_then(|s| Url::parse(&s).ok()),
            lang: value.lang,

            url: None,
            locked: Some(value.locked != 0),
        }
    }
}

#[derive(sqlx::FromRow)]
struct MangaLibraryRow {
    source_id: String,
    manga_id: String,
}

impl MangaLibraryRow {
    pub fn manga_id(self) -> MangaId {
        MangaId::from_strings(self.source_id, self.manga_id)
    }
}

struct SiblingRow {
    source_id: String,
    manga_id: String,
}

#[derive(sqlx::FromRow)]
#[allow(dead_code)]
struct ChapterStateRow {
    source_id: String,
    manga_id: String,
    chapter_id: String,
    read: bool,
    last_read: Option<i64>,
}

impl From<ChapterStateRow> for ChapterState {
    fn from(value: ChapterStateRow) -> Self {
        Self {
            read: value.read,
            last_read: value.last_read,
        }
    }
}

#[derive(sqlx::FromRow)]
struct UnreadChaptersRow {
    count: Option<i64>,
    has_chapters: Option<bool>,
}

#[derive(sqlx::FromRow)]
struct UnreadChaptersRowFull {
    source_id: String,
    manga_id: String,
    count: Option<i32>,
    last_time: Option<i32>,
    in_library: bool,
}

#[derive(sqlx::FromRow)]
#[allow(dead_code)]
struct MangaStateRow {
    source_id: String,
    manga_id: String,
    preferred_scanlator: Option<String>,
}

impl From<MangaStateRow> for MangaState {
    fn from(value: MangaStateRow) -> Self {
        Self {
            preferred_scanlator: value.preferred_scanlator,
        }
    }
}

#[derive(sqlx::FromRow)]
struct NotificationInformationRow {
    id: i64,
    source_id: String,
    manga_id: String,
    chapter_id: String,
    manga_title: Option<String>,
    manga_cover: Option<String>,
    manga_status: Option<i64>,
    chapter_title: Option<String>,
    chapter_number: Option<f64>,
    created_at: i64,
}

#[derive(sqlx::FromRow)]
struct TrackingBindingRow {
    service: String,
    remote_media_id: i64,
    remote_title: String,
    remote_url: Option<String>,
    total_chapters: Option<i64>,
    total_volumes: Option<i64>,
    last_synced_progress: Option<i64>,
    last_synced_at: Option<i64>,
    started_at: Option<i64>,
    completed_at: Option<i64>,
}

impl TryFrom<TrackingBindingRow> for TrackingBinding {
    type Error = anyhow::Error;

    fn try_from(value: TrackingBindingRow) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            service: value.service.parse()?,
            remote_media_id: value.remote_media_id,
            remote_title: value.remote_title,
            remote_url: value.remote_url.and_then(|url| Url::parse(&url).ok()),
            total_chapters: value.total_chapters,
            total_volumes: value.total_volumes,
            last_synced_progress: value.last_synced_progress,
            last_synced_at: value.last_synced_at,
            started_at: value.started_at,
            completed_at: value.completed_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct LocalTrackingProgressRow {
    progress_number: Option<f64>,
    progress_count: Option<i64>,
    total_count: Option<i64>,
}

impl From<NotificationInformationRow> for NotificationInformation {
    fn from(value: NotificationInformationRow) -> Self {
        Self {
            id: value.id,
            chapter_id: ChapterId::from_strings(value.source_id, value.manga_id, value.chapter_id),
            manga_title: value.manga_title.unwrap_or("Unknown".to_owned()),
            manga_cover: value
                .manga_cover
                .map(|u| url::Url::parse(&u).map(Some).unwrap_or(None))
                .unwrap_or(None),
            manga_status: value.manga_status,
            chapter_title: value.chapter_title.unwrap_or("Unknown".to_owned()),
            chapter_number: value.chapter_number.unwrap_or(-1.0),
            created_at: value.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn chapter_information(manga_id: &MangaId, chapter_id: &str, lang: &str) -> ChapterInformation {
        ChapterInformation {
            id: ChapterId::new(manga_id.clone(), chapter_id.to_string()),
            title: Some(chapter_id.to_string()),
            scanlator: Some("scanlator".to_string()),
            chapter_number: None,
            volume_number: None,
            last_updated: None,
            thumbnail: None,
            lang: Some(lang.to_string()),
            url: None,
            locked: None,
        }
    }

    async fn test_database() -> (tempfile::TempDir, Database) {
        let directory = tempdir().unwrap();
        let database = Database::new(&directory.path().join("database.sqlite"))
            .await
            .unwrap();
        (directory, database)
    }

    #[tokio::test]
    async fn runtime_indexes_exist_after_open() {
        let (_directory, database) = test_database().await;
        let pool = database.pool.read().await;
        for (name, _) in RUNTIME_INDEXES {
            let found: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1",
            )
            .bind(name)
            .fetch_optional(&*pool)
            .await
            .unwrap();
            assert_eq!(found, Some(1), "missing index {name}");
        }
    }

    fn manga_information(id: MangaId, name: &str) -> MangaInformation {
        MangaInformation {
            id,
            title: Some(name.to_string()),
            author: None,
            artist: None,
            cover_url: None,
            viewer: MangaViewer::default(),
        }
    }

    /// Every sorting mode, so the loop below cannot silently cover fewer.
    const SORTING_MODES: [LibrarySortingMode; 12] = [
        LibrarySortingMode::Ascending,
        LibrarySortingMode::Descending,
        LibrarySortingMode::TitleAsc,
        LibrarySortingMode::TitleDesc,
        LibrarySortingMode::UnreadAsc,
        LibrarySortingMode::UnreadDesc,
        LibrarySortingMode::LastReadAsc,
        LibrarySortingMode::LastReadDesc,
        LibrarySortingMode::SourceAsc,
        LibrarySortingMode::SourceDesc,
        LibrarySortingMode::ReadingStatusAsc,
        LibrarySortingMode::ReadingStatusDesc,
    ];

    /// A database with three library entries: `read` fully read, `never` never
    /// read, `partial` with one of three chapters read. Returns the database
    /// and the playlist the three entries were also added to.
    async fn database_with_mixed_read_state() -> (tempfile::TempDir, Database, i64) {
        let (directory, database) = test_database().await;

        let informations = ["read", "never", "partial"]
            .into_iter()
            .map(|manga_id| {
                let id = MangaId::from_strings("source".to_string(), manga_id.to_string());
                let information = manga_information(id.clone(), manga_id);
                // Three chapters each, so the unread counts are distinguishable.
                let chapters = (1..=3)
                    .map(|number| {
                        let mut chapter =
                            chapter_information(&id, &format!("chapter{number}"), "en");
                        chapter.chapter_number = Some(number as f32);
                        chapter
                    })
                    .collect::<Vec<_>>();
                (information, chapters)
            })
            .collect::<Vec<_>>();
        for (information, chapters) in &informations {
            database
                .upsert_cached_chapter_informations(&information.id, chapters)
                .await
                .unwrap();
        }
        let informations = informations
            .into_iter()
            .map(|(information, _)| information)
            .collect::<Vec<_>>();
        database
            .upsert_cached_manga_information(&informations)
            .await
            .unwrap();

        for manga_id in ["read", "never", "partial"] {
            let id = MangaId::from_strings("source".to_string(), manga_id.to_string());
            database.add_manga_to_library(id.clone()).await.unwrap();
        }
        // "read": every chapter read. "partial": only the first one. "never":
        // no chapter state at all, so the aggregate sees no rows. The chapter
        // ids must match the ones the fixture inserted, otherwise the listing
        // aggregates join on nothing.
        for (manga_id, chapters) in [
            ("read", vec!["chapter1", "chapter2", "chapter3"]),
            ("partial", vec!["chapter1"]),
        ] {
            let id = MangaId::from_strings("source".to_string(), manga_id.to_string());
            for chapter_id in chapters {
                database
                    .mark_chapter_as_read(
                        &ChapterId::new(id.clone(), chapter_id.to_string()),
                        Some(true),
                    )
                    .await
                    .unwrap();
            }
        }

        let playlist = database
            .create_playlist("listing".to_string())
            .await
            .unwrap();
        for manga_id in ["read", "never", "partial"] {
            let id = MangaId::from_strings("source".to_string(), manga_id.to_string());
            database
                .add_manga_to_playlist(playlist.id, id)
                .await
                .unwrap();
        }

        (directory, database, playlist.id)
    }

    #[tokio::test]
    async fn duplicate_manga_ids_do_not_inflate_unread_counts() {
        let (_directory, database, _playlist_id) = database_with_mixed_read_state().await;
        let partial = MangaId::from_strings("source".to_string(), "partial".to_string());

        let counts = database
            .fetch_unread_chapter_counts_minimal(&[
                partial.clone(),
                partial.clone(),
                partial.clone(),
            ])
            .await
            .unwrap();

        assert_eq!(counts.get(&partial).map(|entry| entry.0), Some(Some(2)));
    }

    /// Both listing queries must be valid SQL for every sorting mode.
    ///
    /// `order_by_clause` is shared by the library and the playlist listing, so a
    /// clause naming a column or an alias that does not resolve in one of them
    /// would only surface at runtime. This runs each one against a populated
    /// database and fails on any SQL error.
    #[tokio::test]
    async fn every_sorting_mode_runs_on_both_listing_queries() {
        let (_directory, database, playlist_id) = database_with_mixed_read_state().await;

        for mode in SORTING_MODES {
            let sql = Database::manga_listing_sql(ListingBase::Library, &mode);
            let rows = sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(
                sql.as_str(),
            ))
            .fetch_all(&*database.pool.read().await)
            .await
            .unwrap_or_else(|error| panic!("library listing failed for {mode:?}: {error:#}"));
            assert_eq!(rows.len(), 3, "library listing for {mode:?}");

            let sql = Database::manga_listing_sql(ListingBase::Playlist, &mode);
            let rows = sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(
                sql.as_str(),
            ))
            .bind(playlist_id)
            .fetch_all(&*database.pool.read().await)
            .await
            .unwrap_or_else(|error| panic!("playlist listing failed for {mode:?}: {error:#}"));
            assert_eq!(rows.len(), 3, "playlist listing for {mode:?}");
        }
    }

    /// The library and playlist listings only differ by their base table and
    /// filter, so both must expose the same rows in the same order.
    #[tokio::test]
    async fn library_and_playlist_listings_agree() {
        let (_directory, database, playlist_id) = database_with_mixed_read_state().await;

        for mode in SORTING_MODES {
            let library = {
                let sql = Database::manga_listing_sql(ListingBase::Library, &mode);
                sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(sql.as_str()))
                    .fetch_all(&*database.pool.read().await)
                    .await
                    .unwrap()
            };
            let playlist = {
                let sql = Database::manga_listing_sql(ListingBase::Playlist, &mode);
                sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(sql.as_str()))
                    .bind(playlist_id)
                    .fetch_all(&*database.pool.read().await)
                    .await
                    .unwrap()
            };

            let library_ids = library
                .iter()
                .map(|row| row.manga_id.clone())
                .collect::<Vec<_>>();
            let playlist_ids = playlist
                .iter()
                .map(|row| row.manga_id.clone())
                .collect::<Vec<_>>();
            assert_eq!(library_ids, playlist_ids, "order differs for {mode:?}");
        }
    }

    /// The unread count and the `last_read` fallback must not drift from what
    /// the front end displays.
    #[tokio::test]
    async fn unread_count_and_last_read_are_reported_per_manga() {
        let (_directory, database, _playlist_id) = database_with_mixed_read_state().await;
        let sql = Database::manga_listing_sql(ListingBase::Library, &LibrarySortingMode::Ascending);
        let rows =
            sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(sql.as_str()))
                .fetch_all(&*database.pool.read().await)
                .await
                .unwrap();

        let by_id = rows
            .iter()
            .map(|row| (row.manga_id.as_str(), row.unread_chapters_count))
            .collect::<HashMap<_, _>>();

        // Chapters above the last read one count as unread, and the read
        // chapters themselves do not.
        assert_eq!(by_id["read"], Some(0), "fully read");
        assert_eq!(by_id["partial"], Some(2), "one of three read");
        // Never read: no chapter state at all, so every chapter is unread.
        assert_eq!(by_id["never"], Some(3), "never read");
    }

    /// A manga that was never read reports no `last_read`, so the Lua front
    /// end hides the line instead of rendering the Unix epoch as an age.
    ///
    /// The front end guards on `if manga.last_read then`, and in Lua only
    /// `nil` is falsy: a `0` would render. Ordering still uses the raw
    /// nullable `mcs.last_read_time`, so `LastReadAsc` keeps never-read
    /// entries first.
    #[tokio::test]
    async fn never_read_manga_reports_no_last_read() {
        let (_directory, database, _playlist_id) = database_with_mixed_read_state().await;
        let sql = Database::manga_listing_sql(ListingBase::Library, &LibrarySortingMode::Ascending);
        let rows =
            sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(sql.as_str()))
                .fetch_all(&*database.pool.read().await)
                .await
                .unwrap();

        for row in &rows {
            if row.manga_id == "never" {
                assert_eq!(
                    row.last_read, None,
                    "never-read manga must report no timestamp, not 0"
                );
            } else {
                assert!(
                    row.last_read.is_some(),
                    "{} must report a last_read, not NULL",
                    row.manga_id
                );
            }
        }

        // The read mangas carry a real timestamp rather than the fallback.
        for manga_id in ["read", "partial"] {
            let row = rows
                .iter()
                .find(|row| row.manga_id == manga_id)
                .expect("read manga missing");
            assert!(
                row.last_read.is_some_and(|last_read| last_read > 0),
                "{manga_id} should carry its own timestamp, got {:?}",
                row.last_read
            );
        }
    }

    /// The status-filtered listing reuses the shared query body, so it must
    /// stay valid for every sorting mode and actually honour its filter.
    ///
    /// Every library manga carries a status: adding to the library defaults
    /// it to Unread (id 1), an explicit `set_manga_status` moves it, and
    /// removing the manga from the library clears it, so re-adding starts
    /// fresh at Unread again.
    #[tokio::test]
    async fn status_listing_runs_for_every_sorting_mode() {
        let (_directory, database, _playlist_id) = database_with_mixed_read_state().await;

        // Adding to the library defaults the status to Unread (id 1), and
        // the fixture's read activity already advanced it from there: every
        // chapter read with no `manga_details` row means On Hold (id 3), one
        // of three read means Reading (id 2), nothing read stays Unread.
        for (manga_id, status_id) in [("read", 3), ("partial", 2), ("never", 1)] {
            assert_eq!(
                status_of(&database, manga_id).await,
                Some(status_id),
                "{manga_id} should have advanced to {status_id}"
            );
        }

        // The migration seeds the five predefined statuses; use two so the
        // leading `status_id` grouping is observable.
        for (manga_id, status_id) in [("read", 3_i64), ("partial", 2_i64)] {
            database
                .set_manga_status("source", manga_id, status_id)
                .await
                .unwrap();
        }

        // Re-adding a manga that is already in the library must not reset
        // its explicitly assigned status.
        database
            .add_manga_to_library(MangaId::from_strings(
                "source".to_string(),
                "read".to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(status_of(&database, "read").await, Some(3));

        // Removing a manga from the library clears its status, so re-adding
        // it later starts fresh at Unread.
        database
            .remove_manga_from_library(MangaId::from_strings(
                "source".to_string(),
                "never".to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(status_of(&database, "never").await, None);
        database
            .add_manga_to_library(MangaId::from_strings(
                "source".to_string(),
                "never".to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(status_of(&database, "never").await, Some(1));

        // Setting a status from search results on a manga that was never
        // added leaves a status row for a manga that is not in the library.
        // It must not surface in the library listing.
        let outsider = MangaId::from_strings("source".to_string(), "outsider".to_string());
        database
            .upsert_cached_manga_information(&[manga_information(outsider, "outsider")])
            .await
            .unwrap();
        database
            .set_manga_status("source", "outsider", 2)
            .await
            .unwrap();

        for mode in SORTING_MODES {
            let sql = Database::status_listing_sql(&[2, 3], &mode);
            let rows = sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(
                sql.as_str(),
            ))
            .bind(2_i64)
            .bind(3_i64)
            .fetch_all(&*database.pool.read().await)
            .await
            .unwrap_or_else(|error| panic!("status listing failed for {mode:?}: {error:#}"));

            // `never` is Unread and `outsider` is not in the library, so
            // neither matches the filter; the two reassigned library mangas
            // come back grouped by status id. An explicit reading-status
            // order stands on its own instead, so `ReadingStatusDesc`
            // genuinely reverses the pair.
            let ids = rows
                .iter()
                .map(|row| row.manga_id.as_str())
                .collect::<Vec<_>>();
            // This listing prepends `ml.status_id ASC` for every non-status mode, and
            // `ml.status_id` is `mrs.status_id` row-wise, so `ReadingStatusAsc` cannot be
            // told apart from that default grouping here. Only the descending arm can.
            let expected = if mode == LibrarySortingMode::ReadingStatusDesc {
                vec!["read", "partial"]
            } else {
                vec!["partial", "read"]
            };
            assert_eq!(ids, expected, "status listing for {mode:?}");
        }
    }

    /// The plain library listing ordered by reading status returns rows in
    /// ascending `status_id` order for `ReadingStatusAsc` and the exact
    /// reverse for `ReadingStatusDesc`, with `mi.title` breaking ties
    /// inside equal statuses.
    ///
    /// The statuses are set up so that title order contradicts status order, which is
    /// what lets these assertions prove the status key is the one driving the result: a
    /// title-ordered implementation would return each `TitleAsc`/`TitleDesc` vector
    /// below and fail the reading-status ones.
    #[tokio::test]
    async fn library_listing_orders_by_reading_status() {
        let (_directory, database, _playlist_id) = database_with_mixed_read_state().await;

        // The fixture's read activity already advanced the statuses: `read`
        // is On Hold (3), `partial` is Reading (2), `never` stays Unread
        // (1). Force a tie on Reading so the title tiebreaker is
        // observable: "partial" sorts before "read" alphabetically.
        database
            .set_manga_status("source", "read", 2)
            .await
            .unwrap();
        assert_eq!(status_of(&database, "read").await, Some(2));

        // Fixture titles equal the manga ids, so alphabetically the three are
        // `never` < `partial` < `read`. Dropping `never` to the terminal status inverts
        // it against that order, so the status key and the title key now disagree.
        database
            .set_manga_status("source", "never", 5)
            .await
            .unwrap();
        assert_eq!(status_of(&database, "never").await, Some(5));

        for (mode, expected) in [
            (
                LibrarySortingMode::TitleAsc,
                vec!["never", "partial", "read"],
            ),
            (
                LibrarySortingMode::TitleDesc,
                vec!["read", "partial", "never"],
            ),
            (
                LibrarySortingMode::ReadingStatusAsc,
                vec!["partial", "read", "never"],
            ),
            (
                LibrarySortingMode::ReadingStatusDesc,
                vec!["never", "read", "partial"],
            ),
        ] {
            let sql = Database::manga_listing_sql(ListingBase::Library, &mode);
            let rows = sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(
                sql.as_str(),
            ))
            .fetch_all(&*database.pool.read().await)
            .await
            .unwrap();
            let ids = rows
                .iter()
                .map(|row| row.manga_id.as_str())
                .collect::<Vec<_>>();
            assert_eq!(ids, expected, "library listing for {mode:?}");
        }
    }

    /// A library manga with no `manga_reading_status` row (a LEFT JOIN miss)
    /// still appears in the reading-status ordering, sorted as NULL status:
    /// first ascending, last descending.
    #[tokio::test]
    async fn library_listing_sorts_manga_without_status_row_as_null() {
        let (_directory, database, _playlist_id) = database_with_mixed_read_state().await;

        // `add_manga_to_library` always seeds a status row, so remove
        // `never`'s row directly. The unchecked `query` form adds no offline
        // `.sqlx` cache entry.
        sqlx::query(
            "DELETE FROM manga_reading_status WHERE source_id = 'source' AND manga_id = 'never'",
        )
        .execute(&*database.pool.read().await)
        .await
        .unwrap();
        assert_eq!(status_of(&database, "never").await, None);

        // Remaining statuses: `read` is On Hold (3), `partial` is Reading
        // (2), `never` has no status row at all.
        for (mode, expected) in [
            (
                LibrarySortingMode::ReadingStatusAsc,
                vec!["never", "partial", "read"],
            ),
            (
                LibrarySortingMode::ReadingStatusDesc,
                vec!["read", "partial", "never"],
            ),
        ] {
            let sql = Database::manga_listing_sql(ListingBase::Library, &mode);
            let rows = sqlx::query_as::<_, MangaLibraryRowWithReadCount>(sqlx::AssertSqlSafe(
                sql.as_str(),
            ))
            .fetch_all(&*database.pool.read().await)
            .await
            .unwrap();
            let ids = rows
                .iter()
                .map(|row| row.manga_id.as_str())
                .collect::<Vec<_>>();
            assert_eq!(ids, expected, "library listing for {mode:?}");
        }
    }

    async fn status_of(database: &Database, manga_id: &str) -> Option<i64> {
        sqlx::query_scalar::<_, i64>(
            "SELECT status_id FROM manga_reading_status WHERE source_id = 'source' AND manga_id = ?",
        )
        .bind(manga_id)
        .fetch_optional(&*database.pool.read().await)
        .await
        .unwrap()
    }

    async fn add_fixture_manga(
        database: &Database,
        id: &MangaId,
        name: &str,
        publishing_status: Option<i64>,
    ) {
        database.add_manga_to_library(id.clone()).await.unwrap();
        if let Some(status) = publishing_status {
            sqlx::query!(
                r#"
                INSERT INTO manga_details (source_id, id, status, nsfw, viewer)
                VALUES (?1, ?2, ?3, 0, 0)
                "#,
                "source",
                name,
                status
            )
            .execute(&*database.pool.read().await)
            .await
            .unwrap();
        }
    }

    /// A `None` number still creates the chapter, just unnumbered.
    async fn manga_with_progress_fixture(
        database: &Database,
        name: &str,
        chapter_numbers: &[Option<f32>],
        publishing_status: Option<i64>,
    ) -> MangaId {
        let id = MangaId::from_strings("source".to_string(), name.to_string());
        let chapters = chapter_numbers
            .iter()
            .enumerate()
            .map(|(index, number)| {
                let mut chapter = chapter_information(&id, &format!("chapter{index}"), "en");
                chapter.chapter_number = *number;
                chapter
            })
            .collect::<Vec<_>>();
        database
            .upsert_cached_chapter_informations(&id, &chapters)
            .await
            .unwrap();
        database
            .upsert_cached_manga_information(&[manga_information(id.clone(), name)])
            .await
            .unwrap();
        add_fixture_manga(database, &id, name, publishing_status).await;
        id
    }

    /// Several rows may share one chapter number, the way aggregated
    /// scanlators do.
    async fn manga_with_scanlator_fixture(
        database: &Database,
        name: &str,
        chapters: &[(&str, f32, &str)],
        publishing_status: Option<i64>,
        preferred_scanlator: Option<&str>,
    ) -> MangaId {
        let id = MangaId::from_strings("source".to_string(), name.to_string());
        let informations = chapters
            .iter()
            .map(|(chapter_id, number, scanlator)| {
                let mut chapter = chapter_information(&id, chapter_id, "en");
                chapter.chapter_number = Some(*number);
                chapter.scanlator = Some((*scanlator).to_string());
                chapter
            })
            .collect::<Vec<_>>();
        database
            .upsert_cached_chapter_informations(&id, &informations)
            .await
            .unwrap();
        database
            .upsert_cached_manga_information(&[manga_information(id.clone(), name)])
            .await
            .unwrap();
        add_fixture_manga(database, &id, name, publishing_status).await;
        if let Some(scanlator) = preferred_scanlator {
            database
                .upsert_manga_state(
                    &id,
                    MangaState {
                        preferred_scanlator: Some(scanlator.to_string()),
                    },
                )
                .await
                .unwrap();
        }
        id
    }

    /// A manga with no read activity stays Unread: automation only moves a
    /// status on a read/unread event, never on its own.
    #[tokio::test]
    async fn unread_manga_stays_unread_without_read_activity() {
        let (_directory, database) = test_database().await;
        manga_with_progress_fixture(&database, "manga", &[Some(1.0), Some(2.0)], None).await;

        assert_eq!(status_of(&database, "manga").await, Some(1));
    }

    /// Full progression on genuinely read chapters: opening the first
    /// chapter leaves the manga Unread (merely opening records `last_read`
    /// without `read`, so a previewed series is not claimed as read),
    /// marking it moves Unread to Reading, and marking the last one parks
    /// a still-publishing manga On Hold.
    #[tokio::test]
    async fn full_progression_reaches_terminal_status_on_read_chapters() {
        let (_directory, database) = test_database().await;
        let id =
            manga_with_progress_fixture(&database, "manga", &[Some(1.0), Some(2.0)], Some(1)).await;
        assert_eq!(status_of(&database, "manga").await, Some(1));

        database
            .update_last_read_chapter(&ChapterId::new(id.clone(), "chapter0".to_string()))
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(1));

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter0".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(2));

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter1".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(3));
    }

    /// Rows sharing a chapter number across scanlators count once: with no
    /// preferred scanlator, reading one row of a duplicated number is a
    /// partial read, and one read row per distinct number finishes the
    /// manga even when a duplicate row was never opened.
    #[tokio::test]
    async fn duplicated_chapter_numbers_count_once() {
        let (_directory, database) = test_database().await;
        let id = manga_with_scanlator_fixture(
            &database,
            "manga",
            &[
                ("scan-a-1", 1.0, "a"),
                ("scan-b-1", 1.0, "b"),
                ("scan-a-2", 2.0, "a"),
            ],
            None,
            None,
        )
        .await;

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "scan-a-1".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(2));

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "scan-a-2".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(3));
    }

    /// With a preferred scanlator set, only its rows count: reading another
    /// scanlator's row leaves the manga Unread, and the terminal status
    /// needs one read row per distinct number within the preferred rows.
    #[tokio::test]
    async fn preferred_scanlator_rows_decide_progress() {
        let (_directory, database) = test_database().await;
        let id = manga_with_scanlator_fixture(
            &database,
            "manga",
            &[
                ("scan-a-1", 1.0, "a"),
                ("scan-b-1", 1.0, "b"),
                ("scan-b-2", 2.0, "b"),
            ],
            None,
            Some("b"),
        )
        .await;

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "scan-a-1".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(1));

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "scan-b-1".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(2));

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "scan-b-2".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(3));
    }

    /// Automation never touches manga outside the library: reading a
    /// chapter there creates no status row, and adding the manga
    /// afterwards still defaults it to Unread.
    #[tokio::test]
    async fn automation_ignores_manga_outside_library() {
        let (_directory, database) = test_database().await;
        let id = MangaId::from_strings("source".to_string(), "outsider".to_string());
        let chapters = [Some(1.0), Some(2.0)]
            .iter()
            .enumerate()
            .map(|(index, number)| {
                let mut chapter = chapter_information(&id, &format!("chapter{index}"), "en");
                chapter.chapter_number = *number;
                chapter
            })
            .collect::<Vec<_>>();
        database
            .upsert_cached_chapter_informations(&id, &chapters)
            .await
            .unwrap();

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter0".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        database
            .sync_reading_status_with_progress("source", "outsider")
            .await
            .unwrap();
        assert_eq!(status_of(&database, "outsider").await, None);

        database.add_manga_to_library(id.clone()).await.unwrap();
        assert_eq!(status_of(&database, "outsider").await, Some(1));
    }

    /// A manual Completed is not lowered by later automation: with only
    /// one of two chapters read the target stays below, so the stored
    /// status is left alone.
    #[tokio::test]
    async fn manual_completed_status_survives_automation() {
        let (_directory, database) = test_database().await;
        let id =
            manga_with_progress_fixture(&database, "manga", &[Some(1.0), Some(2.0)], Some(2)).await;
        database
            .set_manga_status("source", "manga", 4)
            .await
            .unwrap();

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter0".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(4));
    }

    /// The guarded write is a no-op, not an error, when the stored status
    /// is already ahead: writing a lower id over Dropped succeeds and
    /// leaves Dropped in place, while a forward move still goes through.
    #[tokio::test]
    async fn guarded_upsert_ignores_lower_status_without_error() {
        let (_directory, database) = test_database().await;
        manga_with_progress_fixture(&database, "manga", &[Some(1.0), Some(2.0)], None).await;

        database
            .set_manga_status("source", "manga", 5)
            .await
            .unwrap();
        database
            .upsert_status_forward_only("source", "manga", 2)
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(5));

        database
            .set_manga_status("source", "manga", 2)
            .await
            .unwrap();
        database
            .upsert_status_forward_only("source", "manga", 3)
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(3));
    }

    /// A fully read manga whose publishing status is Completed (2) or
    /// Cancelled (3) is Completed: nothing more will ever appear.
    #[tokio::test]
    async fn fully_read_finished_manga_moves_to_completed() {
        let (_directory, database) = test_database().await;
        let completed = manga_with_progress_fixture(&database, "done", &[Some(1.0)], Some(2)).await;
        let cancelled = manga_with_progress_fixture(&database, "axed", &[Some(1.0)], Some(3)).await;

        for (name, id) in [("done", completed), ("axed", cancelled)] {
            database
                .mark_chapter_as_read(
                    &ChapterId::new(id.clone(), "chapter0".to_string()),
                    Some(true),
                )
                .await
                .unwrap();
            assert_eq!(status_of(&database, name).await, Some(4));
        }
    }

    /// Without a terminal publishing status a fully read manga goes On
    /// Hold: Ongoing (1) may still gain chapters, Unknown (0) and a
    /// missing `manga_details` row read the same way.
    #[tokio::test]
    async fn fully_read_manga_without_terminal_status_moves_to_on_hold() {
        let (_directory, database) = test_database().await;
        let ongoing =
            manga_with_progress_fixture(&database, "ongoing", &[Some(1.0)], Some(1)).await;
        let unknown =
            manga_with_progress_fixture(&database, "unknown", &[Some(1.0)], Some(0)).await;
        let no_details =
            manga_with_progress_fixture(&database, "no-details", &[Some(1.0)], None).await;

        for (name, id) in [
            ("ongoing", ongoing),
            ("unknown", unknown),
            ("no-details", no_details),
        ] {
            database
                .mark_chapter_as_read(
                    &ChapterId::new(id.clone(), "chapter0".to_string()),
                    Some(true),
                )
                .await
                .unwrap();
            assert_eq!(
                status_of(&database, name).await,
                Some(3),
                "{name} should move to On Hold"
            );
        }
    }

    /// Dropped sits at the top of the id order, so no read activity can
    /// ever move it again: dropping is a deliberate manual action.
    #[tokio::test]
    async fn dropped_manga_is_never_changed_by_read_activity() {
        let (_directory, database) = test_database().await;
        let id =
            manga_with_progress_fixture(&database, "manga", &[Some(1.0), Some(2.0)], Some(1)).await;
        database
            .set_manga_status("source", "manga", 5)
            .await
            .unwrap();

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter0".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        database
            .update_last_read_chapter(&ChapterId::new(id.clone(), "chapter1".to_string()))
            .await
            .unwrap();
        let chapters = ["chapter0", "chapter1"]
            .map(|chapter| ChapterId::new(id.clone(), chapter.to_string()))
            .to_vec();
        database
            .set_chapters_read_state(&id, &chapters, true)
            .await
            .unwrap();

        assert_eq!(status_of(&database, "manga").await, Some(5));
    }

    /// A new chapter on a Completed manga must not demote it: reading that
    /// chapter recomputes the same Completed target, and the monotonic
    /// guard keeps the stored row untouched.
    #[tokio::test]
    async fn completed_manga_is_not_demoted_by_new_chapters() {
        let (_directory, database) = test_database().await;
        let id =
            manga_with_progress_fixture(&database, "manga", &[Some(1.0), Some(2.0)], Some(2)).await;

        for chapter in ["chapter0", "chapter1"] {
            database
                .mark_chapter_as_read(&ChapterId::new(id.clone(), chapter.to_string()), Some(true))
                .await
                .unwrap();
        }
        assert_eq!(status_of(&database, "manga").await, Some(4));

        let chapters = [Some(1.0), Some(2.0), Some(3.0)]
            .iter()
            .enumerate()
            .map(|(index, number)| {
                let mut chapter = chapter_information(&id, &format!("chapter{index}"), "en");
                chapter.chapter_number = *number;
                chapter
            })
            .collect::<Vec<_>>();
        database
            .upsert_cached_chapter_informations(&id, &chapters)
            .await
            .unwrap();
        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter2".to_string()),
                Some(true),
            )
            .await
            .unwrap();

        assert_eq!(status_of(&database, "manga").await, Some(4));
    }

    /// Moving a manga manually back to Unread and reading again advances it
    /// to Reading: the automation has no memory of the manual move, which
    /// is the accepted behaviour.
    #[tokio::test]
    async fn manually_reset_manga_advances_again_on_next_read() {
        let (_directory, database) = test_database().await;
        let id = manga_with_progress_fixture(
            &database,
            "manga",
            &[Some(1.0), Some(2.0), Some(3.0)],
            None,
        )
        .await;

        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter0".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(2));

        database
            .set_manga_status("source", "manga", 1)
            .await
            .unwrap();
        database
            .mark_chapter_as_read(
                &ChapterId::new(id.clone(), "chapter1".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "manga").await, Some(2));
    }

    /// A bulk mark-read on a series that was never opened jumps straight to
    /// the terminal status: Unread to On Hold (or Completed) is a forward
    /// move, so the monotonic guard lets it through.
    #[tokio::test]
    async fn bulk_mark_read_reaches_terminal_status_directly() {
        let (_directory, database) = test_database().await;
        let ongoing =
            manga_with_progress_fixture(&database, "ongoing", &[Some(1.0), Some(2.0)], Some(1))
                .await;
        let finished =
            manga_with_progress_fixture(&database, "finished", &[Some(1.0), Some(2.0)], Some(2))
                .await;

        for (name, id, expected) in [("ongoing", ongoing, 3), ("finished", finished, 4)] {
            assert_eq!(status_of(&database, name).await, Some(1));
            let chapters = ["chapter0", "chapter1"]
                .map(|chapter| ChapterId::new(id.clone(), chapter.to_string()))
                .to_vec();
            database
                .set_chapters_read_state(&id, &chapters, true)
                .await
                .unwrap();
            assert_eq!(status_of(&database, name).await, Some(expected));
        }
    }

    /// Chapters without a number never count as known, so reading them can
    /// only reach Reading, and a manga with no chapters at all cannot leave
    /// Unread through automation.
    #[tokio::test]
    async fn manga_without_numbered_chapters_is_never_finished() {
        let (_directory, database) = test_database().await;
        let unnumbered =
            manga_with_progress_fixture(&database, "unnumbered", &[None, None], Some(2)).await;
        let empty = manga_with_progress_fixture(&database, "empty", &[], Some(2)).await;

        let chapters = ["chapter0", "chapter1"]
            .map(|chapter| ChapterId::new(unnumbered.clone(), chapter.to_string()))
            .to_vec();
        database
            .set_chapters_read_state(&unnumbered, &chapters, true)
            .await
            .unwrap();
        assert_eq!(status_of(&database, "unnumbered").await, Some(2));

        database
            .mark_chapter_as_read(
                &ChapterId::new(empty.clone(), "chapter0".to_string()),
                Some(true),
            )
            .await
            .unwrap();
        assert_eq!(status_of(&database, "empty").await, Some(1));
    }

    /// The seed order IS the progression order: `get_reading_statuses`
    /// must return Unread, Reading, On Hold, Completed, Dropped for ids
    /// 1, 2, 3, 4, 5. Automation compares `status_id` numerically, so
    /// this order must never be renumbered.
    #[tokio::test]
    async fn reading_status_seed_order_matches_progression_order() {
        let (_directory, database) = test_database().await;

        let order = database
            .get_reading_statuses()
            .await
            .unwrap()
            .into_iter()
            .map(|status| (status.id, status.name))
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                (1, "Unread".to_string()),
                (2, "Reading".to_string()),
                (3, "On Hold".to_string()),
                (4, "Completed".to_string()),
                (5, "Dropped".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn notifications_filter_order_and_resolve_posters() {
        let (directory, database) = test_database().await;
        let downloads = directory.path().join("downloads");
        let storage = crate::chapter_storage::ChapterStorage::new(
            downloads,
            size::Size::from_bytes(1),
            false,
        )
        .unwrap();
        let pool = database.pool.read().await;
        sqlx::query("INSERT INTO manga_details (source_id, id, cover_url, status, nsfw, viewer) VALUES ('source','a','https://x/a.jpg',1,0,0),('source','b','https://x/b.jpg',1,0,0)")
            .execute(&*pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO notifications (source_id, manga_id, chapter_id, created_at, is_read) VALUES ('source','a','ch1',100,1),('source','a','ch1',200,0),('source','b','ch1',300,0)")
            .execute(&*pool)
            .await
            .unwrap();
        drop(pool);
        let poster = storage.path_for_poster(&MangaId::from_strings("source".into(), "a".into()));
        std::fs::create_dir_all(poster.parent().unwrap()).unwrap();
        std::fs::write(&poster, b"x").unwrap();

        let notifications = crate::usecases::get_notifications(&database, &storage)
            .await
            .unwrap();
        let order: Vec<_> = notifications
            .iter()
            .map(|n| n.chapter_id.manga_id().value().as_str())
            .collect();
        assert_eq!(order, ["b", "a"]);
        assert_eq!(
            notifications[0]
                .manga_cover
                .as_ref()
                .map(|url| url.as_str()),
            Some("https://x/b.jpg")
        );
        assert_eq!(
            notifications[1].manga_cover,
            crate::util::path_to_file_url(&poster)
        );
    }

    #[tokio::test]
    async fn upsert_cached_chapter_informations_chunks_at_sqlite_bind_limit() {
        let (_directory, database) = test_database().await;
        let manga_id = MangaId::from_strings("source".to_string(), "manga".to_string());
        let chapters = (0..(BIND_LIMIT / 12 + 1))
            .map(|index| chapter_information(&manga_id, &index.to_string(), "en"))
            .collect::<Vec<_>>();

        database
            .upsert_cached_chapter_informations(&manga_id, &chapters)
            .await
            .unwrap();

        let count = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM chapter_informations WHERE source_id = ? AND manga_id = ?",
        )
        .bind(manga_id.source_id().value())
        .bind(manga_id.value())
        .fetch_one(&*database.pool.read().await)
        .await
        .unwrap();
        assert_eq!(count, chapters.len() as i64);
    }

    #[tokio::test]
    async fn upsert_cached_chapter_informations_refreshes_language() {
        let (_directory, database) = test_database().await;
        let manga_id = MangaId::from_strings("source".to_string(), "manga".to_string());

        database
            .upsert_cached_chapter_informations(
                &manga_id,
                &[chapter_information(&manga_id, "chapter", "en")],
            )
            .await
            .unwrap();
        database
            .upsert_cached_chapter_informations(
                &manga_id,
                &[chapter_information(&manga_id, "chapter", "fr")],
            )
            .await
            .unwrap();

        let lang = sqlx::query_scalar::<_, Option<String>>(
            "SELECT lang FROM chapter_informations WHERE source_id = ? AND manga_id = ? AND chapter_id = ?",
        )
        .bind(manga_id.source_id().value())
        .bind(manga_id.value())
        .bind("chapter")
        .fetch_one(&*database.pool.read().await)
        .await
        .unwrap();
        assert_eq!(lang.as_deref(), Some("fr"));

        let mut chapter_without_language = chapter_information(&manga_id, "chapter", "fr");
        chapter_without_language.lang = None;
        database
            .upsert_cached_chapter_informations(&manga_id, &[chapter_without_language])
            .await
            .unwrap();

        let lang = sqlx::query_scalar::<_, Option<String>>(
            "SELECT lang FROM chapter_informations WHERE source_id = ? AND manga_id = ? AND chapter_id = ?",
        )
        .bind(manga_id.source_id().value())
        .bind(manga_id.value())
        .bind("chapter")
        .fetch_one(&*database.pool.read().await)
        .await
        .unwrap();
        assert_eq!(lang, None);
    }
}

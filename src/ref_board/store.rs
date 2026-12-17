//! Synchronous SQLite implementation, owned exclusively by the store worker.
//! Released schemas migrate in order: 1 -> 2 (memo) -> 3 (marks).
use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use super::{image_codec::MAX_LONG_EDGE, model::*};

pub(crate) const DB_NAME: &str = "ref_board.db";
const VACUUM_PAGES: u32 = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StoreError {
    UnsupportedVersion(i64),
    Database(String),
    InvalidData(String),
    Image(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported ref_board schema {version}")
            }
            Self::Database(message) | Self::InvalidData(message) | Self::Image(message) => {
                f.write_str(message)
            }
        }
    }
}
impl std::error::Error for StoreError {}
impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}
impl From<image::ImageError> for StoreError {
    fn from(error: image::ImageError) -> Self {
        Self::Image(error.to_string())
    }
}
pub(crate) type StoreResult<T> = Result<T, StoreError>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AddItemResult {
    Added(ItemRow),
    WorkspaceMissing,
    OverBudget,
}

pub(crate) struct Store {
    conn: Connection,
}

const SCHEMA: &str = "
CREATE TABLE workspaces (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL, sort_order INTEGER NOT NULL, topmost INTEGER NOT NULL CHECK(topmost IN (0,1)),
    created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL
);
CREATE TABLE images (
    hash TEXT PRIMARY KEY NOT NULL CHECK(length(hash)=64 AND hash NOT GLOB '*[^0-9a-f]*'),
    width INTEGER NOT NULL CHECK(width BETWEEN 1 AND 8192),
    height INTEGER NOT NULL CHECK(height BETWEEN 1 AND 8192),
    has_alpha INTEGER NOT NULL CHECK(has_alpha IN (0,1)), webp BLOB NOT NULL,
    source_label TEXT NOT NULL, created_ms INTEGER NOT NULL
);
CREATE TABLE items (
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    image_hash TEXT NOT NULL REFERENCES images(hash),
    x INTEGER NOT NULL, y INTEGER NOT NULL, scale REAL NOT NULL CHECK(scale>0),
    monitor_device TEXT NOT NULL, monitor_work_rect TEXT NOT NULL, dpi INTEGER NOT NULL CHECK(dpi>0),
    rotation INTEGER NOT NULL CHECK(rotation IN (0,90,180,270)),
    flip_h INTEGER NOT NULL CHECK(flip_h IN (0,1)), flip_v INTEGER NOT NULL CHECK(flip_v IN (0,1)),
    crop_l REAL NOT NULL, crop_t REAL NOT NULL, crop_r REAL NOT NULL, crop_b REAL NOT NULL,
    opacity REAL NOT NULL CHECK(opacity BETWEEN 0.1 AND 1.0), z INTEGER NOT NULL,
    created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL,
    CHECK(0<=crop_l AND crop_l<crop_r AND crop_r<=1 AND 0<=crop_t AND crop_t<crop_b AND crop_b<=1)
);
CREATE INDEX items_workspace ON items(workspace_id);
CREATE INDEX items_image ON items(image_hash);
CREATE TABLE state (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
INSERT INTO state VALUES ('display_state', 'empty'), ('operation_mode', 'movable');
ALTER TABLE items ADD COLUMN memo TEXT NOT NULL DEFAULT '';
ALTER TABLE items ADD COLUMN marks TEXT NOT NULL DEFAULT '';
PRAGMA user_version=3;
";

const ITEM_COLUMNS: &str = "id, workspace_id, image_hash, x, y, scale, monitor_device,
    monitor_work_rect, dpi, rotation, flip_h, flip_v, crop_l, crop_t, crop_r, crop_b, opacity, z, memo, marks";

const JOINED_ITEM_COLUMNS: &str = "i.id,i.workspace_id,i.image_hash,i.x,i.y,i.scale,i.monitor_device,
    i.monitor_work_rect,i.dpi,i.rotation,i.flip_h,i.flip_v,i.crop_l,i.crop_t,i.crop_r,i.crop_b,i.opacity,i.z,
    im.width,im.height,i.memo,i.marks";

impl Store {
    /// Worker thread only: production cold open must never run in an App/UI pass.
    pub fn open() -> StoreResult<Self> {
        Self::open_at(&crate::data_dir::get().join(DB_NAME))
    }

    pub fn open_at(path: &Path) -> StoreResult<Self> {
        // Closing a last read/write WAL connection can checkpoint. Inspect an
        // existing file read-only first so unsupported versions never get that
        // connection (nor journal/auto_vacuum/schema updates).
        if path
            .try_exists()
            .map_err(|e| StoreError::Database(e.to_string()))?
        {
            let probe =
                Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            probe.busy_timeout(Duration::from_secs(2))?;
            let version: i64 = probe.pragma_query_value(None, "user_version", |r| r.get(0))?;
            if !matches!(version, 0..=3) {
                return Err(StoreError::UnsupportedVersion(version));
            }
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| StoreError::Database(e.to_string()))?;
        }
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        // Gate before WAL/auto_vacuum or any schema write: unknown files stay intact.
        let mut version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if !matches!(version, 0..=3) {
            return Err(StoreError::UnsupportedVersion(version));
        }
        if version == 0 {
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        if version == 0 {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA)?;
            tx.commit()?;
            version = 3;
        }
        if version == 1 {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch("ALTER TABLE items ADD COLUMN memo TEXT NOT NULL DEFAULT ''; PRAGMA user_version=2;")?;
            tx.commit()?;
            version = 2;
        }
        if version == 2 {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch("ALTER TABLE items ADD COLUMN marks TEXT NOT NULL DEFAULT ''; PRAGMA user_version=3;")?;
            tx.commit()?;
        }
        // A version number alone is not proof of a usable schema. Never repair it.
        conn.prepare(
            "SELECT id,name,sort_order,topmost,created_ms,updated_ms FROM workspaces LIMIT 0",
        )?;
        conn.prepare(
            "SELECT hash,width,height,has_alpha,webp,source_label,created_ms FROM images LIMIT 0",
        )?;
        conn.prepare(&format!(
            "SELECT {ITEM_COLUMNS},created_ms,updated_ms FROM items LIMIT 0"
        ))?;
        conn.prepare("SELECT key,value FROM state LIMIT 0")?;
        Ok(Self { conn })
    }

    fn write<T>(
        &mut self,
        operation: impl FnOnce(&Transaction<'_>) -> StoreResult<T>,
    ) -> StoreResult<T> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let value = operation(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// Resolve the saved selection preference against this snapshot's boards.
    /// Reading a corrected selection never rewrites the stored preference.
    pub fn load_summary(&self) -> StoreResult<Summary> {
        let tx = self.conn.unchecked_transaction()?;
        let workspaces = {
            let mut stmt = tx.prepare(
                "SELECT id,name,sort_order,topmost FROM workspaces ORDER BY sort_order,id",
            )?;
            stmt.query_map([], |r| {
                Ok(Workspace {
                    id: WorkspaceId(r.get(0)?),
                    name: r.get(1)?,
                    sort_order: r.get(2)?,
                    topmost: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let raw = read_state(&tx, "display_state")?;
        let resolved = resolve_display_state(&tx, parse_display_state(raw.as_deref()))?;
        let canonical = display_state_value(resolved);
        let display_state = if raw.as_deref() == Some(canonical.as_str()) {
            DisplayRestore::Stored(resolved)
        } else {
            DisplayRestore::Corrected(resolved)
        };
        let operation_mode = read_mode(&tx)?;
        tx.commit()?;
        Ok(Summary {
            workspaces,
            display_state,
            operation_mode,
        })
    }

    /// Metadata only. Never fetch image BLOBs while enumerating a board.
    pub fn load_items(&self, ws: WorkspaceId) -> StoreResult<Vec<ItemRow>> {
        let tx = self.conn.unchecked_transaction()?;
        let items = {
            let mut stmt = tx.prepare(&format!(
                "SELECT {JOINED_ITEM_COLUMNS} FROM items i JOIN images im ON im.hash=i.image_hash
                 WHERE i.workspace_id=?1 ORDER BY i.z,i.id"
            ))?;
            stmt.query_map([ws.0], read_item)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.commit()?;
        Ok(items)
    }

    pub fn load_image(&self, hash: ImageHash) -> StoreResult<Option<StoredImage>> {
        let tx = self.conn.unchecked_transaction()?;
        let image = tx
            .query_row(
                "SELECT width,height,has_alpha,source_label,webp FROM images WHERE hash=?1",
                [hash.to_string()],
                |r| {
                    Ok(StoredImage {
                        meta: ImageMeta {
                            hash,
                            width: r.get(0)?,
                            height: r.get(1)?,
                            has_alpha: r.get(2)?,
                            source_label: r.get(3)?,
                        },
                        webp: r.get(4)?,
                    })
                },
            )
            .optional()?;
        tx.commit()?;
        Ok(image)
    }

    /// Rows only. The reducer owns selection, including the first board (§5.4).
    pub fn create_workspace(&mut self, name: &str) -> StoreResult<Workspace> {
        self.write(|tx| {
            let sort_order: i64 = tx.query_row("SELECT COALESCE(MAX(sort_order),-1)+1 FROM workspaces", [], |r| r.get(0))?;
            let now = now_ms();
            tx.execute("INSERT INTO workspaces(name,sort_order,topmost,created_ms,updated_ms) VALUES(?1,?2,1,?3,?3)",
                params![name, sort_order, now])?;
            let id = WorkspaceId(tx.last_insert_rowid());
            Ok(Workspace { id, name: name.to_owned(), sort_order, topmost: true })
        })
    }

    pub fn rename_workspace(&mut self, ws: WorkspaceId, name: &str) -> StoreResult<bool> {
        self.write(|tx| {
            Ok(tx.execute(
                "UPDATE workspaces SET name=?1,updated_ms=?2 WHERE id=?3",
                params![name, now_ms(), ws.0],
            )? != 0)
        })
    }

    pub fn set_topmost(&mut self, ws: WorkspaceId, topmost: bool) -> StoreResult<bool> {
        self.write(|tx| {
            Ok(tx.execute(
                "UPDATE workspaces SET topmost=?1,updated_ms=?2 WHERE id=?3",
                params![topmost, now_ms(), ws.0],
            )? != 0)
        })
    }

    pub fn delete_workspace(&mut self, ws: WorkspaceId) -> StoreResult<bool> {
        let (changed, deleted_images) = self.write(|tx| {
            let changed = tx.execute("DELETE FROM workspaces WHERE id=?1", [ws.0])? != 0;
            if !changed {
                return Ok((false, 0));
            }
            let deleted_images = delete_unreferenced_images(tx)?;
            Ok((changed, deleted_images))
        })?;
        self.vacuum_after_delete(deleted_images)?;
        Ok(changed)
    }

    pub fn add_item(
        &mut self,
        ws: WorkspaceId,
        image: &StoredImage,
        item: &NewItem,
        budget_bytes: u64,
    ) -> StoreResult<AddItemResult> {
        self.add_with_encoder(ws, &image.meta, item, budget_bytes, || {
            Ok(image.webp.clone())
        })
    }

    /// Hash and budget admission precede encoding, in the same actor transaction.
    pub fn add_rgba_item(
        &mut self,
        ws: WorkspaceId,
        image: impl std::borrow::Borrow<image::RgbaImage>,
        source_label: String,
        item: &NewItem,
        budget_bytes: u64,
    ) -> StoreResult<AddItemResult> {
        self.add_rgba_with_encoder(ws, image, source_label, item, budget_bytes, |image| {
            Ok(super::image_codec::encode_lossless_webp(image)?)
        })
    }

    fn add_rgba_with_encoder(
        &mut self,
        ws: WorkspaceId,
        image: impl std::borrow::Borrow<image::RgbaImage>,
        source_label: String,
        item: &NewItem,
        budget_bytes: u64,
        encode: impl FnOnce(&image::RgbaImage) -> StoreResult<Vec<u8>>,
    ) -> StoreResult<AddItemResult> {
        let original = image.borrow();
        let resized;
        let image = if original.width().max(original.height()) > MAX_LONG_EDGE {
            let (width, height) = super::image_codec::limited_dimensions(
                original.width(),
                original.height(),
                MAX_LONG_EDGE,
            );
            resized = crate::fast_resize::resize_rgba8_exact(
                original,
                width,
                height,
                crate::fast_resize::Quality::Lanczos3,
            );
            &resized
        } else {
            original
        };
        let meta = ImageMeta {
            hash: super::image_codec::image_hash(image.width(), image.height(), image.as_raw()),
            width: image.width(),
            height: image.height(),
            has_alpha: image.pixels().any(|pixel| pixel.0[3] != 255),
            source_label,
        };
        self.add_with_encoder(ws, &meta, item, budget_bytes, || encode(&image))
    }

    fn add_with_encoder(
        &mut self,
        ws: WorkspaceId,
        meta: &ImageMeta,
        item: &NewItem,
        budget_bytes: u64,
        encode: impl FnOnce() -> StoreResult<Vec<u8>>,
    ) -> StoreResult<AddItemResult> {
        self.write(|tx| {
            // A deleted destination is a normal refusal, before validation/insertion.
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM workspaces WHERE id=?1)",
                [ws.0],
                |r| r.get(0),
            )?;
            if !exists {
                return Ok(AddItemResult::WorkspaceMissing);
            }
            validate_item(item)?;
            if meta.width == 0 || meta.height == 0 || meta.width.max(meta.height) > MAX_LONG_EDGE {
                return Err(StoreError::InvalidData(
                    "invalid saved image dimensions".into(),
                ));
            }
            let hash = meta.hash.to_string();
            // EXISTS counts each image once, independently of duplicate items.
            let used: u64 = tx.query_row(
                "SELECT COALESCE(SUM(width*height*4),0) FROM images AS im
                WHERE EXISTS(SELECT 1 FROM items WHERE workspace_id=?1 AND image_hash=im.hash)",
                [ws.0],
                |r| r.get(0),
            )?;
            let already_used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM items WHERE workspace_id=?1 AND image_hash=?2)",
                params![ws.0, hash],
                |r| r.get(0),
            )?;
            // Stored dimensions own the budget when this hash already exists elsewhere.
            let stored_dimensions = tx
                .query_row(
                    "SELECT width,height FROM images WHERE hash=?1",
                    [&hash],
                    |r| Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?)),
                )
                .optional()?;
            let dimensions = stored_dimensions.unwrap_or((meta.width, meta.height));
            let added = if already_used {
                0
            } else {
                u64::from(dimensions.0) * u64::from(dimensions.1) * 4
            };
            if used
                .checked_add(added)
                .is_none_or(|total| total > budget_bytes)
            {
                return Ok(AddItemResult::OverBudget);
            }
            if stored_dimensions.is_none() {
                let webp = encode()?;
                tx.execute(
                    "INSERT INTO images(hash,width,height,has_alpha,webp,source_label,created_ms)
                VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(hash) DO NOTHING",
                    params![
                        hash,
                        meta.width,
                        meta.height,
                        meta.has_alpha,
                        webp,
                        meta.source_label,
                        now_ms()
                    ],
                )?;
            }
            let id = insert_item(tx, ws, meta.hash, item)?;
            Ok(AddItemResult::Added(load_item(tx, id)?.ok_or_else(
                || StoreError::InvalidData("inserted item is missing".into()),
            )?))
        })
    }

    pub fn duplicate_item(&mut self, item: ItemId) -> StoreResult<Option<ItemRow>> {
        self.write(|tx| {
            let Some(mut original) = load_item(tx, item)? else {
                return Ok(None);
            };
            let offset = (24.0 * f64::from(original.placement.dpi) / 96.0).round() as i32;
            original.placement.x = original.placement.x.saturating_add(offset);
            original.placement.y = original.placement.y.saturating_add(offset);
            // Same board/hash: no additional unique-image memory is consumed.
            let id = insert_item(
                tx,
                original.workspace_id,
                original.image_hash,
                &NewItem {
                    placement: original.placement,
                    view: original.view,
                },
            )?;
            tx.execute(
                "UPDATE items SET memo=?1,marks=?2 WHERE id=?3",
                params![
                    original.memo,
                    super::marks::to_json(&original.marks)
                        .map_err(|e| StoreError::InvalidData(e.into()))?,
                    id.0
                ],
            )?;
            load_item(tx, id)
        })
    }

    /// Resolve front order inside the same transaction as its update. An already
    /// topmost item keeps its z; callers must still submit every raise in FIFO order.
    pub fn raise_item(&mut self, item: ItemId) -> StoreResult<Option<i64>> {
        self.write(|tx| {
            let Some(row) = load_item(tx, item)? else {
                return Ok(None);
            };
            let top: i64 = tx.query_row(
                "SELECT id FROM items WHERE workspace_id=?1 ORDER BY z DESC,id DESC LIMIT 1",
                [row.workspace_id.0],
                |r| r.get(0),
            )?;
            if top == item.0 {
                return Ok(Some(row.z));
            }
            let z = next_z(tx, row.workspace_id)?;
            tx.execute(
                "UPDATE items SET z=?1,updated_ms=?2 WHERE id=?3",
                params![z, now_ms(), item.0],
            )?;
            Ok(Some(z))
        })
    }

    pub fn remove_item(&mut self, item: ItemId) -> StoreResult<bool> {
        let (changed, deleted_images) = self.write(|tx| {
            let changed = tx.execute("DELETE FROM items WHERE id=?1", [item.0])? != 0;
            Ok((
                changed,
                if changed {
                    delete_unreferenced_images(tx)?
                } else {
                    0
                },
            ))
        })?;
        self.vacuum_after_delete(deleted_images)?;
        Ok(changed)
    }

    pub fn update_placement(&mut self, item: ItemId, placement: &Placement) -> StoreResult<bool> {
        if !placement.is_valid() {
            return Err(StoreError::InvalidData("invalid placement".into()));
        }
        self.write(|tx| Ok(tx.execute("UPDATE items SET x=?1,y=?2,scale=?3,monitor_device=?4,monitor_work_rect=?5,dpi=?6,updated_ms=?7 WHERE id=?8",
            params![placement.x,placement.y,placement.scale,placement.monitor_device,rect_text(placement.monitor_work_rect),placement.dpi,now_ms(),item.0])? != 0))
    }

    pub fn update_marks(
        &mut self,
        item: ItemId,
        marks: &[super::marks::Mark],
    ) -> StoreResult<bool> {
        let json = super::marks::to_json(marks).map_err(|e| StoreError::InvalidData(e.into()))?;
        self.write(|tx| {
            Ok(tx.execute(
                "UPDATE items SET marks=?1,updated_ms=?2 WHERE id=?3",
                params![json, now_ms(), item.0],
            )? != 0)
        })
    }

    pub fn update_memo(&mut self, item: ItemId, memo: &str) -> StoreResult<bool> {
        if !super::memo::valid_text(memo) {
            return Err(StoreError::InvalidData("invalid memo text".into()));
        }
        self.write(|tx| {
            Ok(tx.execute(
                "UPDATE items SET memo=?1,updated_ms=?2 WHERE id=?3",
                params![memo, now_ms(), item.0],
            )? != 0)
        })
    }

    pub fn update_view(&mut self, item: ItemId, view: &ItemView) -> StoreResult<bool> {
        if !view.is_valid() {
            return Err(StoreError::InvalidData("invalid item view".into()));
        }
        self.write(|tx| Ok(tx.execute("UPDATE items SET rotation=?1,flip_h=?2,flip_v=?3,crop_l=?4,crop_t=?5,crop_r=?6,crop_b=?7,opacity=?8,updated_ms=?9 WHERE id=?10",
            params![view.rotation as i32,view.flip_h,view.flip_v,view.crop.left,view.crop.top,view.crop.right,view.crop.bottom,view.opacity,now_ms(),item.0])? != 0))
    }

    /// Legacy explicit-z entry point, retained for old callers/tests. Interactive
    /// front-order changes use raise_item so only the store allocates their z.
    #[cfg(test)]
    fn set_z(&mut self, item: ItemId, z: i64) -> StoreResult<bool> {
        self.write(|tx| {
            Ok(tx.execute(
                "UPDATE items SET z=?1,updated_ms=?2 WHERE id=?3",
                params![z, now_ms(), item.0],
            )? != 0)
        })
    }

    /// A crop commit changes the view and saved frame as one logical write.
    pub fn update_crop(
        &mut self,
        item: ItemId,
        view: &ItemView,
        placement: &Placement,
    ) -> StoreResult<bool> {
        if !view.is_valid() || !placement.is_valid() {
            return Err(StoreError::InvalidData("invalid crop geometry".into()));
        }
        self.write(|tx| Ok(tx.execute(
            "UPDATE items SET x=?1,y=?2,scale=?3,monitor_device=?4,monitor_work_rect=?5,dpi=?6,
            rotation=?7,flip_h=?8,flip_v=?9,crop_l=?10,crop_t=?11,crop_r=?12,crop_b=?13,opacity=?14,updated_ms=?15 WHERE id=?16",
            params![placement.x,placement.y,placement.scale,placement.monitor_device,rect_text(placement.monitor_work_rect),placement.dpi,
            view.rotation as i32,view.flip_h,view.flip_v,view.crop.left,view.crop.top,view.crop.right,view.crop.bottom,view.opacity,now_ms(),item.0]
        )? != 0))
    }

    pub fn set_display_state(&mut self, state: DisplayState) -> StoreResult<()> {
        self.write(|tx| {
            if let DisplayState::Hidden(ws) | DisplayState::Shown(ws) = state {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM workspaces WHERE id=?1)",
                    [ws.0],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Err(StoreError::InvalidData(
                        "display workspace is missing".into(),
                    ));
                }
            }
            write_display_state(tx, state)
        })
    }

    pub fn set_operation_mode(&mut self, mode: OperationMode) -> StoreResult<()> {
        self.write(|tx| {
            write_state(
                tx,
                "operation_mode",
                match mode {
                    OperationMode::Movable => "movable",
                    OperationMode::ViewOnly => "view_only",
                },
            )
        })
    }

    fn vacuum_after_delete(&self, deleted_images: usize) -> StoreResult<()> {
        if deleted_images != 0 {
            // Maintenance is bounded and outside the committed logical operation.
            // This pragma yields rows as pages are reclaimed. Drain them so the
            // bounded N-page operation completes instead of stopping at page one.
            self.conn
                .pragma(None, "incremental_vacuum", VACUUM_PAGES, |_| Ok(()))?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn open_query_only_at(path: &Path) -> StoreResult<Self> {
        let store = Self::open_at(path)?;
        store.conn.pragma_update(None, "query_only", true)?;
        Ok(store)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn rect_text(rect: [i32; 4]) -> String {
    format!("[{},{},{},{}]", rect[0], rect[1], rect[2], rect[3])
}

fn invalid_column(
    index: usize,
    kind: rusqlite::types::Type,
    error: impl Into<Box<dyn std::error::Error + Send + Sync>>,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, kind, error.into())
}

fn read_item(r: &Row<'_>) -> rusqlite::Result<ItemRow> {
    use rusqlite::types::Type;
    let hash: String = r.get(2)?;
    let rect: String = r.get(7)?;
    let rotation: i32 = r.get(9)?;
    let item = ItemRow {
        id: ItemId(r.get(0)?),
        workspace_id: WorkspaceId(r.get(1)?),
        image_hash: hash
            .parse()
            .map_err(|e: &str| invalid_column(2, Type::Text, e))?,
        placement: Placement {
            x: r.get(3)?,
            y: r.get(4)?,
            scale: r.get(5)?,
            monitor_device: r.get(6)?,
            monitor_work_rect: serde_json::from_str(&rect)
                .map_err(|e| invalid_column(7, Type::Text, e))?,
            dpi: r.get(8)?,
        },
        view: ItemView {
            rotation: rotation
                .try_into()
                .map_err(|e: &str| invalid_column(9, Type::Integer, e))?,
            flip_h: r.get(10)?,
            flip_v: r.get(11)?,
            crop: NormRect {
                left: r.get(12)?,
                top: r.get(13)?,
                right: r.get(14)?,
                bottom: r.get(15)?,
            },
            opacity: r.get(16)?,
        },
        z: r.get(17)?,
        memo: r.get(20)?,
        marks: super::marks::from_json(&r.get::<_, String>(21)?)
            .map_err(|e| invalid_column(21, rusqlite::types::Type::Text, e))?,
        image_size: super::geometry::ImageSize {
            width: r.get(18)?,
            height: r.get(19)?,
        },
    };
    if !item.placement.is_valid()
        || !item.view.is_valid()
        || !super::memo::valid_text(&item.memo)
        || item.image_size.width == 0
        || item.image_size.height == 0
    {
        return Err(invalid_column(
            0,
            Type::Integer,
            "invalid saved item geometry",
        ));
    }
    Ok(item)
}

fn validate_item(item: &NewItem) -> StoreResult<()> {
    if !item.placement.is_valid() || !item.view.is_valid() {
        return Err(StoreError::InvalidData("invalid item geometry".into()));
    }
    Ok(())
}

fn insert_item(
    tx: &Transaction<'_>,
    ws: WorkspaceId,
    hash: ImageHash,
    item: &NewItem,
) -> StoreResult<ItemId> {
    let p = &item.placement;
    let v = &item.view;
    let z = next_z(tx, ws)?;
    tx.execute(
        "INSERT INTO items(workspace_id,image_hash,x,y,scale,monitor_device,monitor_work_rect,dpi,
        rotation,flip_h,flip_v,crop_l,crop_t,crop_r,crop_b,opacity,z,created_ms,updated_ms)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?18)",
        params![
            ws.0,
            hash.to_string(),
            p.x,
            p.y,
            p.scale,
            p.monitor_device,
            rect_text(p.monitor_work_rect),
            p.dpi,
            v.rotation as i32,
            v.flip_h,
            v.flip_v,
            v.crop.left,
            v.crop.top,
            v.crop.right,
            v.crop.bottom,
            v.opacity,
            z,
            now_ms()
        ],
    )?;
    Ok(ItemId(tx.last_insert_rowid()))
}

fn load_item(conn: &Connection, item: ItemId) -> StoreResult<Option<ItemRow>> {
    Ok(conn.query_row(
        &format!("SELECT {JOINED_ITEM_COLUMNS} FROM items i JOIN images im ON im.hash=i.image_hash WHERE i.id=?1"),
        [item.0], read_item,
    ).optional()?)
}

fn next_z(conn: &Connection, ws: WorkspaceId) -> StoreResult<i64> {
    let maximum: i64 = conn.query_row(
        "SELECT COALESCE(MAX(z),0) FROM items WHERE workspace_id=?1",
        [ws.0],
        |r| r.get(0),
    )?;
    maximum
        .checked_add(1)
        .ok_or_else(|| StoreError::InvalidData("item z order exhausted".into()))
}

fn delete_unreferenced_images(tx: &Transaction<'_>) -> StoreResult<usize> {
    Ok(tx.execute("DELETE FROM images WHERE NOT EXISTS(SELECT 1 FROM items WHERE items.image_hash=images.hash)", [])?)
}

fn read_state(conn: &Connection, key: &str) -> StoreResult<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM state WHERE key=?1", [key], |r| r.get(0))
        .optional()?)
}
fn write_state(conn: &Connection, key: &str, value: &str) -> StoreResult<()> {
    conn.execute("INSERT INTO state(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key,value])?;
    Ok(())
}

/// `state.display_state` is a preference, not proof that its board still exists
/// or that all creation replies were consumed before shutdown. This read-only
/// rule resolves a startup snapshot; store mutations never choose a selection.
fn resolve_display_state(conn: &Connection, preferred: DisplayState) -> StoreResult<DisplayState> {
    if let DisplayState::Shown(ws) | DisplayState::Hidden(ws) = preferred {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM workspaces WHERE id=?1)",
            [ws.0],
            |row| row.get(0),
        )?;
        if exists {
            return Ok(preferred);
        }
    }
    let first = conn
        .query_row(
            "SELECT id FROM workspaces ORDER BY sort_order,id LIMIT 1",
            [],
            |row| Ok(WorkspaceId(row.get(0)?)),
        )
        .optional()?;
    Ok(first.map_or(DisplayState::Empty, DisplayState::Hidden))
}

fn parse_display_state(value: Option<&str>) -> DisplayState {
    let Some(value) = value else {
        return DisplayState::Empty;
    };
    if value == "empty" {
        return DisplayState::Empty;
    }
    if let Some((kind, id)) = value.split_once(':') {
        if let Ok(id) = id.parse::<i64>() {
            if id > 0 {
                match kind {
                    "hidden" => return DisplayState::Hidden(WorkspaceId(id)),
                    "shown" => return DisplayState::Shown(WorkspaceId(id)),
                    _ => {}
                }
            }
        }
    }
    crate::logger::log(&format!(
        "[RefBoard] unknown display state {value:?}; reading as Empty"
    ));
    DisplayState::Empty
}
fn display_state_value(state: DisplayState) -> String {
    match state {
        DisplayState::Empty => "empty".into(),
        DisplayState::Hidden(id) => format!("hidden:{}", id.0),
        DisplayState::Shown(id) => format!("shown:{}", id.0),
    }
}
fn write_display_state(conn: &Connection, state: DisplayState) -> StoreResult<()> {
    write_state(conn, "display_state", &display_state_value(state))
}
fn read_mode(conn: &Connection) -> StoreResult<OperationMode> {
    match read_state(conn, "operation_mode")?.as_deref() {
        None | Some("movable") => Ok(OperationMode::Movable),
        Some("view_only") => Ok(OperationMode::ViewOnly),
        Some(value) => {
            crate::logger::log(&format!(
                "[RefBoard] unknown operation mode {value:?}; reading as Movable"
            ));
            Ok(OperationMode::Movable)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_small_raster_is_borrowed_and_only_oversize_allocates_resize_pixels() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        let original = std::sync::Arc::new(image::RgbaImage::from_pixel(
            3,
            2,
            image::Rgba([1, 2, 3, 4]),
        ));
        let pointer = original.as_raw().as_ptr();
        let result = store
            .add_rgba_with_encoder(
                ws,
                original.clone(),
                "small".into(),
                &NewItem::default(),
                u64::MAX,
                |image| {
                    assert_eq!(image.as_raw().as_ptr(), pointer);
                    Ok(encode_lossless_webp_for_test(image))
                },
            )
            .unwrap();
        assert!(matches!(result, AddItemResult::Added(_)));
        assert_eq!(std::sync::Arc::strong_count(&original), 1);
        let large = std::sync::Arc::new(image::RgbaImage::from_pixel(
            8193,
            1,
            image::Rgba([3, 4, 5, 6]),
        ));
        let pointer = large.as_raw().as_ptr();
        store
            .add_rgba_with_encoder(
                ws,
                large.clone(),
                "large".into(),
                &NewItem::default(),
                u64::MAX,
                |image| {
                    assert_eq!(image.dimensions(), (8192, 1));
                    assert_ne!(image.as_raw().as_ptr(), pointer);
                    Ok(encode_lossless_webp_for_test(image))
                },
            )
            .unwrap();
        assert_eq!(large.dimensions(), (8193, 1));
        assert_eq!(std::sync::Arc::strong_count(&large), 1);
    }
    fn encode_lossless_webp_for_test(image: &image::RgbaImage) -> Vec<u8> {
        super::super::image_codec::encode_lossless_webp(image).unwrap()
    }
    use super::super::{
        board_state::{
            BoardState, Command, Effect, Event, RunState, RuntimeDisplayState, ShownPhase,
        },
        image_codec::prepare_image,
    };
    use super::*;
    use image::{Rgba, RgbaImage};

    fn fixture() -> (tempfile::TempDir, Store) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open_at(&temp.path().join(DB_NAME)).unwrap();
        (temp, store)
    }

    #[test]
    fn marks_migration_preserves_memo_and_dedicated_writes_survive_late_geometry_saves() {
        use crate::ref_board::marks::Mark;
        let (temp, mut store) = fixture();
        let ws = store.create_workspace("marks").unwrap().id;
        let id = add(&mut store, ws, &image(7));
        store.update_memo(id, "保持するメモ").unwrap();
        let original = store.load_items(ws).unwrap().remove(0);
        store
            .conn
            .execute_batch("ALTER TABLE items DROP COLUMN marks; PRAGMA user_version=2;")
            .unwrap();
        drop(store);
        let mut store = Store::open_at(&temp.path().join(DB_NAME)).unwrap();
        assert_eq!(store.load_items(ws).unwrap(), vec![original.clone()]);
        assert_eq!(
            store
                .conn
                .query_row("SELECT marks FROM items WHERE id=?1", [id.0], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            ""
        );
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        let marks = vec![Mark::Box {
            rect: NormRect::default(),
            color: crate::ref_board::marks::LEGACY_COLOR,
            width: crate::ref_board::marks::LEGACY_WIDTH,
        }];
        store.update_marks(id, &marks).unwrap();
        store.update_placement(id, &original.placement).unwrap();
        store.update_view(id, &original.view).unwrap();
        store
            .update_crop(id, &original.view, &original.placement)
            .unwrap();
        store.update_memo(id, "メモだけ更新").unwrap();
        let current = store.load_items(ws).unwrap().remove(0);
        assert_eq!(current.marks, marks);
        assert_eq!(current.memo, "メモだけ更新");
        let duplicate = store.duplicate_item(id).unwrap().unwrap();
        assert_eq!(duplicate.marks, marks);
        assert_eq!(duplicate.memo, current.memo);
        drop(store);
        let mut store = Store::open_at(&temp.path().join(DB_NAME)).unwrap();
        assert!(
            store
                .load_items(ws)
                .unwrap()
                .iter()
                .all(|row| row.marks == marks)
        );
        store.update_marks(id, &[]).unwrap();
        assert!(
            store
                .load_items(ws)
                .unwrap()
                .into_iter()
                .find(|row| row.id == id)
                .unwrap()
                .marks
                .is_empty()
        );
        assert!(!store.update_marks(ItemId(-1), &marks).unwrap());
    }

    #[test]
    fn invalid_marks_reject_the_board_load_and_invalid_writes_leave_saved_marks() {
        use crate::ref_board::marks::{self, Mark};
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("marks").unwrap().id;
        let id = add(&mut store, ws, &image(1));
        add(&mut store, ws, &image(2));
        let good = vec![Mark::Ellipse {
            rect: NormRect::default(),
            color: crate::ref_board::marks::LEGACY_COLOR,
            width: crate::ref_board::marks::LEGACY_WIDTH,
        }];
        store.update_marks(id, &good).unwrap();
        assert!(
            store
                .update_marks(id, &vec![good[0].clone(); marks::LIMIT + 1])
                .is_err()
        );
        assert_eq!(store.load_items(ws).unwrap()[0].marks, good);
        for bad in [
            "broken",
            "{\"v\":9,\"m\":[]}",
            "{\"v\":1,\"m\":[{\"k\":\"e\",\"l\":-1,\"t\":0,\"r\":1,\"b\":1}]}",
        ] {
            store
                .conn
                .execute("UPDATE items SET marks=?1 WHERE id=?2", params![bad, id.0])
                .unwrap();
            assert!(store.load_items(ws).is_err());
        }
    }

    #[test]
    fn legacy_v3_marks_load_and_styled_marks_save_reload_duplicate() {
        use crate::ref_board::marks::{self, Mark, MarkColor};
        let (temp, mut store) = fixture();
        let ws = store.create_workspace("styles").unwrap().id;
        let id = add(&mut store, ws, &image(1));
        let old = r#"{"v":1,"m":[{"k":"e","l":0,"t":0,"r":1,"b":1},{"k":"r","l":0,"t":0,"r":1,"b":1},{"k":"t","x":0.5,"y":0.5,"s":16,"text":"old"}]}"#;
        store
            .conn
            .execute("UPDATE items SET marks=?1 WHERE id=?2", params![old, id.0])
            .unwrap();
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        let loaded = store.load_items(ws).unwrap().remove(0).marks;
        assert_eq!(loaded, marks::from_json(old).unwrap());
        assert!(matches!(
            loaded[0],
            Mark::Ellipse {
                color: MarkColor(0xE5262E),
                width: 3.0,
                ..
            }
        ));
        assert!(matches!(
            loaded[1],
            Mark::Box {
                color: MarkColor(0xE5262E),
                width: 3.0,
                ..
            }
        ));
        assert!(matches!(
            loaded[2],
            Mark::Text {
                color: MarkColor(0xE5262E),
                ..
            }
        ));
        store.update_marks(id, &loaded).unwrap();
        let json: String = store
            .conn
            .query_row("SELECT marks FROM items WHERE id=?1", [id.0], |r| r.get(0))
            .unwrap();
        let json: serde_json::Value = serde_json::from_str(&json).unwrap();
        for mark in json["m"].as_array().unwrap() {
            assert_eq!(mark["c"], "#E5262E");
            if mark["k"] != "t" {
                assert_eq!(mark["w"].as_f64(), Some(3.0));
            }
        }
        let styled = vec![
            Mark::Box {
                rect: NormRect::default(),
                color: MarkColor(0x123456),
                width: 7.5,
            },
            Mark::Text {
                at: super::super::geometry::Point { x: 0.5, y: 0.5 },
                size: 24.0,
                text: "new".into(),
                color: MarkColor(0xF5C400),
            },
        ];
        store.update_marks(id, &styled).unwrap();
        assert_eq!(store.duplicate_item(id).unwrap().unwrap().marks, styled);
        drop(store);
        let store = Store::open_at(&temp.path().join(DB_NAME)).unwrap();
        assert!(
            store
                .load_items(ws)
                .unwrap()
                .iter()
                .all(|row| row.marks == styled)
        );
    }

    #[test]
    fn memo_migration_preserves_trial_items_and_dedicated_writes_survive_late_geometry_saves() {
        let (temp, mut store) = fixture();
        let ws = store.create_workspace("trial").unwrap().id;
        let AddItemResult::Added(original) = store
            .add_rgba_item(
                ws,
                RgbaImage::from_pixel(17, 13, Rgba([3, 4, 5, 255])),
                "trial".into(),
                &NewItem::default(),
                1_000_000,
            )
            .unwrap()
        else {
            panic!("missing trial item")
        };
        // The exact previous schema: no memo column and version 1. Keep all rows.
        store
            .conn
            .execute_batch("ALTER TABLE items DROP COLUMN marks; ALTER TABLE items DROP COLUMN memo; PRAGMA user_version=1;")
            .unwrap();
        drop(store);
        let path = temp.path().join(DB_NAME);
        let mut store = Store::open_at(&path).unwrap();
        assert_eq!(store.load_items(ws).unwrap(), vec![original.clone()]);
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            3
        );
        store.update_memo(original.id, "試用データ\n😀").unwrap();
        // Delayed saves contain the old geometry, but have no memo column.
        store
            .update_placement(original.id, &original.placement)
            .unwrap();
        store.update_view(original.id, &original.view).unwrap();
        store
            .update_crop(original.id, &original.view, &original.placement)
            .unwrap();
        let current = store.load_items(ws).unwrap().remove(0);
        assert_eq!(current.memo, "試用データ\n😀");
        let duplicate = store.duplicate_item(original.id).unwrap().unwrap();
        assert_eq!(duplicate.memo, current.memo);
        assert_eq!(duplicate.image_hash, original.image_hash);
        drop(store);
        let mut store = Store::open_at(&path).unwrap();
        assert_eq!(store.load_items(ws).unwrap().len(), 2);
        assert!(store.update_memo(original.id, &"😀".repeat(501)).is_err());
        store.update_memo(original.id, "").unwrap();
        assert!(
            store
                .load_items(ws)
                .unwrap()
                .iter()
                .find(|row| row.id == original.id)
                .unwrap()
                .memo
                .is_empty()
        );
        store.remove_item(duplicate.id).unwrap();
        assert_eq!(store.load_items(ws).unwrap().len(), 1);
    }

    fn read_display_state(conn: &Connection) -> StoreResult<DisplayState> {
        Ok(parse_display_state(
            read_state(conn, "display_state")?.as_deref(),
        ))
    }

    fn image(color: u8) -> StoredImage {
        prepare_image(
            RgbaImage::from_pixel(2, 2, Rgba([color, 0, 0, 128])),
            "source".into(),
        )
        .unwrap()
    }

    fn add(store: &mut Store, ws: WorkspaceId, image: &StoredImage) -> ItemId {
        match store
            .add_item(ws, image, &NewItem::default(), u64::MAX)
            .unwrap()
        {
            AddItemResult::Added(row) => row.id,
            other => panic!("unexpected add result {other:?}"),
        }
    }

    fn count(store: &Store, table: &str) -> i64 {
        assert!(["images", "items", "workspaces"].contains(&table));
        store
            .conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn new_database_has_version_incremental_vacuum_wal_and_foreign_keys() {
        let (_temp, mut store) = fixture();
        for (pragma, expected) in [("user_version", 3), ("auto_vacuum", 2), ("foreign_keys", 1)] {
            assert_eq!(
                store
                    .conn
                    .pragma_query_value(None, pragma, |r| r.get::<_, i64>(0))
                    .unwrap(),
                expected
            );
        }
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        assert_eq!(
            store.load_summary().unwrap(),
            Summary {
                workspaces: vec![],
                display_state: DisplayRestore::Stored(DisplayState::Empty),
                operation_mode: OperationMode::Movable
            }
        );
        let ws = store.create_workspace("board").unwrap().id;
        let image = image(1);
        add(&mut store, ws, &image);
        assert!(
            store
                .conn
                .execute("UPDATE items SET workspace_id=999", [])
                .is_err()
        );
        assert!(
            store
                .conn
                .execute(
                    "DELETE FROM images WHERE hash=?1",
                    [image.meta.hash.to_string()]
                )
                .is_err()
        );
    }

    #[test]
    fn unknown_version_preserves_original_bytes_schema_rows_and_pragmas() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE original(value TEXT); INSERT INTO original VALUES('keep'); PRAGMA user_version=4;").unwrap();
        }
        let original = std::fs::read(&path).unwrap();
        assert!(matches!(
            Store::open_at(&path),
            Err(StoreError::UnsupportedVersion(4))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!path.with_file_name("ref_board.db-wal").exists());
        let conn = Connection::open(&path).unwrap();
        assert_eq!(
            conn.query_row("SELECT value FROM original", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "keep"
        );
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            4
        );
        assert_eq!(
            conn.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
                .unwrap(),
            "delete"
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn workspace_ids_never_reused_and_deleted_destination_writes_nothing() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("old").unwrap().id;
        store.delete_workspace(ws).unwrap();
        let new = store.create_workspace("new").unwrap().id;
        assert!(new.0 > ws.0);
        let summary = store.load_summary().unwrap();
        assert_eq!(
            store
                .add_item(ws, &image(1), &NewItem::default(), u64::MAX)
                .unwrap(),
            AddItemResult::WorkspaceMissing
        );
        assert_eq!(store.load_summary().unwrap(), summary);
        assert_eq!(count(&store, "images"), 0);
        assert_eq!(count(&store, "items"), 0);
    }

    #[test]
    fn delete_selected_keeps_preference_while_summary_resolves_remaining_board() {
        for shown in [false, true] {
            let (_temp, mut store) = fixture();
            let first = store.create_workspace("first").unwrap().id;
            let middle = store.create_workspace("middle").unwrap().id;
            let last = store.create_workspace("last").unwrap().id;
            let preferred = if shown {
                DisplayState::Shown(middle)
            } else {
                DisplayState::Hidden(middle)
            };
            store.set_display_state(preferred).unwrap();
            store.delete_workspace(middle).unwrap();
            assert_eq!(
                store.load_summary().unwrap().display_state,
                DisplayRestore::Corrected(DisplayState::Hidden(first))
            );
            assert_eq!(read_display_state(&store.conn).unwrap(), preferred);
            store.delete_workspace(first).unwrap();
            assert_eq!(
                store.load_summary().unwrap().display_state,
                DisplayRestore::Corrected(DisplayState::Hidden(last))
            );
            assert_eq!(read_display_state(&store.conn).unwrap(), preferred);
            store.delete_workspace(last).unwrap();
            assert_eq!(
                store.load_summary().unwrap().display_state,
                DisplayRestore::Corrected(DisplayState::Empty)
            );
            assert_eq!(read_display_state(&store.conn).unwrap(), preferred);
        }
    }

    #[test]
    fn delete_unselected_workspace_preserves_display_state() {
        for shown in [false, true] {
            let (_temp, mut store) = fixture();
            let selected = store.create_workspace("selected").unwrap().id;
            let other = store.create_workspace("other").unwrap().id;
            let state = if shown {
                DisplayState::Shown(selected)
            } else {
                DisplayState::Hidden(selected)
            };
            store.set_display_state(state).unwrap();
            store.delete_workspace(other).unwrap();
            assert_eq!(
                store.load_summary().unwrap().display_state,
                DisplayRestore::Stored(state)
            );
        }
    }

    #[test]
    fn image_gc_uses_all_boards_and_last_item_removes_image() {
        let (_temp, mut store) = fixture();
        let first = store.create_workspace("first").unwrap().id;
        let second = store.create_workspace("second").unwrap().id;
        let image = image(10);
        add(&mut store, first, &image);
        let second_item = add(&mut store, second, &image);
        assert_eq!(count(&store, "images"), 1);
        store.delete_workspace(first).unwrap();
        assert!(store.load_items(first).unwrap().is_empty());
        assert_eq!(
            store.load_image(image.meta.hash).unwrap(),
            Some(image.clone())
        );
        let duplicate = store.duplicate_item(second_item).unwrap().unwrap();
        store.remove_item(second_item).unwrap();
        assert!(store.load_image(image.meta.hash).unwrap().is_some());
        store.remove_item(duplicate.id).unwrap();
        assert!(store.load_image(image.meta.hash).unwrap().is_none());
        assert_eq!(count(&store, "items"), 0);
    }

    #[test]
    fn budget_counts_unique_board_images_and_refusal_is_atomic() {
        let (_temp, mut store) = fixture();
        let first = store.create_workspace("first").unwrap().id;
        let second = store.create_workspace("second").unwrap().id;
        let shared = image(1);
        let other = image(2);
        let budget = 16;
        for _ in 0..2 {
            assert!(matches!(
                store
                    .add_item(first, &shared, &NewItem::default(), budget)
                    .unwrap(),
                AddItemResult::Added(_)
            ));
        }
        assert_eq!(
            store
                .add_item(first, &other, &NewItem::default(), budget)
                .unwrap(),
            AddItemResult::OverBudget
        );
        assert_eq!(count(&store, "items"), 2);
        assert_eq!(count(&store, "images"), 1);
        assert!(store.load_image(other.meta.hash).unwrap().is_none());
        // The hash already exists globally but must still count for a new board.
        assert_eq!(
            store
                .add_item(second, &shared, &NewItem::default(), budget - 1)
                .unwrap(),
            AddItemResult::OverBudget
        );
        assert!(store.load_items(second).unwrap().is_empty());
        assert!(matches!(
            store
                .add_item(second, &shared, &NewItem::default(), budget)
                .unwrap(),
            AddItemResult::Added(_)
        ));
        assert_eq!(count(&store, "images"), 1);
    }

    #[test]
    fn placement_view_and_z_updates_preserve_other_columns() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        let id = add(&mut store, ws, &image(1));
        let original = store.load_items(ws).unwrap().remove(0);
        let placement = Placement {
            x: -230,
            y: 40,
            scale: 2.25,
            monitor_device: "DISPLAY2".into(),
            monitor_work_rect: [-1920, 0, 0, 1080],
            dpi: 144,
        };
        store.update_placement(id, &placement).unwrap();
        let placed = store.load_items(ws).unwrap().remove(0);
        assert_eq!(
            placed,
            ItemRow {
                placement: placement.clone(),
                ..original.clone()
            }
        );
        let view = ItemView {
            rotation: Rotation90::Deg270,
            flip_h: true,
            flip_v: true,
            crop: NormRect {
                left: 0.1,
                top: 0.2,
                right: 0.8,
                bottom: 0.9,
            },
            opacity: 0.5,
        };
        store.update_view(id, &view).unwrap();
        let viewed = store.load_items(ws).unwrap().remove(0);
        assert_eq!(
            viewed,
            ItemRow {
                view: view.clone(),
                ..placed
            }
        );
        store.set_z(id, 42).unwrap();
        assert_eq!(
            store.load_items(ws).unwrap().remove(0),
            ItemRow { z: 42, ..viewed }
        );
        let duplicate = store.duplicate_item(id).unwrap().unwrap();
        assert_eq!(
            store
                .load_items(ws)
                .unwrap()
                .into_iter()
                .find(|row| row.id == duplicate.id)
                .unwrap(),
            ItemRow {
                id: duplicate.id,
                placement: Placement {
                    x: placement.x + 36,
                    y: placement.y + 36,
                    ..placement
                },
                view,
                z: 43,
                ..original
            }
        );
    }

    #[test]
    fn unknown_state_values_use_defaults_without_rewriting() {
        let (_temp, store) = fixture();
        store
            .conn
            .execute("UPDATE state SET value='future'", [])
            .unwrap();
        let summary = store.load_summary().unwrap();
        assert_eq!(
            summary.display_state,
            DisplayRestore::Corrected(DisplayState::Empty)
        );
        assert_eq!(summary.operation_mode, OperationMode::Movable);
        assert_eq!(
            read_state(&store.conn, "display_state").unwrap().as_deref(),
            Some("future")
        );
        assert_eq!(
            read_state(&store.conn, "operation_mode")
                .unwrap()
                .as_deref(),
            Some("future")
        );
    }

    #[test]
    fn summary_resolves_empty_missing_and_unknown_selection_without_rewriting() {
        const REORDER: &str =
            "UPDATE workspaces SET sort_order=CASE WHEN id=?1 THEN 20 ELSE 10 END";
        for with_boards in [false, true] {
            for raw in [
                Some("empty"),
                Some("shown:999"),
                Some("hidden:999"),
                Some("future"),
                None,
            ] {
                let (_temp, mut store) = fixture();
                let ordered = if with_boards {
                    let first = store.create_workspace("first").unwrap().id;
                    let second = store.create_workspace("second").unwrap().id;
                    let third = store.create_workspace("third").unwrap().id;
                    // Exercise both sort_order priority and the id tie-breaker.
                    store.conn.execute(REORDER, [first.0]).unwrap();
                    vec![second, third, first]
                } else {
                    vec![]
                };
                if let Some(value) = raw {
                    write_state(&store.conn, "display_state", value).unwrap();
                } else {
                    store
                        .conn
                        .execute("DELETE FROM state WHERE key='display_state'", [])
                        .unwrap();
                }
                let before = read_state(&store.conn, "display_state").unwrap();
                // SQLite itself rejects any attempted rewrite during this read.
                store.conn.execute_batch("PRAGMA query_only=ON;").unwrap();
                let summary = store.load_summary().unwrap();
                let expected = ordered
                    .first()
                    .copied()
                    .map_or(DisplayState::Empty, DisplayState::Hidden);
                let restore = if before.as_deref() == Some(display_state_value(expected).as_str()) {
                    DisplayRestore::Stored(expected)
                } else {
                    DisplayRestore::Corrected(expected)
                };
                assert_eq!(summary.display_state, restore);
                assert_eq!(
                    summary
                        .workspaces
                        .iter()
                        .map(|ws| ws.id)
                        .collect::<Vec<_>>(),
                    ordered
                );
                assert_eq!(read_state(&store.conn, "display_state").unwrap(), before);
                let startup = BoardState::new(
                    summary.workspaces.iter().map(|ws| ws.id).collect(),
                    summary.display_state,
                    summary.operation_mode,
                );
                assert_eq!(startup.state.display().saved(), expected);
                match restore {
                    DisplayRestore::Stored(_) => assert!(startup.effects.is_empty()),
                    DisplayRestore::Corrected(_) => {
                        assert_eq!(startup.effects, vec![Effect::SaveDisplay(expected)])
                    }
                }
            }
        }
    }

    #[test]
    fn summary_preserves_existing_shown_or_hidden_selection_without_rewriting() {
        for shown in [false, true] {
            let (_temp, mut store) = fixture();
            store.create_workspace("first").unwrap();
            let selected = store.create_workspace("selected").unwrap().id;
            let expected = if shown {
                DisplayState::Shown(selected)
            } else {
                DisplayState::Hidden(selected)
            };
            store.set_display_state(expected).unwrap();
            store.set_operation_mode(OperationMode::ViewOnly).unwrap();
            let before = read_state(&store.conn, "display_state").unwrap();
            store.conn.execute_batch("PRAGMA query_only=ON;").unwrap();
            let summary = store.load_summary().unwrap();
            assert_eq!(summary.display_state, DisplayRestore::Stored(expected));
            assert_eq!(read_state(&store.conn, "display_state").unwrap(), before);
            let startup = BoardState::new(
                summary.workspaces.iter().map(|ws| ws.id).collect(),
                summary.display_state,
                summary.operation_mode,
            );
            assert_eq!(startup.state.display().saved(), expected);
            assert_eq!(startup.state.mode(), OperationMode::ViewOnly);
            assert!(
                !startup
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::SaveDisplay(_)))
            );
            if shown {
                assert!(
                    matches!(startup.state.display(), RuntimeDisplayState::Shown { workspace, phase: ShownPhase::Loading(_) } if workspace == selected)
                );
            } else {
                assert!(startup.effects.is_empty());
            }
        }
    }

    #[test]
    fn shutdown_before_creation_reply_resolves_fifo_saved_empty_to_remaining_board() {
        let (temp, mut store) = fixture();
        let a = store.create_workspace("A").unwrap().id;
        let initial = store.load_summary().unwrap();
        let startup = BoardState::new(
            initial.workspaces.iter().map(|ws| ws.id).collect(),
            initial.display_state,
            initial.operation_mode,
        );
        assert_eq!(
            startup.effects,
            vec![Effect::SaveDisplay(DisplayState::Hidden(a))]
        );
        store.set_display_state(DisplayState::Hidden(a)).unwrap();
        let mut state = startup.state;
        let mut queued = Vec::new();
        for command in [
            Command::CreateWorkspace("B".into()),
            Command::DeleteWorkspace(a),
            Command::Shutdown,
        ] {
            let transition = state.reduce(Event::Command(command));
            state = transition.state;
            queued.extend(transition.effects);
        }
        assert_eq!(state.run_state(), RunState::Stopped);
        assert_eq!(state.display(), RuntimeDisplayState::Empty);
        let mut created = None;
        // Drain accepted effects FIFO, deliberately never delivering a creation
        // reply to the stopped reducer. No native window/worker is involved.
        for effect in queued {
            match effect {
                Effect::CreateWorkspace { name, .. } => {
                    created = Some(store.create_workspace(&name).unwrap().id)
                }
                Effect::DeleteWorkspace(ws) => {
                    assert!(store.delete_workspace(ws).unwrap());
                }
                Effect::SaveDisplay(display) => store.set_display_state(display).unwrap(),
                Effect::CloseAllItems | Effect::CancelPreparation | Effect::DrainStoreAndStop => {}
                other => panic!("unexpected shutdown effect {other:?}"),
            }
        }
        let b = created.unwrap();
        // The persisted Empty is an allowed preference, not a factual board count.
        assert_eq!(
            read_display_state(&store.conn).unwrap(),
            DisplayState::Empty
        );
        drop(store);
        let reopened = Store::open_at(&temp.path().join(DB_NAME)).unwrap();
        reopened
            .conn
            .execute_batch("PRAGMA query_only=ON;")
            .unwrap();
        let summary = reopened.load_summary().unwrap();
        assert_eq!(
            summary
                .workspaces
                .iter()
                .map(|ws| ws.id)
                .collect::<Vec<_>>(),
            vec![b]
        );
        assert_eq!(
            summary.display_state,
            DisplayRestore::Corrected(DisplayState::Hidden(b))
        );
        assert_eq!(
            read_display_state(&reopened.conn).unwrap(),
            DisplayState::Empty
        );
        let startup = BoardState::new(
            summary.workspaces.iter().map(|ws| ws.id).collect(),
            summary.display_state,
            summary.operation_mode,
        );
        assert_eq!(startup.state.display(), RuntimeDisplayState::Hidden(b));
        assert_eq!(
            startup.effects,
            vec![Effect::SaveDisplay(DisplayState::Hidden(b))]
        );
    }

    #[test]
    fn create_and_delete_workspaces_never_write_display_state() {
        for kind in ["empty", "hidden", "shown"] {
            let (_temp, mut store) = fixture();
            let a = store.create_workspace("A").unwrap().id;
            let preferred = match kind {
                "empty" => DisplayState::Empty,
                "hidden" => DisplayState::Hidden(a),
                _ => DisplayState::Shown(a),
            };
            store.set_display_state(preferred).unwrap();
            let before = read_state(&store.conn, "display_state").unwrap();
            // Any insert/update/delete of the display row makes this test fail.
            store.conn.execute_batch(
                "CREATE TRIGGER no_display_insert BEFORE INSERT ON state WHEN NEW.key='display_state'
                   BEGIN SELECT RAISE(ABORT,'unexpected display insert'); END;
                 CREATE TRIGGER no_display_update BEFORE UPDATE ON state WHEN OLD.key='display_state' OR NEW.key='display_state'
                   BEGIN SELECT RAISE(ABORT,'unexpected display update'); END;
                 CREATE TRIGGER no_display_delete BEFORE DELETE ON state WHEN OLD.key='display_state'
                   BEGIN SELECT RAISE(ABORT,'unexpected display delete'); END;"
            ).unwrap();
            let b = store.create_workspace("B").unwrap().id;
            assert_eq!(read_state(&store.conn, "display_state").unwrap(), before);
            assert!(store.delete_workspace(a).unwrap());
            assert_eq!(read_state(&store.conn, "display_state").unwrap(), before);
            assert_eq!(
                store.load_summary().unwrap().display_state.resolved(),
                DisplayState::Hidden(b)
            );
            assert!(store.delete_workspace(b).unwrap());
            assert_eq!(read_state(&store.conn, "display_state").unwrap(), before);
            assert_eq!(
                store.load_summary().unwrap().display_state.resolved(),
                DisplayState::Empty
            );
        }
    }

    #[test]
    fn corrected_startup_then_management_creation_preserves_original_selection_on_reload() {
        let (_temp, mut store) = fixture();
        let b = store.create_workspace("B").unwrap().id;
        assert_eq!(
            read_display_state(&store.conn).unwrap(),
            DisplayState::Empty
        );
        let summary = store.load_summary().unwrap();
        assert_eq!(
            summary.display_state,
            DisplayRestore::Corrected(DisplayState::Hidden(b))
        );
        let startup = BoardState::new(
            summary.workspaces.iter().map(|ws| ws.id).collect(),
            summary.display_state,
            summary.operation_mode,
        );
        assert_eq!(
            startup.effects,
            vec![Effect::SaveDisplay(DisplayState::Hidden(b))]
        );
        // Apply the reducer's startup effect before accepting another command.
        for effect in startup.effects {
            let Effect::SaveDisplay(display) = effect else {
                panic!("unexpected startup effect");
            };
            store.set_display_state(display).unwrap();
        }
        let create = startup
            .state
            .reduce(Event::Command(Command::CreateWorkspace("C".into())));
        let [Effect::CreateWorkspace { name, reason }] = create.effects.as_slice() else {
            panic!("unexpected creation effects");
        };
        let c = store.create_workspace(name).unwrap().id;
        assert_eq!(
            read_display_state(&store.conn).unwrap(),
            DisplayState::Hidden(b)
        );
        let created = create.state.reduce(Event::WorkspaceCreated {
            reason: *reason,
            workspace: c,
        });
        assert!(created.effects.is_empty());
        assert_eq!(created.state.display(), RuntimeDisplayState::Hidden(b));
        let reloaded = store.load_summary().unwrap();
        assert_eq!(
            reloaded
                .workspaces
                .iter()
                .map(|ws| ws.id)
                .collect::<Vec<_>>(),
            vec![b, c]
        );
        assert_eq!(
            reloaded.display_state,
            DisplayRestore::Stored(DisplayState::Hidden(b))
        );
        let restarted = BoardState::new(
            reloaded.workspaces.iter().map(|ws| ws.id).collect(),
            reloaded.display_state,
            reloaded.operation_mode,
        );
        assert_eq!(restarted.state.display(), RuntimeDisplayState::Hidden(b));
        assert!(restarted.effects.is_empty());
    }

    #[test]
    fn failed_item_insert_rolls_back_new_image() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        store.conn.execute_batch("CREATE TRIGGER reject_item BEFORE INSERT ON items BEGIN SELECT RAISE(ABORT,'injected write failure'); END;").unwrap();
        assert!(matches!(
            store.add_item(ws, &image(1), &NewItem::default(), u64::MAX),
            Err(StoreError::Database(_))
        ));
        assert_eq!(count(&store, "images"), 0);
        assert_eq!(count(&store, "items"), 0);
    }

    #[test]
    fn failed_workspace_delete_rolls_back_items_and_images_without_touching_display() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        let image = image(1);
        add(&mut store, ws, &image);
        store.set_display_state(DisplayState::Shown(ws)).unwrap();
        let summary = store.load_summary().unwrap();
        store.conn.execute_batch("CREATE TRIGGER reject_image BEFORE DELETE ON images BEGIN SELECT RAISE(ABORT,'injected image deletion failure'); END;").unwrap();
        assert!(store.delete_workspace(ws).is_err());
        assert_eq!(store.load_summary().unwrap(), summary);
        assert_eq!(store.load_items(ws).unwrap().len(), 1);
        assert_eq!(store.load_image(image.meta.hash).unwrap(), Some(image));
        assert_eq!(
            read_display_state(&store.conn).unwrap(),
            DisplayState::Shown(ws)
        );
    }

    #[test]
    fn workspace_properties_and_mode_roundtrip_after_reopen() {
        let (temp, mut store) = fixture();
        let ws = store.create_workspace("before").unwrap().id;
        assert_eq!(
            store.load_summary().unwrap().display_state,
            DisplayRestore::Corrected(DisplayState::Hidden(ws))
        );
        store.rename_workspace(ws, "after").unwrap();
        store.set_topmost(ws, false).unwrap();
        store.set_operation_mode(OperationMode::ViewOnly).unwrap();
        store.set_display_state(DisplayState::Shown(ws)).unwrap();
        let expected = store.load_summary().unwrap();
        drop(store);
        assert_eq!(
            Store::open_at(&temp.path().join(DB_NAME))
                .unwrap()
                .load_summary()
                .unwrap(),
            expected
        );
        assert_eq!(expected.workspaces[0].name, "after");
        assert!(!expected.workspaces[0].topmost);
        assert_eq!(expected.operation_mode, OperationMode::ViewOnly);
    }

    #[test]
    fn over_budget_and_duplicate_images_do_not_call_encoder() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        let rgba = image::RgbaImage::new(2, 1);
        assert_eq!(
            store
                .add_rgba_with_encoder(
                    ws,
                    rgba.clone(),
                    "test".into(),
                    &NewItem::default(),
                    7,
                    |_| panic!("over budget must precede encoding")
                )
                .unwrap(),
            AddItemResult::OverBudget
        );
        assert_eq!(count(&store, "images"), 0);
        assert_eq!(count(&store, "items"), 0);
        assert!(matches!(
            store
                .add_rgba_item(ws, rgba.clone(), "first".into(), &NewItem::default(), 8)
                .unwrap(),
            AddItemResult::Added(_)
        ));
        assert!(matches!(
            store
                .add_rgba_with_encoder(
                    ws,
                    rgba.clone(),
                    "duplicate".into(),
                    &NewItem::default(),
                    8,
                    |_| panic!("reuse persisted WebP")
                )
                .unwrap(),
            AddItemResult::Added(_)
        ));
        let other = store.create_workspace("other").unwrap().id;
        assert!(matches!(
            store
                .add_rgba_with_encoder(
                    other,
                    rgba,
                    "shared".into(),
                    &NewItem::default(),
                    8,
                    |_| panic!("global image reuse")
                )
                .unwrap(),
            AddItemResult::Added(_)
        ));
        assert_eq!(count(&store, "images"), 1);
    }

    #[test]
    fn crop_commit_saves_view_and_placement_atomically() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        let AddItemResult::Added(item) = store
            .add_item(ws, &image(1), &NewItem::default(), u64::MAX)
            .unwrap()
        else {
            panic!()
        };
        let before = store.load_items(ws).unwrap();
        let placement = Placement {
            x: 33,
            ..Default::default()
        };
        let view = ItemView {
            crop: NormRect {
                left: 0.25,
                ..Default::default()
            },
            ..Default::default()
        };
        store.conn.execute_batch("CREATE TRIGGER reject_crop BEFORE UPDATE OF crop_l ON items BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
        assert!(store.update_crop(item.id, &view, &placement).is_err());
        assert_eq!(store.load_items(ws).unwrap(), before);
        store
            .conn
            .execute_batch("DROP TRIGGER reject_crop;")
            .unwrap();
        assert!(store.update_crop(item.id, &view, &placement).unwrap());
        let saved = store.load_items(ws).unwrap();
        assert_eq!(saved[0].view, view);
        assert_eq!(saved[0].placement, placement);
    }

    #[test]
    fn add_duplicate_and_raise_allocate_board_order_and_return_joined_rows() {
        let (temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        let sibling = store.create_workspace("sibling").unwrap().id;
        let image = image(7);
        let new = NewItem {
            placement: Placement {
                x: -120,
                y: 45,
                dpi: 144,
                ..Default::default()
            },
            ..Default::default()
        };
        let AddItemResult::Added(first) = store.add_item(ws, &image, &new, u64::MAX).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            first.image_size,
            super::super::geometry::ImageSize {
                width: 2,
                height: 2
            }
        );
        assert_eq!(first.z, 1);
        assert_eq!(store.load_items(ws).unwrap(), vec![first.clone()]);
        let second = add(&mut store, ws, &image);
        assert_eq!(store.raise_item(first.id).unwrap(), Some(3));
        assert_eq!(store.raise_item(first.id).unwrap(), Some(3));
        let duplicate = store.duplicate_item(first.id).unwrap().unwrap();
        assert_eq!(duplicate.z, 4);
        assert_eq!(duplicate.placement.x, -84);
        assert_eq!(duplicate.placement.y, 81);
        assert_eq!(duplicate.placement.dpi, 144);
        assert_eq!(duplicate.image_size, first.image_size);
        assert_eq!(duplicate.view, first.view);
        assert_eq!(duplicate.image_hash, first.image_hash);
        assert_eq!(store.raise_item(second).unwrap(), Some(5));
        assert_eq!(store.raise_item(ItemId(i64::MAX)).unwrap(), None);
        assert_eq!(store.duplicate_item(ItemId(i64::MAX)).unwrap(), None);
        let sibling_item = add(&mut store, sibling, &image);
        assert_eq!(store.load_items(sibling).unwrap()[0].z, 1);
        assert_eq!(store.raise_item(sibling_item).unwrap(), Some(1));
        drop(store);
        let mut reopened = Store::open_at(&temp.path().join(DB_NAME)).unwrap();
        assert_eq!(
            reopened
                .load_items(ws)
                .unwrap()
                .iter()
                .map(|row| (row.id, row.z))
                .collect::<Vec<_>>(),
            vec![(first.id, 3), (duplicate.id, 4), (second, 5)]
        );
        let next = add(&mut reopened, ws, &image);
        assert_eq!(reopened.load_items(ws).unwrap().last().unwrap().id, next);
        assert_eq!(reopened.load_items(ws).unwrap().last().unwrap().z, 6);
    }

    #[test]
    fn duplicate_offset_uses_saved_dpi_and_preserves_all_other_geometry() {
        for (dpi, offset) in [(96, 24), (120, 30), (144, 36), (192, 48)] {
            let (_temp, mut store) = fixture();
            let ws = store.create_workspace("board").unwrap().id;
            let id = add(&mut store, ws, &image(9));
            let placement = Placement {
                x: -100,
                y: 200,
                scale: 1.75,
                dpi,
                ..Default::default()
            };
            store.update_placement(id, &placement).unwrap();
            let duplicate = store.duplicate_item(id).unwrap().unwrap();
            assert_eq!(
                duplicate.placement,
                Placement {
                    x: -100 + offset,
                    y: 200 + offset,
                    ..placement
                }
            );
        }
    }

    #[test]
    fn failed_duplicate_and_raise_leave_committed_order_unchanged() {
        let (_temp, mut store) = fixture();
        let ws = store.create_workspace("board").unwrap().id;
        let first = add(&mut store, ws, &image(1));
        add(&mut store, ws, &image(2));
        let before = store.load_items(ws).unwrap();
        store.conn.execute_batch("CREATE TRIGGER reject_z BEFORE UPDATE OF z ON items BEGIN SELECT RAISE(ABORT,'injected'); END;
            CREATE TRIGGER reject_insert BEFORE INSERT ON items BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
        assert!(store.raise_item(first).is_err());
        assert!(store.duplicate_item(first).is_err());
        assert_eq!(store.load_items(ws).unwrap(), before);
    }
}

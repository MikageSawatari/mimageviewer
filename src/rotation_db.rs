//! 画像回転情報の永続管理。
//!
//! `%APPDATA%/mimageviewer/rotation.db` に回転角度を保存する。
//! 元ファイルは変更しない（非破壊）。

use std::path::{Path, PathBuf};

/// Ordered page-key lookup shared by edit presence sets and the rotation owner.
pub(crate) trait PageEditKeys {
    fn contains_page_key(&self, key: &str) -> bool;
    fn page_keys_from(&self, start: String) -> impl Iterator<Item = &String>;
}

impl PageEditKeys for std::collections::BTreeSet<String> {
    fn contains_page_key(&self, key: &str) -> bool {
        self.contains(key)
    }

    fn page_keys_from(&self, start: String) -> impl Iterator<Item = &String> {
        self.range(start..)
    }
}

impl PageEditKeys for std::collections::BTreeMap<String, Rotation> {
    fn contains_page_key(&self, key: &str) -> bool {
        self.contains_key(key)
    }

    fn page_keys_from(&self, start: String) -> impl Iterator<Item = &String> {
        self.range(start..).map(|(key, _)| key)
    }
}

/// Update the sole nonzero-angle owner and return only effective changes.
pub(crate) fn update_page_rotations(
    owner: &mut std::collections::BTreeMap<String, Rotation>,
    updates: impl IntoIterator<Item = (String, Rotation)>,
) -> Vec<String> {
    let mut changed = Vec::new();
    for (key, angle) in updates
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>()
    {
        let previous = owner.get(&key).copied().unwrap_or_default();
        if previous == angle {
            continue;
        }
        if angle.is_none() {
            owner.remove(&key);
        } else {
            owner.insert(key.clone(), angle);
        }
        changed.push(key);
    }
    changed
}

pub(crate) fn replace_page_rotations(
    owner: &mut std::collections::BTreeMap<String, Rotation>,
    mut replacement: std::collections::BTreeMap<String, Rotation>,
) -> Vec<String> {
    replacement.retain(|_, angle| !angle.is_none());
    let changed = owner
        .keys()
        .chain(replacement.keys())
        .filter(|key| owner.get(*key) != replacement.get(*key))
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    *owner = replacement;
    changed
}

#[cfg(test)]
thread_local! {
    static READ_OPERATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn read_operations_for_test() -> usize {
    READ_OPERATIONS.get()
}

/// 回転角度 (時計回り)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Rotation {
    #[default]
    None, // 0°
    Cw90,  // 90°
    Cw180, // 180°
    Cw270, // 270° (= 反時計回り 90°)
}

impl Rotation {
    /// 角度値 (0, 90, 180, 270) から生成
    pub fn from_degrees(deg: i32) -> Self {
        match deg.rem_euclid(360) {
            90 => Self::Cw90,
            180 => Self::Cw180,
            270 => Self::Cw270,
            _ => Self::None,
        }
    }

    /// 角度値を返す
    pub fn degrees(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Cw90 => 90,
            Self::Cw180 => 180,
            Self::Cw270 => 270,
        }
    }

    /// 時計回りに 90° 加算
    pub fn rotate_cw(self) -> Self {
        match self {
            Self::None => Self::Cw90,
            Self::Cw90 => Self::Cw180,
            Self::Cw180 => Self::Cw270,
            Self::Cw270 => Self::None,
        }
    }

    /// 反時計回りに 90° 加算
    pub fn rotate_ccw(self) -> Self {
        match self {
            Self::None => Self::Cw270,
            Self::Cw90 => Self::None,
            Self::Cw180 => Self::Cw90,
            Self::Cw270 => Self::Cw180,
        }
    }

    pub fn is_none(self) -> bool {
        matches!(self, Self::None)
    }
}

/// 保存済み回転を反映した表示方向が横長（幅 > 高さ）かを返す。
///
/// 回転はテクスチャへ焼き込まず描画時に適用するため、レイアウト判定側が 90° / 270° の
/// 幅と高さを入れ替える。寸法が未確定の場合の扱いは呼び出し側が所有する。
pub(crate) fn landscape_after_rotation(width: u32, height: u32, rotation: Rotation) -> bool {
    match rotation {
        Rotation::Cw90 | Rotation::Cw270 => height > width,
        Rotation::None | Rotation::Cw180 => width > height,
    }
}

/// 回転 DB ハンドル
pub struct RotationDb {
    conn: rusqlite::Connection,
}

impl RotationDb {
    /// DB を開く (なければ作成)
    pub fn open() -> Result<Self, rusqlite::Error> {
        let path = Self::db_path();
        Self::open_at(&path)
    }

    pub fn open_readonly() -> Result<Self, rusqlite::Error> {
        Self::open_readonly_at(&Self::db_path())
    }

    pub(crate) fn open_readonly_at(path: &Path) -> Result<Self, rusqlite::Error> {
        #[cfg(test)]
        READ_OPERATIONS.set(READ_OPERATIONS.get() + 1);
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )?;
        conn.pragma_update(None, "query_only", true)?;
        Ok(Self { conn })
    }

    /// The open connection already knows this path; this accessor performs no I/O.
    pub(crate) fn file_path(&self) -> Option<PathBuf> {
        self.conn
            .path()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }

    /// 任意の data directory 配下で使うため、DB ファイルを明示して開く。
    pub fn open_at(path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = rusqlite::Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS rotations (
                path TEXT PRIMARY KEY,
                angle INTEGER NOT NULL DEFAULT 0
            )",
        )?;
        Ok(Self { conn })
    }

    /// DB ファイルのパス
    pub fn db_path() -> PathBuf {
        crate::data_dir::get().join("rotation.db")
    }

    /// 画像の回転角度を取得。未登録なら None。
    pub fn get(&self, path: &Path) -> Option<Rotation> {
        let key = normalize_path(path);
        self.get_key(&key)
    }

    /// 正規化済みのページキーから回転角度を取得する。未登録なら None。
    ///
    /// ZIP/PDF ページのように実ファイルパスだけでは一意にならない対象で使う。
    pub fn get_key(&self, key: &str) -> Option<Rotation> {
        self.get_key_checked(key).ok().flatten()
    }

    /// 正規化済みページキーから回転角度を取得し、DB/query failure を呼び出し側へ返す。
    /// 元ファイルを外部編集へ渡せるかの最終 guard など、失敗を「回転なし」と扱えない経路で使う。
    pub fn get_key_checked(&self, key: &str) -> Result<Option<Rotation>, rusqlite::Error> {
        #[cfg(test)]
        READ_OPERATIONS.set(READ_OPERATIONS.get() + 1);
        use rusqlite::OptionalExtension as _;

        let mut stmt = self
            .conn
            .prepare_cached("SELECT angle FROM rotations WHERE path = ?1")?;
        stmt.query_row([key], |row| {
            let deg: i32 = row.get(0)?;
            Ok(Rotation::from_degrees(deg))
        })
        .optional()
    }

    /// 正規化済みページキーをchunked IN queryで一括取得する。
    pub fn get_many<'a, I>(&self, keys: I) -> std::collections::HashMap<String, Rotation>
    where
        I: IntoIterator<Item = &'a str>,
    {
        use std::collections::{HashMap, HashSet};

        let keys = keys
            .into_iter()
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let mut result = HashMap::new();
        for chunk in keys.chunks(500) {
            #[cfg(test)]
            READ_OPERATIONS.set(READ_OPERATIONS.get() + 1);
            let placeholders = (1..=chunk.len())
                .map(|index| format!("?{index}"))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!("SELECT path, angle FROM rotations WHERE path IN ({placeholders})");
            let Ok(mut stmt) = self.conn.prepare(&sql) else {
                continue;
            };
            let params = chunk
                .iter()
                .map(|key| key as &dyn rusqlite::ToSql)
                .collect::<Vec<_>>();
            let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(params), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    Rotation::from_degrees(row.get::<_, i32>(1)?),
                ))
            }) else {
                continue;
            };
            result.extend(rows.flatten());
        }
        result
    }

    /// 回転角度を設定する。None (0°) の場合はレコードを削除する。
    pub fn set(&self, path: &Path, rotation: Rotation) -> Result<(), rusqlite::Error> {
        let key = normalize_path(path);
        self.set_key(&key, rotation)
    }

    /// 正規化済みのページキーへ回転角度を設定する。
    ///
    /// None (0°) の場合はレコードを削除する。
    pub fn set_key(&self, key: &str, rotation: Rotation) -> Result<(), rusqlite::Error> {
        self.set_key_if_changed(key, rotation).map(|_| ())
    }

    pub(crate) fn set_key_if_changed(
        &self,
        key: &str,
        rotation: Rotation,
    ) -> Result<bool, rusqlite::Error> {
        let rows = if rotation.is_none() {
            use rusqlite::OptionalExtension;
            return self
                .conn
                .query_row(
                    "DELETE FROM rotations WHERE path = ?1 RETURNING angle",
                    [key],
                    |row| row.get::<_, i32>(0),
                )
                .optional()
                .map(|previous| {
                    previous.is_some_and(|angle| !Rotation::from_degrees(angle).is_none())
                });
        } else {
            self.conn.execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, ?2)
                 ON CONFLICT(path) DO UPDATE SET angle = ?2 WHERE rotations.angle != ?2",
                rusqlite::params![key, rotation.degrees()],
            )?
        };
        Ok(rows > 0)
    }

    /// 全レコードを削除 (リセット)
    pub fn clear_all(&self) -> Result<usize, rusqlite::Error> {
        self.conn.execute("DELETE FROM rotations", [])
    }

    /// 登録件数
    pub fn count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM rotations", [], |row| row.get(0))
            .unwrap_or(0)
    }

    /// 回転が保存されているキーを全件返す。
    ///
    /// `set_key(..., Rotation::None)` は行を削除するため、通常は全行が対象だが、
    /// 念のため angle=0 の旧/手動行は除外する。
    pub fn load_rotated_keys(&self) -> std::collections::BTreeMap<String, Rotation> {
        let read = || -> rusqlite::Result<std::collections::BTreeMap<String, Rotation>> {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT path, angle FROM rotations WHERE angle != 0")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    Rotation::from_degrees(row.get(1)?),
                ))
            })?;
            rows.collect()
        };
        match read() {
            Ok(mut rotations) => {
                rotations.retain(|_, angle| !angle.is_none());
                rotations
            }
            Err(error) => {
                crate::logger::log(format!("rotation owner read failed: {error}"));
                Default::default()
            }
        }
    }
}

/// パスを正規化 (小文字化 + バックスラッシュ→スラッシュ)
fn normalize_path(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_owner_updates_angles_and_removes_zero_without_false_changes() {
        use std::collections::BTreeMap;
        let mut owner = BTreeMap::new();
        assert_eq!(
            update_page_rotations(&mut owner, [("book::a".into(), Rotation::Cw90)]),
            ["book::a"]
        );
        assert!(update_page_rotations(&mut owner, [("book::a".into(), Rotation::Cw90)]).is_empty());
        assert_eq!(
            update_page_rotations(&mut owner, [("book::a".into(), Rotation::Cw270)]),
            ["book::a"]
        );
        assert_eq!(owner.get("book::a"), Some(&Rotation::Cw270));
        assert!(
            update_page_rotations(
                &mut owner,
                [
                    ("book::a".into(), Rotation::Cw180),
                    ("book::a".into(), Rotation::Cw270),
                    ("absent".into(), Rotation::None),
                ]
            )
            .is_empty()
        );
        assert_eq!(
            update_page_rotations(&mut owner, [("book::a".into(), Rotation::None)]),
            ["book::a"]
        );
        assert!(owner.is_empty());
    }

    #[test]
    fn rotation_owner_snapshot_only_reports_effective_differences() {
        use std::collections::BTreeMap;
        let mut owner = BTreeMap::from([
            ("same".into(), Rotation::Cw90),
            ("changed".into(), Rotation::Cw180),
            ("removed".into(), Rotation::Cw270),
        ]);
        let replacement = BTreeMap::from([
            ("same".into(), Rotation::Cw90),
            ("changed".into(), Rotation::Cw270),
            ("added".into(), Rotation::Cw180),
            ("zero".into(), Rotation::None),
        ]);
        assert_eq!(
            replace_page_rotations(&mut owner, replacement),
            ["added", "changed", "removed"]
        );
        assert!(!owner.contains_key("zero"));
        let same = owner.clone();
        assert!(replace_page_rotations(&mut owner, same).is_empty());
        assert_eq!(
            owner.page_keys_from("changed".into()).collect::<Vec<_>>(),
            [&"changed".to_owned(), &"same".to_owned()]
        );
    }

    #[test]
    fn load_rotated_keys_keeps_angles_and_ignores_zero_or_invalid_rows() {
        let temp = tempfile::TempDir::new().unwrap();
        let db = RotationDb::open_at(&temp.path().join("rotation.db")).unwrap();
        db.conn
            .execute_batch(
                "INSERT INTO rotations VALUES ('a', 90), ('b', 270), ('zero', 0), ('invalid', 45)",
            )
            .unwrap();
        assert_eq!(
            db.load_rotated_keys(),
            std::collections::BTreeMap::from([
                ("a".into(), Rotation::Cw90),
                ("b".into(), Rotation::Cw270),
            ])
        );
    }

    #[test]
    fn rotation_degrees_roundtrip() {
        for &deg in &[0, 90, 180, 270] {
            assert_eq!(Rotation::from_degrees(deg).degrees(), deg);
        }
    }

    #[test]
    fn rotation_cw_cycle() {
        let mut r = Rotation::None;
        r = r.rotate_cw();
        assert_eq!(r, Rotation::Cw90);
        r = r.rotate_cw();
        assert_eq!(r, Rotation::Cw180);
        r = r.rotate_cw();
        assert_eq!(r, Rotation::Cw270);
        r = r.rotate_cw();
        assert_eq!(r, Rotation::None);
    }

    #[test]
    fn rotation_ccw_cycle() {
        let mut r = Rotation::None;
        r = r.rotate_ccw();
        assert_eq!(r, Rotation::Cw270);
        r = r.rotate_ccw();
        assert_eq!(r, Rotation::Cw180);
        r = r.rotate_ccw();
        assert_eq!(r, Rotation::Cw90);
        r = r.rotate_ccw();
        assert_eq!(r, Rotation::None);
    }

    #[test]
    fn landscape_after_rotation_covers_all_quarter_turns() {
        let cases = [
            (Rotation::None, false, true),
            (Rotation::Cw90, true, false),
            (Rotation::Cw180, false, true),
            (Rotation::Cw270, true, false),
        ];

        for (rotation, portrait_is_landscape, landscape_is_landscape) in cases {
            assert_eq!(
                landscape_after_rotation(600, 900, rotation),
                portrait_is_landscape,
                "portrait source at {} degrees",
                rotation.degrees()
            );
            assert_eq!(
                landscape_after_rotation(900, 600, rotation),
                landscape_is_landscape,
                "landscape source at {} degrees",
                rotation.degrees()
            );
        }
    }

    #[test]
    fn db_set_get_clear() {
        // `RotationDb::open()` は data_dir の test override を読む。この関数は自分で
        // override を張っていなかったので、たまたま生きている他テストのガードへ相乗り
        // していた。そのガードが先に落ちると temp dir ごと消えていて CannotOpen になる
        // (2026-09-01、リリースの test gate で発生)。兄弟の
        // `get_many_returns_only_stored_keys` と同じく、自分の DB ファイルを明示して開く。
        let temp = tempfile::TempDir::new().unwrap();
        let db = RotationDb::open_at(&temp.path().join("rotation.db")).unwrap();
        let p = Path::new("C:/test/image.jpg");

        // 初期状態: 未登録
        assert!(db.get(p).is_none());

        // 設定
        db.set(p, Rotation::Cw90).unwrap();
        assert_eq!(db.get(p), Some(Rotation::Cw90));

        // 上書き
        db.set(p, Rotation::Cw180).unwrap();
        assert_eq!(db.get(p), Some(Rotation::Cw180));

        // None で削除
        db.set(p, Rotation::None).unwrap();
        assert!(db.get(p).is_none());
    }

    #[test]
    fn get_many_returns_only_stored_keys() {
        let temp = tempfile::TempDir::new().unwrap();
        let db = RotationDb::open_at(&temp.path().join("rotation.db")).unwrap();
        db.set_key("a", Rotation::Cw90).unwrap();
        db.set_key("b", Rotation::Cw180).unwrap();
        let values = db.get_many(["a", "missing", "b"]);
        assert_eq!(values.get("a"), Some(&Rotation::Cw90));
        assert_eq!(values.get("b"), Some(&Rotation::Cw180));
        assert!(!values.contains_key("missing"));
    }
}

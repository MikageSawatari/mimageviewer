use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WorkspaceId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ItemId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ImageHash(pub [u8; 32]);

impl fmt::Display for ImageHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for ImageHash {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 64
            || !text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("invalid lowercase SHA-256 hash");
        }
        let mut bytes = [0; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .map_err(|_| "invalid SHA-256 hash")?;
        }
        Ok(Self(bytes))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DisplayState {
    #[default]
    Empty,
    Hidden(WorkspaceId),
    Shown(WorkspaceId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OperationMode {
    #[default]
    Movable,
    ViewOnly,
}

/// Saved physical-pixel placement, never the temporary/current window rectangle.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Placement {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub monitor_device: String,
    pub monitor_work_rect: [i32; 4],
    pub dpi: u32,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            scale: 1.0,
            monitor_device: String::new(),
            monitor_work_rect: [0; 4],
            dpi: 96,
        }
    }
}

impl Placement {
    pub fn is_valid(&self) -> bool {
        self.scale.is_finite() && self.scale > 0.0 && self.dpi > 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum Rotation90 {
    #[default]
    Deg0 = 0,
    Deg90 = 90,
    Deg180 = 180,
    Deg270 = 270,
}

impl TryFrom<i32> for Rotation90 {
    type Error = &'static str;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Deg0),
            90 => Ok(Self::Deg90),
            180 => Ok(Self::Deg180),
            270 => Ok(Self::Deg270),
            _ => Err("invalid quarter-turn rotation"),
        }
    }
}

/// Normalized source-image bounds, before rotation/flips. Positive width/height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NormRect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Default for NormRect {
    fn default() -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        }
    }
}

impl NormRect {
    pub fn is_valid(&self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .iter()
            .all(|n| n.is_finite())
            && self.left >= 0.0
            && self.top >= 0.0
            && self.left < self.right
            && self.top < self.bottom
            && self.right <= 1.0
            && self.bottom <= 1.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ItemView {
    pub rotation: Rotation90,
    pub flip_h: bool,
    pub flip_v: bool,
    pub crop: NormRect,
    pub opacity: f32,
}

impl Default for ItemView {
    fn default() -> Self {
        Self {
            rotation: Rotation90::Deg0,
            flip_h: false,
            flip_v: false,
            crop: NormRect::default(),
            opacity: 1.0,
        }
    }
}

impl ItemView {
    pub fn is_valid(&self) -> bool {
        self.crop.is_valid() && self.opacity.is_finite() && (0.1..=1.0).contains(&self.opacity)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    pub sort_order: i64,
    pub topmost: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ItemRow {
    pub id: ItemId,
    pub workspace_id: WorkspaceId,
    pub image_hash: ImageHash,
    pub image_size: super::geometry::ImageSize,
    pub placement: Placement,
    pub view: ItemView,
    pub z: i64,
    pub memo: String,
    pub marks: Vec<super::marks::Mark>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NewItem {
    pub placement: Placement,
    pub view: ItemView,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImageMeta {
    pub hash: ImageHash,
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
    pub source_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoredImage {
    pub meta: ImageMeta,
    pub webp: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    pub workspaces: Vec<Workspace>,
    pub display_state: DisplayRestore,
    pub operation_mode: OperationMode,
}

/// One resolved selection plus its startup persistence obligation. Only the
/// reducer turns Corrected into SaveDisplay; reading the snapshot never writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DisplayRestore {
    Stored(DisplayState),
    Corrected(DisplayState),
}

impl DisplayRestore {
    pub fn resolved(self) -> DisplayState {
        match self {
            Self::Stored(display) | Self::Corrected(display) => display,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_text_is_canonical_lowercase() {
        let hash = ImageHash([0xab; 32]);
        assert_eq!(hash.to_string().parse::<ImageHash>(), Ok(hash));
        assert!(
            hash.to_string()
                .to_uppercase()
                .parse::<ImageHash>()
                .is_err()
        );
        assert!("é".repeat(32).parse::<ImageHash>().is_err());
    }

    #[test]
    fn normalized_crop_rejects_empty_outside_and_nonfinite_bounds() {
        assert!(NormRect::default().is_valid());
        for rect in [
            NormRect {
                right: 0.0,
                ..NormRect::default()
            },
            NormRect {
                left: -0.1,
                ..NormRect::default()
            },
            NormRect {
                bottom: 1.1,
                ..NormRect::default()
            },
            NormRect {
                top: f64::NAN,
                ..NormRect::default()
            },
        ] {
            assert!(!rect.is_valid());
        }
    }
}

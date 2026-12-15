//! Pure thumbnail-corner overlay layout.
//!
//! This module owns measurement, padding, truncation, and lane placement only. Badge colors,
//! rounding, and painting remain in the individual UI helpers so semantically different badges do
//! not acquire a shared visual style by accident.

use eframe::egui;

pub const TOP_LEFT_OFFSET: f32 = 3.0;
pub const TOP_LEFT_GAP: f32 = 2.0;
pub const TOP_RIGHT_RESERVE: f32 = 28.0;
pub const BOTTOM_LEFT_OFFSET: f32 = 3.0;
pub const BOTTOM_ITEM_GAP: f32 = 4.0;
/// Adopted glyph size, with a 24pt opaque plate.
pub const THUMB_TYPE_ICON_SIZE: f32 = 20.0;
pub const TYPE_ICON_PADDING: f32 = 2.0;
pub const THUMB_TYPE_ICON_PLATE_SIZE: f32 = THUMB_TYPE_ICON_SIZE + TYPE_ICON_PADDING * 2.0;
const TYPE_ICON_OFFSET: f32 = 4.0;
pub const BOOK_RESUME_METER_HEIGHT: f32 = 9.0;
pub const BOOK_RESUME_METER_GAP: f32 = 3.0;

const BOTTOM_RIGHT_OFFSET: f32 = 3.0;
// The normal cell inner rectangle is inset by 4pt. Its meter bottom is 1pt above the
// legacy right badge bottom, so both bottom lanes need the same 13pt reservation.
const CELL_INNER_INSET: f32 = 4.0;
pub const BOOK_RESUME_METER_RESERVE: f32 =
    BOOK_RESUME_METER_HEIGHT + BOOK_RESUME_METER_GAP + CELL_INNER_INSET - BOTTOM_RIGHT_OFFSET;

const FILE_BADGE_SCALE: f32 = 0.70;
const FILE_BADGE_MIN_FONT_SIZE: f32 = 7.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeFontFamily {
    Proportional,
    UserText,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BadgePadding {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl BadgePadding {
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            left: horizontal,
            right: horizontal,
            top: vertical,
            bottom: vertical,
        }
    }

    fn size(self) -> egui::Vec2 {
        egui::vec2(self.left + self.right, self.top + self.bottom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BadgeTextStyle {
    pub font_size: f32,
    pub family: BadgeFontFamily,
    pub padding: BadgePadding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditBadgeKind {
    PageOverride,
    LocalAdjust,
    Mask,
    Conceal,
    Comic,
    Crop,
    Pin,
}

impl EditBadgeKind {
    pub const fn text(self) -> &'static str {
        match self {
            Self::PageOverride => "補",
            Self::LocalAdjust => "レ",
            Self::Mask => "消",
            Self::Conceal => "隠",
            Self::Comic => "文",
            Self::Crop => "切",
            Self::Pin => "📌",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatBadgeKind {
    /// Native ZIP / CBZ container.
    Zip,
    /// PDF document.
    Pdf,
    /// Converted or nested RAR / 7z / LZH family.
    Archive,
    /// Video media marker, independent from the file extension label.
    Video,
    /// Audio media marker for a loaded representative image.
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BottomContainerKind {
    Folder,
    Format(FormatBadgeKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeKind {
    TypeIcon,
    StackCount,
    FilterMatchCount,
    PageCount,
    MediaDuration,
    BookmarkTime,
    BookmarkTitle,
    UpscaledVideo,
    Edit(EditBadgeKind),
    EditOverflow,
    Tag,
    BottomContainer(BottomContainerKind),
    Rating,
    Filename,
}

/// Lower values normally reserve lane space first. When filename width is prioritized, the name
/// owns the bottom lane before its format badge. Values also identify semantic badge priorities.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BadgePriority {
    TypeIcon,
    StackCount,
    BookmarkTime,
    UpscaledVideo,
    EditState,
    Tag,
    BookmarkTitle,
    BottomContainer,
    Filename,
    Rating,
    FilterMatchCount,
    PageCount,
    MediaDuration,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BadgePlacement {
    pub kind: BadgeKind,
    pub priority: BadgePriority,
    pub rect: egui::Rect,
    pub text: String,
    pub style: BadgeTextStyle,
}

impl BadgePlacement {
    pub fn text_pos(&self) -> egui::Pos2 {
        self.rect.min + egui::vec2(self.style.padding.left, self.style.padding.top)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TopLeftOverlayLayout {
    pub bookmark_time: Option<BadgePlacement>,
    pub upscaled_video: Option<BadgePlacement>,
    pub edit_badges: Vec<BadgePlacement>,
    pub tag: Option<BadgePlacement>,
}

impl TopLeftOverlayLayout {
    pub fn lane_bottom(&self) -> Option<f32> {
        self.placements()
            .map(|placement| placement.rect.max.y)
            .reduce(f32::max)
    }

    pub fn placements(&self) -> impl Iterator<Item = &BadgePlacement> {
        self.bookmark_time
            .iter()
            .chain(self.upscaled_video.iter())
            .chain(self.edit_badges.iter())
            .chain(self.tag.iter())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BottomLeftOverlayLayout {
    pub container: Option<BadgePlacement>,
    pub filename: Option<BadgePlacement>,
    pub rating: Option<BadgePlacement>,
}

impl BottomLeftOverlayLayout {
    pub fn placements(&self) -> impl Iterator<Item = &BadgePlacement> {
        self.container
            .iter()
            .chain(self.filename.iter())
            .chain(self.rating.iter())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThumbnailOverlayLayout {
    /// Fixed at the thumbnail frame's upper-left, reserved before every other badge.
    pub type_icon: Option<BadgePlacement>,
    pub bookmark_title: Option<BadgePlacement>,
    /// Shared saved-position slot for every cell while the display setting is on (historical name).
    /// Fixed to the inner bottom; only cells with a valid fraction actually paint a meter.
    pub book_resume_meter: Option<egui::Rect>,
    pub check: Option<egui::Rect>,
    pub stack_count: Option<BadgePlacement>,
    pub top_left: TopLeftOverlayLayout,
    pub bottom_left: BottomLeftOverlayLayout,
    pub filter_match_count: Option<BadgePlacement>,
    pub page_count: Option<BadgePlacement>,
    pub media_duration: Option<BadgePlacement>,
}

impl ThumbnailOverlayLayout {
    pub fn badge_placements(&self) -> impl Iterator<Item = &BadgePlacement> {
        self.type_icon
            .iter()
            .chain(self.stack_count.iter())
            .chain(self.bookmark_title.iter())
            .chain(self.top_left.placements())
            .chain(self.bottom_left.placements())
            .chain(self.filter_match_count.iter())
            .chain(self.page_count.iter())
            .chain(self.media_duration.iter())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditBadgeFlags {
    pub page_override: bool,
    pub local_adjust: bool,
    pub mask: bool,
    pub conceal: bool,
    pub comic: bool,
    pub crop: bool,
    pub pin: bool,
}

impl EditBadgeFlags {
    fn active(self) -> impl Iterator<Item = EditBadgeKind> {
        [
            (self.page_override, EditBadgeKind::PageOverride),
            (self.local_adjust, EditBadgeKind::LocalAdjust),
            (self.mask, EditBadgeKind::Mask),
            (self.conceal, EditBadgeKind::Conceal),
            (self.comic, EditBadgeKind::Comic),
            (self.crop, EditBadgeKind::Crop),
            (self.pin, EditBadgeKind::Pin),
        ]
        .into_iter()
        .filter_map(|(active, kind)| active.then_some(kind))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BottomContainerInput<'a> {
    pub kind: BottomContainerKind,
    pub label: &'a str,
}

#[derive(Clone, Debug)]
pub struct ThumbnailOverlayLayoutInput<'a> {
    /// Reserve the fixed type mark before other overlays when enabled.
    pub show_type_icon: bool,
    pub name_style: ThumbnailNameStyle,
    pub cell: egui::Rect,
    pub inner: egui::Rect,
    /// Shared display setting: reserve the bottom band for every cell, regardless of saved values.
    pub book_resume_meter: bool,
    pub checked: bool,
    pub stack_count: Option<usize>,
    pub filter_match_count: Option<u32>,
    pub page_count: Option<&'a str>,
    pub media_duration: Option<&'a str>,
    pub bookmark_time: Option<&'a str>,
    pub bookmark_title: Option<&'a str>,
    pub upscaled_video: bool,
    pub edit_badges: EditBadgeFlags,
    pub tags: &'a [String],
    pub bottom_container: Option<BottomContainerInput<'a>>,
    pub rating_text: Option<&'a str>,
    pub filename: Option<&'a str>,
    /// Image names enabled by the image-name setting have no legacy placement to preserve.
    /// Always reserve the central bookmark title for them, as for width-prioritized names.
    pub filename_avoids_bookmark_title: bool,
}

/// Per-name multiplier, applied after the existing cell-dependent font calculation.
/// `include_image_names` selects filename content in grid_paint only; the layout itself
/// does not inspect item kinds or use that flag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbnailNameStyle {
    pub font_scale: f32,
    pub max_lines: usize,
    /// Give filenames the full bottom lane and place format badges immediately above them.
    pub prioritize_width: bool,
    pub include_image_names: bool,
}

impl Default for ThumbnailNameStyle {
    fn default() -> Self {
        Self {
            font_scale: 1.0,
            max_lines: 1,
            prioritize_width: false,
            include_image_names: false,
        }
    }
}

impl ThumbnailNameStyle {
    pub fn from_settings(settings: &crate::settings::Settings) -> Self {
        Self {
            font_scale: settings.thumb_name_font_scale_percent as f32 / 100.0,
            max_lines: settings.thumb_name_max_lines as usize,
            prioritize_width: settings.thumb_name_prioritize_width,
            include_image_names: settings.thumb_show_image_names,
        }
    }

    fn apply(self, mut style: BadgeTextStyle) -> BadgeTextStyle {
        style.font_size *= self.font_scale;
        style.padding.left *= self.font_scale;
        style.padding.right *= self.font_scale;
        style.padding.top *= self.font_scale;
        style.padding.bottom *= self.font_scale;
        style
    }
}

pub fn bookmark_time_style() -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: 11.0,
        family: BadgeFontFamily::Proportional,
        // The old badge added (10, 5) to the measured text size and centered the text.
        padding: BadgePadding::symmetric(5.0, 2.5),
    }
}

pub fn upscaled_video_style(inner: egui::Rect) -> BadgeTextStyle {
    let font_size = (inner.height() * 0.10).clamp(10.0, 14.0);
    BadgeTextStyle {
        font_size,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding::symmetric(font_size * 0.45, font_size * 0.22),
    }
}

pub fn edit_badge_style() -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: 11.0,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding {
            left: 4.0,
            right: 4.0,
            top: 5.0,
            bottom: 1.0,
        },
    }
}

pub fn tag_badge_style() -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: 11.0,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding {
            left: 5.0,
            right: 5.0,
            top: 5.0,
            bottom: 1.0,
        },
    }
}

pub fn file_badge_font_size(inner: egui::Rect) -> f32 {
    ((inner.height() * 0.10).clamp(9.0, 16.0) * FILE_BADGE_SCALE).max(FILE_BADGE_MIN_FONT_SIZE)
}

pub fn file_badge_style(inner: egui::Rect) -> BadgeTextStyle {
    let font_size = file_badge_font_size(inner);
    BadgeTextStyle {
        font_size,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding::symmetric(font_size * 0.35, font_size * 0.2),
    }
}

pub fn folder_badge_font_size(inner: egui::Rect) -> f32 {
    let legacy_size = (inner.height() * 0.10).clamp(9.0, 16.0);
    // Folder names are variable-length CJK text, so matching the 70% format badge would make long
    // names unnecessarily hard to read. 85% with an 8.5pt floor keeps glyphs legible, while the
    // 13.5pt cap and tighter dedicated padding remove most of the reported visual imbalance.
    (legacy_size * 0.85).clamp(8.5, 13.5)
}

pub fn folder_badge_style(inner: egui::Rect) -> BadgeTextStyle {
    let font_size = folder_badge_font_size(inner);
    BadgeTextStyle {
        font_size,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding {
            left: font_size * 0.30,
            right: font_size * 0.30,
            top: font_size * 0.12,
            bottom: font_size * 0.12,
        },
    }
}

pub fn rating_badge_style() -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: 12.0,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding {
            left: 5.0,
            right: 5.0,
            top: 5.0,
            bottom: 1.0,
        },
    }
}

pub fn filename_badge_style() -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: 11.0,
        family: BadgeFontFamily::UserText,
        padding: BadgePadding {
            left: 4.0,
            right: 4.0,
            top: 4.0,
            bottom: 1.0,
        },
    }
}

pub fn stack_count_style(inner: egui::Rect) -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: (inner.height() * 0.09).clamp(11.0, 16.0),
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding::symmetric(6.0, 3.0),
    }
}

pub fn filter_match_count_style() -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: 11.0,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding::symmetric(5.0, 2.0),
    }
}

/// Whole-second media length for thumbnail badges. The details column uses the same rounding.
/// Unknown, negative, non-finite, or unrepresentably large lengths do not produce a badge.
pub fn format_media_duration(seconds: f64) -> Option<String> {
    if !seconds.is_finite() || seconds < 0.0 || seconds.round() >= u64::MAX as f64 {
        return None;
    }
    let total = seconds.round() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    Some(if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    })
}

pub fn media_duration_style() -> BadgeTextStyle {
    BadgeTextStyle {
        font_size: 11.0,
        family: BadgeFontFamily::Proportional,
        padding: BadgePadding::symmetric(5.0, 2.0),
    }
}

pub fn check_overlay_rect(cell: egui::Rect) -> egui::Rect {
    let center = egui::pos2(cell.max.x - 16.0, cell.min.y + 16.0);
    egui::Rect::from_center_size(center, egui::vec2(24.0, 24.0))
}

pub fn combine_tags(tags: &[String]) -> String {
    let mut combined = String::new();
    for tag in tags.iter().filter(|tag| tag.starts_with('#')) {
        if !combined.is_empty() {
            combined.push(' ');
        }
        combined.push_str(tag);
    }
    for tag in tags.iter().filter(|tag| !tag.starts_with('#')) {
        if !combined.is_empty() {
            combined.push(' ');
        }
        combined.push_str(tag);
    }
    combined
}

/// Lay out all four cell corners in one pass.
///
/// `measure` is the only connection to font machinery. The function performs no painting and is
/// deterministic for a given rectangle, input, and measurement callback.
pub fn layout_thumbnail_overlays(
    input: ThumbnailOverlayLayoutInput<'_>,
    mut measure: impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
) -> ThumbnailOverlayLayout {
    // Reserve the setting-owned band before placing badges, regardless of whether a saved
    // position will actually paint it. The type slot can narrow its painted portion below.
    let meter = (input.book_resume_meter && input.inner.is_positive()).then(|| {
        egui::Rect::from_min_max(
            egui::pos2(
                input.inner.min.x,
                input.inner.max.y - BOOK_RESUME_METER_HEIGHT,
            ),
            input.inner.max,
        )
    });
    let mut layout = layout_badges(&input, meter, &mut measure);
    let Some(meter) = meter else {
        return layout;
    };
    // Do not shrink or lift the slot for short cells or fitted images. The cell painter clips it;
    // badge layout already reserves the same lower band for cells with and without saved values.
    let meter = if let Some(icon) = &layout.type_icon
        && icon.rect.intersects(meter)
    {
        egui::Rect::from_min_max(egui::pos2(icon.rect.max.x + 1.0, meter.min.y), meter.max)
    } else {
        meter
    };
    layout.book_resume_meter = meter.is_positive().then_some(meter);
    layout
}

fn layout_bookmark_title(
    input: &ThumbnailOverlayLayoutInput<'_>,
    top_left: &TopLeftOverlayLayout,
    reserved: &[egui::Rect],
    measure: &mut impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
) -> Option<BadgePlacement> {
    let title = input.bookmark_title?;
    let style = BadgeTextStyle {
        font_size: 13.0,
        family: BadgeFontFamily::UserText,
        padding: BadgePadding::symmetric(7.0, 4.0),
    };
    let mut bounds = input.cell.shrink(4.0);
    bounds.min.y = top_left.lane_bottom().unwrap_or(input.cell.min.y) + 4.0;
    if !bounds.is_positive() {
        return None;
    }
    // Keep the existing 36-character cap and prefix fitting in each free area, yielding
    // when even the shortest prefix plus ellipsis does not fit.
    let chars: Vec<char> = title.chars().collect();
    let capped = if chars.len() > 36 {
        chars[..35].iter().collect::<String>() + "…"
    } else {
        title.to_owned()
    };
    let mut best = None;
    let mut best_length = 0;
    let mut best_distance = f32::INFINITY;
    // Every candidate is constructed inside the remaining space. Never relocate a title
    // around one obstacle and then check only the cell boundary, overlooking another band.
    for area in unreserved_areas(bounds, reserved) {
        let max_text_width = (input.cell.width() - 28.0).min(area.width() - style.padding.size().x);
        if max_text_width < 8.0 {
            continue;
        }
        let mut text = capped.clone();
        if measure(&text, style).x > max_text_width {
            let chars: Vec<char> = text.chars().collect();
            for take in (1..chars.len()).rev() {
                let candidate = chars[..take].iter().collect::<String>() + "…";
                if measure(&candidate, style).x <= max_text_width {
                    text = candidate;
                    break;
                }
            }
        }
        let size = measure(&text, style);
        let plate_size = size + style.padding.size();
        if size.x > max_text_width || plate_size.y > area.height() {
            continue;
        }
        let half = plate_size * 0.5;
        let min_center = area.min + half;
        // Addition/subtraction at fractional origins can reverse an exact-fit interval by
        // one ulp. Keep clamp's bounds ordered, as in the content-marker fitter below.
        let max_center = (area.max - half).max(min_center);
        let center = input.cell.center().clamp(min_center, max_center);
        let rect = egui::Rect::from_center_size(center, plate_size);
        let length = text.chars().count();
        let distance = center.distance_sq(input.cell.center());
        if length > best_length || (length == best_length && distance < best_distance) {
            best_length = length;
            best_distance = distance;
            best = Some(BadgePlacement {
                kind: BadgeKind::BookmarkTitle,
                priority: BadgePriority::BookmarkTitle,
                text,
                rect,
                style,
            });
        }
    }
    best
}

fn layout_bottom_container(
    input: &ThumbnailOverlayLayoutInput<'_>,
    left_x: f32,
    bottom_y: f32,
    require_containment: bool,
    mut measure: impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
    blocked_by_top: impl Fn(egui::Rect) -> bool,
) -> Option<BadgePlacement> {
    if let Some(container) = input.bottom_container {
        let style = match container.kind {
            BottomContainerKind::Folder => input.name_style.apply(folder_badge_style(input.inner)),
            BottomContainerKind::Format(_) => file_badge_style(input.inner),
        };
        let legacy_width = match container.kind {
            BottomContainerKind::Folder => input.inner.width() * 0.80,
            BottomContainerKind::Format(_) => input.inner.width() - BOTTOM_LEFT_OFFSET * 2.0,
        };
        let max_badge_width = if left_x > input.inner.min.x + BOTTOM_LEFT_OFFSET {
            legacy_width.min(input.inner.max.x - BOTTOM_LEFT_OFFSET - left_x)
        } else {
            legacy_width
        };
        let max_text_width = (max_badge_width - style.padding.left - style.padding.right).max(0.0);
        let is_name = container.kind == BottomContainerKind::Folder;
        let max_lines = if is_name {
            input.name_style.max_lines.clamp(1, 4)
        } else {
            1
        };
        for lines in (1..=max_lines).rev() {
            let Some(text) = fit_name(
                container.label,
                None,
                max_text_width,
                max_lines,
                lines,
                &mut measure,
                style,
            ) else {
                continue;
            };
            let size = measured_badge_size(&text, style, &mut measure);
            let placement = BadgePlacement {
                kind: BadgeKind::BottomContainer(container.kind),
                priority: BadgePriority::BottomContainer,
                rect: egui::Rect::from_min_size(egui::pos2(left_x, bottom_y - size.y), size),
                text,
                style,
            };
            // Upper format badges must fit inside the cell. For the legacy bottom anchor only
            // multi-line trials add containment; the meter keeps its existing containment rule.
            if (!require_containment && lines == 1 || input.cell.contains_rect(placement.rect))
                && !blocked_by_top(placement.rect)
            {
                return Some(placement);
            }
        }
    }

    None
}

/// This fixed reservation depends only on the cell frame, never on content.
pub fn type_icon_slot(cell: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(
        cell.min + egui::Vec2::splat(TYPE_ICON_OFFSET),
        egui::Vec2::splat(THUMB_TYPE_ICON_PLATE_SIZE),
    )
}

/// All maximal empty rectangles, not disjoint tiles: candidates may overlap each other.
/// Every empty rectangle within bounds is contained in at least one candidate. Callers
/// include their required gaps in the reservations and choose a single destination.
fn unreserved_areas(bounds: egui::Rect, reserved: &[egui::Rect]) -> Vec<egui::Rect> {
    if !bounds.is_positive() {
        return Vec::new();
    }
    let mut free = vec![bounds];
    for obstacle in reserved {
        let mut next = Vec::with_capacity(free.len() * 2);
        for area in free {
            let cut = area.intersect(*obstacle);
            if !cut.is_positive() {
                next.push(area);
                continue;
            }
            // Any rectangle avoiding this cut lies wholly above, below, left, or right.
            // Keep each strip's full extent, so a fit can cross another strip's boundary.
            next.extend(
                [
                    egui::Rect::from_min_max(area.min, egui::pos2(area.max.x, cut.min.y)),
                    egui::Rect::from_min_max(egui::pos2(area.min.x, cut.max.y), area.max),
                    egui::Rect::from_min_max(area.min, egui::pos2(cut.min.x, area.max.y)),
                    egui::Rect::from_min_max(egui::pos2(cut.max.x, area.min.y), area.max),
                ]
                .into_iter()
                .filter(|r| r.is_positive()),
            );
        }
        // Contained rectangles (including duplicates) cannot offer another fit. Prune
        // after every reservation to keep the small candidate set maximal and bounded.
        let mut i = 0;
        while i < next.len() {
            if (0..next.len()).any(|j| i != j && next[j].contains_rect(next[i])) {
                next.remove(i);
            } else {
                i += 1;
            }
        }
        free = next;
    }
    free
}

/// Fit an existing mark before painting. No content can move the fixed type slot.
/// The legacy geometry is exact when there is no collision (including setting OFF).
pub(crate) fn fit_content_marker(
    source: egui::Rect,
    cell: egui::Rect,
    protected: &[egui::Rect],
    pixels_per_point: f32,
) -> egui::Rect {
    if !protected.iter().any(|r| r.intersects(source)) {
        return source;
    }
    let reserved: Vec<_> = protected.iter().map(|rect| rect.expand(0.5)).collect();
    let mut free = unreserved_areas(cell.shrink(4.0), &reserved);
    // At the 32pt floor the plate occupies the whole inner area. Keep a secondary
    // mark in the remaining padding rather than hiding it beneath the type plate.
    if free.is_empty() {
        free = unreserved_areas(cell, &reserved);
    }
    let source_center = source.center();
    let mut candidates = Vec::with_capacity(free.len());
    let mut best_scale = 0.0;
    let mut shortest_distance = f32::INFINITY;
    for area in free {
        if !source.is_positive() {
            break;
        }
        let scale = (area.width() / source.width())
            .min(area.height() / source.height())
            .min(1.0);
        let size = (source.size() * scale).min(area.size());
        let half = size * 0.5;
        let center = egui::pos2(
            source_center.x.clamp(
                area.min.x + half.x,
                (area.max.x - half.x).max(area.min.x + half.x),
            ),
            source_center.y.clamp(
                area.min.y + half.y,
                (area.max.y - half.y).max(area.min.y + half.y),
            ),
        );
        let distance = center.distance(source_center);
        if scale > best_scale {
            best_scale = scale;
            shortest_distance = f32::INFINITY;
            candidates.clear();
        }
        if scale == best_scale {
            shortest_distance = shortest_distance.min(distance);
            candidates.push((egui::Rect::from_center_size(center, size), distance));
        }
    }

    // With fixed free areas and scale, moving each source edge by <= 1 physical
    // pixel changes each clamped displacement component by <= 1/ppp points.
    // One candidate's Euclidean distance changes by <= sqrt(2)/ppp; the
    // difference between two distances can therefore change by <= 2*sqrt(2)/ppp.
    // Within that band prefer staying on the original row. Compare every
    // candidate to the GLOBAL shortest distance, not the last winner: pairwise
    // near-ties would be non-transitive and could drift with enumeration order.
    let distance_budget = 2.0 * std::f32::consts::SQRT_2 / pixels_per_point;
    let mut best = egui::Rect::NOTHING;
    let mut best_vertical_move = f32::INFINITY;
    let mut best_distance = f32::INFINITY;
    for (candidate, distance) in candidates {
        if distance > shortest_distance + distance_budget {
            continue;
        }
        let vertical_move = (candidate.center().y - source_center.y).abs();
        if vertical_move < best_vertical_move
            || (vertical_move == best_vertical_move && distance < best_distance)
        {
            best = candidate;
            best_vertical_move = vertical_move;
            best_distance = distance;
        }
    }
    best
}

fn reserved_check_rect(cell: egui::Rect, slot: Option<egui::Rect>) -> egui::Rect {
    let legacy = check_overlay_rect(cell);
    let Some(slot) = slot.filter(|slot| slot.intersects(legacy)) else {
        return legacy;
    };
    // Fit the painted check into the remaining right strip. At the 32pt floor
    // this is 3pt; cell-wide selection/hit behavior does not depend on marker size.
    let available = (cell.max.x - slot.max.x).max(0.0);
    let margin = 4.0_f32.min((available - 4.0).max(0.0));
    let side = 24.0_f32.min((available - margin - 1.0).max(0.0));
    egui::Rect::from_min_size(
        egui::pos2(cell.max.x - margin - side, cell.min.y + 4.0),
        egui::Vec2::splat(side),
    )
}

fn layout_badges(
    input: &ThumbnailOverlayLayoutInput<'_>,
    meter: Option<egui::Rect>,
    mut measure: impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
) -> ThumbnailOverlayLayout {
    // The check state is the fixed-size interaction marker. Reserve its painted circle before
    // measuring any lower-priority badge, including the edit overflow summary.
    let type_icon = input.show_type_icon.then(|| BadgePlacement {
        kind: BadgeKind::TypeIcon,
        priority: BadgePriority::TypeIcon,
        rect: type_icon_slot(input.cell),
        text: String::new(),
        style: filename_badge_style(),
    });
    let slot = type_icon.as_ref().map(|icon| icon.rect);
    let check = input.checked.then(|| reserved_check_rect(input.cell, slot));
    let stack_count = input.stack_count.and_then(|count| {
        let style = stack_count_style(input.inner);
        let available_left = slot.map_or(input.inner.min.x, |slot| slot.max.x + TOP_LEFT_GAP);
        let available =
            input.inner.max.x - 4.0 - available_left - style.padding.left - style.padding.right;
        [format!("{count} 枚"), count.to_string(), "…".to_owned()]
            .into_iter()
            .find(|text| measure(text, style).x <= available)
            .map(|text| {
                let size = measured_badge_size(&text, style, &mut measure);
                let pos = egui::pos2(input.inner.max.x - 4.0 - size.x, input.inner.min.y + 4.0);
                BadgePlacement {
                    kind: BadgeKind::StackCount,
                    priority: BadgePriority::StackCount,
                    rect: egui::Rect::from_min_size(pos, size),
                    text,
                    style,
                }
            })
            .filter(|badge| {
                input.cell.contains_rect(badge.rect)
                    && !check.is_some_and(|rect| rect.intersects(badge.rect))
                    && !slot.is_some_and(|rect| rect.intersects(badge.rect))
            })
    });
    let mut top_left = TopLeftOverlayLayout::default();
    let mut cursor_x = slot.map_or(input.cell.min.x + TOP_LEFT_OFFSET, |rect| {
        rect.max.x + TOP_LEFT_GAP
    });
    let top_y = input.cell.min.y + TOP_LEFT_OFFSET;
    let top_right = check
        .iter()
        .map(|rect| rect.min.x - TOP_LEFT_GAP)
        .chain(
            stack_count
                .iter()
                .map(|badge| badge.rect.min.x - TOP_LEFT_GAP),
        )
        .fold(input.cell.max.x - TOP_LEFT_OFFSET, f32::min);

    if let Some(text) = input.bookmark_time {
        let style = bookmark_time_style();
        let available = top_right - cursor_x - style.padding.left - style.padding.right;
        if let Some(text) = fit_text(text, None, available, &mut measure, style) {
            let placement = natural_placement(
                BadgeKind::BookmarkTime,
                BadgePriority::BookmarkTime,
                &text,
                style,
                egui::pos2(cursor_x, top_y),
                &mut measure,
            );
            cursor_x = placement.rect.max.x + TOP_LEFT_GAP;
            top_left.bookmark_time = Some(placement);
        }
    }

    if input.upscaled_video {
        let style = upscaled_video_style(input.inner);
        let available = top_right - cursor_x - style.padding.left - style.padding.right;
        if let Some(text) = fit_text("UP", None, available, &mut measure, style) {
            let placement = natural_placement(
                BadgeKind::UpscaledVideo,
                BadgePriority::UpscaledVideo,
                &text,
                style,
                egui::pos2(cursor_x, top_y),
                &mut measure,
            );
            cursor_x = placement.rect.max.x + TOP_LEFT_GAP;
            top_left.upscaled_video = Some(placement);
        }
    }

    let active_edits: Vec<_> = input.edit_badges.active().collect();
    for (index, kind) in active_edits.iter().copied().enumerate() {
        let style = edit_badge_style();
        let placement = natural_placement(
            BadgeKind::Edit(kind),
            BadgePriority::EditState,
            kind.text(),
            style,
            egui::pos2(cursor_x, top_y),
            &mut measure,
        );
        let remaining = active_edits.len() - index - 1;
        let summary_fits = if remaining == 0 {
            true
        } else {
            let summary = format!("+{remaining}");
            let summary_width = measured_badge_size(&summary, style, &mut measure).x;
            placement.rect.max.x + TOP_LEFT_GAP + summary_width <= top_right
        };
        if placement.rect.max.x > top_right || !summary_fits {
            break;
        }
        cursor_x = placement.rect.max.x + TOP_LEFT_GAP;
        top_left.edit_badges.push(placement);
    }
    let hidden_edits = active_edits.len() - top_left.edit_badges.len();
    if hidden_edits > 0 {
        let summary = format!("+{hidden_edits}");
        let placement = natural_placement(
            BadgeKind::EditOverflow,
            BadgePriority::EditState,
            &summary,
            edit_badge_style(),
            egui::pos2(cursor_x, top_y),
            &mut measure,
        );
        if placement.rect.max.x <= top_right {
            cursor_x = placement.rect.max.x + TOP_LEFT_GAP;
            top_left.edit_badges.push(placement);
        }
    }

    let combined_tags = combine_tags(input.tags);
    if !combined_tags.is_empty() {
        let style = tag_badge_style();
        let max_text_width = (input.cell.max.x - TOP_RIGHT_RESERVE).min(top_right)
            - cursor_x
            - style.padding.left
            - style.padding.right;
        if max_text_width >= 8.0
            && let Some(text) = fit_text(&combined_tags, None, max_text_width, &mut measure, style)
        {
            top_left.tag = Some(natural_placement(
                BadgeKind::Tag,
                BadgePriority::Tag,
                &text,
                style,
                egui::pos2(cursor_x, top_y),
                &mut measure,
            ));
        }
    }

    let mut bottom_left = BottomLeftOverlayLayout::default();
    let bookmark_title = input.bookmark_title.and_then(|_| {
        let mut reserved: Vec<_> = slot
            .iter()
            .chain(check.iter())
            .copied()
            .chain(stack_count.iter().map(|badge| badge.rect))
            .chain(top_left.placements().map(|badge| badge.rect))
            .map(|rect| rect.expand(TOP_LEFT_GAP))
            .collect();
        if let Some(meter) = meter {
            reserved.push(egui::Rect::from_min_max(
                egui::pos2(input.cell.min.x, meter.min.y - BOOK_RESUME_METER_GAP),
                input.cell.max,
            ));
        }
        layout_bookmark_title(input, &top_left, &reserved, &mut measure)
    });
    // Folder-name badges retain their entire legacy layout. For filenames, an enabled width
    // preference also reserves the existing central title rather than painting through it.
    // New image filenames always reserve it: they have no legacy placement to preserve.
    let prioritize_filename = input.name_style.prioritize_width
        && !input
            .bottom_container
            .is_some_and(|c| c.kind == BottomContainerKind::Folder);
    let avoid_bookmark_title =
        prioritize_filename || input.show_type_icon || input.filename_avoids_bookmark_title;
    let bottom_reserve = if input.book_resume_meter {
        BOOK_RESUME_METER_RESERVE
    } else {
        0.0
    };
    let bottom_y = input.inner.max.y - BOTTOM_LEFT_OFFSET - bottom_reserve;
    let left_x = input.inner.min.x + BOTTOM_LEFT_OFFSET;
    let blocked_by_top = |rect: egui::Rect| {
        ((input.book_resume_meter || slot.is_some()) && !input.cell.contains_rect(rect))
            || slot.is_some_and(|slot| slot.intersects(rect))
            || check.is_some_and(|check| check.intersects(rect))
            || stack_count
                .as_ref()
                .is_some_and(|badge| badge.rect.intersects(rect))
            || top_left
                .placements()
                .any(|badge| badge.rect.intersects(rect))
            || (avoid_bookmark_title
                && bookmark_title
                    .as_ref()
                    .is_some_and(|title| title.rect.intersects(rect)))
    };

    let separate_format = prioritize_filename
        && input
            .bottom_container
            .is_some_and(|container| matches!(container.kind, BottomContainerKind::Format(_)));
    let content_left = left_x;
    if !separate_format {
        bottom_left.container = layout_bottom_container(
            input,
            content_left,
            bottom_y,
            false,
            &mut measure,
            blocked_by_top,
        );
    }

    if let Some(filename) = input.filename {
        let style = input.name_style.apply(filename_badge_style());
        let available_left = bottom_left
            .container
            .as_ref()
            .map_or(content_left, |container| {
                container.rect.max.x + BOTTOM_ITEM_GAP
            });
        let available_right = input.inner.max.x - BOTTOM_LEFT_OFFSET;
        let max_text_width =
            available_right - available_left - style.padding.left - style.padding.right;
        let max_lines = input.name_style.max_lines.clamp(1, 4);
        for lines in (1..=max_lines).rev() {
            if max_text_width < 4.0 {
                break;
            }
            let text = if prioritize_filename && max_lines == 1 {
                fit_filename_width(filename, max_text_width, &mut measure, style)
            } else {
                fit_name(
                    filename,
                    (!prioritize_filename).then_some(18),
                    max_text_width,
                    max_lines,
                    lines,
                    &mut measure,
                    style,
                )
            };
            let Some(text) = text else {
                continue;
            };
            let size = measured_badge_size(&text, style, &mut measure);
            let center_x = (available_left + available_right) * 0.5;
            let placement = BadgePlacement {
                kind: BadgeKind::Filename,
                priority: BadgePriority::Filename,
                rect: egui::Rect::from_min_size(
                    egui::pos2(center_x - size.x * 0.5, bottom_y - size.y),
                    size,
                ),
                text,
                style,
            };
            if (!prioritize_filename && lines == 1 || input.cell.contains_rect(placement.rect))
                && !blocked_by_top(placement.rect)
            {
                bottom_left.filename = Some(placement);
                break;
            }
        }
    }

    if separate_format {
        // The name owns its full lane first. If it cannot be shown, keep the legacy bottom
        // anchor. An upper format badge that cannot fit yields without narrowing the name.
        let anchor = bottom_left
            .filename
            .as_ref()
            .map_or(bottom_y, |filename| filename.rect.min.y - BOTTOM_ITEM_GAP);
        bottom_left.container = layout_bottom_container(
            input,
            left_x,
            anchor,
            bottom_left.filename.is_some(),
            &mut measure,
            blocked_by_top,
        );
    }

    if let Some(rating_text) = input.rating_text {
        let style = rating_badge_style();
        let available = input.inner.max.x - BOTTOM_LEFT_OFFSET - left_x;
        let compact_rating = rating_text
            .chars()
            .filter(|&ch| ch == '★')
            .count()
            .to_string();
        let text = if measured_badge_size(rating_text, style, &mut measure).x <= available {
            Some(rating_text.to_owned())
        } else if compact_rating != "0"
            && measured_badge_size(&compact_rating, style, &mut measure).x <= available
        {
            Some(compact_rating)
        } else {
            None
        };
        if let Some(text) = text {
            let size = measured_badge_size(&text, style, &mut measure);
            // The rating belongs in the corner. It only moves up when something already in the
            // bottom row would sit under it: a container badge is anchored to the same corner and
            // always does, a filename plate is centred and usually does not. Lifting it
            // unconditionally left the stars floating over the picture on a plain video cell.
            let corner = egui::Rect::from_min_size(egui::pos2(left_x, bottom_y - size.y), size);
            let blocked = bottom_left
                .container
                .iter()
                .chain(bottom_left.filename.iter())
                .any(|placement| placement.rect.intersects(corner));
            let rect = if blocked {
                let row_top = bottom_left
                    .container
                    .iter()
                    .chain(bottom_left.filename.iter())
                    .map(|placement| placement.rect.min.y)
                    .reduce(f32::min)
                    .unwrap_or(bottom_y);
                egui::Rect::from_min_size(
                    egui::pos2(left_x, row_top - BOTTOM_ITEM_GAP - size.y),
                    size,
                )
            } else {
                corner
            };
            if rect.min.y >= input.cell.min.y && !blocked_by_top(rect) {
                bottom_left.rating = Some(BadgePlacement {
                    kind: BadgeKind::Rating,
                    priority: BadgePriority::Rating,
                    rect,
                    text,
                    style,
                });
            }
        }
    }

    let mut occupied: Vec<egui::Rect> = slot
        .iter()
        .chain(check.iter())
        .copied()
        .chain(stack_count.iter().map(|badge| badge.rect))
        .chain(top_left.placements().map(|badge| badge.rect))
        .chain(
            bottom_left
                .placements()
                .filter(|badge| badge.kind != BadgeKind::TypeIcon)
                .map(|badge| badge.rect),
        )
        .chain(
            bookmark_title
                .iter()
                .filter(|_| avoid_bookmark_title)
                .map(|title| title.rect),
        )
        .collect();
    let filter_match_count = input
        .filter_match_count
        .filter(|&count| count > 0)
        .and_then(|count| {
            let style = filter_match_count_style();
            let available = input.cell.width() - 6.0 - style.padding.left - style.padding.right;
            let full = if count >= 1000 {
                "999+".to_owned()
            } else {
                count.to_string()
            };
            [full, "…".to_owned()]
                .into_iter()
                .find(|text| measure(text, style).x <= available)
                .and_then(|text| {
                    let size = measured_badge_size(&text, style, &mut measure);
                    let rect = place_bottom_right(input.cell, size, bottom_reserve, &occupied)?;
                    Some(BadgePlacement {
                        kind: BadgeKind::FilterMatchCount,
                        priority: BadgePriority::FilterMatchCount,
                        rect,
                        text,
                        style,
                    })
                })
        });

    // The filter count owns the right corner; page count and length yield to all prior badges.
    occupied.extend(filter_match_count.iter().map(|badge| badge.rect));
    let page_count = input
        .page_count
        .filter(|text| !text.is_empty())
        .and_then(|text| {
            let style = media_duration_style();
            let size = measured_badge_size(text, style, &mut measure);
            let rect = place_bottom_right(input.cell, size, bottom_reserve, &occupied)?;
            Some(BadgePlacement {
                kind: BadgeKind::PageCount,
                priority: BadgePriority::PageCount,
                rect,
                text: text.to_owned(),
                style,
            })
        });
    occupied.extend(page_count.iter().map(|badge| badge.rect));
    let media_duration = input
        .media_duration
        .filter(|text| !text.is_empty())
        .and_then(|text| {
            let style = media_duration_style();
            let size = measured_badge_size(text, style, &mut measure);
            let rect = place_bottom_right(input.cell, size, bottom_reserve, &occupied)?;
            Some(BadgePlacement {
                kind: BadgeKind::MediaDuration,
                priority: BadgePriority::MediaDuration,
                rect,
                text: text.to_owned(),
                style,
            })
        });

    ThumbnailOverlayLayout {
        type_icon,
        bookmark_title,
        book_resume_meter: None,
        check,
        stack_count,
        top_left,
        bottom_left,
        filter_match_count,
        page_count,
        media_duration,
    }
}

/// Keep a badge in the right column, lifting it above occupied rows. When the cell has no
/// free row, the badge yields without moving or hiding any already-reserved content.
fn place_bottom_right(
    cell: egui::Rect,
    size: egui::Vec2,
    bottom_reserve: f32,
    occupied: &[egui::Rect],
) -> Option<egui::Rect> {
    let x = cell.max.x - size.x - BOTTOM_RIGHT_OFFSET;
    let mut y = cell.max.y - size.y - BOTTOM_RIGHT_OFFSET - bottom_reserve;
    let mut rect = egui::Rect::from_min_size(egui::pos2(x, y), size);
    for _ in 0..occupied.len() {
        let Some(blocker) = occupied.iter().find(|other| other.intersects(rect)) else {
            break;
        };
        y = blocker.min.y - BOTTOM_ITEM_GAP - size.y;
        rect = egui::Rect::from_min_size(egui::pos2(x, y), size);
    }
    (cell.contains_rect(rect) && !occupied.iter().any(|other| other.intersects(rect)))
        .then_some(rect)
}

fn natural_placement(
    kind: BadgeKind,
    priority: BadgePriority,
    text: &str,
    style: BadgeTextStyle,
    pos: egui::Pos2,
    measure: &mut impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
) -> BadgePlacement {
    BadgePlacement {
        kind,
        priority,
        rect: egui::Rect::from_min_size(pos, measured_badge_size(text, style, measure)),
        text: text.to_owned(),
        style,
    }
}

fn measured_badge_size(
    text: &str,
    style: BadgeTextStyle,
    measure: &mut impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
) -> egui::Vec2 {
    measure(text, style) + style.padding.size()
}

/// Width-only fitting for the opt-in one-line filename path. Keep font measurements logarithmic
/// in name length; the legacy capped fitting below remains unchanged.
fn fit_filename_width(
    text: &str,
    max_text_width: f32,
    measure: &mut impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
    style: BadgeTextStyle,
) -> Option<String> {
    if max_text_width <= 0.0 || text.is_empty() {
        return None;
    }
    if measure(text, style).x <= max_text_width {
        return Some(text.to_owned());
    }
    if measure("…", style).x > max_text_width {
        return None;
    }
    let boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let mut low = 0;
    let mut high = boundaries.len() - 1;
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let candidate = text[..boundaries[mid]].to_owned() + "…";
        if measure(&candidate, style).x <= max_text_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    Some(text[..boundaries[low]].to_owned() + "…")
}

fn fit_text(
    text: &str,
    soft_char_cap: Option<usize>,
    max_text_width: f32,
    measure: &mut impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
    style: BadgeTextStyle,
) -> Option<String> {
    if max_text_width <= 0.0 || text.is_empty() {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let capped = soft_char_cap
        .filter(|cap| chars.len() > *cap)
        .map(|cap| chars[..cap.saturating_sub(1)].iter().collect::<String>() + "…")
        .unwrap_or_else(|| text.to_owned());
    if measure(&capped, style).x <= max_text_width {
        return Some(capped);
    }

    let capped_chars: Vec<char> = capped.chars().collect();
    for take in (1..capped_chars.len()).rev() {
        let candidate = capped_chars[..take].iter().collect::<String>() + "…";
        if measure(&candidate, style).x <= max_text_width {
            return Some(candidate);
        }
    }
    (measure("…", style).x <= max_text_width).then(|| "…".to_owned())
}

/// A one-line setting deliberately retains the legacy soft cap and fitting algorithm.
/// Multi-line names use at most O(lines * log(chars)) font measurements, including ellipsis.
/// In that path, each source LF consumes a line (including interior empty lines). Trailing LFs
/// are ignored; a name consisting only of LFs is empty. Never measure across a source LF, since
/// no-wrap measurement returns the maximum row width rather than the width of the whole string.
/// `line_budget` can shrink for vertical fit without switching a multi-line setting back to
/// legacy fitting: its last one-line trial must still consume and truncate source newlines.
fn fit_name(
    text: &str,
    soft_char_cap: Option<usize>,
    max_text_width: f32,
    max_lines: usize,
    line_budget: usize,
    measure: &mut impl FnMut(&str, BadgeTextStyle) -> egui::Vec2,
    style: BadgeTextStyle,
) -> Option<String> {
    if max_lines == 1 {
        return fit_text(text, soft_char_cap, max_text_width, measure, style);
    }
    let text = text.trim_end_matches('\n');
    if max_text_width <= 0.0 || text.is_empty() {
        return None;
    }
    let mut remaining = text;
    let mut lines = Vec::with_capacity(line_budget);
    for line in 0..line_budget {
        let (segment, next_line) = remaining
            .split_once('\n')
            .map_or((remaining, None), |(head, tail)| (head, Some(tail)));
        let last = line + 1 == line_budget;
        if (!last || next_line.is_none()) && measure(segment, style).x <= max_text_width {
            lines.push(segment.to_owned());
            if let Some(next_line) = next_line {
                remaining = next_line;
                continue;
            }
            break;
        }
        if last && measure("…", style).x > max_text_width {
            return None;
        }
        let boundaries: Vec<_> = segment
            .char_indices()
            .map(|(i, _)| i)
            .chain([segment.len()])
            .collect();
        let mut low = 0;
        let mut high = boundaries.len() - 1;
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            let mut candidate = segment[..boundaries[mid]].to_owned();
            if last {
                candidate.push('…');
            }
            if measure(&candidate, style).x <= max_text_width {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        if !last && low == 0 {
            return None;
        }
        let mut fitted = segment[..boundaries[low]].to_owned();
        if last {
            fitted.push('…');
        }
        lines.push(fitted);
        remaining = &remaining[boundaries[low]..];
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_filename_reserves_bookmark_title_and_legacy_names_keep_their_placements() {
        let mut legacy_overlap = false;
        let mut right_badge_checked = false;
        for size in [96.0, 120.0, 160.0] {
            let (cell, inner) = square_cell(size);
            let mut input = duration_input(cell, inner);
            input.name_style.font_scale = 2.0;
            input.name_style.max_lines = 3;
            input.filename = Some("長い画像の名前と中央タイトルの重なりを確認する画像.png");
            input.rating_text = Some("★★★");
            input.filter_match_count = Some(42);
            input.page_count = Some("123P");
            let no_title = layout_thumbnail_overlays(input.clone(), measure);
            input.bookmark_title = Some("場面");
            let mut legacy = layout_thumbnail_overlays(input.clone(), measure);
            let title = legacy.bookmark_title.take().expect("bookmark title fits");
            legacy_overlap |= legacy
                .bottom_left
                .filename
                .as_ref()
                .is_some_and(|name| name.rect.intersects(title.rect));
            // A false flag preserves the pre-existing video-name geometry, including its
            // historical lack of a central-title reservation when both settings are OFF.
            assert_eq!(legacy, no_title);

            input.filename_avoids_bookmark_title = true;
            let layout = layout_thumbnail_overlays(input, measure);
            assert_eq!(layout.bookmark_title.as_ref(), Some(&title));
            for badge in layout
                .badge_placements()
                .filter(|badge| badge.kind != BadgeKind::BookmarkTitle)
            {
                assert!(!badge.rect.intersects(title.rect), "{size}: {badge:?}");
            }
            if let Some(name) = &layout.bottom_left.filename {
                assert!(name.text.lines().count() < 3, "{size}: {name:?}");
            }
            right_badge_checked |= layout.filter_match_count.is_some()
                || layout.page_count.is_some()
                || layout.media_duration.is_some();
        }
        assert!(
            legacy_overlap,
            "the fixture exercises the original name overlap"
        );
        assert!(
            right_badge_checked,
            "exercise visible right-side placements"
        );
    }

    #[test]
    fn bookmark_title_fits_across_type_slot_bottom_boundary() {
        let cell = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 68.0));
        let mut input = duration_input(cell, cell.shrink(4.0));
        input.show_type_icon = true;
        input.book_resume_meter = true;
        input.media_duration = None;
        input.bookmark_time = Some("0:07");
        input.bookmark_title = Some("場面");
        let layout = layout_thumbnail_overlays(input, measure);
        let title = layout
            .bookmark_title
            .as_ref()
            .expect("40x24.25pt title fits");
        assert_eq!(title.text, "場面");
        assert_eq!(title.rect.size(), egui::vec2(40.0, 24.25));
        assert!(title.rect.min.y < type_icon_slot(cell).max.y + TOP_LEFT_GAP);
        assert!(title.rect.max.y > type_icon_slot(cell).max.y + TOP_LEFT_GAP);
        assert_pairwise_non_intersecting(layout.badge_placements());
        assert!(!title.rect.intersects(layout.book_resume_meter.unwrap()));
    }

    /// Independent oracle: enumerate every rectangle on a tiny board, then select
    /// the empty ones that cannot grow. No subtraction or strip decomposition.
    fn assert_maximal_empty_rectangles(reserved: &[egui::Rect]) {
        let bounds = egui::Rect::from_min_max(egui::pos2(0.25, 0.5), egui::pos2(3.25, 3.5));
        let mut empty = Vec::new();
        for left in 0..3 {
            for right in left + 1..=3 {
                for top in 0..3 {
                    for bottom in top + 1..=3 {
                        let rect = egui::Rect::from_min_max(
                            bounds.min + egui::vec2(left as f32, top as f32),
                            bounds.min + egui::vec2(right as f32, bottom as f32),
                        );
                        if !reserved.iter().any(|r| r.intersect(rect).is_positive()) {
                            empty.push(rect);
                        }
                    }
                }
            }
        }
        let expected: Vec<_> = empty
            .iter()
            .filter(|r| {
                !empty
                    .iter()
                    .any(|other| other != *r && other.contains_rect(**r))
            })
            .copied()
            .collect();
        let actual = unreserved_areas(bounds, reserved);
        assert_eq!(actual.len(), expected.len(), "reservations={reserved:?}");
        for rect in expected {
            assert!(
                actual.contains(&rect),
                "missing {rect:?}, reservations={reserved:?}"
            );
        }
    }

    #[test]
    fn unreserved_areas_match_exhaustive_maximal_rectangle_oracle() {
        let origin = egui::pos2(0.25, 0.5);
        // All 512 occupied/empty patterns, including holes and narrow passages.
        for mask in 0..512 {
            let reserved: Vec<_> = (0..9)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| {
                    egui::Rect::from_min_size(
                        origin + egui::vec2((i % 3) as f32, (i / 3) as f32),
                        egui::Vec2::splat(1.0),
                    )
                })
                .collect();
            assert_maximal_empty_rectangles(&reserved);
        }
        // Every ordered pair of rectangles, also outside the board: overlapping,
        // nested, duplicate, edge-touching, and fully covering reservations.
        let mut obstacles = Vec::new();
        for left in -1..3 {
            for right in left + 1..=4 {
                for top in -1..3 {
                    for bottom in top + 1..=4 {
                        obstacles.push(egui::Rect::from_min_max(
                            origin + egui::vec2(left as f32, top as f32),
                            origin + egui::vec2(right as f32, bottom as f32),
                        ));
                    }
                }
            }
        }
        for a in &obstacles {
            for b in &obstacles {
                assert_maximal_empty_rectangles(&[*a, *b]);
            }
        }
        assert!(unreserved_areas(egui::Rect::NOTHING, &[]).is_empty());
        assert!(unreserved_areas(egui::Rect::ZERO, &[]).is_empty());
    }

    /// A fixed-size rectangle can slide up/left until it reaches the bounds or
    /// an obstacle's bottom/right edge. Enumerating these anchors proves existence
    /// independently of the maximal-rectangle implementation.
    fn can_place_size(bounds: egui::Rect, reserved: &[egui::Rect], size: egui::Vec2) -> bool {
        std::iter::once(bounds.min.x)
            .chain(reserved.iter().map(|r| r.max.x))
            .any(|x| {
                std::iter::once(bounds.min.y)
                    .chain(reserved.iter().map(|r| r.max.y))
                    .any(|y| {
                        let rect = egui::Rect::from_min_size(egui::pos2(x, y), size);
                        bounds.contains_rect(rect)
                            && !reserved.iter().any(|r| r.intersect(rect).is_positive())
                    })
            })
    }

    #[test]
    fn bookmark_title_never_omits_a_fit_or_intersects_reservations() {
        for width in [48.0, 64.0, 80.0, 100.0, 120.0, 180.0] {
            for height in (48..=100).step_by(2).map(|h| h as f32).chain([59.5, 60.5]) {
                for font_factor in [0.75, 1.0, 1.25, 1.5, 2.0] {
                    for show_icon in [false, true] {
                        for meter_on in [false, true] {
                            for crowded in [false, true] {
                                for text in ["A", "場面", "長いブックマークタイトル"]
                                {
                                    let cell = egui::Rect::from_min_size(
                                        egui::pos2(10.25, 20.5),
                                        egui::vec2(width, height),
                                    );
                                    let mut input = duration_input(cell, cell.shrink(4.0));
                                    input.media_duration = None;
                                    input.show_type_icon = show_icon;
                                    input.book_resume_meter = meter_on;
                                    input.bookmark_time = Some("0:07");
                                    input.bookmark_title = Some(text);
                                    input.checked = crowded;
                                    input.stack_count = crowded.then_some(12);
                                    input.edit_badges.pin = crowded;
                                    let measured = |s: &str, style| measure(s, style) * font_factor;
                                    let layout = layout_thumbnail_overlays(input, measured);
                                    let mut bounds = cell.shrink(4.0);
                                    bounds.min.y =
                                        layout.top_left.lane_bottom().unwrap_or(cell.min.y) + 4.0;
                                    let mut reserved: Vec<_> = layout
                                        .type_icon
                                        .iter()
                                        .map(|b| b.rect)
                                        .chain(layout.check)
                                        .chain(layout.stack_count.iter().map(|b| b.rect))
                                        .chain(layout.top_left.placements().map(|b| b.rect))
                                        .map(|r| r.expand(TOP_LEFT_GAP))
                                        .collect();
                                    if meter_on {
                                        reserved.push(egui::Rect::from_min_max(
                                            egui::pos2(cell.min.x, cell.max.y - 16.0),
                                            cell.max,
                                        ));
                                    }
                                    let style = BadgeTextStyle {
                                        font_size: 13.0,
                                        family: BadgeFontFamily::UserText,
                                        padding: BadgePadding::symmetric(7.0, 4.0),
                                    };
                                    let fits = |s: &str| {
                                        let size = measured(s, style);
                                        // Preserve the existing minimum 8pt text lane,
                                        // even when a small glyph itself is narrower.
                                        size.x <= cell.width() - 28.0
                                            && can_place_size(
                                                bounds,
                                                &reserved,
                                                egui::vec2(size.x.max(8.0), size.y)
                                                    + style.padding.size(),
                                            )
                                    };
                                    let full_fits = fits(text);
                                    let shortest = format!("{}…", text.chars().next().unwrap());
                                    if full_fits || (text.chars().count() > 1 && fits(&shortest)) {
                                        assert!(
                                            layout.bookmark_title.is_some(),
                                            "omitted {text}: {width}x{height}, factor={font_factor}, icon={show_icon}, meter={meter_on}, crowded={crowded}"
                                        );
                                    }
                                    if let Some(title) = &layout.bookmark_title {
                                        if full_fits {
                                            assert_eq!(title.text, text);
                                        }
                                        assert!(bounds.expand(0.0001).contains_rect(title.rect));
                                        assert!(
                                            !reserved
                                                .iter()
                                                .any(|r| r.intersect(title.rect).area() > 0.0001)
                                        );
                                        assert_pairwise_non_intersecting(layout.badge_placements());
                                        assert!(
                                            !layout.check.is_some_and(|r| r.intersects(title.rect))
                                        );
                                        assert!(
                                            !layout
                                                .book_resume_meter
                                                .is_some_and(|r| r.intersects(title.rect))
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn content_marker_keeps_full_size_across_reservation_boundaries() {
        let cell = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 68.0));
        let obstacle = type_icon_slot(cell);
        let source = egui::Rect::from_center_size(egui::pos2(26.0, 26.0), egui::vec2(70.0, 40.0));
        let fitted = fit_content_marker(source, cell, &[obstacle], 1.0);
        assert_eq!(fitted.size(), source.size());
        assert!(cell.shrink(4.0).contains_rect(fitted));
        assert!(!fitted.intersects(obstacle));
    }

    #[test]
    fn content_marker_equal_distance_keeps_original_row() {
        let cell = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(128.0, 96.0));
        let obstacle = type_icon_slot(cell);
        let source = egui::Rect::from_min_size(egui::pos2(11.0, 11.0), egui::vec2(16.0, 15.0));
        // Both full-size moves are 17.5pt: right to x=28.5 or down to y=28.5.
        let expected = egui::Rect::from_min_size(egui::pos2(28.5, 11.0), source.size());
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            assert_eq!(fit_content_marker(source, cell, &[obstacle], ppp), expected);
        }
    }

    #[test]
    fn content_marker_one_physical_pixel_distance_difference_keeps_original_row() {
        let cell = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(128.0, 96.0));
        let obstacle = type_icon_slot(cell);
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            for direction in [-1.0, 1.0] {
                let source = egui::Rect::from_min_size(
                    egui::pos2(11.0, 11.0 + direction / ppp),
                    egui::vec2(16.0, 15.0),
                );
                // The below candidate is one physical pixel nearer or farther
                // than the 17.5pt right move. Neither reverses the row preference.
                let expected = egui::Rect::from_center_size(
                    egui::pos2(36.5, source.center().y),
                    source.size(),
                );
                assert_eq!(
                    fit_content_marker(source, cell, &[obstacle], ppp),
                    expected,
                    "ppp={ppp}, direction={direction}"
                );
            }
        }
    }

    #[test]
    fn content_marker_clearly_shorter_move_wins_over_row_preference() {
        let cell = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(128.0, 96.0));
        let obstacle = type_icon_slot(cell);
        let source = egui::Rect::from_min_size(egui::pos2(8.0, 24.0), egui::vec2(16.0, 15.0));
        // Down is 4.5pt; right is 20.5pt. This is not a pixel-rounding near-tie.
        let expected = egui::Rect::from_min_size(egui::pos2(8.0, 28.5), source.size());
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            assert_eq!(fit_content_marker(source, cell, &[obstacle], ppp), expected);
        }
    }

    #[test]
    fn width_only_filename_measurements_are_logarithmic() {
        for text in ["a".repeat(4096), "長".repeat(4096)] {
            let mut calls = 0;
            let style = filename_badge_style();
            let fitted = fit_filename_width(
                &text,
                100.0,
                &mut |s, style| {
                    calls += 1;
                    measure(s, style)
                },
                style,
            )
            .unwrap();
            assert!(calls <= 16, "{calls} font measurements");
            assert!(fitted.ends_with('…'));
            assert!(measure(&fitted, style).x <= 100.0);
        }
    }

    #[test]
    fn low_media_bookmark_titles_respect_all_reserved_overlays() {
        let tags = tags(&["#タグ", "分類"]);
        let mut visible_titles = 0;
        let mut omitted_titles = 0;
        for kind in [FormatBadgeKind::Video, FormatBadgeKind::Audio] {
            for width in [48.0, 64.0, 100.0, 120.0, 180.0] {
                for height in [48.0, 52.0, 56.0, 59.5, 60.0, 60.5, 64.0, 72.0, 96.0] {
                    for crowded in [false, true] {
                        for prioritize_width in [false, true] {
                            let cell = egui::Rect::from_min_size(
                                egui::pos2(10.25, 20.5),
                                egui::vec2(width, height),
                            );
                            let mut input = duration_input(cell, cell.shrink(4.0));
                            input.show_type_icon = true;
                            input.book_resume_meter = true;
                            input.bookmark_title =
                                Some("長いブックマークタイトル_abcdefghijklmnop");
                            input.bookmark_time = Some("0:07");
                            input.name_style.prioritize_width = prioritize_width;
                            input.bottom_container = Some(BottomContainerInput {
                                kind: BottomContainerKind::Format(kind),
                                label: if kind == FormatBadgeKind::Video {
                                    "VIDEO"
                                } else {
                                    "AUDIO"
                                },
                            });
                            input.filename = Some("bookmark-media-file");
                            if crowded {
                                input.checked = true;
                                input.stack_count = Some(12);
                                input.filter_match_count = Some(42);
                                input.tags = &tags;
                                input.rating_text = Some("★★★★★");
                                input.upscaled_video = true;
                                input.edit_badges.pin = true;
                            }
                            let layout = layout_thumbnail_overlays(input, measure);
                            assert_eq!(
                                layout.type_icon.as_ref().unwrap().rect,
                                type_icon_slot(cell)
                            );
                            assert_placements_inside_cell(&layout, cell);
                            assert_pairwise_non_intersecting(layout.badge_placements());
                            let meter = layout.book_resume_meter.unwrap();
                            for badge in layout.badge_placements() {
                                assert!(
                                    !meter.intersects(badge.rect),
                                    "{width}x{height}: {badge:?}, meter={meter:?}"
                                );
                                assert!(!layout.check.is_some_and(|r| r.intersects(badge.rect)));
                            }
                            if layout.bookmark_title.is_some() {
                                visible_titles += 1;
                            } else {
                                omitted_titles += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(visible_titles > 0);
        assert!(omitted_titles > 0);
    }

    #[test]
    fn low_bookmark_title_uses_free_space_and_yields_only_when_too_short() {
        for width in [64.0, 100.0, 180.0] {
            let cell = egui::Rect::from_min_size(egui::pos2(10.25, 20.5), egui::vec2(width, 60.0));
            for show_type_icon in [false, true] {
                let mut input = duration_input(cell, cell.shrink(4.0));
                input.show_type_icon = show_type_icon;
                input.media_duration = None;
                input.book_resume_meter = true;
                input.bookmark_title = Some(if width == 64.0 {
                    "A"
                } else {
                    "場面のブックマーク"
                });
                let layout = layout_thumbnail_overlays(input.clone(), measure);
                let title = layout
                    .bookmark_title
                    .as_ref()
                    .expect("shorter title still fits");
                assert!(cell.shrink(4.0).contains_rect(title.rect));
                let meter = layout.book_resume_meter.unwrap();
                assert!(title.rect.max.y <= meter.min.y - BOOK_RESUME_METER_GAP);
                assert_pairwise_non_intersecting(layout.badge_placements());
                // Reservations do not consume an unchanged, ample central title position.
                input.book_resume_meter = false;
                if !show_type_icon {
                    let off = layout_thumbnail_overlays(input.clone(), measure);
                    assert_eq!(title.rect, off.bookmark_title.unwrap().rect);
                }
                input.book_resume_meter = true;
                input.bookmark_time = Some("0:07");
                let crowded = layout_thumbnail_overlays(input, measure);
                assert!(crowded.bookmark_title.is_none());
            }
        }
    }

    #[test]
    fn relocated_content_markers_respect_meter_title_check_and_badges_together() {
        for width in [32.0, 48.0, 64.0, 100.0, 180.0] {
            for height in [32.0, 48.0, 59.5, 60.0, 60.5, 64.0, 96.0] {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(10.25, 20.5), egui::vec2(width, height));
                let mut input = duration_input(cell, cell.shrink(4.0));
                input.show_type_icon = true;
                input.book_resume_meter = true;
                input.checked = true;
                input.bookmark_title = Some("場面");
                input.bookmark_time = Some("0:07");
                input.rating_text = Some("★★★★★");
                input.filter_match_count = Some(42);
                let layout = layout_thumbnail_overlays(input, measure);
                let reserved: Vec<_> = layout
                    .badge_placements()
                    .map(|b| b.rect)
                    .chain(layout.check)
                    .chain(layout.book_resume_meter)
                    .collect();
                let source = type_icon_slot(cell).expand(5.0);
                let target = fit_content_marker(source, cell, &reserved, 1.0);
                assert!(target.is_positive());
                assert!(cell.contains_rect(target));
                assert!(
                    !reserved.iter().any(|r| r.intersects(target)),
                    "{width}x{height}: {target:?}"
                );
            }
        }
    }

    #[test]
    fn bookmark_title_preserves_legacy_cap_and_center_without_name_scaling() {
        let (cell, inner) = cell(600.0);
        let mut input = duration_input(cell, inner);
        input.bookmark_title = Some("abcdefghijklmnopqrstuvwxyz0123456789abcdef");
        input.name_style.font_scale = 2.0;
        input.name_style.max_lines = 4;
        let layout = layout_thumbnail_overlays(input, measure);
        let title = layout.bookmark_title.unwrap();
        assert_eq!(title.text, "abcdefghijklmnopqrstuvwxyz012345678…");
        assert_eq!(title.style.font_size, 13.0);
        assert_eq!(title.rect.center(), cell.center());
        assert_eq!(
            title.rect.size(),
            measure(&title.text, title.style) + egui::vec2(14.0, 8.0)
        );
    }

    #[test]
    fn width_priority_reserves_bookmark_title_and_keeps_folder_layout_unchanged() {
        for height in [96.0, 100.0, 112.0, 128.0, 180.0] {
            for width in [100.0, 180.0, 320.0] {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(width, height));
                for reserve in [false, true] {
                    for duration in [None, Some("12:34")] {
                        for rating in [None, Some("★★★★★")] {
                            for max_lines in 1..=4 {
                                let mut input = duration_input(cell, cell.shrink(4.0));
                                input.book_resume_meter = reserve;
                                input.media_duration = duration;
                                input.rating_text = rating;
                                input.bookmark_title = Some(
                                    "長いブックマークタイトルの名前_abcdefghijklmnopqrstuvwxyz",
                                );
                                input.bookmark_time = Some("0:07");
                                input.filename =
                                    Some("long-video-filename_abcdefghijklmnopqrstuvwxyz.mp4");
                                input.bottom_container = Some(BottomContainerInput {
                                    kind: BottomContainerKind::Format(FormatBadgeKind::Video),
                                    label: "VIDEO",
                                });
                                input.name_style.max_lines = max_lines;
                                let off = layout_thumbnail_overlays(input.clone(), measure);
                                input.name_style.prioritize_width = true;
                                let on = layout_thumbnail_overlays(input.clone(), measure);
                                assert_eq!(on.bookmark_title, off.bookmark_title);
                                assert!(on.bookmark_title.is_some());
                                assert_placements_inside_cell(&on, cell);
                                assert_pairwise_non_intersecting(on.badge_placements());
                                for badge in on.badge_placements() {
                                    assert!(
                                        !on.book_resume_meter
                                            .is_some_and(|r| r.intersects(badge.rect))
                                    );
                                }
                                input.bottom_container = Some(BottomContainerInput {
                                    kind: BottomContainerKind::Folder,
                                    label: "長いフォルダ名の表示",
                                });
                                input.filename = None;
                                let folder_on = layout_thumbnail_overlays(input.clone(), measure);
                                input.name_style.prioritize_width = false;
                                assert_eq!(folder_on, layout_thumbnail_overlays(input, measure));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn prioritized_filename_uses_full_width_and_format_stacks_above_it() {
        let (cell, inner) = cell(240.0);
        let name = "abcdefghijklmnopqrstuvwx.zip";
        let mut input = duration_input(cell, inner);
        input.filename = Some(name);
        input.bottom_container = Some(BottomContainerInput {
            kind: BottomContainerKind::Format(FormatBadgeKind::Zip),
            label: "ZIP",
        });
        input.rating_text = Some("★★★★★");
        let off = layout_thumbnail_overlays(input.clone(), measure);
        assert_eq!(
            off.bottom_left.filename.as_ref().unwrap().text,
            "abcdefghijklmnopq…"
        );
        input.name_style.prioritize_width = true;
        let on = layout_thumbnail_overlays(input.clone(), measure);
        let filename = on.bottom_left.filename.as_ref().unwrap();
        let format = on.bottom_left.container.as_ref().unwrap();
        assert_eq!(filename.text, name);
        assert_eq!(filename.rect.center().x, inner.center().x);
        assert_eq!(format.rect.min.x, inner.min.x + BOTTOM_LEFT_OFFSET);
        assert_eq!(format.rect.max.y + BOTTOM_ITEM_GAP, filename.rect.min.y);
        assert_eq!(
            on.bottom_left.rating.as_ref().unwrap().rect.max.y + BOTTOM_ITEM_GAP,
            format.rect.min.y
        );
        // An overlong name uses every available point, rather than the old 18-character cap.
        input.filename = Some("abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz");
        let wide = layout_thumbnail_overlays(input.clone(), measure);
        let name = wide.bottom_left.filename.as_ref().unwrap();
        assert!(name.text.chars().count() > 18);
        let available = inner.width() - BOTTOM_LEFT_OFFSET * 2.0;
        assert!(name.rect.width() <= available);
        assert!(available - name.rect.width() < measure("a", name.style).x);
        input.name_style.prioritize_width = false;
        input.filename = Some("abcdefghijklmnopqrstuvwx.zip");
        assert_eq!(layout_thumbnail_overlays(input, measure), off);
    }

    #[test]
    fn prioritized_format_yields_above_name_and_falls_back_only_without_name() {
        for height in [38.0, 48.0] {
            let cell = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(160.0, height));
            let mut input = duration_input(cell, cell.shrink(4.0));
            input.media_duration = None;
            input.bottom_container = Some(BottomContainerInput {
                kind: BottomContainerKind::Format(FormatBadgeKind::Zip),
                label: "ZIP",
            });
            input.name_style.prioritize_width = true;
            input.filename = Some("abcdefghij.zip");
            if height == 48.0 {
                input.edit_badges.pin = true;
            }
            let on = layout_thumbnail_overlays(input.clone(), measure);
            assert!(on.bottom_left.filename.is_some());
            assert!(on.bottom_left.container.is_none());
            input.filename = None;
            let no_name = layout_thumbnail_overlays(input.clone(), measure);
            input.name_style.prioritize_width = false;
            assert_eq!(no_name, layout_thumbnail_overlays(input.clone(), measure));
            assert!(no_name.bottom_left.container.is_some());
            if height == 38.0 {
                continue;
            }
            // A filename rejected by the upper lane also restores the bottom format anchor.
            input.name_style.prioritize_width = true;
            input.name_style.font_scale = 2.0;
            input.filename = Some("abcdefghij.zip");
            input.edit_badges.pin = true;
            let rejected_name = layout_thumbnail_overlays(input, measure);
            assert!(rejected_name.bottom_left.filename.is_none());
            assert_eq!(
                rejected_name.bottom_left.container,
                no_name.bottom_left.container
            );
        }
    }

    #[test]
    fn prioritized_names_keep_corners_disjoint_and_folder_names_unchanged() {
        let tags = tags(&["#タグ", "分類"]);
        for width in [32.0, 64.0, 100.0, 180.0, 320.0] {
            for height in [48.0, 100.0, 180.0] {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(width, height));
                for font_scale in [1.0, 2.0] {
                    for max_lines in 1..=4 {
                        for kind in [
                            BottomContainerKind::Folder,
                            BottomContainerKind::Format(FormatBadgeKind::Zip),
                            BottomContainerKind::Format(FormatBadgeKind::Pdf),
                            BottomContainerKind::Format(FormatBadgeKind::Archive),
                            BottomContainerKind::Format(FormatBadgeKind::Video),
                            BottomContainerKind::Format(FormatBadgeKind::Audio),
                        ] {
                            for reserve in [false, true] {
                                for checked in [false, true] {
                                    for name in [
                                        "長い日本語のファイル名とフォルダ名を折り返す作品集の一覧",
                                        "abcdefghijklmnopqrstuvwxyz0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ.zip",
                                    ] {
                                        let mut input = duration_input(cell, cell.shrink(4.0));
                                        input.name_style = ThumbnailNameStyle {
                                            font_scale,
                                            max_lines,
                                            prioritize_width: true,
                                            include_image_names: false,
                                        };
                                        input.book_resume_meter = reserve;
                                        input.checked = checked;
                                        input.stack_count = Some(12);
                                        input.filter_match_count = Some(42);
                                        input.tags = &tags;
                                        input.bookmark_time = Some("0:07");
                                        input.upscaled_video = true;
                                        input.edit_badges = EditBadgeFlags {
                                            page_override: true,
                                            crop: true,
                                            pin: true,
                                            ..Default::default()
                                        };
                                        input.rating_text = Some("★★★★★");
                                        input.bottom_container = Some(BottomContainerInput {
                                            kind,
                                            label: if kind == BottomContainerKind::Folder {
                                                name
                                            } else {
                                                "ZIP"
                                            },
                                        });
                                        input.filename =
                                            (kind != BottomContainerKind::Folder).then_some(name);
                                        let on = layout_thumbnail_overlays(input.clone(), measure);
                                        assert_placements_inside_cell(&on, cell);
                                        assert_pairwise_non_intersecting(on.badge_placements());
                                        for badge in on.badge_placements() {
                                            assert!(
                                                !on.check.is_some_and(|r| r.intersects(badge.rect))
                                            );
                                            assert!(
                                                !on.book_resume_meter
                                                    .is_some_and(|r| r.intersects(badge.rect))
                                            );
                                        }
                                        if kind == BottomContainerKind::Folder {
                                            input.name_style.prioritize_width = false;
                                            assert_eq!(
                                                on,
                                                layout_thumbnail_overlays(input, measure)
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn default_names_match_legacy_placements_and_soft_cap() {
        let (cell, inner) = cell(320.0);
        let bottom_y = inner.max.y - BOTTOM_LEFT_OFFSET;
        let left_x = inner.min.x + BOTTOM_LEFT_OFFSET;
        for kind in [
            BottomContainerKind::Folder,
            BottomContainerKind::Format(FormatBadgeKind::Zip),
        ] {
            let mut input = duration_input(cell, inner);
            input.bottom_container = Some(BottomContainerInput {
                kind,
                label: "長いフォルダ名の代表的な表示テスト ZIP",
            });
            input.filename = Some("long-file-name-with-characters.zip");
            let layout = layout_thumbnail_overlays(input.clone(), measure);
            let style = if kind == BottomContainerKind::Folder {
                folder_badge_style(inner)
            } else {
                file_badge_style(inner)
            };
            let width = if kind == BottomContainerKind::Folder {
                inner.width() * 0.8
            } else {
                inner.width() - BOTTOM_LEFT_OFFSET * 2.0
            };
            let text = fit_text(
                input.bottom_container.unwrap().label,
                None,
                width - style.padding.size().x,
                &mut measure,
                style,
            )
            .unwrap();
            let size = measured_badge_size(&text, style, &mut measure);
            let container = BadgePlacement {
                kind: BadgeKind::BottomContainer(kind),
                priority: BadgePriority::BottomContainer,
                rect: egui::Rect::from_min_size(egui::pos2(left_x, bottom_y - size.y), size),
                text,
                style,
            };
            assert_eq!(layout.bottom_left.container.as_ref(), Some(&container));
            let style = filename_badge_style();
            let available_left = container.rect.max.x + BOTTOM_ITEM_GAP;
            let available_right = inner.max.x - BOTTOM_LEFT_OFFSET;
            let text = fit_text(
                input.filename.unwrap(),
                Some(18),
                available_right - available_left - style.padding.size().x,
                &mut measure,
                style,
            )
            .unwrap();
            let size = measured_badge_size(&text, style, &mut measure);
            assert_eq!(
                layout.bottom_left.filename,
                Some(BadgePlacement {
                    kind: BadgeKind::Filename,
                    priority: BadgePriority::Filename,
                    rect: egui::Rect::from_min_size(
                        egui::pos2(
                            (available_left + available_right) * 0.5 - size.x * 0.5,
                            bottom_y - size.y
                        ),
                        size
                    ),
                    text,
                    style,
                })
            );
        }
        assert_eq!(
            fit_name(
                "abcdefghijklmnopqrstuvwxyz",
                Some(18),
                1000.0,
                1,
                1,
                &mut measure,
                filename_badge_style()
            )
            .unwrap(),
            "abcdefghijklmnopq…"
        );
    }

    #[test]
    fn multiline_names_wrap_and_ellipsize_only_the_last_line() {
        for name in [
            "長い日本語のフォルダ名とファイル名を複数行に表示するための十分に長い名前です",
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
            "long filename with spaces and several separate words for wrapping",
        ] {
            for max_lines in 2..=4 {
                let style = filename_badge_style();
                let wrapped = fit_name(
                    name,
                    Some(18),
                    80.0,
                    max_lines,
                    max_lines,
                    &mut measure,
                    style,
                )
                .unwrap();
                let lines: Vec<_> = wrapped.lines().collect();
                assert_eq!(lines.len(), max_lines, "{wrapped}");
                assert!(lines.last().unwrap().ends_with('…'), "{wrapped}");
                assert!(lines.iter().all(|line| measure(line, style).x <= 80.0));
                assert!(
                    lines[..max_lines - 1]
                        .iter()
                        .all(|line| !line.contains('…'))
                );
                // Nothing is discarded between lines, even at spaces/punctuation.
                assert!(name.starts_with(&wrapped.replace('\n', "").trim_end_matches('…')));
            }
        }
        let name = "123456789012345678901234567890";
        let wrapped = fit_name(
            name,
            Some(18),
            110.0,
            3,
            3,
            &mut measure,
            filename_badge_style(),
        )
        .unwrap();
        assert_eq!(wrapped.replace('\n', ""), name);
        assert!(!wrapped.ends_with('…'));
        assert_eq!(
            fit_name(
                "短い名前",
                None,
                110.0,
                4,
                4,
                &mut measure,
                filename_badge_style()
            )
            .as_deref(),
            Some("短い名前")
        );
    }

    #[test]
    fn source_newlines_and_empty_lines_consume_the_multiline_budget() {
        let style = filename_badge_style();
        for (name, expected) in [
            ("A\nB\nC", ["A\nB…", "A\nB\nC", "A\nB\nC"]),
            ("A\n\nB", ["A\n…", "A\n\nB", "A\n\nB"]),
            ("\nA\nB", ["\nA…", "\nA\nB", "\nA\nB"]),
            ("A\n\n\nB", ["A\n…", "A\n\n…", "A\n\n\nB"]),
            ("A\nB\n", ["A\nB", "A\nB", "A\nB"]),
            ("A\n\nB\n\n", ["A\n…", "A\n\nB", "A\n\nB"]),
        ] {
            for (max_lines, expected) in (2..=4).zip(expected) {
                let text = fit_name(
                    name,
                    Some(18),
                    100.0,
                    max_lines,
                    max_lines,
                    &mut measure,
                    style,
                )
                .unwrap();
                assert_eq!(text, expected, "{name:?}, max_lines={max_lines}");
                assert!(text.split('\n').count() <= max_lines);
                assert!(text.split('\n').all(|line| measure(line, style).x <= 100.0));
                assert_eq!(
                    measure(&text, style).y,
                    text.split('\n').count() as f32 * style.font_size * 1.25
                );
            }
        }
        assert_eq!(
            fit_name("\n\n", None, 100.0, 2, 2, &mut measure, style),
            None
        );
    }

    #[test]
    fn source_newlines_and_width_wrapping_share_one_budget_and_one_line_ellipsis() {
        let style = filename_badge_style();
        let width = measure("ABCD", style).x;
        for (max_lines, expected) in [
            (2, "ABCD\nEF…"),
            (3, "ABCD\nEFGH\nIJ…"),
            (4, "ABCD\nEFGH\nIJKL\nMN"),
        ] {
            let text = fit_name(
                "ABCDEFGH\nIJKL\nMN\n",
                None,
                width,
                max_lines,
                max_lines,
                &mut measure,
                style,
            )
            .unwrap();
            assert_eq!(text, expected);
            assert!(text.split('\n').count() <= max_lines);
            assert!(text.split('\n').all(|line| measure(line, style).x <= width));
        }
        // If no character plus the marker fits, the final source line is just the marker.
        assert_eq!(
            fit_name(
                "A\nB\nC",
                None,
                measure("…", style).x,
                2,
                2,
                &mut measure,
                style
            )
            .as_deref(),
            Some("A\n…")
        );
    }

    #[test]
    fn one_line_names_preserve_legacy_source_newline_handling() {
        let style = filename_badge_style();
        for text in ["A\nB\nC", "A\n\nB", "A\nB\n", "\n\n"] {
            for cap in [None, Some(18)] {
                for width in [10.0, 100.0] {
                    assert_eq!(
                        fit_name(text, cap, width, 1, 1, &mut measure, style),
                        fit_text(text, cap, width, &mut measure, style),
                    );
                }
            }
        }
    }

    #[test]
    fn source_newline_names_reduce_lines_for_vertical_space() {
        let name = "A\nB\nC\nD";
        for folder in [false, true] {
            for meter in [false, true] {
                let heights = match (folder, meter) {
                    (false, false) => [100.0, 70.0, 50.0, 40.0],
                    (true, false) => [100.0, 60.0, 45.0, 40.0],
                    (false, true) => [80.0, 60.0, 40.0, 30.0],
                    (true, true) => [80.0, 50.0, 35.0, 30.0],
                };
                for (height, expected_lines) in heights.into_iter().zip([3, 2, 1, 0]) {
                    let cell = egui::Rect::from_min_size(
                        egui::pos2(10.0, 20.0),
                        egui::vec2(180.0, height),
                    );
                    let mut input = duration_input(cell, cell.shrink(4.0));
                    input.media_duration = None;
                    input.name_style.max_lines = 3;
                    input.book_resume_meter = meter;
                    input.bookmark_time = (!meter).then_some("0:07 timestamp");
                    if folder {
                        input.bottom_container = Some(BottomContainerInput {
                            kind: BottomContainerKind::Folder,
                            label: name,
                        });
                    } else {
                        input.filename = Some(name);
                    }
                    let layout = layout_thumbnail_overlays(input, measure);
                    let badge = if folder {
                        layout.bottom_left.container.as_ref()
                    } else {
                        layout.bottom_left.filename.as_ref()
                    };
                    assert_eq!(
                        badge.map_or(0, |b| b.text.split('\n').count()),
                        expected_lines,
                        "folder={folder}, meter={meter}, height={height}: {badge:?}"
                    );
                    if let Some(badge) = badge {
                        assert!(badge.text.ends_with('…'));
                        assert!(cell.contains_rect(badge.rect));
                    }
                    assert_pairwise_non_intersecting(layout.badge_placements());
                }
            }
        }
    }

    #[test]
    fn multiline_setting_keeps_newline_budget_when_falling_back_to_one_line() {
        let cell = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(110.0, 8.0));
        for folder in [false, true] {
            for max_lines in 2..=4 {
                let mut input = duration_input(cell, cell.shrink(4.0));
                input.media_duration = None;
                input.name_style.max_lines = max_lines;
                if folder {
                    input.bottom_container = Some(BottomContainerInput {
                        kind: BottomContainerKind::Folder,
                        label: "A\nB\nC\nD",
                    });
                } else {
                    input.filename = Some("A\nB\nC\nD");
                }
                let layout = layout_thumbnail_overlays(input, measure);
                let badge = if folder {
                    layout.bottom_left.container.as_ref()
                } else {
                    layout.bottom_left.filename.as_ref()
                }
                .unwrap();
                assert_eq!(badge.text, "A…");
                assert!(!cell.contains_rect(badge.rect));
            }
        }
    }

    #[test]
    fn one_line_trials_keep_legacy_placement_even_outside_a_tiny_cell() {
        let cell = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(110.0, 8.0));
        for folder in [false, true] {
            let mut input = duration_input(cell, cell.shrink(4.0));
            input.media_duration = None;
            if folder {
                input.bottom_container = Some(BottomContainerInput {
                    kind: BottomContainerKind::Folder,
                    label: "A",
                });
            } else {
                input.filename = Some("A");
            }
            let legacy = layout_thumbnail_overlays(input.clone(), measure);
            let badge = if folder {
                legacy.bottom_left.container.as_ref()
            } else {
                legacy.bottom_left.filename.as_ref()
            }
            .unwrap();
            assert!(!cell.contains_rect(badge.rect));
            assert_eq!(badge.text, "A");
            // Multi-line trials yield on containment, then the one-line fallback uses exactly
            // the same legacy placement. The meter's pre-existing containment remains active.
            input.name_style.max_lines = 4;
            assert_eq!(layout_thumbnail_overlays(input.clone(), measure), legacy);
            input.book_resume_meter = true;
            assert!(
                layout_thumbnail_overlays(input, measure)
                    .bottom_left
                    .placements()
                    .next()
                    .is_none()
            );
        }
    }

    #[test]
    fn name_scale_changes_only_name_styles_and_padding() {
        let (cell, inner) = cell(600.0);
        for font_scale in [1.25, 1.5, 1.75, 2.0] {
            for kind in [
                BottomContainerKind::Folder,
                BottomContainerKind::Format(FormatBadgeKind::Pdf),
            ] {
                let mut input = duration_input(cell, inner);
                input.bottom_container = Some(BottomContainerInput {
                    kind,
                    label: "name",
                });
                input.filename = Some("file.pdf");
                input.rating_text = Some("★★★★★");
                input.bookmark_time = Some("0:07");
                input.filter_match_count = Some(42);
                let baseline = layout_thumbnail_overlays(input.clone(), measure);
                input.name_style = ThumbnailNameStyle {
                    font_scale,
                    max_lines: 3,
                    prioritize_width: false,
                    include_image_names: false,
                };
                let scaled = layout_thumbnail_overlays(input, measure);
                for (before, after) in baseline.badge_placements().zip(scaled.badge_placements()) {
                    assert_eq!(before.kind, after.kind);
                    if matches!(
                        before.kind,
                        BadgeKind::Filename
                            | BadgeKind::BottomContainer(BottomContainerKind::Folder)
                    ) {
                        let expected = ThumbnailNameStyle {
                            font_scale,
                            max_lines: 3,
                            prioritize_width: false,
                            include_image_names: false,
                        }
                        .apply(before.style);
                        assert_eq!(after.style, expected);
                        assert_eq!(after.style.font_size, before.style.font_size * font_scale);
                        assert_eq!(
                            after.style.padding.left,
                            before.style.padding.left * font_scale
                        );
                        assert_eq!(
                            after.style.padding.right,
                            before.style.padding.right * font_scale
                        );
                        assert_eq!(
                            after.style.padding.top,
                            before.style.padding.top * font_scale
                        );
                        assert_eq!(
                            after.style.padding.bottom,
                            before.style.padding.bottom * font_scale
                        );
                    } else {
                        assert_eq!(after.style, before.style);
                    }
                }
            }
        }
    }

    #[test]
    fn names_reduce_lines_for_cell_top_and_top_badges_or_yield() {
        for folder in [false, true] {
            let name = "とても長い日本語の名前を四行に折り返して上端とバッジとの干渉を確認する";
            let mut last_lines = 0;
            // Smaller cells may retain an out-of-cell one-line placement under the legacy rule;
            // that compatibility case is covered separately above.
            for height in [180.0, 60.0, 40.0, 20.0] {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(110.0, height));
                let mut input = duration_input(cell, cell.shrink(4.0));
                input.name_style = ThumbnailNameStyle {
                    font_scale: 1.5,
                    max_lines: 4,
                    prioritize_width: false,
                    include_image_names: false,
                };
                input.media_duration = None;
                input.bookmark_time = Some("0:07");
                if folder {
                    input.bottom_container = Some(BottomContainerInput {
                        kind: BottomContainerKind::Folder,
                        label: name,
                    });
                } else {
                    input.filename = Some(name);
                }
                let layout = layout_thumbnail_overlays(input, measure);
                let badge = if folder {
                    layout.bottom_left.container.as_ref()
                } else {
                    layout.bottom_left.filename.as_ref()
                };
                let lines = badge.map_or(0, |b| b.text.lines().count());
                if height == 180.0 {
                    assert_eq!(lines, 4);
                } else {
                    assert!(lines <= last_lines);
                }
                if height == 60.0 {
                    assert_eq!(lines, 1);
                }
                if height <= 40.0 {
                    assert_eq!(lines, 0);
                }
                last_lines = lines;
                for badge in layout.bottom_left.placements() {
                    assert!(cell.contains_rect(badge.rect));
                }
                assert_pairwise_non_intersecting(layout.badge_placements());
            }
        }
    }

    #[test]
    fn multiline_names_keep_all_corners_disjoint_for_every_format_and_setting() {
        let tags = tags(&["#タグ", "分類"]);
        for width in [32.0, 64.0, 100.0, 180.0, 320.0] {
            for height in [48.0, 100.0, 180.0] {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(width, height));
                for font_scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                    for max_lines in 1..=4 {
                        for kind in [
                            BottomContainerKind::Folder,
                            BottomContainerKind::Format(FormatBadgeKind::Zip),
                            BottomContainerKind::Format(FormatBadgeKind::Pdf),
                            BottomContainerKind::Format(FormatBadgeKind::Archive),
                            BottomContainerKind::Format(FormatBadgeKind::Video),
                        ] {
                            for reserve in [false, true] {
                                let mut input = duration_input(cell, cell.shrink(4.0));
                                input.name_style = ThumbnailNameStyle {
                                    font_scale,
                                    max_lines,
                                    prioritize_width: false,
                                    include_image_names: false,
                                };
                                input.book_resume_meter = reserve;
                                input.checked = true;
                                input.filter_match_count = Some(42);
                                input.tags = &tags;
                                input.bookmark_time = Some("0:07");
                                input.edit_badges.crop = true;
                                input.rating_text = Some("★★★★★");
                                input.bottom_container = Some(BottomContainerInput {
                                    kind,
                                    label: if kind == BottomContainerKind::Folder {
                                        "長い日本語のフォルダ名を折り返す"
                                    } else {
                                        "ZIP"
                                    },
                                });
                                input.filename = (kind != BottomContainerKind::Folder)
                                    .then_some("長いファイル名_abcdefghijklmnopqrstuvwxyz.pdf");
                                let layout = layout_thumbnail_overlays(input, measure);
                                assert_placements_inside_cell(&layout, cell);
                                assert_pairwise_non_intersecting(layout.badge_placements());
                                for badge in layout.badge_placements() {
                                    assert!(!layout.check.unwrap().intersects(badge.rect));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn multiline_measurement_count_is_logarithmic_in_name_length() {
        let name = "a".repeat(4096);
        let mut calls = 0;
        let wrapped = fit_name(
            &name,
            None,
            100.0,
            4,
            4,
            &mut |text, style| {
                calls += 1;
                measure(text, style)
            },
            filename_badge_style(),
        )
        .unwrap();
        assert!(wrapped.ends_with('…'));
        assert!(calls <= 60, "{calls} measurements");
    }

    #[test]
    fn saved_position_setting_reserves_the_same_slot_for_every_cell_content() {
        let tags = tags(&["#tag", "動画"]);
        for width in [16.0, 32.0, 48.0, 64.0, 100.0, 180.0, 240.0] {
            let (cell, inner) = square_cell(width);
            let expected_meter = egui::Rect::from_min_max(
                egui::pos2(inner.min.x, inner.max.y - BOOK_RESUME_METER_HEIGHT),
                inner.max,
            );
            for duration in [None, Some("0:07"), Some("1:02:03")] {
                for count in [None, Some(42)] {
                    for dense in [false, true] {
                        let mut input = ThumbnailOverlayLayoutInput {
                            show_type_icon: false,
                            tags: if dense { &tags } else { &[] },
                            ..duration_input(cell, inner)
                        };
                        input.book_resume_meter = true;
                        input.media_duration = duration;
                        input.filter_match_count = count;
                        input.filename = Some("scene.mp4");
                        input.checked = dense;
                        input.stack_count = dense.then_some(120);
                        input.bookmark_time = dense.then_some("0:07");
                        input.upscaled_video = dense;
                        input.rating_text = dense.then_some("★★★★★");
                        input.edit_badges = EditBadgeFlags {
                            crop: dense,
                            pin: dense,
                            ..Default::default()
                        };
                        input.bottom_container = dense.then_some(BottomContainerInput {
                            kind: BottomContainerKind::Format(FormatBadgeKind::Video),
                            label: "動画",
                        });
                        // There is deliberately no saved fraction/type input: valid/absent book,
                        // video and audio values all consume exactly the same reserved geometry.
                        let layout = layout_thumbnail_overlays(input, measure);
                        assert_eq!(layout.book_resume_meter, Some(expected_meter));
                        assert_pairwise_non_intersecting(layout.badge_placements());
                        for badge in layout
                            .bottom_left
                            .placements()
                            .chain(layout.filter_match_count.iter())
                            .chain(layout.media_duration.iter())
                        {
                            assert!(cell.contains_rect(badge.rect));
                            assert!(!badge.rect.intersects(expected_meter));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn setting_on_shifts_all_bottom_labels_by_one_common_reservation() {
        let tags = tags(&["#tag"]);
        let (cell, inner) = square_cell(360.0);
        for container in [
            None,
            Some(BottomContainerInput {
                kind: BottomContainerKind::Folder,
                label: "album",
            }),
            Some(BottomContainerInput {
                kind: BottomContainerKind::Format(FormatBadgeKind::Pdf),
                label: "PDF",
            }),
        ] {
            let mut input = ThumbnailOverlayLayoutInput {
                show_type_icon: false,
                tags: &tags,
                ..duration_input(cell, inner)
            };
            input.checked = true;
            input.filter_match_count = Some(123);
            input.bookmark_time = Some("0:07");
            input.upscaled_video = true;
            input.edit_badges.crop = true;
            input.bottom_container = container;
            input.rating_text = Some("★★★★★");
            input.filename = Some("short-name.pdf");
            let baseline = layout_thumbnail_overlays(input.clone(), measure);
            input.book_resume_meter = true;
            let layout = layout_thumbnail_overlays(input.clone(), measure);
            assert_eq!(layout.check, baseline.check);
            assert_eq!(layout.stack_count, baseline.stack_count);
            assert_eq!(layout.top_left, baseline.top_left);
            let bottom = |layout: &ThumbnailOverlayLayout| {
                layout
                    .bottom_left
                    .placements()
                    .chain(layout.filter_match_count.iter())
                    .chain(layout.media_duration.iter())
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let baseline_bottom = bottom(&baseline);
            let shifted_bottom = bottom(&layout);
            assert_eq!(shifted_bottom.len(), baseline_bottom.len());
            for (mut original, shifted) in baseline_bottom.into_iter().zip(shifted_bottom) {
                original.rect = original
                    .rect
                    .translate(egui::vec2(0.0, -BOOK_RESUME_METER_RESERVE));
                assert_eq!(shifted, original);
            }
            // Turning the setting off returns to the unreserved, pre-meter layout.
            input.book_resume_meter = false;
            assert_eq!(layout_thumbnail_overlays(input, measure), baseline);
        }
    }

    #[test]
    fn saved_position_band_has_three_point_clearance_from_bottom_right_labels() {
        let (cell, inner) = square_cell(100.0);
        let mut input = duration_input(cell, inner);
        input.media_duration = None;
        input.filter_match_count = Some(123);
        input.book_resume_meter = true;
        let layout = layout_thumbnail_overlays(input.clone(), measure);
        let meter = layout.book_resume_meter.unwrap();
        let count = layout.filter_match_count.unwrap();
        assert_eq!(meter.min.x, inner.min.x);
        assert_eq!(meter.max, inner.max);
        assert_eq!(meter.height(), BOOK_RESUME_METER_HEIGHT);
        assert_eq!(meter.min.y - count.rect.max.y, BOOK_RESUME_METER_GAP);
        input.filter_match_count = None;
        input.media_duration = Some("0:07");
        let duration = layout_thumbnail_overlays(input, measure)
            .media_duration
            .unwrap();
        assert_eq!(meter.min.y - duration.rect.max.y, BOOK_RESUME_METER_GAP);
    }

    #[test]
    fn left_bottom_labels_share_the_reservation_and_keep_the_legacy_inset() {
        let (cell, inner) = square_cell(240.0);
        let mut input = duration_input(cell, inner);
        input.book_resume_meter = true;
        input.media_duration = None;
        input.bottom_container = Some(BottomContainerInput {
            kind: BottomContainerKind::Folder,
            label: "album",
        });
        input.filename = Some("cover.jpg");
        input.rating_text = Some("★★★★★");
        let layout = layout_thumbnail_overlays(input, measure);
        let meter = layout.book_resume_meter.unwrap();
        for badge in layout.bottom_left.placements() {
            assert!(cell.contains_rect(badge.rect));
            assert!(!badge.rect.intersects(meter));
        }
        for badge in layout
            .bottom_left
            .container
            .iter()
            .chain(layout.bottom_left.filename.iter())
        {
            assert_eq!(meter.min.y - badge.rect.max.y, 7.0);
        }
        assert_pairwise_non_intersecting(layout.badge_placements());
    }

    #[test]
    fn resume_meter_keeps_fixed_thickness_and_bottom_for_short_inner() {
        for height in [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 9.0, 10.0] {
            let cell = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(32.0, height));
            let mut input = duration_input(cell, cell);
            input.book_resume_meter = true;
            let layout = layout_thumbnail_overlays(input, measure);
            if height > 0.0 {
                let meter = layout.book_resume_meter.unwrap();
                assert_eq!(meter.height(), BOOK_RESUME_METER_HEIGHT);
                assert_eq!(meter.max, cell.max);
                assert_eq!(meter.width(), cell.width());
            } else {
                assert!(layout.book_resume_meter.is_none());
            }
            assert!(layout.media_duration.is_none());
        }
    }

    #[test]
    fn saved_position_geometry_uses_logical_points_at_fractional_dpi_origins() {
        for pixels_per_point in [1.0, 1.25, 1.5, 2.0] {
            // Pixel-aligned viewport origins can be fractional logical coordinates. DPI changes
            // the physical band thickness, never the reserved logical thickness or label shift.
            let origin = egui::pos2(21.0 / pixels_per_point, 37.0 / pixels_per_point);
            let cell = egui::Rect::from_min_size(origin, egui::vec2(240.0, 180.0));
            let inner = cell.shrink(CELL_INNER_INSET);
            let mut input = duration_input(cell, inner);
            let off = layout_thumbnail_overlays(input.clone(), measure);
            input.book_resume_meter = true;
            let on = layout_thumbnail_overlays(input, measure);
            let meter = on.book_resume_meter.unwrap();
            let duration = on.media_duration.unwrap();
            let off_duration = off.media_duration.unwrap();
            assert!((meter.height() - 9.0).abs() < 0.0001);
            assert!((meter.width() - inner.width()).abs() < 0.0001);
            assert!((meter.max.y - inner.max.y).abs() < 0.0001);
            assert!((off_duration.rect.max.y - duration.rect.max.y - 13.0).abs() < 0.0001);
            assert!((meter.min.y - duration.rect.max.y - 3.0).abs() < 0.0001);
            assert!((meter.height() * pixels_per_point - 9.0 * pixels_per_point).abs() < 0.0001);
        }
    }

    fn measure(text: &str, style: BadgeTextStyle) -> egui::Vec2 {
        let width = text
            .split('\n')
            .map(|line| {
                line.chars()
                    .map(|ch| {
                        if ch.is_ascii() {
                            style.font_size * 0.58
                        } else {
                            style.font_size
                        }
                    })
                    .sum::<f32>()
            })
            .fold(0.0, f32::max);
        egui::vec2(
            width,
            style.font_size * 1.25 * text.split('\n').count() as f32,
        )
    }

    fn cell(width: f32) -> (egui::Rect, egui::Rect) {
        let cell = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(width, 180.0));
        (cell, cell.shrink(4.0))
    }

    fn square_cell(width: f32) -> (egui::Rect, egui::Rect) {
        let cell = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(width, width));
        (cell, cell.shrink(4.0))
    }

    fn duration_input(cell: egui::Rect, inner: egui::Rect) -> ThumbnailOverlayLayoutInput<'static> {
        ThumbnailOverlayLayoutInput {
            filename_avoids_bookmark_title: false,
            show_type_icon: false,
            cell,
            inner,
            name_style: ThumbnailNameStyle::default(),
            book_resume_meter: false,
            checked: false,
            stack_count: None,
            filter_match_count: None,
            page_count: None,
            media_duration: Some("1:02:03"),
            bookmark_time: None,
            bookmark_title: None,
            upscaled_video: false,
            edit_badges: EditBadgeFlags::default(),
            tags: &[],
            bottom_container: None,
            rating_text: None,
            filename: None,
        }
    }

    #[test]
    fn type_icon_marker_fit_fractional_bounds_do_not_panic() {
        let cell = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(28.0, 100.0));
        let source = egui::Rect::from_min_size(egui::pos2(2.0, 5.0), egui::vec2(32.61314, 20.0));
        let obstacle = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(28.0, 10.0));
        let target = fit_content_marker(source, cell, &[obstacle], 1.0);
        assert!(target.is_positive());
        assert!(cell.contains_rect(target));
        assert!(!target.intersects(obstacle));
    }

    #[test]
    fn type_icon_keeps_its_slot_and_preserves_ample_plain_image_lanes() {
        for width in [32.0, 48.0, 60.0, 74.0, 174.0] {
            for meter in [false, true] {
                let (cell, inner) = square_cell(width);
                let mut input = duration_input(cell, inner);
                input.rating_text = Some("★★★★");
                input.filter_match_count = Some(12);
                input.book_resume_meter = meter;
                let off = layout_thumbnail_overlays(input.clone(), measure);
                input.show_type_icon = true;
                let on = layout_thumbnail_overlays(input, measure);
                assert_eq!(on.type_icon.as_ref().unwrap().rect, type_icon_slot(cell));
                if width >= 174.0 {
                    assert_eq!(on.bottom_left.rating, off.bottom_left.rating);
                    assert_eq!(on.filter_match_count, off.filter_match_count);
                    assert_eq!(on.media_duration, off.media_duration);
                }
                assert_pairwise_non_intersecting(on.badge_placements());
            }
        }
    }

    #[test]
    fn type_icon_bookmark_title_reserves_right_badges_with_width_priority_off_and_folders() {
        for width in [74.0, 120.0, 174.0, 240.0] {
            for prioritize in [false, true] {
                for folder in [false, true] {
                    let cell =
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 120.0));
                    let mut input = duration_input(cell, cell.shrink(4.0));
                    input.show_type_icon = true;
                    input.name_style.prioritize_width = prioritize;
                    input.bookmark_title = Some("場面");
                    input.filter_match_count = Some(99);
                    input.filename = (!folder).then_some("long filename.zip");
                    input.bottom_container = Some(BottomContainerInput {
                        kind: if folder {
                            BottomContainerKind::Folder
                        } else {
                            BottomContainerKind::Format(FormatBadgeKind::Zip)
                        },
                        label: if folder { "folder" } else { "ZIP" },
                    });
                    assert_pairwise_non_intersecting(
                        layout_thumbnail_overlays(input, measure).badge_placements(),
                    );
                }
            }
        }
    }

    #[test]
    fn type_icon_off_preserves_legacy_tiny_folder_width() {
        for width in [32.0, 34.0, 37.0] {
            let (cell, inner) = cell(width);
            let mut input = duration_input(cell, inner);
            input.bottom_container = Some(BottomContainerInput {
                kind: BottomContainerKind::Folder,
                label: "ABCD",
            });
            let style = folder_badge_style(inner);
            let expected = fit_name(
                "ABCD",
                None,
                inner.width() * 0.80 - style.padding.left - style.padding.right,
                1,
                1,
                &mut measure,
                style,
            );
            let layout = layout_thumbnail_overlays(input, measure);
            assert_eq!(layout.bottom_left.container.map(|p| p.text), expected);
        }
    }

    #[test]
    fn type_icon_reserves_shared_lanes_without_intersections() {
        let tags = vec!["旅行".to_owned(), "写真".to_owned()];
        for width in [48.0, 74.0, 120.0, 200.0, 320.0] {
            for height in [64.0, 94.0, 180.0, 240.0] {
                for prioritize in [false, true] {
                    for font_scale in [1.0, 1.5, 2.0] {
                        for max_lines in 1..=4 {
                            for container in [
                                None,
                                Some(BottomContainerInput {
                                    kind: BottomContainerKind::Folder,
                                    label: "長いフォルダの名前を折り返して表示",
                                }),
                                Some(BottomContainerInput {
                                    kind: BottomContainerKind::Format(FormatBadgeKind::Archive),
                                    label: "RAR",
                                }),
                            ] {
                                let cell = egui::Rect::from_min_size(
                                    egui::pos2(10.0, 20.0),
                                    egui::vec2(width, height),
                                );
                                let mut input = duration_input(cell, cell.shrink(4.0));
                                input.show_type_icon = true;
                                input.name_style = ThumbnailNameStyle {
                                    font_scale,
                                    max_lines,
                                    prioritize_width: prioritize,
                                    include_image_names: false,
                                };
                                input.book_resume_meter = true;
                                input.checked = true;
                                input.stack_count = Some(123);
                                input.edit_badges = EditBadgeFlags {
                                    page_override: true,
                                    local_adjust: true,
                                    mask: true,
                                    conceal: true,
                                    comic: true,
                                    crop: true,
                                    pin: true,
                                };
                                input.tags = &tags;
                                input.bottom_container = container;
                                input.filename = (!container
                                    .is_some_and(|c| c.kind == BottomContainerKind::Folder))
                                .then_some("長いファイルの名前を折り返して表示する.rar");
                                input.rating_text = Some("★★★★★");
                                input.filter_match_count = Some(123);
                                let layout = layout_thumbnail_overlays(input, measure);
                                assert_pairwise_non_intersecting(layout.badge_placements());
                                for badge in layout.badge_placements() {
                                    assert!(
                                        cell.contains_rect(badge.rect),
                                        "{width}x{height}: {badge:?}"
                                    );
                                    assert!(
                                        !layout.check.is_some_and(|r| r.intersects(badge.rect))
                                    );
                                    assert!(
                                        !layout.book_resume_meter.unwrap().intersects(badge.rect)
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn type_icon_width_priority_preserves_full_name_and_custom_content() {
        let (cell, inner) = cell(240.0);
        let mut input = duration_input(cell, inner);
        input.filename = Some("a sufficiently long filename to use the full row.rar");
        input.bottom_container = Some(BottomContainerInput {
            kind: BottomContainerKind::Format(FormatBadgeKind::Archive),
            label: "RAR",
        });
        input.name_style.prioritize_width = true;
        let off = layout_thumbnail_overlays(input.clone(), measure);
        input.show_type_icon = true;
        let on = layout_thumbnail_overlays(input.clone(), measure);
        assert_eq!(on.bottom_left.filename, off.bottom_left.filename);
        let name = on.bottom_left.filename.unwrap();
        let icon = on.type_icon.unwrap();
        let format = on.bottom_left.container.unwrap();
        assert!(icon.rect.max.y < name.rect.min.y);
        assert!(!icon.rect.intersects(format.rect));
        assert_eq!(icon.rect, type_icon_slot(cell));
        let obstacle =
            egui::Rect::from_min_max(egui::pos2(inner.min.x, inner.max.y - 60.0), inner.max);
        input.filename = None;
        input.bottom_container = None;
        let layout = layout_thumbnail_overlays(input, measure);
        assert!(layout.type_icon.unwrap().rect.max.y < obstacle.min.y);
    }

    #[test]
    fn media_duration_formats_whole_seconds_and_rejects_invalid_lengths() {
        for (seconds, expected) in [
            (0.0, "0:00"),
            (7.4, "0:07"),
            (7.5, "0:08"),
            (62.0, "1:02"),
            (3599.4, "59:59"),
            (3599.5, "1:00:00"),
            (3723.0, "1:02:03"),
            (360000.0, "100:00:00"),
        ] {
            assert_eq!(format_media_duration(seconds).as_deref(), Some(expected));
        }
        for seconds in [-0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX] {
            assert_eq!(format_media_duration(seconds), None);
        }
    }

    fn page_count_input(
        cell: egui::Rect,
        inner: egui::Rect,
    ) -> ThumbnailOverlayLayoutInput<'static> {
        ThumbnailOverlayLayoutInput {
            page_count: Some("123P"),
            media_duration: None,
            ..duration_input(cell, inner)
        }
    }

    #[test]
    fn page_count_883_uses_bottom_right_and_length_style_without_abbreviation() {
        let (cell, inner) = cell(240.0);
        for text in ["123P", "10000P"] {
            let mut input = page_count_input(cell, inner);
            input.page_count = Some(text);
            let layout = layout_thumbnail_overlays(input, measure);
            let badge = layout.page_count.as_ref().unwrap();
            assert_eq!(badge.kind, BadgeKind::PageCount);
            assert_eq!(badge.text, text);
            assert_eq!(badge.style, media_duration_style());
            assert_eq!(badge.rect.max, cell.max - egui::vec2(3.0, 3.0));
            assert_placements_inside_cell(&layout, cell);
        }
    }

    #[test]
    fn page_count_883_lifts_above_filter_count_and_book_resume_meter() {
        let (cell, inner) = square_cell(100.0);
        for filter in [None, Some(42)] {
            let mut input = page_count_input(cell, inner);
            input.filter_match_count = filter;
            input.book_resume_meter = true;
            let layout = layout_thumbnail_overlays(input, measure);
            let page = layout.page_count.as_ref().unwrap();
            let meter = layout.book_resume_meter.unwrap();
            assert!(page.rect.max.y < meter.min.y);
            if let Some(count) = &layout.filter_match_count {
                assert!(count.priority < page.priority);
                assert!(page.rect.max.y <= count.rect.min.y - BOTTOM_ITEM_GAP);
            }
            assert_pairwise_non_intersecting(layout.badge_placements());
            assert_placements_inside_cell(&layout, cell);
        }
    }

    #[test]
    fn page_count_883_yields_without_changing_existing_badges() {
        for width in [32.0, 100.0, 240.0] {
            let (cell, inner) = square_cell(width);
            let mut input = page_count_input(cell, inner);
            input.checked = true;
            input.filter_match_count = Some(123);
            input.book_resume_meter = true;
            input.filename = Some("book.zip");
            input.bottom_container = Some(BottomContainerInput {
                kind: BottomContainerKind::Format(FormatBadgeKind::Zip),
                label: "ZIP",
            });
            let mut without_page_count = input.clone();
            without_page_count.page_count = None;
            let baseline = layout_thumbnail_overlays(without_page_count, measure);
            let mut layout = layout_thumbnail_overlays(input, measure);
            assert_pairwise_non_intersecting(layout.badge_placements());
            assert_placements_inside_cell(&layout, cell);
            if width == 32.0 {
                assert!(layout.page_count.is_none());
            }
            layout.page_count = None;
            assert_eq!(layout, baseline);
        }
    }

    #[test]
    fn media_duration_uses_bottom_right_and_preserves_hour_text_width() {
        let (cell, inner) = cell(240.0);
        let layout = layout_thumbnail_overlays(duration_input(cell, inner), measure);
        let duration = layout.media_duration.as_ref().unwrap();
        assert_eq!(duration.kind, BadgeKind::MediaDuration);
        assert_eq!(duration.text, "1:02:03");
        assert_eq!(duration.rect.max, cell.max - egui::vec2(3.0, 3.0));
        let measured = measured_badge_size("1:02:03", media_duration_style(), &mut measure);
        assert!((duration.rect.size() - measured).length() < 0.001);
        assert_placements_inside_cell(&layout, cell);
    }

    #[test]
    fn filter_count_keeps_the_corner_while_media_duration_lifts() {
        let (cell, inner) = square_cell(100.0);
        let mut input = duration_input(cell, inner);
        input.filter_match_count = Some(42);
        let layout = layout_thumbnail_overlays(input, measure);
        let count = layout.filter_match_count.as_ref().unwrap();
        let duration = layout.media_duration.as_ref().unwrap();
        assert_eq!(count.rect.max, cell.max - egui::vec2(3.0, 3.0));
        assert!(count.priority < duration.priority);
        assert!(duration.rect.max.y <= count.rect.min.y - BOTTOM_ITEM_GAP);
        assert_pairwise_non_intersecting(layout.badge_placements());
        assert_placements_inside_cell(&layout, cell);
    }

    #[test]
    fn duration_yields_in_small_cells_without_changing_existing_badges() {
        for width in [32.0, 100.0, 240.0] {
            let (cell, inner) = square_cell(width);
            let mut input = duration_input(cell, inner);
            input.checked = true;
            input.filter_match_count = Some(123);
            input.upscaled_video = true;
            input.edit_badges = EditBadgeFlags {
                page_override: true,
                crop: true,
                pin: true,
                ..Default::default()
            };
            input.rating_text = Some("★★★★★");
            input.filename = Some("long-video-name.mp4");
            let mut without_duration = input.clone();
            without_duration.media_duration = None;
            let baseline = layout_thumbnail_overlays(without_duration, measure);
            let mut with_duration = layout_thumbnail_overlays(input, measure);
            assert_placements_inside_cell(&with_duration, cell);
            assert_pairwise_non_intersecting(with_duration.badge_placements());
            if width == 32.0 {
                assert!(with_duration.media_duration.is_none());
            }
            with_duration.media_duration = None;
            assert_eq!(with_duration, baseline);
        }
    }

    fn assert_pairwise_non_intersecting<'a>(
        placements: impl IntoIterator<Item = &'a BadgePlacement>,
    ) {
        let placements: Vec<_> = placements.into_iter().collect();
        for (index, left) in placements.iter().enumerate() {
            for right in placements.iter().skip(index + 1) {
                assert!(!left.rect.intersects(right.rect));
            }
        }
    }

    fn tags(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn assert_placements_inside_cell(layout: &ThumbnailOverlayLayout, cell: egui::Rect) {
        if let Some(check) = layout.check {
            assert!(cell.contains_rect(check), "check escaped cell");
        }
        for placement in layout.badge_placements() {
            assert!(
                cell.contains_rect(placement.rect),
                "{:?} escaped {:?}: {:?}",
                placement.kind,
                cell,
                placement.rect
            );
        }
    }

    #[test]
    fn checked_cell_four_corners_never_overlap_at_32_or_100_points() {
        for width in [32.0, 100.0] {
            let (cell, inner) = square_cell(width);
            let layout = layout_thumbnail_overlays(
                ThumbnailOverlayLayoutInput {
                    filename_avoids_bookmark_title: false,
                    show_type_icon: false,
                    cell,
                    inner,
                    name_style: ThumbnailNameStyle::default(),
                    book_resume_meter: false,
                    checked: true,
                    stack_count: None,
                    filter_match_count: Some(123),
                    page_count: None,
                    media_duration: None,
                    bookmark_time: None,
                    bookmark_title: None,
                    upscaled_video: false,
                    edit_badges: EditBadgeFlags {
                        page_override: true,
                        local_adjust: true,
                        mask: true,
                        conceal: true,
                        comic: true,
                        crop: true,
                        pin: true,
                    },
                    tags: &["#tag".to_owned()],
                    bottom_container: Some(BottomContainerInput {
                        kind: BottomContainerKind::Format(FormatBadgeKind::Pdf),
                        label: "PDF",
                    }),
                    rating_text: Some("📁★★★★★"),
                    filename: Some("long-name.pdf"),
                },
                measure,
            );
            assert_placements_inside_cell(&layout, cell);
            assert!(layout.check.is_some());
            let occupied: Vec<_> = layout
                .check
                .iter()
                .copied()
                .chain(layout.badge_placements().map(|badge| badge.rect))
                .collect();
            for (index, first) in occupied.iter().enumerate() {
                for second in &occupied[index + 1..] {
                    assert!(
                        !first.intersects(*second),
                        "{width}pt: {first:?} overlaps {second:?}"
                    );
                }
            }
            if width == 32.0 {
                assert!(layout.top_left.edit_badges.is_empty());
            } else {
                let summary = layout.top_left.edit_badges.last().unwrap();
                assert_eq!(summary.kind, BadgeKind::EditOverflow);
                assert!(!summary.rect.intersects(layout.check.unwrap()));
            }
        }
    }

    #[test]
    fn stack_count_reserves_right_corner_before_edit_overflow() {
        for width in [32.0, 100.0] {
            let (cell, inner) = square_cell(width);
            let layout = layout_thumbnail_overlays(
                ThumbnailOverlayLayoutInput {
                    filename_avoids_bookmark_title: false,
                    show_type_icon: false,
                    cell,
                    inner,
                    name_style: ThumbnailNameStyle::default(),
                    book_resume_meter: false,
                    checked: false,
                    stack_count: Some(120),
                    filter_match_count: None,
                    page_count: None,
                    media_duration: None,
                    bookmark_time: None,
                    bookmark_title: None,
                    upscaled_video: false,
                    edit_badges: EditBadgeFlags {
                        page_override: true,
                        local_adjust: true,
                        mask: true,
                        conceal: true,
                        comic: true,
                        crop: true,
                        pin: true,
                    },
                    tags: &[],
                    bottom_container: None,
                    rating_text: None,
                    filename: None,
                },
                measure,
            );
            assert_placements_inside_cell(&layout, cell);
            assert_pairwise_non_intersecting(layout.badge_placements());
        }
    }

    #[test]
    fn filter_count_lifts_above_rating_when_both_fit() {
        let (cell, inner) = square_cell(100.0);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: Some(42),
                page_count: None,
                media_duration: None,
                bookmark_time: None,
                bookmark_title: None,
                upscaled_video: false,
                edit_badges: EditBadgeFlags::default(),
                tags: &[],
                bottom_container: None,
                rating_text: Some("📁★★★★★"),
                filename: None,
            },
            measure,
        );
        let rating = layout.bottom_left.rating.as_ref().unwrap();
        let count = layout.filter_match_count.as_ref().unwrap();
        assert_placements_inside_cell(&layout, cell);
        assert!(!rating.rect.intersects(count.rect));
    }

    #[test]
    fn edit_markers_fit_at_minimum_and_twenty_column_cell_widths() {
        for width in [32.0, 100.0] {
            let (cell, inner) = square_cell(width);
            let layout = layout_thumbnail_overlays(
                ThumbnailOverlayLayoutInput {
                    filename_avoids_bookmark_title: false,
                    show_type_icon: false,
                    cell,
                    inner,
                    name_style: ThumbnailNameStyle::default(),
                    book_resume_meter: false,
                    checked: false,
                    stack_count: None,
                    filter_match_count: None,
                    page_count: None,
                    media_duration: None,
                    bookmark_time: None,
                    bookmark_title: None,
                    upscaled_video: false,
                    edit_badges: EditBadgeFlags {
                        page_override: true,
                        local_adjust: true,
                        mask: true,
                        conceal: true,
                        comic: true,
                        crop: true,
                        pin: true,
                    },
                    tags: &[],
                    bottom_container: None,
                    rating_text: None,
                    filename: None,
                },
                measure,
            );
            assert_placements_inside_cell(&layout, cell);
            let summary = layout.top_left.edit_badges.last().unwrap();
            assert_eq!(summary.kind, BadgeKind::EditOverflow);
            let displayed = layout.top_left.edit_badges.len() - 1;
            assert_eq!(summary.text, format!("+{}", 7 - displayed));
            assert_pairwise_non_intersecting(layout.top_left.placements());
        }
    }

    #[test]
    fn dense_overlays_stay_inside_narrow_cells() {
        let tags = tags(&["#長い日本語のタグ"]);
        for width in [32.0, 100.0] {
            let (cell, inner) = square_cell(width);
            let layout = layout_thumbnail_overlays(
                ThumbnailOverlayLayoutInput {
                    filename_avoids_bookmark_title: false,
                    show_type_icon: false,
                    cell,
                    inner,
                    name_style: ThumbnailNameStyle::default(),
                    book_resume_meter: false,
                    checked: false,
                    stack_count: None,
                    filter_match_count: None,
                    page_count: None,
                    media_duration: None,
                    bookmark_time: Some("12:34"),
                    bookmark_title: None,
                    upscaled_video: true,
                    edit_badges: EditBadgeFlags {
                        page_override: true,
                        local_adjust: true,
                        mask: true,
                        conceal: true,
                        comic: true,
                        crop: true,
                        pin: true,
                    },
                    tags: &tags,
                    bottom_container: Some(BottomContainerInput {
                        kind: BottomContainerKind::Format(FormatBadgeKind::Pdf),
                        label: "PDF",
                    }),
                    rating_text: Some("📁★★★★★"),
                    filename: Some("長いファイル名.pdf"),
                },
                measure,
            );
            assert_placements_inside_cell(&layout, cell);
            assert_pairwise_non_intersecting(layout.top_left.placements());
            assert_pairwise_non_intersecting(layout.bottom_left.placements());
            assert_pairwise_non_intersecting(
                layout
                    .top_left
                    .placements()
                    .chain(layout.bottom_left.placements()),
            );
        }
    }

    #[test]
    fn crop_badge_uses_the_existing_edit_lane_before_pin() {
        let kinds = EditBadgeFlags {
            crop: true,
            pin: true,
            ..Default::default()
        }
        .active()
        .collect::<Vec<_>>();

        assert_eq!(kinds, vec![EditBadgeKind::Crop, EditBadgeKind::Pin]);
        assert_eq!(EditBadgeKind::Crop.text(), "切");
    }

    #[test]
    fn lane_rectangles_do_not_intersect() {
        let (cell, inner) = cell(360.0);
        let tags = tags(&["#風景", "旅行"]);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: Some("12:34"),
                bookmark_title: None,
                upscaled_video: true,
                edit_badges: EditBadgeFlags {
                    page_override: true,
                    local_adjust: true,
                    pin: true,
                    ..Default::default()
                },
                tags: &tags,
                bottom_container: Some(BottomContainerInput {
                    kind: BottomContainerKind::Format(FormatBadgeKind::Pdf),
                    label: "PDF",
                }),
                rating_text: Some("📁★★★★★"),
                filename: Some("長い資料ファイル名.pdf"),
            },
            measure,
        );
        assert_pairwise_non_intersecting(layout.top_left.placements());
        assert_pairwise_non_intersecting(layout.bottom_left.placements());
    }

    #[test]
    fn top_left_reservation_order_is_time_up_edit_then_tag() {
        let (cell, inner) = cell(360.0);
        let tags = tags(&["#tag"]);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: Some("0:07"),
                bookmark_title: None,
                upscaled_video: true,
                edit_badges: EditBadgeFlags {
                    page_override: true,
                    pin: true,
                    ..Default::default()
                },
                tags: &tags,
                bottom_container: None,
                rating_text: None,
                filename: None,
            },
            measure,
        );
        let placements: Vec<_> = layout.top_left.placements().collect();
        assert_eq!(
            placements.iter().map(|p| p.priority).collect::<Vec<_>>(),
            vec![
                BadgePriority::BookmarkTime,
                BadgePriority::UpscaledVideo,
                BadgePriority::EditState,
                BadgePriority::EditState,
                BadgePriority::Tag,
            ]
        );
        assert!(
            placements
                .windows(2)
                .all(|pair| pair[0].rect.max.x < pair[1].rect.min.x)
        );
    }

    #[test]
    fn narrow_cell_omits_tag_but_keeps_reserved_badges() {
        let (cell, inner) = cell(125.0);
        let tags = tags(&["#very-long-tag"]);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: Some("12:34"),
                bookmark_title: None,
                upscaled_video: true,
                edit_badges: EditBadgeFlags {
                    page_override: true,
                    pin: true,
                    ..Default::default()
                },
                tags: &tags,
                bottom_container: None,
                rating_text: None,
                filename: None,
            },
            measure,
        );
        assert!(layout.top_left.bookmark_time.is_some());
        assert!(layout.top_left.upscaled_video.is_some());
        assert_eq!(layout.top_left.edit_badges.len(), 2);
        assert!(layout.top_left.tag.is_none());
    }

    #[test]
    fn up_edit_pin_and_tag_are_simultaneously_non_overlapping() {
        let (cell, inner) = cell(300.0);
        let tags = tags(&["#同時表示"]);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: None,
                bookmark_title: None,
                upscaled_video: true,
                edit_badges: EditBadgeFlags {
                    page_override: true,
                    local_adjust: true,
                    mask: true,
                    conceal: true,
                    comic: true,
                    crop: true,
                    pin: true,
                },
                tags: &tags,
                bottom_container: None,
                rating_text: None,
                filename: None,
            },
            measure,
        );
        assert!(layout.top_left.tag.is_some());
        assert_pairwise_non_intersecting(layout.top_left.placements());
    }

    /// A plain video cell has no container badge, and its filename plate is centred, so the
    /// rating stays in the corner where it has always been. Lifting it there left the stars
    /// floating in the middle of the picture (reported on the build of 2026-07-31).
    #[test]
    fn rating_stays_in_the_corner_when_only_a_centred_filename_shares_the_row() {
        let (cell_rect, inner) = cell(240.0);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell: cell_rect,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: None,
                bookmark_title: None,
                upscaled_video: false,
                edit_badges: EditBadgeFlags::default(),
                tags: &[],
                bottom_container: None,
                rating_text: Some("★★★"),
                filename: Some("clip.mp4"),
            },
            measure,
        );

        let rating = layout.bottom_left.rating.as_ref().unwrap();
        let filename = layout.bottom_left.filename.as_ref().unwrap();
        assert!(!rating.rect.intersects(filename.rect));
        assert!(
            (rating.rect.max.y - filename.rect.max.y).abs() < f32::EPSILON,
            "the rating should share the bottom row with the plate, not sit above it"
        );
    }

    /// A container badge is anchored to the same corner, so the rating has to move up - this is
    /// the "the folder name overlaps the stars" report the lift exists for.
    #[test]
    fn rating_lifts_above_a_container_badge_in_the_same_corner() {
        let (cell_rect, inner) = cell(240.0);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell: cell_rect,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: None,
                bookmark_title: None,
                upscaled_video: false,
                edit_badges: EditBadgeFlags::default(),
                tags: &[],
                bottom_container: Some(BottomContainerInput {
                    kind: BottomContainerKind::Folder,
                    label: "album",
                }),
                rating_text: Some("📁★★★"),
                filename: None,
            },
            measure,
        );

        let rating = layout.bottom_left.rating.as_ref().unwrap();
        let container = layout.bottom_left.container.as_ref().unwrap();
        assert!(!rating.rect.intersects(container.rect));
        assert!(rating.rect.max.y <= container.rect.min.y);
    }

    /// A filename long enough to reach the corner pushes the rating up as well - the rule is
    /// "something is actually under it", not "which kind of badge it is".
    #[test]
    fn rating_lifts_when_a_wide_filename_reaches_the_corner() {
        let (cell_rect, inner) = cell(240.0);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell: cell_rect,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: None,
                bookmark_title: None,
                upscaled_video: false,
                edit_badges: EditBadgeFlags::default(),
                tags: &[],
                bottom_container: None,
                rating_text: Some("★★★★★"),
                filename: Some("非常に長い日本語のファイル名がここに入ります.mp4"),
            },
            measure,
        );

        let rating = layout.bottom_left.rating.as_ref().unwrap();
        let filename = layout.bottom_left.filename.as_ref().unwrap();
        assert!(
            filename.rect.min.x <= rating.rect.max.x,
            "設定した前提が崩れている"
        );
        assert!(!rating.rect.intersects(filename.rect));
        assert!(rating.rect.max.y <= filename.rect.min.y);
    }

    #[test]
    fn long_cjk_tag_and_long_folder_with_rating_stay_in_their_lanes() {
        let (cell, inner) = cell(240.0);
        let tags = tags(&["#非常に長い日本語タグ名がここに入ります"]);
        let layout = layout_thumbnail_overlays(
            ThumbnailOverlayLayoutInput {
                filename_avoids_bookmark_title: false,
                show_type_icon: false,
                cell,
                inner,
                name_style: ThumbnailNameStyle::default(),
                book_resume_meter: false,
                checked: false,
                stack_count: None,
                filter_match_count: None,
                page_count: None,
                media_duration: None,
                bookmark_time: None,
                bookmark_title: None,
                upscaled_video: false,
                edit_badges: EditBadgeFlags {
                    page_override: true,
                    pin: true,
                    ..Default::default()
                },
                tags: &tags,
                bottom_container: Some(BottomContainerInput {
                    kind: BottomContainerKind::Folder,
                    label: "とても長い日本語のフォルダー名で可読性を確認する",
                }),
                rating_text: Some("📁★★★★★"),
                filename: None,
            },
            measure,
        );
        let tag = layout.top_left.tag.as_ref().expect("CJK-tag");
        assert!(tag.text.ends_with('…'));
        let folder = layout.bottom_left.container.as_ref().expect("folder");
        let rating = layout.bottom_left.rating.as_ref().expect("rating");
        assert!(folder.text.ends_with('…'));
        assert!(folder.rect.width() <= inner.width() * 0.80 + f32::EPSILON);
        assert!(!folder.rect.intersects(rating.rect));
        assert!(folder.rect.max.x <= inner.max.x);
    }
}

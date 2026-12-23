//! Grid cell painting helpers for the main thumbnail/details view.

use eframe::egui;

use super::thumbnail_standin::ThumbnailDisplayImage;
use super::{draw_rotated_image_uv_ex, drive_display_label, is_miv_upscaled_derivative};
use crate::grid_item::{GridItem, ThumbnailState};
use crate::settings::{AudioThumbnailIndicator, VideoThumbnailIndicator};
use crate::thumb_overlay_layout::{
    BottomContainerInput, BottomContainerKind, EditBadgeFlags, FormatBadgeKind,
    ThumbnailOverlayLayout, ThumbnailOverlayLayoutInput, layout_thumbnail_overlays,
};

const VIDEO_THUMBNAIL_BADGE_LABEL: &str = "動画";

/// サムネイルテクスチャをアスペクト保持で中央配置して描画する（回転対応）。
fn draw_thumb_texture(
    painter: &egui::Painter,
    inner: egui::Rect,
    tex: &egui::TextureHandle,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
) -> egui::Rect {
    draw_thumb_view(
        painter,
        inner,
        tex,
        thumb.tile_view_for_texture(tex, rotation),
        rotation,
    )
}

fn draw_thumb_view(
    painter: &egui::Painter,
    inner: egui::Rect,
    tex: &egui::TextureHandle,
    view: crate::cover_auto_material::AutoCropView,
    rotation: crate::rotation_db::Rotation,
) -> egui::Rect {
    let display_size = view.displayed_size;
    let scale = (inner.width() / display_size.x).min(inner.height() / display_size.y);
    let img_rect = egui::Rect::from_center_size(inner.center(), display_size * scale);

    // 透過画像の背景はフルスクリーンと同じ黒に揃える (v0.7.0 フィードバック反映)。
    // セル全体ではなく img_rect (実際に画像が描かれる領域) だけを塗るので、
    // フォルダラベルや letterbox の白背景は維持される。
    painter.rect_filled(img_rect, 0.0, egui::Color32::BLACK);

    if rotation.is_none() {
        painter.image(tex.id(), img_rect, view.uv, egui::Color32::WHITE);
    } else {
        // 回転したテクスチャを Mesh で描画
        draw_rotated_image_uv_ex(
            painter,
            tex.id(),
            img_rect,
            view.uv,
            rotation,
            0.0,
            img_rect.center(),
        );
    }
    img_rect
}

/// 画像系アイテム (Image / ZipImage) のサムネイル状態に応じた描画。
fn paint_marker_shapes(
    painter: &egui::Painter,
    shapes: impl IntoIterator<Item = egui::Shape>,
    cell: egui::Rect,
    protected: &[egui::Rect],
) -> egui::Rect {
    let mut shapes: Vec<_> = shapes.into_iter().collect();
    let source = shapes.iter().fold(egui::Rect::NOTHING, |rect, shape| {
        rect.union(shape.visual_bounding_rect())
    });
    let target = crate::thumb_overlay_layout::fit_content_marker(
        source,
        cell,
        protected,
        painter.ctx().pixels_per_point(),
    );
    if target != source && source.is_positive() && target.is_positive() {
        let scale = target.width() / source.width();
        let transform = egui::emath::TSTransform {
            scaling: scale,
            translation: target.center().to_vec2() - source.center().to_vec2() * scale,
        };
        for shape in &mut shapes {
            shape.transform(transform);
        }
    }
    if target.is_positive() {
        painter.extend(shapes);
    }
    target
}

#[allow(clippy::too_many_arguments)]
fn paint_primary_caption(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: impl Into<String>,
    font: egui::FontId,
    color: egui::Color32,
    protected: &[egui::Rect],
    cell: egui::Rect,
) -> egui::Rect {
    let galley = painter.layout_no_wrap(text.into(), font, color);
    let origin = anchor.anchor_size(pos, galley.size()).min;
    paint_marker_shapes(
        painter,
        [egui::Shape::galley(origin, galley, color)],
        cell,
        protected,
    )
}

fn draw_thumb(
    painter: &egui::Painter,
    inner: egui::Rect,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    dark: bool,
    adjusted_tex: Option<&egui::TextureHandle>,
    record: &mut impl FnMut(egui::Rect),
    protected: &[egui::Rect],
    display_image: Option<&ThumbnailDisplayImage>,
) {
    if let Some(image) = display_image {
        record(draw_thumb_view(
            painter,
            inner,
            &image.tex,
            image.view,
            image.rotation,
        ));
        return;
    }
    match thumb {
        ThumbnailState::Loaded { tex, .. } => {
            let use_tex = adjusted_tex.unwrap_or(tex);
            record(draw_thumb_texture(painter, inner, use_tex, thumb, rotation));
        }
        ThumbnailState::Pending | ThumbnailState::Evicted => {
            let bg = if dark {
                egui::Color32::from_gray(50)
            } else {
                egui::Color32::from_gray(220)
            };
            painter.rect_filled(inner, 2.0, bg);
            record(inner);
            record(paint_primary_caption(
                painter,
                inner.center(),
                egui::Align2::CENTER_CENTER,
                "読込中",
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(140),
                protected,
                inner.expand(4.0),
            ));
        }
        ThumbnailState::NoArt | ThumbnailState::Failed => {
            let bg = if dark {
                egui::Color32::from_rgb(80, 30, 30)
            } else {
                egui::Color32::from_rgb(255, 220, 220)
            };
            let fg = if dark {
                egui::Color32::from_rgb(255, 160, 160)
            } else {
                egui::Color32::DARK_RED
            };
            painter.rect_filled(inner, 2.0, bg);
            record(inner);
            record(paint_primary_caption(
                painter,
                inner.center(),
                egui::Align2::CENTER_CENTER,
                "読込失敗",
                egui::FontId::proportional(12.0),
                fg,
                protected,
                inner.expand(4.0),
            ));
        }
    }
}

/// ファイル名スタックの集約セル右上に「N 枚」バッジを描く (v2.0.0)。
/// スタックは複数枚画像をまとめた仮想コンテナなので、通常画像との見分けを付ける。
/// スタックはチェック非対象なので右上のチェックオーバーレイとは衝突しない。
fn draw_stack_count_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) {
    let badge_rect = placement.rect;
    painter.rect_filled(
        badge_rect,
        4.0,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 190),
    );
    let galley = painter.layout_no_wrap(
        placement.text.clone(),
        egui::FontId::proportional(placement.style.font_size),
        egui::Color32::WHITE,
    );
    painter.galley(placement.text_pos(), galley, egui::Color32::WHITE);
}

/// What the bottom-left lane shows for one item: a container badge, a filename plate, or both.
///
/// Split out of [`layout_cell_overlays`] so the item-kind rules stay unit-testable without a
/// `Painter`. The rule that a folder falls back to a plain filename until its thumbnail is
/// loaded predates the lane rework and had its own tests; keeping the mapping pure keeps them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BottomLeftContent<'a> {
    pub container_kind: Option<BottomContainerKind>,
    pub container_label: Option<&'a str>,
    pub filename: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VideoThumbnailIndicatorParts {
    pub play_icon: bool,
    pub bottom_left_badge: bool,
}

/// Resolve the two mutually exclusive video-thumbnail indicator surfaces from one setting.
/// Audio uses its own setting and loaded-image-aware indicator contract.
pub(crate) fn video_thumbnail_indicator_parts(
    item: &GridItem,
    indicator: VideoThumbnailIndicator,
) -> VideoThumbnailIndicatorParts {
    if !matches!(item, GridItem::Video(_)) {
        return VideoThumbnailIndicatorParts {
            play_icon: false,
            bottom_left_badge: false,
        };
    }
    match indicator.normalized() {
        VideoThumbnailIndicator::PlayIcon => VideoThumbnailIndicatorParts {
            play_icon: true,
            bottom_left_badge: false,
        },
        VideoThumbnailIndicator::BottomLeftBadge => VideoThumbnailIndicatorParts {
            play_icon: false,
            bottom_left_badge: true,
        },
        VideoThumbnailIndicator::Hidden => VideoThumbnailIndicatorParts {
            play_icon: false,
            bottom_left_badge: false,
        },
        VideoThumbnailIndicator::Unknown => unreachable!("normalized video thumbnail indicator"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AudioThumbnailIndicatorParts {
    pub music_icon: bool,
    pub bottom_left_badge: bool,
}

/// Settings control art markings only; missing art always keeps the fallback icon.
pub(crate) fn audio_thumbnail_indicator_parts(
    item: &GridItem,
    thumb: &ThumbnailState,
    indicator: AudioThumbnailIndicator,
) -> AudioThumbnailIndicatorParts {
    if !matches!(item, GridItem::Audio(_)) {
        return AudioThumbnailIndicatorParts {
            music_icon: false,
            bottom_left_badge: false,
        };
    }
    if !matches!(thumb, ThumbnailState::Loaded { .. }) {
        return AudioThumbnailIndicatorParts {
            music_icon: true,
            bottom_left_badge: false,
        };
    }
    AudioThumbnailIndicatorParts {
        music_icon: indicator.normalized() == AudioThumbnailIndicator::MusicNoteIcon,
        bottom_left_badge: indicator.normalized() == AudioThumbnailIndicator::BottomLeftBadge,
    }
}

/// Shared by grid, cut/deferred painting and details thumbnail preview.
pub(crate) fn paint_audio_thumbnail_indicator(
    painter: &egui::Painter,
    rect: egui::Rect,
    dark: bool,
    parts: AudioThumbnailIndicatorParts,
) -> [Option<egui::Rect>; 2] {
    let music = parts
        .music_icon
        .then(|| crate::ui_helpers::draw_music_icon(painter, rect, dark));
    let mut badge_area = None;
    if parts.bottom_left_badge {
        let galley = painter.layout_no_wrap(
            "音声".to_owned(),
            egui::FontId::proportional(11.0),
            egui::Color32::WHITE,
        );
        let badge = egui::Rect::from_min_size(
            rect.left_bottom() - egui::vec2(0.0, galley.size().y + 4.0),
            galley.size() + egui::vec2(8.0, 4.0),
        );
        painter.rect_filled(
            badge,
            2.0,
            crate::ui_helpers::format_badge_background(FormatBadgeKind::Audio),
        );
        let ink = paint_lower_caption_galley(
            painter,
            badge.min + egui::vec2(4.0, 2.0),
            galley,
            egui::Color32::WHITE,
            None,
            None,
            None,
        );
        badge_area = Some(badge.union(ink));
    }
    [music, badge_area]
}

/// The single item-kind policy for optional image names; PDF pages and aggregate cells
/// deliberately have no image filename. OFF returns before inspecting or allocating names.
fn image_thumbnail_filename(item: &GridItem, include_image_names: bool) -> Option<&str> {
    if !include_image_names {
        return None;
    }
    match item {
        GridItem::Image(path) => Some(
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default(),
        ),
        GridItem::ZipImage { entry_name, .. } => {
            Some(crate::zip_loader::entry_basename(entry_name))
        }
        _ => None,
    }
}

pub(crate) fn bottom_left_content<'a>(
    item: &GridItem,
    thumb: &ThumbnailState,
    item_name: &'a str,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    include_image_names: bool,
) -> BottomLeftContent<'a> {
    let mut container_kind = None;
    let mut container_label = None;
    let mut filename = image_thumbnail_filename(item, include_image_names).map(|_| item_name);
    match item {
        GridItem::Folder(_) => {
            if matches!(thumb, ThumbnailState::Loaded { .. }) {
                container_kind = Some(BottomContainerKind::Folder);
                container_label = Some(item_name);
            } else {
                filename = Some(item_name);
            }
        }
        GridItem::Video(_) => {
            if video_thumbnail_indicator_parts(item, video_indicator).bottom_left_badge {
                container_kind = Some(BottomContainerKind::Format(FormatBadgeKind::Video));
                container_label = Some(VIDEO_THUMBNAIL_BADGE_LABEL);
            }
            filename = Some(item_name);
        }
        GridItem::Audio(_) => {
            if audio_thumbnail_indicator_parts(item, thumb, audio_indicator).bottom_left_badge {
                container_kind = Some(BottomContainerKind::Format(FormatBadgeKind::Audio));
                container_label = Some("音声");
            }
            filename = Some(item_name);
        }
        GridItem::ZipFile(_) => {
            container_kind = Some(BottomContainerKind::Format(FormatBadgeKind::Zip));
            container_label = Some("ZIP");
            filename = Some(item_name);
        }
        GridItem::PdfFile(path) => {
            container_kind = Some(BottomContainerKind::Format(FormatBadgeKind::Pdf));
            container_label = Some(
                if path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
                {
                    "EPUB"
                } else {
                    "PDF"
                },
            );
            filename = Some(item_name);
        }
        GridItem::ConvertibleArchive { format, .. } => {
            container_kind = Some(BottomContainerKind::Format(FormatBadgeKind::Archive));
            container_label = Some(format.label());
            filename = Some(item_name);
        }
        GridItem::ZipDir { is_archive, .. } if *is_archive => {
            let extension = item_name.rsplit('.').next().unwrap_or_default();
            let nested_format =
                crate::archive_converter::ArchiveFormat::nested_from_extension(extension)
                    .filter(|format| *format != crate::archive_converter::ArchiveFormat::Zip);
            container_kind = Some(BottomContainerKind::Format(if nested_format.is_some() {
                FormatBadgeKind::Archive
            } else {
                FormatBadgeKind::Zip
            }));
            container_label = Some(nested_format.map_or("ZIP", |format| format.label()));
            filename = Some(item_name);
        }
        GridItem::ZipDir { .. } => {
            if matches!(thumb, ThumbnailState::Loaded { .. }) {
                container_kind = Some(BottomContainerKind::Folder);
                container_label = Some(item_name);
            } else {
                filename = Some(item_name);
            }
        }
        _ => {}
    }
    BottomLeftContent {
        container_kind,
        container_label,
        filename,
    }
}

pub(crate) fn overlay_books_root_for_item<'a>(
    settings: &crate::settings::Settings,
    item: &GridItem,
    root: &'a std::cell::OnceCell<std::path::PathBuf>,
) -> Option<&'a std::path::Path> {
    matches!(item, GridItem::Video(path) if is_miv_upscaled_derivative(path))
        .then(|| root.get_or_init(|| settings.books_root_path()).as_path())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_cell_overlays(
    painter: &egui::Painter,
    rect: egui::Rect,
    edit_badges: EditBadgeFlags,
    rating: u8,
    item: &GridItem,
    thumb: &ThumbnailState,
    tags: &[String],
    bookmark_time: Option<&str>,
    bookmark_title: Option<&str>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_checked: bool,
    filter_match_count: Option<u32>,
    media_duration: Option<&str>,
    page_count: Option<&str>,
    book_resume_meter: bool,
    name_style: crate::thumb_overlay_layout::ThumbnailNameStyle,
    show_type_icon: bool,
    _is_cut: bool,
) -> ThumbnailOverlayLayout {
    layout_cell_overlays_with_books_root(
        painter,
        rect,
        edit_badges,
        rating,
        item,
        thumb,
        tags,
        bookmark_time,
        bookmark_title,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_checked,
        filter_match_count,
        media_duration,
        page_count,
        book_resume_meter,
        name_style,
        show_type_icon,
        _is_cut,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_cell_overlays_with_books_root(
    painter: &egui::Painter,
    rect: egui::Rect,
    edit_badges: EditBadgeFlags,
    rating: u8,
    item: &GridItem,
    thumb: &ThumbnailState,
    tags: &[String],
    bookmark_time: Option<&str>,
    bookmark_title: Option<&str>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_checked: bool,
    filter_match_count: Option<u32>,
    media_duration: Option<&str>,
    page_count: Option<&str>,
    book_resume_meter: bool,
    name_style: crate::thumb_overlay_layout::ThumbnailNameStyle,
    show_type_icon: bool,
    _is_cut: bool,
    books_root: Option<&std::path::Path>,
) -> ThumbnailOverlayLayout {
    let inner = rect.shrink(4.0);
    let item_name = match item {
        GridItem::Folder(path) if is_drive_list => {
            drive_display_label(path).unwrap_or_else(|| path.display().to_string())
        }
        GridItem::Folder(path)
        | GridItem::Video(path)
        | GridItem::Audio(path)
        | GridItem::ZipFile(path)
        | GridItem::PdfFile(path) => path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned(),
        GridItem::ConvertibleArchive { path, .. } => path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned(),
        GridItem::ZipDir { dir_prefix, .. } => {
            crate::grid_item::zipdir_display_name(dir_prefix).to_owned()
        }
        _ => image_thumbnail_filename(item, name_style.include_image_names)
            .map(str::to_owned)
            .unwrap_or_default(),
    };

    let BottomLeftContent {
        container_kind: bottom_kind,
        container_label: bottom_label,
        filename,
    } = bottom_left_content(
        item,
        thumb,
        &item_name,
        video_indicator,
        audio_indicator,
        name_style.include_image_names,
    );

    let rating_text = (1..=5).contains(&rating).then(|| {
        let stars = "★".repeat(rating as usize);
        if item.is_container_ratable() {
            format!("📁{stars}")
        } else {
            stars
        }
    });
    let bottom_container = bottom_kind
        .zip(bottom_label)
        .map(|(kind, label)| BottomContainerInput { kind, label });
    let upscaled_video = matches!(item, GridItem::Video(path)
        if is_miv_upscaled_derivative(path)
            && !books_root.is_some_and(|root| crate::books::is_compiled_book_page(root, path,
                crate::file_type_visibility::FileTypeCategory::Video)));

    layout_thumbnail_overlays(
        ThumbnailOverlayLayoutInput {
            show_type_icon,
            cell: rect,
            inner,
            book_resume_meter,
            checked: is_checked,
            stack_count: match item {
                GridItem::Stack { count, .. } => Some(*count),
                _ => None,
            },
            filter_match_count: filter_match_count.filter(|_| item.is_container_ratable()),
            media_duration,
            page_count,
            bookmark_time,
            bookmark_title,
            upscaled_video,
            edit_badges,
            tags,
            bottom_container,
            rating_text: rating_text.as_deref(),
            filename,
            filename_avoids_bookmark_title: image_thumbnail_filename(
                item,
                name_style.include_image_names,
            )
            .is_some(),
            name_style,
        },
        |text, style| crate::ui_helpers::measure_thumbnail_badge_text(painter, text, style),
    )
}

/// Snap the fixed reserved strip inward to physical pixels. No content-dependent placement.
fn thumbnail_resume_meter_rect(
    painter: &egui::Painter,
    layout: &ThumbnailOverlayLayout,
) -> Option<egui::Rect> {
    let raw = layout.book_resume_meter?;
    let ppp = painter.ctx().pixels_per_point();
    let bottom = (raw.max.y * ppp).floor() / ppp;
    let rect = egui::Rect::from_min_max(
        egui::pos2(
            (raw.min.x * ppp).ceil() / ppp,
            bottom - (crate::thumb_overlay_layout::BOOK_RESUME_METER_HEIGHT * ppp).floor() / ppp,
        ),
        egui::pos2((raw.max.x * ppp).floor() / ppp, bottom),
    );
    (rect.width() >= 1.0 / ppp && rect.height() >= 1.0 / ppp).then_some(rect)
}

fn thumbnail_badge_ink_rect(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) -> egui::Rect {
    use egui::emath::GuiRounding;
    let galley = painter.layout_no_wrap(
        placement.text.clone(),
        crate::ui_helpers::thumbnail_badge_font(placement.style),
        egui::Color32::WHITE,
    );
    // Match epaint's physical-pixel rounding of the galley origin. mesh_bounds
    // includes the rendered glyph quads, rather than the nominal line height.
    galley.mesh_bounds.translate(
        placement
            .text_pos()
            .round_to_pixels(painter.ctx().pixels_per_point())
            .to_vec2(),
    )
}

#[cfg(test)]
pub(super) fn assert_preview_progress_decoration_clearance(
    painter: &egui::Painter,
    track: egui::Rect,
    cell: egui::Rect,
    inner: egui::Rect,
    layout: &ThumbnailOverlayLayout,
) {
    for rect in layout
        .type_icon
        .iter()
        .map(|icon| icon.rect)
        .chain(layout.check)
    {
        assert!(
            !track.intersect(rect).is_positive(),
            "progress must avoid the type icon and check"
        );
    }
    // Derive the permitted plate lip from the cell inset and layout's offset;
    // do not let a later layout change silently preserve a hardcoded allowance.
    let allowed_overlap = inner.top() - cell.top() - crate::thumb_overlay_layout::TOP_LEFT_OFFSET;
    assert!(allowed_overlap >= 0.0);
    assert!(
        allowed_overlap <= 1.0,
        "the accepted plate overlap is at most 1 pt"
    );
    for badge in layout
        .top_left
        .placements()
        .chain(layout.bookmark_title.iter())
    {
        let overlap = track.intersect(badge.rect);
        if overlap.is_positive() {
            assert!(
                overlap.bottom() <= badge.rect.top() + allowed_overlap + 0.0001,
                "progress may cover only the top plate lip: {:?}",
                badge.kind
            );
        }
        let ink = thumbnail_badge_ink_rect(painter, badge);
        assert!(
            badge.text.is_empty() || ink.is_positive(),
            "badge text must have measurable ink: {:?}",
            badge.kind
        );
        assert!(
            !track.intersect(ink).is_positive(),
            "progress must avoid badge glyphs: {:?}",
            badge.kind
        );
    }
}

// Custom lower captions follow the common reservation. In a small cell omit a
// caption that no longer fits, rather than moving it or the fixed primary icon.
fn lower_caption_ink(
    painter: &egui::Painter,
    pos: egui::Pos2,
    galley: &egui::Galley,
    marker: Option<egui::Rect>,
    band: Option<(egui::Rect, egui::Rect)>,
    slot: Option<egui::Rect>,
) -> egui::Rect {
    use egui::emath::GuiRounding;
    let ink = galley.mesh_bounds.translate(
        pos.round_to_pixels(painter.ctx().pixels_per_point())
            .to_vec2(),
    );
    if slot.is_none_or(|slot| !slot.intersects(ink))
        && band.is_none_or(|(band, cell)| {
            cell.contains_rect(ink)
                && !band.intersects(ink)
                && marker.is_none_or(|marker| !marker.intersects(ink))
        })
    {
        ink
    } else {
        egui::Rect::NOTHING
    }
}

fn paint_lower_caption_galley(
    painter: &egui::Painter,
    pos: egui::Pos2,
    galley: std::sync::Arc<egui::Galley>,
    color: egui::Color32,
    marker: Option<egui::Rect>,
    band: Option<(egui::Rect, egui::Rect)>,
    slot: Option<egui::Rect>,
) -> egui::Rect {
    let ink = lower_caption_ink(painter, pos, &galley, marker, band, slot);
    if ink.is_positive() {
        painter.galley(pos, galley, color);
    }
    ink
}

#[allow(clippy::too_many_arguments)]
fn paint_lower_caption(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: impl ToString,
    font: egui::FontId,
    color: egui::Color32,
    marker: Option<egui::Rect>,
    band: Option<(egui::Rect, egui::Rect)>,
    slot: Option<egui::Rect>,
) -> egui::Rect {
    let galley = painter.layout_no_wrap(text.to_string(), font, color);
    let pos = anchor.anchor_size(pos, galley.size()).min;
    paint_lower_caption_galley(painter, pos, galley, color, marker, band, slot)
}

#[allow(clippy::too_many_arguments)]
fn paint_lower_path(
    painter: &egui::Painter,
    rect: egui::Rect,
    components: &[&str],
    color: egui::Color32,
    max_font: f32,
    min_font: f32,
    marker: Option<egui::Rect>,
    band: Option<(egui::Rect, egui::Rect)>,
    slot: Option<egui::Rect>,
) -> egui::Rect {
    let (pos, galley) = layout_lower_path(painter, rect, components, color, max_font, min_font);
    paint_lower_caption_galley(painter, pos, galley, color, marker, band, slot)
}

fn layout_lower_path(
    painter: &egui::Painter,
    rect: egui::Rect,
    components: &[&str],
    color: egui::Color32,
    max_font: f32,
    min_font: f32,
) -> (egui::Pos2, std::sync::Arc<egui::Galley>) {
    let galley = crate::ui_helpers::layout_path_hierarchy(
        painter,
        components,
        color,
        rect.size(),
        max_font,
        min_font,
    );
    let size = galley.size();
    let pos = egui::pos2(
        rect.center().x - size.x * 0.5,
        rect.min.y + ((rect.height() - size.y).max(0.0)) * 0.5,
    );
    (pos, galley)
}

/// Geometry used by both the unchanged custom captions and their type-icon reservation.
struct SearchCaptionGeometry {
    thumb: egui::Rect,
    label: egui::Rect,
    path: egui::Rect,
    marker: egui::Pos2,
    marker_font: f32,
    count: egui::Pos2,
    count_font: f32,
    path_max_font: f32,
    path_min_font: f32,
}

fn search_caption_geometry(
    inner: egui::Rect,
    loaded: bool,
    shift: egui::Vec2,
) -> SearchCaptionGeometry {
    let thumb = egui::Rect::from_min_max(
        inner.min,
        egui::pos2(inner.max.x, inner.min.y + inner.height() * 0.62),
    );
    let label = egui::Rect::from_min_max(egui::pos2(inner.min.x, thumb.max.y + 2.0), inner.max)
        .translate(shift);
    if loaded {
        let count_font = (label.height() * 0.19).clamp(10.0, 14.0);
        SearchCaptionGeometry {
            thumb,
            label,
            path: egui::Rect::from_min_max(
                label.min + egui::vec2(4.0, 2.0),
                egui::pos2(label.max.x - 4.0, label.max.y - count_font * 1.3),
            ),
            marker: thumb.min + egui::vec2(4.0, 4.0),
            marker_font: (thumb.height() * 0.22).clamp(14.0, 28.0),
            count: label.max - egui::vec2(6.0, 4.0),
            count_font,
            path_max_font: (label.height() * 0.24).clamp(10.0, 13.0),
            path_min_font: 5.0,
        }
    } else {
        let marker_font = (inner.height() * 0.18).clamp(22.0, 56.0);
        let count_font = (inner.height() * 0.07).clamp(10.0, 14.0);
        SearchCaptionGeometry {
            thumb,
            label,
            path: egui::Rect::from_min_max(
                egui::pos2(inner.min.x + 4.0, inner.min.y + marker_font * 1.35),
                egui::pos2(inner.max.x - 4.0, inner.max.y - count_font * 2.2 + shift.y),
            ),
            marker: egui::pos2(inner.center().x, inner.min.y + marker_font * 0.75),
            marker_font,
            count: inner.max - egui::vec2(6.0, 6.0) + shift,
            count_font,
            path_max_font: (inner.height() * 0.075).clamp(11.0, 15.0),
            path_min_font: 8.0,
        }
    }
}

fn placeholder_caption_positions(inner: egui::Rect, shift: egui::Vec2) -> [egui::Pos2; 2] {
    [
        egui::pos2(inner.center().x, inner.max.y - 18.0) + shift,
        egui::pos2(inner.center().x, inner.max.y - 3.0) + shift,
    ]
}

fn video_play_rect(inner: egui::Rect) -> egui::Rect {
    let radius = (inner.width().min(inner.height()) * 0.18).max(10.0);
    egui::Rect::from_center_size(inner.center(), egui::Vec2::splat(radius * 2.0))
}

fn drive_icon_body(inner: egui::Rect) -> egui::Rect {
    let side = inner.width().min(inner.height());
    egui::Rect::from_center_size(
        inner.center() - egui::vec2(0.0, 12.0),
        egui::vec2(
            (side * 0.48).clamp(36.0, 72.0),
            (side * 0.34).clamp(24.0, 48.0),
        ),
    )
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn primary_marker_obstacles(
    painter: &egui::Painter,
    inner: egui::Rect,
    item: &GridItem,
    thumb: &ThumbnailState,
    drive: bool,
    video: VideoThumbnailIndicator,
    audio: AudioThumbnailIndicator,
) -> Vec<egui::Rect> {
    let loaded = matches!(thumb, ThumbnailState::Loaded { .. });
    let mut areas = Vec::new();
    let caption = match item {
        GridItem::Folder(_) if !loaded && drive => {
            areas.push(drive_icon_body(inner).expand(0.75));
            None
        }
        GridItem::Folder(_)
        | GridItem::ZipDir {
            is_archive: false, ..
        } if !loaded => Some(("📁", 42.0, -14.0)),
        GridItem::ZipFile(_)
        | GridItem::ZipDir {
            is_archive: true, ..
        } if !loaded => Some(("📦", 32.0, 0.0)),
        GridItem::PdfFile(_) if !loaded => Some(("📄", 32.0, 0.0)),
        GridItem::ConvertibleArchive { .. } if !loaded => Some(("🗜", 32.0, 0.0)),
        GridItem::Image(_)
        | GridItem::ZipImage { .. }
        | GridItem::PdfPage { .. }
        | GridItem::Stack { .. }
            if !loaded =>
        {
            Some((
                if matches!(thumb, ThumbnailState::Pending | ThumbnailState::Evicted) {
                    "読込中"
                } else {
                    "読込失敗"
                },
                12.0,
                0.0,
            ))
        }
        GridItem::Video(_) => {
            if video_thumbnail_indicator_parts(item, video).play_icon {
                areas.push(video_play_rect(inner));
            }
            matches!(thumb, ThumbnailState::Pending | ThumbnailState::Evicted)
                .then_some(("動画", 12.0, 0.0))
        }
        GridItem::Audio(_) => {
            if audio_thumbnail_indicator_parts(item, thumb, audio).music_icon {
                let mark = if loaded {
                    egui::Rect::from_center_size(
                        inner.center(),
                        egui::vec2(48.0, 48.0).min(inner.size()),
                    )
                } else {
                    inner
                };
                areas.push(crate::ui_helpers::music_icon_bounds(mark));
            }
            None
        }
        _ => None,
    };
    if let Some((text, font, offset)) = caption {
        let galley = painter.layout_no_wrap(
            text.into(),
            egui::FontId::proportional(font),
            egui::Color32::WHITE,
        );
        let pos = egui::Align2::CENTER_CENTER
            .anchor_size(inner.center() + egui::vec2(0.0, offset), galley.size())
            .min;
        areas.push(lower_caption_ink(painter, pos, &galley, None, None, None));
    }
    areas
}

/// Paint a valid saved-position fraction into the shared thumbnail strip, always left to right.
pub(crate) fn paint_thumbnail_resume_meter(
    ui: &egui::Ui,
    cell: egui::Rect,
    meter: Option<egui::Rect>,
    fraction: Option<f32>,
    is_cut: bool,
) {
    let (Some(rect), Some(fraction)) = (meter, fraction) else {
        return;
    };
    if !ui.is_rect_visible(cell) {
        return;
    }
    let mut painter = ui.painter().with_clip_rect(cell);
    if is_cut {
        painter.multiply_opacity(crate::cut_clipboard::CUT_CONTENT_OPACITY);
    }
    let palette = crate::os_theme::book_resume_meter_palette(ui.visuals().dark_mode);
    paint_resume_meter_shape(&painter, rect, fraction, palette);
}

fn paint_resume_meter_shape(
    painter: &egui::Painter,
    rect: egui::Rect,
    fraction: f32,
    palette: crate::os_theme::BookResumeMeterPalette,
) {
    painter.rect_filled(rect, 2.0, palette.track);
    let width = rect.width() * fraction;
    let fill = egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + width, rect.max.y));
    painter.rect_filled(fill, 2.0, palette.fill);
    // A one-pixel outline would consume all of a thin strip's fill.
    if rect.height() * painter.ctx().pixels_per_point() >= 3.0 {
        painter.rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(1.0 / painter.ctx().pixels_per_point(), palette.boundary),
            egui::StrokeKind::Inside,
        );
    }
}

fn drive_icon_shapes(inner: egui::Rect, dark: bool) -> Vec<egui::Shape> {
    let mut shapes = Vec::new();

    let side = inner.width().min(inner.height());
    let body = drive_icon_body(inner);
    let w = (side * 0.48).clamp(36.0, 72.0);
    let h = (side * 0.34).clamp(24.0, 48.0);
    let fill = if dark {
        egui::Color32::from_rgb(78, 88, 100)
    } else {
        egui::Color32::from_rgb(210, 218, 226)
    };
    let face = if dark {
        egui::Color32::from_rgb(48, 56, 66)
    } else {
        egui::Color32::from_rgb(244, 247, 250)
    };
    let stroke = if dark {
        egui::Color32::from_rgb(130, 145, 160)
    } else {
        egui::Color32::from_rgb(120, 134, 150)
    };
    shapes.push(egui::Shape::rect_filled(body, 5.0, fill));
    shapes.push(egui::Shape::rect_stroke(
        body,
        5.0,
        egui::Stroke::new(1.5, stroke),
        egui::StrokeKind::Middle,
    ));
    let front = egui::Rect::from_min_max(
        egui::pos2(body.min.x + w * 0.12, body.center().y + h * 0.12),
        egui::pos2(body.max.x - w * 0.12, body.max.y - h * 0.16),
    );
    shapes.push(egui::Shape::rect_filled(front, 2.0, face));
    shapes.push(egui::Shape::line_segment(
        [
            egui::pos2(body.min.x + w * 0.18, body.min.y + h * 0.32),
            egui::pos2(body.max.x - w * 0.18, body.min.y + h * 0.32),
        ],
        egui::Stroke::new(1.4, stroke),
    ));
    shapes.push(egui::Shape::circle_filled(
        egui::pos2(front.max.x - w * 0.10, front.center().y),
        (side * 0.025).clamp(2.0, 3.5),
        egui::Color32::from_rgb(70, 190, 120),
    ));
    shapes
}

/// Frame-local item regions, produced by the painting owner in logical egui points.
/// Decorative selection backgrounds/borders are deliberately not item regions.
#[derive(Default)]
pub(crate) struct ThumbnailHitAreas {
    rects: Vec<egui::Rect>,
    // Paint once after caller-owned bookmark and drop decorations, too.
    pub(crate) video_progress: Option<PreviewProgressPaint>,
}

/// Final cell decoration, retained until caller-owned bookmark/drop overlays finish.
#[derive(Clone, Copy)]
pub(crate) struct PreviewProgressPaint {
    track: egui::Rect,
    fill: egui::Rect,
}
impl PreviewProgressPaint {
    pub(crate) fn paint(self, ui: &egui::Ui) {
        let palette = crate::os_theme::list_video_preview_progress_palette(ui.visuals().dark_mode);
        // Status colors stay opaque even when cut image content is faded.
        ui.painter().rect_filled(self.track, 0.0, palette.track);
        if self.fill.is_positive() {
            ui.painter().rect_filled(self.fill, 0.0, palette.fill);
        }
    }
}

impl ThumbnailHitAreas {
    pub(crate) fn rects(&self) -> &[egui::Rect] {
        &self.rects
    }

    pub(crate) fn contains(&self, pos: egui::Pos2) -> bool {
        self.rects.iter().any(|rect| rect.contains(pos))
    }

    pub(crate) fn include(&mut self, area: egui::Rect) {
        if area.is_positive() {
            self.rects.push(area);
        }
    }
}

pub(crate) fn draw_cell(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
) {
    let _ = paint_cell(
        ui,
        rect,
        is_selected,
        is_checked,
        is_spread_pair_cursor,
        overlay_layout,
        item,
        thumb,
        rotation,
        adjusted_tex,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_cut,
        resume_meter,
        false,
        folder_background,
        None,
    );
}

pub(crate) fn draw_cell_with_hit_areas(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
) -> ThumbnailHitAreas {
    paint_cell(
        ui,
        rect,
        is_selected,
        is_checked,
        is_spread_pair_cursor,
        overlay_layout,
        item,
        thumb,
        rotation,
        adjusted_tex,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_cut,
        resume_meter,
        true,
        folder_background,
        None,
    )
}

#[cfg(test)]
pub(crate) fn draw_cell_with_display_image(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
    display_image: Option<&ThumbnailDisplayImage>,
) {
    let _ = paint_cell(
        ui,
        rect,
        is_selected,
        is_checked,
        is_spread_pair_cursor,
        overlay_layout,
        item,
        thumb,
        rotation,
        adjusted_tex,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_cut,
        resume_meter,
        false,
        folder_background,
        display_image,
    );
}

pub(crate) fn draw_cell_with_display_image_and_video_preview(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
    display_image: Option<&ThumbnailDisplayImage>,
    preview: Option<&super::list_video_preview::ShownFrame>,
) -> ThumbnailHitAreas {
    paint_cell_with_video_preview(
        ui,
        rect,
        is_selected,
        is_checked,
        is_spread_pair_cursor,
        overlay_layout,
        item,
        thumb,
        rotation,
        adjusted_tex,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_cut,
        resume_meter,
        false,
        folder_background,
        display_image,
        preview,
    )
}

#[cfg(test)]
pub(crate) fn draw_cell_with_hit_areas_and_display_image(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
    display_image: Option<&ThumbnailDisplayImage>,
) -> ThumbnailHitAreas {
    paint_cell(
        ui,
        rect,
        is_selected,
        is_checked,
        is_spread_pair_cursor,
        overlay_layout,
        item,
        thumb,
        rotation,
        adjusted_tex,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_cut,
        resume_meter,
        true,
        folder_background,
        display_image,
    )
}

pub(crate) fn draw_cell_with_hit_areas_and_display_image_and_video_preview(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
    display_image: Option<&ThumbnailDisplayImage>,
    preview: Option<&super::list_video_preview::ShownFrame>,
) -> ThumbnailHitAreas {
    paint_cell_with_video_preview(
        ui,
        rect,
        is_selected,
        is_checked,
        is_spread_pair_cursor,
        overlay_layout,
        item,
        thumb,
        rotation,
        adjusted_tex,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_cut,
        resume_meter,
        true,
        folder_background,
        display_image,
        preview,
    )
}

fn paint_cell(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    collect_hit_areas: bool,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
    display_image: Option<&ThumbnailDisplayImage>,
) -> ThumbnailHitAreas {
    paint_cell_with_video_preview(
        ui,
        rect,
        is_selected,
        is_checked,
        is_spread_pair_cursor,
        overlay_layout,
        item,
        thumb,
        rotation,
        adjusted_tex,
        is_drive_list,
        video_indicator,
        audio_indicator,
        is_cut,
        resume_meter,
        collect_hit_areas,
        folder_background,
        display_image,
        None,
    )
}

/// Sole placement boundary for the cell-margin track and fill (user's option A).
/// Match the resume meter's inward horizontal pixel snapping, independently of
/// the decoded image. Keep the band above inner and inside the rounded cell frame.
fn preview_progress_geometry(
    inner: egui::Rect,
    pixels_per_point: f32,
    media_secs: f64,
    duration_secs: Option<f64>,
) -> Option<PreviewProgressPaint> {
    let duration = duration_secs.filter(|value| value.is_finite() && *value > 0.0)?;
    if !media_secs.is_finite()
        || media_secs < 0.0
        || !inner.is_positive()
        || !inner.is_finite()
        || !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
    {
        return None;
    }
    let ppp = pixels_per_point;
    // The cell's ordinary/selected/drop frames use 1/2 pt Middle strokes.
    // Epaint snaps their centers; reserve the actual inward edge before
    // rounding the band's top inward. Fractional DPI can shorten its 3pt height.
    let mut frame_inside = f32::NEG_INFINITY;
    for width in [1.0, 2.0] {
        let mut center = inner.top() - 4.0;
        egui::Stroke::new(width, egui::Color32::WHITE).round_center_to_pixel(ppp, &mut center);
        frame_inside = frame_inside.max(center + width / 2.0);
    }
    let track = egui::Rect::from_min_max(
        egui::pos2(
            (inner.left() * ppp).ceil() / ppp,
            ((inner.top() - 3.0).max(frame_inside) * ppp).ceil() / ppp,
        ),
        egui::pos2(
            (inner.right() * ppp).floor() / ppp,
            (inner.top() * ppp).floor() / ppp,
        ),
    );
    if !track.is_positive() {
        return None;
    }
    let fraction = (media_secs / duration).clamp(0.0, 1.0) as f32;
    let fill = egui::Rect::from_min_size(
        track.min,
        egui::vec2(track.width() * fraction, track.height()),
    );
    Some(PreviewProgressPaint { track, fill })
}

#[cfg(test)]
mod video_preview_paint_tests {
    use super::*;
    use crate::rotation_db::Rotation;

    #[test]
    fn compiled_video_filename_does_not_show_upscaled_badge_and_root_is_lazy() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("custom-books");
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(root.clone());
        let cached_root = std::cell::OnceCell::new();
        assert!(
            overlay_books_root_for_item(
                &settings,
                &GridItem::Image("page.jpg".into()),
                &cached_root
            )
            .is_none()
        );
        assert!(cached_root.get().is_none());
        let ctx = egui::Context::default();
        let _ = ctx.run_pass(Default::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            for (path, expected) in [
                (root.join("one/page.miv.mkv"), false),
                (temp.path().join("page.miv.mkv"), true),
            ] {
                let item = GridItem::Video(path);
                let books_root = overlay_books_root_for_item(&settings, &item, &cached_root);
                let layout = layout_cell_overlays_with_books_root(
                    &painter,
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 240.0)),
                    EditBadgeFlags::default(),
                    0,
                    &item,
                    &ThumbnailState::Pending,
                    &[],
                    None,
                    None,
                    false,
                    VideoThumbnailIndicator::default(),
                    AudioThumbnailIndicator::default(),
                    false,
                    None,
                    None,
                    None,
                    false,
                    Default::default(),
                    false,
                    false,
                    books_root,
                );
                assert_eq!(layout.top_left.upscaled_video.is_some(), expected);
            }
        });
    }

    #[test]
    fn video_preview_progress_is_bounded_and_omitted_for_unknown_duration() {
        let inner = egui::Rect::from_min_size(egui::pos2(10.0, 15.0), egui::vec2(80.0, 50.0));
        for duration in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert!(preview_progress_geometry(inner, 1.0, 2.0, duration).is_none());
        }
        for time in [-1.0, f64::NAN, f64::INFINITY] {
            assert!(preview_progress_geometry(inner, 1.0, time, Some(10.0)).is_none());
        }
        let quarter = preview_progress_geometry(inner, 1.0, 2.5, Some(10.0)).unwrap();
        assert_eq!(quarter.fill.min, inner.min - egui::vec2(0.0, 3.0));
        assert_eq!(quarter.fill.size(), egui::vec2(20.0, 3.0));
        let shallow = egui::Rect::from_min_size(inner.min, egui::vec2(80.0, 1.5));
        assert_eq!(
            preview_progress_geometry(shallow, 1.0, 2.5, Some(10.0))
                .unwrap()
                .fill
                .height(),
            3.0
        );
        assert_eq!(
            preview_progress_geometry(inner, 1.0, 15.0, Some(10.0))
                .unwrap()
                .fill
                .width(),
            inner.width()
        );
    }

    #[test]
    fn video_preview_progress_at_zero_keeps_opaque_track_without_fill() {
        let ctx = egui::Context::default();
        let inner = egui::Rect::from_min_size(egui::pos2(10.0, 15.0), egui::vec2(80.0, 50.0));
        let geometry = preview_progress_geometry(inner, 1.0, 0.0, Some(10.0)).unwrap();
        assert_eq!(
            geometry.track,
            egui::Rect::from_min_size(inner.min - egui::vec2(0.0, 3.0), egui::vec2(80.0, 3.0))
        );
        assert_eq!(geometry.fill.width(), 0.0);
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(160.0, 100.0),
                )),
                ..Default::default()
            },
            |ctx| ctx.root_ui(|ui| geometry.paint(ui)),
        ));
        let palette = crate::os_theme::list_video_preview_progress_palette(
            ctx.global_style().visuals.dark_mode,
        );
        assert_eq!(output.shapes.iter().filter(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.rect==geometry.track && r.fill==palette.track)).count(),1);
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.fill==palette.fill))
        );
    }
    #[test]
    fn video_preview_progress_omits_nonpositive_inner() {
        for size in [
            egui::vec2(0.0, 40.0),
            egui::vec2(40.0, 0.0),
            egui::vec2(-1.0, 40.0),
            egui::vec2(40.0, -1.0),
        ] {
            assert!(
                preview_progress_geometry(
                    egui::Rect::from_min_size(egui::pos2(20.0, 20.0), size),
                    1.0,
                    2.0,
                    Some(10.0)
                )
                .is_none()
            );
        }
    }
    #[test]
    fn video_preview_margin_reserves_rounded_frame_at_multiple_origins_and_dpi() {
        for ppp in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for top in [0.0, 20.2, 21.25, 22.0, 22.6] {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(20.3, top), egui::vec2(180.4, 140.4));
                let progress =
                    preview_progress_geometry(cell.shrink(4.0), ppp, 8.0, Some(10.0)).unwrap();
                for width in [1.0, 2.0] {
                    let mut center = top;
                    egui::Stroke::new(width, egui::Color32::WHITE)
                        .round_center_to_pixel(ppp, &mut center);
                    assert!(
                        progress.track.top() + 1e-5 >= center + width / 2.0,
                        "frame collision: ppp={ppp}, top={top}, stroke={width}"
                    );
                }
                if ppp == 1.25 && top == 22.0 {
                    // Without the rounded frame reservation the nominal 3pt band
                    // starts at 29px, inside the frame's 29.25px inward edge.
                    assert_eq!(progress.track.top() * ppp, 30.0);
                    assert_eq!(((cell.shrink(4.0).top() - 3.0) * ppp).ceil(), 29.0);
                }
            }
        }
    }

    #[test]
    fn video_preview_small_landscape_duration_can_overlap_margin_plate() {
        use crate::thumb_overlay_layout::{BOOK_RESUME_METER_RESERVE, media_duration_style};
        for ppp in [1.0, 1.25] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(ppp);
            ctx.run_ui(Default::default(), |ui| {
                assert_eq!(ui.ctx().pixels_per_point(), ppp);
                let style = media_duration_style();
                let galley = ui.painter().layout_no_wrap(
                    "1:00".into(),
                    crate::ui_helpers::thumbnail_badge_font(style),
                    egui::Color32::WHITE,
                );
                let badge_height = galley.size().y + style.padding.top + style.padding.bottom;
                // place_bottom_right only requires cell containment, not inner
                // containment. Arrange its natural top in the upper margin.
                let height = badge_height + 3.0 + BOOK_RESUME_METER_RESERVE + 3.5;
                let cell =
                    egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(68.0, height));
                let layout = layout_cell_overlays(
                    ui.painter(),
                    cell,
                    Default::default(),
                    3,
                    &GridItem::Video("v.mp4".into()),
                    &ThumbnailState::Pending,
                    &[],
                    None,
                    None,
                    false,
                    VideoThumbnailIndicator::PlayIcon,
                    AudioThumbnailIndicator::default(),
                    false,
                    None,
                    Some("1:00"),
                    None,
                    true,
                    Default::default(),
                    true,
                    false,
                );
                let duration = layout
                    .media_duration
                    .as_ref()
                    .expect("duration fits beside the icon");
                let progress =
                    preview_progress_geometry(cell.shrink(4.0), ppp, 8.0, Some(10.0)).unwrap();
                assert!((duration.rect.top() - cell.top() - 3.5).abs() < 0.0001);
                assert!(
                    progress.track.intersect(duration.rect).is_positive(),
                    "the bottom duration plate can enter the top progress margin"
                );
                assert!((progress.track.intersect(duration.rect).height() - 0.5).abs() < 0.0001);
                assert!(thumbnail_badge_ink_rect(ui.painter(), duration).is_positive());
                assert!(
                    !progress
                        .track
                        .intersect(thumbnail_badge_ink_rect(ui.painter(), duration))
                        .is_positive(),
                    "this reproducer covers the plate, not its text"
                );
                assert!(
                    layout.bottom_left.placements().next().is_none(),
                    "other bottom labels yield to the type icon in this short cell"
                );
                // The image-top band just before option A (3 pt, painted after the
                // badges, as now) also crossed this plate.
                let texture = ctx.load_texture(
                    "small-landscape",
                    egui::ColorImage::filled([16, 9], egui::Color32::WHITE),
                    Default::default(),
                );
                let image = draw_thumb_texture(
                    ui.painter(),
                    cell.shrink(4.0),
                    &texture,
                    &ThumbnailState::Pending,
                    Rotation::None,
                );
                let old_band = egui::Rect::from_min_size(
                    image.min,
                    egui::vec2(image.width(), 3.0_f32.min(image.height())),
                );
                assert!(old_band.intersect(duration.rect).is_positive());
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn video_preview_small_cell_filename_can_overlap_margin_plate_without_type_icon() {
        use crate::thumb_overlay_layout::{
            BOOK_RESUME_METER_RESERVE, BOTTOM_LEFT_OFFSET, filename_badge_style,
        };
        for ppp in [1.0, 1.25] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(ppp);
            ctx.run_ui(Default::default(), |ui| {
                let style = filename_badge_style();
                let galley = ui.painter().layout_no_wrap(
                    "v.mp4".into(),
                    crate::ui_helpers::thumbnail_badge_font(style),
                    egui::Color32::WHITE,
                );
                // Lower-left labels have an additional 4pt inner inset.
                let height = galley.size().y
                    + style.padding.top
                    + style.padding.bottom
                    + 4.0
                    + BOTTOM_LEFT_OFFSET
                    + BOOK_RESUME_METER_RESERVE
                    + 3.5;
                let cell =
                    egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(68.0, height));
                let layout = layout_cell_overlays(
                    ui.painter(),
                    cell,
                    Default::default(),
                    0,
                    &GridItem::Video("v.mp4".into()),
                    &ThumbnailState::Pending,
                    &[],
                    None,
                    None,
                    false,
                    VideoThumbnailIndicator::PlayIcon,
                    AudioThumbnailIndicator::default(),
                    false,
                    None,
                    None,
                    None,
                    true,
                    Default::default(),
                    false,
                    false,
                );
                let filename = layout
                    .bottom_left
                    .filename
                    .as_ref()
                    .expect("filename fits without type icon");
                assert!((filename.rect.top() - cell.top() - 3.5).abs() < 0.0001);
                let progress =
                    preview_progress_geometry(cell.shrink(4.0), ppp, 8.0, Some(10.0)).unwrap();
                assert!(progress.track.intersect(filename.rect).is_positive());
                let ink = thumbnail_badge_ink_rect(ui.painter(), filename);
                assert!(ink.is_positive());
                assert!(!progress.track.intersect(ink).is_positive());
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn video_preview_margin_matches_meter_and_avoids_frames_and_badges_at_fractional_dpi() {
        for ppp in [1.0, 1.25] {
            for dimensions in [[80, 40], [40, 80]] {
                for rotation in [Rotation::None, Rotation::Cw90] {
                    let ctx = egui::Context::default();
                    let mut raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(300.0, 240.0),
                        )),
                        ..Default::default()
                    };
                    raw.viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(ppp);
                    ctx.run_ui(raw, |ui| {
                        assert_eq!(ui.ctx().pixels_per_point(), ppp);
                        let cell = egui::Rect::from_min_size(
                            egui::pos2(20.3, 20.2),
                            egui::vec2(180.4, 140.4),
                        );
                        let inner = cell.shrink(4.0);
                        let item = GridItem::Video("margin.mp4".into());
                        let layout = layout_cell_overlays(
                            ui.painter(),
                            cell,
                            EditBadgeFlags {
                                local_adjust: true,
                                ..Default::default()
                            },
                            3,
                            &item,
                            &ThumbnailState::Pending,
                            &["tag".into()],
                            None,
                            None,
                            false,
                            VideoThumbnailIndicator::PlayIcon,
                            AudioThumbnailIndicator::default(),
                            true,
                            None,
                            Some("1:00"),
                            None,
                            true,
                            crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                            true,
                            false,
                        );
                        let shown = super::super::list_video_preview::ShownFrame {
                            seq: 1,
                            media_secs: 8.0,
                            duration_secs: Some(10.0),
                            texture: ctx.load_texture(
                                "aspect-test",
                                egui::ColorImage::filled(dimensions, egui::Color32::WHITE),
                                Default::default(),
                            ),
                        };
                        let painted = draw_cell_with_hit_areas_and_display_image_and_video_preview(
                            ui,
                            cell,
                            true,
                            true,
                            false,
                            &layout,
                            &item,
                            &ThumbnailState::Pending,
                            rotation,
                            None,
                            false,
                            VideoThumbnailIndicator::PlayIcon,
                            AudioThumbnailIndicator::default(),
                            false,
                            Some(0.5),
                            &Default::default(),
                            None,
                            Some(&shown),
                        );
                        let progress = painted.video_progress.unwrap();
                        let meter = thumbnail_resume_meter_rect(ui.painter(), &layout).unwrap();
                        assert_eq!(progress.track.left(), meter.left());
                        assert_eq!(progress.track.right(), meter.right());
                        assert!(progress.track.bottom() <= inner.top());
                        assert!(progress.track.top() >= cell.top());
                        assert!(progress.track.height() > 0.0 && progress.track.height() <= 3.0);
                        for width in [1.0, 2.0] {
                            let mut center = cell.top();
                            egui::Stroke::new(width, egui::Color32::WHITE)
                                .round_center_to_pixel(ppp, &mut center);
                            assert!(
                                progress.track.top() + 1e-5 >= center + width / 2.0,
                                "frame collision at ppp={ppp}"
                            );
                        }
                        assert!(
                            !layout.top_left.edit_badges.is_empty(),
                            "exercise an edit badge"
                        );
                        assert_preview_progress_decoration_clearance(
                            ui.painter(),
                            progress.track,
                            cell,
                            inner,
                            &layout,
                        );
                        // The same cell geometry must win over image aspect and rotation.
                        assert_eq!(progress.track.left(), (inner.left() * ppp).ceil() / ppp);
                        assert_eq!(progress.track.right(), (inner.right() * ppp).floor() / ppp);
                        progress.paint(ui);
                    })
                    .drop_without_applying_deltas();
                }
            }
        }
    }
    #[test]
    fn video_preview_paint_uses_frame_for_all_thumbnail_states_and_preserves_meter() {
        for state in 0..5 {
            for rotated in [false, true] {
                for cut in [false, true] {
                    for meter in [false, true] {
                        let ctx = egui::Context::default();
                        let cell = egui::Rect::from_min_size(
                            egui::pos2(20.0, 20.0),
                            egui::vec2(140.0, 100.0),
                        );
                        let mut texture_id = None;
                        let palette = crate::os_theme::list_video_preview_progress_palette(
                            ctx.global_style().visuals.dark_mode,
                        );
                        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(220.0, 180.0),
                                )),
                                ..Default::default()
                            },
                            |ctx| {
                                ctx.root_ui(|root_ui| {
                                    egui::CentralPanel::default().show(root_ui, |ui| {
                                        let thumb = match state {
                                            0 => snapshot_thumbnail(ctx, "ordinary-video-thumb"),
                                            1 => ThumbnailState::Pending,
                                            2 => ThumbnailState::Evicted,
                                            3 => ThumbnailState::NoArt,
                                            _ => ThumbnailState::Failed,
                                        };
                                        let texture = ctx.load_texture(
                                            "preview-paint-test",
                                            egui::ColorImage::filled([80, 40], egui::Color32::WHITE),
                                            Default::default(),
                                        );
                                        texture_id = Some(texture.id());
                                        let shown = super::super::list_video_preview::ShownFrame {
                                            seq: 1,
                                            media_secs: 3.0,
                                            duration_secs: Some(12.0),
                                            texture,
                                        };
                                        let layout = ThumbnailOverlayLayout {
                                            book_resume_meter: meter.then_some(
                                                egui::Rect::from_min_max(
                                                    egui::pos2(20.0, 111.0),
                                                    egui::pos2(160.0, 120.0),
                                                ),
                                            ),
                                            ..Default::default()
                                        };
                                        let hits = draw_cell_with_hit_areas_and_display_image_and_video_preview(
                                            ui,
                                            cell,
                                            false,
                                            false,
                                            false,
                                            &layout,
                                            &GridItem::Video("movie.mp4".into()),
                                            &thumb,
                                            if rotated { Rotation::Cw90 } else { Rotation::None },
                                            None,
                                            false,
                                            VideoThumbnailIndicator::PlayIcon,
                                            AudioThumbnailIndicator::default(),
                                            cut,
                                            meter.then_some(0.7),
                                            &Default::default(),
                                            None,
                                            Some(&shown),
                                        );
                                        assert!(!hits.rects.is_empty());
                                        hits.video_progress.unwrap().paint(ui);
                                    });
                                });
                            },
                        ));
                        let shapes: Vec<_> =
                            output.shapes.iter().map(|shape| &shape.shape).collect();
                        let mesh = shapes
                            .iter()
                            .find_map(|shape| match shape {
                                egui::Shape::Mesh(mesh) if Some(mesh.texture_id) == texture_id => {
                                    Some(mesh)
                                }
                                _ => None,
                            })
                            .expect(
                                "the preview must replace loaded, pending and failed thumbnails",
                            );
                        assert_eq!(
                            mesh.vertices[0].uv,
                            if rotated {
                                egui::pos2(0.0, 1.0)
                            } else {
                                egui::Pos2::ZERO
                            },
                        );
                        let image = mesh.calc_bounds();
                        assert!(cell.shrink(4.0).contains_rect(image));
                        assert!(
                            (image.width() / image.height() - if rotated { 0.5 } else { 2.0 })
                                .abs()
                                < 0.001
                        );
                        let opacity = if cut {
                            crate::cut_clipboard::CUT_CONTENT_OPACITY
                        } else {
                            1.0
                        };
                        assert!(
                            mesh.vertices.iter().all(|vertex| vertex.color
                                == egui::Color32::WHITE.gamma_multiply(opacity))
                        );
                        let progress = shapes
                            .iter()
                            .position(|shape| {
                                matches!(shape, egui::Shape::Rect(rect)
                            if rect.rect == preview_progress_geometry(cell.shrink(4.0), ctx.pixels_per_point(), 3.0, Some(12.0)).unwrap().fill
                                && rect.fill == palette.fill)
                            })
                            .expect("progress remains opaque");
                        assert_eq!(
                            progress,
                            shapes.len() - 1,
                            "progress follows every cell overlay"
                        );
                        assert!(
                            matches!(shapes[progress-1], egui::Shape::Rect(rect) if rect.rect == egui::Rect::from_min_size(cell.shrink(4.0).min-egui::vec2(0.0,3.0), egui::vec2(cell.width()-8.0,3.0)) && rect.fill == palette.track)
                        );
                        if !cut {
                            assert!(
                                !shapes.iter().any(|shape| matches!(
                                    shape,
                                    egui::Shape::Circle(_) | egui::Shape::Path(_)
                                )),
                                "both normal and deferred play icons must be hidden"
                            );
                        }
                        if meter {
                            let fill = crate::os_theme::book_resume_meter_palette(
                                ctx.global_style().visuals.dark_mode,
                            )
                            .fill
                            .gamma_multiply(opacity);
                            let meter_index = shapes.iter().position(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == fill)).expect("resume meter remains visible");
                            assert!(progress > meter_index);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn video_preview_progress_finishes_after_badges_checks_and_external_bookmarks() {
        for meter in [false, true] {
            let ctx = egui::Context::default();
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(240.0, 200.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root| {
                        egui::CentralPanel::default().show(root, |ui| {
                            let cell = egui::Rect::from_min_size(
                                egui::pos2(20.0, 20.0),
                                egui::vec2(180.0, 140.0),
                            );
                            let item = GridItem::Video("movie.mp4".into());
                            let layout = layout_cell_overlays(
                                ui.painter(),
                                cell,
                                EditBadgeFlags::default(),
                                3,
                                &item,
                                &ThumbnailState::Pending,
                                &["tag".into()],
                                Some("0:45"),
                                Some("bookmark"),
                                false,
                                VideoThumbnailIndicator::PlayIcon,
                                AudioThumbnailIndicator::default(),
                                true,
                                None,
                                Some("2:00"),
                                None,
                                meter,
                                crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                true,
                                false,
                            );
                            assert!(layout.top_left.tag.is_some());
                            assert!(layout.check.is_some());
                            assert!(layout.type_icon.is_some());
                            assert!(layout.media_duration.is_some());
                            let shown = super::super::list_video_preview::ShownFrame {
                                seq: 1,
                                media_secs: 9.0,
                                duration_secs: Some(12.0),
                                texture: ctx.load_texture(
                                    "progress-order",
                                    egui::ColorImage::filled([80, 40], egui::Color32::WHITE),
                                    Default::default(),
                                ),
                            };
                            let painted =
                                draw_cell_with_hit_areas_and_display_image_and_video_preview(
                                    ui,
                                    cell,
                                    false,
                                    true,
                                    false,
                                    &layout,
                                    &item,
                                    &ThumbnailState::Pending,
                                    Rotation::None,
                                    None,
                                    false,
                                    VideoThumbnailIndicator::PlayIcon,
                                    AudioThumbnailIndicator::default(),
                                    false,
                                    meter.then_some(0.7),
                                    &Default::default(),
                                    None,
                                    Some(&shown),
                                );
                            // The ROOT caller paints these bookmark decorations after the cell.
                            if let Some(time) = &layout.top_left.bookmark_time {
                                crate::ui_helpers::draw_overlay_bookmark_time_badge(
                                    ui.painter(),
                                    time,
                                    false,
                                );
                            }
                            if let Some(title) = &layout.bookmark_title {
                                crate::ui_helpers::draw_overlay_bookmark_title_badge(
                                    ui.painter(),
                                    title,
                                );
                            }
                            painted.video_progress.unwrap().paint(ui);
                        });
                    })
                },
            ));
            let shapes = &output.shapes;
            let palette = crate::os_theme::list_video_preview_progress_palette(
                ctx.global_style().visuals.dark_mode,
            );
            assert!(
                shapes[..shapes.len() - 2]
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(_)))
            );
            assert!(
                shapes[..shapes.len() - 2]
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Circle(_)))
            );
            assert!(
                matches!(&shapes[shapes.len()-2].shape,egui::Shape::Rect(r) if r.fill==palette.track)
            );
            assert!(
                matches!(&shapes[shapes.len()-1].shape,egui::Shape::Rect(r) if r.fill==palette.fill)
            );
        }
    }
}

fn paint_cell_with_video_preview(
    ui: &egui::Ui,
    rect: egui::Rect,
    is_selected: bool,
    is_checked: bool,
    is_spread_pair_cursor: bool,
    overlay_layout: &ThumbnailOverlayLayout,
    item: &GridItem,
    thumb: &ThumbnailState,
    rotation: crate::rotation_db::Rotation,
    // Some(tex) なら `ThumbnailState::Loaded.tex` の代わりにこちらを描画する
    // (色調補正済みサムネイルテクスチャ)。None または Loaded 以外なら生サムネ。
    adjusted_tex: Option<&egui::TextureHandle>,
    is_drive_list: bool,
    video_indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    is_cut: bool,
    resume_meter: Option<f32>,
    collect_hit_areas: bool,
    folder_background: &crate::folder_cell_background::FolderCellBackground,
    display_image: Option<&ThumbnailDisplayImage>,
    preview: Option<&super::list_video_preview::ShownFrame>,
) -> ThumbnailHitAreas {
    let preview = preview.filter(|_| matches!(item, GridItem::Video(_)));
    // Only the image is borrowed from the prior list. Every overlay still reads
    // the new item's real thumbnail state.
    let display_image = display_image.filter(|_| matches!(thumb, ThumbnailState::Pending));
    let mut hit_areas = ThumbnailHitAreas::default();
    let mut video_progress = None;
    if !ui.is_rect_visible(rect) {
        return hit_areas;
    }
    let mut record = |area: egui::Rect| {
        if collect_hit_areas {
            let area = area.intersect(rect).intersect(ui.clip_rect());
            if area.is_positive() {
                hit_areas.rects.push(area);
            }
        }
    };

    let base_painter = ui.painter();
    // Labels and placeholders also belong to this cell, including at the 32pt width floor.
    let mut content_painter = base_painter.with_clip_rect(rect);
    let content_opacity = if is_cut {
        crate::cut_clipboard::CUT_CONTENT_OPACITY
    } else {
        1.0
    };
    content_painter.multiply_opacity(content_opacity.clamp(0.0, 1.0));
    let painter = &content_painter;
    let padding = 4.0;
    let inner = rect.shrink(padding);
    let defer_primary_markers =
        overlay_layout.book_resume_meter.is_some() && resume_meter.is_some();
    // Custom lower captions outside ThumbnailOverlayLayout follow the same setting-owned shift.
    let caption_shift = egui::vec2(
        0.0,
        if overlay_layout.book_resume_meter.is_some() {
            -crate::thumb_overlay_layout::BOOK_RESUME_METER_RESERVE
        } else {
            0.0
        },
    );

    let mut protected = Vec::new();
    if overlay_layout.type_icon.is_some() {
        protected.extend(overlay_layout.badge_placements().map(|b| b.rect));
        protected.extend(overlay_layout.check);
        protected.extend(overlay_layout.book_resume_meter);
        if let GridItem::SearchContainer {
            representative: Some(_),
            ..
        } = item
            && matches!(thumb, ThumbnailState::Loaded { .. })
        {
            protected.push(search_caption_geometry(inner, true, caption_shift).label);
        }
    }
    let protected = protected.as_slice();
    let dark = ui.visuals().dark_mode;
    let name_text_color = if dark {
        egui::Color32::from_gray(210)
    } else {
        egui::Color32::from_gray(30)
    };
    let pending_placeholder_bg = if dark {
        egui::Color32::from_gray(50)
    } else {
        egui::Color32::from_gray(230)
    };

    // カーソル位置 (selected) もマルチ選択チェック済み (checked) も同じ青背景に。
    // カーソル位置を示す太い青枠は selected のときだけ付く (下の border 判定で分岐)。
    let bg = crate::folder_cell_background::cell_background(
        folder_background,
        item,
        is_drive_list,
        dark,
        is_selected,
        is_checked,
    );
    base_painter.rect_filled(rect, 2.0, bg);

    match item {
        GridItem::Folder(_) => match thumb {
            ThumbnailState::Pending if display_image.is_some() => {
                let image = display_image.unwrap();
                record(draw_thumb_view(
                    painter,
                    inner,
                    &image.tex,
                    image.view,
                    image.rotation,
                ));
            }
            ThumbnailState::Loaded { tex, .. } => {
                let use_tex = adjusted_tex.unwrap_or(tex);
                record(draw_thumb_texture(painter, inner, use_tex, thumb, rotation));
            }
            ThumbnailState::Pending
            | ThumbnailState::Evicted
            | ThumbnailState::NoArt
            | ThumbnailState::Failed => {
                // Icon-only folders own the same inner display area used for drawing.
                record(inner);
                if is_drive_list {
                    record(paint_marker_shapes(
                        painter,
                        drive_icon_shapes(inner, dark),
                        rect,
                        protected,
                    ));
                } else {
                    record(paint_primary_caption(
                        painter,
                        inner.center() - egui::vec2(0.0, 14.0),
                        egui::Align2::CENTER_CENTER,
                        "📁",
                        egui::FontId::proportional(42.0),
                        egui::Color32::from_rgb(220, 170, 30),
                        protected,
                        rect,
                    ));
                }
            }
        },
        GridItem::Image(_) => {
            draw_thumb(
                painter,
                inner,
                thumb,
                rotation,
                dark,
                adjusted_tex,
                &mut record,
                protected,
                display_image,
            );
        }
        GridItem::Video(_) => {
            if let Some(preview) = preview {
                let image_rect = draw_thumb_texture(
                    painter,
                    inner,
                    &preview.texture,
                    &ThumbnailState::Pending,
                    rotation,
                );
                record(image_rect);
                video_progress = preview_progress_geometry(
                    inner,
                    ui.ctx().pixels_per_point(),
                    preview.media_secs,
                    preview.duration_secs,
                );
            } else {
                match thumb {
                    ThumbnailState::Pending if display_image.is_some() => {
                        let image = display_image.unwrap();
                        record(draw_thumb_view(
                            painter,
                            inner,
                            &image.tex,
                            image.view,
                            image.rotation,
                        ));
                    }
                    ThumbnailState::Loaded { tex, .. } => {
                        // 動画サムネは補正対象外 (adjusted_tex は常に None)
                        record(draw_thumb_texture(painter, inner, tex, thumb, rotation));
                    }
                    ThumbnailState::Pending | ThumbnailState::Evicted => {
                        painter.rect_filled(inner, 2.0, egui::Color32::from_gray(40));
                        record(inner);
                        record(paint_primary_caption(
                            painter,
                            inner.center(),
                            egui::Align2::CENTER_CENTER,
                            "動画",
                            egui::FontId::proportional(12.0),
                            egui::Color32::from_gray(160),
                            protected,
                            rect,
                        ));
                    }
                    ThumbnailState::NoArt | ThumbnailState::Failed => {
                        painter.rect_filled(inner, 2.0, egui::Color32::from_gray(40));
                        record(inner);
                    }
                }
            }
            if preview.is_none()
                && !defer_primary_markers
                && !is_cut
                && video_thumbnail_indicator_parts(item, video_indicator).play_icon
            {
                let play_rect = video_play_rect(inner);
                let r = play_rect.width() * 0.5;
                record(paint_marker_shapes(
                    painter,
                    crate::ui_helpers::play_icon_shapes(inner.center(), r),
                    rect,
                    protected,
                ));
            }
        }
        GridItem::Audio(_) => {
            if let Some(image) = display_image {
                record(draw_thumb_view(
                    painter,
                    inner,
                    &image.tex,
                    image.view,
                    image.rotation,
                ));
            } else if let ThumbnailState::Loaded { tex, .. } = thumb {
                record(draw_thumb_texture(painter, inner, tex, thumb, rotation));
            } else {
                painter.rect_filled(inner, 2.0, pending_placeholder_bg);
                record(inner);
            }
            if !defer_primary_markers {
                let parts = audio_thumbnail_indicator_parts(item, thumb, audio_indicator);
                let mark_rect = if matches!(thumb, ThumbnailState::Loaded { .. }) {
                    egui::Rect::from_center_size(
                        inner.center(),
                        egui::vec2(48.0, 48.0).min(inner.size()),
                    )
                } else {
                    inner
                };
                if parts.music_icon {
                    record(paint_marker_shapes(
                        painter,
                        crate::ui_helpers::music_icon_shapes(mark_rect, dark),
                        rect,
                        protected,
                    ));
                }
            }
        }
        GridItem::ZipImage { .. } | GridItem::PdfPage { .. } => {
            draw_thumb(
                painter,
                inner,
                thumb,
                rotation,
                dark,
                adjusted_tex,
                &mut record,
                protected,
                display_image,
            );
        }
        GridItem::ZipFile(_) | GridItem::PdfFile(_) => {
            let icon = if matches!(item, GridItem::ZipFile(_)) {
                "📦"
            } else {
                "📄"
            };
            match thumb {
                ThumbnailState::Pending if display_image.is_some() => {
                    let image = display_image.unwrap();
                    record(draw_thumb_view(
                        painter,
                        inner,
                        &image.tex,
                        image.view,
                        image.rotation,
                    ));
                }
                ThumbnailState::Loaded { tex, .. } => {
                    // ZipFile/PdfFile の代表サムネは補正対象外 (adjusted_tex は常に None)
                    record(draw_thumb_texture(painter, inner, tex, thumb, rotation));
                }
                ThumbnailState::Pending
                | ThumbnailState::Evicted
                | ThumbnailState::NoArt
                | ThumbnailState::Failed => {
                    painter.rect_filled(inner, 2.0, pending_placeholder_bg);
                    record(inner);
                    record(paint_primary_caption(
                        painter,
                        inner.center(),
                        egui::Align2::CENTER_CENTER,
                        icon,
                        egui::FontId::proportional(32.0),
                        egui::Color32::from_gray(120),
                        protected,
                        rect,
                    ));
                }
            }
        }
        GridItem::ConvertibleArchive { .. } => {
            // RAR / 7z / LZH: 有効な変換キャッシュ ZIP があれば、その先頭画像 / ピン画像を
            // 表示する。未変換・キャッシュ失効時は汎用アーカイブアイコンへフォールバック。
            match thumb {
                ThumbnailState::Pending if display_image.is_some() => {
                    let image = display_image.unwrap();
                    record(draw_thumb_view(
                        painter,
                        inner,
                        &image.tex,
                        image.view,
                        image.rotation,
                    ));
                }
                ThumbnailState::Loaded { tex, .. } => {
                    record(draw_thumb_texture(painter, inner, tex, thumb, rotation));
                }
                ThumbnailState::Pending
                | ThumbnailState::Evicted
                | ThumbnailState::NoArt
                | ThumbnailState::Failed => {
                    painter.rect_filled(inner, 2.0, pending_placeholder_bg);
                    record(inner);
                    record(paint_primary_caption(
                        painter,
                        inner.center(),
                        egui::Align2::CENTER_CENTER,
                        "🗜",
                        egui::FontId::proportional(32.0),
                        egui::Color32::from_gray(120),
                        protected,
                        rect,
                    ));
                }
            }
        }
        GridItem::ZipDir { is_archive, .. } => {
            // ネスト ZIP ツリーの子コンテナ (v1.3.0)。内側アーカイブは ZipFile 風
            // (📦 + ZIP バッジ + 下部ファイル名)、ただのサブフォルダは Folder 風
            // (📁 + フォルダ名バッジ) に描く。代表サムネがロード済みならそれを使う。
            if *is_archive {
                match thumb {
                    ThumbnailState::Pending if display_image.is_some() => {
                        let image = display_image.unwrap();
                        record(draw_thumb_view(
                            painter,
                            inner,
                            &image.tex,
                            image.view,
                            image.rotation,
                        ));
                    }
                    ThumbnailState::Loaded { tex, .. } => {
                        record(draw_thumb_texture(painter, inner, tex, thumb, rotation));
                    }
                    ThumbnailState::Pending
                    | ThumbnailState::Evicted
                    | ThumbnailState::NoArt
                    | ThumbnailState::Failed => {
                        painter.rect_filled(inner, 2.0, pending_placeholder_bg);
                        record(inner);
                        record(paint_primary_caption(
                            painter,
                            inner.center(),
                            egui::Align2::CENTER_CENTER,
                            "📦",
                            egui::FontId::proportional(32.0),
                            egui::Color32::from_gray(120),
                            protected,
                            rect,
                        ));
                    }
                }
            } else {
                match thumb {
                    ThumbnailState::Pending if display_image.is_some() => {
                        let image = display_image.unwrap();
                        record(draw_thumb_view(
                            painter,
                            inner,
                            &image.tex,
                            image.view,
                            image.rotation,
                        ));
                    }
                    ThumbnailState::Loaded { tex, .. } => {
                        record(draw_thumb_texture(painter, inner, tex, thumb, rotation));
                    }
                    ThumbnailState::Pending
                    | ThumbnailState::Evicted
                    | ThumbnailState::NoArt
                    | ThumbnailState::Failed => {
                        record(inner);
                        record(paint_primary_caption(
                            painter,
                            inner.center() - egui::vec2(0.0, 14.0),
                            egui::Align2::CENTER_CENTER,
                            "📁",
                            egui::FontId::proportional(42.0),
                            egui::Color32::from_rgb(220, 170, 30),
                            protected,
                            rect,
                        ));
                    }
                }
            }
        }
        GridItem::SearchContainer {
            path,
            kind,
            hit_count,
            representative,
        } => {
            let (icon, label_color) = match kind {
                crate::grid_item::SearchContainerKind::Folder => (
                    "📁",
                    crate::folder_cell_background::search_folder_path_color(dark),
                ),
                crate::grid_item::SearchContainerKind::Zip => (
                    "📦",
                    if dark {
                        egui::Color32::from_rgb(220, 200, 150)
                    } else {
                        egui::Color32::from_rgb(130, 90, 30)
                    },
                ),
            };

            // 代表サムネがあって GPU テクスチャがロード済みなら、セル上部にサムネ、
            // 下部に少し背景色の付いたボックスで「フォルダ階層 + ヒット件数」を出す。
            // 未ロード / 代表サムネなしのときは従来どおりアイコン + 階層パスで埋める
            // (サムネが読み込まれるまでの placeholder)。
            let thumb_loaded =
                representative.is_some() && matches!(thumb, ThumbnailState::Loaded { .. });

            let geometry = search_caption_geometry(inner, thumb_loaded, caption_shift);
            if thumb_loaded {
                let thumb_rect = geometry.thumb;
                if let ThumbnailState::Loaded { tex, .. } = thumb {
                    // 代表サムネは色調補正対象外 (adjusted_tex は常に None)
                    record(draw_thumb_texture(
                        painter, thumb_rect, tex, thumb, rotation,
                    ));
                }
                // 種別アイコン (小) を左上隅に重ねて Folder/ZIP を示す
                let badge_size = geometry.marker_font;

                // 下部の「少し背景色を付けたボックス」: ユーザー要望どおりフォルダ名を
                // サムネから切り離して読みやすくする。
                let label_rect = geometry.label;
                let label_bg = if dark {
                    egui::Color32::from_rgb(38, 42, 50)
                } else {
                    egui::Color32::from_rgb(240, 240, 246)
                };
                if overlay_layout.book_resume_meter.is_some() {
                    painter.rect_filled(label_rect, 3.0, label_bg);
                }
                let marker = paint_primary_caption(
                    painter,
                    geometry.marker,
                    egui::Align2::LEFT_TOP,
                    icon,
                    egui::FontId::proportional(badge_size),
                    label_color,
                    protected,
                    rect,
                );
                if overlay_layout.book_resume_meter.is_none() {
                    painter.rect_filled(label_rect, 3.0, label_bg);
                }

                record(marker);
                record(label_rect);
                let badge_font = geometry.count_font;
                let text_rect = geometry.path;
                let path_str = path.to_string_lossy();
                let components = crate::ui_helpers::split_path_components(&path_str);
                let max_font = geometry.path_max_font;
                record(paint_lower_path(
                    painter,
                    text_rect,
                    &components,
                    label_color,
                    max_font,
                    geometry.path_min_font,
                    Some(marker),
                    overlay_layout.book_resume_meter.map(|band| (band, rect)),
                    overlay_layout.type_icon.as_ref().map(|icon| icon.rect),
                ));
                let badge_text = format!("{} 枚", hit_count);
                let badge_color = crate::folder_cell_background::search_count_color(dark);
                record(paint_lower_caption(
                    painter,
                    geometry.count,
                    egui::Align2::RIGHT_BOTTOM,
                    &badge_text,
                    egui::FontId::proportional(badge_font),
                    badge_color,
                    Some(marker),
                    overlay_layout.book_resume_meter.map(|band| (band, rect)),
                    overlay_layout.type_icon.as_ref().map(|icon| icon.rect),
                ));
            } else {
                // 代表サムネなし or 未ロード: 従来どおりアイコン + 階層パス + バッジ
                // (日付フォルダ `2025-01-01` 等を単独で識別できるよう階層を多行表示)
                let icon_size = geometry.marker_font;
                let marker = paint_primary_caption(
                    painter,
                    geometry.marker,
                    egui::Align2::CENTER_CENTER,
                    icon,
                    egui::FontId::proportional(icon_size),
                    label_color,
                    protected,
                    rect,
                );
                record(marker);
                let badge_font = geometry.count_font;
                // Reserve from the bottom; translating the entire hierarchy
                // rectangle would put the terminal name inside the fixed icon.
                let text_rect = geometry.path;
                let path_str = path.to_string_lossy();
                let components = crate::ui_helpers::split_path_components(&path_str);
                let max_font = geometry.path_max_font;
                record(paint_lower_path(
                    painter,
                    text_rect,
                    &components,
                    label_color,
                    max_font,
                    geometry.path_min_font,
                    Some(marker),
                    overlay_layout.book_resume_meter.map(|band| (band, rect)),
                    overlay_layout.type_icon.as_ref().map(|icon| icon.rect),
                ));
                let badge_text = format!("{} 枚", hit_count);
                let badge_color = crate::folder_cell_background::search_count_color(dark);
                record(paint_lower_caption(
                    painter,
                    geometry.count,
                    egui::Align2::RIGHT_BOTTOM,
                    &badge_text,
                    egui::FontId::proportional(badge_font),
                    badge_color,
                    Some(marker),
                    overlay_layout.book_resume_meter.map(|band| (band, rect)),
                    overlay_layout.type_icon.as_ref().map(|icon| icon.rect),
                ));
            }
        }
        GridItem::Stack { .. } => {
            // ファイル名スタックの集約セル: 代表画像を通常サムネと同様に描き、
            // 右上に枚数バッジ (= スタックの目印)。単独グループは GridItem::Image で
            // 描かれるのでここには来ない (= count は常に 2 以上)。
            draw_thumb(
                painter,
                inner,
                thumb,
                rotation,
                dark,
                adjusted_tex,
                &mut record,
                protected,
                display_image,
            );
        }
        GridItem::CollectionPlaceholder { path, reason, .. } => {
            let bg = if dark {
                egui::Color32::from_rgb(52, 45, 45)
            } else {
                egui::Color32::from_rgb(244, 235, 235)
            };
            let fg = if dark {
                egui::Color32::from_rgb(235, 165, 165)
            } else {
                egui::Color32::from_rgb(145, 55, 55)
            };
            painter.rect_filled(inner, 3.0, bg);
            record(inner);
            let marker = paint_primary_caption(
                painter,
                inner.center() - egui::vec2(0.0, 10.0),
                egui::Align2::CENTER_CENTER,
                "?",
                egui::FontId::proportional((inner.height() * 0.24).clamp(22.0, 46.0)),
                fg,
                protected,
                rect,
            );
            record(marker);
            record(paint_lower_caption(
                painter,
                placeholder_caption_positions(inner, caption_shift)[0],
                egui::Align2::CENTER_BOTTOM,
                path.file_name()
                    .unwrap_or_else(|| path.as_os_str())
                    .to_string_lossy(),
                egui::FontId::proportional(12.0),
                fg,
                Some(marker),
                overlay_layout.book_resume_meter.map(|band| (band, rect)),
                overlay_layout.type_icon.as_ref().map(|icon| icon.rect),
            ));
            record(paint_lower_caption(
                painter,
                placeholder_caption_positions(inner, caption_shift)[1],
                egui::Align2::CENTER_BOTTOM,
                reason.label(),
                egui::FontId::proportional(11.0),
                fg,
                Some(marker),
                overlay_layout.book_resume_meter.map(|band| (band, rect)),
                overlay_layout.type_icon.as_ref().map(|icon| icon.rect),
            ));
        }
    }

    let meter = thumbnail_resume_meter_rect(painter, overlay_layout);
    paint_thumbnail_resume_meter(ui, rect, meter, resume_meter, is_cut);
    if resume_meter.is_some() {
        if let Some(meter) = meter {
            record(meter);
        }
    }
    for badge in overlay_layout.badge_placements() {
        record(badge.rect);
        if collect_hit_areas && badge.kind != crate::thumb_overlay_layout::BadgeKind::TypeIcon {
            record(thumbnail_badge_ink_rect(painter, badge));
        }
    }
    if let Some(check) = overlay_layout.check {
        record(check);
    }
    // 固定帯と接する極小セルでも、媒体アイコンと切り取りマークを隠さない。
    // 位置・大きさ・内容のopacityは従来どおり。
    if defer_primary_markers
        && preview.is_none()
        && matches!(item, GridItem::Video(_))
        && !is_cut
        && video_thumbnail_indicator_parts(item, video_indicator).play_icon
    {
        let play_rect = video_play_rect(inner);
        let r = play_rect.width() * 0.5;
        record(paint_marker_shapes(
            painter,
            crate::ui_helpers::play_icon_shapes(inner.center(), r),
            rect,
            protected,
        ));
    }
    if defer_primary_markers && matches!(item, GridItem::Audio(_)) {
        let parts = audio_thumbnail_indicator_parts(item, thumb, audio_indicator);
        let mark_rect = if matches!(thumb, ThumbnailState::Loaded { .. }) {
            egui::Rect::from_center_size(inner.center(), egui::vec2(48.0, 48.0).min(inner.size()))
        } else {
            inner
        };
        if parts.music_icon {
            record(paint_marker_shapes(
                painter,
                crate::ui_helpers::music_icon_shapes(mark_rect, dark),
                rect,
                protected,
            ));
        }
    }
    let painter = base_painter;
    if is_cut {
        if let Some((center, radius)) = cut_badge_geometry(inner) {
            record(paint_marker_shapes(
                painter,
                cut_badge_shapes(center, radius),
                rect,
                protected,
            ));
        }
    }
    let painter = &content_painter;

    if let Some(placement) = overlay_layout.stack_count.as_ref() {
        draw_stack_count_badge(painter, placement);
    }

    if let Some(placement) = overlay_layout.top_left.upscaled_video.as_ref() {
        crate::ui_helpers::draw_overlay_upscaled_video_badge(painter, placement);
    }
    for placement in &overlay_layout.top_left.edit_badges {
        match placement.kind {
            crate::thumb_overlay_layout::BadgeKind::Edit(kind) => {
                crate::ui_helpers::draw_overlay_edit_badge(painter, placement, kind);
            }
            crate::thumb_overlay_layout::BadgeKind::EditOverflow => {
                crate::ui_helpers::draw_overlay_edit_overflow_badge(painter, placement);
            }
            _ => {}
        }
    }
    if let Some(placement) = overlay_layout.top_left.tag.as_ref() {
        crate::ui_helpers::draw_overlay_tag_badge(painter, placement);
    }

    if let Some(placement) = overlay_layout.type_icon.as_ref() {
        crate::ui_details_icon::draw_thumbnail_type_icon(
            painter,
            placement.rect,
            item,
            ui.visuals(),
        );
    }
    if let Some(placement) = overlay_layout.bottom_left.container.as_ref() {
        match placement.kind {
            crate::thumb_overlay_layout::BadgeKind::BottomContainer(
                BottomContainerKind::Folder,
            ) => crate::ui_helpers::draw_overlay_folder_badge(painter, placement),
            crate::thumb_overlay_layout::BadgeKind::BottomContainer(
                BottomContainerKind::Format(kind),
            ) => crate::ui_helpers::draw_overlay_format_badge(painter, placement, kind),
            _ => {}
        }
    }
    if let Some(placement) = overlay_layout.bottom_left.filename.as_ref() {
        crate::ui_helpers::draw_cell_filename(painter, placement, name_text_color, dark);
    }
    if let Some(placement) = overlay_layout.bottom_left.rating.as_ref() {
        crate::ui_helpers::draw_overlay_rating_badge(
            painter,
            placement,
            item.is_container_ratable(),
        );
    }

    if let Some(placement) = overlay_layout.page_count.as_ref() {
        crate::ui_helpers::draw_overlay_media_duration_badge(painter, placement);
    }
    if let Some(placement) = overlay_layout.media_duration.as_ref() {
        crate::ui_helpers::draw_overlay_media_duration_badge(painter, placement);
    }
    if let Some(placement) = overlay_layout.filter_match_count.as_ref() {
        draw_filter_match_badge(painter, placement);
    }
    let painter = base_painter;
    let border = if is_selected {
        egui::Stroke::new(2.0, egui::Color32::from_rgb(60, 120, 220))
    } else {
        egui::Stroke::new(
            1.0,
            if dark {
                egui::Color32::from_gray(70)
            } else {
                egui::Color32::from_gray(200)
            },
        )
    };
    painter.rect_stroke(rect, 2.0, border, egui::StrokeKind::Middle);
    if is_spread_pair_cursor && !is_selected {
        draw_spread_pair_cursor(painter, rect, ui.visuals());
    }

    // チェックマークオーバーレイ
    if let Some(check_rect) = overlay_layout.check {
        let check_r = check_rect.width() * 0.5;
        let check_center = check_rect.center();
        painter.circle_filled(check_center, check_r, egui::Color32::from_rgb(40, 140, 40));
        // チェックマーク (✓)
        let s = check_r * 0.55;
        let stroke = egui::Stroke::new(2.5_f32.min(check_r * 0.35), egui::Color32::WHITE);
        painter.line_segment(
            [
                egui::pos2(check_center.x - s * 0.6, check_center.y),
                egui::pos2(check_center.x - s * 0.1, check_center.y + s * 0.5),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(check_center.x - s * 0.1, check_center.y + s * 0.5),
                egui::pos2(check_center.x + s * 0.7, check_center.y - s * 0.5),
            ],
            stroke,
        );
    }
    hit_areas.video_progress = video_progress;
    hit_areas
}

pub(crate) fn draw_grid_drop_target(
    painter: &egui::Painter,
    rect: egui::Rect,
    visuals: &egui::Visuals,
) {
    painter.rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(2.0, visuals.selection.stroke.color),
        egui::StrokeKind::Middle,
    );
}

/// Draw the cut-state marker independently from faded item content and interaction overlays.
///
/// Painter primitives keep the scissors recognizable without relying on an installed glyph.
pub(crate) fn draw_cut_badge(painter: &egui::Painter, rect: egui::Rect) -> egui::Rect {
    let Some((center, radius)) = cut_badge_geometry(rect) else {
        return egui::Rect::NOTHING;
    };
    paint_cut_badge(painter, center, radius)
}

fn cut_badge_geometry(rect: egui::Rect) -> Option<(egui::Pos2, f32)> {
    let side = rect.width().min(rect.height());
    if !side.is_finite() || side < 8.0 {
        return None;
    }
    let radius = (side * 0.18).clamp(7.0, 26.0).min(side * 0.46);
    let center = rect.center();
    Some((center, radius))
}

fn paint_cut_badge(painter: &egui::Painter, center: egui::Pos2, radius: f32) -> egui::Rect {
    let bounds = egui::Rect::from_center_size(center, egui::Vec2::splat(radius * 2.0));
    paint_marker_shapes(painter, cut_badge_shapes(center, radius), bounds, &[])
}
fn cut_badge_shapes(center: egui::Pos2, radius: f32) -> Vec<egui::Shape> {
    let mut shapes = Vec::new();

    shapes.push(egui::Shape::circle_filled(
        center,
        radius,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 190),
    ));

    let stroke_width = (radius * 0.13).clamp(1.2, 2.4);
    let stroke = egui::Stroke::new(stroke_width, egui::Color32::WHITE);
    let upper_handle = center + egui::vec2(-radius * 0.36, -radius * 0.28);
    let lower_handle = center + egui::vec2(-radius * 0.36, radius * 0.28);
    let handle_radius = (radius * 0.19).max(1.5);
    shapes.push(egui::Shape::circle_stroke(
        upper_handle,
        handle_radius,
        stroke,
    ));
    shapes.push(egui::Shape::circle_stroke(
        lower_handle,
        handle_radius,
        stroke,
    ));
    let pivot = center + egui::vec2(-radius * 0.06, 0.0);
    shapes.push(egui::Shape::line_segment(
        [
            upper_handle + egui::vec2(handle_radius * 0.75, handle_radius * 0.65),
            center + egui::vec2(radius * 0.56, radius * 0.40),
        ],
        stroke,
    ));
    shapes.push(egui::Shape::line_segment(
        [
            lower_handle + egui::vec2(handle_radius * 0.75, -handle_radius * 0.65),
            center + egui::vec2(radius * 0.56, -radius * 0.40),
        ],
        stroke,
    ));
    shapes.push(egui::Shape::circle_filled(
        pivot,
        (stroke_width * 0.78).max(1.0),
        egui::Color32::WHITE,
    ));
    shapes
}

pub(crate) fn draw_spread_pair_cursor(
    painter: &egui::Painter,
    rect: egui::Rect,
    visuals: &egui::Visuals,
) {
    let rect = rect.shrink(3.0);
    if rect.width() <= 4.0 || rect.height() <= 4.0 {
        return;
    }
    let color = if visuals.dark_mode {
        egui::Color32::from_rgb(130, 185, 255)
    } else {
        egui::Color32::from_rgb(35, 95, 210)
    };
    let stroke = egui::Stroke::new(2.0, color);
    draw_dashed_segment(painter, rect.left_top(), rect.right_top(), stroke);
    draw_dashed_segment(painter, rect.right_top(), rect.right_bottom(), stroke);
    draw_dashed_segment(painter, rect.right_bottom(), rect.left_bottom(), stroke);
    draw_dashed_segment(painter, rect.left_bottom(), rect.left_top(), stroke);
}

fn draw_dashed_segment(
    painter: &egui::Painter,
    start: egui::Pos2,
    end: egui::Pos2,
    stroke: egui::Stroke,
) {
    let delta = end - start;
    let len = delta.length();
    if len <= 0.1 {
        return;
    }
    let dir = delta / len;
    let dash = 7.0;
    let gap = 5.0;
    let mut pos = 0.0;
    while pos < len {
        let next = (pos + dash).min(len);
        painter.line_segment([start + dir * pos, start + dir * next], stroke);
        pos += dash + gap;
    }
}

fn draw_filter_match_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) {
    let bg_rect = placement.rect;
    painter.rect_filled(bg_rect, 3.0, egui::Color32::from_rgb(0xE6, 0x7E, 0x22));
    let galley = painter.layout_no_wrap(
        placement.text.clone(),
        egui::FontId::proportional(placement.style.font_size),
        egui::Color32::WHITE,
    );
    painter.galley(placement.text_pos(), galley, egui::Color32::WHITE);
}

pub(crate) fn primary_grid_tag_for_badge(tags: &[String]) -> Option<&str> {
    tags.iter()
        .find(|tag| tag.starts_with('#'))
        .or_else(|| tags.first())
        .map(String::as_str)
}

pub(crate) fn grid_tag_badge_hit_rect(layout: &ThumbnailOverlayLayout) -> Option<egui::Rect> {
    layout.top_left.tag.as_ref().map(|placement| placement.rect)
}

#[cfg(test)]
mod thumbnail_name_style_tests {
    use super::*;
    use crate::thumb_overlay_layout::{BadgeKind, ThumbnailNameStyle};
    use egui::emath::GuiRounding;

    fn is_name(kind: BadgeKind) -> bool {
        matches!(
            kind,
            BadgeKind::Filename | BadgeKind::BottomContainer(BottomContainerKind::Folder)
        )
    }

    #[test]
    fn thumbnail_name_style_real_painter_matches_layout_ink_and_hit_areas() {
        let name = "旅先で撮影した桜と青空と山並みの写真と長い英数字abcdefghijklmnopを集めた作品集";
        for dark in [false, true] {
            for dpi in [1.0, 1.25, 1.5, 2.0] {
                let ctx = egui::Context::default();
                ctx.set_pixels_per_point(dpi);
                crate::ui_fonts::configure_fonts(&ctx);
                crate::os_theme::apply_resolved(
                    &ctx,
                    if dark {
                        crate::os_theme::ResolvedTheme::Dark
                    } else {
                        crate::os_theme::ResolvedTheme::Light
                    },
                );
                for (item, loaded) in [
                    (GridItem::Folder(name.into()), true),
                    (GridItem::Folder(name.into()), false),
                    (GridItem::ZipFile(format!("{name}.zip").into()), true),
                    (GridItem::PdfFile(format!("{name}.pdf").into()), true),
                    (GridItem::Video(format!("{name}.mp4").into()), true),
                    (GridItem::Audio(format!("{name}.flac").into()), true),
                ] {
                    for name_style in [
                        ThumbnailNameStyle::default(),
                        ThumbnailNameStyle {
                            font_scale: 1.5,
                            max_lines: 3,
                            prioritize_width: false,
                            include_image_names: false,
                        },
                        ThumbnailNameStyle {
                            prioritize_width: true,
                            ..Default::default()
                        },
                        ThumbnailNameStyle {
                            font_scale: 1.5,
                            max_lines: 3,
                            prioritize_width: true,
                            include_image_names: false,
                        },
                    ] {
                        let mut output = None;
                        let mut expected = Vec::new();
                        for _ in 0..2 {
                            output =
                                Some(crate::test_ui::headless_paint_output(ctx.run_pass(
                                    egui::RawInput::default(),
                                    |ctx| {
                                        ctx.root_ui(|root_ui| {
                                            egui::CentralPanel::default().show(root_ui, |ui| {
                                                let cell = egui::Rect::from_min_size(
                                                    egui::pos2(20.3, 20.7),
                                                    egui::vec2(240.0, 220.0),
                                                );
                                                let thumb = if loaded {
                                                    snapshot_thumbnail(
                                                        ctx,
                                                        "thumbnail-name-style-test",
                                                    )
                                                } else {
                                                    ThumbnailState::Failed
                                                };
                                                let tags = vec!["#旅先".to_owned()];
                                                let make_layout =
                                                    |name_style| {
                                                        layout_cell_overlays(
                                                ui.painter(), cell, EditBadgeFlags::default(), 4,
                                                &item, &thumb, &tags, None, None, false,
                                                VideoThumbnailIndicator::BottomLeftBadge,
                                                AudioThumbnailIndicator::default(), false, None,
                                                None, None, true, name_style,
                                            false,
                                            false,
                                            )
                                                    };
                                                let baseline =
                                                    make_layout(ThumbnailNameStyle::default());
                                                let layout = make_layout(name_style);
                                                let areas = draw_cell_with_hit_areas(
                                                    ui,
                                                    cell,
                                                    false,
                                                    false,
                                                    false,
                                                    &layout,
                                                    &item,
                                                    &thumb,
                                                    crate::rotation_db::Rotation::None,
                                                    None,
                                                    false,
                                                    VideoThumbnailIndicator::BottomLeftBadge,
                                                    AudioThumbnailIndicator::default(),
                                                    false,
                                                    Some(0.4),
                                                    &crate::folder_cell_background::FolderCellBackground::default(),
                                                );
                                                expected.clear();
                                                for badge in layout.badge_placements() {
                                                    if !is_name(badge.kind) {
                                                        let previous = baseline
                                                            .badge_placements()
                                                            .find(|other| other.kind == badge.kind)
                                                            .expect(
                                                                "unscaled badge remains present",
                                                            );
                                                        assert_eq!(badge.style, previous.style);
                                                        continue;
                                                    }
                                                    let previous = baseline
                                                        .badge_placements()
                                                        .find(|other| other.kind == badge.kind)
                                                        .expect("default name is present");
                                                    assert!(
                                                        (badge.style.font_size
                                                            - previous.style.font_size
                                                                * name_style.font_scale)
                                                            .abs()
                                                            < 0.001
                                                    );
                                                    let ink = thumbnail_badge_ink_rect(
                                                        ui.painter(),
                                                        badge,
                                                    );
                                                    assert!(
                                                        cell.contains_rect(ink),
                                                        "{item:?}: {badge:?}, ink={ink:?}"
                                                    );
                                                    assert!(
                                                        !layout
                                                            .book_resume_meter
                                                            .unwrap()
                                                            .intersects(ink)
                                                    );
                                                    for other in layout
                                                        .badge_placements()
                                                        .filter(|other| other.kind != badge.kind)
                                                    {
                                                        assert!(
                                                            !other.rect.intersects(ink),
                                                            "name ink intersects {other:?}"
                                                        );
                                                    }
                                                    assert!(areas.rects.contains(&badge.rect));
                                                    assert!(areas.rects.contains(&ink));
                                                    assert!(areas.contains(ink.center()));
                                                    if name_style.max_lines == 1 {
                                                        assert_eq!(badge.text.lines().count(), 1);
                                                    } else {
                                                        assert_eq!(
                                                            badge.text.lines().count(),
                                                            3,
                                                            "{badge:?}"
                                                        );
                                                        assert!(badge.text.ends_with('…'));
                                                        assert!(
                                                            badge
                                                                .text
                                                                .chars()
                                                                .filter(|c| *c != '\n')
                                                                .count()
                                                                > 18,
                                                            "{item:?}: {badge:?}"
                                                        );
                                                    }
                                                    expected.push((badge.clone(), ink));
                                                }
                                                assert_eq!(
                                                    expected.len(),
                                                    1,
                                                    "name missing for {item:?}"
                                                );
                                            });
                                        });
                                    },
                                )));
                        }
                        let output = output.unwrap();
                        for (badge, ink) in &expected {
                            let painted = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Text(text) if text.galley.text() == badge.text => {
                                        Some((shape.clip_rect, text))
                                    }
                                    _ => None,
                                })
                                .expect(
                                    "layout name must be painted by the production cell renderer",
                                );
                            assert_eq!(painted.1.galley.rows.len(), badge.text.lines().count());
                            let painted_ink = painted
                                .1
                                .galley
                                .mesh_bounds
                                .translate(painted.1.pos.round_to_pixels(dpi).to_vec2());
                            assert_eq!(painted_ink, *ink);
                            assert!(painted.0.contains_rect(painted_ink));
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod book_resume_meter_tests {
    use super::*;
    use crate::book_resume_db::ReadingMeterValue;

    fn solid_thumbnail(
        ctx: &egui::Context,
        dims: [usize; 2],
        color: egui::Color32,
    ) -> ThumbnailState {
        ThumbnailState::loaded_raster(
            crate::ui_helpers::load_snapshot_texture(
                ctx,
                format!("meter-solid-{dims:?}-{color:?}"),
                egui::ColorImage::new(dims, vec![color; dims[0] * dims[1]]),
                Default::default(),
            ),
            crate::thumb_loader::ThumbLoadOrigin::SourceIntrinsic,
            false,
            128,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((999, 17)),
            None,
        )
    }

    #[test]
    fn thumbnail_resume_meter_reserved_band_is_fixed_across_kinds_dpi_and_fraction() {
        for dpi in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(dpi);
            crate::ui_fonts::configure_fonts(&ctx);
            for width in [32.0, 48.0, 140.0, 240.0] {
                let mut band = None;
                for item in [
                    GridItem::Folder("本gyjpq".into()),
                    GridItem::ZipFile("book.zip".into()),
                    GridItem::PdfFile("book.pdf".into()),
                    GridItem::Video("ACRN0049_HD.wmv".into()),
                    GridItem::Audio("song.flac".into()),
                    GridItem::Image("image.png".into()),
                ] {
                    let mut labels = None;
                    for fraction in [None, Some(0.4), Some(1.0)] {
                        let mut output = None;
                        for _ in 0..2 {
                            output=Some(crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(),|ctx| {ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui,|ui| {
                            let cell=egui::Rect::from_min_size(egui::pos2(20.3,20.7),egui::vec2(width,width));
                            let layout=layout_cell_overlays(ui.painter(),cell,EditBadgeFlags::default(),4,&item,&ThumbnailState::Pending,&[],None, None,false,
                                VideoThumbnailIndicator::PlayIcon,AudioThumbnailIndicator::default(), false,None,Some("22:35"),None,true,
                                crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                false,
                                false,
                                );
                            let raw=layout.book_resume_meter.unwrap(); let meter=thumbnail_resume_meter_rect(ui.painter(),&layout).unwrap();
                            assert_eq!(raw.height(),9.0); assert_eq!(raw.min.x,cell.min.x+4.0);assert_eq!(raw.max.x,cell.max.x-4.0);
                            assert!((meter.height()*dpi-(9.0_f32*dpi).floor()).abs()<0.001);
                            assert!(layout.badge_placements().all(|b| !b.rect.intersects(meter)));
                            for b in layout.badge_placements() { assert!(!thumbnail_badge_ink_rect(ui.painter(),b).intersects(meter)); }
                            if let Some(band)=band {assert_eq!(meter,band);}else{band=Some(meter);}
                            let placements:Vec<_>=layout.badge_placements().cloned().collect();
                            if let Some(labels)=&labels{assert_eq!(&placements,labels);}else{labels=Some(placements);}
                            draw_cell(ui,cell,false,false,false,&layout,&item,&ThumbnailState::Pending,crate::rotation_db::Rotation::None,None,false,
                                VideoThumbnailIndicator::PlayIcon,AudioThumbnailIndicator::default(), false,fraction,&crate::folder_cell_background::FolderCellBackground::default(),);
                            if width==140.0 && fraction==Some(0.4) && matches!(item,GridItem::Video(_)) {eprintln!("reserved-meter-measure dpi={dpi} cell={cell:?} meter={meter:?} pixels={}",meter.height()*dpi);}
                        }));})));
                        }
                        let palette = crate::os_theme::book_resume_meter_palette(
                            ctx.global_style().visuals.dark_mode,
                        );
                        let tracks=output.unwrap().shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==palette.track)).count();
                        assert_eq!(tracks, usize::from(fraction.is_some()));
                    }
                }
            }
        }
    }

    #[test]
    fn thumbnail_resume_meter_custom_lower_captions_follow_same_reservation() {
        use egui::emath::GuiRounding;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        for representative in [
            None,
            Some(crate::grid_item::ContainerRepresentative {
                path: "book.png".into(),
                zip_entry: None,
                pdf_page: None,
            }),
        ] {
            for item in [
                GridItem::SearchContainer {
                    path: "book".into(),
                    kind: crate::grid_item::SearchContainerKind::Folder,
                    hit_count: 3,
                    representative,
                },
                GridItem::CollectionPlaceholder {
                    path: "missing.png".into(),
                    last_known_kind: crate::collection_store::CollectionResolvedKind::Image,
                    reason: crate::grid_item::CollectionPlaceholderReason::Missing,
                },
            ] {
                let mut baseline: Option<Vec<(String, egui::Pos2)>> = None;
                for enabled in [false, true] {
                    let mut output = None;
                    for _ in 0..2 {
                        output = Some(crate::test_ui::headless_paint_output(ctx.run_pass(
                            egui::RawInput::default(),
                            |ctx| {
                                ctx.root_ui(|root_ui| {
                                    egui::CentralPanel::default().show(root_ui, |ui| {
                                        let cell = egui::Rect::from_min_size(
                                            egui::pos2(20.0, 20.0),
                                            egui::vec2(240.0, 190.0),
                                        );
                                        let thumb =
                                            solid_thumbnail(ctx, [3, 5], egui::Color32::WHITE);
                                        let layout = layout_cell_overlays(
                                            ui.painter(),
                                            cell,
                                            EditBadgeFlags::default(),
                                            0,
                                            &item,
                                            &thumb,
                                            &[],
                                            None, None,
                                            false,
                                            VideoThumbnailIndicator::Hidden,
                                            AudioThumbnailIndicator::default(),
                                            false,
                                            None,
                                            None,
                                            None,
                                            enabled,
                                            crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                        false,
                                        false,
                                        );
                                        draw_cell(
                                            ui,
                                            cell,
                                            false,
                                            false,
                                            false,
                                            &layout,
                                            &item,
                                            &thumb,
                                            crate::rotation_db::Rotation::None,
                                            None,
                                            false,
                                            VideoThumbnailIndicator::Hidden,
                                            AudioThumbnailIndicator::default(),
                                            false,
                                            None,
                                            &crate::folder_cell_background::FolderCellBackground::default(),
                                        );
                                    })
                                });
                            },
                        )));
                    }
                    let texts: Vec<_> = output
                        .unwrap()
                        .shapes
                        .iter()
                        .filter_map(|s| match &s.shape {
                            egui::Shape::Text(t) => {
                                Some((t.galley.text().to_owned(), t.pos.round_to_pixels(1.0)))
                            }
                            _ => None,
                        })
                        .collect();
                    if let Some(baseline) = &baseline {
                        assert_eq!(texts.len(), baseline.len());
                        for ((text, pos), (previous, old)) in texts.iter().zip(baseline) {
                            assert_eq!(text, previous);
                            if matches!(
                                &item,
                                GridItem::SearchContainer {
                                    representative: None,
                                    ..
                                }
                            ) && text == "book"
                            {
                                // The hierarchy keeps its top and re-centers in a shorter region.
                                assert_eq!(pos.x, old.x);
                                assert!(pos.y <= old.y);
                                assert!(pos.y >= old.y - crate::thumb_overlay_layout::BOOK_RESUME_METER_RESERVE);
                                continue;
                            }
                            let shift = if text == "?" || text == "📁" {
                                0.0
                            } else {
                                -crate::thumb_overlay_layout::BOOK_RESUME_METER_RESERVE
                            };
                            assert_eq!(*pos, *old + egui::vec2(0.0, shift));
                        }
                    } else {
                        baseline = Some(texts);
                    }
                }
            }
        }
    }

    #[test]
    fn thumbnail_resume_meter_caption_fit_does_not_depend_on_scroll_clip() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        for clipped in [false, true] {
            let mut output = None;
            for _ in 0..2 {
                output = Some(crate::test_ui::headless_paint_output(ctx.run_pass(
                    egui::RawInput::default(),
                    |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                if clipped {
                                    ui.set_clip_rect(egui::Rect::from_min_max(
                                        egui::pos2(0.0, 100.0),
                                        egui::pos2(400.0, 200.0),
                                    ));
                                }
                                let cell = egui::Rect::from_min_size(
                                    egui::pos2(20.0, 20.0),
                                    egui::vec2(180.0, 94.0),
                                );
                                let item = GridItem::CollectionPlaceholder {
                                    path: "missing.png".into(),
                                    last_known_kind:
                                        crate::collection_store::CollectionResolvedKind::Image,
                                    reason: crate::grid_item::CollectionPlaceholderReason::Missing,
                                };
                                let layout = layout_cell_overlays(
                                    ui.painter(),
                                    cell,
                                    EditBadgeFlags::default(),
                                    0,
                                    &item,
                                    &ThumbnailState::Pending,
                                    &[],
                                    None,
                                    None,
                                    false,
                                    VideoThumbnailIndicator::Hidden,
                                    AudioThumbnailIndicator::default(),
                                    false,
                                    None,
                                    None,
                                    None,
                                    true,
                                    crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                    false,
                                    false,
                                );
                                draw_cell(
                                    ui,
                                    cell,
                                    false,
                                    false,
                                    false,
                                    &layout,
                                    &item,
                                    &ThumbnailState::Pending,
                                    crate::rotation_db::Rotation::None,
                                    None,
                                    false,
                                    VideoThumbnailIndicator::Hidden,
                                    AudioThumbnailIndicator::default(),
                                    false,
                                    None,
                                    &crate::folder_cell_background::FolderCellBackground::default(),
                                );
                            })
                        });
                    },
                )));
            }
            assert!(
                output
                    .unwrap()
                    .shapes
                    .iter()
                    .any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "見つかりません"))
            );
        }
    }

    #[test]
    fn thumbnail_resume_meter_custom_small_caption_measurements() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        for height in [94.0, 48.0, 32.0] {
            for item in [
                GridItem::SearchContainer {
                    path: "root/first/second/third/book".into(),
                    kind: crate::grid_item::SearchContainerKind::Folder,
                    hit_count: 3,
                    representative: None,
                },
                GridItem::SearchContainer {
                    path: "root/first/second/third/book".into(),
                    kind: crate::grid_item::SearchContainerKind::Folder,
                    hit_count: 3,
                    representative: Some(crate::grid_item::ContainerRepresentative {
                        path: "book.png".into(),
                        zip_entry: None,
                        pdf_page: None,
                    }),
                },
                GridItem::CollectionPlaceholder {
                    path: "missing.png".into(),
                    last_known_kind: crate::collection_store::CollectionResolvedKind::Image,
                    reason: crate::grid_item::CollectionPlaceholderReason::Missing,
                },
            ] {
                let mut output = None;
                for _ in 0..2 {
                    output = Some(crate::test_ui::headless_paint_output(ctx.run_pass(
                        egui::RawInput::default(),
                        |ctx| {
                            ctx.root_ui(|root_ui| {
                                egui::CentralPanel::default().show(root_ui, |ui| {
                                    let cell = egui::Rect::from_min_size(
                                        egui::pos2(20.0, 20.0),
                                        egui::vec2(180.0, height),
                                    );
                                    let thumb = solid_thumbnail(ctx, [3, 5], egui::Color32::WHITE);
                                    let layout = layout_cell_overlays(
                                        ui.painter(),
                                        cell,
                                        EditBadgeFlags::default(),
                                        0,
                                        &item,
                                        &thumb,
                                        &[],
                                        None,
                                        None,
                                        false,
                                        VideoThumbnailIndicator::Hidden,
                                        AudioThumbnailIndicator::default(),
                                        false,
                                        None,
                                        None,
                                        None,
                                        true,
                                        crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                        false,
                                        false,
                                    );
                                    draw_cell(
                                        ui,
                                        cell,
                                        false,
                                        false,
                                        false,
                                        &layout,
                                        &item,
                                        &thumb,
                                        crate::rotation_db::Rotation::None,
                                        None,
                                        false,
                                        VideoThumbnailIndicator::Hidden,
                                        AudioThumbnailIndicator::default(),
                                        false,
                                        None,
                                        &crate::folder_cell_background::FolderCellBackground::default(),
                                    );
                                })
                            });
                        },
                    )));
                }
                let mut marker = None;
                let mut captions = Vec::new();
                let mut terminal_name_present = false;
                for shape in output.unwrap().shapes {
                    if let egui::Shape::Text(text) = shape.shape {
                        terminal_name_present |= text.galley.text().lines().last() == Some("book");
                        let ink = text.galley.mesh_bounds.translate(text.pos.to_vec2());
                        println!(
                            "caption height={height} text={:?} ink={:?}",
                            text.galley.text(),
                            ink
                        );
                        if text.galley.text() == "?" || text.galley.text() == "📁" {
                            marker = Some(ink);
                        } else {
                            captions.push(ink);
                        }
                    }
                }
                if height == 94.0 && matches!(&item, GridItem::SearchContainer { .. }) {
                    assert!(
                        terminal_name_present,
                        "normal SearchContainer must retain book"
                    );
                }
                let marker = marker.unwrap();
                let cell =
                    egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(180.0, height));
                let band = egui::Rect::from_min_max(
                    egui::pos2(24.0, cell.max.y - 13.0),
                    cell.max - egui::vec2(4.0, 4.0),
                );
                for ink in captions {
                    assert!(cell.contains_rect(ink));
                    assert!(!ink.intersects(marker));
                    assert!(!ink.intersects(band));
                }
            }
        }
    }

    #[test]
    fn thumbnail_resume_meter_normal_cells_retain_all_kind_labels() {
        use crate::grid_item::{ContainerRepresentative, SearchContainerKind};
        let cases = [
            (GridItem::Folder("book".into()), "book"),
            (GridItem::ZipFile("book.zip".into()), "book.zip"),
            (GridItem::PdfFile("book.pdf".into()), "book.pdf"),
            (GridItem::Video("movie.mp4".into()), "movie.mp4"),
            (GridItem::Audio("song.flac".into()), "song.flac"),
            (GridItem::Image("page.png".into()), "★"),
            (
                GridItem::ConvertibleArchive {
                    path: "book.rar".into(),
                    format: crate::archive_converter::ArchiveFormat::Rar,
                },
                "book.rar",
            ),
            (
                GridItem::ZipImage {
                    zip_path: "book.zip".into(),
                    entry_name: "page.png".into(),
                },
                "★",
            ),
            (
                GridItem::PdfPage {
                    pdf_path: "book.pdf".into(),
                    page_num: 0,
                    content_type: None,
                },
                "★",
            ),
            (
                GridItem::ZipDir {
                    zip_path: "book.zip".into(),
                    dir_prefix: "chapter/".into(),
                    is_archive: false,
                    representative: None,
                },
                "chapter",
            ),
            (
                GridItem::ZipDir {
                    zip_path: "book.zip".into(),
                    dir_prefix: "inner.zip/".into(),
                    is_archive: true,
                    representative: None,
                },
                "inner.zip",
            ),
            (
                GridItem::Stack {
                    key: "pages".into(),
                    representative: "page.png".into(),
                    count: 3,
                },
                "3",
            ),
            (
                GridItem::SearchContainer {
                    path: "root/first/second/third/book".into(),
                    kind: SearchContainerKind::Folder,
                    hit_count: 3,
                    representative: None,
                },
                "book",
            ),
            (
                GridItem::SearchContainer {
                    path: "root/first/second/third/book".into(),
                    kind: SearchContainerKind::Zip,
                    hit_count: 3,
                    representative: Some(ContainerRepresentative {
                        path: "page.png".into(),
                        zip_entry: None,
                        pdf_page: None,
                    }),
                },
                "book",
            ),
            (
                GridItem::CollectionPlaceholder {
                    path: "missing.png".into(),
                    last_known_kind: crate::collection_store::CollectionResolvedKind::Image,
                    reason: crate::grid_item::CollectionPlaceholderReason::Missing,
                },
                "missing.png",
            ),
            (
                GridItem::SearchContainer {
                    path: "root/first/second/third/long_terminal_book_with_a_name".into(),
                    kind: SearchContainerKind::Folder,
                    hit_count: 3,
                    representative: Some(ContainerRepresentative {
                        path: "page.png".into(),
                        zip_entry: None,
                        pdf_page: None,
                    }),
                },
                "long_terminal_book_with_a_name",
            ),
        ];
        for dark in [false, true] {
            for dpi in [1.0, 1.25, 1.5, 2.0] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                ctx.set_pixels_per_point(dpi);
                ctx.set_visuals(if dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                });
                for (item, required) in &cases {
                    for loaded in [false, true] {
                        let mut on_texts = None;
                        for (enabled, fraction) in [(false, None), (true, None), (true, Some(0.4))]
                        {
                            let cell = egui::Rect::from_min_size(
                                egui::pos2(20.0, 20.0),
                                egui::vec2(180.0, 94.0),
                            );
                            let mut band = None;
                            let mut output = None;
                            for _ in 0..2 {
                                output = Some(crate::test_ui::headless_paint_output(ctx.run_pass(
                                    egui::RawInput::default(),
                                    |ctx| {
                                        ctx.root_ui(|root_ui| {
                                            egui::CentralPanel::default().show(root_ui, |ui| {
                                                let thumb = if loaded {
                                                    solid_thumbnail(
                                                        ctx,
                                                        [3, 5],
                                                        egui::Color32::WHITE,
                                                    )
                                                } else {
                                                    ThumbnailState::Pending
                                                };
                                                let duration = matches!(
                                                    item,
                                                    GridItem::Video(_) | GridItem::Audio(_)
                                                )
                                                .then_some("22:35");
                                                let layout = layout_cell_overlays(
                                                    ui.painter(),
                                                    cell,
                                                    EditBadgeFlags::default(),
                                                    4,
                                                    item,
                                                    &thumb,
                                                    &[],
                                                    None, None,
                                                    false,
                                                    VideoThumbnailIndicator::PlayIcon,
                                                    AudioThumbnailIndicator::default(),
                                                    false,
                                                    None,
                                                    duration,
                                                    None,
                                                    enabled,
                                                    crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                                false,
                                                false,
                                                );
                                                band = layout.book_resume_meter;
                                                draw_cell(
                                                    ui,
                                                    cell,
                                                    false,
                                                    false,
                                                    false,
                                                    &layout,
                                                    item,
                                                    &thumb,
                                                    crate::rotation_db::Rotation::None,
                                                    None,
                                                    false,
                                                    VideoThumbnailIndicator::PlayIcon,
                                                    AudioThumbnailIndicator::default(),
                                                    false,
                                                    fraction,
                                                    &crate::folder_cell_background::FolderCellBackground::default(),
                                                );
                                            })
                                        });
                                    },
                                )));
                            }
                            let texts: Vec<_> = output
                                .unwrap()
                                .shapes
                                .into_iter()
                                .filter_map(|shape| match shape.shape {
                                    egui::Shape::Text(t) => Some((
                                        t.galley.text().to_owned(),
                                        t.galley.mesh_bounds.translate(t.pos.to_vec2()),
                                    )),
                                    _ => None,
                                })
                                .collect();
                            assert!(
                                texts.iter().any(|(text, _)| text.contains(required)),
                                "missing {required:?}: {item:?}, loaded={loaded}, enabled={enabled}, dark={dark}, dpi={dpi}: {texts:?}"
                            );
                            if matches!(item, GridItem::Video(_) | GridItem::Audio(_)) {
                                assert!(texts.iter().any(|(text, _)| text == "22:35"));
                            }
                            if let Some(band) = band {
                                let marker = texts
                                    .iter()
                                    .find(|(text, _)| matches!(text.as_str(), "📁" | "📦" | "?"))
                                    .map(|(_, ink)| *ink);
                                for (text, ink) in &texts {
                                    assert!(
                                        !ink.intersects(band),
                                        "{item:?} {text:?} intersects band: {ink:?}"
                                    );
                                    if text.contains(required)
                                        && matches!(
                                            item,
                                            GridItem::SearchContainer { .. }
                                                | GridItem::CollectionPlaceholder { .. }
                                        )
                                    {
                                        assert!(cell.contains_rect(*ink));
                                        assert!(!ink.intersects(marker.expect("fixed marker")));
                                    }
                                }
                                if let Some(previous) = &on_texts {
                                    assert_eq!(
                                        &texts, previous,
                                        "record must not affect captions: {item:?}"
                                    );
                                } else {
                                    on_texts = Some(texts);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn thumbnail_resume_meter_small_primary_markers_stay_above_strip() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        for (item, cut) in [
            (GridItem::Video("v.mp4".into()), false),
            (GridItem::Audio("song.flac".into()), false),
            (GridItem::PdfFile("book.pdf".into()), true),
        ] {
            let mut output = None;
            for _ in 0..2 {
                output = Some(crate::test_ui::headless_paint_output(ctx.run_pass(
                    egui::RawInput::default(),
                    |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                let cell = egui::Rect::from_min_size(
                                    egui::pos2(20.0, 20.0),
                                    egui::vec2(32.0, 32.0),
                                );
                                let thumb = solid_thumbnail(ctx, [1, 1], egui::Color32::BLACK);
                                let layout = layout_cell_overlays(
                                    ui.painter(),
                                    cell,
                                    EditBadgeFlags::default(),
                                    0,
                                    &item,
                                    &thumb,
                                    &[],
                                    None,
                                    None,
                                    false,
                                    VideoThumbnailIndicator::PlayIcon,
                                    AudioThumbnailIndicator::default(),
                                    false,
                                    None,
                                    None,
                                    None,
                                    true,
                                    crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                    false,
                                    false,
                                );
                                draw_cell(
                                    ui,
                                    cell,
                                    false,
                                    false,
                                    false,
                                    &layout,
                                    &item,
                                    &thumb,
                                    crate::rotation_db::Rotation::None,
                                    None,
                                    false,
                                    VideoThumbnailIndicator::PlayIcon,
                                    AudioThumbnailIndicator::default(),
                                    cut,
                                    Some(0.5),
                                    &crate::folder_cell_background::FolderCellBackground::default(),
                                );
                            })
                        });
                    },
                )));
            }
            let shapes = output.unwrap().shapes;
            let track =
                crate::os_theme::book_resume_meter_palette(ctx.global_style().visuals.dark_mode)
                    .track
                    .gamma_multiply(if cut {
                        crate::cut_clipboard::CUT_CONTENT_OPACITY
                    } else {
                        1.0
                    });
            let meter = shapes
                .iter()
                .position(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == track))
                .unwrap();
            let marker = shapes
                .iter()
                .rposition(|s| {
                    matches!(
                        &s.shape,
                        egui::Shape::Path(_)
                            | egui::Shape::LineSegment { .. }
                            | egui::Shape::Circle(_)
                    )
                })
                .unwrap();
            assert!(meter < marker);
        }
    }

    #[test]
    fn thumbnail_resume_meter_is_painted_before_labels_and_primary_markers() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let cell = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(140.0, 94.0));
        let mut output = None;
        for _ in 0..2 {
            output = Some(crate::test_ui::headless_paint_output(ctx.run_pass(
                egui::RawInput::default(),
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let item = GridItem::Video(std::path::PathBuf::from("v.mp4"));
                            let layout = layout_cell_overlays(
                                ui.painter(),
                                cell,
                                EditBadgeFlags::default(),
                                0,
                                &item,
                                &ThumbnailState::Pending,
                                &[],
                                None,
                                None,
                                false,
                                VideoThumbnailIndicator::default(),
                                AudioThumbnailIndicator::default(),
                                true,
                                None,
                                Some("1:02:03"),
                                None,
                                true,
                                crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                                false,
                                false,
                            );
                            assert!(layout.book_resume_meter.is_some());
                            draw_cell(
                                ui,
                                cell,
                                false,
                                true,
                                true,
                                &layout,
                                &item,
                                &ThumbnailState::Pending,
                                crate::rotation_db::Rotation::None,
                                None,
                                false,
                                VideoThumbnailIndicator::default(),
                                AudioThumbnailIndicator::default(),
                                false,
                                Some(0.5),
                                &crate::folder_cell_background::FolderCellBackground::default(),
                            );
                        })
                    });
                },
            )));
        }
        let shapes = output.unwrap().shapes;
        let fill_color =
            crate::os_theme::book_resume_meter_palette(ctx.global_style().visuals.dark_mode).fill;
        let meter = shapes
            .iter()
            .position(|s| {
                matches!(&s.shape,
            egui::Shape::Rect(r) if r.fill == fill_color)
            })
            .unwrap();
        let label = shapes
            .iter()
            .rposition(|s| matches!(&s.shape, egui::Shape::Text(_)))
            .unwrap();
        let marker = shapes
            .iter()
            .position(|s| matches!(&s.shape, egui::Shape::Path(_)))
            .unwrap();
        let frame = shapes
            .iter()
            .position(|s| {
                matches!(&s.shape,
            egui::Shape::Rect(r) if r.rect == cell && r.stroke.width > 0.0)
            })
            .unwrap();
        let dashed = shapes
            .iter()
            .position(|s| {
                matches!(&s.shape,
            egui::Shape::LineSegment { stroke, .. } if stroke.width == 2.0)
            })
            .unwrap();
        let check = shapes
            .iter()
            .position(|s| {
                matches!(&s.shape,
            egui::Shape::Circle(c) if c.fill == egui::Color32::from_rgb(40, 140, 40))
            })
            .unwrap();
        assert!(
            meter < marker && marker < label && label < frame && frame < dashed && dashed < check
        );
    }

    #[test]
    fn thumbnail_resume_meter_thin_strip_retains_fill_without_outline() {
        for dpi in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(dpi);
            for pixels in [1.0, 2.0] {
                let meter = egui::Rect::from_min_size(
                    egui::pos2(24.0, 80.0),
                    egui::vec2(92.0, pixels / dpi),
                );
                let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                    egui::RawInput::default(),
                    |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                paint_thumbnail_resume_meter(
                                    ui,
                                    meter.expand(4.0),
                                    Some(meter),
                                    Some(1.0),
                                    false,
                                );
                            })
                        });
                    },
                ));
                let palette = crate::os_theme::book_resume_meter_palette(
                    ctx.global_style().visuals.dark_mode,
                );
                assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                    egui::Shape::Rect(r) if r.fill == palette.fill && r.rect == meter)));
                assert!(!output.shapes.iter().any(|s| matches!(&s.shape,
                    egui::Shape::Rect(r) if r.rect == meter && r.stroke.width > 0.0)));
            }
        }
    }

    #[test]
    fn thumbnail_resume_meter_paint_always_fills_left_to_right_with_saved_fraction_and_cut_opacity()
    {
        for fraction in [0.1, 0.4, 1.0] {
            for cut in [false, true] {
                let ctx = egui::Context::default();
                let cell =
                    egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 80.0));
                let meter =
                    egui::Rect::from_min_max(egui::pos2(24.0, 93.0), egui::pos2(116.0, 96.0));
                let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(160.0, 140.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                paint_thumbnail_resume_meter(
                                    ui,
                                    cell,
                                    Some(meter),
                                    Some(fraction),
                                    cut,
                                );
                            })
                        });
                    },
                ));
                let color = crate::os_theme::book_resume_meter_palette(true).fill;
                let expected = if cut {
                    color.gamma_multiply(crate::cut_clipboard::CUT_CONTENT_OPACITY)
                } else {
                    color
                };
                let fill = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Rect(rect) if rect.fill == expected => Some(rect),
                        _ => None,
                    })
                    .expect("meter fill rectangle");
                assert!((fill.rect.width() - meter.width() * fraction).abs() < 0.001);
                assert_eq!(fill.rect.min.y, meter.min.y);
                assert_eq!(fill.rect.max.y, meter.max.y);
                assert_eq!(fill.rect.min.x, meter.min.x);
            }
        }
    }

    #[test]
    fn thumbnail_resume_meter_paint_has_no_track_without_value_or_layout() {
        for has_value in [false, true] {
            let ctx = egui::Context::default();
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                egui::RawInput::default(),
                |ctx| {
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let rect = egui::Rect::from_min_size(
                                egui::pos2(10.0, 10.0),
                                egui::vec2(100.0, 80.0),
                            );
                            paint_thumbnail_resume_meter(
                                ui,
                                rect,
                                (!has_value).then_some(rect),
                                has_value.then_some(1.0),
                                false,
                            );
                        })
                    });
                },
            ));
            let track = crate::os_theme::book_resume_meter_palette(true).track;
            assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::epaint::Shape::Rect(rect) if rect.fill == track)));
        }
    }

    fn fixture_cell(
        ui: &mut egui::Ui,
        size: egui::Vec2,
        item: &GridItem,
        color: egui::Color32,
        value: Option<ReadingMeterValue>,
        dense: bool,
        cut: bool,
    ) {
        paint_fixture_cell(
            ui,
            size,
            item,
            color,
            value.map(ReadingMeterValue::fraction),
            dense,
            cut,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_fixture_cell(
        ui: &mut egui::Ui,
        size: egui::Vec2,
        item: &GridItem,
        color: egui::Color32,
        fraction: Option<f32>,
        dense: bool,
        cut: bool,
        duration: Option<&str>,
    ) {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let thumb = ThumbnailState::loaded_raster(
            crate::ui_helpers::load_snapshot_texture(
                ui.ctx(),
                format!("resume-fixture-{}-{}", rect.min.x, rect.min.y),
                egui::ColorImage::new([1, 1], vec![color]),
                Default::default(),
            ),
            crate::thumb_loader::ThumbLoadOrigin::SourceIntrinsic,
            false,
            128,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((1, 1)),
            None,
        );
        let tags = if dense {
            vec!["#本".to_owned()]
        } else {
            Vec::new()
        };
        let layout = layout_cell_overlays(
            ui.painter(),
            rect,
            EditBadgeFlags {
                crop: dense,
                pin: dense,
                ..Default::default()
            },
            if dense { 4 } else { 0 },
            item,
            &thumb,
            &tags,
            None,
            None,
            false,
            VideoThumbnailIndicator::default(),
            AudioThumbnailIndicator::default(),
            dense,
            dense.then_some(42),
            duration,
            None,
            true,
            crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
            false,
            false,
        );
        draw_cell(
            ui,
            rect,
            dense,
            dense,
            false,
            &layout,
            item,
            &thumb,
            crate::rotation_db::Rotation::None,
            None,
            false,
            VideoThumbnailIndicator::default(),
            AudioThumbnailIndicator::default(),
            cut,
            fraction,
            &crate::folder_cell_background::FolderCellBackground::default(),
        );
    }

    fn fixture(ui: &mut egui::Ui) {
        use std::path::PathBuf;
        let folder = GridItem::Folder(PathBuf::from("長い本のフォルダ"));
        let zip = GridItem::ZipFile(PathBuf::from("book.zip"));
        let pdf = GridItem::PdfFile(PathBuf::from("book.pdf"));
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 5.0);
        ui.label("保存された位置: 1/10・途中・最後 (常に左→右)");
        ui.horizontal(|ui| {
            for (item, color, ordinal) in [
                (&folder, egui::Color32::WHITE, 1),
                (&zip, egui::Color32::BLACK, 4),
                (&pdf, egui::Color32::from_rgb(245, 30, 110), 10),
            ] {
                fixture_cell(
                    ui,
                    egui::vec2(140.0, 94.0),
                    item,
                    color,
                    Some(ReadingMeterValue { ordinal, total: 10 }),
                    false,
                    false,
                );
            }
        });
        ui.label("選択・チェック・編集・タグ・評価・件数 / 切り取り / 未記録");
        ui.horizontal(|ui| {
            for (item, value, dense, cut) in [
                (
                    &folder,
                    Some(ReadingMeterValue {
                        ordinal: 6,
                        total: 10,
                    }),
                    true,
                    false,
                ),
                (
                    &zip,
                    Some(ReadingMeterValue {
                        ordinal: 6,
                        total: 10,
                    }),
                    false,
                    true,
                ),
                (&pdf, None, false, false),
            ] {
                fixture_cell(
                    ui,
                    egui::vec2(140.0, 108.0),
                    item,
                    egui::Color32::from_rgb(38, 65, 112),
                    value,
                    dense,
                    cut,
                );
            }
        });
        ui.label("狭いセル / 極小セルは既存バッジ優先");
        ui.horizontal(|ui| {
            for width in [100.0, 48.0, 32.0] {
                fixture_cell(
                    ui,
                    egui::vec2(width, width),
                    &pdf,
                    egui::Color32::WHITE,
                    Some(ReadingMeterValue {
                        ordinal: 3,
                        total: 10,
                    }),
                    true,
                    false,
                );
            }
        });
    }

    fn media_fixture(ui: &mut egui::Ui, duration_badge: bool) {
        use std::path::PathBuf;
        let video = GridItem::Video(PathBuf::from("scene.mp4"));
        let audio = GridItem::Audio(PathBuf::from("song.flac"));
        let duration = duration_badge.then_some("1:02:03");
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 5.0);
        ui.label(if duration_badge {
            "再生位置メーター / 長さバッジ ON"
        } else {
            "再生位置メーター / 長さバッジ OFF"
        });
        ui.horizontal(|ui| {
            for (item, fraction, color) in [
                (&video, Some(0.35), egui::Color32::WHITE),
                (&audio, Some(0.75), egui::Color32::from_rgb(245, 30, 110)),
                (&video, None, egui::Color32::BLACK),
            ] {
                paint_fixture_cell(
                    ui,
                    egui::vec2(140.0, 94.0),
                    item,
                    color,
                    fraction,
                    false,
                    false,
                    duration,
                );
            }
        });
        ui.label("選択・チェック・編集・タグ・評価 / 切り取り / 最後");
        ui.horizontal(|ui| {
            for (item, fraction, dense, cut) in [
                (&video, 0.4, true, false),
                (&audio, 0.6, false, true),
                (&audio, 1.0, false, false),
            ] {
                paint_fixture_cell(
                    ui,
                    egui::vec2(140.0, 108.0),
                    item,
                    egui::Color32::from_rgb(38, 65, 112),
                    Some(fraction),
                    dense,
                    cut,
                    duration,
                );
            }
        });
        ui.label("狭いセル / 極小セルは既存バッジ優先");
        ui.horizontal(|ui| {
            for width in [100.0, 48.0, 32.0] {
                paint_fixture_cell(
                    ui,
                    egui::vec2(width, width),
                    &video,
                    egui::Color32::WHITE,
                    Some(0.3),
                    true,
                    false,
                    duration,
                );
            }
        });
    }

    fn reserved_meter_fixture(ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        ui.label("左: ON・記録あり / 中: ON・記録なし / 右: OFF");
        let cases = [
            (
                GridItem::Folder("縦長の本gyjpq".into()),
                [3, 5],
                egui::Color32::WHITE,
                Some(0.4),
                None,
            ),
            (
                GridItem::Video("ACRN0049_HD.wmv".into()),
                [5, 3],
                egui::Color32::WHITE,
                Some(0.4),
                Some("22:35"),
            ),
            (
                GridItem::Audio("song.flac".into()),
                [3, 5],
                egui::Color32::BLACK,
                Some(0.7),
                Some("1:02:03"),
            ),
            (
                GridItem::ZipFile("black_book.zip".into()),
                [3, 5],
                egui::Color32::BLACK,
                Some(1.0),
                None,
            ),
            (
                GridItem::PdfFile("wide_book.pdf".into()),
                [5, 3],
                egui::Color32::WHITE,
                None,
                None,
            ),
            (
                GridItem::Image("image.png".into()),
                [3, 5],
                egui::Color32::WHITE,
                None,
                None,
            ),
            (
                GridItem::ConvertibleArchive {
                    path: "book.rar".into(),
                    format: crate::archive_converter::ArchiveFormat::Rar,
                },
                [5, 3],
                egui::Color32::BLACK,
                None,
                None,
            ),
            (
                GridItem::Stack {
                    key: "pages".into(),
                    representative: "page.png".into(),
                    count: 3,
                },
                [3, 5],
                egui::Color32::WHITE,
                None,
                None,
            ),
            (
                GridItem::SearchContainer {
                    path: "root/first/second/third/book".into(),
                    kind: crate::grid_item::SearchContainerKind::Folder,
                    hit_count: 3,
                    representative: None,
                },
                [3, 5],
                egui::Color32::WHITE,
                None,
                None,
            ),
            (
                GridItem::CollectionPlaceholder {
                    path: "missing.png".into(),
                    last_known_kind: crate::collection_store::CollectionResolvedKind::Image,
                    reason: crate::grid_item::CollectionPlaceholderReason::Missing,
                },
                [3, 5],
                egui::Color32::WHITE,
                None,
                None,
            ),
        ];
        for (item, dims, color, fraction, duration) in cases {
            ui.horizontal(|ui| {
                for (enabled, value) in [(true, fraction), (true, None), (false, None)] {
                    let (cell, _) =
                        ui.allocate_exact_size(egui::vec2(180.0, 94.0), egui::Sense::hover());
                    let thumb = solid_thumbnail(ui.ctx(), dims, color);
                    let layout = layout_cell_overlays(
                        ui.painter(),
                        cell,
                        EditBadgeFlags::default(),
                        4,
                        &item,
                        &thumb,
                        &[],
                        None,
                        None,
                        false,
                        VideoThumbnailIndicator::PlayIcon,
                        AudioThumbnailIndicator::default(),
                        false,
                        None,
                        duration,
                        None,
                        enabled,
                        crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                        false,
                        false,
                    );
                    draw_cell(
                        ui,
                        cell,
                        false,
                        false,
                        false,
                        &layout,
                        &item,
                        &thumb,
                        crate::rotation_db::Rotation::None,
                        None,
                        false,
                        VideoThumbnailIndicator::PlayIcon,
                        AudioThumbnailIndicator::default(),
                        false,
                        value,
                        &crate::folder_cell_background::FolderCellBackground::default(),
                    );
                }
            });
        }
        ui.label("小セル: 全セルで同じ帯、入らない下端ラベルは省略");
        ui.horizontal(|ui| {
            for width in [100.0, 48.0, 32.0] {
                paint_fixture_cell(
                    ui,
                    egui::vec2(width, width),
                    &GridItem::Video("v.mp4".into()),
                    egui::Color32::BLACK,
                    Some(0.5),
                    true,
                    false,
                    Some("22:35"),
                );
            }
        });
    }
    fn reserved_meter_snapshot(name: &str, theme: crate::os_theme::ResolvedTheme, dpi: f32) {
        let mut ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(580.0, 1190.0))
            .with_pixels_per_point(dpi)
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, theme);
                    if !ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, reserved_meter_fixture);
                });
            });
        harness.run();
        harness.snapshot(name);
    }
    #[test]
    fn reserved_resume_meter_snapshot_light() {
        reserved_meter_snapshot(
            "reserved_resume_meter_light",
            crate::os_theme::ResolvedTheme::Light,
            1.0,
        );
    }
    #[test]
    fn reserved_resume_meter_snapshot_dark() {
        reserved_meter_snapshot(
            "reserved_resume_meter_dark",
            crate::os_theme::ResolvedTheme::Dark,
            1.0,
        );
    }
    #[test]
    fn reserved_resume_meter_snapshot_light_high_dpi() {
        reserved_meter_snapshot(
            "reserved_resume_meter_light_high_dpi",
            crate::os_theme::ResolvedTheme::Light,
            1.5,
        );
    }
    #[test]
    fn reserved_resume_meter_snapshot_dark_high_dpi() {
        reserved_meter_snapshot(
            "reserved_resume_meter_dark_high_dpi",
            crate::os_theme::ResolvedTheme::Dark,
            1.5,
        );
    }

    fn snapshot_with_fixture(
        name: &str,
        theme: crate::os_theme::ResolvedTheme,
        dpi: f32,
        mut build_ui: impl FnMut(&mut egui::Ui),
    ) {
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 400.0))
            .with_pixels_per_point(dpi)
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, theme);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| build_ui(ui));
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn book_resume_meter_snapshot_light() {
        snapshot_with_fixture(
            "book_resume_meter_light",
            crate::os_theme::ResolvedTheme::Light,
            1.0,
            fixture,
        );
    }

    #[test]
    fn book_resume_meter_snapshot_dark() {
        snapshot_with_fixture(
            "book_resume_meter_dark",
            crate::os_theme::ResolvedTheme::Dark,
            1.0,
            fixture,
        );
    }

    #[test]
    fn book_resume_meter_snapshot_dark_high_dpi() {
        snapshot_with_fixture(
            "book_resume_meter_dark_high_dpi",
            crate::os_theme::ResolvedTheme::Dark,
            1.5,
            fixture,
        );
    }

    #[test]
    fn book_resume_meter_snapshot_light_high_dpi() {
        snapshot_with_fixture(
            "book_resume_meter_light_high_dpi",
            crate::os_theme::ResolvedTheme::Light,
            1.5,
            fixture,
        );
    }

    #[test]
    fn media_resume_meter_snapshot_light_high_dpi() {
        snapshot_with_fixture(
            "media_resume_meter_light_high_dpi",
            crate::os_theme::ResolvedTheme::Light,
            1.5,
            |ui| media_fixture(ui, true),
        );
    }

    #[test]
    fn media_resume_meter_snapshot_dark_high_dpi() {
        snapshot_with_fixture(
            "media_resume_meter_dark_high_dpi",
            crate::os_theme::ResolvedTheme::Dark,
            1.5,
            |ui| media_fixture(ui, true),
        );
    }

    #[test]
    fn media_resume_meter_snapshot_light() {
        snapshot_with_fixture(
            "media_resume_meter_light",
            crate::os_theme::ResolvedTheme::Light,
            1.0,
            |ui| media_fixture(ui, true),
        );
    }

    #[test]
    fn media_resume_meter_snapshot_dark() {
        snapshot_with_fixture(
            "media_resume_meter_dark",
            crate::os_theme::ResolvedTheme::Dark,
            1.0,
            |ui| media_fixture(ui, true),
        );
    }

    #[test]
    fn media_resume_meter_snapshot_badge_off_light() {
        snapshot_with_fixture(
            "media_resume_meter_badge_off_light",
            crate::os_theme::ResolvedTheme::Light,
            1.0,
            |ui| media_fixture(ui, false),
        );
    }

    #[test]
    fn media_resume_meter_snapshot_badge_off_dark() {
        snapshot_with_fixture(
            "media_resume_meter_badge_off_dark",
            crate::os_theme::ResolvedTheme::Dark,
            1.0,
            |ui| media_fixture(ui, false),
        );
    }
}

#[cfg(test)]
mod cut_content_paint_tests {
    use super::*;
    use std::path::PathBuf;

    fn collect_shapes<'a>(shape: &'a egui::epaint::Shape, out: &mut Vec<&'a egui::epaint::Shape>) {
        out.push(shape);
        if let egui::epaint::Shape::Vec(children) = shape {
            for child in children {
                collect_shapes(child, out);
            }
        }
    }

    #[test]
    fn cut_opacity_fades_cell_content_but_keeps_selection_and_check_opaque() {
        let ctx = egui::Context::default();
        let cell = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 90.0));
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(180.0, 140.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            draw_cell(
                                ui,
                                cell,
                                true,
                                true,
                                false,
                                &ThumbnailOverlayLayout {
                                    check: Some(crate::thumb_overlay_layout::check_overlay_rect(
                                        cell,
                                    )),
                                    ..Default::default()
                                },
                                &GridItem::Image(PathBuf::from(r"C:\cut.jpg")),
                                &ThumbnailState::Pending,
                                crate::rotation_db::Rotation::None,
                                None,
                                false,
                                VideoThumbnailIndicator::default(),
                                AudioThumbnailIndicator::default(),
                                true,
                                None,
                                &crate::folder_cell_background::FolderCellBackground::default(),
                            );
                        })
                });
            },
        ));
        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            collect_shapes(&clipped.shape, &mut shapes);
        }

        assert!(
            shapes.iter().any(|shape| matches!(
                shape,
                egui::epaint::Shape::Rect(rect)
                    if rect.rect == cell && rect.fill.a() == 255
            )),
            "selected cell background must stay opaque"
        );
        assert!(
            shapes.iter().any(|shape| matches!(
                shape,
                egui::epaint::Shape::Rect(rect)
                    if rect.rect == cell && rect.stroke.color.a() == 255
            )),
            "selection border must stay opaque"
        );
        assert!(
            shapes.iter().any(|shape| matches!(
                shape,
                egui::epaint::Shape::Rect(rect)
                    if rect.rect == cell.shrink(4.0) && (127..=128).contains(&rect.fill.a())
            )),
            "thumbnail placeholder must use the faded content painter"
        );
        assert!(
            shapes.iter().any(|shape| matches!(
                shape,
                egui::epaint::Shape::Circle(circle) if circle.fill.a() == 255
            )),
            "check circle must stay opaque"
        );
        assert!(
            shapes.iter().any(|shape| matches!(
                shape,
                egui::epaint::Shape::Circle(circle)
                    if circle.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 190)
            )),
            "cut badge background must be painted at normal alpha"
        );
    }

    #[test]
    fn cut_badge_is_vector_at_small_size_and_replaces_video_play_indicator() {
        fn paint_video(is_cut: bool) -> Vec<egui::epaint::Shape> {
            let ctx = egui::Context::default();
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(80.0, 80.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                draw_cell(
                                    ui,
                                    egui::Rect::from_min_size(
                                        egui::pos2(10.0, 10.0),
                                        egui::vec2(48.0, 36.0),
                                    ),
                                    false,
                                    false,
                                    false,
                                    &ThumbnailOverlayLayout::default(),
                                    &GridItem::Video(PathBuf::from(r"C:\cut.mp4")),
                                    &ThumbnailState::Pending,
                                    crate::rotation_db::Rotation::None,
                                    None,
                                    false,
                                    VideoThumbnailIndicator::PlayIcon,
                                    AudioThumbnailIndicator::default(),
                                    is_cut,
                                    None,
                                    &crate::folder_cell_background::FolderCellBackground::default(),
                                );
                            })
                    });
                },
            ));
            let mut shapes = Vec::new();
            for clipped in &output.shapes {
                collect_shapes(&clipped.shape, &mut shapes);
            }
            shapes.into_iter().cloned().collect()
        }

        let normal = paint_video(false);
        assert!(normal.iter().any(|shape| matches!(
            shape,
            egui::epaint::Shape::Circle(circle)
                if circle.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 160)
        )));

        let cut = paint_video(true);
        assert!(!cut.iter().any(|shape| matches!(
            shape,
            egui::epaint::Shape::Circle(circle)
                if circle.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 160)
        )));
        assert!(cut.iter().any(|shape| matches!(
            shape,
            egui::epaint::Shape::Circle(circle)
                if circle.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 190)
        )));
        let opaque_handle_rings = cut
            .iter()
            .filter(|shape| {
                matches!(
                    shape,
                    egui::epaint::Shape::Circle(circle)
                        if circle.fill == egui::Color32::TRANSPARENT
                            && circle.stroke.color == egui::Color32::WHITE
                            && circle.stroke.width >= 1.2
                )
            })
            .count();
        assert_eq!(opaque_handle_rings, 2, "two vector scissors handle rings");
    }
}

/// サムネイル画質プレビュー用: 実グリッドと同じ `cell_w × cell_h` のセルを描画する。
/// 白背景 + 4px パディング、画像はアスペクト保持で中央配置（draw_cell と同じ方式）。
/// クリック可能で、クリック時は Response.clicked() が true になる。
pub(crate) fn tq_draw_preview(
    ui: &mut egui::Ui,
    tex: &Option<egui::TextureHandle>,
    cell_w: f32,
    cell_h: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(cell_w, cell_h), egui::Sense::click());
    let painter = ui.painter();
    // 白背景（選択状態ではないグリッドセルと同じ）
    painter.rect_filled(rect, 2.0, egui::Color32::WHITE);

    let padding = 4.0;
    let inner = rect.shrink(padding);

    match tex {
        Some(t) => {
            let tex_size = t.resolution_vec2();
            let scale = (inner.width() / tex_size.x).min(inner.height() / tex_size.y);
            let img_size = tex_size * scale;
            let img_rect = egui::Rect::from_center_size(inner.center(), img_size);
            painter.image(
                t.id(),
                img_rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        None => {
            painter.text(
                inner.center(),
                egui::Align2::CENTER_CENTER,
                "エンコード失敗",
                egui::FontId::proportional(14.0),
                egui::Color32::from_gray(120),
            );
        }
    }

    // ホバー時にカーソル変更 + 縁を青くしてクリック可能さを示す
    if response.hovered() {
        painter.rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(2.0, egui::Color32::from_rgb(100, 150, 220)),
            egui::StrokeKind::Outside,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    response
}

/// Pure folder cells for external-drop snapshots.
pub(crate) fn draw_drop_hover_snapshot_cells(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        for (label, drop_target) in [("通常", false), ("落とし先", true)] {
            ui.vertical(|ui| {
                let response = draw_video_indicator_snapshot_cell(
                    ui,
                    egui::vec2(145.0, 118.0),
                    label,
                    &GridItem::Folder("フォルダ".into()),
                    &ThumbnailState::Failed,
                    VideoThumbnailIndicator::default(),
                    AudioThumbnailIndicator::default(),
                    false,
                    0,
                    &[],
                );
                if drop_target {
                    draw_grid_drop_target(ui.painter(), response.rect, ui.visuals());
                }
            });
        }
    });
}

/// Snapshot fixture for the three typed unavailable projections used by a collection Grid.
pub fn draw_collection_placeholder_snapshot_fixture(ui: &mut egui::Ui) {
    use crate::grid_item::CollectionPlaceholderReason;
    let cases = [
        ("missing.png", CollectionPlaceholderReason::Missing),
        ("unsupported.bin", CollectionPlaceholderReason::Unsupported),
        (
            "access-denied.jpg",
            CollectionPlaceholderReason::AccessError,
        ),
    ];
    ui.horizontal(|ui| {
        for (index, (name, reason)) in cases.into_iter().enumerate() {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(145.0, 118.0), egui::Sense::hover());
            let layout = ThumbnailOverlayLayout {
                check: (index == 1).then(|| crate::thumb_overlay_layout::check_overlay_rect(rect)),
                ..Default::default()
            };
            draw_cell(
                ui,
                rect,
                index == 0,
                index == 1,
                false,
                &layout,
                &GridItem::CollectionPlaceholder {
                    path: std::path::PathBuf::from(name),
                    last_known_kind: crate::collection_store::CollectionResolvedKind::Image,
                    reason,
                },
                &ThumbnailState::Failed,
                crate::rotation_db::Rotation::None,
                None,
                false,
                VideoThumbnailIndicator::default(),
                AudioThumbnailIndicator::default(),
                false,
                None,
                &crate::folder_cell_background::FolderCellBackground::default(),
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_video_indicator_snapshot_cell(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    label: &str,
    item: &GridItem,
    thumb: &ThumbnailState,
    indicator: VideoThumbnailIndicator,
    audio_indicator: AudioThumbnailIndicator,
    selected: bool,
    rating: u8,
    tags: &[String],
) -> egui::Response {
    ui.label(egui::RichText::new(label).small());
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let layout = layout_cell_overlays(
        ui.painter(),
        rect,
        EditBadgeFlags::default(),
        rating,
        item,
        thumb,
        tags,
        None,
        None,
        false,
        indicator,
        audio_indicator,
        false,
        None,
        None,
        None,
        false,
        crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
        false,
        false,
    );
    draw_cell(
        ui,
        rect,
        selected,
        false,
        false,
        &layout,
        item,
        thumb,
        crate::rotation_db::Rotation::None,
        None,
        false,
        indicator,
        audio_indicator,
        false,
        None,
        &crate::folder_cell_background::FolderCellBackground::default(),
    );
    if let Some(tag_rect) = grid_tag_badge_hit_rect(&layout)
        && response.hovered()
        && ui
            .ctx()
            .input(|input| input.pointer.hover_pos())
            .is_some_and(|pos| tag_rect.contains(pos))
    {
        response.clone().on_hover_text("#hover をタグビューで探す");
    }
    response
}

/// Fixed cells for the silent video preview. No decoder or filesystem is used.
#[doc(hidden)]
pub fn draw_list_video_preview_snapshot_fixture(ui: &mut egui::Ui, meter: bool) {
    use crate::rotation_db::Rotation;
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 5.0);
    let video = GridItem::Video("scene.mp4".into());
    let thumbnail = snapshot_thumbnail(ui.ctx(), "video-preview-original");
    let landscape = crate::ui_helpers::load_snapshot_texture(
        ui.ctx(),
        "video-preview-landscape",
        egui::ColorImage::new(
            [96, 54],
            (0..54)
                .flat_map(|y| {
                    (0..96).map(move |x| {
                        if x < 48 {
                            egui::Color32::from_rgb(20, 100 + y as u8 * 2, 180)
                        } else {
                            egui::Color32::from_rgb(210, 50 + y as u8 * 2, 40)
                        }
                    })
                })
                .collect(),
        ),
        Default::default(),
    );
    let portrait = crate::ui_helpers::load_snapshot_texture(
        ui.ctx(),
        "video-preview-portrait",
        egui::ColorImage::new(
            [36, 64],
            (0..64)
                .flat_map(|y| {
                    (0..36).map(move |x| {
                        if y < 32 {
                            egui::Color32::from_rgb(50 + x as u8 * 4, 170, 60)
                        } else {
                            egui::Color32::from_rgb(160, 60, 80 + x as u8 * 4)
                        }
                    })
                })
                .collect(),
        ),
        Default::default(),
    );
    let bright = crate::ui_helpers::load_snapshot_texture(
        ui.ctx(),
        "video-preview-bright",
        egui::ColorImage::new(
            [96, 54],
            (0..54)
                .flat_map(|y| {
                    (0..96)
                        .map(move |x| egui::Color32::from_gray(235 + ((x / 8 + y / 6) % 20) as u8))
                })
                .collect(),
        ),
        Default::default(),
    );
    let dim = crate::ui_helpers::load_snapshot_texture(
        ui.ctx(),
        "video-preview-dim",
        egui::ColorImage::new(
            [96, 54],
            (0..54)
                .flat_map(|y| {
                    (0..96).map(move |x| egui::Color32::from_gray(2 + ((x / 8 + y / 6) % 18) as u8))
                })
                .collect(),
        ),
        Default::default(),
    );
    let colorful = crate::ui_helpers::load_snapshot_texture(
        ui.ctx(),
        "video-preview-colorful",
        egui::ColorImage::new(
            [96, 54],
            (0..54)
                .flat_map(|y| {
                    (0..96).map(move |x| {
                        egui::Color32::from_rgb(
                            ((x * 19 + y * 7) % 256) as u8,
                            ((x * 3 + y * 31) % 256) as u8,
                            ((x * 37 + y * 11) % 256) as u8,
                        )
                    })
                })
                .collect(),
        ),
        Default::default(),
    );
    ui.label(if meter {
        "前回の位置 ON"
    } else {
        "前回の位置 OFF"
    });
    for row in 0..6 {
        ui.horizontal(|ui| {
            for col in 0..3 {
                let case = row * 3 + col;
                if case >= 16 {
                    break;
                }
                ui.vertical(|ui| {
                    ui.label(
                        [
                            "元の画像",
                            "再生中",
                            "縦長",
                            "右へ回転",
                            "切り取り",
                            "生成中",
                            "読込失敗",
                            "小さいセル",
                            "長さ不明",
                            "タグなし・80%",
                            "明るい・タグあり",
                            "明るい・タグなし",
                            "暗い・タグあり",
                            "暗い・タグなし",
                            "多色・タグあり",
                            "多色・タグなし",
                        ][case],
                    );
                    let size = if case == 7 {
                        egui::vec2(32.0, 32.0)
                    } else {
                        egui::vec2(140.0, 100.0)
                    };
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    let thumb = match case {
                        5 => &ThumbnailState::Pending,
                        6 => &ThumbnailState::Failed,
                        _ => &thumbnail,
                    };
                    let indicator = if case == 2 {
                        VideoThumbnailIndicator::BottomLeftBadge
                    } else {
                        VideoThumbnailIndicator::PlayIcon
                    };
                    let cut = case == 4;
                    let layout = layout_cell_overlays(
                        ui.painter(),
                        rect,
                        EditBadgeFlags::default(),
                        3,
                        &video,
                        thumb,
                        &if case == 9 || (case >= 10 && case % 2 == 1) {
                            Vec::new()
                        } else {
                            vec!["旅行".to_owned()]
                        },
                        None,
                        None,
                        false,
                        indicator,
                        AudioThumbnailIndicator::default(),
                        true,
                        None,
                        Some("2:00"),
                        None,
                        meter,
                        crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                        true,
                        cut,
                    );
                    let shown = super::list_video_preview::ShownFrame {
                        seq: 1,
                        media_secs: if case >= 9 { 96.0 } else { 45.0 },
                        duration_secs: (case != 8).then_some(120.0),
                        texture: if case >= 10 {
                            match (case - 10) / 2 {
                                0 => bright.clone(),
                                1 => dim.clone(),
                                _ => colorful.clone(),
                            }
                        } else if case == 2 {
                            portrait.clone()
                        } else {
                            landscape.clone()
                        },
                    };
                    let painted = draw_cell_with_display_image_and_video_preview(
                        ui,
                        rect,
                        false,
                        true,
                        false,
                        &layout,
                        &video,
                        thumb,
                        if case == 3 {
                            Rotation::Cw90
                        } else {
                            Rotation::None
                        },
                        None,
                        false,
                        indicator,
                        AudioThumbnailIndicator::default(),
                        cut,
                        meter.then_some(0.7),
                        &Default::default(),
                        None,
                        (case != 0).then_some(&shown),
                    );
                    if let Some(progress) = painted.video_progress {
                        progress.paint(ui);
                    }
                });
            }
        });
    }
}

fn snapshot_thumbnail(ctx: &egui::Context, name: &str) -> ThumbnailState {
    let size = [48, 27];
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let color = if x < size[0] / 2 {
                egui::Color32::from_rgb(58 + y as u8 * 2, 92, 128 + x as u8)
            } else {
                egui::Color32::from_rgb(134, 72 + y as u8 * 2, 76)
            };
            pixels.push(color);
        }
    }
    ThumbnailState::loaded_raster(
        crate::ui_helpers::load_snapshot_texture(
            ctx,
            name,
            egui::ColorImage::new(size, pixels),
            Default::default(),
        ),
        crate::thumb_loader::ThumbLoadOrigin::SourceIntrinsic,
        false,
        128,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((1920, 1080)),
        None,
    )
}

/// Fixed in-memory cells using the same name layout, drawing and hit areas as the grid.
#[doc(hidden)]
pub fn draw_thumbnail_name_style_snapshot_fixture(ui: &mut egui::Ui) {
    draw_thumbnail_name_settings_snapshot(ui, false, false);
}

#[doc(hidden)]
pub fn draw_thumbnail_filename_width_snapshot_fixture(ui: &mut egui::Ui) {
    draw_thumbnail_name_settings_snapshot(ui, true, false);
}

#[doc(hidden)]
pub fn draw_thumbnail_image_names_snapshot_fixture(ui: &mut egui::Ui) {
    draw_thumbnail_name_settings_snapshot(ui, false, true);
}

fn draw_thumbnail_name_settings_snapshot(
    ui: &mut egui::Ui,
    prioritize_width: bool,
    include_image_names: bool,
) {
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
    ui.label(if include_image_names {
        "画像のファイル名を表示する: ON / 150% / 最大2〜3行"
    } else if prioritize_width {
        "ファイル名の表示幅を優先する: ON / 100% / 1行"
    } else {
        "名前の文字サイズ 150% / 最大3行"
    });
    let video_indicator = if prioritize_width {
        VideoThumbnailIndicator::BottomLeftBadge
    } else {
        VideoThumbnailIndicator::PlayIcon
    };
    let loaded = snapshot_thumbnail(ui.ctx(), "thumbnail-name-style-snapshot");
    let tags = vec!["#旅行".to_owned()];
    let cases = if include_image_names {
        [
            (
                "PNG・長い日本語名",
                GridItem::Image(
                    "春の旅先で撮影した桜と青空と山並みのとても長い画像のファイル名.png".into(),
                ),
                true,
            ),
            (
                "JPEG・評価とタグと編集",
                GridItem::Image("桜.jpg".into()),
                true,
            ),
            (
                "書庫の中の画像",
                GridItem::ZipImage {
                    zip_path: "旅の写真.zip".into(),
                    entry_name: "写真/春/書庫の中の桜と青空の写真.png".to_owned(),
                },
                true,
            ),
            (
                "最大2行の長い名前",
                GridItem::Image(
                    "秋の旅先で撮影した紅葉と夕焼けと街並みの長い名前の写真.jpeg".into(),
                ),
                true,
            ),
        ]
    } else {
        [
            (
                "フォルダー・代表画像あり",
                GridItem::Folder(
                    "春の旅先で撮影した桜と青空と山並みの写真を集めたフォルダー".into(),
                ),
                true,
            ),
            (
                "フォルダー・代表画像なし",
                GridItem::Folder(
                    "秋の旅先で撮影した紅葉と夕焼けと街並みの写真を集めたフォルダー".into(),
                ),
                false,
            ),
            (
                "ZIP",
                GridItem::ZipFile(
                    "春の旅先で撮影した桜と青空と山並みの写真をまとめた作品集.zip".into(),
                ),
                true,
            ),
            (
                "動画",
                GridItem::Video(
                    "秋の旅先で撮影した紅葉と夕焼けと街並みを記録した長い動画.mp4".into(),
                ),
                true,
            ),
        ]
    };
    for row in cases.chunks(2) {
        ui.horizontal(|ui| {
            for (label, item, has_thumbnail) in row {
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(*label).small());
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(214.0, 172.0), egui::Sense::hover());
                    let thumb = if *has_thumbnail {
                        &loaded
                    } else {
                        &ThumbnailState::Failed
                    };
                    let duration = matches!(item, GridItem::Video(_)).then_some("12:34");
                    let layout = layout_cell_overlays(
                        ui.painter(),
                        rect,
                        if include_image_names {
                            EditBadgeFlags {
                                page_override: true,
                                crop: true,
                                pin: true,
                                ..Default::default()
                            }
                        } else {
                            EditBadgeFlags::default()
                        },
                        if include_image_names { 3 } else { 4 },
                        item,
                        thumb,
                        &tags,
                        None,
                        None,
                        false,
                        video_indicator,
                        AudioThumbnailIndicator::default(),
                        false,
                        None,
                        duration,
                        None,
                        true,
                        crate::thumb_overlay_layout::ThumbnailNameStyle {
                            font_scale: if prioritize_width { 1.0 } else { 1.5 },
                            max_lines: if prioritize_width {
                                1
                            } else if include_image_names && *label == "最大2行の長い名前" {
                                2
                            } else {
                                3
                            },
                            prioritize_width,
                            include_image_names,
                        },
                        false,
                        false,
                    );
                    draw_cell_with_hit_areas(
                        ui,
                        rect,
                        false,
                        false,
                        false,
                        &layout,
                        item,
                        thumb,
                        crate::rotation_db::Rotation::None,
                        None,
                        false,
                        video_indicator,
                        AudioThumbnailIndicator::default(),
                        false,
                        Some(0.4),
                        &crate::folder_cell_background::FolderCellBackground::default(),
                    );
                });
            }
        });
    }
}

/// Snapshot fixture that routes every cell through the production grid layout and paint helpers.
#[doc(hidden)]
pub fn draw_video_thumbnail_indicator_snapshot_fixture(ui: &mut egui::Ui) {
    use std::path::PathBuf;

    ui.set_width(440.0);
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
    ui.heading("動画サムネイルの目印");
    let loaded = snapshot_thumbnail(ui.ctx(), "video-indicator-snapshot");
    let video = GridItem::Video(PathBuf::from("scene.mp4"));
    let audio = GridItem::Audio(PathBuf::from("song.flac"));
    let dense_tags = vec!["#hover".to_owned(), "旅行".to_owned()];

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            draw_video_indicator_snapshot_cell(
                ui,
                egui::vec2(132.0, 88.0),
                "既定・代表画像あり",
                &video,
                &loaded,
                VideoThumbnailIndicator::PlayIcon,
                AudioThumbnailIndicator::default(),
                false,
                0,
                &[],
            );
        });
        ui.vertical(|ui| {
            draw_video_indicator_snapshot_cell(
                ui,
                egui::vec2(132.0, 88.0),
                "既定・生成中",
                &video,
                &ThumbnailState::Pending,
                VideoThumbnailIndicator::PlayIcon,
                AudioThumbnailIndicator::default(),
                false,
                0,
                &[],
            );
        });
        ui.vertical(|ui| {
            draw_video_indicator_snapshot_cell(
                ui,
                egui::vec2(132.0, 88.0),
                "なし・生成中",
                &video,
                &ThumbnailState::Pending,
                VideoThumbnailIndicator::Hidden,
                AudioThumbnailIndicator::default(),
                false,
                0,
                &[],
            );
        });
    });

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            draw_video_indicator_snapshot_cell(
                ui,
                egui::vec2(238.0, 104.0),
                "左下・選択・評価 / タグ",
                &video,
                &loaded,
                VideoThumbnailIndicator::BottomLeftBadge,
                AudioThumbnailIndicator::default(),
                true,
                4,
                &dense_tags,
            );
        });
        ui.vertical(|ui| {
            draw_video_indicator_snapshot_cell(
                ui,
                egui::vec2(160.0, 104.0),
                "左下・狭いセル / hover",
                &video,
                &ThumbnailState::Pending,
                VideoThumbnailIndicator::BottomLeftBadge,
                AudioThumbnailIndicator::default(),
                false,
                3,
                &dense_tags,
            );
        });
    });

    ui.horizontal(|ui| {
        for indicator in VideoThumbnailIndicator::all() {
            ui.vertical(|ui| {
                draw_video_indicator_snapshot_cell(
                    ui,
                    egui::vec2(132.0, 64.0),
                    indicator.label(),
                    &audio,
                    &ThumbnailState::Pending,
                    *indicator,
                    AudioThumbnailIndicator::default(),
                    false,
                    0,
                    &[],
                );
            });
        }
    });
}

#[cfg(test)]
mod thumbnail_image_names_tests {
    use super::*;
    use crate::thumb_overlay_layout::ThumbnailNameStyle;

    #[test]
    fn image_names_toggle_only_image_and_zip_image_for_every_grid_variant() {
        let cases = [
            (
                GridItem::Image("photos/sakura.png".into()),
                Some("sakura.png"),
            ),
            (
                GridItem::ZipImage {
                    zip_path: "book.zip".into(),
                    entry_name: "photos/spring/sakura.jpg".to_owned(),
                },
                Some("sakura.jpg"),
            ),
            (GridItem::Folder("photos".into()), None),
            (GridItem::Video("clip.mp4".into()), None),
            (GridItem::Audio("song.flac".into()), None),
            (GridItem::ZipFile("book.zip".into()), None),
            (GridItem::PdfFile("book.pdf".into()), None),
            (GridItem::PdfFile("book.epub".into()), None),
            (
                GridItem::ConvertibleArchive {
                    path: "book.rar".into(),
                    format: crate::archive_converter::ArchiveFormat::Rar,
                },
                None,
            ),
            (
                GridItem::ZipDir {
                    zip_path: "book.zip".into(),
                    dir_prefix: "photos/".to_owned(),
                    is_archive: false,
                    representative: None,
                },
                None,
            ),
            (
                GridItem::ZipDir {
                    zip_path: "book.zip".into(),
                    dir_prefix: "nested.rar/".to_owned(),
                    is_archive: true,
                    representative: None,
                },
                None,
            ),
            (
                GridItem::PdfPage {
                    pdf_path: "book.pdf".into(),
                    page_num: 0,
                    content_type: None,
                },
                None,
            ),
            (
                GridItem::Stack {
                    key: "sakura".to_owned(),
                    representative: "sakura01.png".into(),
                    count: 12,
                },
                None,
            ),
            (
                GridItem::SearchContainer {
                    path: "photos".into(),
                    kind: crate::grid_item::SearchContainerKind::Folder,
                    hit_count: 4,
                    representative: None,
                },
                None,
            ),
            (
                GridItem::CollectionPlaceholder {
                    path: "missing.png".into(),
                    last_known_kind: crate::collection_store::CollectionResolvedKind::Image,
                    reason: crate::grid_item::CollectionPlaceholderReason::Missing,
                },
                None,
            ),
        ];
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let loaded = snapshot_thumbnail(ui.ctx(), "image-names-contract");
            for thumb in [&ThumbnailState::Pending, &loaded] {
                for (item, expected_image_name) in &cases {
                    assert_eq!(image_thumbnail_filename(item, false), None);
                    assert_eq!(image_thumbnail_filename(item, true), *expected_image_name);
                    let item_name = item.name();
                    let content = |include_image_names| {
                        bottom_left_content(
                            item,
                            thumb,
                            &item_name,
                            VideoThumbnailIndicator::BottomLeftBadge,
                            AudioThumbnailIndicator::BottomLeftBadge,
                            include_image_names,
                        )
                    };
                    let off = content(false);
                    let on = content(true);
                    let layout = |include_image_names| {
                        layout_cell_overlays(
                            ui.painter(),
                            egui::Rect::from_min_size(
                                egui::pos2(10.0, 10.0),
                                egui::vec2(300.0, 180.0),
                            ),
                            EditBadgeFlags::default(),
                            3,
                            item,
                            thumb,
                            &[],
                            None,
                            None,
                            false,
                            VideoThumbnailIndicator::BottomLeftBadge,
                            AudioThumbnailIndicator::BottomLeftBadge,
                            false,
                            Some(4),
                            None,
                            None,
                            false,
                            ThumbnailNameStyle {
                                include_image_names,
                                ..Default::default()
                            },
                            true,
                            false,
                        )
                    };
                    let off_layout = layout(false);
                    let on_layout = layout(true);
                    if let Some(expected) = expected_image_name {
                        assert_eq!(off.filename, None, "{item:?}");
                        assert_eq!(on.filename, Some(*expected), "{item:?}");
                        assert_eq!(on.container_kind, None);
                        assert_eq!(on.container_label, None);
                        assert!(off_layout.bottom_left.filename.is_none());
                        assert_eq!(
                            on_layout.bottom_left.filename.as_ref().unwrap().text,
                            *expected
                        );
                        assert!(on_layout.bottom_left.container.is_none());
                    } else {
                        assert_eq!(off, on, "{item:?}");
                        assert_eq!(off_layout, on_layout, "{item:?}");
                        if matches!(
                            item,
                            GridItem::PdfPage { .. }
                                | GridItem::Stack { .. }
                                | GridItem::SearchContainer { .. }
                                | GridItem::CollectionPlaceholder { .. }
                        ) {
                            assert_eq!(on.filename, None, "{item:?}");
                        }
                    }
                }
            }
        });
        drop(crate::test_ui::headless_paint_output(output));
    }

    #[test]
    fn image_names_avoid_bookmark_titles_without_type_icon_or_width_priority() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let name = "春の旅先で撮影した桜と青空と山並みのとても長い名前";
        let cases = [
            (GridItem::Image(format!("{name}.png").into()), true),
            (
                GridItem::ZipImage {
                    zip_path: "book.zip".into(),
                    entry_name: format!("photos/spring/{name}.png"),
                },
                true,
            ),
            (GridItem::Video(format!("{name}.mp4").into()), false),
        ];
        let mut legacy_video_overlap = false;
        let output = ctx.run_ui(Default::default(), |ui| {
            for size in [96.0, 120.0, 160.0] {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(size, size));
                for (item, image_name) in &cases {
                    let make_layout = |bookmark_title| {
                        layout_cell_overlays(
                            ui.painter(),
                            cell,
                            EditBadgeFlags::default(),
                            3,
                            item,
                            &ThumbnailState::Pending,
                            &[],
                            None,
                            bookmark_title,
                            false,
                            VideoThumbnailIndicator::PlayIcon,
                            AudioThumbnailIndicator::default(),
                            false,
                            Some(42),
                            Some("1:02:03"),
                            Some("123P"),
                            false,
                            ThumbnailNameStyle {
                                font_scale: 2.0,
                                max_lines: 3,
                                prioritize_width: false,
                                include_image_names: true,
                            },
                            false,
                            false,
                        )
                    };
                    let mut layout = make_layout(Some("場面"));
                    let title = layout.bookmark_title.as_ref().expect("bookmark title fits");
                    if *image_name {
                        for badge in layout.badge_placements().filter(|badge| {
                            badge.kind != crate::thumb_overlay_layout::BadgeKind::BookmarkTitle
                        }) {
                            assert!(
                                !badge.rect.intersects(title.rect),
                                "{size} / {item:?}: {badge:?}"
                            );
                        }
                    } else {
                        legacy_video_overlap |= layout
                            .bottom_left
                            .filename
                            .as_ref()
                            .is_some_and(|name| name.rect.intersects(title.rect));
                        layout.bookmark_title = None;
                        assert_eq!(layout, make_layout(None), "legacy video at {size}");
                    }
                }
            }
        });
        drop(crate::test_ui::headless_paint_output(output));
        assert!(
            legacy_video_overlap,
            "exercise the preserved legacy video geometry"
        );
    }

    #[test]
    fn image_names_crowded_cells_keep_placements_inside_and_share_paint_and_hit_rects() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let name = "春の旅先で撮影した桜と青空と山並みのとても長い画像のファイル名.png";
        let output = ctx.run_ui(Default::default(), |ui| {
            let loaded = snapshot_thumbnail(ui.ctx(), "image-names-crowded");
            let tags = vec!["旅行".to_owned(), "春".to_owned()];
            for item in [
                GridItem::Image(name.into()),
                GridItem::ZipImage {
                    zip_path: "book.zip".into(),
                    entry_name: format!("photos/spring/{name}"),
                },
            ] {
                for bookmark_title in [None, Some("scene")] {
                    for size in [96.0, 144.0, 240.0] {
                        for prioritize_width in [false, true] {
                            let cell = egui::Rect::from_min_size(
                                egui::pos2(10.0, 10.0),
                                egui::vec2(size, size),
                            );
                            let layout = layout_cell_overlays(
                                ui.painter(),
                                cell,
                                EditBadgeFlags {
                                    page_override: true,
                                    local_adjust: true,
                                    mask: true,
                                    conceal: true,
                                    comic: true,
                                    crop: true,
                                    pin: true,
                                },
                                3,
                                &item,
                                &loaded,
                                &tags,
                                None,
                                bookmark_title,
                                false,
                                VideoThumbnailIndicator::default(),
                                AudioThumbnailIndicator::default(),
                                true,
                                None,
                                None,
                                None,
                                true,
                                ThumbnailNameStyle {
                                    font_scale: 1.5,
                                    max_lines: 3,
                                    prioritize_width,
                                    include_image_names: true,
                                },
                                true,
                                false,
                            );
                            let filename = layout.bottom_left.filename.as_ref();
                            if bookmark_title.is_none() {
                                assert!(filename.is_some(), "image name fits without a title");
                            }
                            if let Some(filename) = filename {
                                assert!(filename.text.lines().count() <= 3);
                                if size == 240.0 && bookmark_title.is_none() {
                                    assert!(filename.text.lines().count() > 1, "exercise wrapping");
                                }
                            }
                            let badges: Vec<_> = layout.badge_placements().collect();
                            let mut reserved =
                                vec![layout.check.unwrap(), layout.book_resume_meter.unwrap()];
                            for badge in badges {
                                assert!(
                                    cell.contains_rect(badge.rect),
                                    "{size} / {prioritize_width}: {badge:?}"
                                );
                                for other in &reserved {
                                    assert!(
                                        !badge.rect.intersects(*other),
                                        "{size} / {prioritize_width}: {badge:?} overlaps {other:?}"
                                    );
                                }
                                reserved.push(badge.rect);
                            }
                            let areas = draw_cell_with_hit_areas(
                                ui,
                                cell,
                                false,
                                true,
                                false,
                                &layout,
                                &item,
                                &loaded,
                                crate::rotation_db::Rotation::None,
                                None,
                                false,
                                VideoThumbnailIndicator::default(),
                                AudioThumbnailIndicator::default(),
                                false,
                                None,
                                &Default::default(),
                            );
                            if let Some(filename) = filename {
                                assert!(areas.rects().contains(&filename.rect));
                                assert!(areas.contains(filename.rect.center()));
                            }
                            assert_eq!(
                                grid_tag_badge_hit_rect(&layout),
                                layout.top_left.tag.as_ref().map(|tag| tag.rect)
                            );
                            if size == 240.0 && bookmark_title.is_none() {
                                assert!(layout.top_left.tag.is_some());
                                assert!(layout.top_left.edit_badges.len() > 1);
                                assert!(layout.bottom_left.rating.is_some());
                            }
                        }
                    }
                }
            }
        });
        drop(crate::test_ui::headless_paint_output(output));
    }
}

#[cfg(test)]
mod bottom_left_content_tests {
    use super::{
        BottomContainerKind, FormatBadgeKind, VIDEO_THUMBNAIL_BADGE_LABEL, bottom_left_content,
        video_thumbnail_indicator_parts,
    };
    use crate::grid_item::{GridItem, ThumbnailState};
    use crate::settings::{AudioThumbnailIndicator, VideoThumbnailIndicator};
    use std::path::PathBuf;

    // 左下レーンのコンテナバッジ / ファイル名プレートの出し分け。レーン共通化 (§2.2) の前は
    // `cell_has_lower_left_container_badge` として同じ規則を検証していた。ユーザー報告
    // 「フォルダ名と ★ が重なる」の退行ガードなので、レイアウト層へ移した後も残す。

    fn loaded() -> ThumbnailState {
        let ctx = egui::Context::default();
        ThumbnailState::loaded_raster(
            ctx.load_texture(
                "dummy",
                egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
                Default::default(),
            ),
            crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                evaluated_display_px: 128,
            },
            false,
            128,
            crate::source_coverage::SourceCoverage::FullSource,
            None,
            None,
        )
    }

    #[test]
    fn folder_shows_its_name_badge_once_the_thumbnail_is_loaded() {
        let folder = GridItem::Folder(PathBuf::from("c:/x"));
        let content = bottom_left_content(
            &folder,
            &loaded(),
            "x",
            VideoThumbnailIndicator::PlayIcon,
            AudioThumbnailIndicator::default(),
            false,
        );
        assert_eq!(content.container_kind, Some(BottomContainerKind::Folder));
        assert_eq!(content.container_label, Some("x"));
        assert_eq!(content.filename, None);
    }

    #[test]
    fn folder_falls_back_to_a_filename_plate_until_it_is_loaded() {
        let folder = GridItem::Folder(PathBuf::from("c:/x"));
        for (label, thumb) in [
            ("pending", ThumbnailState::Pending),
            ("evicted", ThumbnailState::Evicted),
            ("failed", ThumbnailState::Failed),
        ] {
            let content = bottom_left_content(
                &folder,
                &thumb,
                "x",
                VideoThumbnailIndicator::PlayIcon,
                AudioThumbnailIndicator::default(),
                false,
            );
            assert_eq!(content.container_kind, None, "{label}");
            assert_eq!(content.filename, Some("x"), "{label}");
        }
    }

    #[test]
    fn archive_types_always_show_a_format_badge() {
        let zip = GridItem::ZipFile(PathBuf::from("c:/x.zip"));
        let pdf = GridItem::PdfFile(PathBuf::from("c:/x.pdf"));
        let epub = GridItem::PdfFile(PathBuf::from("c:/x.EPUB"));
        let archive = GridItem::ConvertibleArchive {
            path: PathBuf::from("c:/x.7z"),
            format: crate::archive_converter::ArchiveFormat::SevenZ,
        };
        for indicator in VideoThumbnailIndicator::all() {
            for thumb in [
                ThumbnailState::Pending,
                ThumbnailState::Evicted,
                ThumbnailState::Failed,
            ] {
                for (item, label, kind) in [
                    (&zip, "ZIP", FormatBadgeKind::Zip),
                    (&pdf, "PDF", FormatBadgeKind::Pdf),
                    (&epub, "EPUB", FormatBadgeKind::Pdf),
                    (&archive, "7z", FormatBadgeKind::Archive),
                ] {
                    let content = bottom_left_content(
                        item,
                        &thumb,
                        "x",
                        *indicator,
                        AudioThumbnailIndicator::default(),
                        false,
                    );
                    assert_eq!(
                        content.container_kind,
                        Some(BottomContainerKind::Format(kind)),
                        "{label} / {indicator:?}"
                    );
                    assert_eq!(content.container_label, Some(label));
                }
            }
        }
    }

    #[test]
    fn nested_archive_badge_types_preserve_zip_blue_and_converted_archive_orange() {
        let nested_zip = GridItem::ZipDir {
            zip_path: PathBuf::from("c:/outer.zip"),
            dir_prefix: "comic.cbz/".to_owned(),
            is_archive: true,
            representative: None,
        };
        let nested_rar = GridItem::ZipDir {
            zip_path: PathBuf::from("c:/outer.zip"),
            dir_prefix: "comic.rar/".to_owned(),
            is_archive: true,
            representative: None,
        };
        let zip = bottom_left_content(
            &nested_zip,
            &ThumbnailState::Pending,
            "comic.cbz",
            VideoThumbnailIndicator::Hidden,
            AudioThumbnailIndicator::default(),
            false,
        );
        let rar = bottom_left_content(
            &nested_rar,
            &ThumbnailState::Pending,
            "comic.rar",
            VideoThumbnailIndicator::Hidden,
            AudioThumbnailIndicator::default(),
            false,
        );
        assert_eq!(
            zip.container_kind,
            Some(BottomContainerKind::Format(FormatBadgeKind::Zip))
        );
        assert_eq!(zip.container_label, Some("ZIP"));
        assert_eq!(
            rar.container_kind,
            Some(BottomContainerKind::Format(FormatBadgeKind::Archive))
        );
        assert_eq!(rar.container_label, Some("RAR"));
    }

    #[test]
    fn image_like_items_have_no_container_badge() {
        let image = GridItem::Image(PathBuf::from("c:/x.jpg"));
        let zip_image = GridItem::ZipImage {
            zip_path: PathBuf::from("c:/x.zip"),
            entry_name: "p1.jpg".to_string(),
        };
        let pdf_page = GridItem::PdfPage {
            pdf_path: PathBuf::from("c:/x.pdf"),
            page_num: 0,
            content_type: None,
        };
        for item in [&image, &zip_image, &pdf_page] {
            let content = bottom_left_content(
                item,
                &ThumbnailState::Pending,
                "x",
                VideoThumbnailIndicator::PlayIcon,
                AudioThumbnailIndicator::default(),
                false,
            );
            assert_eq!(content.container_kind, None);
        }
        // 既定値では動画・音声ともコンテナバッジを持たず、ファイル名プレートは出る。
        let video = GridItem::Video(PathBuf::from("c:/x.mp4"));
        let content = bottom_left_content(
            &video,
            &ThumbnailState::Pending,
            "x.mp4",
            VideoThumbnailIndicator::default(),
            AudioThumbnailIndicator::default(),
            false,
        );
        assert_eq!(content.container_kind, None);
        assert_eq!(content.filename, Some("x.mp4"));
    }

    #[test]
    fn video_indicator_modes_are_mutually_exclusive_and_keep_the_existing_default() {
        let video = GridItem::Video(PathBuf::from("c:/clip.mp4"));
        for (indicator, play_icon, badge) in [
            (VideoThumbnailIndicator::PlayIcon, true, false),
            (VideoThumbnailIndicator::BottomLeftBadge, false, true),
            (VideoThumbnailIndicator::Hidden, false, false),
        ] {
            let parts = video_thumbnail_indicator_parts(&video, indicator);
            let content = bottom_left_content(
                &video,
                &ThumbnailState::Pending,
                "clip.mp4",
                indicator,
                AudioThumbnailIndicator::default(),
                false,
            );
            assert_eq!(parts.play_icon, play_icon, "{indicator:?}");
            assert_eq!(parts.bottom_left_badge, badge, "{indicator:?}");
            assert!(!(parts.play_icon && parts.bottom_left_badge));
            assert_eq!(content.container_kind.is_some(), badge, "{indicator:?}");
            if badge {
                assert_eq!(
                    content.container_kind,
                    Some(BottomContainerKind::Format(FormatBadgeKind::Video))
                );
                assert_eq!(content.container_label, Some(VIDEO_THUMBNAIL_BADGE_LABEL));
            }
        }

        let default_parts =
            video_thumbnail_indicator_parts(&video, VideoThumbnailIndicator::default());
        assert!(default_parts.play_icon);
        assert!(!default_parts.bottom_left_badge);
    }

    #[test]
    fn audio_cell_contract_is_unchanged_for_every_video_indicator_mode() {
        let audio = GridItem::Audio(PathBuf::from("c:/song.flac"));
        let expected = bottom_left_content(
            &audio,
            &ThumbnailState::Pending,
            "song.flac",
            VideoThumbnailIndicator::PlayIcon,
            AudioThumbnailIndicator::default(),
            false,
        );
        for &indicator in VideoThumbnailIndicator::all() {
            assert_eq!(
                bottom_left_content(
                    &audio,
                    &ThumbnailState::Pending,
                    "song.flac",
                    indicator,
                    AudioThumbnailIndicator::default(),
                    false,
                ),
                expected,
                "{indicator:?}"
            );
            assert_eq!(
                video_thumbnail_indicator_parts(&audio, indicator),
                super::VideoThumbnailIndicatorParts {
                    play_icon: false,
                    bottom_left_badge: false,
                }
            );
        }
    }
}

/// Headless fixture: loaded art, terminal/pending fallback and cut/resume overlays use production painting.
#[doc(hidden)]
pub fn draw_audio_thumbnail_indicator_snapshot_fixture(ui: &mut egui::Ui) {
    let audio = GridItem::Audio(std::path::PathBuf::from("song.mp3"));
    let loaded = snapshot_thumbnail(ui.ctx(), "audio-indicator-art");
    let tags = vec!["音楽".to_owned()];
    ui.set_width(440.0);
    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
    ui.heading("音声サムネイルの目印");
    ui.horizontal(|ui| {
        for &indicator in AudioThumbnailIndicator::all() {
            ui.vertical(|ui| {
                draw_video_indicator_snapshot_cell(
                    ui,
                    egui::vec2(136.0, 90.0),
                    indicator.label(),
                    &audio,
                    &loaded,
                    VideoThumbnailIndicator::Hidden,
                    indicator,
                    false,
                    3,
                    &tags,
                );
            });
        }
    });
    ui.horizontal(|ui| {
        for (label, thumb) in [
            ("画像なし", ThumbnailState::NoArt),
            ("失敗・なし設定", ThumbnailState::Failed),
            ("生成中", ThumbnailState::Pending),
        ] {
            ui.vertical(|ui| {
                draw_video_indicator_snapshot_cell(
                    ui,
                    egui::vec2(136.0, 84.0),
                    label,
                    &audio,
                    &thumb,
                    VideoThumbnailIndicator::Hidden,
                    AudioThumbnailIndicator::Hidden,
                    false,
                    0,
                    &[],
                );
            });
        }
    });
    ui.horizontal(|ui| {
        for &indicator in AudioThumbnailIndicator::all() {
            ui.vertical(|ui| {
                ui.small("切り取り・再生位置");
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(136.0, 84.0), egui::Sense::hover());
                let layout = layout_cell_overlays(
                    ui.painter(),
                    rect,
                    EditBadgeFlags::default(),
                    3,
                    &audio,
                    &loaded,
                    &tags,
                    None,
                    None,
                    false,
                    VideoThumbnailIndicator::Hidden,
                    indicator,
                    false,
                    None,
                    Some("3:45"),
                    None,
                    true,
                    crate::thumb_overlay_layout::ThumbnailNameStyle::default(),
                    false,
                    false,
                );
                draw_cell(
                    ui,
                    rect,
                    false,
                    false,
                    false,
                    &layout,
                    &audio,
                    &loaded,
                    crate::rotation_db::Rotation::None,
                    None,
                    false,
                    VideoThumbnailIndicator::Hidden,
                    indicator,
                    true,
                    Some(0.6),
                    &crate::folder_cell_background::FolderCellBackground::default(),
                );
            });
        }
    });
}

#[cfg(test)]
mod audio_indicator_tests {
    use super::*;
    #[test]
    fn audio_thumbnail_indicator_terminal_fallback_is_independent_of_setting() {
        let audio = GridItem::Audio("song.mp3".into());
        for thumb in [
            ThumbnailState::Pending,
            ThumbnailState::Evicted,
            ThumbnailState::NoArt,
            ThumbnailState::Failed,
        ] {
            for &indicator in AudioThumbnailIndicator::all() {
                assert_eq!(
                    audio_thumbnail_indicator_parts(&audio, &thumb, indicator),
                    AudioThumbnailIndicatorParts {
                        music_icon: true,
                        bottom_left_badge: false
                    }
                );
            }
        }
    }

    #[test]
    fn audio_thumbnail_indicator_loaded_art_has_exactly_the_requested_marker() {
        let ctx = egui::Context::default();
        let loaded = snapshot_thumbnail(&ctx, "audio-indicator-test");
        let audio = GridItem::Audio("song.mp3".into());
        for (indicator, expected) in [
            (
                AudioThumbnailIndicator::MusicNoteIcon,
                AudioThumbnailIndicatorParts {
                    music_icon: true,
                    bottom_left_badge: false,
                },
            ),
            (
                AudioThumbnailIndicator::BottomLeftBadge,
                AudioThumbnailIndicatorParts {
                    music_icon: false,
                    bottom_left_badge: true,
                },
            ),
            (
                AudioThumbnailIndicator::Hidden,
                AudioThumbnailIndicatorParts {
                    music_icon: false,
                    bottom_left_badge: false,
                },
            ),
            (
                AudioThumbnailIndicator::Unknown,
                AudioThumbnailIndicatorParts {
                    music_icon: true,
                    bottom_left_badge: false,
                },
            ),
        ] {
            assert_eq!(
                audio_thumbnail_indicator_parts(&audio, &loaded, indicator),
                expected
            );
            let content = bottom_left_content(
                &audio,
                &loaded,
                "song.mp3",
                VideoThumbnailIndicator::PlayIcon,
                indicator,
                false,
            );
            assert_eq!(
                content.container_kind,
                expected
                    .bottom_left_badge
                    .then_some(BottomContainerKind::Format(FormatBadgeKind::Audio))
            );
        }
        let video = GridItem::Video("scene.mp4".into());
        assert_eq!(
            audio_thumbnail_indicator_parts(
                &video,
                &loaded,
                AudioThumbnailIndicator::MusicNoteIcon
            ),
            AudioThumbnailIndicatorParts {
                music_icon: false,
                bottom_left_badge: false
            }
        );
    }
}

#[cfg(test)]
#[path = "grid_type_icon_tests.rs"]
mod type_icon_tests;

#[cfg(test)]
mod auto_cover_paint_tests {
    use super::*;
    use crate::cover_auto_material::{AutoCropResults, AutoMaterial};
    use crate::folder_thumb_pins::CoverCrop;
    use crate::rotation_db::Rotation;

    #[test]
    fn auto_cover_late_pixels_keep_four_way_material_and_use_live_angle() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("delayed.zip");
        let key = crate::adjustment_db::zip_entry_key(&path, "cover.png");
        app.items = vec![GridItem::ZipFile(path)];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![Some((1, 1))];
        app.keep_set.insert(0);
        app.keep_range = (0, 1);
        app.settings.thumb_aspect_auto = true;
        let material = AutoMaterial::Automatic(AutoCropResults::new([
            None,
            CoverCrop::new([0, 0, 500_000, 1_000_000]).unwrap(),
            None,
            None,
        ]));
        let generation = app.items_generation;
        let request_id = app
            .requested
            .begin(
                0,
                generation,
                crate::app::thumbnail_requests::ThumbnailRequestKind::Normal,
                None,
            )
            .unwrap();
        let pixels = crate::thumb_loader::ThumbMsg::from_legacy_parts(
            0,
            Some(egui::ColorImage::filled([400, 200], egui::Color32::WHITE)),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            None,
            Some((400, 200)),
            None,
            false,
            false,
            0,
            generation,
        )
        .with_request_id(request_id)
        .with_cover(crate::cover_identity::CoverIdentity::Page(key.clone()))
        .with_auto_material(material);
        app.update_rotation_page_owner([(key.clone(), Rotation::Cw90)]);
        app.tx.send(pixels).unwrap();
        app.poll_thumbnails(&ctx, crate::app::ThumbnailConsumptionPolicy::Grid);
        let ThumbnailState::Loaded {
            tex, auto_material, ..
        } = &app.thumbnails[0]
        else {
            panic!("late automatic material must be accepted");
        };
        assert_eq!(*auto_material, material);
        let texture_id = tex.id();
        let view = app.thumbnails[0].tile_view_for_texture(tex, app.grid_tile_rotation_memory(0));
        assert_eq!(view.displayed_size, egui::vec2(200.0, 200.0));
        assert_eq!(view.uv.max.x, 0.5);
        assert_eq!(
            app.auto_aspect.samples.get(&0),
            Some(&0.5),
            "samples remain zero-degree"
        );
        app.update_rotation_page_owner([(key, Rotation::Cw180)]);
        let ThumbnailState::Loaded {
            tex, auto_material, ..
        } = &app.thumbnails[0]
        else {
            panic!("rotation must preserve accepted material");
        };
        assert_eq!(tex.id(), texture_id);
        assert_eq!(*auto_material, material);
        assert_eq!(
            app.thumbnails[0]
                .tile_view_for_texture(tex, app.grid_tile_rotation_memory(0))
                .displayed_size,
            egui::vec2(400.0, 200.0)
        );
        assert_eq!(app.auto_aspect.samples.get(&0), Some(&0.5));
        assert!(!app.requested.contains_key(&0));
    }

    #[test]
    fn auto_cover_paint_and_hit_geometry_follow_current_angle_without_reupload() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "automatic-cover",
            egui::ColorImage::filled([400, 200], egui::Color32::WHITE),
            Default::default(),
        );
        let texture_id = texture.id();
        let mut thumb = ThumbnailState::loaded_raster(
            texture.clone(),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            400,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((400, 200)),
            None,
        );
        if let ThumbnailState::Loaded { auto_material, .. } = &mut thumb {
            *auto_material = AutoMaterial::Automatic(AutoCropResults::new([
                CoverCrop::new([0, 0, 500_000, 1_000_000]).unwrap(),
                None,
                CoverCrop::new([500_000, 0, 1_000_000, 1_000_000]).unwrap(),
                None,
            ]));
        }
        let inner = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(300.0, 300.0));
        for (angle, size, first_uv) in [
            (
                Rotation::None,
                egui::vec2(300.0, 300.0),
                egui::pos2(0.0, 0.0),
            ),
            (
                Rotation::Cw90,
                egui::vec2(150.0, 300.0),
                egui::pos2(0.0, 1.0),
            ),
            (
                Rotation::Cw180,
                egui::vec2(300.0, 300.0),
                egui::pos2(1.0, 1.0),
            ),
            (
                Rotation::Cw270,
                egui::vec2(150.0, 300.0),
                egui::pos2(1.0, 0.0),
            ),
        ] {
            let mut hit = egui::Rect::NOTHING;
            let output =
                crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        hit = draw_thumb_texture(ui.painter(), inner, &texture, &thumb, angle);
                    });
                }));
            assert_eq!(hit, egui::Rect::from_center_size(inner.center(), size));
            let mesh = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => Some(mesh),
                    _ => None,
                })
                .expect("production thumbnail texture mesh");
            assert_eq!(mesh.vertices[0].uv, first_uv);
            assert_eq!(mesh.calc_bounds(), hit);
            assert_eq!(texture.id(), texture_id);
        }
    }
}

#[cfg(test)]
mod thumbnail_standin_paint_tests {
    use super::*;
    use crate::rotation_db::Rotation;

    #[derive(Clone, Copy)]
    enum PaintPass {
        Normal,
        SelectedRepaint,
        HitAreas,
    }

    fn cell() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(208.0, 208.0))
    }

    fn standin(ctx: &egui::Context) -> ThumbnailDisplayImage {
        ThumbnailDisplayImage {
            tex: ctx.load_texture(
                "old-adjusted-cover",
                egui::ColorImage::filled([400, 200], egui::Color32::WHITE),
                Default::default(),
            ),
            view: crate::cover_auto_material::AutoCropView {
                uv: egui::Rect::from_min_max(egui::pos2(0.25, 0.25), egui::pos2(0.75, 0.75)),
                displayed_size: egui::vec2(100.0, 200.0),
                source_dims: (200, 100),
                layout_dims: None,
            },
            rotation: Rotation::Cw90,
        }
    }

    fn paint(
        ctx: &egui::Context,
        item: &GridItem,
        thumb: &ThumbnailState,
        image: Option<&ThumbnailDisplayImage>,
        pass: PaintPass,
        layout: &ThumbnailOverlayLayout,
    ) -> (Vec<egui::Shape>, ThumbnailHitAreas) {
        let mut areas = ThumbnailHitAreas::default();
        let selected = matches!(pass, PaintPass::SelectedRepaint);
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(260.0, 260.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        // The new Pending cell deliberately has a different angle.
                        if matches!(pass, PaintPass::HitAreas) {
                            areas = draw_cell_with_hit_areas_and_display_image(
                                ui,
                                cell(),
                                selected,
                                layout.check.is_some(),
                                false,
                                layout,
                                item,
                                thumb,
                                Rotation::Cw180,
                                None,
                                false,
                                VideoThumbnailIndicator::PlayIcon,
                                AudioThumbnailIndicator::Hidden,
                                false,
                                None,
                                &crate::folder_cell_background::FolderCellBackground::default(),
                                image,
                            );
                        } else {
                            draw_cell_with_display_image(
                                ui,
                                cell(),
                                selected,
                                layout.check.is_some(),
                                false,
                                layout,
                                item,
                                thumb,
                                Rotation::Cw180,
                                None,
                                false,
                                VideoThumbnailIndicator::PlayIcon,
                                AudioThumbnailIndicator::Hidden,
                                false,
                                None,
                                &crate::folder_cell_background::FolderCellBackground::default(),
                                image,
                            );
                        }
                    });
            },
        ));
        (
            output.shapes.into_iter().map(|shape| shape.shape).collect(),
            areas,
        )
    }

    fn image_mesh(shapes: &[egui::Shape], id: egui::TextureId) -> Option<&egui::epaint::Mesh> {
        for shape in shapes {
            match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == id => return Some(mesh),
                egui::Shape::Vec(children) => {
                    if let Some(mesh) = image_mesh(children, id) {
                        return Some(mesh);
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[test]
    fn pending_standin_normal_repaint_and_hit_areas_share_old_cover_geometry() {
        let ctx = egui::Context::default();
        let image = standin(&ctx);
        let expected = egui::Rect::from_center_size(cell().center(), egui::vec2(100.0, 200.0));
        for item in [
            GridItem::Image("new.png".into()),
            GridItem::Folder("new-folder".into()),
            GridItem::ZipFile("new.zip".into()),
            GridItem::PdfFile("new.pdf".into()),
            GridItem::ConvertibleArchive {
                path: "new.rar".into(),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::Video("new.mp4".into()),
            GridItem::Audio("new.mp3".into()),
        ] {
            let thumb = ThumbnailState::Pending;
            for pass in [
                PaintPass::Normal,
                PaintPass::SelectedRepaint,
                PaintPass::HitAreas,
            ] {
                let (shapes, hits) =
                    paint(&ctx, &item, &thumb, Some(&image), pass, &Default::default());
                let mesh = image_mesh(&shapes, image.tex.id()).expect("old cover must be drawn");
                assert_eq!(mesh.calc_bounds(), expected, "{item:?}");
                assert_eq!(
                    mesh.vertices[0].uv,
                    egui::pos2(0.25, 0.75),
                    "old crop and angle"
                );
                if matches!(pass, PaintPass::HitAreas) {
                    assert!(
                        hits.rects().contains(&expected),
                        "image hit area must match paint"
                    );
                }
                assert!(matches!(thumb, ThumbnailState::Pending));
            }
        }
    }

    #[test]
    fn standin_keeps_new_selection_check_filename_and_pending_audio_mark() {
        let ctx = egui::Context::default();
        let image = standin(&ctx);
        let item = GridItem::Audio("new-song.mp3".into());
        let mut layout = ThumbnailOverlayLayout::default();
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |ui| {
            layout = layout_cell_overlays(
                ui.painter(),
                cell(),
                EditBadgeFlags::default(),
                0,
                &item,
                &ThumbnailState::Pending,
                &[],
                None,
                None,
                false,
                VideoThumbnailIndicator::PlayIcon,
                AudioThumbnailIndicator::Hidden,
                true,
                None,
                None,
                None,
                false,
                Default::default(),
                false,
                false,
            );
        }));
        drop(output);
        assert_eq!(
            layout.bottom_left.filename.as_ref().unwrap().text,
            "new-song.mp3"
        );
        let (shapes, _) = paint(
            &ctx,
            &item,
            &ThumbnailState::Pending,
            Some(&image),
            PaintPass::SelectedRepaint,
            &layout,
        );
        assert!(image_mesh(&shapes, image.tex.id()).is_some());
        assert!(
            shapes.iter().any(|shape| matches!(shape,
                egui::Shape::Rect(rect) if rect.rect == cell() && rect.stroke.width == 2.0
            )),
            "selection border still belongs to the new cell"
        );
        assert!(
            shapes.iter().any(|shape| matches!(shape,
                egui::Shape::Circle(circle) if circle.fill == egui::Color32::from_rgb(40, 140, 40)
            )),
            "new check overlay remains visible"
        );
        // Hidden only hides the marker for Loaded art. Pending must retain its
        // fallback music icon even when a stand-in supplies the image.
        let note_bounds = crate::ui_helpers::music_icon_shapes(
            cell().shrink(4.0),
            ctx.global_style().visuals.dark_mode,
        )[3]
        .visual_bounding_rect();
        assert!(
            shapes
                .iter()
                .any(|shape| shape.visual_bounding_rect() == note_bounds),
            "Pending audio must keep its full-size music icon"
        );
    }

    #[test]
    fn non_pending_cells_ignore_display_standin_and_loaded_uses_real_texture() {
        let ctx = egui::Context::default();
        let image = standin(&ctx);
        let real = ctx.load_texture(
            "new-real",
            egui::ColorImage::filled([40, 20], egui::Color32::RED),
            Default::default(),
        );
        let loaded = ThumbnailState::loaded_raster(
            real.clone(),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            40,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((40, 20)),
            None,
        );
        for thumb in [
            loaded,
            ThumbnailState::Evicted,
            ThumbnailState::Failed,
            ThumbnailState::NoArt,
        ] {
            for pass in [
                PaintPass::Normal,
                PaintPass::SelectedRepaint,
                PaintPass::HitAreas,
            ] {
                let (shapes, _) = paint(
                    &ctx,
                    &GridItem::Image("new.png".into()),
                    &thumb,
                    Some(&image),
                    pass,
                    &Default::default(),
                );
                assert!(image_mesh(&shapes, image.tex.id()).is_none());
                assert_eq!(
                    image_mesh(&shapes, real.id()).is_some(),
                    matches!(thumb, ThumbnailState::Loaded { .. })
                );
            }
        }
    }
}

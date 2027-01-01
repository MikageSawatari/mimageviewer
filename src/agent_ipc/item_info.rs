//! Column-specific, read-only metadata projection. No UI hydration.
use std::io::{Cursor, Read, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use mimageviewer_agent_ipc::*;

use crate::grid_item::GridItem;

const MAX_ZIP_BYTES: u64 = 64 * 1024 * 1024;

fn check_cancel(cancel: &AtomicBool) -> Result<(), AgentError> {
    if cancel.load(Ordering::Acquire) {
        Err(super::cancelled())
    } else {
        Ok(())
    }
}

fn bad_item() -> AgentError {
    super::error(ErrorCode::BadRequest, "項目の指定が正しくありません")
}

fn milliseconds(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => i64::try_from(elapsed.as_millis()).ok(),
        Err(before) => i64::try_from(before.duration().as_millis())
            .ok()?
            .checked_neg(),
    }
}

fn available<T>(value: Option<T>) -> InfoField<T> {
    value.map_or(InfoField::Unavailable, InfoField::Present)
}

fn pixel_dimensions(dims: Option<(u32, u32)>) -> InfoField<Dimensions> {
    available(dims.map(|(width, height)| Dimensions {
        width,
        height,
        unit: DimensionUnit::Pixels,
    }))
}

#[cfg(test)]
pub(super) fn read(
    input: &ItemRef,
    permission: PermissionSnapshot,
    cancel: &AtomicBool,
) -> Result<ItemInfo, AgentError> {
    read_with_auto_tag_context(input, permission, cancel, None)
}

#[cfg(test)]
pub(super) fn read_with_auto_tag_context(
    input: &ItemRef,
    permission: PermissionSnapshot,
    cancel: &AtomicBool,
    auto_context: Option<&crate::auto_tags::AutoTagReadContext>,
) -> Result<ItemInfo, AgentError> {
    read_with_media_context(
        input,
        permission,
        cancel,
        auto_context,
        None,
        AGENT_PROTOCOL_VERSION,
    )
}

pub(super) fn read_with_media_context(
    input: &ItemRef,
    permission: PermissionSnapshot,
    cancel: &AtomicBool,
    auto_context: Option<&crate::auto_tags::AutoTagReadContext>,
    media: Option<&mut super::media::MediaRequest<'_>>,
    adapter_protocol_version: u32,
) -> Result<ItemInfo, AgentError> {
    check_cancel(cancel)?;
    let path = super::input_path::validate(&input.path)?;
    let metadata = std::fs::metadata(path).ok();
    check_cancel(cancel)?;
    let kind = if metadata.as_ref().is_some_and(std::fs::Metadata::is_dir) {
        ItemKind::Folder
    } else {
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        super::item_kind_from_extension(&extension)
    };
    let mut output = ItemInfo {
        auto_tags: if permission.auto_tags {
            AutoTagsField::None
        } else {
            AutoTagsField::NotPermitted
        },
        item: input.clone(),
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        kind,
        size: available(metadata.as_ref().map(std::fs::Metadata::len)),
        modified: available(
            metadata
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(milliseconds),
        ),
        dimensions: InfoField::NotApplicable,
        rating: 0,
        tags: InfoField::Present(Vec::new()),
        container_size: None,
        container_modified: None,
        container_tags: Vec::new(),
        exif: InfoField::NotApplicable,
        generation: InfoField::NotApplicable,
        media: InfoField::NotApplicable,
        post: PostField::NotApplicable,
        sidecar: SidecarField::NotApplicable,
        ai_caption: if permission.ai_captions {
            CaptionField::None
        } else {
            CaptionField::NotPermitted
        },
        container_ai_caption: None,
        transcript: if permission.transcripts {
            TranscriptField::None
        } else {
            TranscriptField::NotPermitted
        },
    };

    let mut legacy_rating_key = None;
    let grid_item = if let Some(subresource) = &input.subresource {
        output.kind = ItemKind::Image;
        output.container_size = metadata.as_ref().map(std::fs::Metadata::len);
        output.container_modified = metadata
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(milliseconds);
        output.tags = InfoField::NotApplicable;
        match kind {
            ItemKind::Pdf
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pdf")) =>
            {
                let page = subresource.strip_prefix("page_").ok_or_else(bad_item)?;
                let page_num = page.parse::<u32>().map_err(|_| bad_item())?;
                if page_num.to_string() != page {
                    return Err(bad_item());
                }
                output.name = format!("Page {}", u64::from(page_num) + 1);
                output.size = InfoField::NotApplicable;
                output.modified = InfoField::NotApplicable;
                // This existing call waits until the actual PDF IPC completes. Do not
                // add AbortOnCancel(Some(cancel)): the outer deadline may reply first,
                // but its Permit must remain held while this worker still owns IPC.
                check_cancel(cancel)?;
                let sizes = crate::pdf_loader::get_page_sizes_anonymous(path, None);
                check_cancel(cancel)?;
                output.dimensions = match sizes {
                    Ok(sizes) => {
                        let &(width, height) = sizes.get(page_num as usize).ok_or_else(bad_item)?;
                        if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
                            InfoField::Present(Dimensions {
                                width: width.round() as u32,
                                height: height.round() as u32,
                                unit: DimensionUnit::Points,
                            })
                        } else {
                            InfoField::Unavailable
                        }
                    }
                    Err(_) => InfoField::Unavailable,
                };
                GridItem::PdfPage {
                    pdf_path: path.to_owned(),
                    page_num,
                    content_type: None,
                }
            }
            ItemKind::Archive
                if path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    crate::folder_tree::is_zip_extension(&e.to_ascii_lowercase())
                }) =>
            {
                let member = subresource.replace('\\', "/");
                let is_directory = member.ends_with('/');
                let reference = member.strip_suffix('/').unwrap_or(&member);
                crate::book_scope::validate_relative_reference(reference)
                    .map_err(|_| bad_item())?;
                if is_directory {
                    let identity = read_zip_directory_identity(path, &member, cancel);
                    check_cancel(cancel)?;
                    let identity = match identity {
                        Ok(Some(identity)) => identity,
                        Ok(None) => {
                            return Err(super::error(
                                ErrorCode::BadRequest,
                                "大きすぎる入れ子の ZIP があります",
                            ));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            return Err(bad_item());
                        }
                        Err(_) => return Err(super::internal()),
                    };
                    let is_archive = crate::zip_tree::segment_is_archive(
                        crate::grid_item::zipdir_display_name(&identity.name),
                    );
                    legacy_rating_key = Some(super::metadata_write::zip_directory_rating_key(
                        path,
                        &identity.legacy_name,
                    ));
                    output.kind = if is_archive {
                        ItemKind::Archive
                    } else {
                        ItemKind::Folder
                    };
                    output.name = crate::grid_item::zipdir_display_name(&identity.name).to_owned();
                    output.item.subresource = Some(identity.name.clone());
                    output.size = InfoField::NotApplicable;
                    output.modified = InfoField::NotApplicable;
                    GridItem::ZipDir {
                        zip_path: path.to_owned(),
                        dir_prefix: identity.name,
                        is_archive,
                        representative: None,
                    }
                } else {
                    let extension = Path::new(&member)
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !crate::folder_tree::is_member_image_ext(&extension) {
                        return Err(bad_item());
                    }
                    let zip = read_zip(path, &member, cancel);
                    check_cancel(cancel)?;
                    let member = match zip {
                        Ok(zip) => {
                            legacy_rating_key =
                                Some(crate::adjustment_db::zip_entry_key(path, &zip.legacy_name));
                            output.size = available(zip.size);
                            output.modified = available(zip.modified);
                            if let Some(bytes) = zip.bytes {
                                output.dimensions = pixel_dimensions(bytes_dimensions_cancellable(
                                    &bytes,
                                    &member,
                                    Some(cancel),
                                ));
                                check_cancel(cancel)?;
                                output.exif = project_exif(
                                    crate::exif_reader::read_exif_from_bytes(&bytes, &[]),
                                    permission.gps,
                                );
                                check_cancel(cancel)?;
                                output.generation = project_generation(
                                    crate::png_metadata::extract_metadata_from_bytes_for_agent(
                                        &bytes,
                                    ),
                                );
                                if adapter_protocol_version >= 10 {
                                    output.post = super::media::bytes_post(&bytes, cancel);
                                }
                            } else {
                                output.dimensions = InfoField::TooLarge;
                                output.exif = InfoField::TooLarge;
                                output.generation = InfoField::TooLarge;
                                output.post = PostField::Unavailable;
                            }
                            zip.name
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            return Err(bad_item());
                        }
                        Err(_) => {
                            output.size = InfoField::Unavailable;
                            output.modified = InfoField::Unavailable;
                            output.dimensions = InfoField::Unavailable;
                            output.exif = InfoField::Unavailable;
                            output.generation = InfoField::Unavailable;
                            output.post = PostField::Unavailable;
                            member
                        }
                    };
                    output.name = crate::zip_loader::entry_basename(&member).to_owned();
                    output.item.subresource = Some(member.clone());
                    GridItem::ZipImage {
                        zip_path: path.to_owned(),
                        entry_name: member,
                    }
                }
            }
            _ => return Err(bad_item()),
        }
    } else {
        if kind == ItemKind::Image {
            output.dimensions = pixel_dimensions(crate::remote_ipc::file_image_dims_cancellable(
                path,
                Some(cancel),
            ));
            check_cancel(cancel)?;
            output.exif = project_exif(crate::exif_reader::read_exif(path, &[]), permission.gps);
            check_cancel(cancel)?;
            output.generation =
                project_generation(crate::png_metadata::extract_metadata_for_agent(path));
            if adapter_protocol_version >= 10 {
                output.post = super::media::image_post(path, cancel);
                check_cancel(cancel)?;
                output.sidecar = super::media::sidecar(path, permission.sidecars, cancel);
            }
        } else if adapter_protocol_version >= 10
            && matches!(kind, ItemKind::Video | ItemKind::Audio)
        {
            if let Some(media) = media {
                let value = media.read(path, kind == ItemKind::Audio, media.item_budget());
                output.media = value.media;
                output.post = value.post;
                output.dimensions = value.dimensions;
            } else {
                output.media = InfoField::Unavailable;
                output.dimensions = if kind == ItemKind::Video {
                    InfoField::Unavailable
                } else {
                    InfoField::NotApplicable
                };
                output.post = PostField::Unavailable;
            }
        }
        GridItem::Image(path.to_owned())
    };

    check_cancel(cancel)?;
    enrich(&mut output, &grid_item, path, legacy_rating_key.as_deref())?;
    enrich_caption(&mut output, path, metadata.as_ref(), permission.ai_captions)?;
    enrich_auto_tags(&mut output, path, permission.auto_tags, auto_context)?;
    enrich_transcript(&mut output, path, metadata.as_ref(), permission.transcripts)?;
    trim_descriptions_for_adapter(&mut output, adapter_protocol_version)?;
    check_cancel(cancel)?;
    Ok(output)
}

fn enrich_auto_tags(
    output: &mut ItemInfo,
    path: &Path,
    permitted: bool,
    context: Option<&crate::auto_tags::AutoTagReadContext>,
) -> Result<(), AgentError> {
    // Pages/ZIP members have no automatic layer: it belongs to their book's cover.
    // Do not read the store or source settings when permission is absent.
    if !permitted
        || output.item.subresource.is_some()
        || !matches!(
            output.kind,
            ItemKind::Image | ItemKind::Archive | ItemKind::Pdf | ItemKind::Folder
        )
    {
        return Ok(());
    }
    let Some(context) = context else {
        return Ok(());
    };
    let context = context.clone().for_mcp(permitted);
    let source_settings =
        crate::settings_db::with_db_result(|db| db.load_caption_source_settings())
            .map_err(|_| super::internal())?;
    use crate::auto_tag_display_cache::{AutoTagDisplaySource, read_for_agent};
    let source = if output.kind == ItemKind::Image {
        AutoTagDisplaySource::Image {
            books_root: Some(source_settings.books_root),
        }
    } else if matches!(
        output.kind,
        ItemKind::Archive | ItemKind::Pdf | ItemKind::Folder
    ) {
        AutoTagDisplaySource::Book {
            kind: crate::app::book_cover::BookKind::for_path(path),
            env: caption_book_env(source_settings).map_err(|_| super::internal())?,
        }
    } else {
        return Ok(());
    };
    let value = read_for_agent(
        &crate::tags_db::TagsDb::db_path(),
        &crate::tags_db::item_key_for_path(path),
        path,
        &source,
        &context,
    )
    .map_err(|error| {
        log::error!("agent_ipc: automatic tag read failed: {error}");
        super::internal()
    })?;
    output.auto_tags = project_auto_tags(value, &context);
    Ok(())
}

fn project_auto_tags(
    value: crate::auto_tag_display_cache::AutoTagDisplayValue,
    context: &crate::auto_tags::AutoTagReadContext,
) -> AutoTagsField {
    let stale = value.current.as_ref().map(|_| value.is_stale());
    let Some(item) = value.item else {
        return AutoTagsField::None;
    };
    let mut info = AutoTagsInfo {
        general: Vec::new(),
        character: Vec::new(),
        copyright: Vec::new(),
        ratings: AutoTagRatingInfo {
            general: item.ratings.general,
            sensitive: item.ratings.sensitive,
            questionable: item.ratings.questionable,
            explicit: item.ratings.explicit,
        },
        model: item.record.model_id,
        vocab_version: item.record.vocab_version,
        created_at: item.record.created_at,
        stale,
    };
    for term in item.tags {
        let name = context
            .dictionary
            .display_name(&term.tag, context.name_mode)
            .into_owned();
        let group = match term.category {
            crate::auto_tags::AutoTagCategory::General => &mut info.general,
            crate::auto_tags::AutoTagCategory::Character => &mut info.character,
            crate::auto_tags::AutoTagCategory::Copyright => &mut info.copyright,
        };
        group.push(AutoTagTermInfo {
            tag: term.tag,
            name,
            score: term.score,
        });
    }
    AutoTagsField::Present(info)
}

fn enrich_transcript(
    output: &mut ItemInfo,
    path: &Path,
    metadata: Option<&std::fs::Metadata>,
    permitted: bool,
) -> Result<(), AgentError> {
    // Non-media, containers and their subresources never query this store.
    if output.item.subresource.is_some()
        || !matches!(output.kind, ItemKind::Video | ItemKind::Audio)
        || !metadata.is_some_and(std::fs::Metadata::is_file)
    {
        return Ok(());
    }
    output.transcript = read_transcript_summary(
        &crate::transcript_db::TranscriptDb::db_path(),
        path,
        metadata.and_then(crate::transcript_db::FileSignature::from_metadata),
        permitted,
    )?;
    Ok(())
}

/// Runs on the metadata response worker. Permission precedes opening the store;
/// segment text is counted here but never included in the item-info response.
fn read_transcript_summary(
    db_path: &Path,
    path: &Path,
    current_signature: Option<crate::transcript_db::FileSignature>,
    permitted: bool,
) -> Result<TranscriptField, AgentError> {
    use crate::transcript_db::{TranscriptDb, TranscriptStatus};
    if !permitted {
        return Ok(TranscriptField::NotPermitted);
    }
    let result = (|| {
        let Some(db) = TranscriptDb::open_read_only(db_path)? else {
            return Ok(TranscriptField::None);
        };
        let Some(row) = db.get(&TranscriptDb::normalize_path(path))? else {
            return Ok(TranscriptField::None);
        };
        if row.status == TranscriptStatus::Failed {
            return Ok(TranscriptField::Failed);
        }
        Ok(TranscriptField::Present(transcript_info(
            &row,
            current_signature,
        )))
    })();
    result.map_err(|error: rusqlite::Error| {
        log::error!("agent_ipc: transcript summary read failed: {error}");
        super::internal()
    })
}

/// Metadata shared by item-info summaries and paginated transcript responses.
pub(super) fn transcript_info(
    row: &crate::transcript_db::TranscriptRow,
    current_signature: Option<crate::transcript_db::FileSignature>,
) -> TranscriptInfo {
    TranscriptInfo {
        model: row.model_id.clone(),
        created_at: row.created_at,
        audio_stream: row.audio_stream,
        duration_secs: row.duration_ms as f64 / 1000.0,
        segment_count: row.segments.len() as u64,
        char_count: row
            .segments
            .iter()
            .map(|(_, _, text)| text.chars().count() as u64)
            .sum(),
        stale: crate::transcript_display_cache::transcript_is_stale(
            row.signature,
            current_signature,
            row.config_version,
        ),
    }
}

fn enrich_caption(
    output: &mut ItemInfo,
    path: &Path,
    metadata: Option<&std::fs::Metadata>,
    permitted: bool,
) -> Result<(), AgentError> {
    let partial = output.item.subresource.is_some();
    if !partial
        && permitted
        && !matches!(
            output.kind,
            ItemKind::Image | ItemKind::Archive | ItemKind::Pdf | ItemKind::Folder
        )
    {
        return Ok(());
    }
    let field = read_caption(
        &crate::ai_caption_db::CaptionDb::db_path(),
        path,
        if !partial && output.kind == ItemKind::Image {
            metadata
        } else {
            None
        },
        permitted,
    )?;
    if partial {
        output.container_ai_caption = Some(field);
    } else {
        output.ai_caption = field;
    }
    Ok(())
}

/// All caption I/O stays on the existing metadata worker. In particular, the
/// permission check precedes even opening the store (including absent stores).
fn read_caption(
    db_path: &Path,
    path: &Path,
    image_metadata: Option<&std::fs::Metadata>,
    permitted: bool,
) -> Result<CaptionField, AgentError> {
    use crate::ai_caption_db::{CaptionDb, CaptionStatus, FileSignature};
    if !permitted {
        return Ok(CaptionField::NotPermitted);
    }
    let result = (|| {
        let Some(db) = CaptionDb::open_read_only(db_path)? else {
            return Ok(CaptionField::None);
        };
        let Some(row) = db.get(&CaptionDb::normalize_path(path))? else {
            return Ok(CaptionField::None);
        };
        if row.status != CaptionStatus::Ok {
            return Ok(CaptionField::None);
        }
        let source_settings =
            crate::settings_db::with_db_result(|db| db.load_caption_source_settings())
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let (current, rotation_key) = if let Some(metadata) = image_metadata {
            (
                FileSignature::from_metadata(metadata).map(|signature| (signature, String::new())),
                crate::edit_source::caption_rotation_key(
                    &crate::thumb_loader::ReadLocation::File(path.to_owned()),
                    Some(&source_settings.books_root),
                ),
            )
        } else {
            use crate::app::book_cover::{BookCover, BookKind, resolve_book_cover};
            let env = caption_book_env(source_settings)?;
            match resolve_book_cover(path, BookKind::for_path(path), &env) {
                BookCover::Readable(cover) => {
                    let key = crate::edit_source::caption_rotation_key(
                        &cover.location,
                        env.books_root.as_deref(),
                    );
                    (Some((cover.signature, cover.cover_ref)), key)
                }
                BookCover::VideoFrame {
                    signature,
                    cover_ref,
                    ..
                } => (Some((signature, cover_ref)), None),
                BookCover::Unreadable(_) => (None, None),
            }
        };
        let rotation_path = db_path.with_file_name("rotation.db");
        let rotation = if rotation_key.is_some()
            && rotation_path
                .try_exists()
                .map_err(|_| rusqlite::Error::InvalidQuery)?
        {
            let rotations = crate::rotation_db::RotationDb::open_readonly_at(&rotation_path)?;
            crate::edit_source::read_caption_rotation(Some(&rotations), rotation_key.as_deref())?
        } else {
            crate::rotation_db::Rotation::None
        };
        let stale = current
            .map(|(signature, cover_ref)| !row.matches_source(signature, &cover_ref, rotation));
        Ok(CaptionField::Present(AiCaptionInfo {
            caption: text(row.caption),
            visible_text: text(row.visible_text),
            keywords: row.keywords,
            model: row.model_id,
            created_at: row.created_at,
            stale,
        }))
    })();
    result.map_err(|error: rusqlite::Error| {
        log::error!("agent_ipc: caption read failed: {error}");
        super::internal()
    })
}

fn caption_book_env(
    source_settings: crate::settings_db::CaptionSourceSettings,
) -> rusqlite::Result<crate::app::book_cover::BookCoverEnv> {
    use crate::app::book_cover::BookCoverEnv;
    use std::sync::Arc;
    let pin_path = crate::folder_thumb_pins::FolderThumbPinDb::db_path();
    let video_path = crate::video_pins::VideoPinDb::db_path();
    let mut env = BookCoverEnv {
        books_root: Some(source_settings.books_root),
        folder_thumb_sort: source_settings.folder_thumb_sort,
        folder_thumb_depth: source_settings.folder_thumb_depth,
        visibility: source_settings.visibility,
        pdf_passwords: crate::pdf_passwords::PdfPasswordStore::load(),
        ..Default::default()
    };
    if pin_path
        .try_exists()
        .map_err(|_| rusqlite::Error::InvalidQuery)?
    {
        env.pin_db = Some(Arc::new(
            crate::folder_thumb_pins::FolderThumbPinDb::open_readonly(&pin_path)?,
        ));
    }
    if video_path
        .try_exists()
        .map_err(|_| rusqlite::Error::InvalidQuery)?
    {
        env.video_pins = crate::video_pins::VideoPinDb::open_readonly(&video_path)?.read_source();
    }
    if crate::archive_cache::db_path()
        .try_exists()
        .map_err(|_| rusqlite::Error::InvalidQuery)?
    {
        env.archive_cache = Some(Arc::new(
            crate::archive_cache::ArchiveCacheDb::open_readonly()?,
        ));
    }
    Ok(env)
}

fn enrich(
    output: &mut ItemInfo,
    item: &GridItem,
    path: &Path,
    legacy_rating_key: Option<&str>,
) -> Result<(), AgentError> {
    let rating_key = super::rating::RatingKey::for_item(item, legacy_rating_key.map(str::to_owned));
    let ratings_path = crate::rating_db::RatingDb::db_path();
    if ratings_path.try_exists().map_err(|_| super::internal())? {
        let db = crate::rating_db::RatingDb::open_readonly(ratings_path)
            .map_err(|_| super::internal())?;
        let keys = rating_key.keys().cloned().collect::<Vec<_>>();
        output.rating = rating_key.resolve(&db.get_many(&keys));
    }
    let tags = super::optional_tags(&crate::tags_db::TagsDb::db_path())?;
    let tags = tags.map_or_else(Vec::new, |db| {
        db.display_tags_for_item(&crate::tags_db::item_key_for_path(path))
    });
    if output.item.subresource.is_some() {
        output.container_tags = tags;
    } else {
        output.tags = InfoField::Present(tags);
    }
    Ok(())
}

pub(super) fn bytes_dimensions(bytes: &[u8], name: &str) -> Option<(u32, u32)> {
    bytes_dimensions_cancellable(bytes, name, None)
}
fn bytes_dimensions_cancellable(
    bytes: &[u8],
    name: &str,
    cancel: Option<&AtomicBool>,
) -> Option<(u32, u32)> {
    if crate::raw_format::is_raw_path(Path::new(name)) {
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(bytes))
            .ok()?
            .developed_dims;
        return Some((dims[0], dims[1]));
    }
    if let Some(result) = crate::image_decode::builtin_dimensions(
        crate::image_decode::Source::Bytes { bytes, hint: name },
        crate::avif_decoder::Workload::Background,
        cancel,
    ) {
        return result.ok();
    }
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

pub(super) struct ZipRead {
    pub(super) name: String,
    pub(super) legacy_name: String,
    pub(super) size: Option<u64>,
    pub(super) modified: Option<i64>,
    // With payload reads enabled, None means the leaf or an intermediate
    // archive exceeded the bound. Identity-only reads always leave this None;
    // size=None then denotes an intermediate archive that could not be read.
    pub(super) bytes: Option<Vec<u8>>,
}

pub(super) fn read_zip(path: &Path, member: &str, cancel: &AtomicBool) -> std::io::Result<ZipRead> {
    read_zip_with_leaf_bytes(path, member, cancel, true)
}

/// Canonical and legacy identities require no decompression of the image.
/// Only intermediate nested ZIPs are read, with the normal bounded reader.
pub(super) fn read_zip_identity(
    path: &Path,
    member: &str,
    cancel: &AtomicBool,
) -> std::io::Result<ZipRead> {
    read_zip_with_leaf_bytes(path, member, cancel, false)
}

pub(super) struct ZipDirectoryIdentity {
    pub(super) name: String,
    pub(super) legacy_name: String,
}

/// Inspect directory identities without enumerating/decoding images or changing
/// any ZIP migration state. None denotes an oversized intermediate archive.
pub(super) fn read_zip_directory_identity(
    path: &Path,
    prefix: &str,
    cancel: &AtomicBool,
) -> std::io::Result<Option<ZipDirectoryIdentity>> {
    match crate::zip_loader::open_archive(path)? {
        crate::zip_loader::ZipArchiveHandle::Zip(opened) => {
            read_zip_directory_impl(opened.archive, prefix, cancel)
        }
        crate::zip_loader::ZipArchiveHandle::Rar(_) => Err(std::io::ErrorKind::InvalidInput.into()),
    }
}

fn read_zip_directory_impl<R: Read + Seek>(
    mut archive: zip::ZipArchive<R>,
    prefix: &str,
    cancel: &AtomicBool,
) -> std::io::Result<Option<ZipDirectoryIdentity>> {
    // Literal directory paths take precedence over nested ZIP boundaries, just
    // as image lookups do. ZIPs need not contain explicit directory entries.
    for index in 0..archive.len() {
        if cancel.load(Ordering::Acquire) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let entry = archive.by_index_raw(index).map_err(std::io::Error::other)?;
        if let Some(identity) = zip_directory_entry_identity(&entry, prefix) {
            return Ok(Some(identity));
        }
    }
    let parts = crate::zip_loader::split_nested_zip_path(prefix);
    let Some((first, remainder)) = parts.split_first().filter(|(_, rest)| !rest.is_empty()) else {
        return Err(std::io::ErrorKind::NotFound.into());
    };
    let index = crate::zip_loader::resolve_entry_index(&mut archive, first, None, Some(cancel))?;
    // A terminal nested book needs its identity only. Do not read its payload.
    let terminal = remainder.len() == 1 && remainder[0].is_empty();
    let outer = read_zip_index(&mut archive, index, cancel, !terminal)?;
    if terminal {
        return Ok(Some(ZipDirectoryIdentity {
            name: format!("{}/", outer.name),
            legacy_name: format!("{}/", outer.legacy_name),
        }));
    }
    let Some(bytes) = outer.bytes else {
        return Ok(None);
    };
    drop(archive);
    let inner = zip::ZipArchive::new(Cursor::new(bytes)).map_err(std::io::Error::other)?;
    Ok(
        read_zip_directory_impl(inner, &remainder.join("/"), cancel)?.map(|identity| {
            ZipDirectoryIdentity {
                name: format!("{}/{}", outer.name, identity.name),
                legacy_name: format!("{}/{}", outer.legacy_name, identity.legacy_name),
            }
        }),
    )
}

fn zip_directory_entry_identity(
    entry: &zip::read::ZipFile<'_>,
    prefix: &str,
) -> Option<ZipDirectoryIdentity> {
    let raw = entry.name_raw();
    let current = crate::zip_loader::zip_entry_name(entry);
    let current_name = current.replace('\\', "/");
    let legacy_name = crate::zip_loader::legacy_zip_entry_name(entry);
    if !current_name.starts_with(prefix) && !legacy_name.starts_with(prefix) {
        return None;
    }
    let utf8 = std::str::from_utf8(raw).ok();
    // zip 2.x exposes the legacy spelling decoded as UTF-8 (including Unicode
    // path extras), or CP437, which maps exactly one character per raw byte.
    let legacy_utf8 = String::from_utf8_lossy(raw) == entry.name();
    let current_cp932 = utf8.is_none() && current_name != legacy_name;
    // Match one raw boundary in both spellings. CP932's trail byte 0x5c is a
    // legacy backslash, so normalized legacy and current component counts can
    // differ (e.g. 表/inner/). Never truncate both by the same component count.
    for (offset, byte) in raw.iter().enumerate() {
        if !matches!(byte, b'/' | b'\\') {
            continue;
        }
        let end = offset + 1;
        let legacy_prefix = if legacy_utf8 {
            String::from_utf8_lossy(&raw[..end]).into_owned()
        } else {
            entry.name().chars().take(end).collect()
        };
        let current_prefix = if let Some(utf8) = utf8 {
            utf8[..end].to_owned()
        } else if current_cp932 {
            let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(&raw[..end]);
            if had_errors {
                continue;
            }
            decoded.into_owned()
        } else {
            legacy_prefix.clone()
        };
        let current_prefix = current_prefix.replace('\\', "/");
        let legacy_prefix = legacy_prefix.replace('\\', "/");
        // A 0x5c inside a CP932 character is not a decoded separator.
        if current_prefix.ends_with('/')
            && current_name.starts_with(&current_prefix)
            && (current_prefix == prefix || legacy_prefix == prefix)
        {
            return Some(ZipDirectoryIdentity {
                name: current_prefix,
                legacy_name: legacy_prefix,
            });
        }
    }
    None
}

fn read_zip_with_leaf_bytes(
    path: &Path,
    member: &str,
    cancel: &AtomicBool,
    read_leaf_bytes: bool,
) -> std::io::Result<ZipRead> {
    match crate::zip_loader::open_archive(path)? {
        crate::zip_loader::ZipArchiveHandle::Zip(opened) => {
            read_zip_member_impl(opened.archive, member, cancel, read_leaf_bytes)
        }
        crate::zip_loader::ZipArchiveHandle::Rar(_) => Err(std::io::ErrorKind::InvalidInput.into()),
    }
}

#[cfg(test)]
fn read_zip_member<R: Read + Seek>(
    archive: zip::ZipArchive<R>,
    member: &str,
    cancel: &AtomicBool,
) -> std::io::Result<ZipRead> {
    read_zip_member_impl(archive, member, cancel, true)
}

fn read_zip_member_impl<R: Read + Seek>(
    mut archive: zip::ZipArchive<R>,
    member: &str,
    cancel: &AtomicBool,
    read_leaf_bytes: bool,
) -> std::io::Result<ZipRead> {
    // Literal full names take precedence over nested boundaries, as in the
    // existing read_entry_bytes path (including flattened conversion caches).
    match crate::zip_loader::resolve_entry_index(&mut archive, member, None, Some(cancel)) {
        Ok(index) => return read_zip_index(&mut archive, index, cancel, read_leaf_bytes),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        Err(_) => {}
    }
    let parts = crate::zip_loader::split_nested_zip_path(member);
    let Some((first, remainder)) = parts.split_first().filter(|(_, rest)| !rest.is_empty()) else {
        return Err(std::io::ErrorKind::NotFound.into());
    };
    let index = crate::zip_loader::resolve_entry_index(&mut archive, first, None, Some(cancel))?;
    let outer = read_zip_index(&mut archive, index, cancel, true)?;
    let Some(bytes) = outer.bytes else {
        return Ok(ZipRead {
            name: member.to_owned(),
            legacy_name: member.to_owned(),
            size: None,
            modified: None,
            bytes: None,
        });
    };
    // Release the parent's memory before visiting another nested archive.
    // The 64 MiB bound must not multiply by the number of nesting levels.
    drop(archive);
    let inner = zip::ZipArchive::new(Cursor::new(bytes)).map_err(std::io::Error::other)?;
    let mut result = read_zip_member_impl(inner, &remainder.join("/"), cancel, read_leaf_bytes)?;
    result.name = format!("{}/{}", outer.name, result.name);
    result.legacy_name = format!("{}/{}", outer.legacy_name, result.legacy_name);
    Ok(result)
}

fn read_zip_index<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    index: usize,
    cancel: &AtomicBool,
    read_bytes: bool,
) -> std::io::Result<ZipRead> {
    // Raw metadata is inspected before constructing a decompressor or reserving
    // the member's declared size. Actual reads get an independent hard cap.
    let entry = archive.by_index_raw(index).map_err(std::io::Error::other)?;
    let name = crate::zip_loader::normalized_zip_entry_name(&entry);
    if !crate::zip_loader::zip_name_is_file(&name) {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let mut result = ZipRead {
        name,
        legacy_name: crate::zip_loader::legacy_zip_entry_name(&entry),
        size: Some(entry.size()),
        modified: entry.last_modified().and_then(zip_milliseconds),
        bytes: None,
    };
    if !read_bytes || entry.size() > MAX_ZIP_BYTES {
        return Ok(result);
    }
    drop(entry);
    let mut entry = archive.by_index(index).map_err(std::io::Error::other)?;
    result.bytes = read_capped(&mut entry, MAX_ZIP_BYTES, cancel)?;
    Ok(result)
}

pub(super) fn read_capped(
    reader: &mut impl Read,
    maximum: u64,
    cancel: &AtomicBool,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 32 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let remaining = maximum.saturating_sub(bytes.len() as u64);
        let read_limit = (remaining.saturating_add(1)).min(buffer.len() as u64) as usize;
        let count = reader.read(&mut buffer[..read_limit])?;
        if count == 0 {
            return Ok(Some(bytes));
        }
        if count as u64 > remaining {
            return Ok(None);
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}

fn zip_milliseconds(date: zip::DateTime) -> Option<i64> {
    if !date.is_valid() {
        return None;
    }
    // DOS timestamps carry no timezone. Preserve their calendar value, using
    // UTC for the wire conversion rather than substituting the outer mtime.
    let mut year = i64::from(date.year());
    let month = i64::from(date.month());
    year -= i64::from(month <= 2);
    let era = year / 400;
    let year_in_era = year - era * 400;
    let month = month + if month > 2 { -3 } else { 9 };
    let day_in_year = (153 * month + 2) / 5 + i64::from(date.day()) - 1;
    let day_in_era = year_in_era * 365 + year_in_era / 4 - year_in_era / 100 + day_in_year;
    let days = era * 146_097 + day_in_era - 719_468;
    Some(
        (days * 86400
            + i64::from(date.hour()) * 3600
            + i64::from(date.minute()) * 60
            + i64::from(date.second()))
            * 1000,
    )
}

fn project_exif(source: Option<crate::exif_reader::ExifInfo>, gps: bool) -> InfoField<ExifInfo> {
    let Some(source) = source else {
        return InfoField::Unavailable;
    };
    let fields = source.sections.iter().flat_map(|(_, fields)| fields);
    let lookup = |wanted: &str| {
        fields
            .clone()
            .find(|(key, _)| key == wanted)
            .map(|(_, value)| value.clone())
    };
    let mut info = ExifInfo {
        make: lookup("Make"),
        model: lookup("Model"),
        lens: lookup("LensModel"),
        captured_at: lookup("DateTimeOriginal"),
        exposure_time: lookup("ExposureTime"),
        f_number: lookup("FNumber"),
        iso: lookup("PhotographicSensitivity"),
        focal_length: lookup("FocalLength"),
        orientation: lookup("Orientation"),
        gps: None,
    };
    if gps {
        info.gps = (|| {
            let coordinates = source.gps_coordinates()?;
            let altitude = lookup("GPSAltitude").and_then(|value| {
                let altitude = value.split_whitespace().next()?.parse::<f64>().ok()?;
                if !altitude.is_finite() {
                    return None;
                }
                Some(
                    if value.contains("below sea level")
                        || lookup("GPSAltitudeRef").is_some_and(|v| v == "Below sea level")
                    {
                        -altitude.abs()
                    } else {
                        altitude
                    },
                )
            });
            Some(GpsInfo {
                latitude: coordinates.latitude,
                longitude: coordinates.longitude,
                altitude,
            })
        })();
    }
    InfoField::Present(info)
}

fn text(value: impl Into<String>) -> TextValue {
    TextValue {
        text: value.into(),
        truncated: false,
    }
}

fn project_generation(
    source: Option<crate::png_metadata::AiMetadata>,
) -> InfoField<GenerationInfo> {
    use crate::png_metadata::{AiMetadata, ComfyPromptRole};
    let Some(source) = source else {
        return InfoField::Unavailable;
    };
    if matches!(source, AiMetadata::Unknown(_)) {
        return InfoField::Unavailable;
    }
    let mut output = GenerationInfo {
        tool: crate::png_metadata::ai_tool_name(&source).map(str::to_owned),
        model: crate::png_metadata::model_name(&source),
        ..Default::default()
    };
    let params = match &source {
        AiMetadata::A1111(meta) => {
            output.prompt = (!meta.prompt.is_empty()).then(|| text(meta.prompt.clone()));
            output.negative_prompt =
                (!meta.negative_prompt.is_empty()).then(|| text(meta.negative_prompt.clone()));
            &meta.params
        }
        AiMetadata::ComfyUI(meta) => {
            for (role, destination) in [
                (ComfyPromptRole::Positive, &mut output.prompt),
                (ComfyPromptRole::Negative, &mut output.negative_prompt),
            ] {
                let values = meta
                    .resolved_prompts
                    .iter()
                    .filter(|prompt| prompt.role == role)
                    .map(|prompt| prompt.text.as_str())
                    .collect::<Vec<_>>();
                if !values.is_empty() {
                    *destination = Some(text(values.join("\n")));
                }
            }
            &meta.sampler_params
        }
        AiMetadata::Unknown(_) => unreachable!(),
    };
    let param = |names: &[&str]| {
        params
            .iter()
            .find(|(key, _)| names.iter().any(|name| key.eq_ignore_ascii_case(name)))
            .map(|(_, value)| value.clone())
    };
    output.seed = param(&["seed"]).map(text);
    output.steps = param(&["steps", "num_inference_steps"]).map(text);
    output.sampler = param(&["sampler", "sampler_name"]).map(text);
    output.cfg = param(&[
        "cfg",
        "cfg scale",
        "cfg_scale",
        "guidance_scale",
        "guidance scale",
        "scale",
    ])
    .map(text);
    output.dimensions = param(&["size", "dimensions"])
        .or_else(|| Some(format!("{}x{}", param(&["width"])?, param(&["height"])?)))
        .map(text);
    InfoField::Present(output)
}

#[cfg(test)]
fn trim_descriptions(output: &mut ItemInfo) -> Result<(), AgentError> {
    trim_descriptions_for_adapter(output, AGENT_PROTOCOL_VERSION)
}

/// The adapter discards unknown columns before constructing its MCP response.
/// Cost exactly that projection, so additive columns cannot consume a shipped
/// adapter's existing row/page budget or shorten its generation descriptions.
pub(super) fn content_chars_for_adapter<T: serde::Serialize>(
    value: &T,
    version: u32,
) -> Result<usize, serde_json::Error> {
    if version >= 10 {
        return mcp_content_chars(value);
    }
    mcp_content_chars(&value_for_adapter(value, version)?)
}

pub(super) fn value_for_adapter<T: serde::Serialize>(
    value: &T,
    version: u32,
) -> Result<serde_json::Value, serde_json::Error> {
    let mut value = serde_json::to_value(value)?;
    if version >= 10 {
        return Ok(value);
    }
    fn remove_new_columns(row: &mut serde_json::Value) {
        if let Some(row) = row
            .as_object_mut()
            .filter(|row| row.contains_key("item") && row.contains_key("generation"))
        {
            for key in ["media", "post", "sidecar"] {
                row.remove(key);
            }
        }
    }
    if let Some(items) = value
        .get_mut("items")
        .and_then(serde_json::Value::as_array_mut)
    {
        for item in items {
            remove_new_columns(item);
        }
    } else {
        remove_new_columns(&mut value);
    }
    Ok(value)
}

fn trim_descriptions_for_adapter(output: &mut ItemInfo, version: u32) -> Result<(), AgentError> {
    // Restrict only explanatory TextValue fields. Other fields retain exact
    // identity; the page owner emits a digest marker if they alone are too big.
    while content_chars_for_adapter(output, version).map_err(|_| super::internal())?
        > MAX_ITEM_CHARS
    {
        let InfoField::Present(generation) = &mut output.generation else {
            break;
        };
        let longest = [
            &mut generation.prompt,
            &mut generation.negative_prompt,
            &mut generation.seed,
            &mut generation.steps,
            &mut generation.sampler,
            &mut generation.cfg,
            &mut generation.dimensions,
        ]
        .into_iter()
        .filter_map(Option::as_mut)
        .filter(|value| !value.text.is_empty())
        .max_by_key(|value| value.text.len());
        let Some(value) = longest else {
            break;
        };
        shrink_text(value);
    }
    // The order is generation, sidecar, post, media description, AI captions.
    for stage in 0..3 {
        while content_chars_for_adapter(output, version).map_err(|_| super::internal())?
            > MAX_ITEM_CHARS
        {
            let value = match stage {
                0 => match &mut output.sidecar {
                    SidecarField::Present(info) => info
                        .text
                        .iter_mut()
                        .chain(info.entries.iter_mut().map(|entry| &mut entry.value))
                        .filter(|value| !value.text.is_empty())
                        .max_by_key(|value| value.text.len()),
                    _ => None,
                },
                1 => match &mut output.post {
                    PostField::Present(info) => {
                        info.text.as_mut().filter(|value| !value.text.is_empty())
                    }
                    _ => None,
                },
                _ => match &mut output.media {
                    InfoField::Present(info) => info
                        .description
                        .as_mut()
                        .filter(|value| !value.text.is_empty()),
                    _ => None,
                },
            };
            let Some(value) = value else { break };
            shrink_text(value);
        }
    }
    // Generation details give up their budget first. Keep keywords/model and
    // identity exact; only explanatory caption text carries truncation marks.
    while content_chars_for_adapter(output, version).map_err(|_| super::internal())?
        > MAX_ITEM_CHARS
    {
        let longest = std::iter::once(&mut output.ai_caption)
            .chain(output.container_ai_caption.iter_mut())
            .filter_map(|field| match field {
                CaptionField::Present(info) => Some(info),
                _ => None,
            })
            .flat_map(|info| [&mut info.caption, &mut info.visible_text])
            .filter(|value| !value.text.is_empty())
            .max_by_key(|value| value.text.len());
        let Some(value) = longest else {
            break;
        };
        shrink_text(value);
    }
    Ok(())
}

fn shrink_text(value: &mut TextValue) {
    let target = value.text.chars().count() / 2;
    let boundary = value
        .text
        .char_indices()
        .nth(target)
        .map_or(value.text.len(), |(index, _)| index);
    value.text.truncate(boundary);
    value.truncated = true;
}

#[cfg(test)]
#[path = "item_info_tests.rs"]
mod tests;

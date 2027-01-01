//! Application diagnostic words. Only fixed operational variants belong here.
use mimageviewer_safe_log::register_words;

pub(crate) fn texture_id(id: egui::TextureId) -> mimageviewer_safe_log::SafeText {
    match id {
        egui::TextureId::Managed(id) => crate::safe_format!("Managed({id})"),
        egui::TextureId::User(id) => crate::safe_format!("User({id})"),
    }
}

pub(crate) fn viewport_id(id: egui::ViewportId) -> mimageviewer_safe_log::SafeText {
    if id == egui::ViewportId::ROOT {
        crate::safe_format!("ROOT")
    } else {
        crate::safe_format!("{}", mimageviewer_safe_log::StableId::new(id.0.value()))
    }
}

register_words!(crate::app::ViewerPresentation {
    crate::app::ViewerPresentation::MainWindow => "MainWindow",
    crate::app::ViewerPresentation::Fullscreen => "Fullscreen",
    crate::app::ViewerPresentation::DetachedWindow => "DetachedWindow",
});

register_words!(crate::app::PersistScope {
    crate::app::PersistScope::ProcessKeepsRunning => "ProcessKeepsRunning",
    crate::app::PersistScope::ProcessIsStopping => "ProcessIsStopping",
});

register_words!(crate::app::ContainerKindForPin {
    crate::app::ContainerKindForPin::Folder => "Folder",
    crate::app::ContainerKindForPin::ZipFile => "ZipFile",
    crate::app::ContainerKindForPin::PdfFile => "PdfFile",
    crate::app::ContainerKindForPin::ConvertibleArchive => "ConvertibleArchive",
});

register_words!(crate::settings::GridViewMode {
    crate::settings::GridViewMode::Thumbnail => "Thumbnail",
    crate::settings::GridViewMode::Details => "Details",
});

register_words!(crate::settings::ThumbAspect {
    crate::settings::ThumbAspect::Landscape16x9 => "Landscape16x9",
    crate::settings::ThumbAspect::Landscape3x2 => "Landscape3x2",
    crate::settings::ThumbAspect::Landscape4x3 => "Landscape4x3",
    crate::settings::ThumbAspect::Square => "Square",
    crate::settings::ThumbAspect::Portrait3x4 => "Portrait3x4",
    crate::settings::ThumbAspect::Portrait2x3 => "Portrait2x3",
    crate::settings::ThumbAspect::Portrait9x16 => "Portrait9x16",
});

register_words!(crate::settings::SortOrder {
    crate::settings::SortOrder::FileName => "FileName",
    crate::settings::SortOrder::FileNameDesc => "FileNameDesc",
    crate::settings::SortOrder::Numeric => "Numeric",
    crate::settings::SortOrder::NumericDesc => "NumericDesc",
    crate::settings::SortOrder::DateAsc => "DateAsc",
    crate::settings::SortOrder::DateDesc => "DateDesc",
    crate::settings::SortOrder::SizeAsc => "SizeAsc",
    crate::settings::SortOrder::SizeDesc => "SizeDesc",
    crate::settings::SortOrder::DurationAsc => "DurationAsc",
    crate::settings::SortOrder::DurationDesc => "DurationDesc",
    crate::settings::SortOrder::PageCountAsc => "PageCountAsc",
    crate::settings::SortOrder::PageCountDesc => "PageCountDesc",
    crate::settings::SortOrder::RatingAsc => "RatingAsc",
    crate::settings::SortOrder::RatingDesc => "RatingDesc",
    crate::settings::SortOrder::Shuffle => "Shuffle",
});

register_words!(crate::settings::DetailsSortKey {
    crate::settings::DetailsSortKey::Toolbar => "Toolbar",
    crate::settings::DetailsSortKey::Name => "Name",
    crate::settings::DetailsSortKey::Rating => "Rating",
    crate::settings::DetailsSortKey::RatedAt => "RatedAt",
    crate::settings::DetailsSortKey::AppliedAt => "AppliedAt",
    crate::settings::DetailsSortKey::Tags => "Tags",
    crate::settings::DetailsSortKey::Kind => "Kind",
    crate::settings::DetailsSortKey::PageCount => "PageCount",
    crate::settings::DetailsSortKey::Place => "Place",
    crate::settings::DetailsSortKey::Size => "Size",
    crate::settings::DetailsSortKey::Modified => "Modified",
    crate::settings::DetailsSortKey::Created => "Created",
    crate::settings::DetailsSortKey::State => "State",
    crate::settings::DetailsSortKey::ImageDimensions => "ImageDimensions",
    crate::settings::DetailsSortKey::VideoDuration => "VideoDuration",
    crate::settings::DetailsSortKey::VideoDimensions => "VideoDimensions",
    crate::settings::DetailsSortKey::VideoCodec => "VideoCodec",
});

register_words!(crate::rotation_db::Rotation {
    crate::rotation_db::Rotation::None => "None",
    crate::rotation_db::Rotation::Cw90 => "Cw90",
    crate::rotation_db::Rotation::Cw180 => "Cw180",
    crate::rotation_db::Rotation::Cw270 => "Cw270",
});

register_words!(crate::ui_main::DetailsColumnSet {
    crate::ui_main::DetailsColumnSet::Details => "Details",
    crate::ui_main::DetailsColumnSet::SharedBar => "SharedBar",
    crate::ui_main::DetailsColumnSet::DedicatedBar => "DedicatedBar",
});

register_words!(crate::ai::AiBackend {
    crate::ai::AiBackend::DirectMl => "DirectMl",
    crate::ai::AiBackend::TensorRt => "TensorRt",
    crate::ai::AiBackend::Cpu => "Cpu",
});

register_words!(crate::ai::ModelKind {
    crate::ai::ModelKind::UpscaleRealEsrganX4Plus => "UpscaleRealEsrganX4Plus",
    crate::ai::ModelKind::UpscaleRealEsrganAnime6B => "UpscaleRealEsrganAnime6B",
    crate::ai::ModelKind::UpscaleRealEsrGeneralV3 => "UpscaleRealEsrGeneralV3",
    crate::ai::ModelKind::UpscaleRealCugan4x => "UpscaleRealCugan4x",
    crate::ai::ModelKind::UpscaleNmkdSiax4x => "UpscaleNmkdSiax4x",
    crate::ai::ModelKind::UpscaleNomosUni2x => "UpscaleNomosUni2x",
    crate::ai::ModelKind::DenoiseRealplksr => "DenoiseRealplksr",
    crate::ai::ModelKind::InpaintMiGan => "InpaintMiGan",
    crate::ai::ModelKind::SubjectMatte => "SubjectMatte",
    crate::ai::ModelKind::DepthDa3MonoLarge => "DepthDa3MonoLarge",
    crate::ai::ModelKind::UpscaleMangaJaNai2x1200p => "UpscaleMangaJaNai2x1200p",
    crate::ai::ModelKind::UpscaleMangaJaNai2x1300p => "UpscaleMangaJaNai2x1300p",
    crate::ai::ModelKind::UpscaleMangaJaNai2x1400p => "UpscaleMangaJaNai2x1400p",
    crate::ai::ModelKind::UpscaleMangaJaNai2x1500p => "UpscaleMangaJaNai2x1500p",
    crate::ai::ModelKind::UpscaleMangaJaNai2x1600p => "UpscaleMangaJaNai2x1600p",
    crate::ai::ModelKind::UpscaleMangaJaNai2x1920p => "UpscaleMangaJaNai2x1920p",
    crate::ai::ModelKind::UpscaleMangaJaNai2x2048p => "UpscaleMangaJaNai2x2048p",
    crate::ai::ModelKind::UpscaleMangaJaNai4x1200p => "UpscaleMangaJaNai4x1200p",
    crate::ai::ModelKind::UpscaleMangaJaNai4x1300p => "UpscaleMangaJaNai4x1300p",
    crate::ai::ModelKind::UpscaleMangaJaNai4x1400p => "UpscaleMangaJaNai4x1400p",
    crate::ai::ModelKind::UpscaleMangaJaNai4x1500p => "UpscaleMangaJaNai4x1500p",
    crate::ai::ModelKind::UpscaleMangaJaNai4x1600p => "UpscaleMangaJaNai4x1600p",
    crate::ai::ModelKind::UpscaleMangaJaNai4x1920p => "UpscaleMangaJaNai4x1920p",
    crate::ai::ModelKind::UpscaleMangaJaNai4x2048p => "UpscaleMangaJaNai4x2048p",
});

register_words!(crate::idle_prepare::decision::Kind {
    crate::idle_prepare::decision::Kind::Thumbnail => "Thumbnail",
    crate::idle_prepare::decision::Kind::AutoTag => "AutoTag",
    crate::idle_prepare::decision::Kind::Caption => "Caption",
});

register_words!(crate::idle_prepare::decision::PreparationProblem {
    crate::idle_prepare::decision::PreparationProblem::ModelMissing => "ModelMissing",
    crate::idle_prepare::decision::PreparationProblem::GpuIneligible => "GpuIneligible",
});

register_words!(crate::idle_prepare::decision::AppReason {
    crate::idle_prepare::decision::AppReason::Playback => "Playback",
    crate::idle_prepare::decision::AppReason::Slideshow => "Slideshow",
    crate::idle_prepare::decision::AppReason::FileOperation => "FileOperation",
    crate::idle_prepare::decision::AppReason::VisibleLoading => "VisibleLoading",
    crate::idle_prepare::decision::AppReason::Transcription => "Transcription",
    crate::idle_prepare::decision::AppReason::LocalAi => "LocalAi",
});

register_words!(crate::canonical_image_loader::RawStage {
    crate::canonical_image_loader::RawStage::Preview => "Preview",
    crate::canonical_image_loader::RawStage::Full => "Full",
});

register_words!(crate::canonical_image_loader::CanonicalCancelStage {
    crate::canonical_image_loader::CanonicalCancelStage::SourceRead => "SourceRead",
    crate::canonical_image_loader::CanonicalCancelStage::SourceReadComplete => "SourceReadComplete",
    crate::canonical_image_loader::CanonicalCancelStage::AnimationFrameBoundary => "AnimationFrameBoundary",
});

register_words!(crate::video::VideoContinuousMode {
    crate::video::VideoContinuousMode::Off => "Off",
    crate::video::VideoContinuousMode::Continuous => "Continuous",
    crate::video::VideoContinuousMode::ContinuousLoop => "ContinuousLoop",
});

register_words!(crate::video::NativeVideoPlacement {
    crate::video::NativeVideoPlacement::MainWindowChild => "MainWindowChild",
    crate::video::NativeVideoPlacement::FullscreenBorderless => "FullscreenBorderless",
    crate::video::NativeVideoPlacement::DetachedViewerChild => "DetachedViewerChild",
    crate::video::NativeVideoPlacement::DetachedWindow => "DetachedWindow",
});

#[cfg(windows)]
register_words!(crate::video::VideoScaleChangeOrigin {
    crate::video::VideoScaleChangeOrigin::Panel => "Panel",
    crate::video::VideoScaleChangeOrigin::Key => "Key",
});

register_words!(crate::keymap::PageTurnPressKind {
    crate::keymap::PageTurnPressKind::InitialPress => "InitialPress",
    crate::keymap::PageTurnPressKind::AutoRepeat => "AutoRepeat",
});

register_words!(crate::stats::DecodeSource {
    crate::stats::DecodeSource::Native => "Native",
    crate::stats::DecodeSource::Wic => "Wic",
    crate::stats::DecodeSource::Libavif => "Libavif",
    crate::stats::DecodeSource::Susie => "Susie",
    crate::stats::DecodeSource::Raw => "Raw",
});

register_words!(crate::vram_budget::VramBudgetMode {
    crate::vram_budget::VramBudgetMode::Grid => "Grid",
    crate::vram_budget::VramBudgetMode::Fullscreen => "Fullscreen",
});

register_words!(crate::epub_cache::CacheError {
    crate::epub_cache::CacheError::Io(_) => "IoError",
    crate::epub_cache::CacheError::Sql(_) => "Sql",
    crate::epub_cache::CacheError::UnsafePath(_) => "UnsafePath",
    crate::epub_cache::CacheError::InvalidState(_) => "InvalidState",
});

register_words!(crate::save_with_metadata::SaveError {
    crate::save_with_metadata::SaveError::UnsupportedFormat(_) => "UnsupportedFormat",
    crate::save_with_metadata::SaveError::AnimatedWebpNotSupported => "AnimatedWebpNotSupported",
    crate::save_with_metadata::SaveError::MetadataReadFailed(_) => "MetadataReadFailed",
    crate::save_with_metadata::SaveError::EncodingFailed(_) => "EncodingFailed",
    crate::save_with_metadata::SaveError::IoError(_) => "IoError",
    crate::save_with_metadata::SaveError::InvalidPixels(_) => "InvalidPixels",
});

register_words!(crate::startup_window_geometry::StartupWindowGeometry {
    crate::startup_window_geometry::StartupWindowGeometry::Complete => "Complete",
    crate::startup_window_geometry::StartupWindowGeometry::NormalSizePending { .. } => "NormalSizePending",
    crate::startup_window_geometry::StartupWindowGeometry::AwaitingVisibleMaximize => "AwaitingVisibleMaximize",
    crate::startup_window_geometry::StartupWindowGeometry::AwaitingForegroundMaximize => "AwaitingForegroundMaximize",
    crate::startup_window_geometry::StartupWindowGeometry::MaximizeQueued { .. } => "MaximizeQueued",
});

#[cfg(windows)]
register_words!(crate::app::detached_activation::DetachedActivationSource {
    crate::app::detached_activation::DetachedActivationSource::ClientClick => "ClientClick",
    crate::app::detached_activation::DetachedActivationSource::TouchTap => "TouchTap",
    crate::app::detached_activation::DetachedActivationSource::NonClientClick => "NonClientClick",
    crate::app::detached_activation::DetachedActivationSource::NativeMedia => "NativeMedia",
});

#[cfg(windows)]
register_words!(crate::app::detached_activation::DetachedActivationTargetState {
    crate::app::detached_activation::DetachedActivationTargetState::Parked => "Parked",
    crate::app::detached_activation::DetachedActivationTargetState::ParkedLive => "ParkedLive",
    crate::app::detached_activation::DetachedActivationTargetState::Unavailable => "Unavailable",
});

#[cfg(windows)]
register_words!(crate::app::detached_activation::DetachedActivationDecision {
    crate::app::detached_activation::DetachedActivationDecision::Accepted => "Accepted",
    crate::app::detached_activation::DetachedActivationDecision::Committed => "Committed",
    crate::app::detached_activation::DetachedActivationDecision::ModalOwned => "ModalOwned",
    crate::app::detached_activation::DetachedActivationDecision::NotParked => "NotParked",
    crate::app::detached_activation::DetachedActivationDecision::RetiredRegistration => "RetiredRegistration",
    crate::app::detached_activation::DetachedActivationDecision::GestureCancelled => "GestureCancelled",
    crate::app::detached_activation::DetachedActivationDecision::CloseOwned => "CloseOwned",
    crate::app::detached_activation::DetachedActivationDecision::MinimizeOwned => "MinimizeOwned",
    crate::app::detached_activation::DetachedActivationDecision::CommandOwned => "CommandOwned",
    crate::app::detached_activation::DetachedActivationDecision::ActivationFailed => "ActivationFailed",
});

#[cfg(windows)]
register_words!(crate::key_input::NativeInputCancelReason {
    crate::key_input::NativeInputCancelReason::ModalOwned => "ModalOwned",
    crate::key_input::NativeInputCancelReason::CaptureLost => "CaptureLost",
    crate::key_input::NativeInputCancelReason::PointerCancelled => "PointerCancelled",
    crate::key_input::NativeInputCancelReason::CancelMode => "CancelMode",
    crate::key_input::NativeInputCancelReason::FocusLost => "FocusLost",
    crate::key_input::NativeInputCancelReason::Escape => "Escape",
    crate::key_input::NativeInputCancelReason::CaptionButtonOutside => "CaptionButtonOutside",
    crate::key_input::NativeInputCancelReason::RetiredRegistration => "RetiredRegistration",
});

#[cfg(windows)]
register_words!(crate::app::detached_activation_gesture::ClientActivationCancelReason {
    crate::app::detached_activation_gesture::ClientActivationCancelReason::ModalOwned => "ModalOwned",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::NotParked => "NotParked",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::CommandOwned => "CommandOwned",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::Native(_) => "Native",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::FocusLost => "FocusLost",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::PointerGone => "PointerGone",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::TouchCancelled => "TouchCancelled",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::MultipleTouch => "MultipleTouch",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::ButtonStateLost => "ButtonStateLost",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::Drag => "Drag",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::OutsideClient => "OutsideClient",
    crate::app::detached_activation_gesture::ClientActivationCancelReason::PointerTakeover => "PointerTakeover",
});

#[cfg(windows)]
register_words!(crate::app::ContextResidence {
    crate::app::ContextResidence::Mounted => "Mounted",
    crate::app::ContextResidence::AtRest => "AtRest",
    crate::app::ContextResidence::Building => "Building",
    crate::app::ContextResidence::Retiring => "Retiring",
    crate::app::ContextResidence::Retired => "Retired",
    crate::app::ContextResidence::Unknown => "Unknown",
});

register_words!(crate::settings::SpreadMode {
    crate::settings::SpreadMode::Single => "Single",
    crate::settings::SpreadMode::Ltr => "Ltr",
    crate::settings::SpreadMode::LtrCover => "LtrCover",
    crate::settings::SpreadMode::Rtl => "Rtl",
    crate::settings::SpreadMode::RtlCover => "RtlCover",
    crate::settings::SpreadMode::Vertical => "Vertical",
    crate::settings::SpreadMode::SplitLtr => "SplitLtr",
    crate::settings::SpreadMode::SplitRtl => "SplitRtl",
});

register_words!(crate::page_split::PageSlice {
    crate::page_split::PageSlice::Full => "Full",
    crate::page_split::PageSlice::Left => "Left",
    crate::page_split::PageSlice::Right => "Right",
});

register_words!(crate::ui_fullscreen::SpreadPageRole {
    crate::ui_fullscreen::SpreadPageRole::Navigation => "Navigation",
    crate::ui_fullscreen::SpreadPageRole::FrontCoverSupplement => "FrontCoverSupplement",
});

register_words!(crate::touch_correlation::TouchSurface {
    crate::touch_correlation::TouchSurface::MainGrid => "MainGrid",
    crate::touch_correlation::TouchSurface::StillFullscreen => "StillFullscreen",
});

register_words!(crate::touch_input::TouchOwner {
    crate::touch_input::TouchOwner::Undecided => "Undecided",
    crate::touch_input::TouchOwner::WidgetPassthrough => "WidgetPassthrough",
    crate::touch_input::TouchOwner::GridScroll => "GridScroll",
    crate::touch_input::TouchOwner::ViewerPointerPassthrough => "ViewerPointerPassthrough",
    crate::touch_input::TouchOwner::ViewerTapZone => "ViewerTapZone",
    crate::touch_input::TouchOwner::Pinch => "Pinch",
    crate::touch_input::TouchOwner::Cancelled => "Cancelled",
});

register_words!(crate::keyboard_input::KeyboardOwner {
    crate::keyboard_input::KeyboardOwner::Modal => "Modal",
    crate::keyboard_input::KeyboardOwner::MainPopup { .. } => "MainPopup",
    crate::keyboard_input::KeyboardOwner::TextInput { .. } => "TextInput",
    crate::keyboard_input::KeyboardOwner::FocusedUi { .. } => "FocusedUi",
    crate::keyboard_input::KeyboardOwner::ApplicationShortcut { .. } => "ApplicationShortcut",
    crate::keyboard_input::KeyboardOwner::Unclaimed => "Unclaimed",
});

register_words!(crate::ai::sana_colorize::service::Admission {
    crate::ai::sana_colorize::service::Admission::Accepting(_) => "Accepting",
    crate::ai::sana_colorize::service::Admission::Suspended(_) => "Suspended",
    crate::ai::sana_colorize::service::Admission::Closed(_) => "Closed",
});

register_words!(crate::ai::sana_colorize::service::ClosedReason {
    crate::ai::sana_colorize::service::ClosedReason::Checking => "Checking",
    crate::ai::sana_colorize::service::ClosedReason::NotInstalled => "NotInstalled",
    crate::ai::sana_colorize::service::ClosedReason::RemovalPending => "RemovalPending",
    crate::ai::sana_colorize::service::ClosedReason::ModeRestricted => "ModeRestricted",
    crate::ai::sana_colorize::service::ClosedReason::DirectMlUnavailable(_) => "DirectMlUnavailable",
    crate::ai::sana_colorize::service::ClosedReason::WorkerStopped => "WorkerStopped",
    crate::ai::sana_colorize::service::ClosedReason::Shutdown => "Shutdown",
});

register_words!(crate::ai::sana_colorize::service::SuspensionReason {
    crate::ai::sana_colorize::service::SuspensionReason::Remote => "Remote",
});

register_words!(crate::ai::sana_colorize::service::TicketState {
    crate::ai::sana_colorize::service::TicketState::Waiting => "Waiting",
    crate::ai::sana_colorize::service::TicketState::Ready(_) => "Ready",
    crate::ai::sana_colorize::service::TicketState::Failed(_) => "Failed",
    crate::ai::sana_colorize::service::TicketState::Cancelled(_) => "Cancelled",
    crate::ai::sana_colorize::service::TicketState::Rejected(_) => "Rejected",
});

register_words!(crate::similar_array_owner::ArrayDemand {
    crate::similar_array_owner::ArrayDemand::LoadIfPresent => "LoadIfPresent",
    crate::similar_array_owner::ArrayDemand::LoadOrCreate => "LoadOrCreate",
    crate::similar_array_owner::ArrayDemand::RefreshIfPresent => "RefreshIfPresent",
    crate::similar_array_owner::ArrayDemand::RefreshOrCreate => "RefreshOrCreate",
});

register_words!(crate::similar_array_owner::ArrayOperation {
    crate::similar_array_owner::ArrayOperation::Demand(_) => "Demand",
    crate::similar_array_owner::ArrayOperation::Compact => "Compact",
    crate::similar_array_owner::ArrayOperation::Worker => "Worker",
});

register_words!(crate::folder_order::FolderOrderOperation {
    crate::folder_order::FolderOrderOperation::Save => "Save",
    crate::folder_order::FolderOrderOperation::SetActive => "SetActive",
    crate::folder_order::FolderOrderOperation::Reset => "Reset",
    crate::folder_order::FolderOrderOperation::Rename => "Rename",
});

register_words!(crate::pdf_loader::JobPriority {
    crate::pdf_loader::JobPriority::Critical => "Critical",
    crate::pdf_loader::JobPriority::HighNormal => "HighNormal",
    crate::pdf_loader::JobPriority::Normal => "Normal",
});

register_words!(crate::app::LocalViewerCloseState {
    crate::app::LocalViewerCloseState::Closed => "Closed",
    crate::app::LocalViewerCloseState::InProgress => "InProgress",
    crate::app::LocalViewerCloseState::Failed(_) => "Failed",
});

register_words!(crate::app::ArchiveBookOpenOutcome {
    crate::app::ArchiveBookOpenOutcome::Opened => "Opened",
    crate::app::ArchiveBookOpenOutcome::Waiting => "Waiting",
    crate::app::ArchiveBookOpenOutcome::ScopeMissing => "ScopeMissing",
    crate::app::ArchiveBookOpenOutcome::ScopeChanged => "ScopeChanged",
    crate::app::ArchiveBookOpenOutcome::NoDisplayablePages => "NoDisplayablePages",
    crate::app::ArchiveBookOpenOutcome::Cancelled => "Cancelled",
    crate::app::ArchiveBookOpenOutcome::Stale => "Stale",
    crate::app::ArchiveBookOpenOutcome::Failed => "Failed",
});

#[cfg(windows)]
register_words!(crate::window_activation::ActivationState {
    crate::window_activation::ActivationState::TrayHidden => "TrayHidden",
    crate::window_activation::ActivationState::Minimized => "Minimized",
    crate::window_activation::ActivationState::Visible => "Visible",
});

#[cfg(windows)]
register_words!(crate::video::native_presenter::render_core::NativeToastDropReason {
    crate::video::native_presenter::render_core::NativeToastDropReason::NoEguiOverlay => "NoEguiOverlay",
    crate::video::native_presenter::render_core::NativeToastDropReason::EmptyText => "EmptyText",
});

#[cfg(windows)]
register_words!(crate::video::native_presenter::render_core::NativeToastEndReason {
    crate::video::native_presenter::render_core::NativeToastEndReason::Expired { .. } => "Expired",
    crate::video::native_presenter::render_core::NativeToastEndReason::Replaced { .. } => "Replaced",
    crate::video::native_presenter::render_core::NativeToastEndReason::OverlayDestroyed => "OverlayDestroyed",
});

#[cfg(windows)]
register_words!(crate::video::native_presenter::render_core::NativeToastNotDrawnReason {
    crate::video::native_presenter::render_core::NativeToastNotDrawnReason::NoDrawingPass => "NoDrawingPass",
    crate::video::native_presenter::render_core::NativeToastNotDrawnReason::HiddenOrTransparentInDrawingPass => "HiddenOrTransparentInDrawingPass",
});

#[cfg(windows)]
register_words!(crate::video::native_presenter::render_core::NativeToastDrawReceipt {
    crate::video::native_presenter::render_core::NativeToastDrawReceipt::NeverDrawn(_) => "NeverDrawn",
    crate::video::native_presenter::render_core::NativeToastDrawReceipt::Drawn => "Drawn",
});

#[cfg(windows)]
register_words!(crate::video::native_presenter::render_core::NativeToastDeadlineObservation {
    crate::video::native_presenter::render_core::NativeToastDeadlineObservation::RenderPreparation => "RenderPreparation",
    crate::video::native_presenter::render_core::NativeToastDeadlineObservation::PresenterHidden => "PresenterHidden",
    crate::video::native_presenter::render_core::NativeToastDeadlineObservation::ExistingLoop => "ExistingLoop",
    crate::video::native_presenter::render_core::NativeToastDeadlineObservation::ToastReplacement => "ToastReplacement",
    crate::video::native_presenter::render_core::NativeToastDeadlineObservation::OverlayDestruction => "OverlayDestruction",
});

register_words!(crate::app::AlignAllOutcome {
    crate::app::AlignAllOutcome::Done { .. } => "Done",
    crate::app::AlignAllOutcome::Unreadable => "Unreadable",
    crate::app::AlignAllOutcome::PersistFailed => "PersistFailed",
    crate::app::AlignAllOutcome::NothingToDo => "NothingToDo",
    crate::app::AlignAllOutcome::Refused => "Refused",
});

register_words!(crate::bake_stage::BakeStage {
    crate::bake_stage::BakeStage::Edits => "Edits",
    crate::bake_stage::BakeStage::Ai => "AIProcessing",
    crate::bake_stage::BakeStage::DisplayAdjust => "DisplayAdjust",
});

register_words!(crate::ui_dialogs::context_menu::ClipboardImageWriteResult {
    crate::ui_dialogs::context_menu::ClipboardImageWriteResult::Written => "Written",
    crate::ui_dialogs::context_menu::ClipboardImageWriteResult::Superseded => "Superseded",
    crate::ui_dialogs::context_menu::ClipboardImageWriteResult::ClipboardChanged => "ClipboardChanged",
    crate::ui_dialogs::context_menu::ClipboardImageWriteResult::Failed(_) => "Failed",
});

register_words!(crate::material_display_basis::MaterialBasisUnavailable {
    crate::material_display_basis::MaterialBasisUnavailable::SourceDimensionsUnknown => "SourceDimensionsUnknown",
    crate::material_display_basis::MaterialBasisUnavailable::PdfMetadataUnavailable => "PdfMetadataUnavailable",
    crate::material_display_basis::MaterialBasisUnavailable::RawDimensionsUnavailable => "RawDimensionsUnavailable",
    crate::material_display_basis::MaterialBasisUnavailable::ProducerUnavailable => "ProducerUnavailable",
    crate::material_display_basis::MaterialBasisUnavailable::InvalidDimensions => "InvalidDimensions",
});

register_words!(crate::perf::close_nav::Outcome {
    crate::perf::close_nav::Outcome::Complete => "Complete",
    crate::perf::close_nav::Outcome::NoDestination => "NoDestination",
    crate::perf::close_nav::Outcome::UnsupportedNavigation => "UnsupportedNavigation",
    crate::perf::close_nav::Outcome::ModalBlocked => "ModalBlocked",
    crate::perf::close_nav::Outcome::SnapshotRefused => "SnapshotRefused",
    crate::perf::close_nav::Outcome::Classifying => "Classifying",
    crate::perf::close_nav::Outcome::AdmissionRefused => "AdmissionRefused",
    crate::perf::close_nav::Outcome::OwnerStale => "OwnerStale",
    crate::perf::close_nav::Outcome::ScanFailed => "ScanFailed",
    crate::perf::close_nav::Outcome::Ignored => "Ignored",
    crate::perf::close_nav::Outcome::Loaded => "Loaded",
    crate::perf::close_nav::Outcome::VisibilityRefused => "VisibilityRefused",
    crate::perf::close_nav::Outcome::SmartDispatched => "SmartDispatched",
});

register_words!(crate::video::audio_device::BackendKind {
    crate::video::audio_device::BackendKind::SharedCpal => "SharedCpal",
    crate::video::audio_device::BackendKind::WasapiExclusive => "WasapiExclusive",
    crate::video::audio_device::BackendKind::AsioDirect => "AsioDirect",
});

register_words!(crate::video::audio_device::SampleEncoding {
    crate::video::audio_device::SampleEncoding::Float32 => "Float32",
    crate::video::audio_device::SampleEncoding::Pcm { .. } => "Pcm",
});

register_words!(crate::settings::FolderTreeSortOrder {
    crate::settings::FolderTreeSortOrder::NameAsc => "NameAsc",
    crate::settings::FolderTreeSortOrder::NameDesc => "NameDesc",
    crate::settings::FolderTreeSortOrder::NumericAsc => "NumericAsc",
    crate::settings::FolderTreeSortOrder::NumericDesc => "NumericDesc",
    crate::settings::FolderTreeSortOrder::DateAsc => "DateAsc",
    crate::settings::FolderTreeSortOrder::DateDesc => "DateDesc",
});

register_words!(crate::ui_flipbook::FlipbookCloseReason {
    crate::ui_flipbook::FlipbookCloseReason::UserClose => "UserClose",
    crate::ui_flipbook::FlipbookCloseReason::OpenInViewer => "OpenInViewer",
    crate::ui_flipbook::FlipbookCloseReason::PrepareFailed => "PrepareFailed",
    crate::ui_flipbook::FlipbookCloseReason::RemoteAcquired => "RemoteAcquired",
    crate::ui_flipbook::FlipbookCloseReason::AppExit => "AppExit",
});

register_words!(crate::folder_pane::FolderPaneGestureReset {
    crate::folder_pane::FolderPaneGestureReset::FocusGrid => "FocusGrid",
    crate::folder_pane::FolderPaneGestureReset::SuspendDisplay => "SuspendDisplay",
    crate::folder_pane::FolderPaneGestureReset::ReloadForActive => "ReloadForActive",
    crate::folder_pane::FolderPaneGestureReset::SelectDrive => "SelectDrive",
    crate::folder_pane::FolderPaneGestureReset::SelectedDriveRemoved => "SelectedDriveRemoved",
    crate::folder_pane::FolderPaneGestureReset::DisplayNotVisible => "DisplayNotVisible",
    crate::folder_pane::FolderPaneGestureReset::DisplayNotFresh => "DisplayNotFresh",
    crate::folder_pane::FolderPaneGestureReset::TreeFocusLost => "TreeFocusLost",
    crate::folder_pane::FolderPaneGestureReset::TreeKeyPressed => "TreeKeyPressed",
    crate::folder_pane::FolderPaneGestureReset::ContinuationMainChromeBlocked { .. } => "ContinuationMainChromeBlocked",
    crate::folder_pane::FolderPaneGestureReset::PointerWitnessMissing => "PointerWitnessMissing",
    crate::folder_pane::FolderPaneGestureReset::PointerWitnessMismatch => "PointerWitnessMismatch",
    crate::folder_pane::FolderPaneGestureReset::ReleaseWitnessMissing => "ReleaseWitnessMissing",
    crate::folder_pane::FolderPaneGestureReset::ReleaseButtonMismatch => "ReleaseButtonMismatch",
    crate::folder_pane::FolderPaneGestureReset::ExtraPointerOrReleaseWitness => "ExtraPointerOrReleaseWitness",
    crate::folder_pane::FolderPaneGestureReset::PaneDisabled => "PaneDisabled",
    crate::folder_pane::FolderPaneGestureReset::SingleMainChromeBlocked { .. } => "SingleMainChromeBlocked",
    crate::folder_pane::FolderPaneGestureReset::ArrowMainChromeBlocked { .. } => "ArrowMainChromeBlocked",
    crate::folder_pane::FolderPaneGestureReset::ToggleMainChromeBlocked { .. } => "ToggleMainChromeBlocked",
    crate::folder_pane::FolderPaneGestureReset::NonPrimaryArrowActivation => "NonPrimaryArrowActivation",
    crate::folder_pane::FolderPaneGestureReset::NonPrimaryLabelActivation => "NonPrimaryLabelActivation",
    crate::folder_pane::FolderPaneGestureReset::InputCancelled => "InputCancelled",
    crate::folder_pane::FolderPaneGestureReset::PressRejected => "PressRejected",
    crate::folder_pane::FolderPaneGestureReset::ReleaseRejected => "ReleaseRejected",
    crate::folder_pane::FolderPaneGestureReset::TouchSingleCompleted => "TouchSingleCompleted",
    crate::folder_pane::FolderPaneGestureReset::ArrowCompleted => "ArrowCompleted",
});

register_words!(crate::folder_pane::FolderPaneGestureNotContinued {
    crate::folder_pane::FolderPaneGestureNotContinued::MixedInputSourceWhilePressed => "MixedInputSourceWhilePressed",
    crate::folder_pane::FolderPaneGestureNotContinued::ArrowWidgetHit => "ArrowWidgetHit",
    crate::folder_pane::FolderPaneGestureNotContinued::ArrowRectHit => "ArrowRectHit",
    crate::folder_pane::FolderPaneGestureNotContinued::InputSourceNotMouse => "InputSourceNotMouse",
    crate::folder_pane::FolderPaneGestureNotContinued::ContinueNotAllowed => "ContinueNotAllowed",
    crate::folder_pane::FolderPaneGestureNotContinued::DistanceExceeded => "DistanceExceeded",
    crate::folder_pane::FolderPaneGestureNotContinued::ReleaseTimeOutsideDoubleClickDelay => "ReleaseTimeOutsideDoubleClickDelay",
    crate::folder_pane::FolderPaneGestureNotContinued::PreviousPressNotReleased => "PreviousPressNotReleased",
});

register_words!(crate::folder_pane::FolderPaneGestureInputDiscard {
    crate::folder_pane::FolderPaneGestureInputDiscard::NonRootViewport => "NonRootViewport",
    crate::folder_pane::FolderPaneGestureInputDiscard::PassAlreadyRecognized => "PassAlreadyRecognized",
    crate::folder_pane::FolderPaneGestureInputDiscard::WindowFocusLost => "WindowFocusLost",
    crate::folder_pane::FolderPaneGestureInputDiscard::TouchCancelled => "TouchCancelled",
    crate::folder_pane::FolderPaneGestureInputDiscard::NonPrimaryButton => "NonPrimaryButton",
    crate::folder_pane::FolderPaneGestureInputDiscard::AmbiguousTouchBatch => "AmbiguousTouchBatch",
    crate::folder_pane::FolderPaneGestureInputDiscard::SuppressedPointerEdge => "SuppressedPointerEdge",
});

register_words!(crate::folder_pane::FolderPaneGestureContinuationGate {
    crate::folder_pane::FolderPaneGestureContinuationGate::MainChromeBlocked => "MainChromeBlocked",
    crate::folder_pane::FolderPaneGestureContinuationGate::LayerRejected => "LayerRejected",
    crate::folder_pane::FolderPaneGestureContinuationGate::OutsideDisplayRect => "OutsideDisplayRect",
    crate::folder_pane::FolderPaneGestureContinuationGate::HitRejected => "HitRejected",
});

register_words!(crate::ai::runtime::model_sessions::SessionGroup {
    crate::ai::runtime::model_sessions::SessionGroup::Upscale => "Upscale",
    crate::ai::runtime::model_sessions::SessionGroup::MangaJaNai => "MangaJaNai",
    crate::ai::runtime::model_sessions::SessionGroup::Retained => "Retained",
});

register_words!(crate::app::folder_pane_reclick::ReclickNavigationOwner {
    crate::app::folder_pane_reclick::ReclickNavigationOwner::PhysicalOrCollection => "PhysicalOrCollection",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Classification => "Classification",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Pane => "Pane",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::PaneReady => "PaneReady",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::FolderTraversal => "FolderTraversal",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Rating => "Rating",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::SmartFolder => "SmartFolder",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Collection => "Collection",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Subfolder => "Subfolder",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Bookmark => "Bookmark",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Startup => "Startup",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Archive => "Archive",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Document => "Document",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::SavedGroup => "SavedGroup",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::CloseReturn => "CloseReturn",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::Tag => "Tag",
    crate::app::folder_pane_reclick::ReclickNavigationOwner::BookOpen => "BookOpen",
});

register_words!(crate::app::folder_pane_reclick::FolderPaneReclickRejection {
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::OtherContext => "OtherContext",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::NotPhysicalListing => "NotPhysicalListing",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::DifferentFolder => "DifferentFolder",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::ConvertedOrExtracted => "ConvertedOrExtracted",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::ReaderOpen => "ReaderOpen",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::FlatProjection => "FlatProjection",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::StackPreparation => "StackPreparation",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::EpubBatch => "EpubBatch",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::Modal => "Modal",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::PendingNavigation(_) => "PendingNavigation",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::HigherPriorityNavigation => "HigherPriorityNavigation",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::GridNavigation => "GridNavigation",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::CloseCursorNavigation => "CloseCursorNavigation",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::RequestUnavailable => "RequestUnavailable",
    crate::app::folder_pane_reclick::FolderPaneReclickRejection::WorkerAdmissionFailed => "WorkerAdmissionFailed",
});

register_words!(crate::ui_dialogs::preferences::PreferencesPage {
    crate::ui_dialogs::preferences::PreferencesPage::General => "General",
    crate::ui_dialogs::preferences::PreferencesPage::Font => "Font",
    crate::ui_dialogs::preferences::PreferencesPage::Startup => "Startup",
    crate::ui_dialogs::preferences::PreferencesPage::ExternalTools => "ExternalTools",
    crate::ui_dialogs::preferences::PreferencesPage::ExplorerIntegration => "ExplorerIntegration",
    crate::ui_dialogs::preferences::PreferencesPage::Thumbnail => "Thumbnail",
    crate::ui_dialogs::preferences::PreferencesPage::Slideshow => "Slideshow",
    crate::ui_dialogs::preferences::PreferencesPage::Capture => "Capture",
    crate::ui_dialogs::preferences::PreferencesPage::ClipboardCapture => "ClipboardCapture",
    crate::ui_dialogs::preferences::PreferencesPage::BrowserIntegration => "BrowserIntegration",
    crate::ui_dialogs::preferences::PreferencesPage::BakeStage => "BakeStage",
    crate::ui_dialogs::preferences::PreferencesPage::CreativeLut => "CreativeLut",
    crate::ui_dialogs::preferences::PreferencesPage::MenuLayout => "MenuLayout",
    crate::ui_dialogs::preferences::PreferencesPage::ContextMenuLayout => "ContextMenuLayout",
    crate::ui_dialogs::preferences::PreferencesPage::Parallelism => "Parallelism",
    crate::ui_dialogs::preferences::PreferencesPage::Prefetch => "Prefetch",
    crate::ui_dialogs::preferences::PreferencesPage::GpuMemory => "GpuMemory",
    crate::ui_dialogs::preferences::PreferencesPage::AiBackend => "AiBackend",
    crate::ui_dialogs::preferences::PreferencesPage::AiCaption => "AiCaption",
    crate::ui_dialogs::preferences::PreferencesPage::AiTagging => "AiTagging",
    crate::ui_dialogs::preferences::PreferencesPage::DepthAddon => "DepthAddon",
    crate::ui_dialogs::preferences::PreferencesPage::MangaAddon => "MangaAddon",
    crate::ui_dialogs::preferences::PreferencesPage::SanaColorizeAddon => "SanaColorizeAddon",
    crate::ui_dialogs::preferences::PreferencesPage::StemAddon => "StemAddon",
    crate::ui_dialogs::preferences::PreferencesPage::Cache => "Cache",
    crate::ui_dialogs::preferences::PreferencesPage::Folder => "Folder",
    crate::ui_dialogs::preferences::PreferencesPage::Book => "Book",
    crate::ui_dialogs::preferences::PreferencesPage::DuplicateFiles => "DuplicateFiles",
    crate::ui_dialogs::preferences::PreferencesPage::FileTypeVisibility => "FileTypeVisibility",
    crate::ui_dialogs::preferences::PreferencesPage::ExifDisplay => "ExifDisplay",
    crate::ui_dialogs::preferences::PreferencesPage::SpreadMode => "SpreadMode",
    crate::ui_dialogs::preferences::PreferencesPage::PlaybackResume => "PlaybackResume",
    crate::ui_dialogs::preferences::PreferencesPage::SusiePlugins => "SusiePlugins",
    crate::ui_dialogs::preferences::PreferencesPage::RawDevelop => "RawDevelop",
    crate::ui_dialogs::preferences::PreferencesPage::IndexerSpeed => "IndexerSpeed",
    crate::ui_dialogs::preferences::PreferencesPage::TrayResidency => "TrayResidency",
    crate::ui_dialogs::preferences::PreferencesPage::Rating => "Rating",
    crate::ui_dialogs::preferences::PreferencesPage::UpdateCheck => "UpdateCheck",
    crate::ui_dialogs::preferences::PreferencesPage::Video => "Video",
    crate::ui_dialogs::preferences::PreferencesPage::Vst3 => "Vst3",
    crate::ui_dialogs::preferences::PreferencesPage::EditingAddon => "EditingAddon",
    crate::ui_dialogs::preferences::PreferencesPage::OperationScript => "OperationScript",
    crate::ui_dialogs::preferences::PreferencesPage::Developer => "Developer",
});

register_words!(crate::rename_key_migration::StaleDestinationRange {
    crate::rename_key_migration::StaleDestinationRange::File => "File",
    crate::rename_key_migration::StaleDestinationRange::Folder => "Folder",
});

register_words!(crate::book_composition::PresentationRole {
    crate::book_composition::PresentationRole::Navigation => "Navigation",
    crate::book_composition::PresentationRole::Supplement => "Supplement",
});

register_words!(crate::book_composition::PresentationSlice {
    crate::book_composition::PresentationSlice::Full => "Full",
    crate::book_composition::PresentationSlice::Left => "Left",
    crate::book_composition::PresentationSlice::Right => "Right",
});

register_words!(crate::book_composition::PresentationSlot {
    crate::book_composition::PresentationSlot::Center => "Center",
    crate::book_composition::PresentationSlot::Left => "Left",
    crate::book_composition::PresentationSlot::Right => "Right",
});

register_words!(crate::app::FsNavigationPresentation {
    crate::app::FsNavigationPresentation::Rendition => "Rendition",
    crate::app::FsNavigationPresentation::Materialized => "Materialized",
    crate::app::FsNavigationPresentation::Failure => "Failure",
});

register_words!(crate::app::FsPageLoadState {
    crate::app::FsPageLoadState::NeedsLoad => "NeedsLoad",
    crate::app::FsPageLoadState::LoadPending => "LoadPending",
    crate::app::FsPageLoadState::UploadPending => "UploadPending",
    crate::app::FsPageLoadState::DisplayReady(_) => "DisplayReady",
    crate::app::FsPageLoadState::LoadFailed => "LoadFailed",
});

register_words!(crate::ui_fullscreen::FsNavNoOpReason {
    crate::ui_fullscreen::FsNavNoOpReason::PlaneEntry(_) => "PlaneEntry",
    crate::ui_fullscreen::FsNavNoOpReason::LocalFilterActive => "LocalFilterActive",
    crate::ui_fullscreen::FsNavNoOpReason::SearchResultList => "SearchResultList",
    crate::ui_fullscreen::FsNavNoOpReason::SearchSiblingUnsupported => "SearchSiblingUnsupported",
    crate::ui_fullscreen::FsNavNoOpReason::PreviousBookLastUnavailable => "PreviousBookLastUnavailable",
    crate::ui_fullscreen::FsNavNoOpReason::SubfolderExpansion => "SubfolderExpansion",
    crate::ui_fullscreen::FsNavNoOpReason::SmartFolder => "SmartFolder",
    crate::ui_fullscreen::FsNavNoOpReason::DetachedIndependent => "DetachedIndependent",
    crate::ui_fullscreen::FsNavNoOpReason::DetachedVideoUnsupported => "DetachedVideoUnsupported",
    crate::ui_fullscreen::FsNavNoOpReason::DetachedEditUnavailable => "DetachedEditUnavailable",
    crate::ui_fullscreen::FsNavNoOpReason::PanoramaEditUnavailable => "PanoramaEditUnavailable",
    crate::ui_fullscreen::FsNavNoOpReason::RawDevelopmentPending => "RawDevelopmentPending",
    crate::ui_fullscreen::FsNavNoOpReason::RawDevelopmentUnavailable => "RawDevelopmentUnavailable",
    crate::ui_fullscreen::FsNavNoOpReason::ContinuousReadingUnavailable(_) => "ContinuousReadingUnavailable",
});

register_words!(crate::app::FsPageDisplaySource {
    crate::app::FsPageDisplaySource::LiveCache => "LiveCache",
    crate::app::FsPageDisplaySource::RetainedPdfFinalAi => "RetainedPdfFinalAi",
    crate::app::FsPageDisplaySource::ResidentFinalComposite => "ResidentFinalComposite",
});

register_words!(crate::plane_view::PlaneViewEntryBlock {
    crate::plane_view::PlaneViewEntryBlock::NotImage => "NotImage",
    crate::plane_view::PlaneViewEntryBlock::Animation => "Animation",
    crate::plane_view::PlaneViewEntryBlock::SpreadNotImage => "SpreadNotImage",
    crate::plane_view::PlaneViewEntryBlock::SpreadAnimation => "SpreadAnimation",
    crate::plane_view::PlaneViewEntryBlock::Continuous => "Continuous",
    crate::plane_view::PlaneViewEntryBlock::NoGpu => "NoGpu",
    crate::plane_view::PlaneViewEntryBlock::Editing => "Editing",
    crate::plane_view::PlaneViewEntryBlock::Trim => "Trim",
    crate::plane_view::PlaneViewEntryBlock::Adjustment => "Adjustment",
    crate::plane_view::PlaneViewEntryBlock::Analysis => "Analysis",
    crate::plane_view::PlaneViewEntryBlock::Compare => "Compare",
    crate::plane_view::PlaneViewEntryBlock::ZoomMode => "ZoomMode",
    crate::plane_view::PlaneViewEntryBlock::PageTurn => "PageTurn",
    crate::plane_view::PlaneViewEntryBlock::OtherProjection => "OtherProjection",
});

register_words!(crate::ui_fullscreen::FsContinuousReadingUnavailableFeature {
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::ImageAnalysis => "ImageAnalysis",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::Zoom => "Zoom",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::Panorama => "Panorama",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::Comparison => "Comparison",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::Erase => "Erase",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::LocalAdjust => "LocalAdjust",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::Conceal => "Conceal",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::Text => "Text",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::SnsSplit => "SnsSplit",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::Export => "Export",
    crate::ui_fullscreen::FsContinuousReadingUnavailableFeature::CaptureRegion => "CaptureRegion",
});

register_words!(crate::app::playback_preparation::PreparationFinishReason {
    crate::app::playback_preparation::PreparationFinishReason::Provisional(_) => "Provisional",
    crate::app::playback_preparation::PreparationFinishReason::Done(_) => "Done",
    crate::app::playback_preparation::PreparationFinishReason::Failed(_) => "Failed",
    crate::app::playback_preparation::PreparationFinishReason::Cancelled => "Cancelled",
    crate::app::playback_preparation::PreparationFinishReason::NormalizeDisabled => "NormalizeDisabled",
    crate::app::playback_preparation::PreparationFinishReason::StemDisabled => "StemDisabled",
    crate::app::playback_preparation::PreparationFinishReason::StemModeChanged => "StemModeChanged",
    crate::app::playback_preparation::PreparationFinishReason::StemDone(_, _) => "StemDone",
    crate::app::playback_preparation::PreparationFinishReason::StemFailed(_) => "StemFailed",
    crate::app::playback_preparation::PreparationFinishReason::SupersededByOtherContext => "SupersededByOtherContext",
    crate::app::playback_preparation::PreparationFinishReason::SupersededInSameContext => "SupersededInSameContext",
    crate::app::playback_preparation::PreparationFinishReason::TrackChanged => "TrackChanged",
    crate::app::playback_preparation::PreparationFinishReason::RemoteStarted => "RemoteStarted",
    crate::app::playback_preparation::PreparationFinishReason::DiscardPlayer => "DiscardPlayer",
});

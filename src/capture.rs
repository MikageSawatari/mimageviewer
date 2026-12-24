use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CaptureFormat {
    #[default]
    Png,
    Jpeg95,
    Jpeg85,
    Jpeg75,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JpegMatte {
    Black,
    White,
    Checker,
}

impl JpegMatte {
    pub fn from_fs_transparent_bg_mode(mode: u8) -> Self {
        match mode {
            1 => Self::White,
            2 => Self::Checker,
            _ => Self::Black,
        }
    }

    pub(crate) fn color_at(self, x: u32, y: u32) -> [u8; 3] {
        match self {
            Self::Black => [0, 0, 0],
            Self::White => [255, 255, 255],
            Self::Checker => {
                let cell = ((x / 8) + (y / 8)) % 2;
                let v = if cell == 0 { 224 } else { 176 };
                [v, v, v]
            }
        }
    }
}

impl CaptureFormat {
    /// UI の選択肢を 1 か所から列挙する (キャプチャ設定と一括エクスポート)。
    pub const ALL: [Self; 4] = [Self::Png, Self::Jpeg95, Self::Jpeg85, Self::Jpeg75];

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg95 => "JPEG 95",
            Self::Jpeg85 => "JPEG 85",
            Self::Jpeg75 => "JPEG 75",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg95 | Self::Jpeg85 | Self::Jpeg75 => "jpg",
        }
    }

    pub(crate) fn jpeg_quality(self) -> Option<u8> {
        match self {
            Self::Png => None,
            Self::Jpeg95 => Some(95),
            Self::Jpeg85 => Some(85),
            Self::Jpeg75 => Some(75),
        }
    }
}

#[derive(Clone)]
pub struct CaptureConceal {
    pub mask: Arc<Vec<bool>>,
    pub preset: crate::conceal::ConcealPreset,
}

/// Pixel output job for save/copy/compare paths.
///
/// `source` must already be the final composite pixels for the page. The capture
/// worker only applies output-only operations such as conceal, crop, rotation,
/// and spread composition; it must not re-run AdjustParams / AI / final filters.
pub struct CapturePixelJob {
    pub basename: String,
    pub source: Arc<egui::ColorImage>,
    pub conceal: Option<CaptureConceal>,
    pub crop: Option<crate::export_crop::CropRect>,
    pub rotation: crate::rotation_db::Rotation,
}

pub enum CapturePixelWork {
    PlaneView {
        basename: String,
        request: crate::plane_view_wgpu::PlaneFrameRequest,
    },
    Single(CapturePixelJob),
    Spread {
        basename: String,
        left: CapturePixelJob,
        right: CapturePixelJob,
    },
}

impl CapturePixelJob {
    pub fn already_adjusted(basename: String, source: Arc<egui::ColorImage>) -> Self {
        Self {
            basename,
            source,
            conceal: None,
            crop: None,
            rotation: crate::rotation_db::Rotation::None,
        }
    }

    pub fn with_conceal(
        mut self,
        mask: Arc<Vec<bool>>,
        preset: crate::conceal::ConcealPreset,
    ) -> Self {
        self.conceal = Some(CaptureConceal { mask, preset });
        self
    }

    pub fn with_crop(mut self, crop: crate::export_crop::CropRect) -> Self {
        self.crop = Some(crop);
        self
    }

    pub fn with_rotation(mut self, rotation: crate::rotation_db::Rotation) -> Self {
        self.rotation = rotation;
        self
    }

    /// Worker が公開する出力寸法を、画素処理を始める前に同じ規則で求める。
    ///
    /// 比較準備ではこの寸法を request 側に保持し、worker の完了結果が元の
    /// source / crop / rotation / spread と整合する場合だけ Ready として公開する。
    pub(crate) fn output_size(&self) -> Result<[usize; 2], String> {
        let [width, height] = self.source.resolution();
        if width == 0 || height == 0 || self.source.pixels().len() != width.saturating_mul(height) {
            return Err("キャプチャ元画像のサイズが不正です".to_string());
        }
        let cropped = self.crop.map_or([width, height], |crop| {
            let (_, _, crop_width, crop_height) = crop.pixel_bounds(width, height);
            [crop_width, crop_height]
        });
        Ok(rotated_size(cropped, self.rotation))
    }

    /// 比較用 texture として公開できる出力キャンバス寸法。
    #[cfg(test)]
    pub(crate) fn compare_output_size(&self) -> Result<[usize; 2], String> {
        fit_compare_canvas_size(self.output_size()?)
    }
}

pub(crate) fn fit_compare_canvas_size(size: [usize; 2]) -> Result<[usize; 2], String> {
    if size[0] == 0 || size[1] == 0 {
        return Err("比較表示のサイズが不正です".to_string());
    }
    if size[0] <= crate::app::MAX_TEXTURE_DIM && size[1] <= crate::app::MAX_TEXTURE_DIM {
        return Ok(size);
    }
    let scale = (crate::app::MAX_TEXTURE_DIM as f64 / size[0] as f64)
        .min(crate::app::MAX_TEXTURE_DIM as f64 / size[1] as f64);
    let width = ((size[0] as f64 * scale).round() as usize).clamp(1, crate::app::MAX_TEXTURE_DIM);
    let height = ((size[1] as f64 * scale).round() as usize).clamp(1, crate::app::MAX_TEXTURE_DIM);
    validate_compare_canvas_size([width, height])
}

/// Keep the current page's displayed aspect ratio, but do not throw away pinned-side detail
/// merely because the current page has fewer source pixels. The final texture-limit fit is
/// applied after the shared canvas size is chosen.
pub(crate) fn fit_compare_canvas_for_sources(
    current_size: [usize; 2],
    pinned_size: [usize; 2],
) -> Result<[usize; 2], String> {
    if current_size[0] == 0 || current_size[1] == 0 || pinned_size[0] == 0 || pinned_size[1] == 0 {
        return Err("比較表示のサイズが不正です".to_string());
    }
    let scale = 1.0_f64
        .max(pinned_size[0] as f64 / current_size[0] as f64)
        .max(pinned_size[1] as f64 / current_size[1] as f64);
    let width = (current_size[0] as f64 * scale).ceil() as usize;
    let height = (current_size[1] as f64 * scale).ceil() as usize;
    fit_compare_canvas_size([width, height])
}

pub(crate) fn validate_compare_canvas_size(size: [usize; 2]) -> Result<[usize; 2], String> {
    if size[0] == 0
        || size[1] == 0
        || size[0] > crate::app::MAX_TEXTURE_DIM
        || size[1] > crate::app::MAX_TEXTURE_DIM
    {
        return Err("比較表示のサイズが不正です".to_string());
    }
    Ok(size)
}

#[cfg(test)]
thread_local! {
    static TEST_OUTPUT_DIR: std::cell::RefCell<Option<PathBuf>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
pub(crate) struct TestOutputDirGuard {
    previous: Option<PathBuf>,
    _thread_bound: std::marker::PhantomData<*mut ()>,
}

#[cfg(test)]
pub(crate) fn override_output_dir_for_test(path: PathBuf) -> TestOutputDirGuard {
    TestOutputDirGuard {
        previous: TEST_OUTPUT_DIR.with(|slot| slot.replace(Some(path))),
        _thread_bound: std::marker::PhantomData,
    }
}

#[cfg(test)]
pub(crate) fn output_dir_override_for_test() -> Option<PathBuf> {
    TEST_OUTPUT_DIR.with(|slot| slot.borrow().clone())
}

#[cfg(test)]
impl Drop for TestOutputDirGuard {
    fn drop(&mut self) {
        TEST_OUTPUT_DIR.with(|slot| *slot.borrow_mut() = self.previous.take());
    }
}

pub fn default_output_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = output_dir_override_for_test() {
        return path;
    }
    if let Some(pictures) = pictures_root() {
        pictures.join("mimageviewer")
    } else {
        crate::data_dir::get().join("captures")
    }
}

#[cfg(windows)]
/// OS の Pictures 既知フォルダを解決し、失敗時は USERPROFILE\Pictures へ戻す。
pub fn pictures_root() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    let known = (|| unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok()?;
        let result = path.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(path.0.cast()));
        result
    })();
    known.or_else(|| {
        std::env::var_os("USERPROFILE").map(|profile| PathBuf::from(profile).join("Pictures"))
    })
}

#[cfg(not(windows))]
/// 非 Windows のテスト環境では慣例的な Pictures ディレクトリを返す。
pub fn pictures_root() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join("Pictures"))
}

pub fn open_output_dir_async(output_dir: PathBuf) {
    std::thread::Builder::new()
        .name("capture-open-dir".into())
        .spawn(move || {
            if let Err(err) = std::fs::create_dir_all(&output_dir) {
                crate::logger::log(format!(
                    "capture output dir create failed: {}: {err}",
                    output_dir.display()
                ));
                return;
            }
            #[cfg(windows)]
            {
                if let Err(err) = std::process::Command::new("explorer.exe")
                    .arg(&output_dir)
                    .spawn()
                {
                    crate::logger::log(format!(
                        "capture output dir open failed: {}: {err}",
                        output_dir.display()
                    ));
                }
            }
            #[cfg(not(windows))]
            {
                let _ = output_dir;
            }
        })
        .ok();
}

pub fn reveal_path_async(path: PathBuf) {
    std::thread::Builder::new()
        .name("capture-reveal-path".into())
        .spawn(move || {
            #[cfg(windows)]
            {
                if let Err(err) = reveal_path_in_shell(&path) {
                    crate::logger::log(format!(
                        "capture reveal failed: {}: HRESULT=0x{:08X}: {err}",
                        path.display(),
                        err.code().0
                    ));
                    if let Some(parent) = path.parent() {
                        let _ = std::process::Command::new("explorer.exe")
                            .arg(parent)
                            .spawn();
                    }
                }
            }
            #[cfg(not(windows))]
            {
                let _ = path;
            }
        })
        .ok();
}

#[cfg(windows)]
fn shell_path_text(path: &Path) -> String {
    let absolute = if path.is_relative() {
        std::path::absolute(path).ok()
    } else {
        None
    };
    let text = absolute.as_deref().unwrap_or(path).to_string_lossy();
    let text = if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(drive) = text.strip_prefix(r"\\?\").filter(|drive| {
        let bytes = drive.as_bytes();
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
    }) {
        drive.to_string()
    } else {
        // Other verbatim namespaces (such as Volume GUIDs) retain their prefix.
        text.into_owned()
    };
    crate::ui_dialogs::context_menu::native_path_text(Path::new(&text))
}

#[cfg(windows)]
fn reveal_path_wide(path: &Path) -> Vec<u16> {
    shell_path_text(path)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
struct ShellPidl(std::ptr::NonNull<windows::Win32::UI::Shell::Common::ITEMIDLIST>);

#[cfg(windows)]
impl ShellPidl {
    /// The caller initializes COM and keeps it initialized until this PIDL is dropped.
    fn from_path(path: &Path) -> windows::core::Result<Self> {
        use windows::Win32::Foundation::E_FAIL;
        use windows::Win32::UI::Shell::ILCreateFromPathW;
        use windows::core::{Error, PCWSTR};

        let wide = reveal_path_wide(path);
        let pidl = unsafe { ILCreateFromPathW(PCWSTR(wide.as_ptr())) };
        // This API returns no HRESULT; identify its null result explicitly.
        std::ptr::NonNull::new(pidl)
            .map(Self)
            .ok_or_else(|| Error::new(E_FAIL, "ILCreateFromPathW returned null"))
    }
}

#[cfg(windows)]
impl Drop for ShellPidl {
    fn drop(&mut self) {
        unsafe { windows::Win32::UI::Shell::ILFree(Some(self.0.as_ptr())) };
    }
}

#[cfg(windows)]
fn reveal_path_in_shell(path: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::SHOpenFolderAndSelectItems;

    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let result = (|| {
        let pidl = ShellPidl::from_path(path)?;
        // With no child list, the absolute PIDL names the item to select.
        unsafe { SHOpenFolderAndSelectItems(pidl.0.as_ptr(), None, 0) }
    })();
    unsafe { CoUninitialize() };
    result
}

pub fn basename_for_path(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(sanitize_basename)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "capture".to_string())
}

pub fn basename_from_text(input: &str) -> String {
    sanitize_basename(input)
}

fn sanitize_basename(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0'..='\u{1F}' => {
                out.push('_');
            }
            _ => out.push(ch),
        }
    }
    let trimmed = out.trim_matches([' ', '.']).to_string();
    if trimmed.is_empty() {
        "capture".to_string()
    } else {
        trimmed
    }
}

pub fn save_rgba_unique(
    output_dir: &Path,
    basename: &str,
    format: CaptureFormat,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<PathBuf, String> {
    save_rgba_unique_with_matte(
        output_dir,
        basename,
        format,
        JpegMatte::Black,
        width,
        height,
        rgba,
    )
}

pub fn save_rgba_unique_with_matte(
    output_dir: &Path,
    basename: &str,
    format: CaptureFormat,
    jpeg_matte: JpegMatte,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<PathBuf, String> {
    if width == 0 || height == 0 {
        return Err("capture size is zero".to_string());
    }
    let expected_len = width as usize * height as usize * 4;
    if rgba.len() != expected_len {
        return Err(format!(
            "invalid RGBA buffer length: got {}, expected {}",
            rgba.len(),
            expected_len
        ));
    }

    std::fs::create_dir_all(output_dir).map_err(|e| {
        format!(
            "保存先フォルダを作成できません: {}: {e}",
            output_dir.display()
        )
    })?;

    let basename = sanitize_basename(basename);
    let ext = format.extension();
    for seq in 1..=9999 {
        let path = output_dir.join(format!("{basename}_{seq:04}.{ext}"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => {
                let mut writer = BufWriter::new(file);
                encode_rgba(&mut writer, format, jpeg_matte, width, height, rgba)?;
                writer.flush().map_err(|e| {
                    format!("保存ファイルを flush できません: {}: {e}", path.display())
                })?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "保存ファイルを作成できません: {}: {e}",
                    path.display()
                ));
            }
        }
    }

    Err(format!(
        "保存ファイル名の連番が上限に達しました: {}",
        output_dir.display()
    ))
}

pub fn save_rgba_exact_with_matte(
    path: &Path,
    format: CaptureFormat,
    jpeg_matte: JpegMatte,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("capture size is zero".to_string());
    }
    let expected_len = width as usize * height as usize * 4;
    if rgba.len() != expected_len {
        return Err(format!(
            "invalid RGBA buffer length: got {}, expected {}",
            rgba.len(),
            expected_len
        ));
    }
    let Some(parent) = path.parent() else {
        return Err(format!("保存先フォルダが不正です: {}", path.display()));
    };
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("保存先フォルダを作成できません: {}: {e}", parent.display()))?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("保存ファイルを作成できません: {}: {e}", path.display()))?;
    let mut writer = BufWriter::new(file);
    write_rgba_with_matte(&mut writer, format, jpeg_matte, width, height, rgba)?;
    writer
        .flush()
        .map_err(|e| format!("保存ファイルを flush できません: {}: {e}", path.display()))
}

/// 呼び出し側が安全に確保済みの出力先へ RGBA を書き込む。
///
/// 外部ツール用 materializer は `create_new` した request-owned handle をこの関数へ
/// 渡し、予約と書き込みの間に path を開き直さない。
pub(crate) fn write_rgba_with_matte<W: Write>(
    writer: &mut W,
    format: CaptureFormat,
    jpeg_matte: JpegMatte,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("capture size is zero".to_string());
    }
    let expected_len = width as usize * height as usize * 4;
    if rgba.len() != expected_len {
        return Err(format!(
            "invalid RGBA buffer length: got {}, expected {}",
            rgba.len(),
            expected_len
        ));
    }
    encode_rgba(writer, format, jpeg_matte, width, height, rgba)
}

pub fn run_pixel_job(job: CapturePixelJob) -> Result<(String, u32, u32, Vec<u8>), String> {
    let mut image = job.source.as_ref().clone();
    if let Some(conceal) = job.conceal {
        let expected = image.resolution()[0]
            .checked_mul(image.resolution()[1])
            .ok_or_else(|| "隠蔽加工マスクのサイズが大きすぎます".to_string())?;
        if conceal.mask.len() != expected {
            return Err(format!(
                "隠蔽加工マスクのサイズが一致しません: mask={}, expected={}",
                conceal.mask.len(),
                expected
            ));
        }
        image = crate::conceal_compose::compose_with_preset(
            &image,
            conceal.mask.as_ref(),
            &conceal.preset,
        );
    }
    if let Some(crop) = job.crop {
        image = crate::export_crop::crop_color_image(&image, crop)?;
    }
    if !job.rotation.is_none() {
        image = rotate_color_image(&image, job.rotation);
    }
    let width = image.resolution()[0] as u32;
    let height = image.resolution()[1] as u32;
    Ok((job.basename, width, height, color_image_to_rgba(&image)))
}

pub fn rotated_size(size: [usize; 2], rotation: crate::rotation_db::Rotation) -> [usize; 2] {
    match rotation {
        crate::rotation_db::Rotation::Cw90 | crate::rotation_db::Rotation::Cw270 => {
            [size[1], size[0]]
        }
        crate::rotation_db::Rotation::None | crate::rotation_db::Rotation::Cw180 => size,
    }
}

pub fn rotate_dynamic_image(
    image: image::DynamicImage,
    rotation: crate::rotation_db::Rotation,
) -> image::DynamicImage {
    match rotation {
        crate::rotation_db::Rotation::None => image,
        crate::rotation_db::Rotation::Cw90 => image.rotate90(),
        crate::rotation_db::Rotation::Cw180 => image.rotate180(),
        crate::rotation_db::Rotation::Cw270 => image.rotate270(),
    }
}

pub fn rotate_color_image(
    image: &egui::ColorImage,
    rotation: crate::rotation_db::Rotation,
) -> egui::ColorImage {
    let [w, h] = image.resolution();
    if rotation.is_none() || w == 0 || h == 0 {
        return image.clone();
    }
    if image.pixels().len() != w.saturating_mul(h) {
        return image.clone();
    }

    let out_size = rotated_size(image.resolution(), rotation);
    let mut out = vec![egui::Color32::TRANSPARENT; image.pixels().len()];
    let out_w = out_size[0];
    for y in 0..h {
        for x in 0..w {
            let src = y * w + x;
            let (dx, dy) = match rotation {
                crate::rotation_db::Rotation::None => (x, y),
                crate::rotation_db::Rotation::Cw90 => (h - 1 - y, x),
                crate::rotation_db::Rotation::Cw180 => (w - 1 - x, h - 1 - y),
                crate::rotation_db::Rotation::Cw270 => (y, w - 1 - x),
            };
            out[dy * out_w + dx] = image.pixels()[src];
        }
    }
    egui::ColorImage::new(out_size, out)
}

pub fn run_pixel_work(work: CapturePixelWork) -> Result<(String, u32, u32, Vec<u8>), String> {
    match work {
        CapturePixelWork::PlaneView { basename, request } => {
            let rgba = request.render()?;
            Ok((basename, request.size[0], request.size[1], rgba))
        }
        CapturePixelWork::Single(job) => run_pixel_job(job),
        CapturePixelWork::Spread {
            basename,
            left,
            right,
        } => {
            let (_, left_w, left_h, left_rgba) = run_pixel_job(left)?;
            let (_, right_w, right_h, right_rgba) = run_pixel_job(right)?;
            combine_spread_rgba(
                basename, left_w, left_h, left_rgba, right_w, right_h, right_rgba,
            )
        }
    }
}

/// 比較経路の最終キャンバスを、必要な場合だけ texture 上限内へ等比縮小する。
/// 通常は decode 時点で上限内だが、別入口が増えても上限超過を公開しないための backstop。
pub fn run_compare_pixel_job(job: CapturePixelJob) -> Result<(String, u32, u32, Vec<u8>), String> {
    let (basename, width, height, rgba) = run_pixel_job(job)?;
    let target = fit_compare_canvas_size([width as usize, height as usize])?;
    if target == [width as usize, height as usize] {
        return Ok((basename, width, height, rgba));
    }
    let source = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "比較画像の RGBA バッファを作成できません".to_string())?;
    let resized = crate::fast_resize::resize_rgba8_exact(
        &source,
        target[0] as u32,
        target[1] as u32,
        crate::fast_resize::Quality::Lanczos3,
    );
    Ok((
        basename,
        target[0] as u32,
        target[1] as u32,
        resized.into_raw(),
    ))
}

fn combine_spread_rgba(
    basename: String,
    left_w: u32,
    left_h: u32,
    left_rgba: Vec<u8>,
    right_w: u32,
    right_h: u32,
    right_rgba: Vec<u8>,
) -> Result<(String, u32, u32, Vec<u8>), String> {
    if left_w == 0 || left_h == 0 || right_w == 0 || right_h == 0 {
        return Err("見開きキャプチャのサイズが 0 です".to_string());
    }
    if left_rgba.len() != left_w as usize * left_h as usize * 4
        || right_rgba.len() != right_w as usize * right_h as usize * 4
    {
        return Err("見開きキャプチャの RGBA サイズが不正です".to_string());
    }

    let width = left_w
        .checked_add(right_w)
        .ok_or_else(|| "見開きキャプチャの幅が大きすぎます".to_string())?;
    let height = left_h.max(right_h);
    let len = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "見開きキャプチャの画像が大きすぎます".to_string())? as usize;
    let mut out = vec![0_u8; len];
    blit_centered(&mut out, width, height, 0, left_w, left_h, &left_rgba);
    blit_centered(
        &mut out,
        width,
        height,
        left_w,
        right_w,
        right_h,
        &right_rgba,
    );
    Ok((basename, width, height, out))
}

pub fn combine_spread_color_images(
    left: &egui::ColorImage,
    right: &egui::ColorImage,
) -> Result<egui::ColorImage, String> {
    let [left_w, left_h] = left.resolution();
    let [right_w, right_h] = right.resolution();
    if left_w == 0 || left_h == 0 || right_w == 0 || right_h == 0 {
        return Err("見開きキャプチャのサイズが 0 です".to_string());
    }
    if left.pixels().len() != left_w * left_h || right.pixels().len() != right_w * right_h {
        return Err("見開きキャプチャの ColorImage サイズが不正です".to_string());
    }

    let width = left_w
        .checked_add(right_w)
        .ok_or_else(|| "見開きキャプチャの幅が大きすぎます".to_string())?;
    let height = left_h.max(right_h);
    let len = width
        .checked_mul(height)
        .ok_or_else(|| "見開きキャプチャの画像が大きすぎます".to_string())?;
    let mut out = vec![egui::Color32::TRANSPARENT; len];
    blit_centered_color(&mut out, width, height, 0, left_w, left_h, left.pixels());
    blit_centered_color(
        &mut out,
        width,
        height,
        left_w,
        right_w,
        right_h,
        right.pixels(),
    );
    Ok(egui::ColorImage::new([width, height], out))
}

fn blit_centered_color(
    dst: &mut [egui::Color32],
    dst_w: usize,
    dst_h: usize,
    dst_x: usize,
    src_w: usize,
    src_h: usize,
    src: &[egui::Color32],
) {
    let dst_y = (dst_h - src_h) / 2;
    for y in 0..src_h {
        let src_start = y * src_w;
        let dst_start = (dst_y + y) * dst_w + dst_x;
        dst[dst_start..dst_start + src_w].copy_from_slice(&src[src_start..src_start + src_w]);
    }
}

fn blit_centered(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    dst_x: u32,
    src_w: u32,
    src_h: u32,
    src: &[u8],
) {
    let dst_y = (dst_h - src_h) / 2;
    let dst_stride = dst_w as usize * 4;
    let src_stride = src_w as usize * 4;
    for y in 0..src_h as usize {
        let src_start = y * src_stride;
        let dst_start = (dst_y as usize + y) * dst_stride + dst_x as usize * 4;
        dst[dst_start..dst_start + src_stride]
            .copy_from_slice(&src[src_start..src_start + src_stride]);
    }
}

pub fn color_image_to_rgba(image: &egui::ColorImage) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(image.pixels().len() * 4);
    for pixel in image.pixels() {
        rgba.extend_from_slice(&pixel.to_srgba_unmultiplied());
    }
    rgba
}

pub fn align_rgba_to_canvas_lanczos(
    src_w: u32,
    src_h: u32,
    src_rgba: &[u8],
    canvas_w: u32,
    canvas_h: u32,
    canvas_color: egui::Color32,
) -> Result<Vec<u8>, String> {
    if src_w == 0 || src_h == 0 || canvas_w == 0 || canvas_h == 0 {
        return Err("比較画像のサイズが 0 です".to_string());
    }
    if src_rgba.len() != src_w as usize * src_h as usize * 4 {
        return Err("比較画像の RGBA サイズが不正です".to_string());
    }
    if src_w == canvas_w && src_h == canvas_h {
        return Ok(src_rgba.to_vec());
    }

    let src = image::RgbaImage::from_raw(src_w, src_h, src_rgba.to_vec())
        .ok_or_else(|| "比較画像の RGBA バッファを作成できません".to_string())?;
    let scale = (canvas_w as f64 / src_w as f64).min(canvas_h as f64 / src_h as f64);
    let resized_w = ((src_w as f64 * scale).round() as u32).clamp(1, canvas_w);
    let resized_h = ((src_h as f64 * scale).round() as u32).clamp(1, canvas_h);
    let resized = crate::fast_resize::resize_rgba8_exact(
        &src,
        resized_w,
        resized_h,
        crate::fast_resize::Quality::Lanczos3,
    );

    let len = canvas_w
        .checked_mul(canvas_h)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "比較画像のキャンバスが大きすぎます".to_string())? as usize;
    let mut out = canvas_color.to_srgba_unmultiplied().repeat(len / 4);
    let offset_x = (canvas_w - resized_w) / 2;
    blit_centered_exact_y(
        &mut out,
        canvas_w,
        offset_x,
        (canvas_h - resized_h) / 2,
        resized_w,
        resized_h,
        resized.as_raw(),
    );
    Ok(out)
}

fn blit_centered_exact_y(
    dst: &mut [u8],
    dst_w: u32,
    dst_x: u32,
    dst_y: u32,
    src_w: u32,
    src_h: u32,
    src: &[u8],
) {
    let dst_stride = dst_w as usize * 4;
    let src_stride = src_w as usize * 4;
    for y in 0..src_h as usize {
        let src_start = y * src_stride;
        let dst_start = (dst_y as usize + y) * dst_stride + dst_x as usize * 4;
        dst[dst_start..dst_start + src_stride]
            .copy_from_slice(&src[src_start..src_start + src_stride]);
    }
}

pub fn diff_rgba_color(
    width: u32,
    height: u32,
    pinned_rgba: &[u8],
    current_rgba: &[u8],
) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 4;
    if pinned_rgba.len() != expected || current_rgba.len() != expected {
        return Err("差分比較の RGBA サイズが不正です".to_string());
    }
    let mut out = Vec::with_capacity(expected);
    for (a, b) in pinned_rgba
        .chunks_exact(4)
        .zip(current_rgba.chunks_exact(4))
    {
        let dr = ((a[0] as f32 - b[0] as f32).abs() / 255.0).sqrt();
        let dg = ((a[1] as f32 - b[1] as f32).abs() / 255.0).sqrt();
        let db = ((a[2] as f32 - b[2] as f32).abs() / 255.0).sqrt();
        out.extend_from_slice(&[
            (dr * 255.0).round() as u8,
            (dg * 255.0).round() as u8,
            (db * 255.0).round() as u8,
            255,
        ]);
    }
    Ok(out)
}

fn encode_rgba<W: Write>(
    writer: &mut W,
    format: CaptureFormat,
    jpeg_matte: JpegMatte,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), String> {
    use image::ImageEncoder;

    if let Some(quality) = format.jpeg_quality() {
        let rgb = flatten_rgba_to_rgb(rgba, width, jpeg_matte);
        let image = image::RgbImage::from_raw(width, height, rgb)
            .ok_or_else(|| "RGB バッファの作成に失敗しました".to_string())?;
        let jpeg = turbojpeg::compress_image(&image, quality as i32, turbojpeg::Subsamp::Sub2x2)
            .map_err(|e| format!("JPEG エンコードに失敗しました: {e}"))?;
        writer
            .write_all(jpeg.as_ref())
            .map_err(|e| format!("JPEG 書き込みに失敗しました: {e}"))
    } else {
        image::codecs::png::PngEncoder::new(writer)
            .write_image(rgba, width, height, image::ColorType::Rgba8.into())
            .map_err(|e| format!("PNG エンコードに失敗しました: {e}"))
    }
}

pub(crate) fn flatten_rgba_to_rgb(rgba: &[u8], width: u32, matte: JpegMatte) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    for (i, px) in rgba.chunks_exact(4).enumerate() {
        let alpha = px[3] as u16;
        if alpha == 255 {
            rgb.extend_from_slice(&px[..3]);
            continue;
        }

        let x = (i as u32) % width;
        let y = (i as u32) / width;
        let bg = matte.color_at(x, y);
        for channel in 0..3 {
            let fg = px[channel] as u16;
            let bg = bg[channel] as u16;
            let blended = (fg * alpha + bg * (255 - alpha) + 127) / 255;
            rgb.push(blended as u8);
        }
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_output_override_restores_the_previous_thread_value() {
        let previous = output_dir_override_for_test();
        {
            let _outer = override_output_dir_for_test(PathBuf::from("fixture-capture"));
            assert_eq!(default_output_dir(), PathBuf::from("fixture-capture"));
            {
                let _inner = override_output_dir_for_test(PathBuf::from("nested-capture"));
                assert_eq!(default_output_dir(), PathBuf::from("nested-capture"));
            }
            assert_eq!(default_output_dir(), PathBuf::from("fixture-capture"));
        }
        assert_eq!(output_dir_override_for_test(), previous);
    }

    #[cfg(windows)]
    #[test]
    fn shell_path_text_strips_verbatim_disk_prefix() {
        assert_eq!(shell_path_text(Path::new(r"\\?\C:\a\b.jpg")), r"C:\a\b.jpg");
    }

    #[cfg(windows)]
    #[test]
    fn shell_path_text_strips_verbatim_unc_prefix() {
        assert_eq!(
            shell_path_text(Path::new(r"\\?\UNC\srv\sh\a.jpg")),
            r"\\srv\sh\a.jpg"
        );
    }

    #[cfg(windows)]
    #[test]
    fn shell_path_text_preserves_other_verbatim_namespaces() {
        let path = r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\a.jpg";
        assert_eq!(shell_path_text(Path::new(path)), path);
    }

    #[cfg(windows)]
    #[test]
    fn shell_path_text_normalizes_slashes() {
        assert_eq!(shell_path_text(Path::new("C:/a/b.jpg")), r"C:\a\b.jpg");
    }

    #[cfg(windows)]
    #[test]
    fn shell_path_text_makes_relative_paths_absolute() {
        let current_dir = std::env::current_dir().unwrap();
        let path = PathBuf::from(shell_path_text(Path::new(r"out\a.jpg")));
        assert!(path.is_absolute());
        assert!(path.starts_with(&current_dir));
        assert_eq!(path, current_dir.join(r"out\a.jpg"));
    }

    #[cfg(windows)]
    #[test]
    fn shell_pidl_from_path_accepts_absolute_and_verbatim_files() {
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
        };

        struct ComApartment;
        impl Drop for ComApartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = std::path::absolute(dir.path().join("shell-pidl.txt")).unwrap();
        std::fs::write(&path, b"shell PIDL test").unwrap();
        let text = path.to_str().unwrap();
        let verbatim = if let Some(unc) = text.strip_prefix(r"\\") {
            PathBuf::from(format!(r"\\?\UNC\{unc}"))
        } else {
            PathBuf::from(format!(r"\\?\{text}"))
        };

        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .unwrap();
        let _com = ComApartment;
        for path in [&path, &verbatim] {
            // A successful result owns a non-null PIDL; no Explorer API is called.
            let _pidl = ShellPidl::from_path(path)
                .unwrap_or_else(|err| panic!("PIDL creation failed for {}: {err}", path.display()));
        }
    }

    #[cfg(windows)]
    #[test]
    fn reveal_path_wide_normalizes_slashes_and_terminates_utf16() {
        let wide = reveal_path_wide(Path::new("C:/画像/out/photo.jpg"));
        let expected: Vec<u16> = "C:\\画像\\out\\photo.jpg\0".encode_utf16().collect();
        assert_eq!(wide, expected);
    }

    fn sample_rgba() -> Vec<u8> {
        vec![
            255, 0, 0, 255, //
            0, 255, 0, 255, //
            0, 0, 255, 255, //
            255, 255, 255, 255,
        ]
    }

    #[test]
    fn save_rgba_unique_uses_next_sequence() {
        let dir = tempfile::tempdir().unwrap();
        let first = save_rgba_unique(
            dir.path(),
            "movie",
            CaptureFormat::Png,
            2,
            2,
            &sample_rgba(),
        )
        .unwrap();
        let second = save_rgba_unique(
            dir.path(),
            "movie",
            CaptureFormat::Png,
            2,
            2,
            &sample_rgba(),
        )
        .unwrap();

        assert_eq!(first.file_name().unwrap(), "movie_0001.png");
        assert_eq!(second.file_name().unwrap(), "movie_0002.png");
    }

    #[test]
    fn save_rgba_unique_can_encode_jpeg() {
        let dir = tempfile::tempdir().unwrap();
        let path = save_rgba_unique(
            dir.path(),
            "movie",
            CaptureFormat::Jpeg85,
            2,
            2,
            &sample_rgba(),
        )
        .unwrap();

        assert_eq!(path.file_name().unwrap(), "movie_0001.jpg");
        assert!(std::fs::metadata(path).unwrap().len() > 0);
    }

    #[test]
    fn run_pixel_job_uses_final_composite_pixels_as_input() {
        let src = egui::ColorImage::new(
            [2, 1],
            vec![
                egui::Color32::from_rgb(10, 20, 30),
                egui::Color32::from_rgb(200, 210, 220),
            ],
        );
        let expected = crate::capture::color_image_to_rgba(&src);
        let job = CapturePixelJob::already_adjusted("sample".to_string(), Arc::new(src));

        let (basename, width, height, rgba) = run_pixel_job(job).unwrap();

        assert_eq!(basename, "sample");
        assert_eq!((width, height), (2, 1));
        assert_eq!(rgba, expected);
    }

    #[test]
    fn run_pixel_job_applies_conceal_on_worker_path() {
        let src = egui::ColorImage::new(
            [2, 1],
            vec![egui::Color32::BLACK, egui::Color32::from_rgb(10, 20, 30)],
        );
        let mut preset = crate::conceal::ConcealPreset::default();
        preset.conceal_type = crate::conceal::ConcealType::WhiteFill;
        preset.fill_opacity_percent = 100;
        preset.fill_edge = crate::conceal::FillEdge::Sharp;
        let job = CapturePixelJob::already_adjusted("sample".to_string(), Arc::new(src))
            .with_conceal(Arc::new(vec![true, false]), preset);

        let (_basename, width, height, rgba) = run_pixel_job(job).unwrap();

        assert_eq!((width, height), (2, 1));
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&rgba[4..8], &[10, 20, 30, 255]);
    }

    #[test]
    fn run_pixel_job_applies_crop_after_conceal() {
        let src = egui::ColorImage::new(
            [3, 1],
            vec![
                egui::Color32::RED,
                egui::Color32::GREEN,
                egui::Color32::BLUE,
            ],
        );
        let job = CapturePixelJob::already_adjusted("sample".to_string(), Arc::new(src)).with_crop(
            crate::export_crop::CropRect {
                min_x: 1.0,
                min_y: 0.0,
                max_x: 3.0,
                max_y: 1.0,
            },
        );

        let (_basename, width, height, rgba) = run_pixel_job(job).unwrap();

        assert_eq!((width, height), (2, 1));
        assert_eq!(&rgba[0..4], &[0, 255, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 0, 255, 255]);
    }

    #[test]
    fn rotate_color_image_matches_display_rotation() {
        use crate::rotation_db::Rotation;

        let px = |v| egui::Color32::from_rgb(v, 0, 0);
        let src = egui::ColorImage::new([2, 3], vec![px(1), px(2), px(3), px(4), px(5), px(6)]);

        let cw90 = rotate_color_image(&src, Rotation::Cw90);
        assert_eq!(cw90.resolution(), [3, 2]);
        assert_eq!(
            cw90.pixels(),
            vec![px(5), px(3), px(1), px(6), px(4), px(2)]
        );

        let cw180 = rotate_color_image(&src, Rotation::Cw180);
        assert_eq!(cw180.resolution(), [2, 3]);
        assert_eq!(
            cw180.pixels(),
            vec![px(6), px(5), px(4), px(3), px(2), px(1)]
        );

        let cw270 = rotate_color_image(&src, Rotation::Cw270);
        assert_eq!(cw270.resolution(), [3, 2]);
        assert_eq!(
            cw270.pixels(),
            vec![px(2), px(4), px(6), px(1), px(3), px(5)]
        );
    }

    #[test]
    fn run_pixel_job_applies_rotation_after_crop() {
        use crate::rotation_db::Rotation;

        let src = egui::ColorImage::new(
            [3, 2],
            vec![
                egui::Color32::from_rgb(1, 0, 0),
                egui::Color32::from_rgb(2, 0, 0),
                egui::Color32::from_rgb(3, 0, 0),
                egui::Color32::from_rgb(4, 0, 0),
                egui::Color32::from_rgb(5, 0, 0),
                egui::Color32::from_rgb(6, 0, 0),
            ],
        );
        let job = CapturePixelJob::already_adjusted("sample".to_string(), Arc::new(src))
            .with_crop(crate::export_crop::CropRect {
                min_x: 1.0,
                min_y: 0.0,
                max_x: 3.0,
                max_y: 2.0,
            })
            .with_rotation(Rotation::Cw90);

        let (_basename, width, height, rgba) = run_pixel_job(job).unwrap();

        assert_eq!((width, height), (2, 2));
        assert_eq!(&rgba[0..4], &[5, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[2, 0, 0, 255]);
        assert_eq!(&rgba[8..12], &[6, 0, 0, 255]);
        assert_eq!(&rgba[12..16], &[3, 0, 0, 255]);
    }

    #[test]
    fn run_pixel_work_applies_conceal_per_spread_page() {
        let left = egui::ColorImage::new([1, 1], vec![egui::Color32::BLACK]);
        let right = egui::ColorImage::new([1, 1], vec![egui::Color32::from_rgb(10, 20, 30)]);
        let mut preset = crate::conceal::ConcealPreset::default();
        preset.conceal_type = crate::conceal::ConcealType::WhiteFill;
        preset.fill_opacity_percent = 100;
        preset.fill_edge = crate::conceal::FillEdge::Sharp;
        let work = CapturePixelWork::Spread {
            basename: "spread".to_string(),
            left: CapturePixelJob::already_adjusted("left".to_string(), Arc::new(left))
                .with_conceal(Arc::new(vec![true]), preset),
            right: CapturePixelJob::already_adjusted("right".to_string(), Arc::new(right)),
        };

        let (_basename, width, height, rgba) = run_pixel_work(work).unwrap();

        assert_eq!((width, height), (2, 1));
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&rgba[4..8], &[10, 20, 30, 255]);
    }

    #[test]
    fn run_pixel_work_combines_spread_centered() {
        let left = egui::ColorImage::new([1, 2], vec![egui::Color32::RED; 2]);
        let right = egui::ColorImage::new([2, 1], vec![egui::Color32::GREEN; 2]);
        let work = CapturePixelWork::Spread {
            basename: "spread".to_string(),
            left: CapturePixelJob::already_adjusted("left".to_string(), Arc::new(left)),
            right: CapturePixelJob::already_adjusted("right".to_string(), Arc::new(right)),
        };

        let (basename, width, height, rgba) = run_pixel_work(work).unwrap();

        assert_eq!(basename, "spread");
        assert_eq!((width, height), (3, 2));
        assert_eq!(rgba.len(), 3 * 2 * 4);
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 255, 0, 255]);
        assert_eq!(&rgba[12..16], &[255, 0, 0, 255]);
        assert_eq!(&rgba[16..20], &[0, 0, 0, 0]);
        assert_eq!(&rgba[20..24], &[0, 0, 0, 0]);
    }

    #[test]
    fn pixel_work_output_size_matches_cropped_rotated_spread_union() {
        use crate::rotation_db::Rotation;

        let left = egui::ColorImage::filled([6, 4], egui::Color32::RED);
        let right = egui::ColorImage::filled([5, 7], egui::Color32::GREEN);
        let work = CapturePixelWork::Spread {
            basename: "spread".to_string(),
            left: CapturePixelJob::already_adjusted("left".to_string(), Arc::new(left))
                .with_crop(crate::export_crop::CropRect {
                    min_x: 1.0,
                    min_y: 0.0,
                    max_x: 4.0,
                    max_y: 4.0,
                })
                .with_rotation(Rotation::Cw90),
            right: CapturePixelJob::already_adjusted("right".to_string(), Arc::new(right))
                .with_crop(crate::export_crop::CropRect {
                    min_x: 0.0,
                    min_y: 2.0,
                    max_x: 5.0,
                    max_y: 4.0,
                }),
        };

        let (_basename, width, height, _rgba) = run_pixel_work(work).unwrap();
        assert_eq!([width as usize, height as usize], [9, 3]);
    }

    #[test]
    fn compare_canvas_backstop_scales_over_texture_limit() {
        let over_limit = egui::ColorImage::filled([8320, 1], egui::Color32::RED);
        let job = CapturePixelJob::already_adjusted("over-limit".to_string(), Arc::new(over_limit));

        assert_eq!(job.output_size().unwrap(), [8320, 1]);
        assert_eq!(job.compare_output_size().unwrap(), [8192, 1]);
        let (_basename, width, height, rgba) = run_compare_pixel_job(job).unwrap();
        assert_eq!((width, height), (8192, 1));
        assert_eq!(rgba.len(), 8192 * 4);
        assert_eq!(fit_compare_canvas_size([8320, 7296]).unwrap(), [8192, 7184]);
        assert_eq!(
            validate_compare_canvas_size([8320, 7296]).unwrap_err(),
            "比較表示のサイズが不正です"
        );
    }

    #[test]
    fn compare_canvas_under_texture_limit_is_untouched() {
        let source = egui::ColorImage::new(
            [2, 1],
            vec![egui::Color32::RED, egui::Color32::from_rgb(1, 2, 3)],
        );
        let expected = color_image_to_rgba(&source);
        let job = CapturePixelJob::already_adjusted("under-limit".to_string(), Arc::new(source));

        assert_eq!(job.compare_output_size().unwrap(), [2, 1]);
        let (_basename, width, height, rgba) = run_compare_pixel_job(job).unwrap();
        assert_eq!((width, height), (2, 1));
        assert_eq!(rgba, expected);
    }

    #[test]
    fn compare_canvas_keeps_current_aspect_without_reducing_a_larger_pinned_input() {
        assert_eq!(
            fit_compare_canvas_for_sources([4, 4], [3584, 4608]).unwrap(),
            [4608, 4608]
        );
        assert_eq!(
            fit_compare_canvas_for_sources([3680, 5504], [4096, 6144]).unwrap(),
            [4108, 6144]
        );
        assert_eq!(
            fit_compare_canvas_for_sources([2000, 3000], [1000, 1500]).unwrap(),
            [2000, 3000]
        );
    }

    #[test]
    fn compare_canvas_for_sources_applies_texture_limit_after_choosing_the_canvas() {
        assert_eq!(
            fit_compare_canvas_for_sources([8320, 7296], [9000, 7000]).unwrap(),
            [8192, 7184]
        );
    }

    #[test]
    fn align_rgba_to_canvas_lanczos_centers_with_opaque_background_padding() {
        let src = vec![255, 0, 0, 255, 255, 0, 0, 255];
        let out = align_rgba_to_canvas_lanczos(1, 2, &src, 4, 4, egui::Color32::BLACK).unwrap();

        assert_eq!(out.len(), 4 * 4 * 4);
        assert_eq!(&out[0..4], &[0, 0, 0, 255]);
        assert_eq!(&out[4..8], &[255, 0, 0, 255]);
        assert_eq!(&out[8..12], &[255, 0, 0, 255]);
        assert_eq!(&out[12..16], &[0, 0, 0, 255]);

        let current = vec![64, 128, 255, 255].repeat(4 * 4);
        let diff = diff_rgba_color(4, 4, &out, &current).unwrap();
        assert_ne!(&diff[0..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn align_rgba_to_canvas_lanczos_preserves_same_aspect_output() {
        let src = image::RgbaImage::from_fn(2, 3, |x, y| {
            image::Rgba([
                (x * 91 + y * 17) as u8,
                (x * 23 + y * 71) as u8,
                (x * 47 + y * 31) as u8,
                255,
            ])
        });
        let expected = crate::fast_resize::resize_rgba8_exact(
            &src,
            4,
            6,
            crate::fast_resize::Quality::Lanczos3,
        )
        .into_raw();

        let out =
            align_rgba_to_canvas_lanczos(2, 3, src.as_raw(), 4, 6, egui::Color32::BLACK).unwrap();

        assert_eq!(out, expected);
    }

    #[test]
    fn diff_rgba_color_highlights_changed_channels() {
        let a = vec![0, 0, 0, 255, 255, 255, 255, 255];
        let b = vec![0, 0, 0, 255, 0, 255, 96, 255];
        let out = diff_rgba_color(2, 1, &a, &b).unwrap();

        assert_eq!(&out[0..4], &[0, 0, 0, 255]);
        assert!(out[4] > 0);
        assert_eq!(out[5], 0);
        assert!(out[6] > 0);
        assert_ne!(out[4], out[6]);
        assert_eq!(out[7], 255);
    }

    #[test]
    fn flatten_rgba_to_rgb_uses_selected_jpeg_matte() {
        let rgba = vec![255, 0, 0, 128, 0, 255, 0, 0];

        let white = flatten_rgba_to_rgb(&rgba, 2, JpegMatte::White);
        let black = flatten_rgba_to_rgb(&rgba, 2, JpegMatte::Black);

        assert_eq!(white, vec![255, 127, 127, 255, 255, 255]);
        assert_eq!(black, vec![128, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn basename_for_path_sanitizes_windows_reserved_chars() {
        let base = basename_for_path(Path::new(r#"C:\tmp\a:b?c.jpg"#));
        assert_eq!(base, "a_b_c");
    }
}

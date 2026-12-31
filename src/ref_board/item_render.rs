//! Board-thread-only D2D/DComp resources. Errors retain their HRESULT for the
//! host's single rebuild/terminal-failure policy; this layer never retries.
use super::board_perf::{Kind, measure};
use std::collections::HashMap;
use std::time::Instant;

use windows::{
    Win32::{
        Foundation::{
            D2DERR_RECREATE_TARGET, E_FAIL, E_INVALIDARG, E_UNEXPECTED, HMODULE, HWND, POINT,
        },
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{Interface, Result, w},
};
use windows_numerics::Matrix3x2;

use super::{
    display_materials::MaterialStatus,
    display_pixels::DisplayPixels,
    geometry::{ImageSize, Point, Rect},
    item_flash::{self, Flash},
    marks::{DrawnMark, DrawnMarks, DrawnShape, Mark, ToolbarView},
    model::{ImageHash, ItemView, NormRect},
    render_plan::{
        CropOverlayInk, CropOverlayOp, DecorationOp, MarkOp, RenderPlan, SurfacePlan,
        SurfaceSetupOp, ToolbarOp, Transform, placeholder_text, render_plan,
    },
};

pub(crate) struct RenderScene<'a> {
    pub image_hash: ImageHash,
    pub image_size: ImageSize,
    pub marks: &'a [Mark],
    pub mark_preview: Option<&'a Mark>,
    pub revision: u64,
    pub toolbar: Option<ToolbarView>,
    pub view: &'a ItemView,
    pub preview: Option<NormRect>,
    pub border: bool,
    pub permanent_border: bool,
    pub status: MaterialStatus,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub grips: super::geometry::GripMetrics,
}

/// Each item owns only its presentation target, not a duplicate image bitmap.
pub(crate) struct ItemSurface {
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    opacity: IDCompositionEffectGroup,
    surface: IDCompositionSurface,
    /// Allocated drawing size, independent of the native client dimensions.
    width: u32,
    height: u32,
    flash: Flash<IDCompositionVisual>,
}

struct FlashSurfaces {
    dark: IDCompositionSurface,
    accent: IDCompositionSurface,
}

pub(crate) struct Device {
    _d3d: ID3D11Device,
    _d2d: ID2D1Device,
    context: ID2D1DeviceContext,
    composition: IDCompositionDevice,
    text: IDWriteTextFormat,
    write: IDWriteFactory,
    mark_ink: ID2D1SolidColorBrush,
    mark_halo: ID2D1SolidColorBrush,
    toolbar_background: ID2D1SolidColorBrush,
    toolbar_selection: ID2D1SolidColorBrush,
    foreground: ID2D1SolidColorBrush,
    outline: ID2D1SolidColorBrush,
    shade: ID2D1SolidColorBrush,
    bitmaps: HashMap<ImageHash, ID2D1Bitmap1>,
    flash_surfaces: Option<FlashSurfaces>,
    clock_origin: Instant,
}

pub(crate) fn is_device_lost(error: &windows::core::Error) -> bool {
    matches!(
        error.code(),
        D2DERR_RECREATE_TARGET
            | DXGI_ERROR_DEVICE_REMOVED
            | DXGI_ERROR_DEVICE_RESET
            | DXGI_ERROR_DEVICE_HUNG
            | DXGI_ERROR_DRIVER_INTERNAL_ERROR
    )
}

impl Device {
    /// Called lazily by the host on the board thread at its first show.
    pub fn new() -> Result<Self> {
        let _timing = super::board_perf::Span::new(super::board_perf::Kind::DeviceNew);
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let d3d = d3d.ok_or(E_FAIL)?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let d2d = D2D1CreateDevice(&dxgi, None)?;
            let context = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            // All geometry and DComp atlas offsets are physical pixels.
            context.SetDpi(96.0, 96.0);
            context.SetUnitMode(D2D1_UNIT_MODE_PIXELS);
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let composition = DCompositionCreateDevice(&dxgi)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text = write.CreateTextFormat(
                w!("Yu Gothic"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                15.0,
                w!("ja-JP"),
            )?;
            text.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            text.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let foreground = context.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )?;
            let shade = context.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.55,
                },
                None,
            )?;
            let outline = context.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                },
                None,
            )?;
            let brush =
                |r, g, b, a| context.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None);
            let mark_ink = brush(229.0 / 255.0, 38.0 / 255.0, 46.0 / 255.0, 1.0)?;
            let mark_halo = brush(1.0, 1.0, 1.0, 1.0)?;
            let toolbar_background = brush(43.0 / 255.0, 43.0 / 255.0, 43.0 / 255.0, 0.85)?;
            let toolbar_selection = brush(0.42, 0.42, 0.42, 1.0)?;
            Ok(Self {
                _d3d: d3d,
                _d2d: d2d,
                context,
                composition,
                text,
                write,
                mark_ink,
                mark_halo,
                toolbar_background,
                toolbar_selection,
                foreground,
                outline,
                shade,
                bitmaps: HashMap::new(),
                flash_surfaces: None,
                clock_origin: Instant::now(),
            })
        }
    }

    pub fn maximum_bitmap_size(&self) -> u32 {
        unsafe { self.context.GetMaximumBitmapSize() }
    }

    pub fn create_surface(
        &self,
        hwnd: HWND,
        width: u32,
        height: u32,
        flash: bool,
    ) -> Result<ItemSurface> {
        if hwnd.is_invalid() || width == 0 || height == 0 {
            return Err(E_INVALIDARG.into());
        }
        let plan =
            SurfacePlan::new(width, height, self.maximum_bitmap_size()).ok_or(E_INVALIDARG)?;
        unsafe {
            let target = self.composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = self.composition.CreateVisual()?;
            let opacity = self.composition.CreateEffectGroup()?;
            visual.SetEffect(&opacity)?;
            let surface = self.new_surface(plan)?;
            target.SetRoot(&visual)?;
            // Content is committed after its initial full drawing has succeeded.
            Ok(ItemSurface {
                _target: target,
                visual,
                opacity,
                surface,
                width: plan.width,
                height: plan.height,
                flash: Flash::new(flash),
            })
        }
    }

    fn new_surface(&self, plan: SurfacePlan) -> Result<IDCompositionSurface> {
        let _timing = super::board_perf::Span::new(super::board_perf::Kind::Surface);
        unsafe {
            self.composition.CreateSurface(
                plan.width,
                plan.height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )
        }
    }

    /// Display-only premultiplied pixels are consumed and dropped as soon
    /// as CreateBitmap returns. Only one device bitmap remains for each hash.
    pub fn upload(&mut self, hash: ImageHash, image: DisplayPixels) -> Result<()> {
        let _timing = super::board_perf::Span::new(super::board_perf::Kind::BitmapUpload);
        let pitch = image.validated_pitch().ok_or(E_INVALIDARG)?;
        if hash != image.meta.hash {
            return Err(E_INVALIDARG.into());
        }
        if self.bitmaps.contains_key(&hash) {
            return Ok(());
        }
        let (width, height) = (image.width, image.height);
        if width.max(height) > self.maximum_bitmap_size() {
            return Err(E_INVALIDARG.into());
        }
        let bitmap = unsafe {
            self.context.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(image.bgra_premultiplied.as_ptr().cast()),
                pitch,
                &bitmap_properties(D2D1_BITMAP_OPTIONS_NONE),
            )?
        };
        self.bitmaps.insert(hash, bitmap);
        Ok(())
    }

    pub fn release(&mut self, hash: ImageHash) {
        self.bitmaps.remove(&hash);
    }

    pub fn clear_materials(&mut self) {
        self.bitmaps.clear();
    }

    pub fn draw(&mut self, item: &mut ItemSurface, scene: RenderScene<'_>) -> Result<DrawnMarks> {
        let surface_plan = SurfacePlan::new(scene.width, scene.height, self.maximum_bitmap_size())
            .ok_or(E_INVALIDARG)?;
        let plan = render_plan(scene.view, scene.preview, scene.width, scene.height)
            .ok_or(E_INVALIDARG)?;
        if scene.status == MaterialStatus::Released {
            return Err(E_INVALIDARG.into());
        }
        let bitmap = if scene.status == MaterialStatus::Ready {
            Some(self.bitmaps.get(&scene.image_hash).ok_or(E_UNEXPECTED)?)
        } else {
            None
        };
        if (item.width, item.height) != (surface_plan.width, surface_plan.height) {
            item.surface = self.new_surface(surface_plan)?;
            item.width = surface_plan.width;
            item.height = surface_plan.height;
        }
        let drawn_marks = unsafe {
            let mut offset = POINT::default();
            let dxgi: IDXGISurface = measure(Kind::BeginDraw, || {
                item.surface.BeginDraw(None, &mut offset)
            })?;
            // Pair DComp BeginDraw even when wrapping the atlas surface fails.
            let drawn = (|| -> Result<DrawnMarks> {
                let target = self.context.CreateBitmapFromDxgiSurface(
                    &dxgi,
                    Some(&bitmap_properties(
                        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    )),
                )?;
                self.context.SetTarget(&target);
                measure(Kind::BeginDraw, || self.context.BeginDraw());
                let commands = self.draw_commands(
                    bitmap,
                    &plan,
                    scene.status,
                    scene.width,
                    scene.height,
                    scene.dpi,
                    scene.grips,
                    scene.border,
                    scene.permanent_border,
                    surface_plan,
                    offset,
                    &scene,
                );
                let result = measure(Kind::D2dEndDraw, || self.context.EndDraw(None, None));
                self.context.SetTarget(None::<&ID2D1Image>);
                result?;
                commands
            })();
            let ended = measure(Kind::DcompEndDraw, || item.surface.EndDraw());
            let drawn_marks = drawn?;
            ended?;
            item.visual.SetContent(&item.surface)?;
            item.visual.SetTransform2(&native_transform(
                surface_plan.visual_transform(),
                POINT::default(),
            ))?;
            // One opacity covers the composed image, editor and placeholder.
            // Applying it separately to overlapping primitives changes alpha.
            item.opacity.SetOpacity2(plan.opacity)?;
            drawn_marks
        };
        let clock_origin = self.clock_origin;
        let mut backend = NativeFlash {
            device: self,
            root: &item.visual,
        };
        if let Err(error) = item.flash.draw(
            scene.status,
            item_flash::Shape {
                width: scene.width,
                height: scene.height,
                surface: surface_plan,
            },
            scene.dpi,
            || clock_origin.elapsed(),
            &mut backend,
        ) {
            // Flash errors are cosmetic and one-shot, never HostFailure/rebuild.
            crate::log!("[RefBoard] item flash: {error}");
        }
        Ok(drawn_marks)
    }

    /// Commit only after every dirty item's EndDraw and visual updates finish.
    pub fn commit(&self) -> Result<()> {
        measure(Kind::Commit, || unsafe { self.composition.Commit() })
    }

    fn flash_surface(&self, color: D2D1_COLOR_F) -> Result<IDCompositionSurface> {
        let surface = self
            .new_surface(SurfacePlan::new(1, 1, self.maximum_bitmap_size()).ok_or(E_INVALIDARG)?)?;
        unsafe {
            let mut offset = POINT::default();
            let dxgi: IDXGISurface =
                measure(Kind::BeginDraw, || surface.BeginDraw(None, &mut offset))?;
            let drawn = (|| -> Result<()> {
                let target = self.context.CreateBitmapFromDxgiSurface(
                    &dxgi,
                    Some(&bitmap_properties(
                        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    )),
                )?;
                self.context.SetTarget(&target);
                measure(Kind::BeginDraw, || self.context.BeginDraw());
                self.context.SetTransform(&native_transform(
                    Transform {
                        m11: 1.0,
                        m12: 0.0,
                        m21: 0.0,
                        m22: 1.0,
                        dx: 0.0,
                        dy: 0.0,
                    },
                    POINT::default(),
                ));
                // Clear the full one-pixel allocation at its atlas offset.
                self.context.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: offset.x as f32,
                        top: offset.y as f32,
                        right: offset.x as f32 + 1.0,
                        bottom: offset.y as f32 + 1.0,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                self.context.Clear(Some(&color));
                self.context.PopAxisAlignedClip();
                let result = measure(Kind::D2dEndDraw, || self.context.EndDraw(None, None));
                self.context.SetTarget(None::<&ID2D1Image>);
                result
            })();
            let ended = measure(Kind::DcompEndDraw, || surface.EndDraw());
            drawn?;
            ended?;
        }
        Ok(surface)
    }

    unsafe fn draw_commands(
        &self,
        bitmap: Option<&ID2D1Bitmap1>,
        plan: &RenderPlan,
        status: MaterialStatus,
        width: u32,
        height: u32,
        dpi: u32,
        grips: super::geometry::GripMetrics,
        border: bool,
        permanent_border: bool,
        surface_plan: SurfacePlan,
        offset: POINT,
        scene: &RenderScene<'_>,
    ) -> Result<DrawnMarks> {
        unsafe {
            // Image, editor, placeholder text and clip all use native client
            // coordinates, uniformly reduced into the bounded drawing surface.
            let base = native_transform(
                surface_plan.drawing_transform(Transform {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    dx: 0.0,
                    dy: 0.0,
                }),
                offset,
            );
            let client = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: width as f32,
                bottom: height as f32,
            };
            // Initialize the complete integer allocation (including fractional
            // client padding) before installing the scaled client clip.
            for op in surface_plan.begin_draw(
                width,
                height,
                Point {
                    x: f64::from(offset.x),
                    y: f64::from(offset.y),
                },
            ) {
                match op {
                    SurfaceSetupOp::SetTransform(transform) => self
                        .context
                        .SetTransform(&native_transform(transform, POINT::default())),
                    SurfaceSetupOp::PushClip(rect) => self
                        .context
                        .PushAxisAlignedClip(&native_rect(rect), D2D1_ANTIALIAS_MODE_ALIASED),
                    SurfaceSetupOp::ClearTransparent => {
                        self.context.Clear(Some(&D2D1_COLOR_F::default()))
                    }
                    SurfaceSetupOp::PopClip => self.context.PopAxisAlignedClip(),
                }
            }
            if let Some(bitmap) = bitmap {
                let size = bitmap.GetPixelSize();
                let source = D2D_RECT_F {
                    left: (plan.source.left * f64::from(size.width)) as f32,
                    top: (plan.source.top * f64::from(size.height)) as f32,
                    right: (plan.source.right * f64::from(size.width)) as f32,
                    bottom: (plan.source.bottom * f64::from(size.height)) as f32,
                };
                self.context.SetTransform(&native_transform(
                    surface_plan.drawing_transform(plan.transform),
                    offset,
                ));
                // Source dimensions may have been limited by the worker. A unit
                // destination keeps the affine transform independent of that size.
                self.context.DrawBitmap(
                    bitmap,
                    Some(&D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: 1.0,
                        bottom: 1.0,
                    }),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    Some(&source),
                    None,
                );
                self.context.SetTransform(&base);
            } else {
                let color = if status == MaterialStatus::Loading {
                    0.78
                } else {
                    0.25
                };
                self.context.Clear(Some(&D2D1_COLOR_F {
                    r: color,
                    g: color,
                    b: color,
                    a: 1.0,
                }));
                if let Some(message) = placeholder_text(status) {
                    let message = message.encode_utf16().collect::<Vec<_>>();
                    self.context.DrawText(
                        &message,
                        &self.text,
                        &client,
                        &self.foreground,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            let mut drawn = DrawnMarks {
                revision: scene.revision,
                dpi,
                clip: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: f64::from(width),
                    height: f64::from(height),
                },
                shapes: Vec::new(),
            };
            let result = (|| -> Result<()> {
                let _span = super::board_perf::Span::new(Kind::MarksPaint);
                for op in plan.decorations(
                    scene.marks,
                    scene.mark_preview,
                    scene.image_size,
                    scene.toolbar,
                    width,
                    height,
                    dpi,
                    grips,
                    permanent_border,
                    border,
                    status == MaterialStatus::Ready,
                ) {
                    match op {
                        DecorationOp::Mark(op) => {
                            if let Some(entry) = self.draw_mark(op, dpi)? {
                                drawn.shapes.push(entry);
                            }
                        }
                        DecorationOp::Toolbar(op) => self.draw_toolbar(op, dpi),
                        DecorationOp::Overlay(op) => {
                            let brush = |ink| match ink {
                                CropOverlayInk::Shade => &self.shade,
                                CropOverlayInk::Outline => &self.outline,
                                CropOverlayInk::Foreground => &self.foreground,
                            };
                            match op {
                                CropOverlayOp::Fill { rect, ink } => {
                                    self.context.FillRectangle(&native_rect(rect), brush(ink))
                                }
                                CropOverlayOp::Stroke { rect, ink, width } => {
                                    self.context.DrawRectangle(
                                        &native_rect(rect),
                                        brush(ink),
                                        width as f32,
                                        None,
                                    )
                                }
                            }
                        }
                    }
                }
                Ok(())
            })();
            self.context.PopAxisAlignedClip();
            result?;
            Ok(drawn)
        }
    }
    unsafe fn set_mark_colors(&self, color: super::marks::MarkColor) {
        let native = |c: super::marks::MarkColor| D2D1_COLOR_F {
            r: ((c.0 >> 16) & 255) as f32 / 255.0,
            g: ((c.0 >> 8) & 255) as f32 / 255.0,
            b: (c.0 & 255) as f32 / 255.0,
            a: 1.0,
        };
        unsafe {
            self.mark_ink.SetColor(&native(color));
            self.mark_halo
                .SetColor(&native(super::marks::halo_for(color)));
        }
    }
    unsafe fn draw_mark(&self, op: MarkOp, dpi: u32) -> Result<Option<DrawnMark>> {
        unsafe {
            let color = match &op {
                MarkOp::Ellipse { color, .. }
                | MarkOp::Box { color, .. }
                | MarkOp::Text { color, .. } => *color,
            };
            self.set_mark_colors(color);
            let unit = dpi.max(1) as f32 / 96.0;
            let (index, shape) = match op {
                MarkOp::Ellipse {
                    index, rect, width, ..
                } => {
                    let stroke = width * unit;
                    let ellipse = D2D1_ELLIPSE {
                        point: native_point(Point {
                            x: rect.x + rect.width / 2.0,
                            y: rect.y + rect.height / 2.0,
                        }),
                        radiusX: (rect.width / 2.0) as f32,
                        radiusY: (rect.height / 2.0) as f32,
                    };
                    self.context
                        .DrawEllipse(&ellipse, &self.mark_halo, stroke * 1.5, None);
                    self.context
                        .DrawEllipse(&ellipse, &self.mark_ink, stroke, None);
                    (index, DrawnShape::Ellipse(rect, width))
                }
                MarkOp::Box {
                    index, rect, width, ..
                } => {
                    let stroke = width * unit;
                    self.context.DrawRectangle(
                        &native_rect(rect),
                        &self.mark_halo,
                        stroke * 1.5,
                        None,
                    );
                    self.context
                        .DrawRectangle(&native_rect(rect), &self.mark_ink, stroke, None);
                    (index, DrawnShape::Box(rect, width))
                }
                MarkOp::Text {
                    index,
                    at,
                    size,
                    text,
                    ..
                } => {
                    let format = self.write.CreateTextFormat(
                        w!("Yu Gothic UI"),
                        None,
                        DWRITE_FONT_WEIGHT_BOLD,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        w!("ja-JP"),
                    )?;
                    format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                    let text: Vec<_> = text.encode_utf16().collect();
                    let layout = self
                        .write
                        .CreateTextLayout(&text, &format, f32::MAX, f32::MAX)?;
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    layout.GetMetrics(&mut metrics)?;
                    for (x, y) in [
                        (-1.0, -1.0),
                        (0.0, -1.0),
                        (1.0, -1.0),
                        (-1.0, 0.0),
                        (1.0, 0.0),
                        (-1.0, 1.0),
                        (0.0, 1.0),
                        (1.0, 1.0),
                    ] {
                        self.context.DrawTextLayout(
                            native_point(Point {
                                x: at.x + x,
                                y: at.y + y,
                            }),
                            &layout,
                            &self.mark_halo,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                    self.context.DrawTextLayout(
                        native_point(at),
                        &layout,
                        &self.mark_ink,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                    (
                        index,
                        DrawnShape::Text(Rect {
                            x: at.x + f64::from(metrics.left) - 1.0,
                            y: at.y + f64::from(metrics.top) - 1.0,
                            width: f64::from(metrics.widthIncludingTrailingWhitespace) + 2.0,
                            height: f64::from(metrics.height) + 2.0,
                        }),
                    )
                }
            };
            Ok(index.map(|index| DrawnMark { index, shape }))
        }
    }
    unsafe fn draw_toolbar(&self, op: ToolbarOp, dpi: u32) {
        unsafe {
            let u = dpi.max(1) as f32 / 96.0;
            match op {
                ToolbarOp::Swatch { rect, color } => {
                    self.set_mark_colors(color);
                    let ellipse = D2D1_ELLIPSE {
                        point: native_point(Point {
                            x: rect.x + rect.width / 2.0,
                            y: rect.y + rect.height / 2.0,
                        }),
                        radiusX: (rect.width / 2.0) as f32,
                        radiusY: (rect.height / 2.0) as f32,
                    };
                    self.context.FillEllipse(&ellipse, &self.mark_ink);
                    self.context.DrawEllipse(&ellipse, &self.mark_halo, u, None);
                }
                ToolbarOp::LineSample { rect, color, width } => {
                    self.set_mark_colors(color);
                    let a = native_point(Point {
                        x: rect.x,
                        y: rect.y + rect.height / 2.0,
                    });
                    let b = native_point(Point {
                        x: rect.x + rect.width,
                        y: rect.y + rect.height / 2.0,
                    });
                    self.context
                        .DrawLine(a, b, &self.mark_halo, width * u * 1.5, None);
                    self.context.DrawLine(a, b, &self.mark_ink, width * u, None);
                }
                ToolbarOp::Background(rect) => self.context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: native_rect(rect),
                        radiusX: 4.0 * u,
                        radiusY: 4.0 * u,
                    },
                    &self.toolbar_background,
                ),
                ToolbarOp::Selected(rect) => self.context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: native_rect(rect),
                        radiusX: 2.0 * u,
                        radiusY: 2.0 * u,
                    },
                    &self.toolbar_selection,
                ),
                ToolbarOp::Box(rect) => {
                    self.context
                        .DrawRectangle(&native_rect(rect), &self.foreground, 1.5 * u, None)
                }
                ToolbarOp::Ellipse(rect) => self.context.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: native_point(Point {
                            x: rect.x + rect.width / 2.0,
                            y: rect.y + rect.height / 2.0,
                        }),
                        radiusX: (rect.width / 2.0) as f32,
                        radiusY: (rect.height / 2.0) as f32,
                    },
                    &self.foreground,
                    1.5 * u,
                    None,
                ),
                ToolbarOp::Line(a, b) => self.context.DrawLine(
                    native_point(a),
                    native_point(b),
                    &self.foreground,
                    1.5 * u,
                    None,
                ),
            }
        }
    }
}

fn native_point(point: Point) -> windows_numerics::Vector2 {
    windows_numerics::Vector2 {
        X: point.x as f32,
        Y: point.y as f32,
    }
}

struct NativeFlash<'a> {
    device: &'a mut Device,
    root: &'a IDCompositionVisual,
}
impl item_flash::Backend for NativeFlash<'_> {
    type Visual = IDCompositionVisual;
    type Error = windows::core::Error;
    fn create(&mut self, plan: &item_flash::Plan) -> Result<Self::Visual> {
        let started = super::board_perf::enabled().then(Instant::now);
        let timing = super::board_perf::Span::new(Kind::ItemFlash);
        let result = (|| -> Result<IDCompositionVisual> {
            unsafe {
                if self.device.flash_surfaces.is_none() {
                    let dark = self.device.flash_surface(D2D1_COLOR_F {
                        r: 0.04,
                        g: 0.04,
                        b: 0.04,
                        a: 1.0,
                    })?;
                    let accent = self.device.flash_surface(D2D1_COLOR_F {
                        r: 1.0,
                        g: 0.65,
                        b: 0.12,
                        a: 1.0,
                    })?;
                    self.device.flash_surfaces = Some(FlashSurfaces { dark, accent });
                }
                let surfaces = self.device.flash_surfaces.as_ref().ok_or(E_UNEXPECTED)?;
                let composition = &self.device.composition;
                let visual = composition.CreateVisual()?;
                let opacity = composition.CreateEffectGroup()?;
                let animation = composition.CreateAnimation()?;
                animation.AddCubic(0.0, 1.0, 0.0, 0.0, 0.0)?;
                let fade = item_flash::FADE_SECONDS as f32;
                animation.AddCubic(
                    item_flash::HOLD_SECONDS,
                    1.0,
                    0.0,
                    -3.0 / (fade * fade),
                    2.0 / (fade * fade * fade),
                )?;
                animation.End(item_flash::DURATION.as_secs_f64(), 0.0)?;
                opacity.SetOpacity(&animation)?;
                visual.SetEffect(&opacity)?;
                for strip in &plan.strips {
                    let edge = composition.CreateVisual()?;
                    edge.SetContent(match strip.ink {
                        item_flash::Ink::Dark => &surfaces.dark,
                        item_flash::Ink::Accent => &surfaces.accent,
                    })?;
                    // The image root scales its bounded surface back to client
                    // pixels. Counter-scale these physical strips in the same way.
                    edge.SetTransform2(&native_transform(
                        strip.transform(plan.shape.surface),
                        POINT::default(),
                    ))?;
                    visual.AddVisual(&edge, true, None::<&IDCompositionVisual>)?;
                }
                // Inside the existing item opacity group: the entire image/flash
                // respects the user's opacity, without separately blending overlap.
                // Attach last, so a creation/animation error exposes no partial rim.
                self.root
                    .AddVisual(&visual, true, None::<&IDCompositionVisual>)?;
                Ok(visual)
            }
        })();
        timing.finish(|| {
            vec![
                (
                    "elapsed_us",
                    crate::perf_value!(
                        started
                            .map(|start| start.elapsed().as_micros() as u64)
                            .unwrap_or_default()
                    ),
                ),
                ("strips", crate::perf_value!(plan.strips.len())),
            ]
        });
        result
    }
    fn remove(&mut self, visual: Self::Visual) -> Result<()> {
        unsafe { self.root.RemoveVisual(&visual) }
    }
}

fn native_transform(transform: Transform, offset: POINT) -> Matrix3x2 {
    Matrix3x2 {
        M11: transform.m11 as f32,
        M12: transform.m12 as f32,
        M21: transform.m21 as f32,
        M22: transform.m22 as f32,
        M31: transform.dx as f32 + offset.x as f32,
        M32: transform.dy as f32 + offset.y as f32,
    }
}

fn bitmap_properties(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

fn native_rect(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.x as f32,
        top: rect.y as f32,
        right: (rect.x + rect.width) as f32,
        bottom: (rect.y + rect.height) as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_surface_transform_scales_content_without_scaling_atlas_offset() {
        let surface = SurfacePlan::new(400, 200, 100).unwrap();
        let drawing = native_transform(
            surface.drawing_transform(Transform {
                m11: -400.0,
                m12: 0.0,
                m21: 0.0,
                m22: 200.0,
                dx: 400.0,
                dy: 0.0,
            }),
            POINT { x: 17, y: 31 },
        );
        assert_eq!(drawing.M11, -100.0);
        assert_eq!(drawing.M22, 50.0);
        assert_eq!(drawing.M31, 117.0);
        assert_eq!(drawing.M32, 31.0);
        let visual = native_transform(surface.visual_transform(), POINT::default());
        assert_eq!(visual.M11, 4.0);
        assert_eq!(visual.M22, 4.0);
        assert_eq!(visual.M31, 0.0);
        assert_eq!(visual.M32, 0.0);
    }

    #[test]
    fn renderer_classifies_device_loss_without_classifying_argument_errors() {
        assert!(is_device_lost(&D2DERR_RECREATE_TARGET.into()));
        assert!(is_device_lost(&DXGI_ERROR_DEVICE_REMOVED.into()));
        assert!(!is_device_lost(&E_INVALIDARG.into()));
    }
}
